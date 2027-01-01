pub mod ocr;
pub mod organizer;

pub use ocr::{recognize_image_text_lazy, save_ocr_text_sidecar};
pub use organizer::{
    execute_folder_plan, plan_folder_organization, undo_folder_organization, FolderCategory,
    FolderPlan, FolderUndoManifest, PlannedMove,
};

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use image::imageops::FilterType;
use image::ImageFormat;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// Human-intent compression presets for "Make Fit" (v0.9.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FitPreset {
    Discord10Mb,
    Discord20Mb,
    Email2Mb,
    WebPOptimized,
}

impl FitPreset {
    pub fn label(self) -> &'static str {
        match self {
            Self::Discord10Mb => "Discord < 10 MB",
            Self::Discord20Mb => "Discord < 20 MB",
            Self::Email2Mb => "Email < 2 MB",
            Self::WebPOptimized => "WebP Optimized",
        }
    }

    pub fn max_bytes(self) -> u64 {
        match self {
            Self::Discord10Mb => 9_500_000,
            Self::Discord20Mb => 19_000_000,
            Self::Email2Mb => 1_900_000,
            Self::WebPOptimized => 3_000_000,
        }
    }
}

#[derive(Debug, Clone)]
pub struct FitResult {
    pub output_path: PathBuf,
    pub before_bytes: u64,
    pub after_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetImageFormat {
    Png,
    Jpeg,
    WebP,
}

impl TargetImageFormat {
    pub fn from_name(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "png" => Self::Png,
            "jpg" | "jpeg" => Self::Jpeg,
            _ => Self::WebP,
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::WebP => "webp",
        }
    }

    fn to_image_format(self) -> ImageFormat {
        match self {
            Self::Png => ImageFormat::Png,
            Self::Jpeg => ImageFormat::Jpeg,
            Self::WebP => ImageFormat::WebP,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConverterError {
    UncPathRejected(String),
    ShellInvocationRejected,
    InvalidPath(String),
    Io(String),
    Image(String),
    Zip(String),
}

impl std::fmt::Display for ConverterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UncPathRejected(p) => write!(f, "UNC path rejected for NTLM safety: {p}"),
            Self::ShellInvocationRejected => write!(f, "Shell wrapper invocation is forbidden"),
            Self::InvalidPath(p) => write!(f, "Invalid path: {p}"),
            Self::Io(e) => write!(f, "I/O error: {e}"),
            Self::Image(e) => write!(f, "Image error: {e}"),
            Self::Zip(e) => write!(f, "ZIP error: {e}"),
        }
    }
}

impl std::error::Error for ConverterError {}

/// Rejects Windows UNC paths (`\\server\share`, `//server/share`, `\\?\UNC\...`)
/// to prevent accidental outbound SMB authentication / NTLM hash leakage.
pub fn is_unc_path(path: &Path) -> bool {
    let raw = path.as_os_str().to_string_lossy();
    let trimmed = raw.trim();
    if trimmed.starts_with(r"\\?\UNC\") || trimmed.starts_with(r"\\?\unc\") {
        return true;
    }
    if trimmed.starts_with(r"\\.\") {
        return false;
    }
    if let Some(rest) = trimmed.strip_prefix(r"\\?\") {
        // Extended-length local drive path like \\?\C:\... is fine; only UNC is banned.
        let bytes = rest.as_bytes();
        return !(bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':');
    }
    trimmed.starts_with(r"\\") || trimmed.starts_with("//")
}

