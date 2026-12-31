# `.petpack` Specification (`schema_version = 1`)

`.petpack` is a pure-data **ZIP archive** renamed to `.petpack`. No executable code or scripts are permitted. Packs extract to `%AppData%/PetCompanion/packs/<pack_id>/` (or `./packs/` in Portable Mode).

*Implementation status: Planned for Milestone v0.5 (not included in v0.1 spike).*

## 1. Directory Structure

```text
cyber-neko.petpack (ZIP)
├── manifest.toml            # Required pack configuration
├── preview.png              # Required 256×256 Wardrobe thumbnail
├── LICENSE.txt              # Creator asset license (MIT / CC-BY / etc.)
├── layers/                  # Used when render_mode = "layered_rig"
│   ├── body_idle.png
│   ├── body_walk_sheet.png
│   ├── body_fall.png
│   ├── body_sleep.png
│   ├── eyes_normal.png
│   ├── eyes_happy.png
│   ├── eyes_shock.png
│   ├── ear_left.png
│   ├── ear_right.png
│   └── tail.png
├── props/                   # Optional contextual accessories
│   ├── headphones.png
│   ├── glasses.png
│   ├── coffee.png
│   └── umbrella.png
└── sfx/                     # Optional micro-foley (.ogg/.wav, muteable)
    ├── purr.ogg
    ├── land_soft.ogg
    └── shock_blip.ogg
```

## 2. Render Modes & Fallback Rules

- **`layered_rig` (flagship):** Separate `body`, `eyes`, damped-spring `ear`/`tail`, and `props`.
- **`sprite_sheet` (classic / Shimeji):** Standard PNG frames mapped to HFSM states.
- **`auto_flip_x = true` (default):** Assets face right; renderer mirrors layers, spring pivots, and prop anchors when facing left.
- **State Fallback Chain:**
  - `coyote_shock` -> `fall` -> `idle`
  - `vibing_music` / `coding_buddy` / `night_owl` / `cinema_ghost` -> `idle`
  - `petted` / `dragged` / `perch` -> `idle`
- **Hitbox Alpha Threshold:** `alpha >= 32` (excluding the 1px dynamic rim outline).

## 3. 6-Layer Security Sandbox

1. **Zero Executable Content:** Allowlist extensions only: `.toml`, `.png`, `.svg`, `.ogg`, `.wav`, `.txt`. Reject `.exe`, `.dll`, `.js`, `.ps1`, `.bat`, `.wasm`, etc.
2. **Anti Zip-Slip & Path Sanitization:** Reject `..`, drive letters, absolute paths, symlinks, NTFS Alternate Data Streams (`:`), and Windows reserved device names (`CON`, `NUL`, `AUX`, `PRN`, `COM1`–`COM9`, `LPT1`–`LPT9`).
3. **Anti Zip-Bomb:** Streaming limits of max **15 MB** total uncompressed size, max **150 files**, and max **50:1 compression ratio**.
4. **Magic Bytes & Dimensions:** Verify binary image headers; max **2048×2048 px** per sprite sheet.
5. **Safe SVG Subset:** Parse via `usvg`/`resvg` static subset only; strip `<script>`, event handlers, and external URLs.
6. **Graceful Auto-Fallback & Supply-Chain Registry:** Corrupt packs or unknown `schema_version` log an error, notify via tray, and fall back to the built-in default pet without crashing. Remote `registry.json` (*Explore Pets*) downloads must use **HTTPS only** and pass **SHA-256 hash verification** (optional Ed25519 signature).

## 4. Shimeji Importer

Reads a Shimeji directory (`img/shime1.png`–`shime46.png` + optional `conf/actions.xml`), maps poses (`shime1` stand, `2–3` walk, `4` fall, `5–10` drag, `11` sit), and packages locally into `.petpack` (`render_mode = "sprite_sheet"`).

Parsing `conf/actions.xml` **must** use a Rust XML parser immune to **XXE and entity expansion DoS** (e.g., `roxmltree` or `quick-xml`).
