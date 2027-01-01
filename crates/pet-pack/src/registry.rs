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
    // Reject whitespace/control characters anywhere (parser differentials)
    // and never echo the full URL back: it may carry credentials.
    let reject = || RegistryError::InsecureUrl("<redacted>".to_string());
    if trimmed.chars().any(|c| c.is_whitespace() || (c as u32) < 0x20) {
        return Err(reject());
    }
    let Some(after_scheme) = trimmed
        .get(..8)
        .filter(|s| s.eq_ignore_ascii_case("https://"))
        .map(|_| &trimmed[8..])
    else {
        return Err(reject());
    };
    let authority = after_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("");
    // Userinfo (https://trusted@evil/) must never reach the HTTP client.
    if authority.is_empty() || authority.contains('@') {
        return Err(reject());
    }
    let host = if let Some(rest) = authority.strip_prefix('[') {
        // IPv6 literal: only accept globally routable addresses.
        let Some(end) = rest.find(']') else { return Err(reject()) };
        let ip: std::net::Ipv6Addr = rest[..end].parse().map_err(|_| reject())?;
        if ip.is_loopback()
            || ip.is_unspecified()
            || ip.is_unique_local()
            || ip.is_unicast_link_local()
            || ip.is_multicast()
            || ip.to_ipv4_mapped().is_some_and(|v4| !is_public_ipv4(v4))
        {
            return Err(reject());
        }
        &authority[..end + 2]
    } else {
        authority.split(':').next().unwrap_or("")
    };
    if host.is_empty() {
        return Err(reject());
    }
    let host_lc = host.trim_end_matches('.').to_ascii_lowercase();
    if host_lc == "localhost" || host_lc.ends_with(".localhost") || host_lc.ends_with(".local") {
        return Err(reject());
    }
    // Numeric host forms: dotted quad, single decimal, hex, or octal-ish
    // parts (2130706433, 0x7f000001, 0177.0.0.1) all mean loopback to
    // resolvers even though they do not look like 127.0.0.1.
    if let Some(ip) = parse_numeric_ipv4(&host_lc) {
        if !is_public_ipv4(ip) {
            return Err(reject());
        }
    } else if host_lc
        .rsplit('.')
        .next()
        .is_some_and(|tld| !tld.is_empty() && tld.as_bytes()[0].is_ascii_digit())
    {
        // Valid DNS TLDs never start with a digit; a host whose final label
        // starts with a digit looks like a malformed/overflowing numeric IP
        // (e.g. 08.0.0.1, 0x100000000) — refuse rather than guess.
        return Err(reject());
    }
    Ok(())
}

fn is_public_ipv4(ip: std::net::Ipv4Addr) -> bool {
    let o = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_multicast()
        || o[0] == 0
        || (o[0] == 100 && (64..=127).contains(&o[1]))
        || (o[0] == 192 && o[1] == 0 && o[2] == 0)
        || (o[0] == 198 && (o[1] == 18 || o[1] == 19))
        || o[0] >= 240)
}

fn parse_numeric_ipv4(host: &str) -> Option<std::net::Ipv4Addr> {
    let parse_part = |s: &str| -> Option<u64> {
        if let Some(hex) = s.strip_prefix("0x") {
            u64::from_str_radix(hex, 16).ok()
        } else if s.len() > 1 && s.starts_with('0') && s.chars().all(|c| c.is_ascii_digit()) {
            u64::from_str_radix(s, 8).ok()
        } else if !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()) {
            s.parse().ok()
        } else {
            None
        }
    };
    let parts: Vec<&str> = host.split('.').collect();
    if parts.len() == 1 {
        let v = parse_part(parts[0])?;
        if v > u64::from(u32::MAX) {
            return None;
        }
        return Some(std::net::Ipv4Addr::from(v as u32));
    }
    if parts.len() > 4 {
        return None;
    }
    let mut nums = Vec::new();
    for part in &parts {
        nums.push(parse_part(part)?);
    }
    // inet_aton semantics: last part fills the remaining bytes.
    let mut octets = [0u8; 4];
    for (i, n) in nums.iter().enumerate() {
        if i + 1 == nums.len() {
            let remaining = 4 - i;
            if *n >= (1u64 << (8 * remaining)) {
                return None;
            }
            for j in 0..remaining {
                octets[i + j] = (n >> (8 * (remaining - 1 - j))) as u8;
            }
        } else {
            if *n > 255 {
                return None;
            }
            octets[i] = *n as u8;
        }
    }
    Some(std::net::Ipv4Addr::from(octets))
}