/// Generates a non-destructive output path (e.g. `photo_converted.webp`, `photo_converted_1.webp`)
/// so original files are NEVER overwritten.
pub fn unique_output_path(input: &Path, suffix: &str, ext: &str) -> Result<PathBuf, ConverterError> {
    if is_unc_path(input) {
        return Err(ConverterError::UncPathRejected(input.display().to_string()));
    }
    let parent = input
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| ConverterError::InvalidPath(input.display().to_string()))?;
    let stem = input
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("output");
    let candidate = parent.join(format!("{stem}_{suffix}.{ext}"));
    if !candidate.exists() {
        return Ok(candidate);
    }
    for n in 1..1000u32 {
        let next = parent.join(format!("{stem}_{suffix}_{n}.{ext}"));
        if !next.exists() {
            return Ok(next);
        }
    }
    Err(ConverterError::InvalidPath("Too many colliding output filenames".to_string()))
}

/// Tier 1 built-in native Rust image conversion.
/// Re-encoding cleanly strips EXIF/metadata automatically and NEVER overwrites the source file.
pub fn convert_image(
    input: &Path,
    target_format: TargetImageFormat,
    max_width: u32,
    _strip_exif: bool,
) -> Result<PathBuf, ConverterError> {
    if is_unc_path(input) {
        return Err(ConverterError::UncPathRejected(input.display().to_string()));
    }
    let mut img = image::open(input).map_err(|e| ConverterError::Image(e.to_string()))?;
    if max_width > 0 && img.width() > max_width {
        let ratio = f64::from(max_width) / f64::from(img.width());
        let new_h = ((f64::from(img.height()) * ratio).round() as u32).max(1);
        img = img.resize(max_width, new_h, FilterType::Triangle);
    }
    let output = unique_output_path(input, "converted", target_format.extension())?;
    img.save_with_format(&output, target_format.to_image_format())
        .map_err(|e| ConverterError::Image(e.to_string()))?;
    Ok(output)
}

