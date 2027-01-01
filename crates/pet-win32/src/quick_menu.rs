use std::cell::RefCell;
use std::sync::OnceLock;

use tiny_skia::{Color, Pixmap};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION, HDC};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, LoadCursorW, RegisterClassExW, SetCursor,
    SetForegroundWindow, SetWindowDisplayAffinity, SetWindowPos, ShowWindow, UpdateLayeredWindow,
    HWND_TOPMOST, IDC_ARROW, MA_NOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW,
    SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA, UPDATE_LAYERED_WINDOW_FLAGS, WDA_NONE, WM_KEYDOWN,
    WM_KILLFOCUS, WM_LBUTTONDOWN, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_RBUTTONUP, WM_SETCURSOR,
    WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::dib::PersistentDib;
use crate::glass_arc::monitor_work_rect_for_point;
use crate::text_render::{
    draw_text_wrapped, fill_rounded_rect, monitor_dpi_scale_for_point, pixmap_to_bgra,
    stroke_rounded_rect,
};

const QUICK_MENU_CLASS_NAME: PCWSTR = w!("NoctisGlassQuickMenu");
static QUICK_MENU_CLASS: OnceLock<()> = OnceLock::new();

const ITEM_COUNT: usize = 6;
const BASE_MENU_W: f32 = 224.0;
const BASE_ROW_H: f32 = 34.0;
const BASE_PAD: f32 = 8.0;
const VK_ESCAPE: usize = 0x1B;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickMenuAction {
    ToggleGhostMode,
    ToggleFollowCursor,
    TogglePomodoro,
    SwitchCharacter,
    OpenStudio,
    ToggleHide,
}

#[derive(Debug, Clone)]
pub struct QuickMenuState {
    pub ghost_mode: bool,
    pub follow_cursor: bool,
    pub pomodoro_running: bool,
    pub next_pack_name: String,
}

pub fn encode_quick_action(action: QuickMenuAction) -> usize {
    match action {
        QuickMenuAction::ToggleGhostMode => 1,
        QuickMenuAction::ToggleFollowCursor => 2,
        QuickMenuAction::TogglePomodoro => 3,
        QuickMenuAction::SwitchCharacter => 4,
        QuickMenuAction::OpenStudio => 5,
        QuickMenuAction::ToggleHide => 6,
    }
}

pub fn decode_quick_action(code: usize) -> Option<QuickMenuAction> {
    match code {
        1 => Some(QuickMenuAction::ToggleGhostMode),
        2 => Some(QuickMenuAction::ToggleFollowCursor),
        3 => Some(QuickMenuAction::TogglePomodoro),
        4 => Some(QuickMenuAction::SwitchCharacter),
        5 => Some(QuickMenuAction::OpenStudio),
        6 => Some(QuickMenuAction::ToggleHide),
        _ => None,
    }
}

struct MenuUiState {
    wake_hwnd: isize,
    wake_msg: u32,
    visible: bool,
    scale: f32,
    pos: (i32, i32),
    hovered: Option<usize>,
    labels: Vec<String>,
    active_flags: Vec<bool>,
    dib: Option<PersistentDib>,
}

thread_local! {
    static MENU_STATE: RefCell<Option<MenuUiState>> = const { RefCell::new(None) };
}

/// Compact HiDPI Glass Quick Menu opened on right-click directly over any pet.
pub struct GlassQuickMenu {
    hwnd: HWND,
}

