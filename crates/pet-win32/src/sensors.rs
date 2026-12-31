use std::path::Path;

use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::Shell::{
    SHQueryUserNotificationState, QUNS_BUSY, QUNS_PRESENTATION_MODE,
    QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId,
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PowerStatus {
    pub battery_saver: bool,
    pub battery_percent: Option<u8>,
    pub on_ac: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ForegroundAppKind {
    pub is_video: bool,
    pub is_reader: bool,
    pub is_coding: bool,
}

/// Passive fullscreen/presentation check via `SHQueryUserNotificationState` (zero hooks/capture).
pub fn is_fullscreen_app_active() -> bool {
    match unsafe { SHQueryUserNotificationState() } {
        Ok(state) => {
            state == QUNS_BUSY
                || state == QUNS_RUNNING_D3D_FULL_SCREEN
                || state == QUNS_PRESENTATION_MODE
        }
        Err(_) => false,
    }
}

/// Returns seconds since the user's last keyboard/mouse input via `GetLastInputInfo`.
pub fn user_idle_seconds() -> f32 {
    let mut lii = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    if unsafe { !GetLastInputInfo(&mut lii).as_bool() } {
        return 0.0;
    }
    let now_ms = unsafe { GetTickCount64() } as u32;
    let elapsed_ms = now_ms.wrapping_sub(lii.dwTime);
    elapsed_ms as f32 / 1000.0
}

/// Reads Windows Battery Saver state and charge percentage via `GetSystemPowerStatus`.
pub fn query_power_status() -> PowerStatus {
    let mut status = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut status).is_err() } {
        return PowerStatus {
            battery_saver: false,
            battery_percent: None,
            on_ac: true,
        };
    }
    let battery_percent = if status.BatteryLifePercent <= 100 {
        Some(status.BatteryLifePercent)
    } else {
        None
    };
    PowerStatus {
        battery_saver: status.SystemStatusFlag != 0,
        battery_percent,
        on_ac: status.ACLineStatus == 1,
    }
}

/// Classifies the current foreground window passively using process name + window title.
pub fn classify_foreground_app(self_hwnd: HWND) -> ForegroundAppKind {
    let fg = unsafe { GetForegroundWindow() };
    if fg.is_invalid() || fg == self_hwnd {
        return ForegroundAppKind::default();
    }

    let proc_lower = query_process_name(fg)
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let mut title_buf = [0u16; 256];
    let title_len = unsafe { GetWindowTextW(fg, &mut title_buf) };
    let title_lower = String::from_utf16_lossy(&title_buf[..title_len.max(0) as usize])
        .to_ascii_lowercase();

    let is_dedicated_video_player = matches!(
        proc_lower.as_str(),
        "vlc.exe" | "mpv.exe" | "mpc-hc64.exe" | "mpc-be64.exe" | "potplayermini64.exe"
            | "video.ui.exe" | "microsoft.media.player.exe"
    );
    let is_browser = matches!(
        proc_lower.as_str(),
        "chrome.exe" | "msedge.exe" | "firefox.exe" | "brave.exe" | "opera.exe" | "arc.exe"
            | "vivaldi.exe"
    );
    let title_has_video = [
        "youtube", "netflix", "twitch", "prime video", "disney+", "bilibili", "crunchyroll",
        "plex", "vimeo",
    ]
    .iter()
    .any(|kw| title_lower.contains(kw));
    let is_video = is_dedicated_video_player || (is_browser && title_has_video);

    let is_reader = matches!(
        proc_lower.as_str(),
        "acrobat.exe" | "acrord32.exe" | "sumatrapdf.exe" | "obsidian.exe" | "notion.exe"
            | "winword.exe" | "onenote.exe" | "calibre.exe" | "kindle.exe"
    ) || title_lower.ends_with(".pdf")
        || title_lower.contains(" - pdf");

    let is_coding = matches!(
        proc_lower.as_str(),
        "code.exe"
            | "antigravity.exe"
            | "cursor.exe"
            | "windsurf.exe"
            | "windowsterminal.exe"
            | "wt.exe"
            | "zed.exe"
            | "idea64.exe"
            | "clion64.exe"
            | "rustrover64.exe"
            | "pycharm64.exe"
            | "webstorm64.exe"
            | "goland64.exe"
            | "rider64.exe"
            | "devenv.exe"
            | "nvim.exe"
            | "nvim-qt.exe"
            | "sublime_text.exe"
    );

    ForegroundAppKind {
        is_video,
        is_reader,
        is_coding,
    }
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
