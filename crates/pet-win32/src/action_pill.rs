use std::cell::RefCell;
use std::f32::consts::{FRAC_PI_2, TAU};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use tiny_skia::{Color, LineCap, Paint, PathBuilder, Pixmap, Stroke, Transform};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION, HDC};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    GetClientRect, GetWindowLongPtrW, IsWindow, PostMessageW, RegisterClassExW, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, TrackPopupMenu, UpdateLayeredWindow, CS_HREDRAW, CS_VREDRAW,
    GWLP_USERDATA, HWND_TOPMOST, MF_SEPARATOR, MF_STRING, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, ULW_ALPHA,
    WM_LBUTTONDOWN, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP,
};

use crate::dib::PersistentDib;
use crate::glass_arc::monitor_work_rect_for_point;
use crate::text_render::{
    draw_text_centered, draw_text_wrapped, fill_rounded_rect, monitor_dpi_scale_for_point,
    pixmap_to_bgra, stroke_rounded_rect,
};

const CMD_CONVERT_WEBP: usize = 1001;
const CMD_CONVERT_PNG: usize = 1002;
const CMD_CONVERT_JPG: usize = 1003;
const CMD_QUICK_ZIP: usize = 1004;
const CMD_AI_SUMMARIZE: usize = 1005;
const CMD_AI_EXPLAIN: usize = 1006;
const CMD_RECYCLE_BIN: usize = 1007;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropMenuAction {
    ConvertWebp,
    ConvertPng,
    ConvertJpg,
    QuickZip,
    AiSummarize,
    AiExplain,
    FeedToRecycleBin,
}

fn is_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|s| matches!(s.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "webp"))
        .unwrap_or(false)
}

