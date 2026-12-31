use windows::core::{HSTRING, Result};
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
use windows::Win32::System::Threading::CreateMutexW;

/// Session-scoped single-instance mutex guard (`Local\PetCompanion_SingleInstance`).
pub struct SingleInstanceGuard {
    handle: HANDLE,
    is_primary: bool,
}

impl SingleInstanceGuard {
    pub fn acquire(name: &str) -> Result<Self> {
        let wide_name = HSTRING::from(name);
        let handle = unsafe { CreateMutexW(None, false, &wide_name)? };
        let last_err = unsafe { GetLastError() };
        let is_primary = last_err != ERROR_ALREADY_EXISTS;
        Ok(Self { handle, is_primary })
    }

    pub fn is_primary(&self) -> bool {
        self.is_primary
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.handle.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.handle);
            }
            self.handle = HANDLE::default();
        }
    }
}
