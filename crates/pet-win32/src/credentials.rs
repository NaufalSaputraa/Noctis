use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Security::Credentials::{
    CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE,
    CRED_TYPE_GENERIC,
};

pub const CRED_TARGET_AI_KEY: &str = "PetCompanion/AiApiKey";
pub const CRED_TARGET_WEBHOOK_TOKEN: &str = "PetCompanion/WebhookToken";
pub const PORTABLE_AI_KEY_ENV: &str = "PET_AI_API_KEY";

/// Returns `true` when `portable.flag` sits beside the current executable.
pub fn is_portable_mode() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("portable.flag").exists()))
        .unwrap_or(false)
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Stores a UTF-8 secret inside Windows Credential Manager (never plaintext in `config.toml`).
pub fn store_secret(target: &str, secret: &str) -> Result<(), String> {
    if is_portable_mode() && target == CRED_TARGET_AI_KEY {
        return Err(
            "Portable Mode aktif: set environment variable PET_AI_API_KEY (tidak disimpan ke Credential Manager)."
                .to_string(),
        );
    }
    let trimmed = secret.trim();
    if trimmed.is_empty() {
        return Err("Secret tidak boleh kosong".to_string());
    }
    let mut target_w = to_wide_null(target);
    let mut user_w = to_wide_null("PetCompanion");
    let mut blob = trimmed.as_bytes().to_vec();

    let cred = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(target_w.as_mut_ptr()),
        CredentialBlobSize: blob.len() as u32,
        CredentialBlob: blob.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        UserName: PWSTR(user_w.as_mut_ptr()),
        ..Default::default()
    };

    unsafe { CredWriteW(&cred, 0) }
        .map_err(|e| format!("CredWriteW failed for {target}: {e}"))?;
    Ok(())
}

/// Reads a UTF-8 secret from Windows Credential Manager.
/// For `CRED_TARGET_AI_KEY` in Portable Mode, strictly reads `PET_AI_API_KEY` env var.
pub fn read_secret(target: &str) -> Option<String> {
    if is_portable_mode() && target == CRED_TARGET_AI_KEY {
        return std::env::var(PORTABLE_AI_KEY_ENV)
            .ok()
            .filter(|s| !s.trim().is_empty());
    }
    let target_w = to_wide_null(target);
    let mut cred_ptr: *mut CREDENTIALW = std::ptr::null_mut();
    unsafe {
        if CredReadW(PCWSTR(target_w.as_ptr()), CRED_TYPE_GENERIC, 0, &mut cred_ptr).is_err()
            || cred_ptr.is_null()
        {
            return None;
        }
        let cred = &*cred_ptr;
        let result = if cred.CredentialBlob.is_null() || cred.CredentialBlobSize == 0 {
            None
        } else {
            let slice =
                std::slice::from_raw_parts(cred.CredentialBlob, cred.CredentialBlobSize as usize);
            std::str::from_utf8(slice)
                .ok()
                .map(|s| s.to_string())
                .filter(|s| !s.is_empty())
        };
        CredFree(cred_ptr as *const _);
        result
    }
}

pub fn has_secret(target: &str) -> bool {
    read_secret(target).is_some()
}

pub fn delete_secret(target: &str) -> Result<(), String> {
    if is_portable_mode() && target == CRED_TARGET_AI_KEY {
        return Ok(());
    }
    let target_w = to_wide_null(target);
    unsafe {
        let _ = CredDeleteW(PCWSTR(target_w.as_ptr()), CRED_TYPE_GENERIC, 0);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pet_core::AppConfig;

    #[test]
    fn config_toml_never_contains_secret_fields() {
        let cfg = AppConfig::default();
        let toml = cfg.to_toml_string().expect("serialize config");
        assert!(!toml.contains("api_key"), "config.toml must never serialize api_key");
        assert!(!toml.contains("webhook_token"), "config.toml must never serialize webhook_token");
        assert!(!toml.contains("sk-"), "config.toml must never leak API keys");
    }

    #[test]
    fn credential_manager_roundtrip_uses_unique_test_target() {
        let target = format!("PetCompanion/TestCred_{}", std::process::id());
        let sample = "test-ephemeral-secret-value-0123";
        store_secret(&target, sample).expect("store test credential");
        assert_eq!(read_secret(&target).as_deref(), Some(sample));
        assert!(has_secret(&target));
        delete_secret(&target).expect("delete test credential");
        assert!(!has_secret(&target));
    }
}
