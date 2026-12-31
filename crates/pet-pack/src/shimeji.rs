use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;

use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

use crate::manifest::{PackManifest, PackMeta, RenderMode, StateSpec, PACK_SCHEMA_VERSION};
use crate::sandbox::{
    validate_png, PackError, MAX_COMPRESSION_RATIO, MAX_UNCOMPRESSED_BYTES,
};

/// Safely parses Shimeji `conf/actions.xml` using `roxmltree` while explicitly rejecting
/// `<!DOCTYPE` / `<!ENTITY` declarations (immune to XXE and Billion Laughs expansion DoS).
pub fn parse_shimeji_actions_xml(xml: &str) -> Result<Vec<String>, PackError> {
    let upper = xml.to_ascii_uppercase();
    if upper.contains("<!DOCTYPE") || upper.contains("<!ENTITY") {
        return Err(PackError::UnsafeXml(
            "DOCTYPE/ENTITY declarations are forbidden".to_string(),
        ));
    }
    let doc = roxmltree::Document::parse(xml)
        .map_err(|e| PackError::UnsafeXml(e.to_string()))?;

    let mut actions = Vec::new();
    for node in doc.descendants() {
        if node.has_tag_name("Action") {
            if let Some(name) = node.attribute("Name") {
                actions.push(name.to_string());
            }
        }
    }
    Ok(actions)
}

/// Validates a raw archive entry path inside a Shimeji `.zip` against traversal,
/// drive letters, absolute paths, and NTFS alternate data streams.
fn sanitize_zip_rel_path(raw: &str) -> Result<String, PackError> {
    if raw.is_empty() || raw.contains('\0') {
        return Err(PackError::PathTraversal(raw.to_string()));
    }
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
    for part in normalized.split('/') {
        if part == ".." {
            return Err(PackError::PathTraversal(raw.to_string()));
        }
    }
    Ok(normalized)
}

/// Returns `Some("shime12.png")` when a path ends with `shime<1..=46>.png` (case-insensitive).
fn match_shime_png_name(normalized_path: &str) -> Option<String> {
    let fname = normalized_path.rsplit('/').next()?;
    let lower = fname.to_ascii_lowercase();
    let num_str = lower.strip_prefix("shime")?.strip_suffix(".png")?;
    let idx: u32 = num_str.parse().ok()?;
    if (1..=46).contains(&idx) {
        Some(format!("shime{idx}.png"))
    } else {
        None
    }
}

fn find_shime_pngs_recursive(dir: &Path, poses: &mut BTreeMap<String, Vec<u8>>) -> Result<(), PackError> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            find_shime_pngs_recursive(&path, poses)?;
        } else if let Some(fname) = path.file_name().and_then(|s| s.to_str()) {
            if let Some(canonical) = match_shime_png_name(fname) {
                let key = format!("layers/{canonical}");
                if let std::collections::btree_map::Entry::Vacant(e) = poses.entry(key) {
                    let bytes = fs::read(&path)?;
                    validate_png(&canonical, &bytes)?;
                    e.insert(bytes);
                }
            }
        }
    }
    Ok(())
}

/// Converts a local Shimeji folder (supporting both `img/shime*.png` and nested
/// `img/<subdir>/shime*.png`, plus optional `conf/actions.xml`) into a validated `.petpack`.
pub fn import_shimeji_dir(
    src_dir: &Path,
    out_petpack: &Path,
    pack_id: &str,
) -> Result<PackManifest, PackError> {
    let actions_xml = src_dir.join("conf").join("actions.xml");
    if actions_xml.exists() {
        let raw_xml = fs::read_to_string(&actions_xml)?;
        let _ = parse_shimeji_actions_xml(&raw_xml)?;
    }

    let img_dir = src_dir.join("img");
    let mut poses: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    if img_dir.exists() {
        find_shime_pngs_recursive(&img_dir, &mut poses)?;
    } else {
        find_shime_pngs_recursive(src_dir, &mut poses)?;
    }

    if poses.is_empty() {
        return Err(PackError::InvalidManifest(
            "no shime1.png..shime46.png sprites found in folder".to_string(),
        ));
    }

    build_shimeji_petpack(&poses, pack_id, out_petpack)
}

