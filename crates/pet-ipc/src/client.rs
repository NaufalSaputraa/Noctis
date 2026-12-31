use std::io;

use windows::core::HSTRING;
use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_MODE, OPEN_EXISTING,
};

use crate::protocol::{IpcEnvelope, MAX_NDJSON_LINE_BYTES};
use crate::security::PIPE_CLIENT_ACCESS_MASK;

/// Synchronous NDJSON client connecting to `pet-daemon` using the minimal access mask
/// (does not request `FILE_CREATE_PIPE_INSTANCE`).
pub struct IpcClient {
    handle: HANDLE,
    pending: String,
}

// Win32 pipe HANDLE values are kernel object handles safely transferable across threads under Mutex.
unsafe impl Send for IpcClient {}

impl IpcClient {
    pub fn connect(pipe_name: &str) -> io::Result<Self> {
        let wide = HSTRING::from(pipe_name);
        let handle = unsafe {
            CreateFileW(
                &wide,
                PIPE_CLIENT_ACCESS_MASK,
                FILE_SHARE_MODE(0),
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
            .map_err(|e| io::Error::other(format!("CreateFileW pipe connect failed: {e}")))?
        };
        if handle == INVALID_HANDLE_VALUE || handle.is_invalid() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            handle,
            pending: String::new(),
        })
    }

    pub fn request(&mut self, env: &IpcEnvelope) -> io::Result<IpcEnvelope> {
        let line = env.encode_ndjson_line().map_err(io::Error::other)?;
        let mut written: u32 = 0;
        unsafe {
            WriteFile(self.handle, Some(line.as_bytes()), Some(&mut written), None)
                .map_err(|e| io::Error::other(format!("WriteFile failed: {e}")))?;
        }

        let mut buf = [0u8; 4096];
        loop {
            if let Some(pos) = self.pending.find('\n') {
                let raw_line = self.pending[..pos].to_string();
                self.pending.drain(..=pos);
                return IpcEnvelope::decode_ndjson_line(&raw_line).map_err(io::Error::other);
            }
            if self.pending.len() > MAX_NDJSON_LINE_BYTES * 2 {
                return Err(io::Error::other("response exceeded max line size"));
            }
            let mut read: u32 = 0;
            unsafe {
                ReadFile(self.handle, Some(&mut buf), Some(&mut read), None)
                    .map_err(|e| io::Error::other(format!("ReadFile failed: {e}")))?;
            }
            if read == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "pipe closed by daemon",
                ));
            }
            let chunk = std::str::from_utf8(&buf[..read as usize])
                .map_err(|e| io::Error::other(e.to_string()))?;
            self.pending.push_str(chunk);
        }
    }
}

impl Drop for IpcClient {
    fn drop(&mut self) {
        if !self.handle.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.handle);
            }
            self.handle = HANDLE::default();
        }
    }
}
