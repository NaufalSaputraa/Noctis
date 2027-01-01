<div align="center">

# 🌙 Noctis

**Ultra-lightweight ambient desktop pet companion for Windows 11.**  
Built with **Rust + native Win32** and a **Spawn-on-Demand Tauri v2 Control Studio** (0 MB RAM when closed).

[![Windows 11](https://img.shields.io/badge/Platform-Windows%2011%20x64-0E152B?style=flat-square&logo=windows11&logoColor=6366F1)](https://github.com/NaufalSaputraa/Noctis)
[![Release v1.2.0](https://img.shields.io/badge/Release-v1.2.0-0E152B?style=flat-square&color=818CF8)](https://github.com/NaufalSaputraa/Noctis/releases)
[![Binary Size](https://img.shields.io/badge/Release%20Total%20(v1.1.0)-7.10%20MB-0E152B?style=flat-square&color=6366F1)](https://github.com/NaufalSaputraa/Noctis/releases)
[![Zero Hooks](https://img.shields.io/badge/Keyboard%20Hooks-Zero-0E152B?style=flat-square&color=34D399)](PROJECT_BRIEF.md)
[![License: MIT](https://img.shields.io/badge/License-MIT-0E152B?style=flat-square&color=A78BFA)](https://github.com/NaufalSaputraa/Noctis)

<br/>

<img src="docs/hero_noctis_selene.png" alt="Noctis and Selene official companions showcase" width="780"/>

*Meet **Noctis** & **Selene** — crisp premultiplied-alpha sprites with zero white halo, designed to feel at home on dark & light desktops.*

</div>

---

## ✨ What's New in `v1.2.0`

- **Tactile UX & Smart Auto Placement:** refined quick-menu/speech-bubble interactions and smarter automatic pet placement (`auto`, floor, corners, window perch) with cursor-dodge.
- **Live Synced Lyrics:** speech-bubble lyrics synced to the currently playing track (opt-in, can be disabled in Control Studio).

### Previously in `v1.1.0`

- **24-Pose Animation Packs:** Both **Noctis** & **Selene** now ship with **24 hand-aligned poses** (`delta ≤ 1 px` across 4-frame `walk_1..4`, pixel-locked `idle_blink` with `0.0000%` diff outside the eyes, and hand-free `dragged` → `drag_swing`).
- **Expanded Priority HFSM & Physics:** 4-frame `Walk`, randomized natural `Idle Blink` (3–5 s), **EMA + hysteresis `Drag Swing`** (`enter |vx| > 95`, `exit |vx| < 35`, min-hold 80 ms), `LandSquish` (160 ms), `Celebrate` (Pomodoro / converter / webhook), `Stretch` (Wellness Nudge / waking from `Nap`), `WallClimb` (2-frame + vertical bob), and `EdgePeek` (bounded outer-edge clip respecting `No-Fly Zones` & `Deep Focus`).
- **Lazy-Load & Evict `pack_cache` + Texture Deduplication:** Startup indexes metadata only; `.petpack` archives decode into deduplicated `Arc<Pixmap>` buffers (`30 states → 24 unique textures`) on spawn and **evict immediately** when unused (~7 MB RAM reclaimed when despawning Selene).

---

## 🛡️ Highlights

| Feature | What makes it special |
| :--- | :--- |
| **Ambient-First & Anti-Cheat Safe** | Zero global keyboard hooks (`WH_KEYBOARD_LL`), zero silent screen capture, `WINEVENT_OUTOFCONTEXT` only. Auto-triggers **`P0 STEALTH_FREEZE`** (`WDA_NONE` + `SW_HIDE` + ~0% CPU) when fullscreen games or apps are active. |
| **24-Pose Expressive Companions** | Ships with **Noctis** (playful chibi cyber cat) and **Selene** (serene celestial moon maiden) — run one or **both together** with lazy-loaded, deduplicated texture caching. |
| **HiDPI Glass Arc Menu (`fontdue`)** | Drag any file or folder onto your companion to open a non-focus-stealing **Semicircular Glass Arc Menu** rendered purely in Rust with `tiny-skia` + `fontdue` (crystal-sharp at 100%–250% DPI). |
| **Tactile Micro-Utilities (Offline & Opt-In)** | **Make Fit** (adaptive image & optional `ffmpeg` video compression), **Quick ZIP**, **Windows 11 Offline OCR** (lazy WinRT), **Smart Folder Organizer** (duplicate-safe + 1-click Undo), **Delayed 5s Recycle Bin Undo**, **Visual Pomodoro ring**, **Wellness Nudge**, and **Noctis's Pocket**. |
| **Sandboxed `.petpack` & Shimeji `.zip`** | Drag-and-drop **`.petpack`** archives OR **Shimeji-ee `.zip` files** straight from the web. Enforces a 6-layer sandbox (extension allowlist, anti Zip-Slip, 15 MB / 50:1 anti Zip-Bomb, magic bytes, safe SVG, `roxmltree` anti-XXE). |
| **Hardened Local Integrations** | Opt-in **By-Your-Own-Key AI** (stored in Windows Credential Manager, never plaintext `config.toml`) and loopback-only **Local Webhook API** (`127.0.0.1`, `Host` allowlist, CSRF blocking, 256-bit constant-time `X-Pet-Token`, 4 KB body cap). |

---

## 🎭 Meet Noctis & Selene (24 Poses Each)

<div align="center">
  <img src="docs/showcase_24poses.png" alt="Noctis and Selene 24-pose showcase on dark background" width="840"/>
</div>

<p align="center">
  <sub><b>Top 4 rows:</b> Noctis (24 poses) &nbsp;|&nbsp; <b>Bottom 4 rows:</b> Selene (24 poses)<br/>
  <code>idle</code> · <code>idle_blink</code> · <code>walk_1..4</code> · <code>wave</code> · <code>sleep</code> · <code>dragged</code> · <code>drag_swing</code> · <code>petted</code> · <code>vibing_music</code> · <code>coding_buddy</code> · <code>celebrate</code> · <code>coyote_shock</code> · <code>jump</code> · <code>land_squish</code> · <code>holding</code> · <code>compress_stomp</code> · <code>perch</code> · <code>stretch</code> · <code>peek</code> · <code>climb_1..2</code></sub>
</p>

- **Auto-reacts to your flow:** puts on **glasses + laptop (`coding_buddy`)** in VS Code, Antigravity, Cursor, JetBrains, Zed, Neovim, and Windows Terminal; grooves with **headphones (`vibing_music`)** when WASAPI detects audio; **perches** on active window title bars (`perch`); **climbs** and **peeks** from outer monitor edges (`climb_1..2`, `peek`); **celebrates** finished tasks (`celebrate`); **naps** when AFK (`sleep`) and **stretches** on wake (`stretch`).

---

## 📊 Verified Resource Budget (measured on Release `v1.1.0`; not yet re-measured for `v1.2.0`)

| Metric | Budget Target | Measured |
| :--- | :---: | :---: |
| `pet-daemon.exe` | < 6 MB | **4.36 MB** |
| `pet-settings.exe` | < 6 MB | **2.74 MB** |
| **Total Release Binaries** | < 12 MB | **7.10 MB** |
| Smoke-Test Working Set RAM | < 20 MB | **11.25 MB** |
| Live RAM (1 pet / 2 pets, 24 poses each, Music Active) | < 45 MB | **35.65 MB / 42.07 MB** |
| Despawn Pack Cache Eviction | Immediate | **`-6.95 MB` reclaimed** |
| `pet-settings` RAM When Closed | 0 MB | **0 MB** *(Spawn-on-Demand)* |
| GDI / USER Object Delta | `0` | **`0`** |

---

## 🚀 Quick Start

1. Download the latest portable archive from [**Releases**](https://github.com/NaufalSaputraa/Noctis/releases) and extract it keeping the `assets/` folder beside `pet-daemon.exe` and `pet-settings.exe`.
2. Run **`pet-daemon.exe`**. Your companion drops onto the dock and shows a brief ~8s welcome pill after landing.
3. Right-click the **Noctis** icon in the Windows System Tray to open **Noctis Control Studio**, switch characters, spawn both **Noctis & Selene**, pick a custom floating **Target Dock**, or tweak physics live.
4. **Shortcuts:** `Ctrl + Shift + H` toggles visibility instantly.

### Portable Mode
Create an empty file named `portable.flag` next to `pet-daemon.exe`. All `config.toml`, `packs/`, and `logs/` stay 100% inside that folder without touching `%AppData%` or the Windows Registry (and AI keys are read from `PET_AI_API_KEY` only).

### Adding Custom Pets (`.petpack` & Shimeji `.zip`)
- Open **Control Studio → Wardrobe & Roster**.
- Drag-and-drop any **`.petpack`**, **Shimeji `.zip`** (even nested `shimejiee/img/Shimeji/shime*.png` archives — `.jar` files are safely ignored), or extracted Shimeji folder.
- Or browse **Explore Community Packs** (HTTPS-only + byte-for-byte SHA-256 verification). See [`docs/COMMUNITY_REGISTRY.md`](docs/COMMUNITY_REGISTRY.md) to host your own pack catalog using [`scripts/generate_registry.py`](scripts/generate_registry.py).

---

## 🛠️ Build from Source

**Prerequisites:** Windows 11, Rust (stable MSVC), Node.js 20+ (for Tauri v2 frontend).

```powershell
# 1. Build Control Studio frontend
npm --prefix apps/pet-settings ci
npm --prefix apps/pet-settings run build

# 2. Lint & test the full Rust workspace
cargo clippy --workspace -- -D warnings
cargo test --workspace

# 3. Build optimized release binaries
cargo build --release -p pet-daemon -p pet-settings

# 4. Run smoke test (verifies GDI/USER delta == 0, sandbox, physics, IPC, webhook)
.\target\release\pet-daemon.exe --smoke-test
```

> **Bundle official packs:** Copy `assets/default-pet/noctis.petpack` and `assets/packs/selene.petpack` into an `assets/` directory beside `pet-daemon.exe` so they are indexed and lazy-loaded automatically.

---

## 🔒 Security & Documentation
- [`PROJECT_BRIEF.md`](PROJECT_BRIEF.md) — Architecture spec, performance budgets & security guardrails
- [`docs/COMMUNITY_REGISTRY.md`](docs/COMMUNITY_REGISTRY.md) — Creating & hosting HTTPS + SHA-256 community `.petpack` catalogs
- [`docs/RELEASE.md`](docs/RELEASE.md) — Code signing strategy (SignPath / Azure Trusted Signing / MSIX) & release checklist
- [`scripts/soak_test.ps1`](scripts/soak_test.ps1) — Automated memory / GDI / handle soak-test script

---

<div align="center">
  <sub>MIT License · Made with Rust, Win32 &amp; Tauri v2 by <a href="https://github.com/NaufalSaputraa">NaufalSaputraa</a></sub>
</div>
