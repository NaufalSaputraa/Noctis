# PROJECT BRIEF: Ambient Desktop Pet Companion (Windows 11)

## 1. Peran, Visi Produk, & Target Pembeda
Bertindaklah sebagai Principal Windows Systems Engineer (Rust/Win32), Creative Frontend Architect (Tauri v2/React/TS), dan QA Security Auditor.

Kita sedang membangun **Ambient Desktop Pet Companion untuk Windows 11**: sebuah ekosistem *desktop pet* native yang estetik, taktil, peka konteks OS secara *real-time*, ramah *focus/reading/watching*, mendukung banyak karakter terbuka (`.petpack`), mendukung *multi-pet*, dan memiliki *Settings Studio* yang sangat interaktif—namun tetap ultra-ringan layaknya utilitas sistem Windows.

### Posisi Produk (Experience Gap vs Proyek Sejenis)
| Aspek | Kelemahan Umum Proyek Lama (Shimeji, BongoCat, VPet, AI Pet) | Standar Produk Ini |
| :--- | :--- | :--- |
| **Psikologi & Retensi** | Mekanik Tamagotchi bikin stres (pet sakit/ngambek kalau lupa dirawat). | **Zero-Guilt Ambient Bonding:** Tidak pernah "mati" atau menghukum user. Kedekatan (*affinity*) & *milestone* tumbuh organik dari waktu aktif dan elusan. |
| **Performa & Privasi** | Electron/WebView selalu menyala, AI lokal berat, atau memakai *screenshot*/OCR berkala. | **Micro-Core Native + Privacy-by-Design:** Pure Rust ~15–25 MB saat *idle*, tanpa *global keyboard hook*, tanpa *screenshot*, AI opsional murni *stateless*. |
| **Mode Interaksi** | Pilih salah satu: statis di pojok (BongoCat) atau ganggu area kerja (Shimeji). | **Dual Mode Seamless + Anti-Ganggu:** Bisa dikunci di atas *dock* atau bebas bertengger di *title bar* jendela, lengkap dengan *Fade-to-Ghost*, *Cinema Ghost Mode*, & *No-Fly Zones*. |
| **Kustomisasi & Utilitas** | Kosmetik murni yang cepat membosankan; *modding* rumit. | **Open `.petpack` + Shimeji Importer + Micro-Utilities:** Drag-and-drop *converter* opsional, Visual Pomodoro, dan *Local Webhook* (selebrasi saat *build/download* selesai). |

---

## 2. Target Anggaran Resource & Guardrail Keamanan (Wajib)
Setiap fitur yang melanggar batasan ini harus dioptimasi atau dipindah ke modul *on-demand* sebelum dilanjutkan:

| Metrik / Aturan | Target / Batasan | Strategi Teknis |
| :--- | :--- | :--- |
| **RAM `pet-daemon` (1 pet, idle)** | ~15–25 MB | Pure Rust + `windows` crate + `tiny-skia` software rasterizer (tanpa WebView/Electron). |
| **Overhead Multi-Pet** | ~1–3 MB per pet tambahan | 1 proses `pet-daemon`, `Vec<PetEntity>`, *shared texture atlas*, **1 HWND kompak per pet** (mis. 256×256 px). |
| **CPU Idle / Fullscreen Game** | ~0,0–0,3% (*idle*), target ~0% (*stealth*) | *Dynamic Frame Pacing*: 0 FPS (`STEALTH_FREEZE`), 2–4 FPS (*idle/nap*), 24–30 FPS (*walk/music vibe*), 60 FPS (*drag/throw/coyote fall*). |
| **Baterai & Hemat Daya** | Turun otomatis saat *Battery Saver* | Pantau `GetSystemPowerStatus`; jika mode hemat daya aktif atau baterai di bawah 20%, batasi FPS & matikan partikel. |
| **RAM `pet-settings` saat ditutup** | 0 MB overhead | Proses terpisah (*Spawn-on-Demand, Destroy-on-Close*). |
| **GDI & User Handles (Soak 12 Jam)** | Konstan (delta 0 pasca *warmup*) | 1 `DIBSection` persisten per HWND entity; *re-allocate* hanya jika ukuran berubah. |
| **Ukuran Installer Dasar** | Target di bawah ~12 MB | Release profile: `lto = true`, `strip = true`, `opt-level = "z"`. *Sidecar* converter bersifat opsional. |
| **Privasi & Anti-Virus Safety** | Zero *global keyboard hook* & zero OCR | **Dilarang** memakai `WH_KEYBOARD_LL` atau *screen capture* untuk deteksi aktivitas; seluruh `SetWinEventHook` wajib `WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS` (zero DLL injection); hindari *false positive* Defender & *anti-cheat*. |
| **Keamanan Named Pipe & Local Webhook** | Local-only, anti squatting/CSRF/DNS rebinding | Named Pipe wajib `PIPE_REJECT_REMOTE_CLIENTS` + `FILE_FLAG_FIRST_PIPE_INSTANCE` + DACL SDDL Current User/Logon SID (tanpa `FILE_GENERIC_WRITE`) + cek `GetNamedPipeClientProcessId`; Local Webhook wajib bind `127.0.0.1`, validasi `Host` allowlist, tolak `Origin`/`Sec-Fetch-Site: cross-site`, token 256-bit `X-Pet-Token`, rate limit, batas payload 4 KB. |
| **Rahasia, Aksesibilitas & Signing** | Zero plaintext secret, OS-respectful, distribusi tepercaya | API Key BYOK disimpan via Windows Credential Manager (`CredWriteW`) / DPAPI (`CryptProtectData`), tidak pernah plaintext di `config.toml`; hormati OS Reduced Motion (`SPI_GETCLIENTAREAANIMATION`) & Global Mute; strategi Code Signing (Azure Trusted Signing / SignPath / Microsoft Store MSIX) untuk rilis publik. |

