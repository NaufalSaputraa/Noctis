#!/usr/bin/env python3
"""Slice 2x2 character sprite sheets (Sheets 1–6) into 24-pose sandbox-valid `.petpack` archives.

Usage:
    python scripts/build_official_packs.py

Outputs:
    assets/default-pet/noctis.petpack  (24 poses)
    assets/packs/selene.petpack        (24 poses)
    <scratch>/packs_24pose_dark_qa.png
    <scratch>/qa_blink_walk_contact.png
    <scratch>/noctis_blink_walk.gif
    <scratch>/selene_blink_walk.gif
"""

from __future__ import annotations

import io
import zipfile
from collections import deque
from pathlib import Path
from typing import Dict, List, Set, Tuple

from PIL import Image, ImageChops, ImageDraw, ImageFilter

ROOT = Path(__file__).resolve().parent.parent
RAW_DIR = ROOT / "assets" / "raw"
DEFAULT_PET_DIR = ROOT / "assets" / "default-pet"
PACKS_DIR = ROOT / "assets" / "packs"
SCRATCH_DIR = Path(
    r"C:\Users\Naufal Saputra\.gemini\antigravity\brain"
    r"\c8b5d3fb-8273-41cf-bb3a-e38be933e3a3\scratch"
)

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
    (
        "sheet_4",
        [
            ((0, 0), "idle_blink.png"),
            ((1, 0), "walk_3.png"),
            ((0, 1), "walk_4.png"),
            ((1, 1), "wave.png"),
        ],
    ),
    (
        "sheet_5",
        [
            ((0, 0), "drag_swing.png"),
            ((1, 0), "celebrate.png"),
            ((0, 1), "jump.png"),
            ((1, 1), "land_squish.png"),
        ],
    ),
    (
        "sheet_6",
        [
            ((0, 0), "stretch.png"),
            ((1, 0), "peek.png"),
            ((0, 1), "climb_1.png"),
            ((1, 1), "climb_2.png"),
        ],
    ),
]

POSE_ORDER: List[str] = [
    "idle.png",
    "idle_blink.png",
    "walk_1.png",
    "walk_2.png",
    "walk_3.png",
    "walk_4.png",
    "wave.png",
    "sleep.png",
    "dragged.png",
    "drag_swing.png",
    "petted.png",
    "vibing_music.png",
    "coding_buddy.png",
    "celebrate.png",
    "coyote_shock.png",
    "jump.png",
    "land_squish.png",
    "holding.png",
    "compress_stomp.png",
    "perch.png",
    "stretch.png",
    "peek.png",
    "climb_1.png",
    "climb_2.png",
]

WALK_POSES = ["walk_1.png", "walk_2.png", "walk_3.png", "walk_4.png"]


def is_bg_white(r: int, g: int, b: int, lum_thresh: int = 236, sat_thresh: int = 24) -> bool:
    hi = max(r, g, b)
    lo = min(r, g, b)
    return r >= lum_thresh and g >= lum_thresh and b >= lum_thresh and (hi - lo) <= sat_thresh


def remove_edge_background(img: Image.Image) -> Image.Image:
    """Remove white background strictly via 4-edge-connected BFS flood-fill."""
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

    # 1px soft alpha feathering & white-fringe decontamination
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
        for x in range(w):
            _, _, _, a = pixels[x, y]
            if a <= 16:
                continue
            top = y
            while top > 0 and pixels[x, top - 1][3] > 16 and (y - top) < 8:
                top -= 1
            bot = y
            while bot < h - 1 and pixels[x, bot + 1][3] > 16 and (bot - y) < 8:
                bot += 1
            if (bot - top + 1) <= 5:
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


def get_alpha_bbox(img: Image.Image) -> Tuple[int, int, int, int] | None:
    alpha = img.getchannel("A")
    mask = alpha.point(lambda p: 255 if p > 8 else 0)
    return mask.getbbox()


