use std::sync::OnceLock;

use windows::core::{w, Result};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{ScreenToClient, AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION, HDC};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, GetWindowLongPtrW, GetWindowRect,
    IsWindow, LoadCursorW, RegisterClassExW, SetCursor, SetWindowDisplayAffinity, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, UpdateLayeredWindow, CS_HREDRAW, CS_VREDRAW, GWL_EXSTYLE,
    HWND_TOPMOST, IDC_ARROW, MA_NOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW,
    SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA, UPDATE_LAYERED_WINDOW_FLAGS, WDA_EXCLUDEFROMCAPTURE,
    WDA_NONE, WM_MOUSEACTIVATE, WM_SETCURSOR, WNDCLASSEXW, WNDPROC, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::dib::PersistentDib;

/// Optional user message used when a caller asks to restore or focus pet state.
pub const WM_PET_RECREATE_REQUEST: u32 = 0x8000 + 201;

const WINDOW_CLASS_NAME: windows::core::PCWSTR = w!("PetCompanionLayeredWindow");

static CLASS_REGISTERED: OnceLock<()> = OnceLock::new();

/// Compact per-entity layered HWND backed by a single persistent `DIBSection`.
pub struct PetWindow {
    hwnd: HWND,
    dib: PersistentDib,
    click_through: bool,
    exclude_from_capture: bool,
    visible: bool,
}

impl PetWindow {
    /// Creates a compact layered HWND with `WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`.
    /// Defaults to `WDA_NONE` (screen-share capture exclusion is strictly opt-in).
    pub fn new(
        width: u32,
        height: u32,
        x: i32,
        y: i32,
        wnd_proc: WNDPROC,
    ) -> Result<Self> {
        ensure_window_class(wnd_proc)?;

        let ex_style = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        let hinstance = unsafe { GetModuleHandleW(None)? };

        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                WINDOW_CLASS_NAME,
                w!("PetCompanion"),
                WS_POPUP,
                x,
                y,
                width as i32,
                height as i32,
                None,
                None,
                hinstance,
                None,
            )?
        };

        let dib = match PersistentDib::new(width, height) {
            Ok(d) => d,
            Err(err) => {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                return Err(err);
            }
        };

        // Explicitly start with WDA_NONE (anti-cheat friendly default).
        let _ = unsafe { SetWindowDisplayAffinity(hwnd, WDA_NONE) };

        Ok(Self {
            hwnd,
            dib,
            click_through: false,
            exclude_from_capture: false,
            visible: false,
        })
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn exclude_from_capture(&self) -> bool {
        self.exclude_from_capture
    }

    /// Presents a premultiplied BGRA frame into the layered HWND using the persistent `DIBSection`.
    pub fn present(
        &mut self,
        bgra: &[u8],
        width: u32,
        height: u32,
        pos: Option<(i32, i32)>,
    ) -> Result<()> {
        self.present_with_alpha(bgra, width, height, pos, 255)
    }

    /// Presents a premultiplied BGRA frame with a hardware-composited master alpha (`0..=255`).
    pub fn present_with_alpha(
        &mut self,
        bgra: &[u8],
        width: u32,
        height: u32,
        pos: Option<(i32, i32)>,
        master_alpha: u8,
    ) -> Result<()> {
        let _ = self.dib.ensure_size(width, height)?;
        self.dib.write_bgra(bgra);

        let pt_dst = pos.map(|(x, y)| POINT { x, y });
        let size = SIZE {
            cx: width as i32,
            cy: height as i32,
        };
        let pt_src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: master_alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };

        unsafe {
            UpdateLayeredWindow(
                self.hwnd,
                HDC::default(),
                pt_dst.as_ref().map(|p| p as *const POINT),
                Some(&size),
                self.dib.hdc(),
                Some(&pt_src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
        }
    }

    /// Moves the layered HWND without redrawing or touching the pixel buffer (`pptDst` only).
    /// Win32 requires `dwFlags = 0` (not `ULW_ALPHA`) when `hdcSrc` and `pblend` are null.
    pub fn move_without_redraw(&mut self, x: i32, y: i32) -> Result<()> {
        let pt_dst = POINT { x, y };
        unsafe {
            UpdateLayeredWindow(
                self.hwnd,
                HDC::default(),
                Some(&pt_dst),
                None,
                HDC::default(),
                None,
                COLORREF(0),
                None,
                UPDATE_LAYERED_WINDOW_FLAGS(0),
            )
        }
    }

    /// Returns the window's screen bounding rectangle `(left, top, right, bottom)`.
    pub fn window_rect(&self) -> Option<(i32, i32, i32, i32)> {
        let mut rect = RECT::default();
        unsafe {
            GetWindowRect(self.hwnd, &mut rect).ok()?;
        }
        Some((rect.left, rect.top, rect.right, rect.bottom))
    }

    /// Dynamically toggles `WS_EX_TRANSPARENT` only when click-through state changes.
    pub fn set_click_through(&mut self, enabled: bool) {
        if self.click_through == enabled {
            return;
        }
        unsafe {
            let current = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            let transparent_bit = WS_EX_TRANSPARENT.0 as isize;
            let updated = if enabled {
                current | transparent_bit
            } else {
                current & !transparent_bit
            };
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, updated);
        }
        self.click_through = enabled;
    }

    /// Configures opt-in screen-share privacy (`WDA_EXCLUDEFROMCAPTURE` vs `WDA_NONE`).
    /// When the window is currently hidden, affinity stays `WDA_NONE` until shown again.
    pub fn set_exclude_from_capture(&mut self, exclude: bool) -> Result<()> {
        self.exclude_from_capture = exclude;
        if self.visible && exclude {
            unsafe { SetWindowDisplayAffinity(self.hwnd, WDA_EXCLUDEFROMCAPTURE) }
        } else {
            unsafe { SetWindowDisplayAffinity(self.hwnd, WDA_NONE) }
        }
    }

    /// Shows (`SW_SHOWNOACTIVATE`) or hides (`SW_HIDE`) without stealing focus.
    /// Automatically resets display affinity to `WDA_NONE` while hidden.
    pub fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
        unsafe {
            if visible {
                let affinity = if self.exclude_from_capture {
                    WDA_EXCLUDEFROMCAPTURE
                } else {
                    WDA_NONE
                };
                let _ = SetWindowDisplayAffinity(self.hwnd, affinity);
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            } else {
                let _ = SetWindowDisplayAffinity(self.hwnd, WDA_NONE);
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }

    /// Returns the current cursor position in window-local client coordinates.
    pub fn cursor_local_pos(&self) -> Option<(i32, i32)> {
        let mut pt = POINT::default();
        unsafe {
            GetCursorPos(&mut pt).ok()?;
            if !ScreenToClient(self.hwnd, &mut pt).as_bool() {
                return None;
            }
        }
        Some((pt.x, pt.y))
    }
}