---

## 3. Arsitektur 3 Proses & Struktur Cargo Workspace

### Topologi Komunikasi
Gunakan **Windows Named Pipe** (`\\.\pipe\pet_companion_v1`) dengan *framing* **NDJSON (*Newline-Delimited JSON*)** berversi, dikunci dengan `PIPE_REJECT_REMOTE_CLIENTS`, `FILE_FLAG_FIRST_PIPE_INSTANCE`, DACL SDDL eksplisit untuk Current User / Logon SID (**tanpa** `FILE_GENERIC_WRITE` karena berbagi bit dengan `FILE_CREATE_PIPE_INSTANCE`), serta verifikasi `GetNamedPipeClientProcessId` untuk perintah sensitif. Karena memakai `FILE_FLAG_FIRST_PIPE_INSTANCE`, server wajib menerapkan **Named Pipe Reconnect Loop** (menggunakan ulang handle pipe yang sama dengan pola `DisconnectNamedPipe` -> `ConnectNamedPipe`) untuk siklus buka-tutup `pet-settings`:
```json
{"v":1,"type":"physics.update","payload":{"gravity":980.0,"bounciness":0.35}}
```

1. **`pet-daemon` (Core Engine — 24/7 di System Tray):** Overlay rendering, fisika 2D, HFSM, sensor OS pasif, deteksi *dock/taskbar*, interaksi *drag/drop/pet*, koordinasi *multi-pet*.
2. **`pet-settings` (Interactive Control Studio — Tauri v2 + React + TS + Tailwind):**
   - Palet default *dark mode*: deep space navy & slate (`#070B19`, `#0E152B`, `#25325C`, aksen `#6366F1` electric indigo). Hindari `#FFFFFF` polos dan `#000000` pekat.
   - **Single-Engine Live Control:** Jangan membuat ulang simulasi fisika di frontend. Geser slider, tombol **"Drop Test"**, ganti warna aksen, atau ubah *No-Fly Zones* langsung dikirim lewat Named Pipe dan menggerakkan **pet asli di desktop** secara *real-time*.
   - Komponen UI wajib: *Preset Cards* (*Deep Focus*, *Chill Companion*, *Playground*), *Interactive Monitor Zone Map* (klik-drag untuk blok area baca / *No-Fly Zones*), *Visual Rule Builder* ("Saat [Kondisi] -> Lakukan [Aksi]"), *Pet Wardrobe & Multi-Pet Roster*, tab *Explore Pets* (baca `registry.json` GitHub), serta *Zero-Guilt Milestone Stats*.
