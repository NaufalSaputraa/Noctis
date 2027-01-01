use std::collections::BTreeMap;
use std::fs;
use std::io::{Cursor, Read};
use std::path::Path;

use resvg::usvg;
use zip::ZipArchive;

use crate::manifest::{PackManifest, PACK_SCHEMA_VERSION};

pub const MAX_UNCOMPRESSED_BYTES: u64 = 15 * 1024 * 1024; // 15 MB
pub const MAX_FILE_COUNT: usize = 150;
pub const MAX_COMPRESSION_RATIO: u64 = 50;
pub const MAX_IMAGE_DIM: u32 = 2048;
/// Cap on total decoded sprite pixels across a pack (~128 MiB RGBA worst
/// case). Per-image dimension caps alone allow 24 x 2048x2048 textures.
pub const MAX_TOTAL_IMAGE_PIXELS: u64 = 32 * 1024 * 1024;
/// A .petpack larger than this cannot be valid (uncompressed cap is 15 MiB).
pub const MAX_PACK_FILE_BYTES: u64 = MAX_UNCOMPRESSED_BYTES + 1024 * 1024;

const ALLOWED_EXTENSIONS: &[&str] = &["toml", "png", "svg", "ogg", "wav", "txt"];
const WINDOWS_RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

#[derive(Debug)]
pub enum PackError {
    ForbiddenExtension(String),
    PathTraversal(String),
    SymlinkRejected(String),
    ReservedFileName(String),
    AlternateDataStream(String),
    TooManyFiles(usize),
    SizeLimitExceeded,
    CompressionRatioExceeded(String),
    InvalidMagicBytes(String),
    ImageTooLarge(String),
    UnsafeSvg(String),
    InvalidManifest(String),
    UnsupportedSchemaVersion(u32),
    UnsafeXml(String),
    MissingManifest,
    Io(std::io::Error),
    Zip(zip::result::ZipError),
}

impl std::fmt::Display for PackError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ForbiddenExtension(p) => write!(f, "forbidden extension in pack: {p}"),
            Self::PathTraversal(p) => write!(f, "path traversal rejected: {p}"),
            Self::SymlinkRejected(p) => write!(f, "symlink rejected: {p}"),
            Self::ReservedFileName(p) => write!(f, "Windows reserved filename rejected: {p}"),
            Self::AlternateDataStream(p) => write!(f, "NTFS ADS rejected: {p}"),
            Self::TooManyFiles(n) => write!(f, "too many files in pack: {n} > {MAX_FILE_COUNT}"),
            Self::SizeLimitExceeded => write!(f, "pack uncompressed size exceeds {MAX_UNCOMPRESSED_BYTES} bytes"),
            Self::CompressionRatioExceeded(p) => write!(f, "compression ratio > {MAX_COMPRESSION_RATIO}:1 in {p}"),
            Self::InvalidMagicBytes(p) => write!(f, "invalid binary magic bytes in {p}"),
            Self::ImageTooLarge(p) => write!(f, "image exceeds {MAX_IMAGE_DIM}x{MAX_IMAGE_DIM} in {p}"),
            Self::UnsafeSvg(p) => write!(f, "unsafe SVG content rejected in {p}"),
            Self::InvalidManifest(e) => write!(f, "invalid manifest.toml: {e}"),
            Self::UnsupportedSchemaVersion(v) => write!(f, "unsupported schema_version: {v}"),
            Self::UnsafeXml(e) => write!(f, "unsafe XML rejected: {e}"),
            Self::MissingManifest => write!(f, "manifest.toml is missing from .petpack"),
            Self::Io(e) => write!(f, "IO error: {e}"),
            Self::Zip(e) => write!(f, "ZIP error: {e}"),
        }
    }
}

impl std::error::Error for PackError {}

impl From<std::io::Error> for PackError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<zip::result::ZipError> for PackError {
    fn from(e: zip::result::ZipError) -> Self {
        Self::Zip(e)
    }
}

#[derive(Debug, Clone)]
pub struct LoadedPetPack {
    pub manifest: PackManifest,
    pub assets: BTreeMap<String, Vec<u8>>,
}

#[derive(Debug)]
pub enum PackLoadOutcome {
    Loaded(Box<LoadedPetPack>),
    FallbackDefault { reason: String },
}

