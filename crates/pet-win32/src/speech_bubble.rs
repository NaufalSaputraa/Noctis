use std::cell::RefCell;
use std::sync::OnceLock;

use tiny_skia::{Color, FillRule, LineCap, Paint, PathBuilder, Pixmap, Stroke, Transform};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION, HDC};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassExW, SetWindowDisplayAffinity,
    SetWindowPos, ShowWindow, UpdateLayeredWindow, HWND_TOPMOST, MA_NOACTIVATE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA,
    UPDATE_LAYERED_WINDOW_FLAGS, WDA_NONE, WM_MOUSEACTIVATE, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::dib::PersistentDib;
use crate::glass_arc::monitor_work_rect_for_point;
use crate::text_render::{
    draw_text_centered, fill_rounded_rect, measure_text_width, monitor_dpi_scale_for_point,
    pixmap_to_bgra, stroke_rounded_rect,
};

const BUBBLE_CLASS_NAME: PCWSTR = w!("NoctisSpeechBubble");
static BUBBLE_CLASS: OnceLock<()> = OnceLock::new();

#[derive(Default)]
struct BubbleState {
    text: String,
    remaining: f32,
    total_duration: f32,
    width: u32,
    height: u32,
    tail_up: bool,
    visible: bool,
    last_alpha: u8,
    last_pos: (i32, i32),
}

thread_local! {
    static BUBBLE_STATE: RefCell<BubbleState> = RefCell::new(BubbleState::default());
}

/// Thin HiDPI click-through glass speech bubble rendered with `fontdue` and `tiny-skia`.
pub struct SpeechBubble {
    hwnd: HWND,
    dib: PersistentDib,
}