3. **`pet-worker` (On-Demand Utilities — *Spawn -> Execute -> Exit*):**
   - **`pet-converter` (Hybrid Tiered):**
     - *Tier 1 (Built-in Native Rust):* `image` & `zip` untuk PNG/JPG/WebP, *resize/compress*, *strip EXIF*, *quick ZIP*. **Wajib non-destruktif** (selalu buat file baru dengan *suffix*).
     - *Tier 2 (External CLI Sidecar Adapter, opsional):* Jembatan generik ke *binary* eksternal seperti `ffmpeg` atau `KnifeLemon/Filee`. **Aturan eksekusi aman:** panggil langsung via `std::process::Command` dengan argumen terpisah (**dilarang** `cmd /C`), wajib sisipkan separator `--` sebelum path file (anti *argument injection*), dan tolak path UNC (`\\server\share`) untuk mencegah kebocoran hash NTLM. **Aturan audit sebelum integrasi `Filee`:** pastikan mendukung mode CLI/*headless*, cek apakah membawa *hidden bloat* (`ffmpeg`/`LibreOffice`/`ImageMagick`), dan cek `LICENSE` (jika GPL/AGPL, jangan di-*link* langsung—panggil sebagai proses eksternal terpisah).
     - *Drop Safety (Delayed Staging Undo 5 Detik):* Melempar file ke pet selalu menampilkan *radial menu* aksi. Untuk pemindahan ke Recycle Bin, **jangan** langsung menghapus lalu mencoba me-restore; tahan file di *pending queue* selama 5 detik sambil menampilkan tombol **Undo**, dan pindahkan ke Recycle Bin via `IFileOperation` (`FOF_ALLOWUNDO`) hanya setelah 5 detik berakhir tanpa dibatalkan.
   - **`pet-ai` (Opt-In, Nonaktif Default, Stateless):** Tanpa model lokal. Hanya *HTTP client* ringan ke API BYOK atau server lokal (`localhost` Ollama/LM Studio) untuk aksi 1-langkah (*drop* file/teks atau *clipboard* -> ringkas / rapikan / jelaskan *error* -> salin hasil -> tutup & bebaskan memori). API key BYOK wajib disimpan di **Windows Credential Manager (`CredWriteW`) / DPAPI (`CryptProtectData`)** — atau hanya lewat *environment variable* pada *Portable Mode* — **dilarang** disimpan *plaintext* di `config.toml`.

### Struktur Cargo Workspace
```text
pet-companion/
├── Cargo.toml                  # Workspace root (release: lto=true, strip=true, opt-level="z")
├── crates/
│   ├── pet-core/               # Shared types, config schema_version, Vec<PetEntity>, event bus
│   ├── pet-win32/              # Layered HWND, PerMonitorV2 DPI, dock tracker, IDropTarget, WASAPI, WDA, VirtualDesktop
│   ├── pet-render/             # tiny-skia backbuffer, 4-layer rig, spring deform, dynamic 1px rim outline
│   ├── pet-physics/            # Gravity, bounce, dt clamp (<= 0.05s), coyote time, multi-monitor bounds
│   ├── pet-fsm/                # Priority HFSM (P0–P4) & rare idle quirks (1–2%)
│   ├── pet-pack/               # Sandboxed .petpack (.zip) loader, TOML validator, Shimeji importer
│   ├── pet-ipc/                # Windows Named Pipe NDJSON server/client + local webhook endpoint
│   ├── pet-converter/          # Tier 1 native converter + Tier 2 CLI sidecar adapter
│   └── pet-ai/                 # Optional stateless BYOK/Ollama HTTP client
├── apps/
│   ├── pet-daemon/             # Entry point daemon + build.rs (PerMonitorV2 manifest & icon) + System Tray
│   └── pet-settings/           # Tauri v2 + React + TS + Tailwind Control Studio
├── assets/
│   └── default-pet/            # Karakter default (Noctis the Cyber Cat) sebagai fallback anti-crash + micro-foley
└── docs/
    ├── ARCHITECTURE.md
    ├── PETPACK_SPEC.md
    └── QA_CHECKLIST.md
```

---

## 4. Spesifikasi Teknis Kritis & Guardrail Win32

### A. Windowing, Rendering, & Multi-Pet
1. **Per-Entity Compact HWND:** Dilarang membuat 1 jendela transparan raksasa seukuran seluruh monitor/virtual desktop. Setiap `PetEntity` memiliki 1 HWND kompak pas di sekitar kanvas pet (mis. 256×256 px pada DPI saat ini) dan 1 `DIBSection` persisten masing-masing.
2. **Move Tanpa Redraw:** Saat memindahkan pet tanpa pergantian *frame* animasi, cukup geser posisi lewat `UpdateLayeredWindow` (`pptDst`) tanpa merender ulang piksel.
3. **Window Flags Wajib:** `WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW` (bebas *focus stealing*, tidak mengotori `Alt+Tab`).
4. **Per-Pixel Click-Through:** Toggle `WS_EX_TRANSPARENT` dinamis berdasarkan nilai alpha piksel kursor; ambang batas *hitbox* `alpha >= 32` (tidak termasuk *1px dynamic rim outline*).
5. **Screen-Share Privacy (`WDA_NONE` Default):** Default **OFF** (`WDA_NONE`) dan berupa *toggle* opt-in ke `SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE)` agar pet terlihat di mata user tapi tersembunyi di Zoom, Google Meet, Discord, dan OBS. Saat masuk `STEALTH_FREEZE` (game/app *fullscreen* aktif), wajib reset ke `WDA_NONE` + `SW_HIDE` agar tidak menyisakan *hidden capture-excluded topmost window* yang memicu heuristik *anti-cheat*. Catatan OS: pada Windows < 10 v2004, `WDA_EXCLUDEFROMCAPTURE` terdegradasi menjadi `WDA_MONITOR` (kotak hitam).
6. **Build Hygiene & Logging (Crate Pinning):**
   - Gunakan `windows` crate modern (bukan `winapi` *legacy*) dengan *feature flags* minimal.
   - Gunakan `tiny-skia`, `resvg`/`usvg`, `toml`, `serde`, `zip` (tanpa default features berat), `tracing` + `tracing-appender` (*rolling log file* ke `%AppData%/PetCompanion/logs/` atau `./logs/` di *Portable Mode*, retensi ketat maksimal **5 file × 5 MB**).
   - Penulisan `config.toml` wajib **Windows-Safe Atomic Write**: tulis ke file `.tmp` di direktori yang sama, `flush`/`sync_all`, lalu ganti via `MoveFileExW` (`MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH`) atau `tempfile::persist` dengan retry singkat untuk menghadapi file lock sementara Windows Defender/*indexer*.
   - Pasang `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]` pada `pet-daemon` (hindari jendela CMD hitam di *release*), panggil `AttachConsole(ATTACH_PARENT_PROCESS)` bila `--smoke-test` dijalankan pada *release build*, dan pasang `std::panic::set_hook` yang menulis *panic* ke file log.
   - Gunakan `build.rs` (mis. `winresource`/`embed-resource`) untuk menanamkan Windows Application Manifest (`PerMonitorV2` DPI awareness + Common Controls v6) dan ikon `.ico` ke `pet-daemon.exe`.
   - Implementasikan System Tray secara native via `Shell_NotifyIconW`.

### B. Lifecycle, Drag-Drop, & Ketahanan OS 24 Jam
1. **Single-Instance Mutex:** Kunci `pet-daemon` via `Local\PetCompanion_SingleInstance`. Jika *instance* kedua dijalankan, kirim sinyal *focus/open-settings* ke *instance* aktif lalu keluar.
2. **Orphan Protection:** `pet-daemon` meluncurkan `pet-settings.exe` dari direktori executable yang sama; bila Named Pipe putus karena daemon mati, `pet-settings` otomatis menutup diri bersih.
3. **Drag-and-Drop Hover (`IDropTarget`):** Wajib menggunakan COM `IDropTarget` (`OleInitialize` + `RegisterDragDrop`), bukan sekadar `WM_DROPFILES`, agar state `FileDropHover` aktif saat file melayang di atas pet sebelum dilepas. Untuk mengatasi konflik `WS_EX_TRANSPARENT` (yang memblokir `DragEnter`/`DragOver`), lepas `WS_EX_TRANSPARENT` secara reaktif saat kursor memasuki *hitbox* `alpha >= 32` (`GetCursorPos` + `ScreenToClient`). Catatan UIPI: *drag* dari proses *elevated*/Admin ke daemon non-elevated diblokir Windows secara desain.
4. **HiDPI, Multi-Monitor, & Sleep Recovery:**
   - Hitung batas dunia dari `EnumDisplayMonitors` (dukung koordinat X/Y negatif untuk monitor sekunder di kiri/atas).
   - Dengarkan `WM_DISPLAYCHANGE` untuk menarik pet kembali ke layar aktif saat monitor dicabut.
   - *Clamp* `delta_time` maksimal `0.05` detik agar pet tidak terpental keluar layar saat laptop bangun dari *sleep*.