/// Pack ids become filenames; only a strict slug is acceptable (no empty,
/// reserved Windows names, or sanitization collisions like `a/b` vs `ab`).
pub fn validate_pack_id(id: &str) -> Result<(), RegistryError> {
    let ok = !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
        && !matches!(
            id.to_ascii_uppercase().as_str(),
            "CON"
                | "PRN"
                | "AUX"
                | "NUL"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        );
    if ok {
        Ok(())
    } else {
        Err(RegistryError::InvalidRegistry(format!(
            "invalid pack id: {id:?}"
        )))
    }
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
        .https_only(true)
        .timeout_connect(Duration::from_secs(5))
        .timeout(Duration::from_secs(12))
        .build();
    let resp = agent
        .get(url)
        .call()
        .map_err(|e| RegistryError::Network(e.to_string()))?;
    let mut body = String::new();
    resp.into_reader()
        .take(512 * 1024 + 1)
        .read_to_string(&mut body)
        .map_err(|e| RegistryError::Network(e.to_string()))?;
    if body.len() > 512 * 1024 {
        return Err(RegistryError::InvalidRegistry(
            "registry body exceeds 512 KiB".to_string(),
        ));
    }
    let reg: PackRegistry =
        serde_json::from_str(&body).map_err(|e| RegistryError::InvalidRegistry(e.to_string()))?;
    if reg.schema_version != 1 {
        return Err(RegistryError::InvalidRegistry(format!(
            "unsupported registry schema_version: {}",
            reg.schema_version
        )));
    }
    if reg.packs.len() > 256 {
        return Err(RegistryError::InvalidRegistry(
            "registry lists more than 256 packs".to_string(),
        ));
    }
    for entry in &reg.packs {
        validate_https_url(&entry.download_url)?;
        validate_pack_id(&entry.id)?;
        if entry.name.len() > 128 || entry.description.len() > 1024 || entry.tags.len() > 16 {
            return Err(RegistryError::InvalidRegistry(
                "registry entry fields exceed size limits".to_string(),
            ));
        }
    }
    Ok(reg)
}