/// Directly imports a Shimeji `.zip` downloaded from the web into a sandbox-validated `.petpack`.
///
/// Enforces:
/// - Anti Zip-Slip / drive letter / absolute path / ADS / symlink rejection on every entry.
/// - Streaming uncompressed size limit (`MAX_UNCOMPRESSED_BYTES = 15 MB`) and compression ratio (`<= 50:1`).
/// - Safe `roxmltree` XXE / Billion-Laughs validation on any `actions.xml`.
/// - Extracts and validates ONLY `shime1.png`–`shime46.png` (ignores `.jar`, `.properties`, etc.).
pub fn import_shimeji_zip(
    src_zip: &Path,
    out_petpack: &Path,
    pack_id: &str,
) -> Result<PackManifest, PackError> {
    let file = File::open(src_zip)?;
    let mut archive = ZipArchive::new(file)?;
    let mut poses: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut total_uncompressed: u64 = 0;

    for i in 0..archive.len() {
        let entry = archive.by_index(i)?;
        let raw_name = entry.name().to_string();

        // Reject symlinks unconditionally.
        if let Some(mode) = entry.unix_mode() {
            if (mode & 0o170000) == 0o120000 {
                return Err(PackError::SymlinkRejected(raw_name));
            }
        }

        let normalized = sanitize_zip_rel_path(&raw_name)?;
        if entry.is_dir() {
            continue;
        }

        let lower = normalized.to_ascii_lowercase();
        let is_actions_xml = lower.ends_with("/actions.xml") || lower == "actions.xml";
        let shime_name = match_shime_png_name(&normalized);
        if !is_actions_xml && shime_name.is_none() {
            // Safely ignore executable/non-sprite files (.jar, .properties, docs) inside web Shimeji zips.
            continue;
        }

        let compressed = entry.compressed_size().max(1);
        let declared = entry.size();
        if declared > MAX_UNCOMPRESSED_BYTES || declared / compressed > MAX_COMPRESSION_RATIO {
            return Err(PackError::CompressionRatioExceeded(normalized));
        }

        let remaining = MAX_UNCOMPRESSED_BYTES.saturating_sub(total_uncompressed);
        let mut buf = Vec::new();
        entry
            .take(remaining.saturating_add(1))
            .read_to_end(&mut buf)?;
        if buf.len() as u64 > remaining {
            return Err(PackError::SizeLimitExceeded);
        }
        if (buf.len() as u64) / compressed > MAX_COMPRESSION_RATIO {
            return Err(PackError::CompressionRatioExceeded(normalized));
        }
        total_uncompressed = total_uncompressed.saturating_add(buf.len() as u64);

        if is_actions_xml {
            let xml = std::str::from_utf8(&buf)
                .map_err(|_| PackError::UnsafeXml("invalid UTF-8 in actions.xml".to_string()))?;
            let _ = parse_shimeji_actions_xml(xml)?;
        } else if let Some(canonical) = shime_name {
            let key = format!("layers/{canonical}");
            if let std::collections::btree_map::Entry::Vacant(e) = poses.entry(key) {
                validate_png(&canonical, &buf)?;
                e.insert(buf);
            }
        }
    }

    if poses.is_empty() {
        return Err(PackError::InvalidManifest(
            "no shime1.png..shime46.png sprites found in Shimeji archive".to_string(),
        ));
    }

    build_shimeji_petpack(&poses, pack_id, out_petpack)
}

fn first_present(poses: &BTreeMap<String, Vec<u8>>, candidates: &[&str]) -> Option<String> {
    for name in candidates {
        let key = format!("layers/{name}");
        if poses.contains_key(&key) {
            return Some(key);
        }
    }
    None
}

fn build_shimeji_petpack(
    poses: &BTreeMap<String, Vec<u8>>,
    pack_id: &str,
    out_petpack: &Path,
) -> Result<PackManifest, PackError> {
    let mut states = BTreeMap::new();
    let mappings: &[(&str, &[&str], u32)] = &[
        ("idle", &["shime1.png"], 4),
        ("walk_1", &["shime2.png", "shime1.png"], 8),
        ("walk_2", &["shime3.png", "shime2.png", "shime1.png"], 8),
        ("walk", &["shime2.png", "shime1.png"], 8),
        ("fall", &["shime4.png", "shime1.png"], 12),
        ("coyote_shock", &["shime4.png", "shime1.png"], 12),
        (
            "dragged",
            &[
                "shime5.png",
                "shime6.png",
                "shime7.png",
                "shime8.png",
                "shime9.png",
                "shime10.png",
                "shime4.png",
            ],
            12,
        ),
        ("perch", &["shime11.png", "shime1.png"], 4),
        ("sleep", &["shime18.png", "shime12.png", "shime13.png", "shime11.png"], 2),
        ("petted", &["shime19.png", "shime20.png", "shime1.png"], 8),
        ("holding", &["shime26.png", "shime1.png"], 8),
    ];

    for (state_name, candidates, fps) in mappings {
        if let Some(body) = first_present(poses, candidates) {
            states.insert(
                (*state_name).to_string(),
                StateSpec {
                    body: Some(body),
                    fps: *fps,
                    loop_anim: true,
                    ..StateSpec::default()
                },
            );
        }
    }

    let manifest = PackManifest {
        pack: PackMeta {
            schema_version: PACK_SCHEMA_VERSION,
            id: pack_id.to_string(),
            name: format!("Imported Shimeji ({pack_id})"),
            author: "Shimeji Import".to_string(),
            version: "1.0.0".to_string(),
            render_mode: RenderMode::SpriteSheet,
            license: "User-Provided".to_string(),
            description: "Imported locally from Shimeji archive/folder.".to_string(),
        },
        canvas: Default::default(),
        physics: Default::default(),
        rig: Default::default(),
        props: BTreeMap::new(),
        states,
        audio: Default::default(),
    };

    let manifest_toml = toml::to_string_pretty(&manifest)
        .map_err(|e| PackError::InvalidManifest(e.to_string()))?;

    if let Some(parent) = out_petpack.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let file = File::create(out_petpack)?;
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

    zip.start_file("manifest.toml", opts)?;
    zip.write_all(manifest_toml.as_bytes())?;

    if let Some(preview) = poses
        .get("layers/shime1.png")
        .or_else(|| poses.values().next())
    {
        zip.start_file("preview.png", opts)?;
        zip.write_all(preview)?;
    }
    for (entry_path, data) in poses {
        zip.start_file(entry_path, opts)?;
        zip.write_all(data)?;
    }
    zip.finish()?;

    Ok(manifest)
}
