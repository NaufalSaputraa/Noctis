use std::collections::HashMap;
use std::io::Cursor;

use tiny_skia::Pixmap;

/// Pre-decoded sprite pack shared via `Arc` across one or more `PetEntity` instances.
#[derive(Debug, Clone)]
pub struct SpriteSheetPack {
    pub id: String,
    pub auto_flip_x: bool,
    sprites: HashMap<String, Pixmap>,
}

impl SpriteSheetPack {
    /// Decodes raw PNG buffers keyed by state name into premultiplied `tiny_skia::Pixmap`s.
    pub fn from_png_entries(
        id: String,
        auto_flip_x: bool,
        state_pngs: &[(String, Vec<u8>)],
    ) -> Result<Self, String> {
        let mut sprites = HashMap::new();
        for (state_key, bytes) in state_pngs {
            let pixmap = decode_png_to_pixmap(bytes)
                .map_err(|e| format!("failed decoding '{state_key}' in pack '{id}': {e}"))?;
            sprites.insert(state_key.clone(), pixmap);
        }
        if sprites.is_empty() {
            return Err(format!("pack '{id}' contains no decodable sprites"));
        }
        Ok(Self {
            id,
            auto_flip_x,
            sprites,
        })
    }

    /// Resolves a sprite using the deterministic state fallback chain.
    pub fn resolve_sprite(&self, state_key: &str) -> Option<&Pixmap> {
        let chain: &[&str] = match state_key {
            "walk_1" => &["walk_1", "walk", "idle"],
            "walk_2" => &["walk_2", "walk_1", "walk", "idle"],
            "walk" => &["walk", "walk_1", "idle"],
            "sleep" => &["sleep", "idle"],
            "dragged" => &["dragged", "coyote_shock", "fall", "idle"],
            "petted" => &["petted", "vibing_music", "idle"],
            "vibing_music" => &["vibing_music", "idle"],
            "coding_buddy" => &["coding_buddy", "idle"],
            "coyote_shock" => &["coyote_shock", "fall", "idle"],
            "fall" => &["fall", "coyote_shock", "idle"],
            "compress_stomp" => &["compress_stomp", "holding", "idle"],
            "holding" | "file_drop_hover" | "zipping" | "scanning_ocr" | "organizing" => {
                &[state_key, "holding", "idle"]
            }
            "perch" => &["perch", "idle"],
            other => &[other, "idle"],
        };
        for key in chain {
            if let Some(pm) = self.sprites.get(*key) {
                return Some(pm);
            }
        }
        self.sprites.values().next()
    }

    pub fn sprite_count(&self) -> usize {
        self.sprites.len()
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