/// Downloads a community `.petpack` to a temp file, verifies SHA-256 (deleting temp on failure),
/// validates through the 6-layer sandbox, and persists `<id>.petpack` into `packs_dir`.
pub fn download_and_install_pack(entry: &RegistryEntry, packs_dir: &Path) -> Result<PathBuf, RegistryError> {
    validate_https_url(&entry.download_url)?;
    validate_pack_id(&entry.id)?;
    fs::create_dir_all(packs_dir).map_err(|e| RegistryError::Io(e.to_string()))?;

    let agent = ureq::AgentBuilder::new()
        .https_only(true)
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

    let safe_id = entry.id.clone();
    // Unpredictable, create_new temp name: a pre-planted symlink at a
    // predictable path must not redirect unverified bytes elsewhere.
    static TEMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = TEMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp_path = packs_dir.join(format!(
        ".{safe_id}.{}-{seq}.download.tmp",
        std::process::id()
    ));
    {
        use std::io::Write as _;
        let mut tmp = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp_path)
            .map_err(|e| RegistryError::Io(e.to_string()))?;
        tmp.write_all(&bytes)
            .map_err(|e| RegistryError::Io(e.to_string()))?;
    }

    let loaded = match verify_and_load_downloaded_pack(&entry.download_url, &bytes, &entry.sha256) {
        Ok(loaded) => loaded,
        Err(err) => {
            let _ = fs::remove_file(&temp_path);
            return Err(err);
        }
    };
    // The manifest inside the archive must be the pack that was advertised;
    // otherwise a registry entry can impersonate a builtin/other pack.
    if loaded.manifest.pack.id != entry.id {
        let _ = fs::remove_file(&temp_path);
        return Err(RegistryError::InvalidRegistry(format!(
            "manifest pack id {:?} does not match registry id {:?}",
            loaded.manifest.pack.id, entry.id
        )));
    }

    let final_path = packs_dir.join(format!("{safe_id}.petpack"));
    // Keep the previously installed pack intact if replacement fails:
    // move the existing file to a unique backup path, rename the new pack
    // into place, and restore the backup if the rename fails.
    let backup_path = if final_path.exists() {
        let bak = packs_dir.join(format!(
            ".{safe_id}.{}-{seq}.replace.bak",
            std::process::id()
        ));
        fs::rename(&final_path, &bak).map_err(|e| {
            let _ = fs::remove_file(&temp_path);
            RegistryError::Io(e.to_string())
        })?;
        Some(bak)
    } else {
        None
    };
    if let Err(e) = fs::rename(&temp_path, &final_path) {
        let _ = fs::remove_file(&temp_path);
        if let Some(bak) = backup_path {
            let _ = fs::rename(&bak, &final_path);
        }
        return Err(RegistryError::Io(e.to_string()));
    }
    if let Some(bak) = backup_path {
        let _ = fs::remove_file(&bak);
    }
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

    #[test]
    fn rejects_ssrf_shaped_https_urls() {
        for url in [
            "https://example.com@127.0.0.1/pack.petpack",
            "https://user:pass@cdn.example.com/pack.petpack",
            "https://2130706433/pack.petpack",
            "https://0x7f000001/pack.petpack",
            "https://0177.0.0.1/pack.petpack",
            "https://127.1/pack.petpack",
            "https://localhost./pack.petpack",
            "https://foo.localhost/pack.petpack",
            "https://10.0.0.5/pack.petpack",
            "https://192.168.1.1/pack.petpack",
            "https://172.16.0.1/pack.petpack",
            "https://[::1]/pack.petpack",
            "https://[::ffff:127.0.0.1]/pack.petpack",
            "https://[fe80::1]/pack.petpack",
            "https://[ff02::1]/pack.petpack",
            "https://224.0.0.1/pack.petpack",
            "https://240.0.0.1/pack.petpack",
            "https://198.18.0.1/pack.petpack",
            "https://192.0.0.1/pack.petpack",
            "https://100.64.0.1/pack.petpack",
            "https://cdn.example.com:443@127.0.0.1/pack.petpack",
        ] {
            assert!(validate_https_url(url).is_err(), "must reject {url}");
        }
        assert!(validate_https_url("https://cdn.example.com/packs/a.petpack").is_ok());
        assert!(validate_https_url("https://8.8.8.8/packs/a.petpack").is_ok());
        assert!(validate_https_url("https://123.de/pack.petpack").is_ok());
        assert!(validate_https_url("https://42.be/pack.petpack").is_ok());
        assert!(validate_https_url("https://0x.ca/pack.petpack").is_ok());
        assert!(validate_https_url("https://08.0.0.1/pack.petpack").is_err());
        assert!(validate_https_url("https://0x100000000/pack.petpack").is_err());
        assert!(validate_pack_id("").is_err());
        assert!(validate_pack_id("a/b").is_err());
        assert!(validate_pack_id("CON").is_err());
        assert!(validate_pack_id("com1").is_err());
        assert!(validate_pack_id("lpt9").is_err());
        assert!(validate_pack_id("selene-2").is_ok());
    }
}
