# QA Checklist & Gate Verification

Progress is **Gate-Driven**: do not advance to the next milestone until the active milestone's QA Gate passes.

## Mandatory Verification Commands (Every Milestone)

```powershell
cargo clippy --workspace -- -D warnings
cargo test --workspace
cargo run -p pet-daemon -- --smoke-test
```

## Automated `--smoke-test` Contract

`pet-daemon --smoke-test` must:
1. Initialize a compact layered HWND and persistent `DIBSection` (with `PerMonitorV2` DPI awareness).
2. Run 10 warmup iterations followed by 100 measured `tiny-skia` render + `UpdateLayeredWindow` iterations.
3. Measure `GetGuiResources(GR_GDIOBJECTS)`, `GR_USEROBJECTS`, and Working Set RAM.
4. Validate DPI reading and `EnumDisplayMonitors`.
5. Attach parent console on release builds (`AttachConsole(ATTACH_PARENT_PROCESS)`).
6. Print JSON (`status`, `gdi_before`, `gdi_after`, `gdi_delta`, `user_handles_delta`, `working_set_bytes`, `working_set_mb`, `dpi`, `canvas_px`, `monitors`) and exit `0` iff `gdi_delta == 0 && !monitors.is_empty()`.

## Milestone QA Gates

### Step 0 — Scaffold & Docs
- [ ] `PROJECT_BRIEF.md` updated with all 10 security/Win32 hardening rules + 4 technical refinements.
- [ ] `docs/ARCHITECTURE.md`, `docs/PETPACK_SPEC.md`, `docs/QA_CHECKLIST.md` present.
- [ ] Cargo workspace contains only active v0.1 crates (`pet-core`, `pet-render`, `pet-win32`, `pet-daemon`).

### v0.1 — Technical Spike & Win32 Core
- [ ] Compact layered HWND with `WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`.
- [ ] Persistent `DIBSection` reused across frames; `gdi_delta == 0` after 10 warmup + 100 measured iterations.
- [ ] `tiny-skia` placeholder (Noctis the Cyber Cat) + 1px dynamic rim outline excluded from `alpha >= 32` hitbox.
- [ ] `WDA_NONE` default + opt-in `WDA_EXCLUDEFROMCAPTURE` toggle (reset to `WDA_NONE` when hidden).
- [ ] `OutOfContextWinEventHook` enforces `WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS`.
- [ ] `build.rs` embeds `PerMonitorV2` manifest + Common Controls v6 + `.ico`.
- [ ] Single-instance mutex (`Local\PetCompanion_SingleInstance`), `Shell_NotifyIconW` + `TaskbarCreated`, `Ctrl + Shift + H`.
- [ ] Rolling log retention (5 × 5 MB) + panic hook + Windows-safe atomic config write (`MoveFileExW` + retry).
- [ ] RAM ~15–25 MB (1 pet, idle), 0 focus stealing, `clippy`, `test`, and `--smoke-test` all pass.

### v0.3–v0.9 (Upcoming)
- v0.3: Physics (`dt <= 0.05s`), multi-monitor bounds, `WM_DISPLAYCHANGE`, dock auto-hide + Coyote Time, spring rig, eye-tracking, dynamic frame pacing.
- v0.5: Full P0–P4 HFSM, Cinema Ghost, Safe Gutter, Fade-to-Ghost, Battery Saver, SMTC/WASAPI (auto-reconnect), sandboxed `.petpack` + Shimeji importer (`roxmltree`/`quick-xml`).
- v0.7: Named Pipe NDJSON (SDDL, `PIPE_REJECT_REMOTE_CLIENTS`, `FILE_FLAG_FIRST_PIPE_INSTANCE`, reconnect loop), `pet-settings` Tauri v2 studio, multi-pet, official `IVirtualDesktopManager` follow-on-switch.
- v0.9: `IDropTarget` + reactive `WS_EX_TRANSPARENT` release, Delayed Staging Undo 5 s (`IFileOperation`), `pet-converter` (Tier 1 + hardened Tier 2 CLI), `pet-ai` (CredMan/DPAPI), hardened Local Webhook.

## v1.0 Verification Matrix (6 Gates)

1. **12-Hour Soak Test:** RAM growth < ~5% after minute 10; GDI Objects and Handles remain flat.
2. **Dual-Monitor Mixed DPI:** Primary 150% + secondary 100% (negative coordinates) with clean transitions.
3. **Screen-Share Privacy:** Opt-in `WDA_EXCLUDEFROMCAPTURE` hides pet in OBS/Zoom/Discord; resets to `WDA_NONE` in `STEALTH_FREEZE`.
4. **Chaos OS Recovery:** `explorer.exe` restart, monitor unplug, audio device swap, Sleep -> Wake recover in < ~3 s without crash.
5. **Security & Malformed Pack:** Reject `../../evil.txt`, ADS, reserved names, 500 MB zip bomb, >50:1 ratio, XXE XML, corrupt TOML, bad SHA-256; fall back cleanly.
6. **Game & Focus Integrity:** ~0% CPU during fullscreen games, no `WINEVENT_INCONTEXT`, no focus stealing while typing rapidly in IDE.
