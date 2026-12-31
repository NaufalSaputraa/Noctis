use std::cell::RefCell;
use std::f32::consts::PI;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use tiny_skia::{Color, FillRule, LineCap, Paint, PathBuilder, Pixmap, Stroke, Transform};
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION, HDC, MONITORINFO,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, IsWindow, PostMessageW,
    RegisterClassExW, SetWindowLongPtrW, SetWindowPos, ShowWindow, UpdateLayeredWindow,
    CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, HWND_TOPMOST, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE,
    ULW_ALPHA, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_RBUTTONDOWN, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::dib::PersistentDib;
use crate::text_render::{draw_text_centered, monitor_dpi_scale_for_point, pixmap_to_bgra};

const BASE_ARC_W: f32 = 344.0;
const BASE_ARC_H: f32 = 204.0;
const BASE_ARC_CX: f32 = 172.0;
const BASE_ARC_CY: f32 = 170.0;
const BASE_ARC_INNER_R: f32 = 44.0;
const BASE_ARC_OUTER_R: f32 = 152.0;
const BASE_CLOSE_R: f32 = 18.0;

/// Returns the active monitor's work area `(left, top, right, bottom)` containing `(x, y)`.
pub fn monitor_work_rect_for_point(x: i32, y: i32) -> (i32, i32, i32, i32) {
    unsafe {
        let hmon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut info).as_bool() {
            (
                info.rcWork.left,
                info.rcWork.top,
                info.rcWork.right,
                info.rcWork.bottom,
            )
        } else {
            (0, 0, 1920, 1080)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropCategory {
    Image,
    Video,
    Folder,
    Document,
}

impl DropCategory {
    pub fn classify(files: &[PathBuf]) -> Self {
        if files.len() == 1 && files[0].is_dir() {
            return Self::Folder;
        }
        if !files.is_empty()
            && files
                .iter()
                .all(|p| is_ext(p, &["png", "jpg", "jpeg", "webp", "bmp", "gif"]))
        {
            return Self::Image;
        }
        if !files.is_empty()
            && files
                .iter()
                .all(|p| is_ext(p, &["mp4", "mkv", "mov", "avi", "webm"]))
        {
            return Self::Video;
        }
        Self::Document
    }
}

fn is_ext(path: &Path, exts: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|s| exts.iter().any(|x| s.eq_ignore_ascii_case(x)))
        .unwrap_or(false)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArcAction {
    OpenMakeFit,
    BackToRoot,
    FitDiscord10,
    FitDiscord20,
    FitEmail2,
    FitWebp,
    ReadOcr,
    OrganizeFolder,
    QuickZip,
    KeepInPocket,
    AiExplain,
    Recycle5s,
    Close,
}

#[derive(Debug, Clone, Copy)]
struct ArcItem {
    label: &'static str,
    action: ArcAction,
}

fn items_for(cat: DropCategory, submenu: bool, ai_enabled: bool) -> Vec<ArcItem> {
    if submenu {
        return vec![
            ArcItem { label: "‹ Back", action: ArcAction::BackToRoot },
            ArcItem { label: "< 10 MB", action: ArcAction::FitDiscord10 },
            ArcItem { label: "< 20 MB", action: ArcAction::FitDiscord20 },
            ArcItem { label: "Email", action: ArcAction::FitEmail2 },
            ArcItem { label: "WebP", action: ArcAction::FitWebp },
        ];
    }
    match cat {
        DropCategory::Image => vec![
            ArcItem { label: "Make Fit ›", action: ArcAction::OpenMakeFit },
            ArcItem { label: "Read OCR", action: ArcAction::ReadOcr },
            ArcItem { label: "Quick ZIP", action: ArcAction::QuickZip },
            ArcItem { label: "Pocket", action: ArcAction::KeepInPocket },
            ArcItem { label: "Recycle", action: ArcAction::Recycle5s },
        ],
        DropCategory::Video => vec![
            ArcItem { label: "Make Fit ›", action: ArcAction::OpenMakeFit },
            ArcItem { label: "Quick ZIP", action: ArcAction::QuickZip },
            ArcItem { label: "Pocket", action: ArcAction::KeepInPocket },
            ArcItem { label: "Recycle", action: ArcAction::Recycle5s },
        ],
        DropCategory::Folder => vec![
            ArcItem { label: "Organize", action: ArcAction::OrganizeFolder },
            ArcItem { label: "Quick ZIP", action: ArcAction::QuickZip },
            ArcItem { label: "Pocket", action: ArcAction::KeepInPocket },
            ArcItem { label: "Recycle", action: ArcAction::Recycle5s },
        ],
        DropCategory::Document => {
            let mut v = vec![
                ArcItem { label: "Quick ZIP", action: ArcAction::QuickZip },
                ArcItem { label: "Pocket", action: ArcAction::KeepInPocket },
            ];
            if ai_enabled {
                v.push(ArcItem { label: "AI Explain", action: ArcAction::AiExplain });
            }
            v.push(ArcItem { label: "Recycle", action: ArcAction::Recycle5s });
            v
        }
    }
}

struct ArcUiState {
    category: DropCategory,
    submenu: bool,
    ai_enabled: bool,
    hovered: Option<usize>,
    dpi_scale: f32,
    wake_hwnd: isize,
    wake_msg: u32,
}

thread_local! {
    static ARC_UI: RefCell<Option<ArcUiState>> = const { RefCell::new(None) };
    static ARC_DIB: RefCell<Option<PersistentDib>> = const { RefCell::new(None) };
}

static ARC_CLASS: OnceLock<()> = OnceLock::new();

/// DPI-aware semicircular glass arc menu rendered with `tiny-skia` + pure-Rust `fontdue` text.
pub struct GlassArcMenu {
    hwnd: HWND,
    wake_hwnd: HWND,
    wake_msg: u32,
    visible: bool,
}

impl GlassArcMenu {
    pub fn new(wake_hwnd: HWND, wake_msg: u32) -> Result<Self, String> {
        ensure_arc_class()?;
        let hinst = unsafe { GetModuleHandleW(None) }.map_err(|e| e.to_string())?;
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                w!("PetCompanionGlassArc"),
                w!("PetGlassArcMenu"),
                WS_POPUP,
                0,
                0,
                BASE_ARC_W as i32,
                BASE_ARC_H as i32,
                None,
                None,
                hinst,
                None,
            )
        }
        .map_err(|e| format!("CreateWindowExW(GlassArcMenu) failed: {e}"))?;
        ARC_DIB.with(|slot| {
            *slot.borrow_mut() = PersistentDib::new(BASE_ARC_W as u32, BASE_ARC_H as u32).ok();
        });
        Ok(Self {
            hwnd,
            wake_hwnd,
            wake_msg,
            visible: false,
        })
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn show(&mut self, anchor_x: i32, anchor_y: i32, category: DropCategory, ai_enabled: bool) {
        self.show_internal(anchor_x, anchor_y, category, false, ai_enabled);
    }

    pub fn show_submenu(&mut self, category: DropCategory, submenu: bool, ai_enabled: bool) {
        ARC_UI.with(|slot| {
            if let Some(st) = slot.borrow_mut().as_mut() {
                st.category = category;
                st.submenu = submenu;
                st.ai_enabled = ai_enabled;
                st.hovered = None;
            }
        });
        render_arc_to_hwnd(self.hwnd);
    }

    fn show_internal(
        &mut self,
        anchor_x: i32,
        anchor_y: i32,
        category: DropCategory,
        submenu: bool,
        ai_enabled: bool,
    ) {
        let scale = monitor_dpi_scale_for_point(anchor_x, anchor_y);
        let arc_w = (BASE_ARC_W * scale).round() as i32;
        let arc_h = (BASE_ARC_H * scale).round() as i32;
        let arc_cy = (BASE_ARC_CY * scale).round() as i32;

        ARC_UI.with(|slot| {
            *slot.borrow_mut() = Some(ArcUiState {
                category,
                submenu,
                ai_enabled,
                hovered: None,
                dpi_scale: scale,
                wake_hwnd: self.wake_hwnd.0 as isize,
                wake_msg: self.wake_msg,
            });
        });

        let (wl, wt, wr, wb) = monitor_work_rect_for_point(anchor_x, anchor_y);
        let x = (anchor_x - arc_w / 2).clamp(wl + 8, (wr - arc_w - 8).max(wl + 8));
        let y = (anchor_y - arc_cy + (8.0 * scale) as i32).clamp(wt + 8, (wb - arc_h - 8).max(wt + 8));
        self.visible = true;
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 1);
            let _ = SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                x,
                y,
                arc_w,
                arc_h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
        render_arc_to_hwnd(self.hwnd);
    }

    pub fn hide(&mut self) {
        self.visible = false;
        ARC_UI.with(|slot| {
            *slot.borrow_mut() = None;
        });
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }
}

