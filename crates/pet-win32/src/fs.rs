use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use windows::core::HSTRING;
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION};
use windows::Win32::Storage::FileSystem::{
    MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
};
use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};

/// Attaches to the parent console process so `--smoke-test` prints stdout on release GUI builds.
pub fn attach_parent_console() {
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

/// Writes `data` atomically on Windows:
/// 1. Write to a same-directory `.tmp` file and `sync_all()`.
/// 2. Replace destination via `MoveFileExW(MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)`.
/// 3. Retry briefly on transient `ERROR_SHARING_VIOLATION` / `ERROR_ACCESS_DENIED` locks
///    (e.g. Windows Defender or search indexer).
pub fn atomic_write_file(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let tmp_path = temp_sibling_path(path);
    {
        let mut tmp_file = File::create(&tmp_path)?;
        tmp_file.write_all(data)?;
        tmp_file.sync_all()?;
    }

    let src = HSTRING::from(tmp_path.as_os_str());
    let dst = HSTRING::from(path.as_os_str());
    let delays_ms = [10_u64, 20, 40, 80, 160];

    let mut last_err: Option<io::Error> = None;
    for attempt in 0..=delays_ms.len() {
        let res = unsafe {
            MoveFileExW(
                &src,
                &dst,
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        };
        match res {
            Ok(()) => return Ok(()),
            Err(err) => {
                let raw = err.code().0 as u32 & 0xFFFF;
                let io_err = io::Error::from_raw_os_error(raw as i32);
                let retryable = raw == ERROR_SHARING_VIOLATION.0 || raw == ERROR_ACCESS_DENIED.0;
                if retryable && attempt < delays_ms.len() {
                    last_err = Some(io_err);
                    thread::sleep(Duration::from_millis(delays_ms[attempt]));
                    continue;
                }
                let _ = fs::remove_file(&tmp_path);
                return Err(io_err);
            }
        }
    }

    let _ = fs::remove_file(&tmp_path);
    Err(last_err.unwrap_or_else(|| io::Error::other("atomic_write_file failed")))
}

fn temp_sibling_path(path: &Path) -> PathBuf {
    let file_name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "config".to_string());
    let tmp_name = format!("{file_name}.{}.tmp", std::process::id());
    match path.parent() {
        Some(parent) => parent.join(tmp_name),
        None => PathBuf::from(tmp_name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_write_creates_and_overwrites_file() {
        let dir = std::env::temp_dir().join(format!("petcompanion_fs_test_{}", std::process::id()));
        let target = dir.join("config.toml");

        atomic_write_file(&target, b"schema_version = 1\n").expect("initial atomic write");
        assert_eq!(fs::read_to_string(&target).unwrap(), "schema_version = 1\n");

        atomic_write_file(&target, b"schema_version = 1\nexclude_from_capture = false\n")
            .expect("overwrite atomic write");
        assert_eq!(
            fs::read_to_string(&target).unwrap(),
            "schema_version = 1\nexclude_from_capture = false\n"
        );
        assert!(!temp_sibling_path(&target).exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
