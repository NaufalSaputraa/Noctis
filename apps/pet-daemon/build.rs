use std::env;
use std::fs;
use std::path::PathBuf;

const MANIFEST_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0"
          xmlns:asmv3="urn:schemas-microsoft-com:asm.v3">
  <assemblyIdentity version="0.1.0.0" processorArchitecture="*"
                    name="PetCompanion.Daemon" type="win32"/>
  <description>Ambient Desktop Pet Companion</description>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls"
                        version="6.0.0.0" processorArchitecture="*"
                        publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
  <asmv3:application>
    <asmv3:windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </asmv3:windowsSettings>
  </asmv3:application>
</assembly>
"#;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR missing"));
    let icon_path = out_dir.join("pet_companion.ico");
    let ico_bytes = generate_cyber_cat_ico();
    fs::write(&icon_path, ico_bytes).expect("failed to write generated icon");

    let mut res = winresource::WindowsResource::new();
    res.set_icon_with_id(icon_path.to_str().expect("icon path UTF-8"), "1");
    res.set_manifest(MANIFEST_XML);
    res.compile().expect("failed to compile Windows resources");
}

/// Generates a minimal valid 32x32 32-bit BGRA `.ico` depicting Noctis in electric indigo.
fn generate_cyber_cat_ico() -> Vec<u8> {
    const W: usize = 32;
    const H: usize = 32;
    const XOR_LEN: usize = W * H * 4;
    const AND_ROW_BYTES: usize = 4; // 32 bits padded to 4-byte boundary
    const AND_LEN: usize = AND_ROW_BYTES * H;
    const BIH_LEN: usize = 40;
    const IMAGE_SIZE: usize = BIH_LEN + XOR_LEN + AND_LEN;

    let mut xor_pixels = vec![0u8; XOR_LEN];
    for y in 0..H {
        for x in 0..W {
            let fx = x as f32 - 15.5;
            let fy = y as f32 - 17.5;
            // Head oval + two pointy ears.
            let in_head = (fx * fx) / (11.0 * 11.0) + (fy * fy) / (9.5 * 9.5) <= 1.0;
            let in_left_ear = (5..=12).contains(&x)
                && (4..=14).contains(&y)
                && (y as i32) >= 4 + (x as i32 - 5);
            let in_right_ear = (19..=26).contains(&x)
                && (4..=14).contains(&y)
                && (y as i32) >= 4 + (26 - x as i32);

            let (b, g, r, a) = if in_head || in_left_ear || in_right_ear {
                let left_eye = ((x as f32 - 11.5).powi(2) + (y as f32 - 17.5).powi(2)) <= 6.2;
                let right_eye = ((x as f32 - 20.5).powi(2) + (y as f32 - 17.5).powi(2)) <= 6.2;
                let inner_left = (7..=10).contains(&x)
                    && (7..=12).contains(&y)
                    && (y as i32) >= 7 + (x as i32 - 7);
                let inner_right = (21..=24).contains(&x)
                    && (7..=12).contains(&y)
                    && (y as i32) >= 7 + (24 - x as i32);
                if left_eye || right_eye || inner_left || inner_right {
                    (0xF1, 0x66, 0x63, 0xFF) // #6366F1 electric indigo (BGRA)
                } else {
                    (0x33, 0x1A, 0x13, 0xFF) // #131A33 deep navy (BGRA)
                }
            } else {
                (0, 0, 0, 0)
            };

            // BMP inside ICO is bottom-up.
            let dst_y = H - 1 - y;
            let o = (dst_y * W + x) * 4;
            xor_pixels[o] = b;
            xor_pixels[o + 1] = g;
            xor_pixels[o + 2] = r;
            xor_pixels[o + 3] = a;
        }
    }

    let mut out = Vec::with_capacity(6 + 16 + IMAGE_SIZE);
    // ICONDIR (6 bytes)
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // type = ICO
    out.extend_from_slice(&1u16.to_le_bytes()); // image count = 1

    // ICONDIRENTRY (16 bytes)
    out.push(W as u8);
    out.push(H as u8);
    out.push(0); // color count
    out.push(0); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // planes
    out.extend_from_slice(&32u16.to_le_bytes()); // bpp
    out.extend_from_slice(&(IMAGE_SIZE as u32).to_le_bytes());
    out.extend_from_slice(&((6 + 16) as u32).to_le_bytes()); // offset

    // BITMAPINFOHEADER (40 bytes)
    out.extend_from_slice(&(BIH_LEN as u32).to_le_bytes());
    out.extend_from_slice(&(W as i32).to_le_bytes());
    out.extend_from_slice(&((H * 2) as i32).to_le_bytes()); // XOR + AND height
    out.extend_from_slice(&1u16.to_le_bytes()); // planes
    out.extend_from_slice(&32u16.to_le_bytes()); // bitCount
    out.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    out.extend_from_slice(&((XOR_LEN + AND_LEN) as u32).to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes()); // xPelsPerMeter
    out.extend_from_slice(&0i32.to_le_bytes()); // yPelsPerMeter
    out.extend_from_slice(&0u32.to_le_bytes()); // clrUsed
    out.extend_from_slice(&0u32.to_le_bytes()); // clrImportant

    out.extend_from_slice(&xor_pixels);
    out.resize(out.len() + AND_LEN, 0);
    out
}