impl SpeechBubble {
    pub fn new() -> Result<Self, String> {
        ensure_bubble_class()?;
        let hinstance = unsafe { GetModuleHandleW(None).map_err(|e| e.to_string())? };
        let ex_style = WS_EX_LAYERED
            | WS_EX_TOPMOST
            | WS_EX_NOACTIVATE
            | WS_EX_TOOLWINDOW
            | WS_EX_TRANSPARENT;
        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                BUBBLE_CLASS_NAME,
                w!(""),
                WS_POPUP,
                0,
                0,
                160,
                44,
                None,
                None,
                hinstance,
                None,
            )
            .map_err(|e| format!("CreateWindowExW(SpeechBubble) failed: {e}"))?
        };
        unsafe {
            let _ = SetWindowDisplayAffinity(hwnd, WDA_NONE);
        }
        let dib = PersistentDib::new(160, 44)
            .map_err(|e| format!("PersistentDib::new(SpeechBubble) failed: {e}"))?;
        Ok(Self { hwnd, dib })
    }

    pub fn is_visible(&self) -> bool {
        BUBBLE_STATE.with(|s| s.borrow().visible)
    }

    /// Shows a brief glass speech bubble above (or below when near top edge) `(anchor_x, anchor_y)`.
    pub fn show(&mut self, anchor_x: i32, anchor_y: i32, pet_h: i32, text: &str, duration_secs: f32) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }
        let (is_music, display_text) = match trimmed.strip_prefix("♪ ") {
            Some(rest) => (true, rest.trim()),
            None => (false, trimmed),
        };
        let scale = monitor_dpi_scale_for_point(anchor_x, anchor_y);
        let font_px = 12.5 * scale;
        let pad_x = 12.0 * scale;
        let icon_w = if is_music { 14.0 * scale } else { 0.0 };
        let text_w = measure_text_width(false, display_text, font_px);
        let max_w = 320.0 * scale;
        let min_w = 72.0 * scale;
        let box_w = (text_w + icon_w + pad_x * 2.0).clamp(min_w, max_w);
        let box_h = 30.0 * scale;
        let tail_h = 7.0 * scale;
        let margin = 4.0 * scale;

        let w = (box_w + margin * 2.0).ceil() as u32;
        let h = (box_h + tail_h + margin * 2.0).ceil() as u32;

        let (wx, wy, wr, wb) = monitor_work_rect_for_point(anchor_x, anchor_y);
        let raw_x = anchor_x - (w as i32) / 2;
        let raw_y_above = anchor_y - (h as i32) - (4.0 * scale) as i32;
        let tail_up = raw_y_above < wy + 6;
        let px = raw_x.clamp(wx + 6, (wr - w as i32 - 6).max(wx + 6));
        let py = if tail_up {
            (anchor_y + pet_h + (2.0 * scale) as i32).clamp(wy + 6, (wb - h as i32 - 6).max(wy + 6))
        } else {
            raw_y_above.clamp(wy + 6, (wb - h as i32 - 6).max(wy + 6))
        };
        let tail_x = ((anchor_x - px) as f32).clamp(margin + 18.0 * scale, margin + box_w - 18.0 * scale);

        let _ = self.dib.ensure_size(w, h);
        let bgra = render_bubble_bgra(
            w,
            h,
            margin,
            box_w,
            box_h,
            tail_h,
            scale,
            tail_up,
            tail_x,
            is_music,
            display_text,
            font_px,
        );
        self.dib.write_bgra(&bgra);

        let dur = duration_secs.max(0.8);
        BUBBLE_STATE.with(|s| {
            let mut st = s.borrow_mut();
            st.text = trimmed.to_string();
            st.remaining = dur;
            st.total_duration = dur;
            st.width = w;
            st.height = h;
            st.tail_up = tail_up;
            st.visible = true;
            st.last_alpha = 255;
            st.last_pos = (px, py);
        });

        self.present(w, h, px, py, 255);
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
        }
    }

    /// Advances bubble lifetime, gently follows `(anchor_x, anchor_y)`, and fades out in final 0.35s.
    pub fn tick(&mut self, anchor_x: i32, anchor_y: i32, pet_h: i32, dt: f32) {
        let update = BUBBLE_STATE.with(|s| {
            let mut st = s.borrow_mut();
            if !st.visible {
                return None;
            }
            st.remaining -= dt.max(0.0);
            if st.remaining <= 0.0 {
                return Some((false, 0u32, 0u32, 0i32, 0i32, 0u8));
            }
            let alpha = if st.remaining < 0.35 {
                ((st.remaining / 0.35).clamp(0.0, 1.0) * 255.0).round() as u8
            } else {
                255
            };
            let scale = monitor_dpi_scale_for_point(anchor_x, anchor_y);
            let (wx, wy, wr, wb) = monitor_work_rect_for_point(anchor_x, anchor_y);
            let raw_x = anchor_x - (st.width as i32) / 2;
            let raw_y_above = anchor_y - (st.height as i32) - (4.0 * scale) as i32;
            let px = raw_x.clamp(wx + 6, (wr - st.width as i32 - 6).max(wx + 6));
            let py = if st.tail_up || raw_y_above < wy + 6 {
                (anchor_y + pet_h + (2.0 * scale) as i32)
                    .clamp(wy + 6, (wb - st.height as i32 - 6).max(wy + 6))
            } else {
                raw_y_above.clamp(wy + 6, (wb - st.height as i32 - 6).max(wy + 6))
            };
            let changed = (px, py) != st.last_pos || alpha != st.last_alpha;
            st.last_pos = (px, py);
            st.last_alpha = alpha;
            if changed {
                Some((true, st.width, st.height, px, py, alpha))
            } else {
                None
            }
        });

        match update {
            Some((false, ..)) => self.hide(),
            Some((true, w, h, px, py, alpha)) => self.present(w, h, px, py, alpha),
            None => {}
        }
    }

    pub fn hide(&self) {
        BUBBLE_STATE.with(|s| {
            let mut st = s.borrow_mut();
            st.visible = false;
            st.remaining = 0.0;
        });
        unsafe {
            let _ = SetWindowDisplayAffinity(self.hwnd, WDA_NONE);
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    fn present(&self, width: u32, height: u32, x: i32, y: i32, alpha: u8) {
        let size = SIZE {
            cx: width as i32,
            cy: height as i32,
        };
        let pt_src = POINT { x: 0, y: 0 };
        let pt_dst = POINT { x, y };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            let _ = UpdateLayeredWindow(
                self.hwnd,
                HDC::default(),
                Some(&pt_dst),
                Some(&size),
                self.dib.hdc(),
                Some(&pt_src),
                COLORREF(0),
                Some(&blend),
                UPDATE_LAYERED_WINDOW_FLAGS(ULW_ALPHA.0),
            );
        }
    }
}

