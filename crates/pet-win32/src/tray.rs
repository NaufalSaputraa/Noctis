use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, LoadIconW, PostMessageW,
    SetForegroundWindow, TrackPopupMenu, HICON, IDI_APPLICATION, MF_CHECKED, MF_POPUP, MF_SEPARATOR,
    MF_STRING, MF_UNCHECKED, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    WM_APP, WM_NULL,
};

use crate::dock::DockCandidate;

/// Custom window message delivered by the System Tray icon.
pub const WM_TRAY_ICON: u32 = WM_APP + 101;

const TRAY_ICON_ID: u32 = 1;
const CMD_TOGGLE_VISIBLE: usize = 1;
const CMD_TOGGLE_PRIVACY: usize = 2;
const CMD_RECALL: usize = 3;
const CMD_EXIT: usize = 4;
const CMD_TOGGLE_MUTE: usize = 5;
const CMD_OPEN_SETTINGS: usize = 6;
const CMD_TOGGLE_GHOST: usize = 7;
const CMD_DOCK_AUTO: usize = 10;
const CMD_DOCK_BASE: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayCommand {
    OpenSettings,
    ToggleVisible,
    ToggleGhostMode,
    ToggleScreenSharePrivacy,
    ToggleMute,
    RecallPet,
    SelectDockAuto,
    SelectDock { hwnd: isize, process_name: String },
    Exit,
}

/// Native Win32 System Tray icon (`Shell_NotifyIconW`) with `TaskbarCreated` recovery.
pub struct TrayIcon {
    hwnd: HWND,
    tip: String,
    added: bool,
}

impl TrayIcon {
    pub fn new(hwnd: HWND, tip: &str) -> Self {
        let mut tray = Self {
            hwnd,
            tip: tip.to_string(),
            added: false,
        };
        tray.add();
        tray
    }

    /// Re-registers the tray icon (called after `explorer.exe` restarts and broadcasts `TaskbarCreated`).
    pub fn recreate(&mut self) {
        self.added = false;
        self.add();
    }

    fn build_data(&self) -> NOTIFYICONDATAW {
        let icon = load_app_icon();
        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_ICON_ID,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_TRAY_ICON,
            hIcon: icon,
            ..Default::default()
        };

        let utf16: Vec<u16> = self.tip.encode_utf16().collect();
        let max_len = data.szTip.len().saturating_sub(1);
        let copy_len = utf16.len().min(max_len);
        data.szTip[..copy_len].copy_from_slice(&utf16[..copy_len]);
        data
    }

    fn add(&mut self) {
        let data = self.build_data();
        if unsafe { Shell_NotifyIconW(NIM_ADD, &data).as_bool() } {
            self.added = true;
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        if self.added {
            let data = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self.hwnd,
                uID: TRAY_ICON_ID,
                ..Default::default()
            };
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &data);
            }
            self.added = false;
        }
    }
}

fn load_app_icon() -> HICON {
    unsafe {
        if let Ok(hmodule) = GetModuleHandleW(None) {
            // MAKEINTRESOURCEW(1): matches icon resource ID "1" embedded by build.rs.
            if let Ok(icon) = LoadIconW(hmodule, PCWSTR(std::ptr::without_provenance::<u16>(1))) {
                return icon;
            }
        }
        LoadIconW(None, IDI_APPLICATION).unwrap_or_default()
    }
}

/// Displays the native context menu (including Target Dock Picker submenu) at the cursor position.
pub fn show_context_menu(
    hwnd: HWND,
    visible: bool,
    ghost_mode: bool,
    exclude_from_capture: bool,
    muted: bool,
    active_dock_process: Option<&str>,
    dock_candidates: &[DockCandidate],
) -> Option<TrayCommand> {
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        let toggle_label = if visible {
            w!("Hide Pet (Ctrl+Shift+H)")
        } else {
            w!("Show Pet (Ctrl+Shift+H)")
        };
        let privacy_flags = if exclude_from_capture {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING | MF_UNCHECKED
        };
        let ghost_flags = if ghost_mode {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING | MF_UNCHECKED
        };
        let mute_flags = if muted {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING | MF_UNCHECKED
        };

        let _ = AppendMenuW(
            menu,
            MF_STRING,
            CMD_OPEN_SETTINGS,
            w!("Open Settings Studio"),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, CMD_TOGGLE_VISIBLE, toggle_label);
        let _ = AppendMenuW(
            menu,
            ghost_flags,
            CMD_TOGGLE_GHOST,
            w!("Ghost Mode (Click-Through)"),
        );
        let _ = AppendMenuW(
            menu,
            privacy_flags,
            CMD_TOGGLE_PRIVACY,
            w!("Hide from Screen Share (Opt-in)"),
        );
        let _ = AppendMenuW(
            menu,
            mute_flags,
            CMD_TOGGLE_MUTE,
            w!("Mute Sound Effects"),
        );

        // Target Dock Picker submenu.
        if let Ok(dock_menu) = CreatePopupMenu() {
            let auto_flags = if active_dock_process.is_none() {
                MF_STRING | MF_CHECKED
            } else {
                MF_STRING | MF_UNCHECKED
            };
            let _ = AppendMenuW(
                dock_menu,
                auto_flags,
                CMD_DOCK_AUTO,
                w!("Auto (Windows Taskbar)"),
            );
            if !dock_candidates.is_empty() {
                let _ = AppendMenuW(dock_menu, MF_SEPARATOR, 0, None);
            }
            for (idx, cand) in dock_candidates.iter().enumerate() {
                let is_selected = active_dock_process
                    .is_some_and(|p| p.eq_ignore_ascii_case(&cand.process_name));
                let flags = if is_selected {
                    MF_STRING | MF_CHECKED
                } else {
                    MF_STRING | MF_UNCHECKED
                };
                let label = if cand.title.is_empty() {
                    cand.process_name.clone()
                } else {
                    format!("{} — {}", cand.process_name, cand.title)
                };
                let wide = HSTRING::from(label);
                let _ = AppendMenuW(dock_menu, flags, CMD_DOCK_BASE + idx, &wide);
            }
            let _ = AppendMenuW(
                menu,
                MF_POPUP,
                dock_menu.0 as usize,
                w!("Target Dock Picker"),
            );
        }

        let _ = AppendMenuW(menu, MF_STRING, CMD_RECALL, w!("Recall Pet to Corner"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, CMD_EXIT, w!("Exit"));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_LEFTALIGN | TPM_BOTTOMALIGN,
            pt.x,
            pt.y,
            0,
            hwnd,
            None,
        );
        let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);

        let id = cmd.0 as usize;
        match id {
            CMD_OPEN_SETTINGS => Some(TrayCommand::OpenSettings),
            CMD_TOGGLE_VISIBLE => Some(TrayCommand::ToggleVisible),
            CMD_TOGGLE_GHOST => Some(TrayCommand::ToggleGhostMode),
            CMD_TOGGLE_PRIVACY => Some(TrayCommand::ToggleScreenSharePrivacy),
            CMD_TOGGLE_MUTE => Some(TrayCommand::ToggleMute),
            CMD_RECALL => Some(TrayCommand::RecallPet),
            CMD_DOCK_AUTO => Some(TrayCommand::SelectDockAuto),
            CMD_EXIT => Some(TrayCommand::Exit),
            x if x >= CMD_DOCK_BASE => {
                let idx = x - CMD_DOCK_BASE;
                dock_candidates.get(idx).map(|c| TrayCommand::SelectDock {
                    hwnd: c.hwnd,
                    process_name: c.process_name.clone(),
                })
            }
            _ => None,
        }
    }
}