/// Validates a `.petpack` archive entry path against Layers 1 & 2 of the security sandbox.
/// Returns the normalized forward-slash path for valid files.
pub fn validate_entry_path(raw: &str) -> Result<String, PackError> {
    if raw.is_empty() || raw.contains('\0') {
        return Err(PackError::PathTraversal(raw.to_string()));
    }
    // Reject any colon (blocks both Windows drive letters like `C:` and NTFS Alternate Data Streams `a:b.png`).
    if raw.contains(':') {
        let is_drive = raw.len() >= 2
            && raw.as_bytes()[0].is_ascii_alphabetic()
            && raw.as_bytes()[1] == b':';
        if is_drive {
            return Err(PackError::PathTraversal(raw.to_string()));
        }
        return Err(PackError::AlternateDataStream(raw.to_string()));
    }
    if raw.starts_with('/') || raw.starts_with('\\') {
        return Err(PackError::PathTraversal(raw.to_string()));
    }

    let normalized = raw.replace('\\', "/");
    let parts: Vec<&str> = normalized.split('/').collect();
    for part in &parts {
        if part.is_empty() || *part == "." || *part == ".." {
            return Err(PackError::PathTraversal(raw.to_string()));
        }
        // Windows strips trailing dots/spaces and forbids these characters;
        // accepting them creates name-aliasing if a pack is ever extracted.
        if part.ends_with('.')
            || part.ends_with(' ')
            || part.chars().any(|c| matches!(c, '<' | '>' | '"' | '|' | '?' | '*' ) || (c as u32) < 0x20)
        {
            return Err(PackError::PathTraversal(raw.to_string()));
        }
        // Check Windows reserved device names (ignoring extension after first dot).
        let stem = part.split('.').next().unwrap_or(part).trim_end();
        if WINDOWS_RESERVED_NAMES
            .iter()
            .any(|res| res.eq_ignore_ascii_case(stem))
        {
            return Err(PackError::ReservedFileName(raw.to_string()));
        }
    }

    let file_name = parts.last().copied().unwrap_or("");
    let ext = Path::new(file_name)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    if !ALLOWED_EXTENSIONS.contains(&ext.as_str()) {
        return Err(PackError::ForbiddenExtension(raw.to_string()));
    }

    Ok(normalized)
}

/// Validates binary magic headers, dimensions (`<= 2048x2048`), and safe SVG subset (Layers 4 & 5).
pub fn validate_asset_bytes(normalized_path: &str, bytes: &[u8]) -> Result<(), PackError> {
    let ext = Path::new(normalized_path)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "png" => validate_png(normalized_path, bytes),
        "svg" => validate_svg(normalized_path, bytes),
        "wav" => {
            if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
                return Err(PackError::InvalidMagicBytes(normalized_path.to_string()));
            }
            Ok(())
        }
        "ogg" => {
            if bytes.len() < 4 || &bytes[0..4] != b"OggS" {
                return Err(PackError::InvalidMagicBytes(normalized_path.to_string()));
            }
            Ok(())
        }
        "toml" | "txt" => Ok(()),
        _ => Err(PackError::ForbiddenExtension(normalized_path.to_string())),
    }
}


fn png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let decoder = png::Decoder::new(Cursor::new(bytes));
    let reader = decoder.read_info().ok()?;
    let info = reader.info();
    Some((info.width, info.height))
}

pub fn validate_png(path: &str, bytes: &[u8]) -> Result<(), PackError> {
    const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
    if bytes.len() < 8 || &bytes[0..8] != PNG_MAGIC {
        return Err(PackError::InvalidMagicBytes(path.to_string()));
    }
    let decoder = png::Decoder::new(Cursor::new(bytes));
    let reader = decoder
        .read_info()
        .map_err(|_| PackError::InvalidMagicBytes(path.to_string()))?;
    let info = reader.info();
    if info.width == 0
        || info.height == 0
        || info.width > MAX_IMAGE_DIM
        || info.height > MAX_IMAGE_DIM
    {
        return Err(PackError::ImageTooLarge(path.to_string()));
    }
    Ok(())
}

fn validate_svg(path: &str, bytes: &[u8]) -> Result<(), PackError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| PackError::UnsafeSvg(path.to_string()))?
        .to_ascii_lowercase();

    // Reject script tags, event handlers, javascript URIs, and external resource fetches.
    let forbidden_tokens = [
        "<script",
        "javascript:",
        "vbscript:",
        "http://",
        "https://",
        "file://",
        "onload=",
        "onclick=",
        "onerror=",
        "onmouseover=",
        "foreignobject",
    ];
    for token in forbidden_tokens {
        // Allow standard SVG XML namespace declarations only.
        let is_forbidden = if token == "http://" {
            text.replace("http://www.w3.org/2000/svg", "")
                .replace("http://www.w3.org/1999/xlink", "")
                .contains("http://")
        } else {
            text.contains(token)
        };
        if is_forbidden {
            return Err(PackError::UnsafeSvg(path.to_string()));
        }
    }

    let options = usvg::Options::default();
    let tree = usvg::Tree::from_data(bytes, &options)
        .map_err(|_| PackError::UnsafeSvg(path.to_string()))?;
    let size = tree.size();
    if size.width() > MAX_IMAGE_DIM as f32 || size.height() > MAX_IMAGE_DIM as f32 {
        return Err(PackError::ImageTooLarge(path.to_string()));
    }
    Ok(())
}

