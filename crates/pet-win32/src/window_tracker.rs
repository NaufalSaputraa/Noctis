use pet_core::MonitorInfo;
use windows::Win32::Foundation::{BOOL, HWND, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetWindowRect, IsIconic, IsWindowVisible,
    SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

/// Visible top edge (title bar) of a normal foreground window eligible for Window-Edge Perching.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowEdge {
    pub hwnd: isize,
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub width: f32,
}

/// Passive foreground window tracker (paired with `OutOfContextWinEventHook`).
#[derive(Debug, Default)]
pub struct ActiveWindowTracker {
    last_edge: Option<WindowEdge>,
}

impl ActiveWindowTracker {
    pub fn last_edge(&self) -> Option<WindowEdge> {
        self.last_edge
    }

    /// Queries the current foreground window's visible top edge via DWM extended frame bounds.
    /// Excludes self, shell windows, minimized windows, and fullscreen windows.
    pub fn refresh(&mut self, self_hwnd: HWND, monitors: &[MonitorInfo]) -> Option<WindowEdge> {
        let fg = unsafe { GetForegroundWindow() };
        if fg.is_invalid()
            || fg == self_hwnd
            || !unsafe { IsWindowVisible(fg).as_bool() }
            || unsafe { IsIconic(fg).as_bool() }
        {
            self.last_edge = None;
            return None;
        }

        let mut class_buf = [0u16; 64];
        let class_len = unsafe { GetClassNameW(fg, &mut class_buf) };
        let class_name = String::from_utf16_lossy(&class_buf[..class_len.max(0) as usize]);
        if matches!(
            class_name.as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
        ) {
            self.last_edge = None;
            return None;
        }

        let rc = visible_window_rect(fg)?;
        let width = rc.right - rc.left;
        let height = rc.bottom - rc.top;
        if width < 180 || height < 100 {
            self.last_edge = None;
            return None;
        }

        // Skip maximized/fullscreen windows whose top edge touches or sits above the monitor top.
        let covers_top_or_fullscreen = monitors.iter().any(|m| {
            rc.left <= m.x + 2
                && rc.right >= m.x + m.width - 2
                && rc.top <= m.y + 4
        });
        if covers_top_or_fullscreen {
            self.last_edge = None;
            return None;
        }

        let edge = WindowEdge {
            hwnd: fg.0 as isize,
            left: rc.left as f32,
            right: rc.right as f32,
            top: rc.top as f32,
            width: width as f32,
        };
        self.last_edge = Some(edge);
        Some(edge)
    }
}

fn visible_window_rect(hwnd: HWND) -> Option<RECT> {
    let mut dwm_rc = RECT::default();
    let res = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut dwm_rc as *mut RECT).cast(),
            std::mem::size_of::<RECT>() as u32,
        )
    };
    if res.is_ok() {
        return Some(dwm_rc);
    }
    let mut rc = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut rc).ok()? };
    Some(rc)
}

/// Returns `true` when the OS prefers reduced motion (`SPI_GETCLIENTAREAANIMATION == FALSE`).
pub fn is_reduced_motion_enabled() -> bool {
    let mut anim_enabled = BOOL(1);
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut anim_enabled as *mut BOOL).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    ok.is_ok() && !anim_enabled.as_bool()
}
