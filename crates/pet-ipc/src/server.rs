use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use windows::core::HSTRING;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_PIPE_CONNECTED, HANDLE, INVALID_HANDLE_VALUE,
};
use windows::Win32::Storage::FileSystem::{
    FlushFileBuffers, ReadFile, WriteFile, FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId,
    PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};

use crate::client::IpcClient;
use crate::protocol::{IpcEnvelope, MAX_NDJSON_LINE_BYTES};
use crate::security::PipeSecurityAttributes;

pub type RequestHandler = Arc<dyn Fn(u32, IpcEnvelope) -> IpcEnvelope + Send + Sync + 'static>;

/// Hardened single-instance Windows Named Pipe NDJSON server.
/// Uses `PIPE_REJECT_REMOTE_CLIENTS`, `FILE_FLAG_FIRST_PIPE_INSTANCE`, a strict current-user SDDL
/// (no `FILE_GENERIC_WRITE`), verifies `GetNamedPipeClientProcessId`, and reuses the exact same
/// pipe handle via `DisconnectNamedPipe` -> `ConnectNamedPipe` across client reconnect cycles.
pub struct NamedPipeServer {
    pipe_name: String,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl NamedPipeServer {
    pub fn start(pipe_name: impl Into<String>, handler: RequestHandler) -> io::Result<Self> {
        let pipe_name = pipe_name.into();
        let sa = PipeSecurityAttributes::for_current_user()?;
        let wide_name = HSTRING::from(&pipe_name);

        let handle = unsafe {
            CreateNamedPipeW(
                &wide_name,
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                MAX_NDJSON_LINE_BYTES as u32,
                MAX_NDJSON_LINE_BYTES as u32,
                0,
                Some(sa.as_ptr()),
            )
        };
        if handle == INVALID_HANDLE_VALUE || handle.is_invalid() {
            return Err(io::Error::last_os_error());
        }

        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        let raw_handle = handle.0 as isize;
        let name_bg = pipe_name.clone();

        let worker = thread::Builder::new()
            .name("pet-ipc-server".to_string())
            .spawn(move || {
                let pipe = HANDLE(raw_handle as *mut core::ffi::c_void);
                run_server_loop(pipe, &name_bg, stop_bg, handler);
                unsafe {
                    let _ = CloseHandle(pipe);
                }
            })
            .inspect_err(|_| unsafe {
                let _ = CloseHandle(handle);
            })?;

        Ok(Self {
            pipe_name,
            stop,
            worker: Some(worker),
        })
    }

    pub fn pipe_name(&self) -> &str {
        &self.pipe_name
    }
}

impl Drop for NamedPipeServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Unblock a waiting `ConnectNamedPipe` by briefly opening & dropping a client handle.
        let _ = IpcClient::connect(&self.pipe_name);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn run_server_loop(pipe: HANDLE, _pipe_name: &str, stop: Arc<AtomicBool>, handler: RequestHandler) {
    let mut read_buf = vec![0u8; 4096];
    // Byte accumulator: a multibyte UTF-8 char may straddle the 4096-byte
    // read chunk, so decode only complete lines.
    let mut line_acc: Vec<u8> = Vec::new();

    while !stop.load(Ordering::Relaxed) {
        let connected = unsafe { ConnectNamedPipe(pipe, None) };
        let ok = connected.is_ok() || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
        if !ok {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            unsafe {
                let _ = DisconnectNamedPipe(pipe);
            }
            continue;
        }
        if stop.load(Ordering::Relaxed) {
            unsafe {
                let _ = DisconnectNamedPipe(pipe);
            }
            break;
        }

        let mut client_pid: u32 = 0;
        let pid_ok = unsafe { GetNamedPipeClientProcessId(pipe, &mut client_pid).is_ok() };
        if !pid_ok || client_pid == 0 {
            tracing::warn!("Rejecting named pipe client with invalid PID");
            unsafe {
                let _ = DisconnectNamedPipe(pipe);
            }
            continue;
        }

        line_acc.clear();
        loop {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let mut bytes_read: u32 = 0;
            let read_res = unsafe { ReadFile(pipe, Some(&mut read_buf), Some(&mut bytes_read), None) };
            if read_res.is_err() || bytes_read == 0 {
                break;
            }

            line_acc.extend_from_slice(&read_buf[..bytes_read as usize]);

            if line_acc.len() > MAX_NDJSON_LINE_BYTES * 2 {
                let _ = write_envelope(pipe, &IpcEnvelope::err("line buffer overflow"));
                break;
            }

            let mut desynced = false;
            while let Some(pos) = line_acc.iter().position(|b| *b == b'\n') {
                let raw_line: Vec<u8> = line_acc.drain(..=pos).collect();
                let reply = match std::str::from_utf8(&raw_line) {
                    Ok(line) => match IpcEnvelope::decode_ndjson_line(line) {
                        Ok(env) => handler(client_pid, env),
                        Err(err) => IpcEnvelope::err(err),
                    },
                    Err(_) => IpcEnvelope::err("invalid UTF-8"),
                };
                if write_envelope(pipe, &reply).is_err() {
                    // Framing is desynced (client waits for a reply that
                    // will never arrive): close the whole connection.
                    desynced = true;
                    break;
                }
            }
            if desynced {
                break;
            }
        }

        unsafe {
            let _ = FlushFileBuffers(pipe);
            let _ = DisconnectNamedPipe(pipe);
        }
    }
}

fn write_envelope(pipe: HANDLE, env: &IpcEnvelope) -> io::Result<()> {
    let line = env.encode_ndjson_line().map_err(io::Error::other)?;
    let bytes = line.as_bytes();
    let mut offset = 0usize;
    while offset < bytes.len() {
        let mut written: u32 = 0;
        unsafe {
            WriteFile(pipe, Some(&bytes[offset..]), Some(&mut written), None)
                .map_err(|e| io::Error::other(format!("WriteFile failed: {e}")))?;
        }
        if written == 0 {
            return Err(io::Error::new(io::ErrorKind::WriteZero, "pipe write returned 0"));
        }
        offset += written as usize;
    }
    Ok(())
}
