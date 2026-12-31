<div align="center">

# 🌙 Noctis

**Ultra-lightweight ambient desktop pet companion for Windows 11.**  
Built with **Rust + native Win32** and a **Spawn-on-Demand Tauri v2 Control Studio** (0 MB RAM when closed).

[![Windows 11](https://img.shields.io/badge/Platform-Windows%2011%20x64-0E152B?style=flat-square&logo=windows11&logoColor=6366F1)](https://github.com/NaufalSaputraa/Noctis)
[![Rust + Tauri v2](https://img.shields.io/badge/Built%20with-Rust%20%2B%20Tauri%20v2-0E152B?style=flat-square&logo=rust&logoColor=818CF8)](https://github.com/NaufalSaputraa/Noctis)
[![Binary Size](https://img.shields.io/badge/Release%20Total-7.09%20MB-0E152B?style=flat-square&color=6366F1)](https://github.com/NaufalSaputraa/Noctis/releases)
[![Zero Hooks](https://img.shields.io/badge/Keyboard%20Hooks-Zero-0E152B?style=flat-square&color=34D399)](PROJECT_BRIEF.md)
[![License: MIT](https://img.shields.io/badge/License-MIT-0E152B?style=flat-square&color=A78BFA)](https://github.com/NaufalSaputraa/Noctis/blob/main/LICENSE)

<br/>

<img src="docs/hero_noctis_selene.png" alt="Noctis and Selene official companions showcase" width="780"/>

*Meet **Noctis** & **Selene** — crisp premultiplied-alpha sprites with zero white halo, designed to feel at home on dark & light desktops.*

</div>

---

## ✨ Highlights

| Feature | What makes it special |
| :--- | :--- |
| **🛡️ Ambient-First & Anti-Cheat Safe** | Zero global keyboard hooks (`WH_KEYBOARD_LL`), zero silent screen capture, `WINEVENT_OUTOFCONTEXT` only. Auto-triggers **`P0 STEALTH_FREEZE`** (`WDA_NONE` + `SW_HIDE` + ~0% CPU) when fullscreen games or apps are active. |
| **🐾 12-Pose Expressive Companions** | Ships with **Noctis** (playful chibi cyber cat) and **Selene** (serene celestial moon maiden) — run one or **both together** with a shared `Arc<SpriteSheetPack>` texture cache (~1.2 MB extra RAM). |
| **🔮 HiDPI Glass Arc Menu (`fontdue`)** | Drag any file or folder onto your companion to open a non-focus-stealing **Semicircular Glass Arc Menu** rendered purely in Rust with `tiny-skia` + `fontdue` (crystal-sharp at 100%–250% DPI). |
| **🗂️ Tactile Micro-Utilities (Offline & Opt-In)** | **Make Fit** (adaptive image & optional `ffmpeg` video compression), **Quick ZIP**, **Windows 11 Offline OCR** (lazy WinRT), **Smart Folder Organizer** (duplicate-safe + 1-click Undo), **Delayed 5s Recycle Bin Undo**, **Visual Pomodoro ring**, **Wellness Nudge**, and **Noctis's Pocket**. |
| **📦 Sandboxed `.petpack` & Shimeji `.zip`** | Drag-and-drop **`.petpack`** archives OR **Shimeji-ee `.zip` files** straight from the web. Enforces a 6-layer sandbox (extension allowlist, anti Zip-Slip, 15 MB / 50:1 anti Zip-Bomb, magic bytes, safe SVG, `roxmltree` anti-XXE). |
| **🔌 Hardened Local Integrations** | Opt-in **By-Your-Own-Key AI** (stored in Windows Credential Manager, never plaintext `config.toml`) and loopback-only **Local Webhook API** (`127.0.0.1`, `Host` allowlist, CSRF blocking, 256-bit constant-time `X-Pet-Token`, 4 KB body cap). |

---

## 🎭 Meet Noctis & Selene (12 Poses Each)

<div align="center">
  <img src="docs/showcase_12poses.png" alt="Noctis and Selene 12-pose showcase on dark background" width="820"/>
</div>

<p align="center">
  <sub><b>Top rows:</b> Noctis &nbsp;|&nbsp; <b>Bottom rows:</b> Selene &nbsp;·&nbsp;
  <code>idle</code> · <code>walk_1</code> · <code>walk_2</code> · <code>sleep</code> · <code>dragged</code> · <code>petted</code> · <code>vibing_music</code> · <code>coding_buddy</code> · <code>coyote_shock</code> · <code>holding</code> · <code>compress_stomp</code> · <code>perch</code></sub>
</p>

- **Auto-reacts to your flow:** puts on **glasses + laptop (`coding_buddy`)** in VS Code, Antigravity, Cursor, JetBrains, Zed, Neovim, and Windows Terminal; grooves with **headphones (`vibing_music`)** when WASAPI detects audio; **perches** on active window title bars (`perch`); **naps** when you're AFK (`sleep`); **stomps** files while compressing (`compress_stomp`).

---

## 📊 Verified Resource Budget (Release v1.0.0)

| Metric | Budget Target | Measured |
| :--- | :---: | :---: |
| `pet-daemon.exe` | < 6 MB | **4.35 MB** |
| `pet-settings.exe` | < 6 MB | **2.74 MB** |
| **Total Release Binaries** | < 12 MB | **7.09 MB** |
| Smoke-Test Working Set RAM | < 20 MB | **11.30 MB** |
| Live Multi-Pet RAM (Noctis + Selene, Music Active) | < 45 MB | **~35–40 MB** |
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
npm --prefix apps/pet-settings run build

# 2. Lint & test the full Rust workspace (52 tests)
cargo clippy --workspace -- -D warnings
cargo test --workspace

# 3. Build optimized release binaries
cargo build --release -p pet-daemon -p pet-settings

# 4. Run smoke test (verifies GDI/USER delta == 0, sandbox, physics, IPC, webhook)
.\target\release\pet-daemon.exe --smoke-test
```

> **Bundle official packs:** Copy `assets/default-pet/noctis.petpack` and `assets/packs/selene.petpack` into an `assets/` directory beside `pet-daemon.exe` so they auto-load immediately on startup.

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