impl Drop for PetWindow {
    fn drop(&mut self) {
        unsafe {
            if !self.hwnd.is_invalid() && IsWindow(self.hwnd).as_bool() {
                let _ = DestroyWindow(self.hwnd);
            }
        }
        self.hwnd = HWND::default();
    }
}

fn ensure_window_class(wnd_proc: WNDPROC) -> Result<()> {
    let mut reg_err: Option<windows::core::Error> = None;
    CLASS_REGISTERED.get_or_init(|| {
        let proc = wnd_proc.unwrap_or(default_wnd_proc);
        let hinstance = match unsafe { GetModuleHandleW(None) } {
            Ok(h) => h,
            Err(e) => {
                reg_err = Some(e);
                return;
            }
        };
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(proc),
            hInstance: hinstance.into(),
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() },
            lpszClassName: WINDOW_CLASS_NAME,
            ..Default::default()
        };
        let atom = unsafe { RegisterClassExW(&wc) };
        if atom == 0 {
            reg_err = Some(windows::core::Error::from_win32());
        }
    });
    if let Some(err) = reg_err {
        return Err(err);
    }
    Ok(())
}

unsafe extern "system" fn default_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_SETCURSOR => {
            if let Ok(cursor) = LoadCursorW(None, IDC_ARROW) {
                let _ = SetCursor(cursor);
            }
            LRESULT(1)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