/// Loads and validates a `.petpack` ZIP archive strictly in-memory through all 6 sandbox layers.
pub fn load_petpack_from_bytes(bytes: &[u8]) -> Result<LoadedPetPack, PackError> {
    let mut archive = ZipArchive::new(Cursor::new(bytes))?;
    if archive.len() > MAX_FILE_COUNT {
        return Err(PackError::TooManyFiles(archive.len()));
    }

    let mut total_uncompressed: u64 = 0;
    let mut total_image_pixels: u64 = 0;
    let mut assets: BTreeMap<String, Vec<u8>> = BTreeMap::new();

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let raw_name = entry.name().to_string();

        // Reject Unix symlinks stored inside ZIP archives.
        if let Some(mode) = entry.unix_mode() {
            if (mode & 0o170000) == 0o120000 {
                return Err(PackError::SymlinkRejected(raw_name));
            }
        }

        if entry.is_dir() {
            // Still sanitize directory names against traversal/reserved names.
            let trimmed = raw_name.trim_end_matches(['/', '\\']);
            if trimmed.contains("..") || trimmed.contains(':') || trimmed.starts_with('/') {
                return Err(PackError::PathTraversal(raw_name));
            }
            continue;
        }

        let normalized = validate_entry_path(&raw_name)?;
        let compressed_size = entry.compressed_size().max(1);
        let declared_size = entry.size();
        if declared_size > 1024 && (declared_size / compressed_size) > MAX_COMPRESSION_RATIO {
            return Err(PackError::CompressionRatioExceeded(normalized));
        }

        let remaining = MAX_UNCOMPRESSED_BYTES.saturating_sub(total_uncompressed);
        let mut buf = Vec::new();
        entry
            .by_ref()
            .take(remaining + 1)
            .read_to_end(&mut buf)?;

        let actual_size = buf.len() as u64;
        if actual_size > remaining {
            return Err(PackError::SizeLimitExceeded);
        }
        if actual_size > 1024 && (actual_size / compressed_size) > MAX_COMPRESSION_RATIO {
            return Err(PackError::CompressionRatioExceeded(normalized));
        }
        total_uncompressed += actual_size;

        validate_asset_bytes(&normalized, &buf)?;
        if normalized.to_ascii_lowercase().ends_with(".png") {
            if let Some((w, h)) = png_dimensions(&buf) {
                total_image_pixels = total_image_pixels.saturating_add(u64::from(w) * u64::from(h));
                if total_image_pixels > MAX_TOTAL_IMAGE_PIXELS {
                    return Err(PackError::ImageTooLarge(normalized));
                }
            }
        }
        // Duplicate (or case-variant) entries must not silently overwrite
        // an earlier manifest/asset: last-wins is an impersonation vector.
        let key = normalized.to_ascii_lowercase();
        if assets.keys().any(|k| k.to_ascii_lowercase() == key) {
            return Err(PackError::PathTraversal(format!(
                "duplicate entry in pack: {normalized}"
            )));
        }
        assets.insert(normalized, buf);
    }

    let manifest_bytes = assets
        .get("manifest.toml")
        .ok_or(PackError::MissingManifest)?;
    let manifest_str = std::str::from_utf8(manifest_bytes)
        .map_err(|e| PackError::InvalidManifest(e.to_string()))?;
    let manifest: PackManifest =
        toml::from_str(manifest_str).map_err(|e| PackError::InvalidManifest(e.to_string()))?;

    if manifest.pack.schema_version != PACK_SCHEMA_VERSION {
        return Err(PackError::UnsupportedSchemaVersion(
            manifest.pack.schema_version,
        ));
    }

    Ok(LoadedPetPack { manifest, assets })
}

/// Safe entrypoint that logs errors and falls back to the built-in default pet on any failure.
pub fn load_petpack_or_fallback(path: &Path) -> PackLoadOutcome {
    // Never read an unbounded local file into RAM before the sandbox runs.
    let read_capped = (|| -> Result<Vec<u8>, PackError> {
        let file = fs::File::open(path)?;
        let mut buf = Vec::new();
        file.take(MAX_PACK_FILE_BYTES + 1).read_to_end(&mut buf)?;
        if buf.len() as u64 > MAX_PACK_FILE_BYTES {
            return Err(PackError::SizeLimitExceeded);
        }
        Ok(buf)
    })();
    match read_capped.and_then(|b| load_petpack_from_bytes(&b)) {
        Ok(pack) => PackLoadOutcome::Loaded(Box::new(pack)),
        Err(err) => {
            let reason = err.to_string();
            tracing::warn!("Falling back to default pet (failed to load {:?}): {reason}", path);
            PackLoadOutcome::FallbackDefault { reason }
        }
    }
}
