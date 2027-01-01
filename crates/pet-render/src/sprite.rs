use std::collections::HashMap;
use std::io::Cursor;
use std::sync::Arc;

use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};

/// Pre-decoded sprite pack shared via `Arc` across one or more `PetEntity` instances.
///
/// Decoded `Pixmap` buffers are **deduplicated by unique PNG asset path**, so state aliases
/// (e.g. `fall` -> `coyote_shock.png`, `zipping` -> `holding.png`) share a single GPU/CPU buffer.
#[derive(Debug, Clone)]
pub struct SpriteSheetPack {
    pub id: String,
    pub auto_flip_x: bool,
    textures: HashMap<String, Arc<Pixmap>>,
    state_to_path: HashMap<String, String>,
}

impl SpriteSheetPack {
    /// Decodes raw PNG buffers keyed by state name into premultiplied `tiny_skia::Pixmap`s.
    pub fn from_png_entries(
        id: String,
        auto_flip_x: bool,
        state_pngs: &[(String, Vec<u8>)],
    ) -> Result<Self, String> {
        let mut textures: HashMap<String, Arc<Pixmap>> = HashMap::new();
        let mut state_to_path: HashMap<String, String> = HashMap::new();
        for (state_key, bytes) in state_pngs {
            let pixmap = decode_png_to_pixmap(bytes)
                .map_err(|e| format!("failed decoding '{state_key}' in pack '{id}': {e}"))?;
            textures.insert(state_key.clone(), Arc::new(pixmap));
            state_to_path.insert(state_key.clone(), state_key.clone());
        }
        if textures.is_empty() {
            return Err(format!("pack '{id}' contains no decodable sprites"));
        }
        Ok(Self {
            id,
            auto_flip_x,
            textures,
            state_to_path,
        })
    }

    /// Decodes manifest states while deduplicating shared PNG asset paths across aliases.
    pub fn from_manifest_assets(
        id: String,
        auto_flip_x: bool,
        state_paths: &[(String, String)],
        asset_bytes: &std::collections::BTreeMap<String, Vec<u8>>,
    ) -> Result<Self, String> {
        let mut textures: HashMap<String, Arc<Pixmap>> = HashMap::new();
        let mut state_to_path: HashMap<String, String> = HashMap::new();

        for (state_key, rel_path) in state_paths {
            let Some(bytes) = asset_bytes.get(rel_path) else {
                continue;
            };
            if !textures.contains_key(rel_path) {
                let pixmap = decode_png_to_pixmap(bytes)
                    .map_err(|e| format!("failed decoding '{rel_path}' in pack '{id}': {e}"))?;
                textures.insert(rel_path.clone(), Arc::new(pixmap));
            }
            state_to_path.insert(state_key.clone(), rel_path.clone());
        }

        if textures.is_empty() {
            return Err(format!("pack '{id}' contains no decodable sprites"));
        }
        Ok(Self {
            id,
            auto_flip_x,
            textures,
            state_to_path,
        })
    }

    /// Resolves a sprite using the deterministic 24-pose state fallback chain.
    pub fn resolve_sprite(&self, state_key: &str) -> Option<&Pixmap> {
        let chain: &[&str] = match state_key {
            "idle_blink" => &["idle_blink", "idle"],
            "walk_1" => &["walk_1", "walk", "idle"],
            "walk_2" => &["walk_2", "walk_1", "walk", "idle"],
            "walk_3" => &["walk_3", "walk_1", "walk", "idle"],
            "walk_4" => &["walk_4", "walk_2", "walk_1", "walk", "idle"],
            "walk" => &["walk", "walk_1", "idle"],
            "wave" => &["wave", "petted", "idle"],
            "sleep" => &["sleep", "idle"],
            "drag_swing" => &["drag_swing", "dragged", "coyote_shock", "fall", "idle"],
            "dragged" => &["dragged", "coyote_shock", "fall", "idle"],
            "petted" => &["petted", "vibing_music", "idle"],
            "vibing_music" => &["vibing_music", "idle"],
            "coding_buddy" => &["coding_buddy", "idle"],
            "celebrate" => &["celebrate", "wave", "petted", "vibing_music", "idle"],
            "coyote_shock" => &["coyote_shock", "fall", "idle"],
            "fall" => &["fall", "coyote_shock", "idle"],
            "jump" => &["jump", "coyote_shock", "fall", "idle"],
            "land_squish" => &["land_squish", "idle"],
            "compress_stomp" => &["compress_stomp", "holding", "idle"],
            "holding" | "file_drop_hover" | "zipping" | "scanning_ocr" | "organizing" => {
                &[state_key, "holding", "idle"]
            }
            "perch" => &["perch", "idle"],
            "stretch" => &["stretch", "idle"],
            "peek" => &["peek", "idle"],
            "climb_1" => &["climb_1", "perch", "idle"],
            "climb_2" => &["climb_2", "climb_1", "perch", "idle"],
            other => &[other, "idle"],
        };
        for key in chain {
            if let Some(path) = self.state_to_path.get(*key) {
                if let Some(pm) = self.textures.get(path) {
                    return Some(pm.as_ref());
                }
            }
        }
        self.textures.values().next().map(|a| a.as_ref())
    }

