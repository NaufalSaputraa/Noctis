use std::path::Path;

use pet_core::MonitorInfo;
use windows::core::{w, PWSTR};
use windows::Win32::Foundation::{BOOL, CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Shell::{SHAppBarMessage, ABM_GETSTATE, ABS_AUTOHIDE, APPBARDATA};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowW, GetClassNameW, GetWindowRect, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible,
};

/// Live top-edge surface representing either the Windows Taskbar or a user-picked custom dock.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DockSurface {
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub active: bool,
}

/// Candidate window displayed in the System Tray "Target Dock Picker" submenu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockCandidate {
    pub hwnd: isize,
    pub process_name: String,
    pub title: String,
}

/// Tracks Windows Taskbar (`Shell_TrayWnd` + `ABM_GETSTATE`) and optional custom floating docks.
/// Safe even on setups where `rcWork.height == rcMonitor.height` (`work_height == height`).
#[derive(Debug, Default)]
pub struct DockTracker {
    shell_tray: HWND,
    custom_hwnd: Option<HWND>,
    custom_process: Option<String>,
}

impl DockTracker {
    pub fn new(initial_process: Option<String>) -> Self {
        let mut tracker = Self {
            shell_tray: find_shell_tray(),
            custom_hwnd: None,
            custom_process: initial_process,
        };
        if let Some(ref proc_name) = tracker.custom_process.clone() {
            tracker.rebind_custom_by_process(proc_name);
        }
        tracker
    }

    pub fn custom_process(&self) -> Option<&str> {
        self.custom_process.as_deref()
    }

    pub fn set_auto(&mut self) {
        self.custom_hwnd = None;
        self.custom_process = None;
    }

    pub fn set_custom_target(&mut self, hwnd: isize, process_name: String) {
        self.custom_hwnd = Some(HWND(hwnd as *mut core::ffi::c_void));
        self.custom_process = Some(process_name);
    }

    /// Refreshes cached `Shell_TrayWnd` handle after `explorer.exe` restarts (`TaskbarCreated`).
    pub fn on_taskbar_created(&mut self) {
        self.shell_tray = find_shell_tray();
        if let Some(ref proc_name) = self.custom_process.clone() {
            self.rebind_custom_by_process(proc_name);
        }
    }

    fn rebind_custom_by_process(&mut self, target_proc: &str) {
        let candidates = enumerate_dock_candidates(HWND::default());
        if let Some(hit) = candidates
            .into_iter()
            .find(|c| c.process_name.eq_ignore_ascii_case(target_proc))
        {
            self.custom_hwnd = Some(HWND(hit.hwnd as *mut core::ffi::c_void));
        }
    }

    /// Reads the live supporting dock surface from either the selected custom dock or `Shell_TrayWnd`.
    pub fn current_dock_floor(&mut self, monitors: &[MonitorInfo]) -> Option<DockSurface> {
        // 1. Custom floating dock override if selected.
        if let Some(hwnd) = self.custom_hwnd {
            if unsafe { IsWindow(hwnd).as_bool() && IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() } {
                let mut rc = RECT::default();
                if unsafe { GetWindowRect(hwnd, &mut rc).is_ok() } {
                    let h = rc.bottom - rc.top;
                    if h >= 12 {
                        return Some(DockSurface {
                            left: rc.left as f32,
                            right: rc.right as f32,
                            top: rc.top as f32,
                            active: true,
                        });
                    }
                }
            } else if let Some(ref proc_name) = self.custom_process.clone() {
                self.custom_hwnd = None;
                self.rebind_custom_by_process(proc_name);
            }
        }

        // 2. Fallback to Windows Taskbar (`Shell_TrayWnd`), inspecting live `GetWindowRect`
        // regardless of whether `rcWork` equals `rcMonitor`.
        if self.shell_tray.is_invalid() || !unsafe { IsWindow(self.shell_tray).as_bool() } {
            self.shell_tray = find_shell_tray();
        }
        if self.shell_tray.is_invalid() {
            return None;
        }

        let mut rc = RECT::default();
        if unsafe { GetWindowRect(self.shell_tray, &mut rc).is_err() } {
            return None;
        }

        let primary = monitors
            .iter()
            .find(|m| m.is_primary)
            .or_else(|| monitors.first())?;
        let monitor_bottom = primary.y + primary.height;
        let tray_height = rc.bottom - rc.top;
        let autohide = is_taskbar_autohide();

        // Taskbar is considered "raised / solid" when visible height >= 20px and its top edge sits
        // meaningfully above the bottom edge of the monitor.
        let raised = unsafe { IsWindowVisible(self.shell_tray).as_bool() }
            && tray_height >= 20
            && rc.top < monitor_bottom - 12;

        if autohide && !raised {
            // Auto-hidden taskbar tucked at the bottom edge -> floor disappears (triggers Coyote Time!).
            return None;
        }

        if raised {
            Some(DockSurface {
                left: rc.left as f32,
                right: rc.right as f32,
                top: rc.top as f32,
                active: true,
            })
        } else {
            None
        }
    }
}

/// Checks whether Windows Taskbar auto-hide (`ABS_AUTOHIDE`) is enabled.
pub fn is_taskbar_autohide() -> bool {
    let mut abd = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        ..Default::default()
    };
    let state = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut abd) } as u32;
    (state & ABS_AUTOHIDE) != 0
}

pub fn find_shell_tray() -> HWND {
    unsafe { FindWindowW(w!("Shell_TrayWnd"), None).unwrap_or_default() }
}

/// Enumerates up to 8 visible, non-minimized candidate dock/floating windows for the Target Dock Picker.
pub fn enumerate_dock_candidates(self_hwnd: HWND) -> Vec<DockCandidate> {
    struct EnumCtx {
        self_hwnd: HWND,
        out: Vec<DockCandidate>,
    }
    let mut ctx = EnumCtx {
        self_hwnd,
        out: Vec::new(),
    };

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut EnumCtx);
        if ctx.out.len() >= 8 {
            return BOOL(0);
        }
        if hwnd == ctx.self_hwnd
            || !IsWindowVisible(hwnd).as_bool()
            || IsIconic(hwnd).as_bool()
        {
            return BOOL(1);
        }

        let mut class_buf = [0u16; 64];
        let class_len = GetClassNameW(hwnd, &mut class_buf);
        let class_name = String::from_utf16_lossy(&class_buf[..class_len.max(0) as usize]);
        if matches!(
            class_name.as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
        ) {
            return BOOL(1);
        }

        let mut rc = RECT::default();
        if GetWindowRect(hwnd, &mut rc).is_err() {
            return BOOL(1);
        }
        let width = rc.right - rc.left;
        let height = rc.bottom - rc.top;
        if width < 80 || !(20..=260).contains(&height) {
            // Focus on dock-like bars & compact floating toolbars.
            return BOOL(1);
        }

        let Some(process_name) = query_process_name(hwnd) else {
            return BOOL(1);
        };
        let mut title_buf = [0u16; 128];
        let title_len = GetWindowTextW(hwnd, &mut title_buf);
        let title = String::from_utf16_lossy(&title_buf[..title_len.max(0) as usize]);

        ctx.out.push(DockCandidate {
            hwnd: hwnd.0 as isize,
            process_name,
            title,
        });
        BOOL(1)
    }

    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM((&mut ctx as *mut EnumCtx) as isize));
    }
    ctx.out
}

fn query_process_name(hwnd: HWND) -> Option<String> {
    let mut pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return None;
        }
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 260];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if !ok || len == 0 {
            return None;
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        Path::new(&full)
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
    }
}
