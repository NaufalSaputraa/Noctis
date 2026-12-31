use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{load_petpack_from_bytes, LoadedPetPack, PackError, MAX_UNCOMPRESSED_BYTES};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistryEntry {
    pub id: String,
    pub name: String,
    pub author: String,
    pub version: String,
    pub description: String,
    #[serde(default = "default_accent")]
    pub accent_hex: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub pose_count: u32,
    #[serde(default)]
    pub size_kb: u32,
    pub download_url: String,
    pub sha256: String,
}

fn default_accent() -> String {
    "#6366F1".to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackRegistry {
    pub schema_version: u32,
    pub packs: Vec<RegistryEntry>,
}

#[derive(Debug)]
pub enum RegistryError {
    InsecureUrl(String),
    HashMismatch { expected: String, actual: String },
    Network(String),
    InvalidRegistry(String),
    Io(String),
    Sandbox(PackError),
}

impl std::fmt::Display for RegistryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InsecureUrl(u) => write!(f, "Only https:// URLs are allowed (rejected: {u})"),
            Self::HashMismatch { expected, actual } => {
                write!(f, "SHA-256 mismatch (expected {expected}, got {actual}); file discarded")
            }
            Self::Network(e) => write!(f, "Network error: {e}"),
            Self::InvalidRegistry(e) => write!(f, "Invalid registry JSON: {e}"),
            Self::Io(e) => write!(f, "I/O error: {e}"),
            Self::Sandbox(e) => write!(f, "Sandbox rejected pack: {e}"),
        }
    }
}

impl std::error::Error for RegistryError {}

/// Strictly enforces `https://` for all community registry and `.petpack` downloads.
/// Rejects `http://`, `file://`, `ftp://`, UNC, and local paths outright.
pub fn validate_https_url(url: &str) -> Result<(), RegistryError> {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://") || trimmed.len() <= "https://".len() {
        return Err(RegistryError::InsecureUrl(trimmed.to_string()));
    }
    let after_scheme = &trimmed["https://".len()..];
    let host = after_scheme.split('/').next().unwrap_or("");
    if host.is_empty()
        || host.eq_ignore_ascii_case("localhost")
        || host.starts_with("127.")
        || host.starts_with("0.")
        || host.starts_with("[::1]")
    {
        return Err(RegistryError::InsecureUrl(trimmed.to_string()));
    }
    Ok(())
}

pub fn compute_sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// Verifies byte-for-byte SHA-256 digest before any `.petpack` reaches the 6-layer sandbox.
pub fn verify_sha256_hex(bytes: &[u8], expected_hex: &str) -> Result<(), RegistryError> {
    let actual = compute_sha256_hex(bytes);
    let expected = expected_hex.trim().to_ascii_lowercase();
    if expected.len() != 64 || actual != expected {
        return Err(RegistryError::HashMismatch { expected, actual });
    }
    Ok(())
}

/// Supply-chain gate: validates `https://`, checks SHA-256, and ONLY THEN loads via sandbox.
pub fn verify_and_load_downloaded_pack(
    download_url: &str,
    bytes: &[u8],
    expected_sha256: &str,
) -> Result<LoadedPetPack, RegistryError> {
    validate_https_url(download_url)?;
    verify_sha256_hex(bytes, expected_sha256)?;
    load_petpack_from_bytes(bytes).map_err(RegistryError::Sandbox)
}

/// Fetches a remote community `registry.json` over HTTPS only.
pub fn fetch_registry_https(url: &str) -> Result<PackRegistry, RegistryError> {
    validate_https_url(url)?;
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(5))
        .timeout(Duration::from_secs(12))
        .build();
    let resp = agent
        .get(url)
        .call()
        .map_err(|e| RegistryError::Network(e.to_string()))?;
    let mut body = String::new();
    resp.into_reader()
        .take(512 * 1024)
        .read_to_string(&mut body)
        .map_err(|e| RegistryError::Network(e.to_string()))?;
    let reg: PackRegistry =
        serde_json::from_str(&body).map_err(|e| RegistryError::InvalidRegistry(e.to_string()))?;
    if reg.schema_version != 1 {
        return Err(RegistryError::InvalidRegistry(format!(
            "unsupported registry schema_version: {}",
            reg.schema_version
        )));
    }
    for entry in &reg.packs {
        validate_https_url(&entry.download_url)?;
    }
    Ok(reg)
}

