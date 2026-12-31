use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use tracing_appender::non_blocking::{NonBlocking, WorkerGuard};
use tracing_subscriber::EnvFilter;

pub const MAX_LOG_FILES: usize = 5;
pub const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024; // 5 MB

/// Resolves the app data directory (`./` when `portable.flag` sits next to the exe, else `%APPDATA%/PetCompanion`).
pub fn resolve_data_dir() -> PathBuf {
    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(exe_dir) = exe_path.parent() {
            if exe_dir.join("portable.flag").exists() {
                return exe_dir.to_path_buf();
            }
        }
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        if !appdata.is_empty() {
            return PathBuf::from(appdata).join("PetCompanion");
        }
    }
    PathBuf::from(".")
}

/// Initializes non-blocking rolling file logging (max 5 files × 5 MB) and installs a panic hook.
pub fn init(data_dir: &Path) -> io::Result<WorkerGuard> {
    let log_dir = data_dir.join("logs");
    fs::create_dir_all(&log_dir)?;

    let writer = SizeRotatingWriter::new(log_dir.join("pet-daemon.log"), MAX_LOG_BYTES, MAX_LOG_FILES)?;
    let (non_blocking, guard): (NonBlocking, WorkerGuard) =
        tracing_appender::non_blocking(writer);

    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(false)
        .with_writer(non_blocking)
        .try_init();

    let panic_log_path = log_dir.join("panic.log");
    std::panic::set_hook(Box::new(move |info| {
        let message = format!("PANIC: {info}\n");
        tracing::error!("{message}");
        if let Ok(mut file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&panic_log_path)
        {
            let _ = file.write_all(message.as_bytes());
            let _ = file.flush();
        }
    }));

    Ok(guard)
}

/// Size-capped rotating log writer retaining at most `max_files` files of `max_bytes` each.
pub struct SizeRotatingWriter {
    base_path: PathBuf,
    max_bytes: u64,
    max_files: usize,
    file: File,
    current_size: u64,
}

impl SizeRotatingWriter {
    pub fn new(base_path: PathBuf, max_bytes: u64, max_files: usize) -> io::Result<Self> {
        let max_files = max_files.max(1);
        if let Some(parent) = base_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&base_path)?;
        let current_size = file.metadata().map(|m| m.len()).unwrap_or(0);
        Ok(Self {
            base_path,
            max_bytes,
            max_files,
            file,
            current_size,
        })
    }

    fn rotated_path(&self, index: usize) -> PathBuf {
        let name = self
            .base_path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "pet-daemon.log".to_string());
        match self.base_path.parent() {
            Some(parent) => parent.join(format!("{name}.{index}")),
            None => PathBuf::from(format!("{name}.{index}")),
        }
    }

    fn rotate(&mut self) -> io::Result<()> {
        let _ = self.file.flush();
        // Replace with a dummy handle by rotating after closing current file.
        if self.max_files > 1 {
            let oldest = self.rotated_path(self.max_files - 1);
            if oldest.exists() {
                let _ = fs::remove_file(&oldest);
            }
            for idx in (1..self.max_files - 1).rev() {
                let src = self.rotated_path(idx);
                let dst = self.rotated_path(idx + 1);
                if src.exists() {
                    let _ = fs::rename(&src, &dst);
                }
            }
            // Move active file to .1 after dropping old handle via temp reopen.
            let first = self.rotated_path(1);
            let dev_null = OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .open(self.rotated_path(0))?;
            self.file = dev_null;
            let _ = fs::rename(&self.base_path, &first);
            let _ = fs::remove_file(self.rotated_path(0));
        } else {
            let truncated = OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .open(&self.base_path)?;
            self.file = truncated;
            self.current_size = 0;
            return Ok(());
        }

        self.file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.base_path)?;
        self.current_size = 0;
        Ok(())
    }
}

impl Write for SizeRotatingWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.current_size + (buf.len() as u64) > self.max_bytes && self.current_size > 0 {
            self.rotate()?;
        }
        let written = self.file.write(buf)?;
        self.current_size += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_rotating_writer_caps_retention_at_max_files() {
        let dir = std::env::temp_dir().join(format!("petcompanion_log_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let base = dir.join("pet-daemon.log");

        let mut writer = SizeRotatingWriter::new(base.clone(), 64, MAX_LOG_FILES).unwrap();
        for i in 0..25 {
            writeln!(writer, "log entry number {i:03} padding padding padding").unwrap();
        }
        writer.flush().unwrap();
        drop(writer);

        assert!(base.exists());
        assert!(dir.join("pet-daemon.log.1").exists());
        assert!(dir.join("pet-daemon.log.4").exists());
        assert!(!dir.join("pet-daemon.log.5").exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