impl Drop for SpeechBubble {
    fn drop(&mut self) {
        unsafe {
            let _ = SetWindowDisplayAffinity(self.hwnd, WDA_NONE);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_bubble_bgra(
    w: u32,
    h: u32,
    margin: f32,
    box_w: f32,
    box_h: f32,
    tail_h: f32,
    scale: f32,
    tail_up: bool,
    tail_x: f32,
    is_music: bool,
    text: &str,
    font_px: f32,
) -> Vec<u8> {
    let mut pm = Pixmap::new(w, h).unwrap_or_else(|| Pixmap::new(1, 1).expect("1x1 pixmap"));
    let r = 10.0 * scale;
    let fill = Color::from_rgba8(0x0E, 0x15, 0x2B, 0xEB);
    let border = Color::from_rgba8(0x63, 0x66, 0xF1, 0xEE);

    let box_y = if tail_up { margin + tail_h } else { margin };
    let half_tw = 6.0 * scale;
    let mut pb = PathBuilder::new();
    if tail_up {
        let ty = box_y + 1.0 * scale;
        pb.move_to(tail_x - half_tw, ty);
        pb.line_to(tail_x + half_tw, ty);
        pb.line_to(tail_x, margin);
    } else {
        let ty = box_y + box_h - 1.0 * scale;
        pb.move_to(tail_x - half_tw, ty);
        pb.line_to(tail_x + half_tw, ty);
        pb.line_to(tail_x, ty + tail_h);
    }
    pb.close();
    if let Some(tri) = pb.finish() {
        let mut p = Paint::default();
        p.set_color(fill);
        p.anti_alias = true;
        pm.fill_path(&tri, &p, FillRule::Winding, Transform::identity(), None);
    }

    fill_rounded_rect(&mut pm, margin, box_y, box_w, box_h, r, fill);
    stroke_rounded_rect(&mut pm, margin, box_y, box_w, box_h, r, 1.5 * scale, border);

    let text_cx = if is_music {
        draw_mini_note_icon(&mut pm, margin + 15.0 * scale, box_y + box_h * 0.5 + 2.5 * scale, scale);
        margin + 10.0 * scale + (box_w - 10.0 * scale) * 0.5
    } else {
        margin + box_w * 0.5
    };

    draw_text_centered(
        &mut pm,
        false,
        text,
        font_px,
        text_cx,
        box_y + box_h * 0.5,
        [0xF1, 0xF5, 0xFF, 0xFF],
    );

    pixmap_to_bgra(&pm)
}

fn draw_mini_note_icon(pm: &mut Pixmap, nx: f32, ny: f32, scale: f32) {
    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(0x81, 0x8C, 0xF8, 0xFF));
    paint.anti_alias = true;
    if let Some(head) = PathBuilder::from_circle(nx - 2.2 * scale, ny + 1.0 * scale, 2.7 * scale) {
        pm.fill_path(&head, &paint, FillRule::Winding, Transform::identity(), None);
    }
    let stroke = Stroke {
        width: 1.8 * scale,
        line_cap: LineCap::Round,
        ..Stroke::default()
    };
    let mut stem = PathBuilder::new();
    stem.move_to(nx, ny + 1.0 * scale);
    stem.line_to(nx, ny - 7.0 * scale);
    stem.line_to(nx + 4.8 * scale, ny - 4.8 * scale);
    if let Some(path) = stem.finish() {
        pm.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }
}

fn ensure_bubble_class() -> Result<(), String> {
    if BUBBLE_CLASS.get().is_some() {
        return Ok(());
    }
    let hinstance = unsafe { GetModuleHandleW(None).map_err(|e| e.to_string())? };
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(bubble_wnd_proc),
        hInstance: hinstance.into(),
        lpszClassName: BUBBLE_CLASS_NAME,
        ..Default::default()
    };
    unsafe {
        RegisterClassExW(&wc);
    }
    let _ = BUBBLE_CLASS.set(());
    Ok(())
}

unsafe extern "system" fn bubble_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}