def fit_bottom_with_scale(
    cropped: Image.Image, scale: float, align_right: bool = False
) -> Image.Image:
    cw, ch = cropped.size
    nw = max(1, int(round(cw * scale)))
    nh = max(1, int(round(ch * scale)))
    resized = cropped.convert("RGBa").resize((nw, nh), Image.Resampling.LANCZOS).convert("RGBA")
    canvas = Image.new("RGBA", (CANVAS_SIZE, CANVAS_SIZE), (0, 0, 0, 0))
    px = (CANVAS_SIZE - nw) if align_right else (CANVAS_SIZE - nw) // 2
    py = CANVAS_SIZE - BOTTOM_MARGIN - nh
    canvas.paste(resized, (px, py), resized)
    return canvas


def trim_and_fit_bottom(img: Image.Image, align_right: bool = False) -> Image.Image:
    bbox = get_alpha_bbox(img)
    if bbox is None:
        return Image.new("RGBA", (CANVAS_SIZE, CANVAS_SIZE), (0, 0, 0, 0))
    cropped = img.crop(bbox)
    cw, ch = cropped.size
    scale = min(MAX_CONTENT_SIZE / cw, MAX_CONTENT_SIZE / ch)
    return fit_bottom_with_scale(cropped, scale, align_right=align_right)


def strip_noctis_dragged_hand(img: Image.Image) -> Image.Image:
    """Remove the peach/skin-tone human hand gripping Noctis's scarf in `dragged`."""
    w, h = img.size
    pixels = img.load()
    hand_mask = bytearray(w * h)
    # Detect skin-tone pixels strictly in the upper-right quadrant (hand holding scruff).
    for y in range(0, int(h * 0.46)):
        row = y * w
        for x in range(int(w * 0.48), w):
            r, g, b, a = pixels[x, y]
            if a <= 16:
                continue
            # Peach skin tone: warm high R, medium-high G, noticeably lower B.
            if r >= 175 and g >= 115 and b >= 80 and (r - b) >= 28 and (r - g) >= 12:
                hand_mask[row + x] = 1

    # Also remove connected dark outline pixels around the hand (radius 6px),
    # stopping before Noctis's blue-indigo scarf / purple ear.
    clear_mask = bytearray(hand_mask)
    radius = 6
    for y in range(0, int(h * 0.48)):
        row = y * w
        for x in range(int(w * 0.46), w):
            if not hand_mask[row + x]:
                continue
            for dy in range(-radius, radius + 1):
                ny = y + dy
                if ny < 0 or ny >= h:
                    continue
                nrow = ny * w
                for dx in range(-radius, radius + 1):
                    nx = x + dx
                    if nx < 0 or nx >= w or clear_mask[nrow + nx]:
                        continue
                    pr, pg, pb, pa = pixels[nx, ny]
                    if pa <= 16:
                        continue
                    # Preserve blue-indigo scarf & dark navy cat fur/ear interior.
                    is_indigo_scarf = pb > pr + 20 and pb > 110
                    is_lavender_ear = (pb >= 110 and pr >= 100 and abs(pr - pb) < 40 and ny > int(h * 0.25))
                    if is_indigo_scarf or is_lavender_ear:
                        continue
                    # Clear hand interior & dark hand outline near skin pixels.
                    is_skin = pr >= 165 and pg >= 105 and (pr - pb) >= 22
                    is_outline = pr < 120 and pg < 110 and pb < 130
                    if is_skin or is_outline:
                        clear_mask[nrow + nx] = 1

    for y in range(h):
        row = y * w
        for x in range(w):
            if clear_mask[row + x]:
                pixels[x, y] = (0, 0, 0, 0)
    return img


