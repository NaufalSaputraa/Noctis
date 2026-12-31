# Architecture Blueprint — Ambient Desktop Pet Companion (Windows 11)

This document summarizes the active technical architecture derived from `PROJECT_BRIEF.md` (single source of truth).

## 1. 3-Process Topology

1. **`pet-daemon` (Core Engine, 24/7 in System Tray):**
   - Pure Rust + modern `windows` crate + `tiny-skia` software rasterizer (no WebView/Electron).
   - Target idle RAM: ~15–25 MB (1 pet), +1–3 MB per additional pet.
   - Single-instance mutex: `Local\PetCompanion_SingleInstance`.
2. **`pet-settings` (Planned v0.7 — Spawn-on-Demand, Destroy-on-Close):**
   - Tauri v2 + React + TS + Tailwind (dark palette `#070B19`, `#0E152B`, `#25325C`, `#6366F1`).
   - 0 MB overhead when closed. Single-engine live control over Named Pipe NDJSON.
   - Orphan protection: exits cleanly if Named Pipe disconnects.
3. **`pet-worker` (Planned v0.9 — On-Demand Utilities):**
   - `pet-converter`: Tier 1 native Rust (`image`/`zip`, non-destructive suffix) + Tier 2 external CLI sidecar (`std::process::Command` with separate args, no `cmd /C`, `--` separator, UNC path rejection).
   - `pet-ai`: opt-in, stateless BYOK/Ollama HTTP client. Secrets stored in Windows Credential Manager (`CredWriteW`) / DPAPI (`CryptProtectData`), or env vars in Portable Mode — never plaintext in `config.toml`.

## 2. IPC & Local Webhook Security

- **Named Pipe (`\\.\pipe\pet_companion_v1`):**
  - Framing: versioned NDJSON (`{"v":1,"type":"...","payload":{...}}`).
  - Hardening: `PIPE_REJECT_REMOTE_CLIENTS`, `FILE_FLAG_FIRST_PIPE_INSTANCE`, explicit SDDL DACL for Current User / Logon SID (**never** `FILE_GENERIC_WRITE`, which aliases `FILE_CREATE_PIPE_INSTANCE`), and `GetNamedPipeClientProcessId` verification for sensitive commands.
  - **Reconnect Loop:** reuse the single first-instance pipe handle using `DisconnectNamedPipe` -> `ConnectNamedPipe` across `pet-settings` open/close cycles.
- **Local Webhook (Planned v0.9):**
  - Bind strictly to `127.0.0.1` (never `0.0.0.0`).
  - Validate `Host` allowlist (DNS rebinding defense), reject `Origin` / `Sec-Fetch-Site: cross-site` (CSRF defense), require 256-bit `X-Pet-Token`, rate limit, and cap body at 4 KB.

## 3. Workspace Layout

Active Step 0 + v0.1 crates:
```text
Cargo.toml                  # Workspace root (release: lto=true, strip=true, opt-level="z")
crates/
├── pet-core/               # Shared constants, MonitorInfo, SmokeTestReport, AppConfig
├── pet-render/             # Persistent tiny-skia canvas, Noctis renderer, 1px rim outline, hit mask
└── pet-win32/              # Layered HWND, PersistentDib, PerMonitorV2 DPI, tray, hotkey, safe WinEventHook, atomic fs
apps/
└── pet-daemon/             # Entry point, build.rs (PerMonitorV2 manifest + icon), logging, --smoke-test
docs/
├── ARCHITECTURE.md
├── PETPACK_SPEC.md
└── QA_CHECKLIST.md
```

Planned for later milestones (not scaffolded in v0.1): `pet-physics`, `pet-fsm`, `pet-pack`, `pet-ipc`, `pet-converter`, `pet-ai`, `apps/pet-settings`.

## 4. Win32 Rendering & Hardening Pipeline

- **Per-Entity Compact HWND:** One compact layered HWND per pet (e.g., 256×256 scaled by DPI), never a full-desktop transparent window.
- **Required Extended Styles:** `WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW` (no focus stealing, hidden from `Alt+Tab`).
- **Persistent `DIBSection`:** One 32-bit top-down `DIBSection` per HWND; reallocate only on size change; always restore previous `HGDIOBJ` before `DeleteObject` / `DeleteDC` (delta GDI = 0).
- **Move Without Redraw:** Position-only updates use `UpdateLayeredWindow` with `pptDst` only.
- **Per-Pixel Click-Through:** Toggle `WS_EX_TRANSPARENT` dynamically based on body hit mask (`alpha >= 32`), excluding the 1px dynamic rim outline.
- **Screen-Share Privacy:** Default `WDA_NONE` (off); opt-in toggle to `WDA_EXCLUDEFROMCAPTURE`. Reset to `WDA_NONE` + `SW_HIDE` when hidden / in `STEALTH_FREEZE` to avoid anti-cheat heuristics.
- **Safe OS Hooks:** All `SetWinEventHook` calls use `OutOfContextWinEventHook` enforcing `WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS` (zero DLL injection). Zero `WH_KEYBOARD_LL`, zero OCR/screen capture.
- **Virtual Desktop (Planned v0.7):** Public `IVirtualDesktopManager` only (`IsWindowOnCurrentVirtualDesktop` + `MoveWindowToDesktop` follow-on-switch), no undocumented COM pinning.
- **Drag-and-Drop (Planned v0.9):** COM `IDropTarget` with reactive `WS_EX_TRANSPARENT` release inside hitbox `alpha >= 32`, noting OS UIPI boundary; Recycle Bin uses Delayed Staging Undo (5 s pending queue, then `IFileOperation` with `FOF_ALLOWUNDO`).
- **Build & Runtime Hygiene:**
  - `build.rs` embeds `PerMonitorV2` DPI manifest + Common Controls v6 + `.ico` resource.
  - `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]` with `AttachConsole(ATTACH_PARENT_PROCESS)` for `--smoke-test`.
  - Rolling logs capped at 5 files × 5 MB (`%AppData%/PetCompanion/logs/` or `./logs/` in Portable Mode) + `std::panic::set_hook`.
  - Windows-safe atomic config write: `.tmp` -> `sync_all` -> `MoveFileExW(MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)` with brief retry for Defender/indexer locks.
  - Respect OS Reduced Motion (`SPI_GETCLIENTAREAANIMATION`) and provide Global Mute for micro-foley.

## 5. Resource Budgets

| Metric | Target |
| :--- | :--- |
| `pet-daemon` RAM (1 pet, idle) | ~15–25 MB |
| Additional pet overhead | ~1–3 MB per pet |
| CPU idle / stealth freeze | ~0.0–0.3% idle / ~0% stealth |
| `pet-settings` RAM when closed | 0 MB |
| GDI & User handles (12h soak) | Constant (delta 0 post-warmup) |
| Base installer size | < ~12 MB (signed via Trusted Signing / SignPath / MSIX) |