    pub fn sprite_count(&self) -> usize {
        self.state_to_path.len()
    }

    pub fn unique_texture_count(&self) -> usize {
        self.textures.len()
    }
}

fn decode_png_to_pixmap(bytes: &[u8]) -> Result<Pixmap, String> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let src = &buf[..info.buffer_size()];

    let mut pixmap = Pixmap::new(info.width, info.height)
        .ok_or_else(|| format!("invalid sprite dimensions {}x{}", info.width, info.height))?;
    let dst = pixmap.data_mut();
    let count = (info.width as usize) * (info.height as usize);

    match info.color_type {
        png::ColorType::Rgba => {
            for i in 0..count {
                let o = i * 4;
                let a = src[o + 3] as u32;
                dst[o] = ((src[o] as u32 * a + 127) / 255) as u8;
                dst[o + 1] = ((src[o + 1] as u32 * a + 127) / 255) as u8;
                dst[o + 2] = ((src[o + 2] as u32 * a + 127) / 255) as u8;
                dst[o + 3] = a as u8;
            }
        }
        png::ColorType::Rgb => {
            for i in 0..count {
                let si = i * 3;
                let di = i * 4;
                dst[di] = src[si];
                dst[di + 1] = src[si + 1];
                dst[di + 2] = src[si + 2];
                dst[di + 3] = 255;
            }
        }
        png::ColorType::GrayscaleAlpha => {
            for i in 0..count {
                let si = i * 2;
                let di = i * 4;
                let a = src[si + 1] as u32;
                let g = ((src[si] as u32 * a + 127) / 255) as u8;
                dst[di] = g;
                dst[di + 1] = g;
                dst[di + 2] = g;
                dst[di + 3] = a as u8;
            }
        }
        png::ColorType::Grayscale => {
            for (i, &g) in src.iter().enumerate().take(count) {
                let di = i * 4;
                dst[di] = g;
                dst[di + 1] = g;
                dst[di + 2] = g;
                dst[di + 3] = 255;
            }
        }
        other => return Err(format!("unsupported PNG color type: {other:?}")),
    }

    Ok(pixmap)
}

/// Decodes a pack preview PNG, downscales it cleanly to `target_px x target_px`,
/// and returns a `data:image/png;base64,...` URI suitable for the Character Gallery.
pub fn encode_preview_thumbnail_data_url(png_bytes: &[u8], target_px: u32) -> Option<String> {
    let src = decode_png_to_pixmap(png_bytes).ok()?;
    let target = target_px.clamp(24, 128);
    let mut dst = Pixmap::new(target, target)?;
    let sw = src.width() as f32;
    let sh = src.height() as f32;
    let scale = (target as f32) / sw.max(sh).max(1.0);
    let tx = Transform::from_scale(scale, scale).post_translate(
        (target as f32 - sw * scale) * 0.5,
        (target as f32 - sh * scale) * 0.5,
    );
    let paint = PixmapPaint {
        quality: FilterQuality::Bilinear,
        ..PixmapPaint::default()
    };
    dst.draw_pixmap(0, 0, src.as_ref(), &paint, tx, None);
    let out_png = dst.encode_png().ok()?;
    Some(format!("data:image/png;base64,{}", base64_encode(&out_png)))
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}