def composite_eye_blink_onto_idle(
    idle_img: Image.Image, blink_img: Image.Image, eye_box: Tuple[int, int, int, int]
) -> Image.Image:
    """Lock idle_blink strictly to idle.png outside a soft-feathered eye-band mask."""
    base = idle_img.copy()
    mask = Image.new("L", (CANVAS_SIZE, CANVAS_SIZE), 0)
    md = ImageDraw.Draw(mask)
    md.rounded_rectangle(eye_box, radius=14, fill=255)
    mask = mask.filter(ImageFilter.GaussianBlur(radius=4))
    return Image.composite(blink_img, base, mask)


def normalize_walk_group(raw_walks: Dict[str, Image.Image], prefix: str = "") -> Dict[str, Image.Image]:
    """Scale walk_1..4 to identical visual height (resolution-independent) & foot Y."""
    out: Dict[str, Image.Image] = {}
    heights: List[int] = []
    # Choose a uniform target height matching the natural walk proportions
    for name in WALK_POSES:
        img = raw_walks[name]
        bbox = get_alpha_bbox(img)
        if bbox is None:
            out[name] = Image.new("RGBA", (CANVAS_SIZE, CANVAS_SIZE), (0, 0, 0, 0))
            continue
        c = img.crop(bbox)
        cw, ch = c.size
        scale = min(MAX_CONTENT_SIZE / cw, MAX_CONTENT_SIZE / ch)
        fitted = fit_bottom_with_scale(c, scale)
        fb = get_alpha_bbox(fitted)
        if fb:
            fw, fh = fb[2] - fb[0], fb[3] - fb[1]
            heights.append(fh)
            print(f"[WALK] {prefix}/{name}: fitted bbox {fw}x{fh} (raw {cw}x{ch})")
        out[name] = fitted

    # Re-scale any outlier walk frame whose height differs by >4px from the median height.
    if heights:
        target_h = sorted(heights)[len(heights) // 2]
        for name in WALK_POSES:
            img = raw_walks[name]
            bbox = get_alpha_bbox(img)
            if bbox is None:
                continue
            c = img.crop(bbox)
            cw, ch = c.size
            fb = get_alpha_bbox(out[name])
            if fb and abs((fb[3] - fb[1]) - target_h) > 4:
                scale = min(target_h / ch, MAX_CONTENT_SIZE / cw)
                out[name] = fit_bottom_with_scale(c, scale)
                fb2 = get_alpha_bbox(out[name])
                if fb2:
                    print(f"[WALK-FIX] {prefix}/{name}: re-normalized to {fb2[2]-fb2[0]}x{fb2[3]-fb2[1]}")
        final_hs = []
        for name in WALK_POSES:
            fb = get_alpha_bbox(out[name])
            if fb:
                final_hs.append(fb[3] - fb[1])
        if final_hs:
            delta = max(final_hs) - min(final_hs)
            print(f"[WALK-OK] {prefix} height range {min(final_hs)}..{max(final_hs)} (delta={delta}px)")
            assert delta <= 4, f"{prefix} walk height delta {delta}px exceeds 4px"
    return out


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
version = "1.1.0"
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

[states.idle_blink]
body = "sprites/idle_blink.png"
fps = 12
loop_anim = false

[states.walk]
body = "sprites/walk_1.png"
fps = 10
loop_anim = true

[states.walk_1]
body = "sprites/walk_1.png"
fps = 10
loop_anim = true

[states.walk_2]
body = "sprites/walk_2.png"
fps = 10
loop_anim = true

[states.walk_3]
body = "sprites/walk_3.png"
fps = 10
loop_anim = true

[states.walk_4]
body = "sprites/walk_4.png"
fps = 10
loop_anim = true

[states.wave]
body = "sprites/wave.png"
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

[states.drag_swing]
body = "sprites/drag_swing.png"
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

[states.celebrate]
body = "sprites/celebrate.png"
fps = 12
loop_anim = true

[states.coyote_shock]
body = "sprites/coyote_shock.png"
fps = 12
loop_anim = true

[states.fall]
body = "sprites/coyote_shock.png"
fps = 12
loop_anim = true

[states.jump]
body = "sprites/jump.png"
fps = 12
loop_anim = true

[states.land_squish]
body = "sprites/land_squish.png"
fps = 16
loop_anim = false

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

[states.stretch]
body = "sprites/stretch.png"
fps = 6
loop_anim = true

[states.peek]
body = "sprites/peek.png"
fps = 4
loop_anim = true

[states.climb_1]
body = "sprites/climb_1.png"
fps = 8
loop_anim = true

[states.climb_2]
body = "sprites/climb_2.png"
fps = 8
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
    raw_cleaned: Dict[str, Image.Image] = {}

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
            if prefix == "noctis" and fname == "dragged.png":
                cleaned = strip_noctis_dragged_hand(cleaned)
            if fname in flip_poses:
                cleaned = cleaned.transpose(Image.Transpose.FLIP_LEFT_RIGHT)
            raw_cleaned[fname] = cleaned

    sprites: Dict[str, Image.Image] = {}
    # Normalize all 4 walk frames together so scale & foot anchor match cleanly.
    walk_norm = normalize_walk_group({k: raw_cleaned[k] for k in WALK_POSES}, prefix=prefix)
    sprites.update(walk_norm)

    for fname, cleaned in raw_cleaned.items():
        if fname in WALK_POSES:
            continue
        align_right = fname == "peek.png"
        sprites[fname] = trim_and_fit_bottom(cleaned, align_right=align_right)

    # Pixel-lock Selene idle_blink strictly to idle.png outside the eye region (zero hair/dress flicker).
    if prefix == "selene":
        sprites["idle_blink.png"] = composite_eye_blink_onto_idle(
            sprites["idle.png"],
            sprites["idle_blink.png"],
            eye_box=(82, 82, 174, 126),
        )
        print("[LOCK] Composited selene/idle_blink.png strictly inside eye band onto idle.png")

    # Pixel-lock check for idle_blink vs idle
    idle_bb = get_alpha_bbox(sprites["idle.png"])
    blink_bb = get_alpha_bbox(sprites["idle_blink.png"])
    if idle_bb and blink_bb:
        dx = abs(idle_bb[0] - blink_bb[0])
        dy = abs(idle_bb[1] - blink_bb[1])
        dw = abs((idle_bb[2] - idle_bb[0]) - (blink_bb[2] - blink_bb[0]))
        dh = abs((idle_bb[3] - idle_bb[1]) - (blink_bb[3] - blink_bb[1]))
        print(f"[ALIGN] {prefix} idle vs idle_blink bbox delta: dx={dx}px dy={dy}px dw={dw}px dh={dh}px")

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


def save_dark_board(
    noctis_sprites: Dict[str, Image.Image],
    selene_sprites: Dict[str, Image.Image],
    out_path: Path,
) -> None:
    cols = 6
    cell = CANVAS_SIZE + 8
    # 4 rows Noctis + 4 rows Selene = 8 rows total
    board = Image.new("RGBA", (cell * cols, cell * 8), (0x07, 0x0B, 0x19, 0xFF))
    for i, name in enumerate(POSE_ORDER):
        r = i // cols
        c = i % cols
        board.alpha_composite(noctis_sprites[name], (c * cell + 4, r * cell + 4))
        board.alpha_composite(selene_sprites[name], (c * cell + 4, (r + 4) * cell + 4))
    out_path.parent.mkdir(parents=True, exist_ok=True)
    board.save(out_path, format="PNG")
    print(f"[OK] Wrote 24-pose dark QA board: {out_path}")


def save_blink_walk_contact(
    noctis_sprites: Dict[str, Image.Image],
    selene_sprites: Dict[str, Image.Image],
    out_path: Path,
) -> None:
    """Side-by-side contact strip for idle/idle_blink diff + walk_1..4 foot-anchor guides."""
    bg = (0x07, 0x0B, 0x19, 0xFF)
    cell = CANVAS_SIZE
    cols = 7  # idle | blink | diff | walk_1 | walk_2 | walk_3 | walk_4
    board = Image.new("RGBA", (cell * cols, cell * 2 + 24), bg)
    draw = ImageDraw.Draw(board)

    for row_idx, sp in enumerate((noctis_sprites, selene_sprites)):
        y0 = row_idx * (cell + 24)
        idle = sp["idle.png"]
        blink = sp["idle_blink.png"]
        diff = ImageChops.difference(idle.convert("RGB"), blink.convert("RGB"))
        # Boost diff visibility
        diff_vis = diff.point(lambda p: min(255, p * 4)).convert("RGBA")

        items = [idle, blink, diff_vis] + [sp[k] for k in WALK_POSES]
        for ci, im in enumerate(items):
            x0 = ci * cell
            board.alpha_composite(im, (x0, y0))
            # Draw subtle horizontal foot-anchor guide line (y = CANVAS_SIZE - BOTTOM_MARGIN)
            fy = y0 + CANVAS_SIZE - BOTTOM_MARGIN
            draw.line((x0, fy, x0 + cell, fy), fill=(0x63, 0x66, 0xF1, 180), width=1)
            # Vertical divider
            draw.line((x0, y0, x0, y0 + cell), fill=(0x25, 0x32, 0x5C, 160), width=1)

    out_path.parent.mkdir(parents=True, exist_ok=True)
    board.save(out_path, format="PNG")
    print(f"[OK] Wrote blink+walk alignment contact sheet: {out_path}")


def save_preview_gif(sprites: Dict[str, Image.Image], out_path: Path) -> None:
    """Create a dark-bg animated GIF cycling idle->blink->walk_1..4->walk_1..4."""
    bg_color = (0x07, 0x0B, 0x19, 0xFF)
    seq = [
        ("idle.png", 900),
        ("idle_blink.png", 140),
        ("idle.png", 600),
        ("walk_1.png", 160),
        ("walk_2.png", 160),
        ("walk_3.png", 160),
        ("walk_4.png", 160),
        ("walk_1.png", 160),
        ("walk_2.png", 160),
        ("walk_3.png", 160),
        ("walk_4.png", 160),
    ]
    frames: List[Image.Image] = []
    durations: List[int] = []
    for fname, dur in seq:
        bg = Image.new("RGBA", (CANVAS_SIZE, CANVAS_SIZE), bg_color)
        bg.alpha_composite(sprites[fname])
        frames.append(bg.convert("P", palette=Image.Palette.ADAPTIVE))
        durations.append(dur)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    frames[0].save(
        out_path,
        save_all=True,
        append_images=frames[1:],
        duration=durations,
        loop=0,
    )
    print(f"[OK] Wrote preview GIF: {out_path}")


def main() -> None:
    noctis_sprites = build_pack(
        prefix="noctis",
        out_path=DEFAULT_PET_DIR / "noctis.petpack",
        pack_id="noctis",
        name="Noctis",
        description="Chibi cyber cat — cute & playful (24 pose)",
        rim_color="#6366F1",
        flip_poses={"walk_2.png"},
    )
    selene_sprites = build_pack(
        prefix="selene",
        out_path=PACKS_DIR / "selene.petpack",
        pack_id="selene",
        name="Selene",
        description="Celestial moon maiden — graceful & serene (24 pose)",
        rim_color="#A78BFA",
        flip_poses=set(),
    )

    save_dark_board(noctis_sprites, selene_sprites, SCRATCH_DIR / "packs_24pose_dark_qa.png")
    save_blink_walk_contact(noctis_sprites, selene_sprites, SCRATCH_DIR / "qa_blink_walk_contact.png")
    save_preview_gif(noctis_sprites, SCRATCH_DIR / "noctis_blink_walk.gif")
    save_preview_gif(selene_sprites, SCRATCH_DIR / "selene_blink_walk.gif")


if __name__ == "__main__":
    main()