impl GlassQuickMenu {
    pub fn new(wake_hwnd: HWND, wake_msg: u32) -> Result<Self, String> {
        ensure_menu_class()?;
        let hinstance = unsafe { GetModuleHandleW(None).map_err(|e| e.to_string())? };
        let ex_style = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                QUICK_MENU_CLASS_NAME,
                w!(""),
                WS_POPUP,
                0,
                0,
                224,
                220,
                None,
                None,
                hinstance,
                None,
            )
            .map_err(|e| format!("CreateWindowExW(GlassQuickMenu) failed: {e}"))?
        };
        unsafe {
            let _ = SetWindowDisplayAffinity(hwnd, WDA_NONE);
        }
        let dib = PersistentDib::new(224, 220)
            .map_err(|e| format!("PersistentDib::new(GlassQuickMenu) failed: {e}"))?;

        MENU_STATE.with(|slot| {
            *slot.borrow_mut() = Some(MenuUiState {
                wake_hwnd: wake_hwnd.0 as isize,
                wake_msg,
                visible: false,
                scale: 1.0,
                pos: (0, 0),
                hovered: None,
                labels: Vec::new(),
                active_flags: Vec::new(),
                dib: Some(dib),
            });
        });

        Ok(Self { hwnd })
    }

    pub fn is_visible(&self) -> bool {
        MENU_STATE.with(|slot| slot.borrow().as_ref().is_some_and(|s| s.visible))
    }

    pub fn show(&mut self, anchor_x: i32, anchor_y: i32, state: QuickMenuState) {
        let scale = monitor_dpi_scale_for_point(anchor_x, anchor_y);
        let w = (BASE_MENU_W * scale).ceil() as u32;
        let h = ((BASE_PAD * 2.0 + BASE_ROW_H * ITEM_COUNT as f32) * scale).ceil() as u32;

        let (wx, wy, wr, wb) = monitor_work_rect_for_point(anchor_x, anchor_y);
        let px = anchor_x.clamp(wx + 6, (wr - w as i32 - 6).max(wx + 6));
        let py = (anchor_y - h as i32).clamp(wy + 6, (wb - h as i32 - 6).max(wy + 6));

        let switch_label = if state.next_pack_name.is_empty() {
            "Switch Character".to_string()
        } else {
            format!("Switch → {}", state.next_pack_name)
        };
        let labels = vec![
            if state.ghost_mode {
                "Ghost Mode: ON".to_string()
            } else {
                "Ghost Mode: OFF".to_string()
            },
            if state.follow_cursor {
                "Follow Cursor: ON".to_string()
            } else {
                "Follow Cursor: OFF".to_string()
            },
            if state.pomodoro_running {
                "Pause Pomodoro".to_string()
            } else {
                "Start Pomodoro".to_string()
            },
            switch_label,
            "Open Control Studio".to_string(),
            "Sleep / Hide Pet".to_string(),
        ];
        let active_flags = vec![
            state.ghost_mode,
            state.follow_cursor,
            state.pomodoro_running,
            false,
            false,
            false,
        ];

        MENU_STATE.with(|slot| {
            if let Some(st) = slot.borrow_mut().as_mut() {
                st.scale = scale;
                st.pos = (px, py);
                st.hovered = None;
                st.labels = labels;
                st.active_flags = active_flags;
                st.visible = true;
            }
        });

        render_menu_to_hwnd(self.hwnd);
        unsafe {
            let _ = SetWindowDisplayAffinity(self.hwnd, WDA_NONE);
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
            let _ = SetForegroundWindow(self.hwnd);
        }
    }

    pub fn hide(&mut self) {
        hide_menu(self.hwnd);
    }
}

impl Drop for GlassQuickMenu {
    fn drop(&mut self) {
        unsafe {
            let _ = SetWindowDisplayAffinity(self.hwnd, WDA_NONE);
            let _ = DestroyWindow(self.hwnd);
        }
        MENU_STATE.with(|slot| {
            *slot.borrow_mut() = None;
        });
    }
}

