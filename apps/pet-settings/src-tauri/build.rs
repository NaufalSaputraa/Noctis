use std::fs;
use std::path::PathBuf;

fn main() {
    let icon_dir = PathBuf::from("icons");
    let _ = fs::create_dir_all(&icon_dir);
    let icon_path = icon_dir.join("icon.ico");
    if !icon_path.exists() {
        let _ = fs::write(&icon_path, minimal_ico());
    }
    tauri_build::build();
}

fn minimal_ico() -> Vec<u8> {
    const W: usize = 32;
    const H: usize = 32;
    const XOR_LEN: usize = W * H * 4;
    const AND_LEN: usize = 4 * H;
    const BIH_LEN: usize = 40;
    const IMAGE_SIZE: usize = BIH_LEN + XOR_LEN + AND_LEN;
    let mut xor = vec![0u8; XOR_LEN];
    for y in 0..H {
        for x in 0..W {
            let fx = x as f32 - 15.5;
            let fy = y as f32 - 17.5;
            let head = (fx * fx) / 121.0 + (fy * fy) / 90.0 <= 1.0;
            if head {
                let dst = ((H - 1 - y) * W + x) * 4;
                xor[dst] = 0xF1;
                xor[dst + 1] = 0x66;
                xor[dst + 2] = 0x63;
                xor[dst + 3] = 0xFF;
            }
        }
    }
    let mut out = Vec::with_capacity(6 + 16 + IMAGE_SIZE);
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.push(W as u8);
    out.push(H as u8);
    out.push(0);
    out.push(0);
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&(IMAGE_SIZE as u32).to_le_bytes());
    out.extend_from_slice(&(22u32).to_le_bytes());
    out.extend_from_slice(&(BIH_LEN as u32).to_le_bytes());
    out.extend_from_slice(&(W as i32).to_le_bytes());
    out.extend_from_slice(&((H * 2) as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&((XOR_LEN + AND_LEN) as u32).to_le_bytes());
    out.extend_from_slice(&[0u8; 16]);
    out.extend_from_slice(&xor);
    out.resize(out.len() + AND_LEN, 0);
    out
}