5. **Dock Auto-Hide & Coyote Time Physics:**
   - Posisi default berdiri di atas *taskbar/dock* bawah.
   - Pantau Taskbar Windows via `SHAppBarMessage` + `SetWinEventHook` pada `Shell_TrayWnd`, serta sediakan **Target Dock Picker** (pilih HWND/nama proses *custom floating dock* pihak ketiga) sebagai lantai utama.
   - Saat *dock* sembunyi (*auto-hide*), picu **Coyote Time** (~120–150 ms melayang kaget dengan ikon `!` dan kaki mengayuh cepat) -> jatuh kena gravitasi -> *squash & stretch* di dasar layar. Saat *dock* naik lagi, dorong pet ke atas dengan pantulan halus.
   - Dengarkan broadcast `TaskbarCreated` untuk mendaftarkan ulang ikon System Tray dan memulihkan *floor collider* bila `explorer.exe` *restart*.
6. **Virtual Desktop & Panic Controls:**
   - Integrasikan **API resmi `IVirtualDesktopManager`** dengan pola *follow-on-switch* (`IsWindowOnCurrentVirtualDesktop` + `MoveWindowToDesktop` saat jendela foreground berpindah desktop; opsi: ikut berpindah ke desktop aktif vs terkunci di 1 desktop). **Dilarang** mengandalkan *undocumented COM* (`IVirtualDesktopPinnedWindow`) yang rentan pecah tiap pembaruan Windows 11.
   - Global shortcut darurat `Ctrl + Shift + H` (*instant hide/show*) dan tombol **"Recall All Pets"** di System Tray.
   - Dukung **Portable Mode** (deteksi file `portable.flag` di samping `.exe`), `schema_version` pada `config.toml` (auto-fallback jika korup), dan *first-run onboarding* 10 detik (terjun ke *dock*, melambai, 1 balon petunjuk singkat).