fn hide_menu(hwnd: HWND) {
    MENU_STATE.with(|slot| {
        if let Some(st) = slot.borrow_mut().as_mut() {
            st.visible = false;
            st.hovered = None;
        }
    });
    unsafe {
        let _ = SetWindowDisplayAffinity(hwnd, WDA_NONE);
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
}

fn row_for_y(py: f32, scale: f32) -> Option<usize> {
    let top = BASE_PAD * scale;
    let row_h = BASE_ROW_H * scale;
    if py < top {
        return None;
    }
    let idx = ((py - top) / row_h) as usize;
    if idx < ITEM_COUNT {
        Some(idx)
    } else {
        None
    }
}

fn render_menu_to_hwnd(hwnd: HWND) {
    MENU_STATE.with(|slot| {
        let mut guard = slot.borrow_mut();
        let Some(st) = guard.as_mut() else { return };
        if !st.visible {
            return;
        }
        let s = st.scale;
        let w = (BASE_MENU_W * s).ceil() as u32;
        let h = ((BASE_PAD * 2.0 + BASE_ROW_H * ITEM_COUNT as f32) * s).ceil() as u32;

        let Some(mut pm) = Pixmap::new(w, h) else {
            return;
        };

        let glass = Color::from_rgba8(0x0E, 0x15, 0x2B, 0xEE);
        let border = Color::from_rgba8(0x63, 0x66, 0xF1, 0xE6);
        let hover_bg = Color::from_rgba8(0x63, 0x66, 0xF1, 0x4A);
        let active_bg = Color::from_rgba8(0x63, 0x66, 0xF1, 0x26);
        let dot_active = Color::from_rgba8(0x81, 0x8C, 0xF8, 0xFF);
        let dot_inactive = Color::from_rgba8(0x3B, 0x47, 0x6E, 0xCC);

        fill_rounded_rect(&mut pm, 1.0, 1.0, w as f32 - 2.0, h as f32 - 2.0, 12.0 * s, glass);
        stroke_rounded_rect(
            &mut pm,
            1.0,
            1.0,
            w as f32 - 2.0,
            h as f32 - 2.0,
            12.0 * s,
            1.5 * s,
            border,
        );

        let pad = BASE_PAD * s;
        let row_h = BASE_ROW_H * s;
        let font_px = 12.5 * s;

        for (i, label) in st.labels.iter().enumerate() {
            let ry = pad + i as f32 * row_h;
            let rx = pad;
            let rw = w as f32 - pad * 2.0;
            let is_hov = st.hovered == Some(i);
            let is_act = st.active_flags.get(i).copied().unwrap_or(false);

            if is_hov {
                fill_rounded_rect(&mut pm, rx, ry + 1.0 * s, rw, row_h - 2.0 * s, 7.0 * s, hover_bg);
            } else if is_act {
                fill_rounded_rect(&mut pm, rx, ry + 1.0 * s, rw, row_h - 2.0 * s, 7.0 * s, active_bg);
            }

            if i < 3 {
                let dot_c = if is_act { dot_active } else { dot_inactive };
                fill_rounded_rect(
                    &mut pm,
                    rx + 10.0 * s,
                    ry + row_h * 0.5 - 3.5 * s,
                    7.0 * s,
                    7.0 * s,
                    3.5 * s,
                    dot_c,
                );
            }

            let text_x = if i < 3 { rx + 24.0 * s } else { rx + 12.0 * s };
            let text_rgba = if is_hov || is_act {
                [0xFF, 0xFF, 0xFF, 0xFF]
            } else {
                [0xDC, 0xE3, 0xF7, 0xFF]
            };
            let _ = draw_text_wrapped(
                &mut pm,
                is_hov,
                label,
                font_px,
                text_x,
                ry + (row_h - font_px) * 0.5 - 1.0 * s,
                rw - 28.0 * s,
                font_px + 2.0 * s,
                text_rgba,
            );
        }

        let bgra = pixmap_to_bgra(&pm);
        let Some(dib) = st.dib.as_mut() else { return };
        if dib.ensure_size(w, h).is_err() {
            return;
        }
        dib.write_bgra(&bgra);
        let size = SIZE {
            cx: w as i32,
            cy: h as i32,
        };
        let pt_src = POINT { x: 0, y: 0 };
        let pt_dst = POINT {
            x: st.pos.0,
            y: st.pos.1,
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            let _ = UpdateLayeredWindow(
                hwnd,
                HDC::default(),
                Some(&pt_dst),
                Some(&size),
                dib.hdc(),
                Some(&pt_src),
                COLORREF(0),
                Some(&blend),
                UPDATE_LAYERED_WINDOW_FLAGS(ULW_ALPHA.0),
            );
        }
    });
}

fn ensure_menu_class() -> Result<(), String> {
    if QUICK_MENU_CLASS.get().is_some() {
        return Ok(());
    }
    let hinstance = unsafe { GetModuleHandleW(None).map_err(|e| e.to_string())? };
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(quick_menu_wnd_proc),
        hInstance: hinstance.into(),
        lpszClassName: QUICK_MENU_CLASS_NAME,
        ..Default::default()
    };
    unsafe {
        RegisterClassExW(&wc);
    }
    let _ = QUICK_MENU_CLASS.set(());
    Ok(())
}

unsafe extern "system" fn quick_menu_wnd_proc(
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
        WM_MOUSEMOVE => {
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let changed = MENU_STATE.with(|slot| {
                let mut guard = slot.borrow_mut();
                let Some(st) = guard.as_mut() else {
                    return false;
                };
                let next = row_for_y(py, st.scale);
                if next != st.hovered {
                    st.hovered = next;
                    true
                } else {
                    false
                }
            });
            if changed {
                render_menu_to_hwnd(hwnd);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let dispatch = MENU_STATE.with(|slot| {
                let guard = slot.borrow();
                let st = guard.as_ref()?;
                let idx = row_for_y(py, st.scale)?;
                let action = match idx {
                    0 => QuickMenuAction::ToggleGhostMode,
                    1 => QuickMenuAction::ToggleFollowCursor,
                    2 => QuickMenuAction::TogglePomodoro,
                    3 => QuickMenuAction::SwitchCharacter,
                    4 => QuickMenuAction::OpenStudio,
                    5 => QuickMenuAction::ToggleHide,
                    _ => return None,
                };
                Some((st.wake_hwnd, st.wake_msg, encode_quick_action(action)))
            });
            hide_menu(hwnd);
            if let Some((wake_hwnd, wake_msg, code)) = dispatch {
                let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                    HWND(wake_hwnd as *mut _),
                    wake_msg,
                    WPARAM(code),
                    LPARAM(0),
                );
            }
            LRESULT(0)
        }
        WM_RBUTTONUP | WM_KILLFOCUS => {
            hide_menu(hwnd);
            LRESULT(0)
        }
        WM_KEYDOWN if wparam.0 == VK_ESCAPE => {
            hide_menu(hwnd);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