/// Legacy context menu helper retained for compatibility.
pub fn show_drop_action_menu(
    owner: HWND,
    screen_x: i32,
    screen_y: i32,
    files: &[PathBuf],
    has_text: bool,
    ai_enabled: bool,
) -> Option<DropMenuAction> {
    let all_images = !files.is_empty() && files.iter().all(|p| is_image_path(p));
    unsafe {
        let hmenu = CreatePopupMenu().ok()?;
        if all_images {
            let _ = AppendMenuW(hmenu, MF_STRING, CMD_CONVERT_WEBP, w!("Convert -> WebP (strip EXIF)"));
            let _ = AppendMenuW(hmenu, MF_STRING, CMD_CONVERT_PNG, w!("Convert -> PNG"));
            let _ = AppendMenuW(hmenu, MF_STRING, CMD_CONVERT_JPG, w!("Convert -> JPG"));
        }
        if !files.is_empty() {
            let _ = AppendMenuW(hmenu, MF_STRING, CMD_QUICK_ZIP, w!("Quick ZIP Archive"));
        }
        if ai_enabled && (has_text || !files.is_empty()) {
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(hmenu, MF_STRING, CMD_AI_SUMMARIZE, w!("AI: Ringkas"));
            let _ = AppendMenuW(hmenu, MF_STRING, CMD_AI_EXPLAIN, w!("AI: Jelaskan / Rapikan"));
        }
        if !files.is_empty() {
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(hmenu, MF_STRING, CMD_RECYCLE_BIN, w!("Feed to Recycle Bin (Undo 5s)"));
        }

        let cmd = TrackPopupMenu(
            hmenu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            screen_x,
            screen_y,
            0,
            owner,
            None,
        );
        let _ = DestroyMenu(hmenu);

        match cmd.0 as usize {
            CMD_CONVERT_WEBP => Some(DropMenuAction::ConvertWebp),
            CMD_CONVERT_PNG => Some(DropMenuAction::ConvertPng),
            CMD_CONVERT_JPG => Some(DropMenuAction::ConvertJpg),
            CMD_QUICK_ZIP => Some(DropMenuAction::QuickZip),
            CMD_AI_SUMMARIZE => Some(DropMenuAction::AiSummarize),
            CMD_AI_EXPLAIN => Some(DropMenuAction::AiExplain),
            CMD_RECYCLE_BIN => Some(DropMenuAction::FeedToRecycleBin),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PillActionKind {
    UndoRecycle(u64),
    UndoOrganize,
    ConfirmOrganize,
    SaveOcrTxt,
    ProgressRing(u8),
    CopyAndClose,
    Dismiss,
}

struct PillState {
    text: String,
    button_label: String,
    action: PillActionKind,
    dpi_scale: f32,
    btn_left_px: i32,
    wake_hwnd: isize,
    wake_msg: u32,
}

thread_local! {
    static PILL_REGISTRY: RefCell<Option<PillState>> = const { RefCell::new(None) };
    static PILL_DIB: RefCell<Option<PersistentDib>> = const { RefCell::new(None) };
}

static PILL_CLASS: OnceLock<()> = OnceLock::new();

/// Crisp DPI-aware layered floating pill rendered with `tiny-skia` + pure-Rust `fontdue` text.
pub struct FloatingPill {
    hwnd: HWND,
    wake_hwnd: HWND,
    wake_msg: u32,
}

impl FloatingPill {
    pub fn new(wake_hwnd: HWND, wake_msg: u32) -> Result<Self, String> {
        ensure_pill_class()?;
        let hinst = unsafe { GetModuleHandleW(None) }.map_err(|e| e.to_string())?;
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("PetCompanionFloatingPill"),
                w!("PetActionPill"),
                WS_POPUP,
                0,
                0,
                320,
                60,
                None,
                None,
                hinst,
                None,
            )
        }
        .map_err(|e| format!("CreateWindowExW(FloatingPill) failed: {e}"))?;
        PILL_DIB.with(|slot| {
            *slot.borrow_mut() = PersistentDib::new(320, 60).ok();
        });
        Ok(Self {
            hwnd,
            wake_hwnd,
            wake_msg,
        })
    }

    pub fn show(
        &self,
        anchor_x: i32,
        anchor_y: i32,
        text: String,
        button_label: String,
        action: PillActionKind,
    ) {
        let scale = monitor_dpi_scale_for_point(anchor_x, anchor_y);
        let base_w = match action {
            PillActionKind::CopyAndClose => 360.0,
            PillActionKind::ConfirmOrganize => 332.0,
            _ => 316.0,
        };
        let base_h = match action {
            PillActionKind::CopyAndClose => 118.0,
            _ => 58.0,
        };
        let width = (base_w * scale).round() as i32;
        let height = (base_h * scale).round() as i32;
        let btn_w = (72.0 * scale).round() as i32;
        let btn_left_px = width - btn_w - (12.0 * scale).round() as i32;

        PILL_REGISTRY.with(|slot| {
            *slot.borrow_mut() = Some(PillState {
                text,
                button_label,
                action,
                dpi_scale: scale,
                btn_left_px,
                wake_hwnd: self.wake_hwnd.0 as isize,
                wake_msg: self.wake_msg,
            });
        });

        let (wl, wt, wr, wb) = monitor_work_rect_for_point(anchor_x, anchor_y);
        let x = (anchor_x - width / 2).clamp(wl + 8, (wr - width - 8).max(wl + 8));
        let y = (anchor_y - height - (10.0 * scale) as i32).clamp(wt + 8, (wb - height - 8).max(wt + 8));
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 1);
            let _ = SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                x,
                y,
                width,
                height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
        render_pill_to_hwnd(self.hwnd, width as u32, height as u32);
    }

    pub fn hide(&self) {
        PILL_REGISTRY.with(|slot| {
            *slot.borrow_mut() = None;
        });
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    pub fn take_last_text() -> Option<String> {
        PILL_REGISTRY.with(|slot| slot.borrow().as_ref().map(|s| s.text.clone()))
    }
}

impl Drop for FloatingPill {
    fn drop(&mut self) {
        PILL_DIB.with(|slot| {
            *slot.borrow_mut() = None;
        });
        unsafe {
            if !self.hwnd.is_invalid() && IsWindow(self.hwnd).as_bool() {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

fn render_pill_to_hwnd(hwnd: HWND, width: u32, height: u32) {
    let Some((text, btn_label, action, scale, btn_left_px)) = PILL_REGISTRY.with(|slot| {
        let g = slot.borrow();
        let st = g.as_ref()?;
        Some((
            st.text.clone(),
            st.button_label.clone(),
            st.action,
            st.dpi_scale,
            st.btn_left_px,
        ))
    }) else {
        return;
    };

    let Some(mut pixmap) = Pixmap::new(width, height) else {
        return;
    };
    pixmap.fill(Color::TRANSPARENT);

    let wf = width as f32;
    let hf = height as f32;
    let rad = 12.0 * scale;
    fill_rounded_rect(
        &mut pixmap,
        1.0,
        1.0,
        wf - 2.0,
        hf - 2.0,
        rad,
        Color::from_rgba8(0x0E, 0x15, 0x2B, 0xF0),
    );
    stroke_rounded_rect(
        &mut pixmap,
        1.0,
        1.0,
        wf - 2.0,
        hf - 2.0,
        rad,
        1.5 * scale,
        Color::from_rgba8(0x63, 0x66, 0xF1, 0xDD),
    );

    let mut text_x = 14.0 * scale;
    if let PillActionKind::ProgressRing(pct) = action {
        let r = 10.0 * scale;
        let cx = 24.0 * scale;
        let cy = hf * 0.5;
        stroke_ring_arc(&mut pixmap, cx, cy, r, 0.0, TAU, 2.5 * scale, Color::from_rgba8(0x25, 0x32, 0x5C, 0xEE));
        let p = (pct.min(100) as f32) / 100.0;
        if p > 0.01 {
            stroke_ring_arc(
                &mut pixmap,
                cx,
                cy,
                r,
                -FRAC_PI_2,
                -FRAC_PI_2 + p * TAU,
                2.5 * scale,
                Color::from_rgba8(0x81, 0x8C, 0xF8, 0xFF),
            );
        }
        text_x = 42.0 * scale;
    }

    let text_max_w = (btn_left_px as f32 - text_x - 10.0 * scale).max(60.0);
    let body_px = 13.0 * scale;
    draw_text_wrapped(
        &mut pixmap,
        false,
        &text,
        body_px,
        text_x,
        11.0 * scale,
        text_max_w,
        17.0 * scale,
        [0xEE, 0xF2, 0xFF, 0xFF],
    );

    let btn_x = btn_left_px as f32;
    let btn_h = 30.0 * scale;
    let btn_y = (hf - btn_h) * 0.5;
    let btn_w = (wf - btn_x - 12.0 * scale).max(48.0 * scale);
    fill_rounded_rect(
        &mut pixmap,
        btn_x,
        btn_y,
        btn_w,
        btn_h,
        8.0 * scale,
        Color::from_rgba8(0x63, 0x66, 0xF1, 0xFF),
    );
    draw_text_centered(
        &mut pixmap,
        true,
        &btn_label,
        12.5 * scale,
        btn_x + btn_w * 0.5,
        btn_y + btn_h * 0.5,
        [0xEE, 0xF2, 0xFF, 0xFF],
    );

    let bgra = pixmap_to_bgra(&pixmap);
    PILL_DIB.with(|slot| {
        if let Some(dib) = slot.borrow_mut().as_mut() {
            let _ = dib.ensure_size(width, height);
            dib.write_bgra(&bgra);
            unsafe {
                let size = SIZE {
                    cx: width as i32,
                    cy: height as i32,
                };
                let pt_src = POINT { x: 0, y: 0 };
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                let _ = UpdateLayeredWindow(
                    hwnd,
                    HDC::default(),
                    None,
                    Some(&size),
                    dib.hdc(),
                    Some(&pt_src),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                );
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn stroke_ring_arc(
    pixmap: &mut Pixmap,
    cx: f32,
    cy: f32,
    radius: f32,
    start_a: f32,
    end_a: f32,
    width: f32,
    color: Color,
) {
    let steps = 28usize;
    let mut pb = PathBuilder::new();
    for i in 0..=steps {
        let a = start_a + (end_a - start_a) * (i as f32 / steps as f32);
        let x = cx + a.cos() * radius;
        let y = cy + a.sin() * radius;
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    if let Some(path) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color(color);
        paint.anti_alias = true;
        let stroke = Stroke {
            width,
            line_cap: LineCap::Round,
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }
}

fn ensure_pill_class() -> Result<(), String> {
    let mut err_out: Option<String> = None;
    PILL_CLASS.get_or_init(|| {
        let hinst = match unsafe { GetModuleHandleW(None) } {
            Ok(h) => h,
            Err(e) => {
                err_out = Some(e.to_string());
                return;
            }
        };
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(pill_wnd_proc),
            hInstance: hinst.into(),
            lpszClassName: w!("PetCompanionFloatingPill"),
            ..Default::default()
        };
        if unsafe { RegisterClassExW(&wc) } == 0 {
            err_out = Some("RegisterClassExW(FloatingPill) failed".to_string());
        }
    });
    match err_out {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

unsafe extern "system" fn pill_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let payload = PILL_REGISTRY.with(|slot| {
                let guard = slot.borrow();
                let st = guard.as_ref()?;
                let clicked_button = x >= st.btn_left_px;
                let code = if clicked_button {
                    match st.action {
                        PillActionKind::UndoRecycle(id) => (1usize, id as isize),
                        PillActionKind::CopyAndClose => (2usize, 0),
                        PillActionKind::ConfirmOrganize => (4usize, 0),
                        PillActionKind::UndoOrganize => (5usize, 0),
                        PillActionKind::SaveOcrTxt => (6usize, 0),
                        PillActionKind::ProgressRing(_) | PillActionKind::Dismiss => (3usize, 0),
                    }
                } else {
                    (3usize, 0)
                };
                Some((st.wake_hwnd, st.wake_msg, code))
            });
            if let Some((wake_hwnd, wake_msg, (kind, val))) = payload {
                let _ = PostMessageW(
                    HWND(wake_hwnd as *mut _),
                    wake_msg,
                    WPARAM(kind),
                    LPARAM(val),
                );
            }
            let _ = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
