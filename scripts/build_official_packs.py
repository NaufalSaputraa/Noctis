#!/usr/bin/env python3
"""Slice 2x2 character sprite sheets (Sheets 1, 2, 3) into 12-pose sandbox-valid `.petpack` archives.

Usage:
    python scripts/build_official_packs.py

Outputs:
    assets/default-pet/noctis.petpack  (12 poses)
    assets/packs/selene.petpack        (12 poses)
"""

from __future__ import annotations

import io
import zipfile
from collections import deque
from pathlib import Path
from typing import Dict, List, Set, Tuple

from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
RAW_DIR = ROOT / "assets" / "raw"
DEFAULT_PET_DIR = ROOT / "assets" / "default-pet"
PACKS_DIR = ROOT / "assets" / "packs"

CANVAS_SIZE = 256
MAX_CONTENT_SIZE = 240
BOTTOM_MARGIN = 4

SHEET_SPECS: List[Tuple[str, List[Tuple[Tuple[int, int], str]]]] = [
    (
        "sheet",
        [
            ((0, 0), "idle.png"),
            ((1, 0), "vibing_music.png"),
            ((0, 1), "coyote_shock.png"),
            ((1, 1), "holding.png"),
        ],
    ),
    (
        "sheet_2",
        [
            ((0, 0), "walk_1.png"),
            ((1, 0), "walk_2.png"),
            ((0, 1), "sleep.png"),
            ((1, 1), "dragged.png"),
        ],
    ),
    (
        "sheet_3",
        [
            ((0, 0), "petted.png"),
            ((1, 0), "coding_buddy.png"),
            ((0, 1), "compress_stomp.png"),
            ((1, 1), "perch.png"),
        ],
    ),
]

POSE_ORDER: List[str] = [
    "idle.png",
    "walk_1.png",
    "walk_2.png",
    "sleep.png",
    "dragged.png",
    "petted.png",
    "vibing_music.png",
    "coding_buddy.png",
    "coyote_shock.png",
    "holding.png",
    "compress_stomp.png",
    "perch.png",
]


def is_bg_white(r: int, g: int, b: int, lum_thresh: int = 236, sat_thresh: int = 24) -> bool:
    hi = max(r, g, b)
    lo = min(r, g, b)
    return r >= lum_thresh and g >= lum_thresh and b >= lum_thresh and (hi - lo) <= sat_thresh


