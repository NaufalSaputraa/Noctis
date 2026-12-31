use std::path::PathBuf;
use std::time::{Duration, Instant};

use windows::core::PCWSTR;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::UI::Shell::{
    FileOperation, IFileOperation, IShellItem, SHCreateItemFromParsingName, FOF_ALLOWUNDO,
    FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT,
};

/// Mandatory 5-second delayed staging window before files are sent to Recycle Bin.
pub const RECYCLE_UNDO_DELAY: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
pub struct PendingRecycle {
    pub id: u64,
    pub paths: Vec<PathBuf>,
    pub expires_at: Instant,
}

impl PendingRecycle {
    pub fn remaining_secs(&self, now: Instant) -> f32 {
        self.expires_at
            .saturating_duration_since(now)
            .as_secs_f32()
    }
}

/// Holds file paths in a pending queue for 5 seconds so Undo simply cancels the entry
/// without ever touching the filesystem or trying to restore from the Recycle Bin.
#[derive(Debug, Default)]
pub struct DelayedRecycleQueue {
    next_id: u64,
    items: Vec<PendingRecycle>,
}

impl DelayedRecycleQueue {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn stage(&mut self, paths: Vec<PathBuf>, now: Instant) -> u64 {
        self.stage_with_delay(paths, now, RECYCLE_UNDO_DELAY)
    }

    pub fn stage_with_delay(&mut self, paths: Vec<PathBuf>, now: Instant, delay: Duration) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.items.push(PendingRecycle {
            id,
            paths,
            expires_at: now + delay,
        });
        id
    }

    pub fn cancel(&mut self, id: u64) -> bool {
        let before = self.items.len();
        self.items.retain(|item| item.id != id);
        self.items.len() < before
    }

    pub fn cancel_latest(&mut self) -> Option<PendingRecycle> {
        self.items.pop()
    }

    pub fn take_expired(&mut self, now: Instant) -> Vec<PendingRecycle> {
        let mut expired = Vec::new();
        let mut remaining = Vec::with_capacity(self.items.len());
        for item in self.items.drain(..) {
            if now >= item.expires_at {
                expired.push(item);
            } else {
                remaining.push(item);
            }
        }
        self.items = remaining;
        expired
    }

    pub fn latest(&self) -> Option<&PendingRecycle> {
        self.items.last()
    }

    pub fn pending_count(&self) -> usize {
        self.items.len()
    }
}

/// Sends existing files to the Windows Recycle Bin using COM `IFileOperation` + `FOF_ALLOWUNDO`.
/// Safely skips any path that disappeared or was moved during the 5-second undo window.
pub fn move_to_recycle_bin(paths: &[PathBuf]) -> Result<usize, String> {
    let existing: Vec<&PathBuf> = paths.iter().filter(|p| p.exists()).collect();
    if existing.is_empty() {
        return Ok(0);
    }

    unsafe {
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)
            .map_err(|e| format!("CoCreateInstance(FileOperation) failed: {e}"))?;
        let flags = FOF_ALLOWUNDO | FOF_SILENT | FOF_NOCONFIRMATION | FOF_NOERRORUI;
        op.SetOperationFlags(flags)
            .map_err(|e| format!("SetOperationFlags failed: {e}"))?;

        let mut queued = 0usize;
        for path in existing {
            let wide: Vec<u16> = path
                .as_os_str()
                .to_string_lossy()
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let item: Result<IShellItem, _> =
                SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None);
            if let Ok(shell_item) = item {
                if op.DeleteItem(&shell_item, None).is_ok() {
                    queued += 1;
                }
            }
        }

        if queued == 0 {
            return Ok(0);
        }
        op.PerformOperations()
            .map_err(|e| format!("PerformOperations failed: {e}"))?;
        Ok(queued)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delayed_recycle_cancel_prevents_execution() {
        let mut q = DelayedRecycleQueue::new();
        let t0 = Instant::now();
        let id = q.stage(vec![PathBuf::from(r"C:\nonexistent\sample.txt")], t0);
        assert_eq!(q.pending_count(), 1);
        assert!(q.take_expired(t0 + Duration::from_secs(4)).is_empty());
        assert!(q.cancel(id));
        assert_eq!(q.pending_count(), 0);
        assert!(q.take_expired(t0 + Duration::from_secs(10)).is_empty());
    }

    #[test]
    fn delayed_recycle_expires_after_five_seconds() {
        let mut q = DelayedRecycleQueue::new();
        let t0 = Instant::now();
        let _id = q.stage(vec![PathBuf::from(r"C:\nonexistent\expired.txt")], t0);
        assert!(q.take_expired(t0 + Duration::from_secs(3)).is_empty());
        let expired = q.take_expired(t0 + Duration::from_secs(5));
        assert_eq!(expired.len(), 1);
        assert_eq!(q.pending_count(), 0);
    }

    #[test]
    fn move_to_recycle_bin_handles_missing_files_gracefully() {
        let missing = PathBuf::from(r"C:\__petcompanion_missing__\no_such_file.tmp");
        assert_eq!(move_to_recycle_bin(&[missing]).expect("graceful skip"), 0);
    }
}