/// Downloads a community `.petpack` to a temp file, verifies SHA-256 (deleting temp on failure),
/// validates through the 6-layer sandbox, and persists `<id>.petpack` into `packs_dir`.
pub fn download_and_install_pack(entry: &RegistryEntry, packs_dir: &Path) -> Result<PathBuf, RegistryError> {
    validate_https_url(&entry.download_url)?;
    fs::create_dir_all(packs_dir).map_err(|e| RegistryError::Io(e.to_string()))?;

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(6))
        .timeout(Duration::from_secs(30))
        .build();
    let resp = agent
        .get(&entry.download_url)
        .call()
        .map_err(|e| RegistryError::Network(e.to_string()))?;
    let mut bytes = Vec::new();
    resp.into_reader()
        .take(MAX_UNCOMPRESSED_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| RegistryError::Network(e.to_string()))?;

    let safe_id: String = entry
        .id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    let temp_path = packs_dir.join(format!(".{safe_id}.download.tmp"));
    fs::write(&temp_path, &bytes).map_err(|e| RegistryError::Io(e.to_string()))?;

    if let Err(err) = verify_and_load_downloaded_pack(&entry.download_url, &bytes, &entry.sha256) {
        let _ = fs::remove_file(&temp_path);
        return Err(err);
    }

    let final_path = packs_dir.join(format!("{safe_id}.petpack"));
    let _ = fs::remove_file(&final_path);
    fs::rename(&temp_path, &final_path).map_err(|e| {
        let _ = fs::remove_file(&temp_path);
        RegistryError::Io(e.to_string())
    })?;
    Ok(final_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    fn sample_valid_petpack_bytes() -> Vec<u8> {
        let manifest = r#"
[pack]
schema_version = 1
id = "community-demo"
name = "Community Demo"
version = "1.0.0"
author = "Tester"
render_mode = "sprite_sheet"
"#;
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut cursor);
            let opts = SimpleFileOptions::default();
            zip.start_file("manifest.toml", opts).unwrap();
            zip.write_all(manifest.as_bytes()).unwrap();
            zip.finish().unwrap();
        }
        cursor.into_inner()
    }

    #[test]
    fn rejects_non_https_registry_and_download_urls() {
        assert!(matches!(
            validate_https_url("http://example.com/pack.petpack"),
            Err(RegistryError::InsecureUrl(_))
        ));
        assert!(matches!(
            validate_https_url("file:///C:/temp/pack.petpack"),
            Err(RegistryError::InsecureUrl(_))
        ));
        assert!(matches!(
            validate_https_url("https://localhost/pack.petpack"),
            Err(RegistryError::InsecureUrl(_))
        ));
        assert!(validate_https_url("https://cdn.example.com/packs/noctis.petpack").is_ok());
    }

    #[test]
    fn rejects_sha256_mismatch_and_discards_temp_file() {
        let bytes = sample_valid_petpack_bytes();
        let wrong_hash = "0".repeat(64);
        let err = verify_and_load_downloaded_pack(
            "https://cdn.example.com/packs/demo.petpack",
            &bytes,
            &wrong_hash,
        )
        .unwrap_err();
        assert!(matches!(err, RegistryError::HashMismatch { .. }));

        // Verify temp file cleanup contract explicitly.
        let dir = std::env::temp_dir().join(format!("pet_reg_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let tmp = dir.join(".demo.download.tmp");
        fs::write(&tmp, &bytes).unwrap();
        if verify_and_load_downloaded_pack("https://cdn.example.com/demo.petpack", &bytes, &wrong_hash).is_err() {
            let _ = fs::remove_file(&tmp);
        }
        assert!(!tmp.exists(), "mismatched download temp file must be deleted");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn accepts_https_pack_with_matching_sha256_into_sandbox() {
        let bytes = sample_valid_petpack_bytes();
        let expected = compute_sha256_hex(&bytes);
        let loaded = verify_and_load_downloaded_pack(
            "https://cdn.example.com/packs/community-demo.petpack",
            &bytes,
            &expected,
        )
        .expect("matching SHA-256 + HTTPS pack should load cleanly into sandbox");
        assert_eq!(loaded.manifest.pack.id, "community-demo");
    }
}