### C. Konsep Karakter, Sensor Konteks Pasif, & Priority HFSM
- **Karakter Flagship (Default):** *Noctis the Cyber Cat* — siluet minimalis ramah *dark mode* (slate/deep navy + aksen mata/telinga `#6366F1` yang bisa menyesuaikan aksen Windows) dengan **1px dynamic rim outline** / *soft shadow* agar tetap terbaca di *wallpaper* gelap maupun terang.
- **4-Layer Modular Rig:** (1) *Base Body* + *squash & stretch*, (2) *Dynamic Face/Eyes* (*subtle eye-tracking* ke kursor + *blinking* acak), (3) *Secondary Motion* (telinga & ekor pakai *damped spring physics*), (4) *Contextual Props* (*headphone*, kacamata, kopi, payung).
- **Sensor OS Pasif (Bebas Hook Keyboard & Caret Tracking Rapuh):** Jangan bergantung pada `GetGUIThreadInfo` (`rcCaret`) yang sering gagal di Electron/Chrome. Gunakan `GetLastInputInfo`, `SetWinEventHook` (**wajib** flag `WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS`; **dilarang keras** `WINEVENT_INCONTEXT` agar zero DLL injection), `SHQueryUserNotificationState`, `GetCursorPos`, Windows SMTC, dan WASAPI `IAudioMeterInformation` (*peak float* tunggal, dilengkapi *auto-reconnect* saat perangkat audio/IEM dicabut-pasang). Hormati preferensi OS **Reduced Motion** (`SPI_GETCLIENTAREAANIMATION`) serta sediakan *Global Mute* instan untuk *micro-foley*.
- **Anti-Ganggu Halus:**
  - *Cinema Ghost Mode:* Audio media aktif + jendela pemutar/browser video + mouse diam lebih dari 8 detik -> pet melipir ke sudut atau memudar transparan (~20%).
  - *Safe Gutter Mode:* Aplikasi dokumen/pembaca aktif dengan pola *scroll* -> pet tetap di margin tepi atau atas *dock*.
  - *Fade-to-Ghost:* Kursor melaju cepat ke arah pet -> memudar transparan & *click-through* halus (hindari lompat mendadak yang mengganggu *peripheral vision*).
  - *No-Fly Zones:* Exclusion rect dari *Monitor Zone Map*.