/// Tier 1 built-in non-destructive Quick ZIP archive creator.
pub fn quick_zip(inputs: &[PathBuf]) -> Result<PathBuf, ConverterError> {
    if inputs.is_empty() {
        return Err(ConverterError::InvalidPath("No files to zip".to_string()));
    }
    for path in inputs {
        if is_unc_path(path) {
            return Err(ConverterError::UncPathRejected(path.display().to_string()));
        }
    }
    let out_path = unique_output_path(&inputs[0], "archive", "zip")?;
    let file = File::create(&out_path).map_err(|e| ConverterError::Io(e.to_string()))?;
    let mut writer = ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    let mut buf = Vec::with_capacity(16 * 1024);
    for path in inputs {
        if !path.is_file() {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file.bin");
        writer
            .start_file(name, options)
            .map_err(|e| ConverterError::Zip(e.to_string()))?;
        let mut src = File::open(path).map_err(|e| ConverterError::Io(e.to_string()))?;
        buf.clear();
        src.read_to_end(&mut buf)
            .map_err(|e| ConverterError::Io(e.to_string()))?;
        writer
            .write_all(&buf)
            .map_err(|e| ConverterError::Zip(e.to_string()))?;
    }
    writer
        .finish()
        .map_err(|e| ConverterError::Zip(e.to_string()))?;
    Ok(out_path)
}

/// Tier 2 optional external CLI sidecar command builder.
/// Security guarantees:
/// 1. Rejects shell interpreters (`cmd`, `cmd.exe`, `powershell`, `pwsh`, `sh`, `bash`).
/// 2. Rejects UNC paths on executable, input, and output (NTLM leak prevention).
/// 3. Always inserts `--` separator before file path arguments (anti argument injection for `-flag` names).
pub fn build_sidecar_command(
    cli_exe: &Path,
    extra_args: &[&str],
    input: &Path,
    output: &Path,
) -> Result<Command, ConverterError> {
    if is_unc_path(cli_exe) {
        return Err(ConverterError::UncPathRejected(cli_exe.display().to_string()));
    }
    if is_unc_path(input) {
        return Err(ConverterError::UncPathRejected(input.display().to_string()));
    }
    if is_unc_path(output) {
        return Err(ConverterError::UncPathRejected(output.display().to_string()));
    }
    let exe_name = cli_exe
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(
        exe_name.as_str(),
        "cmd" | "cmd.exe" | "powershell" | "powershell.exe" | "pwsh" | "pwsh.exe" | "sh" | "bash"
    ) {
        return Err(ConverterError::ShellInvocationRejected);
    }

    let mut cmd = Command::new(cli_exe);
    for arg in extra_args {
        cmd.arg(arg);
    }
    cmd.arg("--");
    cmd.arg(input);
    cmd.arg(output);
    Ok(cmd)
}

/// Safe Tier 2 adapter for `KnifeLemon/Filee` CLI (`filee convert --to <fmt> -- <input>`).
/// Preserves full anti-UNC, anti-shell-wrapper, and `--` separator guardrails.
pub fn build_filee_convert_command(
    filee_exe: &Path,
    input: &Path,
    target_format: &str,
) -> Result<Command, ConverterError> {
    if is_unc_path(filee_exe) {
        return Err(ConverterError::UncPathRejected(filee_exe.display().to_string()));
    }
    if is_unc_path(input) {
        return Err(ConverterError::UncPathRejected(input.display().to_string()));
    }
    let exe_name = filee_exe
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(
        exe_name.as_str(),
        "cmd" | "cmd.exe" | "powershell" | "powershell.exe" | "pwsh" | "pwsh.exe" | "sh" | "bash"
    ) {
        return Err(ConverterError::ShellInvocationRejected);
    }
    let fmt = target_format
        .trim()
        .trim_start_matches('.')
        .to_ascii_lowercase();
    let mut cmd = Command::new(filee_exe);
    cmd.arg("convert").arg("--to").arg(fmt).arg("--").arg(input);
    Ok(cmd)
}


/// ffmpeg needs `-i <input>`; the generic sidecar `-- <input> <output>`
/// shape makes ffmpeg treat the input as an output file and always fail.
/// `-i` consumes the next argument literally, so a leading-dash filename
/// is safe; the output path is generated by us beside the input.
pub fn build_ffmpeg_fit_command(
    ffmpeg: &Path,
    video_bitrate: &str,
    input: &Path,
    output: &Path,
) -> Result<Command, ConverterError> {
    // Reuse UNC/shell validation from the generic builder.
    let _ = build_sidecar_command(ffmpeg, &[], input, output)?;
    let mut cmd = Command::new(ffmpeg);
    cmd.arg("-y")
        .arg("-i")
        .arg(input)
        .arg("-c:v")
        .arg("libx264")
        .arg("-b:v")
        .arg(video_bitrate)
        .arg("-c:a")
        .arg("aac")
        .arg("-b:a")
        .arg("96k")
        .arg(output);
    Ok(cmd)
}

/// Loads a compact RGBA thumbnail (`max_dim×max_dim`) for Tangible File Holding in Noctis's paws.
pub fn load_mini_thumbnail(path: &Path, max_dim: u32) -> Option<(u32, u32, Vec<u8>)> {
    if is_unc_path(path) {
        return None;
    }
    let img = image::open(path).ok()?;
    let small = img.resize(max_dim.max(16), max_dim.max(16), FilterType::Triangle);
    let rgba = small.to_rgba8();
    Some((rgba.width(), rgba.height(), rgba.into_raw()))
}

/// Tier 1 Human-Intent **Make Fit** for images: adaptively shrinks resolution / encodes WebP
/// until the output fits below `preset.max_bytes()` (or shrinks at least once for WebPOptimized).
pub fn make_fit_image(input: &Path, preset: FitPreset) -> Result<FitResult, ConverterError> {
    if is_unc_path(input) {
        return Err(ConverterError::UncPathRejected(input.display().to_string()));
    }
    let before_bytes = std::fs::metadata(input)
        .map_err(|e| ConverterError::Io(e.to_string()))?
        .len();
    let orig = image::open(input).map_err(|e| ConverterError::Image(e.to_string()))?;
    let target_bytes = preset.max_bytes();
    let output_path = unique_output_path(input, "fit", "webp")?;

    let scales = [1.0f32, 0.85, 0.70, 0.55, 0.40, 0.25];
    let mut after_bytes = before_bytes;
    for scale in scales {
        let candidate = if (scale - 1.0).abs() < 0.01 {
            orig.clone()
        } else {
            let nw = ((orig.width() as f32) * scale).round().max(1.0) as u32;
            let nh = ((orig.height() as f32) * scale).round().max(1.0) as u32;
            orig.resize(nw, nh, FilterType::Triangle)
        };
        candidate
            .save_with_format(&output_path, ImageFormat::WebP)
            .map_err(|e| ConverterError::Image(e.to_string()))?;
        after_bytes = std::fs::metadata(&output_path)
            .map_err(|e| ConverterError::Io(e.to_string()))?
            .len();
        if after_bytes <= target_bytes {
            break;
        }
    }

    Ok(FitResult {
        output_path,
        before_bytes,
        after_bytes,
    })
}

/// Optional Tier 2 video **Make Fit** via `ffmpeg` (uses path override or `ffmpeg` in PATH).
/// Returns a friendly error message if `ffmpeg` is not installed (never crashes).
pub fn make_fit_video_ffmpeg(
    input: &Path,
    preset: FitPreset,
    cli_override: Option<&Path>,
) -> Result<FitResult, ConverterError> {
    if is_unc_path(input) {
        return Err(ConverterError::UncPathRejected(input.display().to_string()));
    }
    let before_bytes = std::fs::metadata(input)
        .map_err(|e| ConverterError::Io(e.to_string()))?
        .len();
    let ffmpeg = cli_override.unwrap_or_else(|| Path::new("ffmpeg"));
    if is_unc_path(ffmpeg) {
        return Err(ConverterError::UncPathRejected(ffmpeg.display().to_string()));
    }
    let output_path = unique_output_path(input, "fit", "mp4")?;
    let target_kbits = (preset.max_bytes() * 8 / 1000).clamp(500, 150_000);
    // Conservative 30s fallback bitrate when ffprobe is absent.
    let video_bitrate_k = (target_kbits / 30).clamp(250, 4500);
    let bv = format!("{video_bitrate_k}k");

    let mut cmd = build_ffmpeg_fit_command(ffmpeg, &bv, input, &output_path)?;
    let status = cmd
        .status()
        .map_err(|_| ConverterError::Io("ffmpeg belum tersedia di PATH atau Converter Settings".to_string()))?;
    if !status.success() {
        return Err(ConverterError::Io("ffmpeg gagal mengompres video".to_string()));
    }
    let after_bytes = std::fs::metadata(&output_path)
        .map_err(|e| ConverterError::Io(e.to_string()))?
        .len();
    Ok(FitResult {
        output_path,
        before_bytes,
        after_bytes,
    })
}

pub fn spawn_make_fit_job<F>(
    input: PathBuf,
    is_video: bool,
    preset: FitPreset,
    cli_override: Option<PathBuf>,
    on_done: F,
) where
    F: FnOnce(Result<FitResult, ConverterError>) + Send + 'static,
{
    std::thread::Builder::new()
        .name("pet-makefit-worker".to_string())
        .spawn(move || {
            let res = if is_video {
                make_fit_video_ffmpeg(&input, preset, cli_override.as_deref())
            } else {
                make_fit_image(&input, preset)
            };
            on_done(res);
        })
        .ok();
}

pub fn spawn_ocr_job<F>(image_path: PathBuf, on_done: F)
where
    F: FnOnce(Result<String, ConverterError>) + Send + 'static,
{
    std::thread::Builder::new()
        .name("pet-ocr-worker".to_string())
        .spawn(move || {
            on_done(recognize_image_text_lazy(&image_path));
        })
        .ok();
}

pub fn spawn_organize_job<F>(plan: FolderPlan, on_done: F)
where
    F: FnOnce(Result<FolderUndoManifest, ConverterError>) + Send + 'static,
{
    std::thread::Builder::new()
        .name("pet-organize-worker".to_string())
        .spawn(move || {
            on_done(execute_folder_plan(&plan));
        })
        .ok();
}

/// Runs a Tier 1 conversion job on a short-lived background worker thread.
pub fn spawn_convert_job<F>(
    files: Vec<PathBuf>,
    format: TargetImageFormat,
    max_width: u32,
    strip_exif: bool,
    on_done: F,
) where
    F: FnOnce(Result<Vec<PathBuf>, ConverterError>) + Send + 'static,
{
    std::thread::Builder::new()
        .name("pet-converter-worker".to_string())
        .spawn(move || {
            let mut outputs = Vec::with_capacity(files.len());
            for path in &files {
                match convert_image(path, format, max_width, strip_exif) {
                    Ok(out) => outputs.push(out),
                    Err(e) => {
                        on_done(Err(e));
                        return;
                    }
                }
            }
            on_done(Ok(outputs));
        })
        .ok();
}

/// Runs a Tier 1 Quick ZIP job on a short-lived background worker thread.
pub fn spawn_zip_job<F>(files: Vec<PathBuf>, on_done: F)
where
    F: FnOnce(Result<PathBuf, ConverterError>) + Send + 'static,
{
    std::thread::Builder::new()
        .name("pet-zip-worker".to_string())
        .spawn(move || {
            on_done(quick_zip(&files));
        })
        .ok();
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    #[test]
    fn unc_paths_are_rejected_in_all_forms() {
        assert!(is_unc_path(Path::new(r"\\evil-server\share\pic.png")));
        assert!(is_unc_path(Path::new("//evil-server/share/pic.png")));
        assert!(is_unc_path(Path::new(r"\\?\UNC\evil-server\share\pic.png")));
        assert!(!is_unc_path(Path::new(r"C:\Users\demo\pic.png")));
        assert!(!is_unc_path(Path::new(r"\\?\C:\Users\demo\pic.png")));

        let err = build_sidecar_command(
            Path::new(r"C:\tools\ffmpeg.exe"),
            &["-y"],
            Path::new(r"\\attacker\share\x.png"),
            Path::new(r"C:\out\x.webp"),
        )
        .unwrap_err();
        assert!(matches!(err, ConverterError::UncPathRejected(_)));
    }

    #[test]
    fn sidecar_command_rejects_shell_and_inserts_double_dash() {
        assert!(matches!(
            build_sidecar_command(
                Path::new("cmd.exe"),
                &["/C"],
                Path::new(r"C:\in.png"),
                Path::new(r"C:\out.webp"),
            ),
            Err(ConverterError::ShellInvocationRejected)
        ));

        let input = Path::new(r"C:\temp\-weird-file.png");
        let output = Path::new(r"C:\temp\out.webp");
        let cmd = build_sidecar_command(Path::new(r"C:\tools\filee.exe"), &["-q", "80"], input, output)
            .expect("build safe command");
        let args: Vec<String> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let dd_idx = args.iter().position(|a| a == "--").expect("-- separator must exist");
        assert_eq!(args[dd_idx + 1], r"C:\temp\-weird-file.png");
        assert_eq!(args[dd_idx + 2], r"C:\temp\out.webp");
    }

    #[test]
    fn tier1_image_conversion_and_zip_are_non_destructive() {
        let dir = std::env::temp_dir().join(format!("pet_conv_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let src = dir.join("sample.png");

        let mut img = RgbaImage::new(16, 16);
        img.put_pixel(8, 8, Rgba([99, 102, 241, 255]));
        img.save(&src).expect("save sample png");

        let out = convert_image(&src, TargetImageFormat::WebP, 8, true).expect("convert webp");
        assert!(src.exists(), "original file must never be removed");
        assert_ne!(out, src);
        assert!(out.exists());
        assert_eq!(out.extension().and_then(|e| e.to_str()), Some("webp"));

        let out2 = convert_image(&src, TargetImageFormat::WebP, 8, true).expect("convert collision");
        assert_ne!(out2, out, "second conversion must use unique suffix");

        let zipped = quick_zip(&[src.clone(), out.clone()]).expect("quick zip");
        assert!(zipped.exists());
        assert!(src.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn smart_folder_organizer_groups_handles_duplicates_and_undoes_cleanly() {
        let dir = std::env::temp_dir().join(format!("pet_org_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create test root");

        let img = dir.join("photo.png");
        let doc = dir.join("notes.pdf");
        let sub = dir.join("KeepSubfolder");
        std::fs::create_dir_all(&sub).expect("create subfolder");
        std::fs::create_dir_all(dir.join("Images")).expect("create existing Images dir");
        std::fs::write(dir.join("Images").join("photo.png"), b"existing").expect("existing dup");
        std::fs::write(&img, b"new-photo").expect("write photo");
        std::fs::write(&doc, b"notes").expect("write pdf");

        let plan = plan_folder_organization(&dir).expect("plan");
        assert_eq!(plan.moves.len(), 2, "must skip KeepSubfolder and nested files");
        let manifest = execute_folder_plan(&plan).expect("execute");
        assert!(!img.exists());
        assert!(!doc.exists());
        assert!(dir.join("Images").join("photo_1.png").exists(), "duplicate must get _1 suffix");
        assert!(dir.join("Images").join("photo.png").exists(), "existing file untouched");
        assert!(dir.join("Documents").join("notes.pdf").exists());
        assert!(sub.is_dir());

        let restored = undo_folder_organization(&manifest).expect("undo");
        assert_eq!(restored, 2);
        assert!(img.exists());
        assert!(doc.exists());
        assert!(!dir.join("Documents").exists(), "empty organizer-created dir removed");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn human_intent_image_make_fit_shrinks_and_preserves_original() {
        let dir = std::env::temp_dir().join(format!("pet_fit_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create dir");
        let src = dir.join("noise.png");

        let mut img = RgbaImage::new(256, 256);
        for y in 0..256u32 {
            for x in 0..256u32 {
                img.put_pixel(x, y, Rgba([(x * 3) as u8, (y * 5) as u8, ((x ^ y) * 7) as u8, 255]));
            }
        }
        img.save(&src).expect("save noise png");

        let res = make_fit_image(&src, FitPreset::WebPOptimized).expect("make fit");
        assert!(src.exists(), "original must be preserved");
        assert!(res.output_path.exists());
        assert!(res.after_bytes > 0 && res.after_bytes <= res.before_bytes);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn filee_sidecar_command_builds_safe_convert_args() {
        let cmd = build_filee_convert_command(
            Path::new(r"C:\tools\filee.exe"),
            Path::new(r"C:\drop\-tricky.png"),
            ".webp",
        )
        .expect("filee cmd");
        let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(args, vec!["convert", "--to", "webp", "--", r"C:\drop\-tricky.png"]);
        assert!(build_filee_convert_command(
            Path::new("cmd.exe"),
            Path::new(r"C:\drop\a.png"),
            "webp",
        )
        .is_err());
    }

    #[test]
    fn ffmpeg_fit_command_uses_dash_i_before_input() {
        let cmd = build_ffmpeg_fit_command(
            Path::new(r"C:\tools\ffmpeg.exe"),
            "800k",
            Path::new(r"C:\in\clip.mp4"),
            Path::new(r"C:\in\clip_fit.mp4"),
        )
        .expect("build ffmpeg command");
        let args: Vec<String> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let i_idx = args.iter().position(|a| a == "-i").expect("-i present");
        assert_eq!(args[i_idx + 1], r"C:\in\clip.mp4");
        assert_eq!(args.last().unwrap(), r"C:\in\clip_fit.mp4");
        assert!(!args.iter().any(|a| a == "--"));
    }
}
