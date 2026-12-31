use std::fs;
use std::sync::OnceLock;

use fontdue::{Font, FontSettings};
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONEAREST};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};

static FONT_REGULAR: OnceLock<Option<Font>> = OnceLock::new();
static FONT_BOLD: OnceLock<Option<Font>> = OnceLock::new();

fn load_system_font(paths: &[&str]) -> Option<Font> {
    for p in paths {
        if let Ok(bytes) = fs::read(p) {
            if let Ok(font) = Font::from_bytes(bytes, FontSettings::default()) {
                return Some(font);
            }
        }
    }
    None
}

fn regular_font() -> Option<&'static Font> {
    FONT_REGULAR
        .get_or_init(|| {
            load_system_font(&[
                r"C:\Windows\Fonts\segoeui.ttf",
                r"C:\Windows\Fonts\arial.ttf",
            ])
        })
        .as_ref()
}

fn bold_font() -> Option<&'static Font> {
    FONT_BOLD
        .get_or_init(|| {
            load_system_font(&[
                r"C:\Windows\Fonts\segoeuib.ttf",
                r"C:\Windows\Fonts\segoeui.ttf",
                r"C:\Windows\Fonts\arialbd.ttf",
                r"C:\Windows\Fonts\arial.ttf",
            ])
        })
        .as_ref()
}

/// Returns effective DPI scale factor (`dpi / 96.0`) for the monitor containing `(x, y)`.
pub fn monitor_dpi_scale_for_point(x: i32, y: i32) -> f32 {
    let mut dx = 96u32;
    let mut dy = 96u32;
    unsafe {
        let hmon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
    }
    (dx as f32 / 96.0).clamp(1.0, 2.5)
}

#[inline]
fn blend_premultiplied_pixel(dst: &mut [u8], src_rgba: [u8; 4], coverage: u8) {
    let sa = (u16::from(src_rgba[3]) * u16::from(coverage) + 127) / 255;
    if sa == 0 {
        return;
    }
    let inv = 255u16.saturating_sub(sa);
    let sr = (u16::from(src_rgba[0]) * sa + 127) / 255;
    let sg = (u16::from(src_rgba[1]) * sa + 127) / 255;
    let sb = (u16::from(src_rgba[2]) * sa + 127) / 255;

    dst[0] = (sr + (u16::from(dst[0]) * inv + 127) / 255).min(255) as u8;
    dst[1] = (sg + (u16::from(dst[1]) * inv + 127) / 255).min(255) as u8;
    dst[2] = (sb + (u16::from(dst[2]) * inv + 127) / 255).min(255) as u8;
    dst[3] = (sa + (u16::from(dst[3]) * inv + 127) / 255).min(255) as u8;
}

/// Measures single-line advance width in pixels using `fontdue`.
pub fn measure_text_width(bold: bool, text: &str, size_px: f32) -> f32 {
    let Some(font) = (if bold { bold_font() } else { regular_font() }) else {
        return 0.0;
    };
    text.chars()
        .map(|ch| font.metrics(ch, size_px).advance_width)
        .sum()
}

/// Renders crisp single-line centered text directly into `tiny_skia::Pixmap` (true premultiplied alpha).
pub fn draw_text_centered(
    pixmap: &mut Pixmap,
    bold: bool,
    text: &str,
    size_px: f32,
    center_x: f32,
    center_y: f32,
    rgba: [u8; 4],
) {
    let Some(font) = (if bold { bold_font() } else { regular_font() }) else {
        return;
    };
    let width = measure_text_width(bold, text, size_px);
    let baseline_y = center_y + size_px * 0.34;
    let start_x = center_x - width * 0.5;
    draw_line_at(pixmap, font, text, size_px, start_x, baseline_y, rgba);
}

/// Renders word-wrapped text directly into `tiny_skia::Pixmap` with true premultiplied alpha.
#[allow(clippy::too_many_arguments)]
pub fn draw_text_wrapped(
    pixmap: &mut Pixmap,
    bold: bool,
    text: &str,
    size_px: f32,
    x: f32,
    top_y: f32,
    max_w: f32,
    line_height: f32,
    rgba: [u8; 4],
) -> f32 {
    let Some(font) = (if bold { bold_font() } else { regular_font() }) else {
        return top_y;
    };
    let mut lines: Vec<String> = Vec::new();
    for para in text.split('\n') {
        let mut current = String::new();
        for word in para.split_whitespace() {
            let candidate = if current.is_empty() {
                word.to_string()
            } else {
                format!("{current} {word}")
            };
            if !current.is_empty() && measure_text_width(bold, &candidate, size_px) > max_w {
                lines.push(current);
                current = word.to_string();
            } else {
                current = candidate;
            }
        }
        if !current.is_empty() {
            lines.push(current);
        }
    }
    let mut y = top_y + size_px * 0.85;
    let max_y = pixmap.height() as f32 - 4.0;
    for line in lines {
        if y > max_y {
            break;
        }
        draw_line_at(pixmap, font, &line, size_px, x, y, rgba);
        y += line_height;
    }
    y
}

fn draw_line_at(
    pixmap: &mut Pixmap,
    font: &Font,
    text: &str,
    size_px: f32,
    start_x: f32,
    baseline_y: f32,
    rgba: [u8; 4],
) {
    let pw = pixmap.width() as i32;
    let ph = pixmap.height() as i32;
    let data = pixmap.data_mut();
    let mut cursor_x = start_x;
    for ch in text.chars() {
        let (metrics, bitmap) = font.rasterize(ch, size_px);
        let gx = cursor_x.round() as i32 + metrics.xmin;
        let gy = baseline_y.round() as i32 - metrics.height as i32 - metrics.ymin;
        for row in 0..metrics.height {
            let py = gy + row as i32;
            if py < 0 || py >= ph {
                continue;
            }
            for col in 0..metrics.width {
                let px = gx + col as i32;
                if px < 0 || px >= pw {
                    continue;
                }
                let cov = bitmap[row * metrics.width + col];
                if cov == 0 {
                    continue;
                }
                let o = ((py * pw + px) * 4) as usize;
                blend_premultiplied_pixel(&mut data[o..o + 4], rgba, cov);
            }
        }
        cursor_x += metrics.advance_width;
    }
}

/// Converts a `tiny_skia::Pixmap` (premultiplied RGBA) to premultiplied BGRA bytes for `DIBSection`.
pub fn pixmap_to_bgra(pixmap: &Pixmap) -> Vec<u8> {
    let src = pixmap.data();
    let mut out = vec![0u8; src.len()];
    for (i, chunk) in src.as_chunks::<4>().0.iter().enumerate() {
        let o = i * 4;
        out[o] = chunk[2];
        out[o + 1] = chunk[1];
        out[o + 2] = chunk[0];
        out[o + 3] = chunk[3];
    }
    out
}

fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    let k = 0.552_284_8 * r;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

pub fn fill_rounded_rect(pixmap: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, r: f32, color: Color) {
    if let Some(path) = rounded_rect_path(x, y, w, h, r) {
        let mut paint = Paint::default();
        paint.set_color(color);
        paint.anti_alias = true;
        pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn stroke_rounded_rect(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    stroke_w: f32,
    color: Color,
) {
    if let Some(path) = rounded_rect_path(x, y, w, h, r) {
        let mut paint = Paint::default();
        paint.set_color(color);
        paint.anti_alias = true;
        let stroke = Stroke {
            width: stroke_w,
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }
}
