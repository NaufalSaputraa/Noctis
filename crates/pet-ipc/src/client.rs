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
    pending: Vec<u8>,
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
            pending: Vec::new(),
        })
    }

    pub fn request(&mut self, env: &IpcEnvelope) -> io::Result<IpcEnvelope> {
        let line = env.encode_ndjson_line().map_err(io::Error::other)?;
        let bytes = line.as_bytes();
        let mut offset = 0usize;
        while offset < bytes.len() {
            let mut written: u32 = 0;
            unsafe {
                WriteFile(self.handle, Some(&bytes[offset..]), Some(&mut written), None)
                    .map_err(|e| io::Error::other(format!("WriteFile failed: {e}")))?;
            }
            if written == 0 {
                return Err(io::Error::new(io::ErrorKind::WriteZero, "pipe write returned 0"));
            }
            offset += written as usize;
        }

        let mut buf = [0u8; 4096];
        loop {
            if let Some(pos) = self.pending.iter().position(|b| *b == b'\n') {
                let raw: Vec<u8> = self.pending.drain(..=pos).collect();
                let raw_line = std::str::from_utf8(&raw).map_err(io::Error::other)?;
                return IpcEnvelope::decode_ndjson_line(raw_line).map_err(io::Error::other);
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
            // Byte buffer: multibyte UTF-8 may straddle read chunks.
            self.pending.extend_from_slice(&buf[..read as usize]);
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