impl Drop for GlassArcMenu {
    fn drop(&mut self) {
        ARC_DIB.with(|slot| {
            *slot.borrow_mut() = None;
        });
        unsafe {
            if !self.hwnd.is_invalid() && IsWindow(self.hwnd).as_bool() {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

fn hit_test_sector(px: f32, py: f32, count: usize, scale: f32) -> Option<usize> {
    let cx = BASE_ARC_CX * scale;
    let cy = BASE_ARC_CY * scale;
    let dx = px - cx;
    let dy = py - cy;
    let dist = (dx * dx + dy * dy).sqrt();
    if dist <= BASE_CLOSE_R * scale {
        return Some(usize::MAX);
    }
    if dist < BASE_ARC_INNER_R * scale || dist > BASE_ARC_OUTER_R * scale || dy > 6.0 * scale || count == 0 {
        return None;
    }
    let mut angle = dy.atan2(dx);
    if angle < 0.0 {
        angle += 2.0 * PI;
    }
    if !(PI..=2.0 * PI).contains(&angle) {
        return None;
    }
    let t = (angle - PI) / PI;
    let idx = (t * count as f32).floor() as usize;
    Some(idx.min(count - 1))
}

fn build_sector_path(cx: f32, cy: f32, start_a: f32, end_a: f32, r_in: f32, r_out: f32) -> Option<tiny_skia::Path> {
    let steps = 20usize;
    let mut pb = PathBuilder::new();
    for i in 0..=steps {
        let a = start_a + (end_a - start_a) * (i as f32 / steps as f32);
        let x = cx + a.cos() * r_out;
        let y = cy + a.sin() * r_out;
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    for i in (0..=steps).rev() {
        let a = start_a + (end_a - start_a) * (i as f32 / steps as f32);
        pb.line_to(cx + a.cos() * r_in, cy + a.sin() * r_in);
    }
    pb.close();
    pb.finish()
}

fn render_arc_to_hwnd(hwnd: HWND) {
    let Some((items, hovered, scale)) = ARC_UI.with(|slot| {
        let g = slot.borrow();
        let st = g.as_ref()?;
        Some((items_for(st.category, st.submenu, st.ai_enabled), st.hovered, st.dpi_scale))
    }) else {
        return;
    };

    let arc_w = (BASE_ARC_W * scale).round() as u32;
    let arc_h = (BASE_ARC_H * scale).round() as u32;
    let cx = BASE_ARC_CX * scale;
    let cy = BASE_ARC_CY * scale;
    let r_in = BASE_ARC_INNER_R * scale;
    let r_out = BASE_ARC_OUTER_R * scale;
    let close_r = BASE_CLOSE_R * scale;

    let Some(mut pixmap) = Pixmap::new(arc_w, arc_h) else {
        return;
    };
    pixmap.fill(Color::TRANSPARENT);

    let count = items.len().max(1);
    let span = PI / count as f32;
    let gap = 0.022f32;
    for i in 0..items.len() {
        let a0 = PI + i as f32 * span + gap;
        let a1 = PI + (i + 1) as f32 * span - gap;
        let is_hover = hovered == Some(i);
        if let Some(path) = build_sector_path(cx, cy, a0, a1, r_in, r_out) {
            let mut fill = Paint::default();
            fill.set_color(if is_hover {
                Color::from_rgba8(0x63, 0x66, 0xF1, 0xE6)
            } else {
                Color::from_rgba8(0x0E, 0x15, 0x2B, 0xEB)
            });
            fill.anti_alias = true;
            pixmap.fill_path(&path, &fill, FillRule::Winding, Transform::identity(), None);

            let mut border = Paint::default();
            border.set_color(if is_hover {
                Color::from_rgba8(0xA5, 0xB4, 0xFC, 0xFF)
            } else {
                Color::from_rgba8(0x36, 0x46, 0x7A, 0xF0)
            });
            border.anti_alias = true;
            let stroke = Stroke {
                width: 1.5 * scale,
                line_cap: LineCap::Round,
                ..Stroke::default()
            };
            pixmap.stroke_path(&path, &border, &stroke, Transform::identity(), None);
        }
    }

    // Center `×` close circle.
    let mut pb = PathBuilder::new();
    for i in 0..=28 {
        let a = (i as f32 / 28.0) * 2.0 * PI;
        let x = cx + a.cos() * close_r;
        let y = cy + a.sin() * close_r;
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    pb.close();
    if let Some(circle) = pb.finish() {
        let mut fill = Paint::default();
        fill.set_color(if hovered == Some(usize::MAX) {
            Color::from_rgba8(0xE1, 0x1D, 0x48, 0xF2)
        } else {
            Color::from_rgba8(0x0E, 0x15, 0x2B, 0xF5)
        });
        fill.anti_alias = true;
        pixmap.fill_path(&circle, &fill, FillRule::Winding, Transform::identity(), None);

        let mut border = Paint::default();
        border.set_color(Color::from_rgba8(0x81, 0x8C, 0xF8, 0xFF));
        let stroke = Stroke {
            width: 1.6 * scale,
            ..Stroke::default()
        };
        pixmap.stroke_path(&circle, &border, &stroke, Transform::identity(), None);
    }

    // Crisp pure-Rust `fontdue` labels with true premultiplied alpha.
    let mid_r = r_in + (r_out - r_in) * 0.56;
    let font_px = 12.0 * scale;
    let text_rgba = [0xEE, 0xF2, 0xFF, 0xFF];
    for (i, item) in items.iter().enumerate() {
        let a_mid = PI + (i as f32 + 0.5) * span;
        let lx = cx + a_mid.cos() * mid_r;
        let ly = cy + a_mid.sin() * mid_r;
        draw_text_centered(&mut pixmap, true, item.label, font_px, lx, ly, text_rgba);
    }
    draw_text_centered(&mut pixmap, true, "×", 14.0 * scale, cx, cy, text_rgba);

    let bgra = pixmap_to_bgra(&pixmap);
    ARC_DIB.with(|slot| {
        if let Some(dib) = slot.borrow_mut().as_mut() {
            let _ = dib.ensure_size(arc_w, arc_h);
            dib.write_bgra(&bgra);
            unsafe {
                let size = SIZE {
                    cx: arc_w as i32,
                    cy: arc_h as i32,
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

fn ensure_arc_class() -> Result<(), String> {
    let mut err_out: Option<String> = None;
    ARC_CLASS.get_or_init(|| {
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
            lpfnWndProc: Some(arc_wnd_proc),
            hInstance: hinst.into(),
            lpszClassName: w!("PetCompanionGlassArc"),
            ..Default::default()
        };
        if unsafe { RegisterClassExW(&wc) } == 0 {
            err_out = Some("RegisterClassExW(GlassArcMenu) failed".to_string());
        }
    });
    match err_out {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

pub fn encode_arc_action(action: ArcAction) -> usize {
    match action {
        ArcAction::OpenMakeFit => 1,
        ArcAction::BackToRoot => 2,
        ArcAction::FitDiscord10 => 3,
        ArcAction::FitDiscord20 => 4,
        ArcAction::FitEmail2 => 5,
        ArcAction::FitWebp => 6,
        ArcAction::ReadOcr => 7,
        ArcAction::OrganizeFolder => 8,
        ArcAction::QuickZip => 9,
        ArcAction::KeepInPocket => 10,
        ArcAction::AiExplain => 11,
        ArcAction::Recycle5s => 12,
        ArcAction::Close => 99,
    }
}

pub fn decode_arc_action(code: usize) -> ArcAction {
    match code {
        1 => ArcAction::OpenMakeFit,
        2 => ArcAction::BackToRoot,
        3 => ArcAction::FitDiscord10,
        4 => ArcAction::FitDiscord20,
        5 => ArcAction::FitEmail2,
        6 => ArcAction::FitWebp,
        7 => ArcAction::ReadOcr,
        8 => ArcAction::OrganizeFolder,
        9 => ArcAction::QuickZip,
        10 => ArcAction::KeepInPocket,
        11 => ArcAction::AiExplain,
        12 => ArcAction::Recycle5s,
        _ => ArcAction::Close,
    }
}

unsafe extern "system" fn arc_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let changed = ARC_UI.with(|slot| {
                let mut g = slot.borrow_mut();
                let Some(st) = g.as_mut() else {
                    return false;
                };
                let count = items_for(st.category, st.submenu, st.ai_enabled).len();
                let next = hit_test_sector(x, y, count, st.dpi_scale);
                if next != st.hovered {
                    st.hovered = next;
                    true
                } else {
                    false
                }
            });
            if changed {
                render_arc_to_hwnd(hwnd);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let send = ARC_UI.with(|slot| {
                let g = slot.borrow();
                let st = g.as_ref()?;
                let items = items_for(st.category, st.submenu, st.ai_enabled);
                let action = match hit_test_sector(x, y, items.len(), st.dpi_scale) {
                    Some(usize::MAX) | None => ArcAction::Close,
                    Some(i) => items[i].action,
                };
                Some((st.wake_hwnd, st.wake_msg, encode_arc_action(action)))
            });
            if let Some((wake_hwnd, wake_msg, code)) = send {
                let _ = PostMessageW(
                    HWND(wake_hwnd as *mut _),
                    wake_msg,
                    WPARAM(code),
                    LPARAM(0),
                );
            }
            let _ = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