| Prioritas | State Utama | Sub-State Contoh | Pemicu (Trigger) | Perilaku & Transisi |
| :---: | :--- | :--- | :--- | :--- |
| **P0** | `STEALTH_FREEZE` | `Hidden`, `TrayPeek` | Game/app *fullscreen* atau *Focus Mode* manual. | Sembunyi halus, hentikan render loop (~0% CPU). Pulih 2 detik setelah keluar *fullscreen*. |
| **P1** | `DIRECT_INTERACT` | `BeingPetted`, `Dragged`, `Thrown`, `FileDropHover`, `Falling` | Elus kursor, drag-and-drop, atau *dock auto-hide* turun. | 60 FPS aktif; *coyote time* + gravitasi + pantulan; lepas file -> radial menu. |
| **P2** | `UTILITY_ACTIVE` | `RadialMenu`, `QuickAI`, `PomodoroGuard` | Klik kanan / ganda / *hotkey* / file di-*drop*. | Tampilkan *floating pill* minimalis; *unload* UI saat ditutup. |
| **P3** | `CONTEXT_MIRROR` | `VibingMusic`, `CodingBuddy`, `NightOwl`, `CinemaGhost`, `WellnessNudge` | Musik SMTC/WASAPI, sesi kerja panjang (60+ mnt), video aktif, atau lewat jam 23:00. | Pasang *headphone* & manggut ikut *beat*, kacamata, peregangan/ikon air minum, topi tidur, atau *fade* transparan. |
| **P4** | `AUTONOMOUS` | `Idle`, `PerchOnWindow`, `Wander`, `PeekEdge`, `Nap`, `RareQuirk` | Tanpa *interrupt* selama X detik (berbobot *mood*). | Jalan di *dock*, duduk di *title bar* jendela aktif, *greeting*/*Totem Stack* antar-pet, kejutan *rare quirk* (peluang 1–2%), tidur saat AFK > 5 mnt. |

---

## 5. Spesifikasi Lengkap Format `.petpack` (`schema_version = 1`)

`.petpack` adalah arsip **`.zip` standar** yang diganti ekstensinya, berisi data murni (tanpa skrip eksekusi). Saat dipasang, file diekstrak ke `%AppData%/PetCompanion/packs/<pack_id>/` (atau `./packs/` di *Portable Mode*).

### Struktur Folder
```text
cyber-neko.petpack (berformat ZIP)
├── manifest.toml            # Konfigurasi utama karakter (WAJIB)
├── preview.png              # Thumbnail 256x256 untuk Settings Wardrobe (WAJIB)
├── LICENSE.txt              # Lisensi aset kreator (MIT / CC-BY / dll.)
├── layers/                  # Dipakai jika render_mode = "layered_rig"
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
├── props/                   # Aksesoris kontekstual opsional
│   ├── headphones.png
│   ├── glasses.png
│   ├── coffee.png
│   └── umbrella.png
└── sfx/                     # Micro-foley ringan (.ogg/.wav, opsional, default halus/muteable)
    ├── purr.ogg
    ├── land_soft.ogg
    └── shock_blip.ogg
```

### Mode Render & Aturan Praktis
- **`layered_rig` (Flagship):** Memisahkan *body*, *eyes*, *spring ears/tail*, dan *props* (gerakan paling hidup).
- **`sprite_sheet` (Klasik / Shimeji):** Memetakan *frame* PNG standar ke state HFSM.
- **`auto_flip_x = true` (Default):** Kreator cukup menggambar karakter menghadap kanan; *renderer* otomatis mencerminkan layer, pivot *spring*, dan *anchor props* saat menghadap kiri.
- **State Fallback Chain (Wajib di `pet-pack` / `pet-fsm`):**
  - `coyote_shock` -> `fall` -> `idle`
  - `vibing_music` / `coding_buddy` / `night_owl` / `cinema_ghost` -> `idle`
  - `petted` / `dragged` / `perch` -> `idle`
- **Hitbox Alpha Threshold:** `alpha >= 32` (tidak termasuk *1px rim outline*).

### Contoh Lengkap `manifest.toml`
```toml
[pack]
schema_version = 1
id = "cyber-neko-indigo"
name = "Noctis the Cyber Cat"
author = "Naufal"
version = "1.0.0"
render_mode = "layered_rig"       # "layered_rig" | "sprite_sheet"
license = "CC-BY-4.0"
description = "Kucing bayangan minimalis ramah dark mode dengan aksen electric indigo."

[canvas]
logical_width = 128
logical_height = 128
foot_anchor = [64, 120]
scale_min = 0.5
scale_max = 2.0
auto_flip_x = true
pixelated = false
rim_outline_color = "#6366F1"
rim_outline_alpha = 0.35
hitbox_alpha_threshold = 32

[physics]
mass = 1.0
bounciness = 0.32
friction = 0.85
coyote_time_ms = 140
spring_stiffness = 180.0
spring_damping = 14.0

[rig]
eye_center = [64, 56]
eye_max_offset = 4.5
blink_interval_sec = [3.0, 7.5]

[[rig.springs]]
name = "tail"
asset = "layers/tail.png"
pivot = [34, 96]
z_index = -1
lag_factor = 1.2

[[rig.springs]]
name = "ear_left"
asset = "layers/ear_left.png"
pivot = [46, 36]
z_index = 2
lag_factor = 0.6

[[rig.springs]]
name = "ear_right"
asset = "layers/ear_right.png"
pivot = [82, 36]
z_index = 2
lag_factor = 0.6

[props.headphones]
asset = "props/headphones.png"
anchor = [64, 42]
z_index = 5
trigger_state = "vibing_music"

[props.glasses]
asset = "props/glasses.png"
anchor = [64, 56]
z_index = 4
trigger_state = "coding_buddy"

[states.idle]
body = "layers/body_idle.png"
eyes = "layers/eyes_normal.png"
fps = 4
loop = true

[states.walk]
body_sheet = "layers/body_walk_sheet.png"
frame_size = [128, 128]
frame_count = 6
eyes = "layers/eyes_normal.png"
fps = 12
loop = true

[states.coyote_shock]
body = "layers/body_fall.png"
eyes = "layers/eyes_shock.png"
fps = 24
loop = true

[states.petted]
body = "layers/body_idle.png"
eyes = "layers/eyes_happy.png"
sfx = "sfx/purr.ogg"
fps = 16
loop = true

[states.sleep]
body = "layers/body_sleep.png"
eyes = "layers/eyes_happy.png"
fps = 2
loop = true

[audio]
default_volume = 0.25
```

### Keamanan Sandbox Loader (6 Lapis)
1. **Zero Executable Content:** Hanya izinkan `.toml`, `.png`, `.svg`, `.ogg`, `.wav`, `.txt`. Tolak ekstensi lain (`.exe`, `.dll`, `.js`, `.ps1`, `.bat`, `.wasm`).
2. **Anti Zip-Slip & Path Sanitization:** Tolak path mengandung `..`, *drive letter*, *absolute path*, *symlink*, NTFS Alternate Data Streams (`:`), serta *Windows reserved device names* (`CON`, `NUL`, `AUX`, `PRN`, `COM1`–`COM9`, `LPT1`–`LPT9`).
3. **Anti Zip-Bomb:** Batas total dekompresi maksimal **15 MB**, maksimal **150 file** per arsip, dan batas **compression ratio maksimal 50:1** (dicek saat *streaming*).
4. **Magic Bytes & Dimensi:** Verifikasi *header* biner gambar; batas maksimal **2048×2048 px** per *sprite sheet*.
5. **Safe SVG Subset:** Parsing lewat `usvg`/`resvg` hanya untuk elemen vektor statis; buang tag `<script>`, *event handler*, dan URL eksternal.
6. **Graceful Auto-Fallback & Supply-Chain Registry:** Pack korup / `schema_version` tak dikenal -> catat log, tampilkan notifikasi halus di *tray*, lalu muat karakter default bawaan tanpa *crash*. Unduhan dari `registry.json` (*Explore Pets*) wajib HTTPS-only dan lolos verifikasi **SHA-256 hash** (serta opsional tanda tangan Ed25519).

### Shimeji Importer (1-Klik)
Membaca folder Shimeji (`img/shime1.png`–`shime46.png` + opsional `conf/actions.xml`), memetakan pose standar (`shime1` berdiri, `2–3` jalan, `4` jatuh, `5–10` diseret, `11` duduk), lalu mengemasnya secara lokal menjadi `.petpack` (`render_mode = "sprite_sheet"`). Parsing `conf/actions.xml` **wajib** memakai parser XML Rust yang aman dari **XXE & entity expansion DoS** (misalnya `roxmltree` atau `quick-xml`).

---

## 6. Roadmap Gate-Driven (v0.1 -> v1.0)
Dilarang melompat ke milestone berikutnya sebelum **QA Gate** fase aktif dinyatakan lulus.

- **Step 0 — Blueprint & Scaffold:** Buat `docs/ARCHITECTURE.md`, `docs/PETPACK_SPEC.md`, `docs/QA_CHECKLIST.md`, dan inisialisasi Cargo workspace lolos `cargo check`.
- **v0.1 — Technical Spike & Win32 Core (Minggu 1–2):** `pet-win32`, `pet-render`, `pet-daemon` minimal (compact layered HWND, `WS_EX_NOACTIVATE`, `WS_EX_TOOLWINDOW`, per-pixel click-through `alpha >= 32`, `build.rs` manifest `PerMonitorV2` + icon, `DIBSection` persisten + `tiny-skia` placeholder + 1px rim outline, `WDA_NONE` default + toggle opt-in `WDA_EXCLUDEFROMCAPTURE`, helper `WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS`, single-instance mutex, `Shell_NotifyIconW` + `TaskbarCreated`, `Ctrl + Shift + H`, rolling logger retensi 5×5 MB + panic hook, atomic config write `MoveFileExW`, dan `--smoke-test` dengan `AttachConsole`).
  - *QA Gate:* RAM ~15–20 MB, delta GDI = 0 setelah warmup, 0 *focus stealing*, lolos `--smoke-test`.
- **v0.3 — Tactile Physics, Dock Auto-Hide & HFSM Dasar (Minggu 3–5):** Gravitasi, pantulan, `dt <= 0.05s`, multi-monitor virtual bounds, `WM_DISPLAYCHANGE`, deteksi taskbar *auto-hide* + *Coyote Time* (~120–150 ms) + *lift-up bounce*, *Target Dock Picker*, *damped spring* telinga/ekor, *eye-tracking*, elus/angkat/lempar, duduk di *title bar* jendela, *Dynamic Frame Pacing*.
- **v0.5 — Anti-Ganggu Cerdas, Audio Vibe & `.petpack` (Minggu 6–8):** Priority HFSM penuh (P0–P4), *Cinema Ghost Mode*, *Safe Gutter Mode*, *Fade-to-Ghost*, *Battery Saver*, Windows SMTC + WASAPI *peak meter* (*auto-reconnect*), sandboxed `.petpack` loader + *Shimeji Importer* + *micro-foley* opsional.
- **v0.7 — Live Interactive Settings Studio & Multi-Pet (Minggu 9–11):** Named Pipe NDJSON (`pet-ipc`), orphan protection, UI `pet-settings` (*Spawn-on-Demand, Destroy-on-Close*, palet `#070B19`/`#6366F1`, Preset Cards, live physics slider + Drop Test, Monitor Zone Map, Visual Rule Builder, Wardrobe), multi-pet (`Vec<PetEntity>` + greeting & Totem Stack), *Virtual Desktop policy*, *Rare Idle Quirks* (1–2%).
- **v0.9 — Modular Micro-Utilities (Minggu 12–14):** COM `IDropTarget` (`FileDropHover`) + radial menu + Undo 5 detik, `pet-converter` (Tier 1 native + Tier 2 CLI sidecar opsional seperti `Filee`/`ffmpeg`), Visual Pomodoro & *Wellness Nudge*, opt-in `pet-ai` stateless client, Local Webhook API.
- **v1.0 — Hardening, Soak Test & Rilis Publik (Minggu 15–16):** *First-run onboarding* 10 detik, *Portable Mode* (`portable.flag`), `registry.json` *Explore Pets* di GitHub (HTTPS + SHA-256), CI/CD GitHub Actions, strategi *code signing* (Azure Trusted Signing / SignPath untuk open-source / Microsoft Store MSIX untuk meminimalkan hambatan SmartScreen), distribusi `winget`/Scoop, *soak test* 12 jam.

---

## 7. Matriks QA Verification Gate (Target Rilis v1.0)
1. **12-Hour Soak Test:** Kenaikan RAM di bawah ~5% dari menit ke-10; *GDI Objects* dan *Handles* tetap datar.
2. **Dual-Monitor Mixed DPI:** Monitor utama 150% dan sekunder 100% (koordinat negatif): perpindahan mulus tanpa terpotong.
3. **Screen-Share Privacy:** Toggle *Exclude from Capture* aktif -> tidak tertangkap di OBS Display Capture, Zoom, dan Discord.
4. **Chaos OS Recovery:** *Restart* `explorer.exe`, cabut monitor, ganti perangkat audio, dan *Sleep -> Wake* -> pulih dalam kurang dari ~3 detik tanpa *crash*.
5. **Security & Malformed Pack:** `.petpack` berisi `../../evil.txt`, *zip bomb* 500 MB, atau TOML korup -> ditolak bersih, tercatat di log, *fallback* ke default pet.
6. **Game & Focus Integrity:** Game *fullscreen* berat & mengetik cepat di IDE -> ~0% CPU saat game aktif, tanpa kehilangan fokus *keyboard* saat kursor melintasi pet.

---

## 8. Aturan Automated Self-Test (`--smoke-test`)
`pet-daemon --smoke-test` wajib:
1. Menginisialisasi layered HWND kompak & `DIBSection`.
2. Menjalankan 100 iterasi render `tiny-skia` (*warmup* 10 iterasi pertama, lalu ukur `GetGuiResources(GR_GDIOBJECTS)`).
3. Memvalidasi pembacaan DPI & `EnumDisplayMonitors`.
4. Mencetak laporan JSON (`status`, `gdi_delta`, `monitors`, `dpi`) dan keluar dengan *exit code* `0` bila `gdi_delta == 0`.

Setelah menyelesaikan kode tiap milestone, agen wajib menjalankan:
- `cargo clippy --workspace -- -D warnings`
- `cargo test --workspace`
- `cargo run -p pet-daemon -- --smoke-test`