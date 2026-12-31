use std::io;
use std::ptr;

use windows::core::{HSTRING, PWSTR};
use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY,
    TOKEN_USER,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// Explicit Named Pipe access rights for the current user SID ONLY:
/// - `FILE_READ_DATA` (0x0001)
/// - `FILE_WRITE_DATA` (0x0002)
/// - `FILE_READ_ATTRIBUTES` (0x0080)
/// - `FILE_WRITE_ATTRIBUTES` (0x0100)
/// - `READ_CONTROL` (0x0002_0000)
/// - `SYNCHRONIZE` (0x0010_0000)
///
/// Explicitly **OMITS** `FILE_CREATE_PIPE_INSTANCE` (0x0004, aliased with `FILE_APPEND_DATA` inside
/// `FILE_GENERIC_WRITE`) so no other process can squat on a server pipe instance.
pub const PIPE_USER_ACCESS_MASK: u32 = 0x0012_0183;

/// Client access mask matching `PIPE_USER_ACCESS_MASK` without requesting `FILE_CREATE_PIPE_INSTANCE`.
pub const PIPE_CLIENT_ACCESS_MASK: u32 = 0x0010_0183;

/// Builds a strict local-only SDDL string granting access exclusively to `user_sid`.
/// Contains no `Everyone` (`WD`), no `FILE_GENERIC_WRITE` (`FW`), and no `GENERIC_ALL` (`GA`).
pub fn build_pipe_sddl(user_sid: &str) -> String {
    format!("D:(A;;0x{PIPE_USER_ACCESS_MASK:08X};;;{user_sid})")
}

/// Queries the current process token's user SID as an SDDL string (e.g. `S-1-5-21-...`).
pub fn current_user_sid_string() -> io::Result<String> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)
            .map_err(|e| io::Error::other(format!("OpenProcessToken failed: {e}")))?;

        let mut needed: u32 = 0;
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut needed);
        if needed == 0 {
            let _ = CloseHandle(token);
            return Err(io::Error::other("GetTokenInformation returned size 0"));
        }

        let mut buf = vec![0u8; needed as usize];
        let ok = GetTokenInformation(
            token,
            TokenUser,
            Some(buf.as_mut_ptr().cast()),
            needed,
            &mut needed,
        );
        let _ = CloseHandle(token);
        ok.map_err(|e| io::Error::other(format!("GetTokenInformation failed: {e}")))?;

        let token_user = &*(buf.as_ptr().cast::<TOKEN_USER>());
        let mut sid_str = PWSTR::null();
        ConvertSidToStringSidW(token_user.User.Sid, &mut sid_str)
            .map_err(|e| io::Error::other(format!("ConvertSidToStringSidW failed: {e}")))?;

        let result = sid_str.to_string().map_err(|e| io::Error::other(e.to_string()));
        let _ = LocalFree(HLOCAL(sid_str.0.cast()));
        result
    }
}

/// RAII wrapper holding a Windows `SECURITY_DESCRIPTOR` parsed from SDDL.
pub struct PipeSecurityAttributes {
    sd: PSECURITY_DESCRIPTOR,
    sa: SECURITY_ATTRIBUTES,
}

impl PipeSecurityAttributes {
    pub fn for_current_user() -> io::Result<Self> {
        let sid = current_user_sid_string()?;
        let sddl = build_pipe_sddl(&sid);
        let wide = HSTRING::from(sddl);

        let mut sd = PSECURITY_DESCRIPTOR::default();
        let mut size: u32 = 0;
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                &wide,
                SDDL_REVISION_1,
                &mut sd,
                Some(&mut size),
            )
            .map_err(|e| {
                io::Error::other(format!(
                    "ConvertStringSecurityDescriptorToSecurityDescriptorW failed: {e}"
                ))
            })?;
        }

        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: false.into(),
        };
        Ok(Self { sd, sa })
    }

    pub fn as_ptr(&self) -> *const SECURITY_ATTRIBUTES {
        &self.sa as *const SECURITY_ATTRIBUTES
    }
}

impl Drop for PipeSecurityAttributes {
    fn drop(&mut self) {
        if !self.sd.0.is_null() {
            unsafe {
                let _ = LocalFree(HLOCAL(self.sd.0));
            }
            self.sd.0 = ptr::null_mut();
        }
    }
}