def remove_edge_background(img: Image.Image) -> Image.Image:
    """Remove white background strictly via 4-edge-connected BFS flood-fill.

    Protects interior white details (Selene's hair/dress, Noctis's eyes/belly) while
    decontaminating anti-aliased white fringes on the outer silhouette.
    """
    rgba = img.convert("RGBA")
    w, h = rgba.size
    pixels = rgba.load()

    bg = bytearray(w * h)
    q: deque[Tuple[int, int]] = deque()

    def try_seed(x: int, y: int) -> None:
        idx = y * w + x
        if bg[idx]:
            return
        r, g, b, a = pixels[x, y]
        if a < 16 or is_bg_white(r, g, b):
            bg[idx] = 1
            q.append((x, y))

    for x in range(w):
        try_seed(x, 0)
        try_seed(x, h - 1)
    for y in range(h):
        try_seed(0, y)
        try_seed(w - 1, y)

    while q:
        cx, cy = q.popleft()
        for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1)):
            nx, ny = cx + dx, cy + dy
            if 0 <= nx < w and 0 <= ny < h:
                idx = ny * w + nx
                if not bg[idx]:
                    r, g, b, a = pixels[nx, ny]
                    if a < 16 or is_bg_white(r, g, b):
                        bg[idx] = 1
                        q.append((nx, ny))

    for y in range(h):
        row = y * w
        for x in range(w):
            if bg[row + x]:
                pixels[x, y] = (0, 0, 0, 0)

    # 1px soft alpha feathering & white-fringe decontamination on silhouette border
    updates: List[Tuple[int, int, Tuple[int, int, int, int]]] = []
    for y in range(h):
        row = y * w
        for x in range(w):
            if bg[row + x]:
                continue
            r, g, b, a = pixels[x, y]
            if a == 0:
                continue

            touches_bg = False
            for dy in (-1, 0, 1):
                ny = y + dy
                if ny < 0 or ny >= h:
                    touches_bg = True
                    break
                nrow = ny * w
                for dx in (-1, 0, 1):
                    if dx == 0 and dy == 0:
                        continue
                    nx = x + dx
                    if nx < 0 or nx >= w or bg[nrow + nx]:
                        touches_bg = True
                        break
                if touches_bg:
                    break

            if not touches_bg:
                continue

            hi = max(r, g, b)
            lo = min(r, g, b)
            sat = hi - lo
            lum = (r * 299 + g * 587 + b * 114) // 1000

            if lum >= 180 and sat <= 36:
                nr = ng = nb = nc = 0
                for dy in (-1, 0, 1):
                    ny = y + dy
                    if ny < 0 or ny >= h:
                        continue
                    nrow = ny * w
                    for dx in (-1, 0, 1):
                        nx = x + dx
                        if nx < 0 or nx >= w or bg[nrow + nx]:
                            continue
                        pr, pg, pb, pa = pixels[nx, ny]
                        pl = (pr * 299 + pg * 587 + pb * 114) // 1000
                        if pa > 200 and pl < 170:
                            nr += pr
                            ng += pg
                            nb += pb
                            nc += 1

                t = max(0.0, min(1.0, (245.0 - lum) / 65.0))
                new_a = int(round(a * (t * t)))
                if new_a <= 10:
                    updates.append((x, y, (0, 0, 0, 0)))
                elif nc > 0:
                    mix = 0.72
                    out_r = int(round((nr // nc) * mix + r * (1.0 - mix)))
                    out_g = int(round((ng // nc) * mix + g * (1.0 - mix)))
                    out_b = int(round((nb // nc) * mix + b * (1.0 - mix)))
                    updates.append((x, y, (out_r, out_g, out_b, new_a)))
                else:
                    updates.append((x, y, (r, g, b, new_a)))

    for x, y, rgba_val in updates:
        pixels[x, y] = rgba_val

    return rgba


def strip_thin_perch_ledge(img: Image.Image) -> Image.Image:
    """Remove thin horizontal ledge lines (<= 5px vertical thickness) in `perch` sprites."""
    w, h = img.size
    pixels = img.load()
    to_clear: List[Tuple[int, int]] = []
    for y in range(int(h * 0.45), int(h * 0.85)):
        # Scan left-to-right for thin vertical spans
        for x in range(w):
            _, _, _, a = pixels[x, y]
            if a <= 16:
                continue
            # Measure vertical opaque thickness around (x, y)
            top = y
            while top > 0 and pixels[x, top - 1][3] > 16 and (y - top) < 8:
                top -= 1
            bot = y
            while bot < h - 1 and pixels[x, bot + 1][3] > 16 and (bot - y) < 8:
                bot += 1
            if (bot - top + 1) <= 5:
                # Only clear if part of a wider horizontal thin run (avoid erasing fine hair tips)
                run_len = 1
                lx = x - 1
                while lx >= 0 and pixels[lx, y][3] > 16 and run_len < 16:
                    run_len += 1
                    lx -= 1
                rx = x + 1
                while rx < w and pixels[rx, y][3] > 16 and run_len < 16:
                    run_len += 1
                    rx += 1
                if run_len >= 12:
                    to_clear.append((x, y))
    for x, y in to_clear:
        pixels[x, y] = (0, 0, 0, 0)
    return img


def trim_and_fit_bottom(img: Image.Image) -> Image.Image:
    """Trim transparent margins and bottom-anchor into a 256x256 RGBA canvas."""
    alpha = img.getchannel("A")
    mask = alpha.point(lambda p: 255 if p > 8 else 0)
    bbox = mask.getbbox()
    if bbox is None:
        return Image.new("RGBA", (CANVAS_SIZE, CANVAS_SIZE), (0, 0, 0, 0))

    cropped = img.crop(bbox)
    cw, ch = cropped.size
    scale = min(MAX_CONTENT_SIZE / cw, MAX_CONTENT_SIZE / ch)
    nw = max(1, int(round(cw * scale)))
    nh = max(1, int(round(ch * scale)))

    resized = cropped.convert("RGBa").resize((nw, nh), Image.Resampling.LANCZOS).convert("RGBA")

    canvas = Image.new("RGBA", (CANVAS_SIZE, CANVAS_SIZE), (0, 0, 0, 0))
    px = (CANVAS_SIZE - nw) // 2
    py = CANVAS_SIZE - BOTTOM_MARGIN - nh
    canvas.paste(resized, (px, py), resized)
    return canvas


def png_bytes(img: Image.Image) -> bytes:
    buf = io.BytesIO()
    img.save(buf, format="PNG", optimize=True)
    return buf.getvalue()


def build_manifest(pack_id: str, name: str, description: str, rim_color: str) -> str:
    return f"""[pack]
schema_version = 1
id = "{pack_id}"
name = "{name}"
author = "NaufalSaputraa"
version = "1.0.0"
render_mode = "sprite_sheet"
license = "MIT"
description = "{description}"

[canvas]
logical_width = 128
logical_height = 128
foot_anchor = [64, 124]
scale_min = 0.5
scale_max = 2.0
auto_flip_x = true
pixelated = false
rim_outline_color = "{rim_color}"
rim_outline_alpha = 0.9

[states.idle]
body = "sprites/idle.png"
fps = 4
loop_anim = true

[states.walk]
body = "sprites/walk_1.png"
fps = 8
loop_anim = true

[states.walk_1]
body = "sprites/walk_1.png"
fps = 8
loop_anim = true

[states.walk_2]
body = "sprites/walk_2.png"
fps = 8
loop_anim = true

[states.sleep]
body = "sprites/sleep.png"
fps = 2
loop_anim = true

[states.dragged]
body = "sprites/dragged.png"
fps = 12
loop_anim = true

[states.petted]
body = "sprites/petted.png"
fps = 12
loop_anim = true

[states.vibing_music]
body = "sprites/vibing_music.png"
fps = 12
loop_anim = true

[states.coding_buddy]
body = "sprites/coding_buddy.png"
fps = 4
loop_anim = true

[states.coyote_shock]
body = "sprites/coyote_shock.png"
fps = 12
loop_anim = true

[states.fall]
body = "sprites/coyote_shock.png"
fps = 12
loop_anim = true

[states.holding]
body = "sprites/holding.png"
fps = 12
loop_anim = true

[states.file_drop_hover]
body = "sprites/holding.png"
fps = 12
loop_anim = true

[states.compress_stomp]
body = "sprites/compress_stomp.png"
fps = 16
loop_anim = true

[states.zipping]
body = "sprites/holding.png"
fps = 16
loop_anim = true

[states.scanning_ocr]
body = "sprites/holding.png"
fps = 16
loop_anim = true

[states.organizing]
body = "sprites/holding.png"
fps = 16
loop_anim = true

[states.perch]
body = "sprites/perch.png"
fps = 4
loop_anim = true
"""


def build_pack(
    prefix: str,
    out_path: Path,
    pack_id: str,
    name: str,
    description: str,
    rim_color: str,
    flip_poses: Set[str],
) -> Dict[str, Image.Image]:
    sprites: Dict[str, Image.Image] = {}

    for suffix, quad_map in SHEET_SPECS:
        src_path = RAW_DIR / f"{prefix}_{suffix}.png"
        if not src_path.exists():
            raise FileNotFoundError(f"Missing raw sheet: {src_path}")
        sheet = Image.open(src_path).convert("RGBA")
        sw, sh = sheet.size
        qw = sw // 2
        qh = sh // 2

        for (col, row), fname in quad_map:
            box = (col * qw, row * qh, (col + 1) * qw, (row + 1) * qh)
            quad = sheet.crop(box)
            cleaned = remove_edge_background(quad)
            if fname == "perch.png":
                cleaned = strip_thin_perch_ledge(cleaned)
            if fname in flip_poses:
                cleaned = cleaned.transpose(Image.Transpose.FLIP_LEFT_RIGHT)
            sprites[fname] = trim_and_fit_bottom(cleaned)

    out_path.parent.mkdir(parents=True, exist_ok=True)
    manifest = build_manifest(pack_id, name, description, rim_color)

    with zipfile.ZipFile(out_path, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=6) as zf:
        zf.writestr("manifest.toml", manifest.encode("utf-8"))
        zf.writestr("preview.png", png_bytes(sprites["idle.png"]))
        for fname in POSE_ORDER:
            zf.writestr(f"sprites/{fname}", png_bytes(sprites[fname]))

    size_kb = out_path.stat().st_size / 1024.0
    print(f"[OK] Built {out_path} ({len(sprites)} poses, {size_kb:.1f} KB)")
    return sprites


def save_dark_preview(
    noctis_sprites: Dict[str, Image.Image],
    selene_sprites: Dict[str, Image.Image],
    preview_path: Path,
) -> None:
    """Render all 24 frames (12 Noctis + 12 Selene) on #070B19 dark background for halo QA."""
    cols = 6
    cell = CANVAS_SIZE + 12
    board = Image.new("RGBA", (cell * cols, cell * 4), (0x07, 0x0B, 0x19, 0xFF))
    for i, name in enumerate(POSE_ORDER):
        r = i // cols
        c = i % cols
        board.alpha_composite(noctis_sprites[name], (c * cell + 6, r * cell + 6))
        board.alpha_composite(selene_sprites[name], (c * cell + 6, (r + 2) * cell + 6))
    preview_path.parent.mkdir(parents=True, exist_ok=True)
    board.save(preview_path, format="PNG")
    print(f"[OK] Wrote 12-pose dark-bg QA sheet: {preview_path}")


def main() -> None:
    # Noctis walk_2 faces left on noctis_sheet_2.png while walk_1 faces right -> flip walk_2.
    noctis_sprites = build_pack(
        prefix="noctis",
        out_path=DEFAULT_PET_DIR / "noctis.petpack",
        pack_id="noctis",
        name="Noctis",
        description="Chibi cyber cat — cute & playful (12 pose)",
        rim_color="#6366F1",
        flip_poses={"walk_2.png"},
    )
    selene_sprites = build_pack(
        prefix="selene",
        out_path=PACKS_DIR / "selene.petpack",
        pack_id="selene",
        name="Selene",
        description="Celestial moon maiden — graceful & serene (12 pose)",
        rim_color="#A78BFA",
        flip_poses=set(),
    )

    qa_out = Path(
        r"C:\Users\Naufal Saputra\.gemini\antigravity\brain"
        r"\c8b5d3fb-8273-41cf-bb3a-e38be933e3a3\scratch\packs_12pose_dark_qa.png"
    )
    save_dark_preview(noctis_sprites, selene_sprites, qa_out)


if __name__ == "__main__":
    main()
