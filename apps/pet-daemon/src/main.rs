#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod logging;
mod lyrics;
mod smoke_test;

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Instant;

use crate::lyrics::{format_lyric_bubble, LyricDisplay, LyricsManager};
use pet_ai::{spawn_ai_action, AiAction};
use pet_converter::{
    load_mini_thumbnail, plan_folder_organization, save_ocr_text_sidecar, spawn_make_fit_job,
    spawn_ocr_job, spawn_organize_job, spawn_zip_job, undo_folder_organization, FitPreset,
    FolderPlan, FolderUndoManifest,
};
use pet_core::{
    physical_canvas_size, AppConfig, NoFlyZone, Personality, PetProfile, PocketItem, RuleEntry,
    DEFAULT_RIM_RGBA, SINGLE_INSTANCE_MUTEX,
};
use pet_fsm::{
    compute_follow_cursor_vx, ActiveJobKind, FsmInput, PetFsm, PetState, FOLLOW_CURSOR_DEADZONE_PX,
};
use pet_ipc::{
    generate_webhook_token, DaemonTelemetry, DockCandidateInfo, InstalledPackInfo, IpcEnvelope,
    LocalWebhookServer, NamedPipeServer, RequestHandler, WebhookAction, PIPE_NAME,
};
use pet_pack::{
    download_and_install_pack, fetch_registry_https, import_shimeji_dir, import_shimeji_zip,
    load_petpack_or_fallback, manifest::RenderMode, LoadedPetPack, PackLoadOutcome, PackRegistry,
    RegistryEntry,
};
use pet_physics::{FloorSurface, PetPhysics, PhysicsConfig, WorldBounds};
use pet_render::{
    encode_preview_thumbnail_data_url, ActionAnim, HeldItemKind, HeldThumbnail, HitZone, PetCanvas,
    RenderPose, SpriteSheetPack,
};
use pet_win32::{
    atomic_write_file, attach_parent_console, classify_foreground_app, decode_arc_action,
    decode_quick_action, delete_secret, enable_per_monitor_v2_dpi, enumerate_dock_candidates,
    enumerate_monitors, has_secret, is_fullscreen_app_active, is_portable_mode,
    is_reduced_motion_enabled, is_run_at_startup_enabled, move_to_recycle_bin, query_power_status,
    read_clipboard_text, read_secret, register_ai_hotkey, register_toggle_hide_hotkey,
    set_run_at_startup, show_context_menu, store_secret, unregister_ai_hotkey,
    unregister_toggle_hide_hotkey, user_idle_seconds, window_dpi, working_set_bytes,
    write_clipboard_text, ActiveWindowTracker, ArcAction, AudioMonitor, DelayedRecycleQueue,
    DockCandidate, DockTracker, DropCategory, DropEvent, DropTargetRegistration, FloatingPill,
    FoleySound, GlassArcMenu, GlassQuickMenu, MicroFoleyPlayer, OleRuntimeGuard,
    OutOfContextWinEventHook, PetWindow, PillActionKind, QuickMenuAction, QuickMenuState,
    SingleInstanceGuard, SpeechBubble,
    TrayCommand, TrayIcon, VirtualDesktopPolicy, CRED_TARGET_AI_KEY, CRED_TARGET_WEBHOOK_TOKEN,
    HOTKEY_AI_ACTION_ID, HOTKEY_TOGGLE_HIDE_ID, WM_TRAY_ICON,
};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::HWINEVENTHOOK;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, ReleaseCapture, SetCapture, VK_LBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos,
    GetForegroundWindow, GetMessageW, KillTimer, LoadCursorW, PostMessageW, PostQuitMessage,
    RegisterClassExW, RegisterWindowMessageW, SetCursor, SetTimer, TranslateMessage,
    EVENT_OBJECT_LOCATIONCHANGE, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND,
    EVENT_SYSTEM_MINIMIZESTART, HWND_BROADCAST, IDC_ARROW, MA_NOACTIVATE, MSG, WM_APP,
    WM_CAPTURECHANGED, WM_CONTEXTMENU, WM_DESTROY, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_HOTKEY,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_RBUTTONUP,
    WM_SETCURSOR, WM_TIMER, WNDCLASSEXW, WS_POPUP,
};

const TIMER_TICK_ID: usize = 1;
const INITIAL_TIMER_MS: u32 = 250; // 4 FPS idle
const WM_IPC_WAKE: u32 = WM_APP + 205;
const WM_DROP_EVENT: u32 = WM_APP + 206;
const WM_PILL_ACTION: u32 = WM_APP + 207;
const WM_WEBHOOK_ACTION: u32 = WM_APP + 208;
const WM_ASYNC_NOTICE: u32 = WM_APP + 209;
const WM_QUICK_MENU_ACTION: u32 = WM_APP + 211;
const WM_ARC_ACTION: u32 = WM_APP + 210;
const MAX_ACTIVE_PETS: usize = 8;

enum AsyncNotice {
    AiText(String),
    OcrText { image_path: PathBuf, text: String },
    OrganizeDone { manifest: FolderUndoManifest, count: usize },
    JobToast(String),
    Toast(String),
}

struct PendingDropContext {
    files: Vec<PathBuf>,
    text: Option<String>,
    category: DropCategory,
}

static WIN_EVENT_DIRTY: AtomicBool = AtomicBool::new(true);

unsafe extern "system" fn win_event_callback(
    _hook: HWINEVENTHOOK,
    _event: u32,
    _hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    WIN_EVENT_DIRTY.store(true, Ordering::Relaxed);
}

struct IpcCommand {
    env: IpcEnvelope,
    reply_tx: mpsc::Sender<IpcEnvelope>,
}

struct PetEntity {
    profile: PetProfile,
    window: PetWindow,
    canvas: PetCanvas,
    physics: PetPhysics,
    fsm: PetFsm,
    phase: f32,
    dragging: bool,
    file_drop_hover: bool,
    drag_offset: (i32, i32),
    drag_start_cursor: (i32, i32),
    last_tap_at: Option<Instant>,
    tap_wave_remaining: f32,
    poke_shock_remaining: f32,
    last_sprite_key: String,
    prev_sprite_key: Option<String>,
    transition_elapsed: f32,
    just_thrown: bool,
    last_state: PetState,
    last_pos_px: (i32, i32),
    last_fps: u32,
    walk_anim_secs: f32,
    _drop_target: Option<DropTargetRegistration>,
}

impl PetEntity {
    #[allow(clippy::too_many_arguments)]
    fn spawn(
        profile: PetProfile,
        config: &AppConfig,
        start_x: i32,
        start_y: i32,
        dpi: u32,
        seed: u64,
        wake_hwnd: HWND,
        drop_tx: mpsc::Sender<DropEvent>,
        sprite_pack: Option<&SpriteSheetPack>,
    ) -> Result<Self, String> {
        let logical_px = ((config.logical_size as f32) * profile.scale.clamp(0.5, 2.0)).round() as u32;
        let canvas_px = physical_canvas_size(logical_px.clamp(64, 512), dpi);
        let mut window = PetWindow::new(canvas_px, canvas_px, start_x, start_y, Some(pet_wnd_proc))
            .map_err(|e| format!("PetWindow::new failed: {e}"))?;
        let mut canvas = PetCanvas::new(canvas_px, canvas_px)
            .ok_or_else(|| "PetCanvas::new failed".to_string())?;

        let accent = parse_hex_rgba(&profile.accent_hex, 0xFF);
        let init_pose = RenderPose {
            accent_rgba: accent,
            show_headphones: profile.headphones,
            show_glasses: profile.glasses,
            ..RenderPose::default()
        };
        if let Some(sp) = sprite_pack {
            canvas.render_sprite_pose(sp, "idle", &init_pose, DEFAULT_RIM_RGBA, None);
        } else {
            canvas.render_noctis_pose(&init_pose, DEFAULT_RIM_RGBA);
        }
        window
            .present(canvas.bgra_pixels(), canvas_px, canvas_px, Some((start_x, start_y)))
            .map_err(|e| format!("initial present failed: {e}"))?;
        let _ = window.set_exclude_from_capture(config.exclude_from_capture);

        let drop_target = DropTargetRegistration::register(
            window.hwnd(),
            wake_hwnd,
            WM_DROP_EVENT,
            drop_tx,
        )
        .ok();

        let phys_cfg = PhysicsConfig {
            gravity: config.gravity,
            bounciness: config.bounciness,
            ..PhysicsConfig::default()
        };
        Ok(Self {
            profile,
            window,
            canvas,
            physics: PetPhysics::new(start_x as f32, start_y as f32, phys_cfg),
            fsm: PetFsm::with_seed(seed),
            phase: (seed % 100) as f32 * 0.06,
            dragging: false,
            file_drop_hover: false,
            drag_offset: (0, 0),
            drag_start_cursor: (0, 0),
            last_tap_at: None,
            tap_wave_remaining: 0.0,
            poke_shock_remaining: 0.0,
            last_sprite_key: "idle".to_string(),
            prev_sprite_key: None,
            transition_elapsed: 1.0,
            just_thrown: false,
            last_state: PetState::Idle,
            last_pos_px: (start_x, start_y),
            last_fps: 4,
            walk_anim_secs: 0.0,
            _drop_target: drop_target,
        })
    }

    fn resize_for_scale(
        &mut self,
        base_logical_size: u32,
        dpi: u32,
        bounds: &WorldBounds,
        sprite_pack: Option<&SpriteSheetPack>,
    ) {
        let logical_px =
            ((base_logical_size as f32) * self.profile.scale.clamp(0.5, 2.0)).round() as u32;
        let canvas_px = physical_canvas_size(logical_px.clamp(64, 512), dpi);
        let old_px = self.canvas.width() as i32;
        if self.canvas.resize(canvas_px, canvas_px) {
            let new_px = canvas_px as i32;
            let delta_x = (old_px - new_px) / 2;
            let delta_y = old_px - new_px;
            let target_x = self.physics.x.round() as i32 + delta_x;
            let target_y = self.physics.y.round() as i32 + delta_y;
            let (clamped_x, _, _, _) =
                bounds.clamp_position(target_x as f32, target_y as f32, new_px as f32, new_px as f32);
            let final_x = clamped_x.round() as i32;
            let final_y = target_y;
            self.physics.x = final_x as f32;
            self.physics.y = final_y as f32;
            self.last_pos_px = (final_x, final_y);

            let accent = parse_hex_rgba(&self.profile.accent_hex, 0xFF);
            let pose = RenderPose {
                phase: self.phase,
                accent_rgba: accent,
                show_headphones: self.profile.headphones,
                show_glasses: self.profile.glasses,
                ..RenderPose::default()
            };
            if let Some(sp) = sprite_pack {
                self.canvas.render_sprite_pose(sp, "idle", &pose, DEFAULT_RIM_RGBA, None);
            } else {
                self.canvas.render_noctis_pose(&pose, DEFAULT_RIM_RGBA);
            }
            let _ = self.window.present(
                self.canvas.bgra_pixels(),
                canvas_px,
                canvas_px,
                Some(self.last_pos_px),
            );
        }
    }
}

struct DaemonState {
    host_hwnd: HWND,
    config: AppConfig,
    config_path: PathBuf,
    pets: Vec<PetEntity>,
    bounds: WorldBounds,
    dock_tracker: DockTracker,
    window_tracker: ActiveWindowTracker,
    virtual_desktop: VirtualDesktopPolicy,
    audio_monitor: AudioMonitor,
    foley: MicroFoleyPlayer,
    tray: Option<TrayIcon>,
    ipc_rx: mpsc::Receiver<IpcCommand>,
    drop_tx: mpsc::Sender<DropEvent>,
    drop_rx: mpsc::Receiver<DropEvent>,
    webhook_tx: mpsc::Sender<WebhookAction>,
    webhook_rx: mpsc::Receiver<WebhookAction>,
    notice_tx: mpsc::Sender<AsyncNotice>,
    notice_rx: mpsc::Receiver<AsyncNotice>,
    webhook_server: Option<LocalWebhookServer>,
    recycle_queue: DelayedRecycleQueue,
    pill: Option<FloatingPill>,
    arc_menu: Option<GlassArcMenu>,
    speech_bubble: Option<SpeechBubble>,
    quick_menu: Option<GlassQuickMenu>,
    audio_peak_ema: f32,
    audio_bass_env: f32,
    beat_cooldown: f32,
    auto_placement_target: String,
    auto_placement_pending: Option<(String, Instant)>,
    manual_drag_pause_until: Option<Instant>,
    any_was_dragging: bool,
    lyrics: LyricsManager,
    last_lyric_track_key: String,
    last_lyric_text: String,
    user_bubble_until: Option<Instant>,
    last_bubble_at: Option<Instant>,
    bubble_pet_idx: usize,
    quick_menu_pet_idx: usize,
    pending_drop: Option<PendingDropContext>,
    pending_folder_plan: Option<FolderPlan>,
    last_organize_manifest: Option<FolderUndoManifest>,
    last_ocr_result: Option<(PathBuf, String)>,
    active_job: Option<ActiveJobKind>,
    action_phase: f32,
    held_item: Option<HeldItemKind>,
    held_thumb: Option<HeldThumbnail>,
    ai_hotkey_active: bool,
    pomodoro_running: bool,
    pomodoro_is_break: bool,
    pomodoro_remaining_secs: f32,
    active_streak_secs: f32,
    wellness_nudge_active: bool,
    celebrate_remaining: f32,
    onboarding_waiting_landing: bool,
    onboarding_pill_remaining: f32,
    last_pill_sec: i32,
    last_tick: Instant,
    last_milestone_save: Instant,
    timer_interval_ms: u32,
    user_hidden: bool,
    stealth_hidden: bool,
    last_cursor: Option<(i32, i32)>,
    msg_taskbar_created: u32,
    msg_activate_instance: u32,
    next_pet_seq: u64,
    pack_paths: HashMap<String, PathBuf>,
    pack_cache: HashMap<String, Arc<SpriteSheetPack>>,
    installed_packs: Vec<InstalledPackInfo>,
}

impl DaemonState {
    fn save_config(&self) {
        if let Ok(serialized) = self.config.to_toml_string() {
            if let Err(err) = atomic_write_file(&self.config_path, serialized.as_bytes()) {
                tracing::warn!("Failed to persist config.toml atomically: {err}");
            }
        }
    }

    fn sync_profiles_to_config(&mut self) {
        self.config.pets = self.pets.iter().map(|e| e.profile.clone()).collect();
    }

    fn build_telemetry(&self) -> DaemonTelemetry {
        let primary = self.pets.first();
        let fps = primary.map(|p| p.last_fps).unwrap_or(0);
        let mode = if self.stealth_hidden {
            "Stealth Freeze".to_string()
        } else {
            primary
                .map(|p| p.last_state.label().to_string())
                .unwrap_or_else(|| "Idle".to_string())
        };
        let ws_mb = ((working_set_bytes() as f64 / (1024.0 * 1024.0)) * 100.0).round() / 100.0;
        let dock_candidates = enumerate_dock_candidates(self.host_hwnd)
            .into_iter()
            .map(|c| DockCandidateInfo {
                hwnd: c.hwnd,
                process_name: c.process_name,
                title: c.title,
            })
            .collect();

        DaemonTelemetry {
            fps,
            mode,
            working_set_mb: ws_mb,
            active_pet_count: self.pets.len(),
            pomodoro_running: self.pomodoro_running,
            pomodoro_is_break: self.pomodoro_is_break,
            pomodoro_remaining_secs: self.pomodoro_remaining_secs.ceil().max(0.0) as u32,
            ai_key_configured: has_secret(CRED_TARGET_AI_KEY),
            webhook_token_configured: has_secret(CRED_TARGET_WEBHOOK_TOKEN),
            portable_mode: is_portable_mode(),
            installed_packs: self.installed_packs.clone(),
            monitors: self.bounds.monitors.clone(),
            dock_candidates,
            config: self.config.clone(),
        }
    }

    fn telemetry_envelope(&self) -> IpcEnvelope {
        match serde_json::to_value(self.build_telemetry()) {
            Ok(v) => IpcEnvelope::ok("state", v),
            Err(e) => IpcEnvelope::err(e.to_string()),
        }
    }

    fn toggle_visible(&mut self) {
        self.user_hidden = !self.user_hidden;
        let show = !self.user_hidden && !self.stealth_hidden;
        for pet in &mut self.pets {
            pet.window.set_visible(show);
        }
        tracing::info!("Pet visibility toggled -> {}", !self.user_hidden);
    }

    fn set_screen_share_privacy(&mut self, enabled: bool) {
        self.config.exclude_from_capture = enabled;
        for pet in &mut self.pets {
            let _ = pet.window.set_exclude_from_capture(enabled);
        }
        self.save_config();
    }

    fn set_muted(&mut self, muted: bool) {
        self.foley.set_muted(muted);
        self.config.muted = muted;
        self.save_config();
    }

    fn apply_physics_config(&mut self, gravity: Option<f32>, bounciness: Option<f32>, scale: Option<f32>, volume: Option<f32>) {
        if let Some(g) = gravity {
            self.config.gravity = g.clamp(200.0, 2200.0);
        }
        if let Some(b) = bounciness {
            self.config.bounciness = b.clamp(0.0, 0.90);
        }
        if let Some(v) = volume {
            self.config.volume = v.clamp(0.0, 1.0);
            self.foley = MicroFoleyPlayer::new(self.config.muted, self.config.volume);
        }
        let bounds = &self.bounds;
        for pet in &mut self.pets {
            pet.physics.config.gravity = self.config.gravity;
            pet.physics.config.bounciness = self.config.bounciness;
            if let Some(s) = scale {
                pet.profile.scale = s.clamp(0.5, 2.0);
                let dpi = window_dpi(pet.window.hwnd());
                let sp = Self::resolve_sprite_pack(&self.pack_cache, &pet.profile.pack_id);
                pet.resize_for_scale(self.config.logical_size, dpi, bounds, sp.as_deref());
            }
        }
        if scale.is_some() {
            self.sync_profiles_to_config();
        }
        self.save_config();
    }

    fn apply_preset(&mut self, preset: &str) {
        self.config.preset = preset.to_string();
        match preset {
            "deep_focus" => {
                self.config.gravity = 1150.0;
                self.config.bounciness = 0.12;
                self.config.muted = true;
                self.foley.set_muted(true);
            }
            "playground" => {
                self.config.gravity = 720.0;
                self.config.bounciness = 0.68;
                self.config.muted = false;
                self.foley.set_muted(false);
            }
            _ => {
                self.config.preset = "chill".to_string();
                self.config.gravity = 980.0;
                self.config.bounciness = 0.32;
            }
        }
        for pet in &mut self.pets {
            pet.physics.config.gravity = self.config.gravity;
            pet.physics.config.bounciness = self.config.bounciness;
        }
        self.save_config();
    }

    fn drop_test(&mut self) {
        let primary = self
            .bounds
            .monitors
            .iter()
            .find(|m| m.is_primary)
            .or_else(|| self.bounds.monitors.first());
        let drop_y = primary.map(|m| m.work_y as f32 + 80.0).unwrap_or(80.0);
        for (idx, pet) in self.pets.iter_mut().enumerate() {
            pet.physics.y = drop_y + (idx as f32 * 24.0);
            pet.physics.vy = 0.0;
            pet.physics.grounded = false;
            pet.physics.perched_on_window = false;
            pet.physics.last_floor_y = None;
            pet.last_pos_px = (pet.physics.x.round() as i32, pet.physics.y.round() as i32);
            let _ = pet.window.move_without_redraw(pet.last_pos_px.0, pet.last_pos_px.1);
        }
        self.set_timer_interval(16);
    }

    fn apply_placement_mode(&mut self, mode: &str) {
        let valid = match mode {
            "auto"
            | "bottom_floor"
            | "top_right"
            | "top_left"
            | "bottom_right"
            | "window_perch" => mode,
            _ => "auto",
        };
        self.config.placement_mode = valid.to_string();
        self.manual_drag_pause_until = None;
        self.auto_placement_pending = None;
        self.save_config();
        self.recall_all();
    }

    fn recall_all(&mut self) {
        let monitors = enumerate_monitors();
        self.bounds = WorldBounds::new(monitors);
        let primary = self
            .bounds
            .monitors
            .iter()
            .find(|m| m.is_primary)
            .or_else(|| self.bounds.monitors.first())
            .cloned();
        let base_perch = self.window_tracker.last_edge().map(|e| FloorSurface {
            left: e.left,
            right: e.right,
            top: e.top,
            active: true,
        });
        let sample_size = self
            .pets
            .first()
            .map(|p| p.canvas.width() as f32)
            .unwrap_or(160.0);
        let resolved_mode = if self.config.placement_mode == "auto" {
            if let Some(ref m) = primary {
                self.auto_placement_target = resolve_auto_placement_mode(
                    m.height as f32,
                    m.work_height as f32,
                    m.work_y as f32,
                    sample_size,
                    base_perch,
                )
                .to_string();
            }
            self.auto_placement_target.as_str()
        } else {
            self.config.placement_mode.as_str()
        };
        let shelf = primary.as_ref().and_then(|m| {
            compute_placement_shelf(
                resolved_mode,
                (
                    m.work_x as f32,
                    m.work_y as f32,
                    m.work_width as f32,
                    m.work_height as f32,
                ),
                sample_size,
                self.pets.len(),
                base_perch,
            )
        });
        for (idx, pet) in self.pets.iter_mut().enumerate() {
            let size = pet.canvas.width() as i32;
            let (x, y) = if let Some(sh) = shelf {
                let spacing = ((size as f32) * 0.85).max(110.0) as i32;
                let max_x = (sh.right as i32 - size).max(sh.left as i32);
                let tx = (sh.right as i32 - size - 8 - (idx as i32) * spacing)
                    .clamp(sh.left as i32, max_x);
                let ty = sh.top as i32 - size;
                (tx, ty)
            } else if let Some(ref m) = primary {
                let offset_x = (idx as i32) * 140;
                let tx = (m.work_x + m.work_width - size - 24 - offset_x).max(m.work_x);
                let ty = m.work_y + m.work_height - size;
                (tx, ty)
            } else {
                (100 + idx as i32 * 120, 100)
            };
            pet.physics.x = x as f32;
            pet.physics.y = y as f32;
            pet.physics.vx = 0.0;
            pet.physics.vy = 0.0;
            pet.physics.grounded = true;
            pet.physics.perched_on_window = false;
            pet.physics.coyote_remaining_ms = 0.0;
            pet.last_pos_px = (x, y);
            let _ = pet.window.move_without_redraw(x, y);
        }
        self.user_hidden = false;
        if !self.stealth_hidden {
            for pet in &mut self.pets {
                if !pet.window.is_visible() {
                    pet.window.set_visible(true);
                }
            }
        }
    }

    fn resolve_sprite_pack(
        pack_cache: &HashMap<String, Arc<SpriteSheetPack>>,
        pack_id: &str,
    ) -> Option<Arc<SpriteSheetPack>> {
        if let Some(pack) = pack_cache.get(pack_id) {
            return Some(Arc::clone(pack));
        }
        // Transparently map legacy procedural default ID to the official `noctis` `.petpack`.
        if pack_id == "cyber-neko-indigo" {
            return pack_cache.get("noctis").map(Arc::clone);
        }
        None
    }

    fn reload_packs(&mut self) {
        let data_dir = logging::resolve_data_dir();
        let (paths, list) = discover_pack_catalog(&data_dir);
        self.pack_paths = paths;
        self.installed_packs = list;
        self.evict_unused_packs();
    }

    fn ensure_pack_loaded(&mut self, pack_id: &str) -> Option<Arc<SpriteSheetPack>> {
        let effective_id = if self.pack_paths.contains_key(pack_id) {
            pack_id
        } else if pack_id == "cyber-neko-indigo" && self.pack_paths.contains_key("noctis") {
            "noctis"
        } else {
            return None;
        };
        if let Some(cached) = self.pack_cache.get(effective_id) {
            return Some(Arc::clone(cached));
        }
        let path = self.pack_paths.get(effective_id)?.clone();
        let loaded = load_sprite_pack_from_path(&path)?;
        let arc = Arc::new(loaded);
        self.pack_cache.insert(effective_id.to_string(), Arc::clone(&arc));
        Some(arc)
    }

    fn evict_unused_packs(&mut self) {
        let active_ids: std::collections::HashSet<String> = self
            .pets
            .iter()
            .map(|p| {
                if p.profile.pack_id == "cyber-neko-indigo" {
                    "noctis".to_string()
                } else {
                    p.profile.pack_id.clone()
                }
            })
            .collect();
        let before = self.pack_cache.len();
        self.pack_cache.retain(|id, _| active_ids.contains(id));
        let evicted = before.saturating_sub(self.pack_cache.len());
        if evicted > 0 {
            tracing::info!("Evicted {evicted} unused sprite pack(s) from RAM cache");
        }
    }

    fn spawn_pet(
        &mut self,
        name: Option<String>,
        accent_hex: Option<String>,
        pack_id: Option<String>,
    ) -> Result<(), String> {
        if self.pets.len() >= MAX_ACTIVE_PETS {
            return Err(format!("max {MAX_ACTIVE_PETS} active pets reached"));
        }
        self.next_pet_seq += 1;
        let seq = self.next_pet_seq;
        let resolved_pack_id = pack_id
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "noctis".to_string());
        let profile = PetProfile {
            id: format!("pet-{seq}"),
            name: name.unwrap_or_else(|| format!("Companion #{seq}")),
            pack_id: resolved_pack_id,
            accent_hex: accent_hex.unwrap_or_else(|| {
                const PALETTE: &[&str] = &["#6366F1", "#38BDF8", "#A78BFA", "#34D399", "#F472B6"];
                PALETTE[(seq as usize) % PALETTE.len()].to_string()
            }),
            scale: 0.9,
            personality: Personality::Playful,
            headphones: false,
            glasses: false,
        };
        let primary = self
            .bounds
            .monitors
            .iter()
            .find(|m| m.is_primary)
            .or_else(|| self.bounds.monitors.first());
        let dpi = primary.map(|m| m.dpi_x).unwrap_or(96);
        let logical_px =
            ((self.config.logical_size as f32) * profile.scale.clamp(0.5, 2.0)).round() as u32;
        let scaled_px = physical_canvas_size(logical_px.clamp(64, 512), dpi);
        let (sx, sy) = primary_corner_pos(
            &self.bounds.monitors,
            scaled_px,
            scaled_px,
            self.pets.len(),
        );
        let sprite_pack = self.ensure_pack_loaded(&profile.pack_id);
        let mut entity = PetEntity::spawn(
            profile,
            &self.config,
            sx,
            sy,
            dpi,
            seq.wrapping_mul(7919),
            self.host_hwnd,
            self.drop_tx.clone(),
            sprite_pack.as_deref(),
        )?;
        if !self.user_hidden && !self.stealth_hidden {
            entity.window.set_visible(true);
        }
        self.pets.push(entity);
        self.sync_profiles_to_config();
        self.save_config();
        Ok(())
    }

    fn despawn_pet(&mut self, pet_id: &str) -> Result<(), String> {
        if self.pets.len() <= 1 {
            return Err("cannot remove the last active pet".to_string());
        }
        let before = self.pets.len();
        self.pets.retain(|p| p.profile.id != pet_id);
        if self.pets.len() == before {
            return Err(format!("pet '{pet_id}' not found"));
        }
        self.evict_unused_packs();
        self.sync_profiles_to_config();
        self.save_config();
        Ok(())
    }

    fn update_pet_profile(&mut self, pet_id: &str, payload: &serde_json::Value) -> Result<(), String> {
        let mut pack_changed = false;
        if let Some(pack_id) = payload.get("pack_id").and_then(|v| v.as_str()) {
            let _ = self.ensure_pack_loaded(pack_id);
            pack_changed = true;
        }
        let bounds = &self.bounds;
        let pack_cache = &self.pack_cache;
        let Some(pet) = self.pets.iter_mut().find(|p| p.profile.id == pet_id) else {
            return Err(format!("pet '{pet_id}' not found"));
        };
        if let Some(pack_id) = payload.get("pack_id").and_then(|v| v.as_str()) {
            pet.profile.pack_id = pack_id.to_string();
        }
        if let Some(name) = payload.get("name").and_then(|v| v.as_str()) {
            if !name.trim().is_empty() {
                pet.profile.name = name.trim().to_string();
            }
        }
        if let Some(scale) = payload.get("scale").and_then(|v| v.as_f64()) {
            pet.profile.scale = (scale as f32).clamp(0.5, 2.0);
            let dpi = window_dpi(pet.window.hwnd());
            let sp = Self::resolve_sprite_pack(pack_cache, &pet.profile.pack_id);
            pet.resize_for_scale(self.config.logical_size, dpi, bounds, sp.as_deref());
        }
        if let Some(p_str) = payload.get("personality").and_then(|v| v.as_str()) {
            pet.profile.personality = match p_str {
                "shy" => Personality::Shy,
                "playful" => Personality::Playful,
                _ => Personality::Chill,
            };
        }
        if let Some(hp) = payload.get("headphones").and_then(|v| v.as_bool()) {
            pet.profile.headphones = hp;
        }
        if let Some(gl) = payload.get("glasses").and_then(|v| v.as_bool()) {
            pet.profile.glasses = gl;
        }
        if let Some(hex) = payload.get("accent_hex").and_then(|v| v.as_str()) {
            pet.profile.accent_hex = hex.to_string();
        }
        if pack_changed {
            self.evict_unused_packs();
        }
        self.sync_profiles_to_config();
        self.save_config();
        Ok(())
    }

    fn sync_ai_hotkey(&mut self) {
        let want = self.config.ai.enabled && self.config.ai.hotkey_enabled;
        if want && !self.ai_hotkey_active {
            if register_ai_hotkey(self.host_hwnd).is_ok() {
                self.ai_hotkey_active = true;
            }
        } else if !want && self.ai_hotkey_active {
            unregister_ai_hotkey(self.host_hwnd);
            self.ai_hotkey_active = false;
        }
    }

    fn sync_webhook_server(&mut self) {
        self.webhook_server = None;
        if !self.config.webhook.enabled {
            return;
        }
        let token = match read_secret(CRED_TARGET_WEBHOOK_TOKEN) {
            Some(t) => t,
            None => match generate_webhook_token() {
                Ok(t) => {
                    let _ = store_secret(CRED_TARGET_WEBHOOK_TOKEN, &t);
                    t
                }
                Err(e) => {
                    tracing::warn!("webhook disabled: {e}");
                    return;
                }
            },
        };
        let tx = self.webhook_tx.clone();
        let wake_raw = self.host_hwnd.0 as isize;
        let cb = Arc::new(move |action: WebhookAction| {
            let _ = tx.send(action);
            unsafe {
                let _ = PostMessageW(
                    HWND(wake_raw as *mut core::ffi::c_void),
                    WM_WEBHOOK_ACTION,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
        match LocalWebhookServer::start(self.config.webhook.port, token, cb) {
            Ok(srv) => {
                tracing::info!("Local Webhook listening on 127.0.0.1:{}", srv.port());
                self.webhook_server = Some(srv);
            }
            Err(e) => tracing::warn!("Failed to start Local Webhook: {e}"),
        }
    }

    fn trigger_pomodoro(&mut self, cmd: &str) {
        match cmd {
            "start" => {
                if self.pomodoro_remaining_secs <= 0.0 {
                    let mins = if self.pomodoro_is_break {
                        self.config.pomodoro.break_minutes
                    } else {
                        self.config.pomodoro.focus_minutes
                    };
                    self.pomodoro_remaining_secs = (mins.max(1) * 60) as f32;
                }
                self.pomodoro_running = true;
            }
            "pause" => {
                self.pomodoro_running = false;
            }
            "reset" => {
                self.pomodoro_running = false;
                self.pomodoro_is_break = false;
                self.pomodoro_remaining_secs = (self.config.pomodoro.focus_minutes.max(1) * 60) as f32;
            }
            _ => {}
        }
    }

    fn run_onboarding_welcome(&mut self) {
        self.drop_test();
        self.onboarding_waiting_landing = true;
        self.config.onboarding_completed = true;
        self.save_config();
    }

    fn trigger_celebrate(&mut self) {
        self.celebrate_remaining = 2.5;
        self.foley.play(FoleySound::Purr);
        for pet in &mut self.pets {
            if pet.physics.grounded {
                pet.physics.vy = -340.0;
                pet.physics.grounded = false;
            }
        }
        self.set_timer_interval(16);
    }

    fn dispatch_ai_from_text(&self, action: AiAction, input: String) {
        let cfg = self.config.ai.clone();
        let tx = self.notice_tx.clone();
        let wake_raw = self.host_hwnd.0 as isize;
        spawn_ai_action(cfg, action, input, move |res| {
            let notice = match res {
                Ok(text) => AsyncNotice::AiText(text),
                Err(err) => AsyncNotice::Toast(format!("AI: {err}")),
            };
            let _ = tx.send(notice);
            unsafe {
                let _ = PostMessageW(
                    HWND(wake_raw as *mut core::ffi::c_void),
                    WM_ASYNC_NOTICE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
    }

    fn show_pill_near_primary(&self, text: String, button: &str, action: PillActionKind) {
        if let (Some(pill), Some(pet)) = (self.pill.as_ref(), self.pets.first()) {
            let ax = pet.last_pos_px.0 + (pet.canvas.width() as i32) / 2;
            let ay = pet.last_pos_px.1;
            pill.show(ax, ay, text, button.to_string(), action);
        }
    }

    fn show_bubble(&mut self, pet_idx: usize, text: &str, duration_secs: f32, force: bool) {
        if self.user_hidden || self.stealth_hidden {
            return;
        }
        let cinema_ghost = self.pets.get(pet_idx).is_some_and(|p| p.last_state == PetState::CinemaGhost);
        if !self.config.should_show_speech_bubble(cinema_ghost) {
            return;
        }
        if !force
            && self
                .last_bubble_at
                .is_some_and(|t| t.elapsed().as_secs_f32() < 2.2)
        {
            return;
        }
        let Some(pet) = self.pets.get(pet_idx) else {
            return;
        };
        let cw = pet.canvas.width() as f32;
        let ch = pet.canvas.height() as i32;
        let ax = (pet.physics.x + cw * 0.5).round() as i32;
        let ay = pet.physics.y.round() as i32;
        if let Some(bubble) = self.speech_bubble.as_mut() {
            bubble.show(ax, ay, ch, text, duration_secs);
            self.last_bubble_at = Some(Instant::now());
            self.user_bubble_until =
                Some(Instant::now() + std::time::Duration::from_secs_f32(duration_secs.min(3.5)));
            self.bubble_pet_idx = pet_idx;
        }
    }

    fn show_lyric_bubble(&mut self, pet_idx: usize, text: &str, duration_secs: f32) {
        if self.user_hidden || self.stealth_hidden {
            return;
        }
        let cinema_ghost = self
            .pets
            .get(pet_idx)
            .is_some_and(|p| p.last_state == PetState::CinemaGhost);
        if !self.config.should_show_music_lyrics(cinema_ghost) {
            return;
        }
        if self
            .user_bubble_until
            .is_some_and(|until| Instant::now() < until)
        {
            return;
        }
        let Some(pet) = self.pets.get(pet_idx) else {
            return;
        };
        let cw = pet.canvas.width() as f32;
        let ch = pet.canvas.height() as i32;
        let ax = (pet.physics.x + cw * 0.5).round() as i32;
        let ay = pet.physics.y.round() as i32;
        if let Some(bubble) = self.speech_bubble.as_mut() {
            bubble.show(ax, ay, ch, text, duration_secs);
            self.bubble_pet_idx = pet_idx;
        }
    }

    fn hide_bubble(&self) {
        if let Some(bubble) = self.speech_bubble.as_ref() {
            bubble.hide();
        }
    }

    fn next_pack_for_pet(&self, pet_idx: usize) -> Option<(String, String)> {
        if self.installed_packs.is_empty() {
            return None;
        }
        let current_id = self
            .pets
            .get(pet_idx)
            .map(|p| p.profile.pack_id.as_str())
            .unwrap_or("");
        let pos = self
            .installed_packs
            .iter()
            .position(|p| p.id == current_id)
            .unwrap_or(0);
        let next = &self.installed_packs[(pos + 1) % self.installed_packs.len()];
        Some((next.id.clone(), next.name.clone()))
    }

    fn handle_quick_menu_action(&mut self, action: QuickMenuAction) {
        match action {
            QuickMenuAction::ToggleGhostMode => {
                self.config.ghost_mode = !self.config.ghost_mode;
                self.save_config();
                let msg = if self.config.ghost_mode {
                    "Ghost Mode aktif"
                } else {
                    "Ghost Mode nonaktif"
                };
                self.show_bubble(self.quick_menu_pet_idx, msg, 2.0, true);
            }
            QuickMenuAction::ToggleFollowCursor => {
                self.config.follow_cursor = !self.config.follow_cursor;
                self.save_config();
                let msg = if self.config.follow_cursor {
                    "Ikut kursor aktif~"
                } else {
                    "Jalan bebas lagi~"
                };
                self.show_bubble(self.quick_menu_pet_idx, msg, 2.0, true);
            }
            QuickMenuAction::TogglePomodoro => {
                let cmd = if self.pomodoro_running { "pause" } else { "start" };
                self.trigger_pomodoro(cmd);
            }
            QuickMenuAction::SwitchCharacter => {
                let idx = self.quick_menu_pet_idx.min(self.pets.len().saturating_sub(1));
                if let Some((next_id, next_name)) = self.next_pack_for_pet(idx) {
                    if let Some(pet) = self.pets.get(idx) {
                        let pid = pet.profile.id.clone();
                        let _ = self.update_pet_profile(
                            &pid,
                            &serde_json::json!({ "pack_id": next_id, "name": next_name }),
                        );
                        self.celebrate_remaining = 1.2;
                        self.show_bubble(idx, &format!("Halo, aku {next_name}!"), 2.2, true);
                    }
                }
            }
            QuickMenuAction::OpenStudio => self.open_settings_studio(),
            QuickMenuAction::ToggleHide => self.toggle_visible(),
        }
        self.set_timer_interval(33);
    }

    fn process_webhook_queue(&mut self) {
        while let Ok(action) = self.webhook_rx.try_recv() {
            match action {
                WebhookAction::Celebrate => {
                    self.trigger_celebrate();
                    self.show_bubble(0, "Build passed! 🎉", 3.0, true);
                }
                WebhookAction::Alert => {
                    self.foley.play(FoleySound::ShockBlip);
                    self.show_bubble(0, "Webhook Alert!", 3.0, true);
                    self.show_pill_near_primary(
                        "Webhook Alert diterima!".to_string(),
                        "OK",
                        PillActionKind::Dismiss,
                    );
                }
                WebhookAction::PomodoroStart => {
                    self.trigger_pomodoro("start");
                    self.show_bubble(0, "Pomodoro dimulai!", 2.4, true);
                }
                WebhookAction::PomodoroPause => {
                    self.trigger_pomodoro("pause");
                    self.show_bubble(0, "Pomodoro jeda", 2.0, true);
                }
                WebhookAction::PomodoroReset => self.trigger_pomodoro("reset"),
                WebhookAction::DropTest => self.drop_test(),
            }
        }
    }

    fn process_notice_queue(&mut self) {
        while let Ok(notice) = self.notice_rx.try_recv() {
            match notice {
                AsyncNotice::AiText(text) => {
                    self.active_job = None;
                    self.show_pill_near_primary(text, "Copy", PillActionKind::CopyAndClose);
                }
                AsyncNotice::OcrText { image_path, text } => {
                    self.active_job = None;
                    self.celebrate_remaining = 1.6;
                    self.foley.play(FoleySound::Purr);
                    if text.is_empty() {
                        self.show_pill_near_primary(
                            "OCR selesai: tidak ada teks terdeteksi".to_string(),
                            "OK",
                            PillActionKind::Dismiss,
                        );
                    } else {
                        let _ = write_clipboard_text(&text);
                        self.last_ocr_result = Some((image_path, text));
                        self.show_pill_near_primary(
                            "Text Copied • Klik untuk simpan TXT".to_string(),
                            "Save TXT",
                            PillActionKind::SaveOcrTxt,
                        );
                    }
                }
                AsyncNotice::OrganizeDone { manifest, count } => {
                    self.active_job = None;
                    self.celebrate_remaining = 2.0;
                    self.foley.play(FoleySound::Purr);
                    self.last_organize_manifest = Some(manifest);
                    self.show_pill_near_primary(
                        format!("{count} file dirapikan • Aman & bisa dibatalkan"),
                        "Undo",
                        PillActionKind::UndoOrganize,
                    );
                }
                AsyncNotice::JobToast(msg) => {
                    self.active_job = None;
                    self.celebrate_remaining = 1.8;
                    self.foley.play(FoleySound::Purr);
                    self.show_pill_near_primary(msg, "OK", PillActionKind::Dismiss);
                }
                AsyncNotice::Toast(msg) => {
                    self.show_pill_near_primary(msg, "OK", PillActionKind::Dismiss);
                }
            }
        }
    }

    fn handle_arc_action(&mut self, action: ArcAction) {
        match action {
            ArcAction::OpenMakeFit => {
                if let (Some(arc), Some(ctx)) = (self.arc_menu.as_mut(), self.pending_drop.as_ref()) {
                    arc.show_submenu(ctx.category, true, self.config.ai.enabled);
                }
                return;
            }
            ArcAction::BackToRoot => {
                if let (Some(arc), Some(ctx)) = (self.arc_menu.as_mut(), self.pending_drop.as_ref()) {
                    arc.show_submenu(ctx.category, false, self.config.ai.enabled);
                }
                return;
            }
            ArcAction::Close => {
                if let Some(arc) = self.arc_menu.as_mut() {
                    arc.hide();
                }
                self.pending_drop = None;
                if self.active_job.is_none() {
                    self.held_item = None;
                    self.held_thumb = None;
                }
                return;
            }
            _ => {}
        }

        if let Some(arc) = self.arc_menu.as_mut() {
            arc.hide();
        }
        let Some(ctx) = self.pending_drop.take() else {
            return;
        };

        let tx = self.notice_tx.clone();
        let wake_raw = self.host_hwnd.0 as isize;
        let post_notice = move |n: AsyncNotice| {
            let _ = tx.send(n);
            unsafe {
                let _ = PostMessageW(
                    HWND(wake_raw as *mut core::ffi::c_void),
                    WM_ASYNC_NOTICE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        };

        match action {
            ArcAction::FitDiscord10 | ArcAction::FitDiscord20 | ArcAction::FitEmail2 | ArcAction::FitWebp => {
                let preset = match action {
                    ArcAction::FitDiscord10 => FitPreset::Discord10Mb,
                    ArcAction::FitDiscord20 => FitPreset::Discord20Mb,
                    ArcAction::FitEmail2 => FitPreset::Email2Mb,
                    _ => FitPreset::WebPOptimized,
                };
                if let Some(first) = ctx.files.first().cloned() {
                    let is_video = ctx.category == DropCategory::Video;
                    let cli = self.config.converter.tier2_cli_path.as_ref().map(PathBuf::from);
                    self.active_job = Some(ActiveJobKind::Compressing);
                    self.held_item = Some(if is_video { HeldItemKind::Video } else { HeldItemKind::Image });
                    self.show_pill_near_primary(
                        format!("Preparing {}…", preset.label()),
                        "...",
                        PillActionKind::ProgressRing(42),
                    );
                    self.set_timer_interval(22);
                    spawn_make_fit_job(first, is_video, preset, cli, move |res| {
                        let msg = match res {
                            Ok(r) => format!(
                                "Saved • {:.1} MB → {:.1} MB",
                                r.before_bytes as f64 / 1_048_576.0,
                                r.after_bytes as f64 / 1_048_576.0
                            ),
                            Err(e) => format!("Make Fit: {e}"),
                        };
                        post_notice(AsyncNotice::JobToast(msg));
                    });
                }
            }
            ArcAction::ReadOcr => {
                if let Some(first) = ctx.files.first().cloned() {
                    self.active_job = Some(ActiveJobKind::ScanningOcr);
                    self.held_item = Some(HeldItemKind::Document);
                    self.show_pill_near_primary(
                        "Scanning text (Offline OCR)…".to_string(),
                        "...",
                        PillActionKind::ProgressRing(55),
                    );
                    self.set_timer_interval(33);
                    let img_clone = first.clone();
                    spawn_ocr_job(first, move |res| match res {
                        Ok(text) => post_notice(AsyncNotice::OcrText { image_path: img_clone, text }),
                        Err(e) => post_notice(AsyncNotice::JobToast(format!("OCR: {e}"))),
                    });
                }
            }
            ArcAction::OrganizeFolder => {
                if let Some(folder) = ctx.files.first() {
                    match plan_folder_organization(folder) {
                        Ok(plan) => {
                            let files = plan.moves.len();
                            let dirs = plan.folder_count;
                            self.pending_folder_plan = Some(plan);
                            self.held_item = Some(HeldItemKind::Folder);
                            self.show_pill_near_primary(
                                format!("{files} files → {dirs} folders • duplicates safe • Undoable"),
                                "Organize",
                                PillActionKind::ConfirmOrganize,
                            );
                        }
                        Err(e) => {
                            self.show_pill_near_primary(
                                format!("Folder error: {e}"),
                                "OK",
                                PillActionKind::Dismiss,
                            );
                        }
                    }
                }
            }
            ArcAction::QuickZip => {
                self.active_job = Some(ActiveJobKind::Zipping);
                self.held_item = Some(HeldItemKind::Folder);
                self.show_pill_near_primary(
                    "Zipping archive…".to_string(),
                    "...",
                    PillActionKind::ProgressRing(60),
                );
                self.set_timer_interval(22);
                spawn_zip_job(ctx.files, move |res| {
                    let msg = match res {
                        Ok(path) => format!(
                            "ZIP dibuat: {}",
                            path.file_name()
                                .map(|s| s.to_string_lossy().into_owned())
                                .unwrap_or_default()
                        ),
                        Err(e) => format!("ZIP gagal: {e}"),
                    };
                    post_notice(AsyncNotice::JobToast(msg));
                });
            }
            ArcAction::KeepInPocket => {
                for p in ctx.files.iter().take(5) {
                    let label = p
                        .file_name()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "Item".to_string());
                    let id = format!(
                        "pk-{}",
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_millis()
                    );
                    let kind = match DropCategory::classify(std::slice::from_ref(p)) {
                        DropCategory::Image => "image",
                        DropCategory::Video => "video",
                        DropCategory::Folder => "folder",
                        DropCategory::Document => "doc",
                    }
                    .to_string();
                    self.config.pocket.push(PocketItem {
                        id,
                        label,
                        path: p.display().to_string(),
                        kind,
                    });
                }
                self.save_config();
                self.show_pill_near_primary(
                    "Disimpan di Noctis's Pocket".to_string(),
                    "OK",
                    PillActionKind::Dismiss,
                );
            }
            ArcAction::AiExplain => {
                // Only dropped text is sent. Falling back to the clipboard
                // here would exfiltrate whatever the user last copied
                // (possibly a password) when they dropped a *file*.
                let input = ctx.text.clone().unwrap_or_else(|| {
                        ctx.files
                            .iter()
                            .map(|p| p.display().to_string())
                            .collect::<Vec<_>>()
                            .join("\n")
                    });
                self.dispatch_ai_from_text(AiAction::Explain, input);
            }
            ArcAction::Recycle5s => {
                let id = self.recycle_queue.stage(ctx.files, Instant::now());
                self.last_pill_sec = 5;
                let count = self.recycle_queue.latest().map(|p| p.paths.len()).unwrap_or(1);
                self.show_pill_near_primary(
                    format!("{count} file → Recycle Bin dalam 5 dtk…"),
                    "Undo",
                    PillActionKind::UndoRecycle(id),
                );
                self.set_timer_interval(100);
            }
            ArcAction::OpenMakeFit | ArcAction::BackToRoot | ArcAction::Close => {}
        }
    }

    fn open_settings_studio(&self) {
        if let Ok(exe_path) = std::env::current_exe() {
            if let Some(dir) = exe_path.parent() {
                let settings_exe = dir.join("pet-settings.exe");
                if settings_exe.exists() {
                    if let Err(err) = Command::new(&settings_exe).spawn() {
                        tracing::warn!("Failed to spawn pet-settings.exe: {err}");
                    }
                    return;
                }
                tracing::warn!("pet-settings.exe not found next to daemon: {:?}", settings_exe);
            }
        }
    }

    fn process_ipc_queue(&mut self) {
        while let Ok(cmd) = self.ipc_rx.try_recv() {
            let reply = self.handle_ipc_message(cmd.env);
            let _ = cmd.reply_tx.send(reply);
        }
    }

    fn handle_ipc_message(&mut self, env: IpcEnvelope) -> IpcEnvelope {
        match env.msg_type.as_str() {
            "ping" => IpcEnvelope::ok("pong", serde_json::json!({ "ok": true })),
            "state.get" => self.telemetry_envelope(),
            "physics.update" => {
                let g = env.payload.get("gravity").and_then(|v| v.as_f64()).map(|v| v as f32);
                let b = env.payload.get("bounciness").and_then(|v| v.as_f64()).map(|v| v as f32);
                let s = env.payload.get("scale").and_then(|v| v.as_f64()).map(|v| v as f32);
                let v = env.payload.get("volume").and_then(|v| v.as_f64()).map(|v| v as f32);
                self.apply_physics_config(g, b, s, v);
                self.telemetry_envelope()
            }
            "preset.apply" => {
                let preset = env.payload.get("preset").and_then(|v| v.as_str()).unwrap_or("chill");
                self.apply_preset(preset);
                self.telemetry_envelope()
            }
            "action.drop_test" => {
                self.drop_test();
                self.telemetry_envelope()
            }
            "action.recall_all" => {
                self.recall_all();
                self.telemetry_envelope()
            }
            "toggles.set" => {
                if let Some(ex) = env.payload.get("exclude_from_capture").and_then(|v| v.as_bool()) {
                    self.set_screen_share_privacy(ex);
                }
                if let Some(m) = env.payload.get("muted").and_then(|v| v.as_bool()) {
                    self.set_muted(m);
                }
                if let Some(vd) = env.payload.get("follow_virtual_desktop").and_then(|v| v.as_bool()) {
                    self.config.follow_virtual_desktop = vd;
                    self.save_config();
                }
                if let Some(sb) = env.payload.get("show_speech_bubbles").and_then(|v| v.as_bool()) {
                    self.config.show_speech_bubbles = sb;
                    if !sb {
                        self.hide_bubble();
                    }
                    self.save_config();
                }
                if let Some(ml) = env.payload.get("show_music_lyrics").and_then(|v| v.as_bool()) {
                    self.config.show_music_lyrics = ml;
                    if !ml {
                        self.last_lyric_text.clear();
                        self.last_lyric_track_key.clear();
                    }
                    self.save_config();
                }
                if let Some(gm) = env.payload.get("ghost_mode").and_then(|v| v.as_bool()) {
                    self.config.ghost_mode = gm;
                    self.save_config();
                }
                if let Some(fc) = env.payload.get("follow_cursor").and_then(|v| v.as_bool()) {
                    self.config.follow_cursor = fc;
                    self.save_config();
                }
                if let Some(pm) = env.payload.get("placement_mode").and_then(|v| v.as_str()) {
                    self.apply_placement_mode(pm);
                }
                if let Some(cd) = env.payload.get("cursor_dodge").and_then(|v| v.as_bool()) {
                    self.config.cursor_dodge = cd;
                    self.save_config();
                }
                if let Some(rs) = env.payload.get("run_at_startup").and_then(|v| v.as_bool()) {
                    match set_run_at_startup(rs) {
                        Ok(()) => {
                            self.config.run_at_startup = is_run_at_startup_enabled();
                            self.save_config();
                        }
                        Err(e) => return IpcEnvelope::err(e),
                    }
                }
                self.telemetry_envelope()
            }
            "registry.list" => {
                let url = self.config.registry_url.clone();
                let packs = match fetch_registry_https(&url) {
                    Ok(reg) => reg.packs,
                    Err(_) => {
                        let example = include_str!("../../../registry.example.json");
                        serde_json::from_str::<PackRegistry>(example)
                            .map(|r| r.packs)
                            .unwrap_or_default()
                    }
                };
                let mut val = serde_json::to_value(self.build_telemetry()).unwrap_or_default();
                val["registry_packs"] = serde_json::to_value(packs).unwrap_or_default();
                IpcEnvelope::ok("state", val)
            }
            "registry.install" => {
                let Ok(entry) = serde_json::from_value::<RegistryEntry>(env.payload.clone()) else {
                    return IpcEnvelope::err("invalid registry entry payload");
                };
                let packs_dir = logging::resolve_data_dir().join("packs");
                let tx = self.notice_tx.clone();
                let wake_raw = self.host_hwnd.0 as isize;
                std::thread::Builder::new()
                    .name("pet-registry-dl".to_string())
                    .spawn(move || {
                        let msg = match download_and_install_pack(&entry, &packs_dir) {
                            Ok(path) => format!("Pack terpasang: {}", path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()),
                            Err(e) => format!("Install gagal: {e}"),
                        };
                        let _ = tx.send(AsyncNotice::Toast(msg));
                        unsafe {
                            let _ = PostMessageW(
                                HWND(wake_raw as *mut core::ffi::c_void),
                                WM_ASYNC_NOTICE,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    })
                    .ok();
                self.telemetry_envelope()
            }
            "demo.onboarding" => {
                self.run_onboarding_welcome();
                self.telemetry_envelope()
            }
            "zones.update" => {
                if let Some(raw_zones) = env.payload.get("no_fly_zones") {
                    if let Ok(mut zones) = serde_json::from_value::<Vec<NoFlyZone>>(raw_zones.clone()) {
                        zones.truncate(64);
                        self.config.no_fly_zones = zones;
                        self.save_config();
                    }
                }
                self.telemetry_envelope()
            }
            "dock.select" => {
                let proc_name = env
                    .payload
                    .get("process_name")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                let hwnd = env.payload.get("hwnd").and_then(|v| v.as_i64()).unwrap_or(0) as isize;
                match proc_name {
                    Some(name) if !name.is_empty() => {
                        self.dock_tracker.set_custom_target(hwnd, name.clone());
                        self.config.target_dock_process = Some(name);
                    }
                    _ => {
                        self.dock_tracker.set_auto();
                        self.config.target_dock_process = None;
                    }
                }
                self.save_config();
                self.telemetry_envelope()
            }
            "pet.spawn" => {
                let name = env.payload.get("name").and_then(|v| v.as_str()).map(|s| s.to_string());
                let accent = env.payload.get("accent_hex").and_then(|v| v.as_str()).map(|s| s.to_string());
                let pack_id = env.payload.get("pack_id").and_then(|v| v.as_str()).map(|s| s.to_string());
                match self.spawn_pet(name, accent, pack_id) {
                    Ok(()) => self.telemetry_envelope(),
                    Err(e) => IpcEnvelope::err(e),
                }
            }
            "pet.despawn" => {
                let id = env.payload.get("id").and_then(|v| v.as_str()).unwrap_or("");
                match self.despawn_pet(id) {
                    Ok(()) => self.telemetry_envelope(),
                    Err(e) => IpcEnvelope::err(e),
                }
            }
            "pet.update" => {
                let id = env.payload.get("id").and_then(|v| v.as_str()).unwrap_or("");
                match self.update_pet_profile(id, &env.payload) {
                    Ok(()) => self.telemetry_envelope(),
                    Err(e) => IpcEnvelope::err(e),
                }
            }
            "pomodoro.control" => {
                let cmd = env.payload.get("cmd").and_then(|v| v.as_str()).unwrap_or("");
                self.trigger_pomodoro(cmd);
                if let Some(fm) = env.payload.get("focus_minutes").and_then(|v| v.as_u64()) {
                    self.config.pomodoro.focus_minutes = u32::try_from(fm).unwrap_or(120).clamp(1, 120);
                    if !self.pomodoro_running && !self.pomodoro_is_break {
                        self.pomodoro_remaining_secs = (self.config.pomodoro.focus_minutes * 60) as f32;
                    }
                    self.save_config();
                }
                if let Some(bm) = env.payload.get("break_minutes").and_then(|v| v.as_u64()) {
                    self.config.pomodoro.break_minutes = u32::try_from(bm).unwrap_or(60).clamp(1, 60);
                    self.save_config();
                }
                self.telemetry_envelope()
            }
            "wellness.update" => {
                if let Some(en) = env.payload.get("enabled").and_then(|v| v.as_bool()) {
                    self.config.wellness.enabled = en;
                    if !en {
                        self.wellness_nudge_active = false;
                    }
                }
                if let Some(mins) = env.payload.get("interval_minutes").and_then(|v| v.as_u64()) {
                    self.config.wellness.interval_minutes = u32::try_from(mins).unwrap_or(240).clamp(15, 240);
                }
                self.save_config();
                self.telemetry_envelope()
            }
            "converter.update" => {
                if let Some(fmt) = env.payload.get("default_format").and_then(|v| v.as_str()) {
                    self.config.converter.default_format = fmt.to_ascii_lowercase();
                }
                if let Some(mw) = env.payload.get("max_width").and_then(|v| v.as_u64()) {
                    self.config.converter.max_width = u32::try_from(mw).unwrap_or(16_384).min(16_384);
                }
                if let Some(se) = env.payload.get("strip_exif").and_then(|v| v.as_bool()) {
                    self.config.converter.strip_exif = se;
                }
                if let Some(t2) = env.payload.get("tier2_enabled").and_then(|v| v.as_bool()) {
                    self.config.converter.tier2_enabled = t2;
                }
                if let Some(cli) = env.payload.get("tier2_cli_path") {
                    self.config.converter.tier2_cli_path = cli
                        .as_str()
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty());
                }
                self.save_config();
                self.telemetry_envelope()
            }
            "ai.update" => {
                if let Some(en) = env.payload.get("enabled").and_then(|v| v.as_bool()) {
                    self.config.ai.enabled = en;
                }
                if let Some(p) = env.payload.get("provider").and_then(|v| v.as_str()) {
                    self.config.ai.provider = p.to_string();
                }
                if let Some(ep) = env.payload.get("endpoint_url").and_then(|v| v.as_str()) {
                    self.config.ai.endpoint_url = ep.trim().to_string();
                }
                if let Some(m) = env.payload.get("model").and_then(|v| v.as_str()) {
                    self.config.ai.model = m.trim().to_string();
                }
                if let Some(hk) = env.payload.get("hotkey_enabled").and_then(|v| v.as_bool()) {
                    self.config.ai.hotkey_enabled = hk;
                }
                self.sync_ai_hotkey();
                self.save_config();
                self.telemetry_envelope()
            }
            "ai.set_key" => {
                let key = env.payload.get("api_key").and_then(|v| v.as_str()).unwrap_or("");
                match store_secret(CRED_TARGET_AI_KEY, key) {
                    Ok(()) => self.telemetry_envelope(),
                    Err(e) => IpcEnvelope::err(e),
                }
            }
            "ai.clear_key" => {
                let _ = delete_secret(CRED_TARGET_AI_KEY);
                self.telemetry_envelope()
            }
            "webhook.update" => {
                if let Some(en) = env.payload.get("enabled").and_then(|v| v.as_bool()) {
                    self.config.webhook.enabled = en;
                }
                if let Some(port) = env.payload.get("port").and_then(|v| v.as_u64()) {
                    self.config.webhook.port = u16::try_from(port).unwrap_or(38471).max(1024);
                }
                self.sync_webhook_server();
                self.save_config();
                self.telemetry_envelope()
            }
            "webhook.rotate_token" => {
                let token = match generate_webhook_token() {
                    Ok(t) => t,
                    Err(e) => return IpcEnvelope::err(e),
                };
                if let Err(e) = store_secret(CRED_TARGET_WEBHOOK_TOKEN, &token) {
                    return IpcEnvelope::err(e);
                }
                if self.config.webhook.enabled {
                    self.sync_webhook_server();
                }
                let mut val = serde_json::to_value(self.build_telemetry()).unwrap_or_default();
                val["new_token"] = serde_json::Value::String(token);
                IpcEnvelope::ok("state", val)
            }
            "pocket.remove" => {
                let id = env.payload.get("id").and_then(|v| v.as_str()).unwrap_or("");
                self.config.pocket.retain(|p| p.id != id);
                self.save_config();
                self.telemetry_envelope()
            }
            "demo.preview_v095" => {
                let mode = env.payload.get("mode").and_then(|v| v.as_str()).unwrap_or("arc");
                match mode {
                    "arc" => {
                        self.trigger_pomodoro("start");
                        self.pomodoro_remaining_secs = (self.config.pomodoro.focus_minutes.max(1) * 60) as f32 * 0.58;
                        self.held_item = Some(HeldItemKind::Image);
                        if let Some(pet) = self.pets.first() {
                            let ax = pet.last_pos_px.0 + (pet.canvas.width() as i32) / 2;
                            let ay = pet.last_pos_px.1;
                            self.pending_drop = Some(PendingDropContext {
                                files: vec![PathBuf::from(r"C:\sample\photo.png")],
                                text: None,
                                category: DropCategory::Image,
                            });
                            if let Some(arc) = self.arc_menu.as_mut() {
                                arc.show(ax, ay, DropCategory::Image, self.config.ai.enabled);
                            }
                            if let Some(pill) = self.pill.as_ref() {
                                pill.show(
                                    ax,
                                    (ay - 256).max(16),
                                    "Noctis siap! Coba Make Fit atau seret file ke aku.".to_string(),
                                    "OK".to_string(),
                                    PillActionKind::Dismiss,
                                );
                            }
                        }
                    }
                    "compress" => {
                        self.active_job = Some(ActiveJobKind::Compressing);
                        self.held_item = Some(HeldItemKind::Image);
                    }
                    "scan" => {
                        self.active_job = Some(ActiveJobKind::ScanningOcr);
                        self.held_item = Some(HeldItemKind::Document);
                    }
                    "zip" => {
                        self.active_job = Some(ActiveJobKind::Zipping);
                        self.held_item = Some(HeldItemKind::Folder);
                    }
                    "organize" => {
                        self.active_job = Some(ActiveJobKind::Organizing);
                        self.held_item = Some(HeldItemKind::Folder);
                    }
                    _ => {
                        self.active_job = None;
                        self.held_item = None;
                        if let Some(arc) = self.arc_menu.as_mut() {
                            arc.hide();
                        }
                    }
                }
                self.set_timer_interval(22);
                self.telemetry_envelope()
            }
            "rules.update" => {
                if let Some(raw_rules) = env.payload.get("rules") {
                    if let Ok(mut rules) = serde_json::from_value::<Vec<RuleEntry>>(raw_rules.clone()) {
                        rules.truncate(64);
                        self.config.rules = rules;
                        self.save_config();
                    }
                }
                self.telemetry_envelope()
            }
            "pack.import" => {
                let path_str = env.payload.get("path").and_then(|v| v.as_str()).unwrap_or("");
                let src = Path::new(path_str);
                if src.is_dir() {
                    let out_dir = logging::resolve_data_dir().join("packs");
                    let _ = fs::create_dir_all(&out_dir);
                    let id = src
                        .file_name()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "shimeji-import".to_string());
                    let out_file = out_dir.join(format!("{id}.petpack"));
                    match import_shimeji_dir(src, &out_file, &id) {
                        Ok(manifest) => {
                            self.config.active_pack_path = Some(out_file.to_string_lossy().into_owned());
                            self.save_config();
                            self.reload_packs();
                            IpcEnvelope::ok("pack.imported", serde_json::json!({ "id": manifest.pack.id, "path": out_file.to_string_lossy() }))
                        }
                        Err(e) => IpcEnvelope::err(e.to_string()),
                    }
                } else if src
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case("zip"))
                {
                    let out_dir = logging::resolve_data_dir().join("packs");
                    let _ = fs::create_dir_all(&out_dir);
                    let id = src
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "shimeji-zip".to_string());
                    let out_file = out_dir.join(format!("{id}.petpack"));
                    match import_shimeji_zip(src, &out_file, &id) {
                        Ok(manifest) => {
                            self.config.active_pack_path = Some(out_file.to_string_lossy().into_owned());
                            self.save_config();
                            self.reload_packs();
                            IpcEnvelope::ok("pack.imported", serde_json::json!({ "id": manifest.pack.id, "path": out_file.to_string_lossy() }))
                        }
                        Err(e) => IpcEnvelope::err(e.to_string()),
                    }
                } else {
                    match load_petpack_or_fallback(src) {
                        PackLoadOutcome::Loaded(pack) => {
                            let out_dir = logging::resolve_data_dir().join("packs");
                            let _ = fs::create_dir_all(&out_dir);
                            let raw_id = pack.manifest.pack.id.as_str();
                            let safe_id: String = raw_id
                                .chars()
                                .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                                .collect();
                            let safe_id = if safe_id.is_empty() {
                                "imported-pack".to_string()
                            } else {
                                safe_id
                            };
                            let out_file = out_dir.join(format!("{safe_id}.petpack"));
                            let same_file = fs::canonicalize(src).ok().is_some()
                                && fs::canonicalize(src).ok() == fs::canonicalize(&out_file).ok();
                            if !same_file {
                                if let Err(e) = fs::copy(src, &out_file) {
                                    return IpcEnvelope::err(format!("failed to install pack: {e}"));
                                }
                            }
                            self.config.active_pack_path =
                                Some(out_file.to_string_lossy().into_owned());
                            self.save_config();
                            self.reload_packs();
                            IpcEnvelope::ok(
                                "pack.imported",
                                serde_json::json!({
                                    "id": pack.manifest.pack.id,
                                    "path": out_file.to_string_lossy()
                                }),
                            )
                        }
                        PackLoadOutcome::FallbackDefault { reason } => IpcEnvelope::err(reason),
                    }
                }
            }
            other => IpcEnvelope::err(format!("unknown IPC message type: {other}")),
        }
    }

    fn set_timer_interval(&mut self, interval_ms: u32) {
        let clamped = interval_ms.clamp(16, 1000);
        if self.timer_interval_ms != clamped {
            self.timer_interval_ms = clamped;
            unsafe {
                let _ = SetTimer(self.host_hwnd, TIMER_TICK_ID, clamped, None);
            }
        }
    }

    fn handle_display_change(&mut self) {
        let monitors = enumerate_monitors();
        self.bounds = WorldBounds::new(monitors);
        for pet in &mut self.pets {
            let size = pet.canvas.width() as f32;
            pet.physics.pull_into_bounds(&self.bounds, size);
            let (nx, ny) = (pet.physics.x.round() as i32, pet.physics.y.round() as i32);
            pet.last_pos_px = (nx, ny);
            let _ = pet.window.move_without_redraw(nx, ny);
        }
        WIN_EVENT_DIRTY.store(true, Ordering::Relaxed);
    }

    fn tick(&mut self) {
        let now = Instant::now();
        let raw_dt = now.duration_since(self.last_tick).as_secs_f32();
        self.last_tick = now;

        let fullscreen_active = is_fullscreen_app_active();
        if self.user_hidden && !fullscreen_active {
            return;
        }

        if WIN_EVENT_DIRTY.swap(false, Ordering::Relaxed) {
            self.window_tracker
                .refresh(self.host_hwnd, &self.bounds.monitors);
            if self.config.follow_virtual_desktop {
                let fg = unsafe { GetForegroundWindow() };
                for pet in &self.pets {
                    self.virtual_desktop.follow_foreground(pet.window.hwnd(), fg);
                }
            }
        }

        let audio = self.audio_monitor.snapshot();
        let power = query_power_status();
        let app_kind = classify_foreground_app(self.host_hwnd);
        let idle_secs = user_idle_seconds();
        let reduced_motion = is_reduced_motion_enabled();
        let cursor_screen = cursor_screen_pos();
        let left_btn_down = unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0 };

        // Update delayed 5-second Recycle Bin staging queue.
        let expired_recycles = self.recycle_queue.take_expired(now);
        for item in expired_recycles {
            let paths = item.paths;
            let tx = self.notice_tx.clone();
            let wake_raw = self.host_hwnd.0 as isize;
            std::thread::Builder::new()
                .name("pet-recycle-exec".to_string())
                .spawn(move || {
                    let msg = match move_to_recycle_bin(&paths) {
                        Ok(0) => None,
                        Ok(n) => Some(format!("{n} file dipindah ke Recycle Bin")),
                        Err(e) => Some(format!("Recycle gagal: {e}")),
                    };
                    if let Some(m) = msg {
                        let _ = tx.send(AsyncNotice::Toast(m));
                        unsafe {
                            let _ = PostMessageW(
                                HWND(wake_raw as *mut core::ffi::c_void),
                                WM_ASYNC_NOTICE,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    }
                })
                .ok();
        }
        if let Some(pending) = self.recycle_queue.latest() {
            let secs = pending.remaining_secs(now).ceil() as i32;
            if secs != self.last_pill_sec {
                self.last_pill_sec = secs;
                let id = pending.id;
                let count = pending.paths.len();
                self.show_pill_near_primary(
                    format!("{count} file → Recycle Bin dalam {secs} dtk…"),
                    "Undo",
                    PillActionKind::UndoRecycle(id),
                );
            }
        } else if self.last_pill_sec > 0 {
            self.last_pill_sec = 0;
            if let Some(pill) = self.pill.as_ref() {
                pill.hide();
            }
        }

        // Update Visual Pomodoro timer.
        if self.pomodoro_running {
            self.pomodoro_remaining_secs -= raw_dt.clamp(0.0, 1.0);
            if self.pomodoro_remaining_secs <= 0.0 {
                self.pomodoro_is_break = !self.pomodoro_is_break;
                let mins = if self.pomodoro_is_break {
                    self.config.pomodoro.break_minutes
                } else {
                    self.config.pomodoro.focus_minutes
                };
                self.pomodoro_remaining_secs = (mins.max(1) * 60) as f32;
                self.trigger_celebrate();
                let label = if self.pomodoro_is_break {
                    "Fokus selesai! Waktunya istirahat."
                } else {
                    "Istirahat selesai! Kembali fokus."
                };
                self.show_pill_near_primary(label.to_string(), "OK", PillActionKind::Dismiss);
            }
        }
        let pomodoro_progress = if self.pomodoro_running || self.pomodoro_remaining_secs > 0.0 {
            let total = (if self.pomodoro_is_break {
                self.config.pomodoro.break_minutes
            } else {
                self.config.pomodoro.focus_minutes
            }
            .max(1)
                * 60) as f32;
            if self.pomodoro_running || self.pomodoro_remaining_secs < total {
                Some(1.0 - (self.pomodoro_remaining_secs / total).clamp(0.0, 1.0))
            } else {
                None
            }
        } else {
            None
        };

        // Flow-Aware Wellness Nudge (>= interval_minutes continuous activity).
        if idle_secs >= 180.0 {
            self.active_streak_secs = 0.0;
            self.wellness_nudge_active = false;
        } else {
            self.active_streak_secs += raw_dt.clamp(0.0, 1.0);
            let threshold = (self.config.wellness.interval_minutes.max(15) * 60) as f32;
            self.wellness_nudge_active = self.config.wellness.enabled && self.active_streak_secs >= threshold;
        }
        if self.celebrate_remaining > 0.0 {
            self.celebrate_remaining = (self.celebrate_remaining - raw_dt.clamp(0.0, 0.1)).max(0.0);
        }
        if self.onboarding_waiting_landing
            && self.pets.first().is_some_and(|p| p.physics.grounded)
        {
            self.onboarding_waiting_landing = false;
            self.celebrate_remaining = 3.0;
            self.onboarding_pill_remaining = 8.0;
            self.show_pill_near_primary(
                "Halo! Klik kanan ikon tray untuk Settings, atau seret file ke aku!".to_string(),
                "OK",
                PillActionKind::Dismiss,
            );
        }
        if self.onboarding_pill_remaining > 0.0 {
            self.onboarding_pill_remaining =
                (self.onboarding_pill_remaining - raw_dt.clamp(0.0, 1.0)).max(0.0);
            if self.onboarding_pill_remaining == 0.0 {
                if let Some(pill) = self.pill.as_ref() {
                    pill.hide();
                }
            }
        }

        let suppress_stealth = !self.config.is_rule_enabled("fullscreen_stealth");
        let suppress_cinema = !self.config.is_rule_enabled("cinema_ghost");
        let suppress_coyote = !self.config.is_rule_enabled("dock_coyote");
        let suppress_fade_ghost = !self.config.is_rule_enabled("cursor_fade");
        let suppress_battery_saver = !self.config.is_rule_enabled("battery_saver");

        let dock_floor = self
            .dock_tracker
            .current_dock_floor(&self.bounds.monitors)
            .map(|d| FloorSurface {
                left: d.left,
                right: d.right,
                top: d.top,
                active: d.active,
            });
        let base_perch = self.window_tracker.last_edge().map(|e| FloorSurface {
            left: e.left,
            right: e.right,
            top: e.top,
            active: true,
        });
        let primary_info = self
            .bounds
            .monitors
            .iter()
            .find(|m| m.is_primary)
            .or_else(|| self.bounds.monitors.first());
        let primary_work = primary_info.map(|m| {
            (
                m.work_x as f32,
                m.work_y as f32,
                m.work_width as f32,
                m.work_height as f32,
            )
        });
        let sample_canvas = self
            .pets
            .first()
            .map(|p| p.canvas.width() as f32)
            .unwrap_or(160.0);
        let any_dragging_now = self.pets.iter().any(|p| p.dragging);
        if self.any_was_dragging && !any_dragging_now {
            self.manual_drag_pause_until = Some(now + std::time::Duration::from_secs(20));
            self.auto_placement_pending = None;
        }
        self.any_was_dragging = any_dragging_now;

        let effective_placement_mode: &str = if self.config.placement_mode == "auto" {
            if self.manual_drag_pause_until.is_some_and(|u| now < u) {
                "bottom_floor"
            } else {
                if let Some(m) = primary_info {
                    let desired = resolve_auto_placement_mode(
                        m.height as f32,
                        m.work_height as f32,
                        m.work_y as f32,
                        sample_canvas,
                        base_perch,
                    );
                    if desired != self.auto_placement_target {
                        match self.auto_placement_pending {
                            Some((ref pending_mode, since)) if pending_mode == desired => {
                                if now.saturating_duration_since(since).as_secs_f32() >= 3.0 {
                                    self.auto_placement_target = desired.to_string();
                                    self.auto_placement_pending = None;
                                }
                            }
                            _ => {
                                self.auto_placement_pending = Some((desired.to_string(), now));
                            }
                        }
                    } else {
                        self.auto_placement_pending = None;
                    }
                }
                self.auto_placement_target.as_str()
            }
        } else {
            self.config.placement_mode.as_str()
        };
        let placement_shelf = primary_work.and_then(|pw| {
            compute_placement_shelf(
                effective_placement_mode,
                pw,
                sample_canvas,
                self.pets.len(),
                base_perch,
            )
        });

        // Pre-snapshot centers for multi-pet Greeting & Totem Stack detection.
        let pet_snapshots: Vec<(f32, f32, f32, bool)> = self
            .pets
            .iter()
            .map(|p| (p.physics.x, p.physics.y, p.canvas.width() as f32, p.physics.grounded))
            .collect();

        let mut fastest_interval_ms = 250_u32;
        let mut any_stealth_hide = false;
        let mut total_dist_delta = 0.0_f64;
        let mut bubble_queue: Vec<(usize, &'static str, f32)> = Vec::new();
        // Smooth WASAPI beat envelope follower (0.28s cooldown prevents 24Hz peak jitter).
        let ema_alpha = (raw_dt * 1.8).clamp(0.02, 0.15);
        self.audio_peak_ema += (audio.peak - self.audio_peak_ema) * ema_alpha;
        self.beat_cooldown = (self.beat_cooldown - raw_dt).max(0.0);
        self.audio_bass_env = (self.audio_bass_env - raw_dt * 3.2).max(0.0);
        if self.beat_cooldown <= 0.0 && audio.peak > self.audio_peak_ema * 1.18 + 0.04 {
            self.audio_bass_env = ((audio.peak - self.audio_peak_ema) * 3.0).clamp(0.35, 1.0);
            self.beat_cooldown = 0.28;
        }
        let bass_pulse = self.audio_bass_env;
        let any_cinema_ghost = self.pets.iter().any(|p| p.last_state == PetState::CinemaGhost);
        let lyric_active_now = audio.smtc_playing
            && !self.last_lyric_text.is_empty()
            && self.config.should_show_music_lyrics(any_cinema_ghost);

        for idx in 0..self.pets.len() {
            let (my_x, my_y, canvas_size, _) = pet_snapshots[idx];
            let my_cx = my_x + canvas_size * 0.5;
            let my_cy = my_y + canvas_size * 0.5;

            let mut nearby_pet = false;
            let mut totem_floor: Option<FloorSurface> = None;
            for (j, &(ox, oy, osize, ogrounded)) in pet_snapshots.iter().enumerate() {
                if j == idx {
                    continue;
                }
                let ocx = ox + osize * 0.5;
                let ocy = oy + osize * 0.5;
                if (my_cx - ocx).abs() < canvas_size * 0.72 && (my_cy - ocy).abs() < canvas_size * 0.5 {
                    nearby_pet = true;
                }
                // Totem Stack: allow a pet above another grounded pet to land on its head!
                if ogrounded && my_y + canvas_size <= oy + osize * 0.35 && (my_cx - ocx).abs() < osize * 0.45 {
                    totem_floor = Some(FloorSurface {
                        left: ox + osize * 0.15,
                        right: ox + osize * 0.85,
                        top: oy + osize * 0.22,
                        active: true,
                    });
                }
            }

            let perch_floor = totem_floor.or(base_perch);
            let pet = &mut self.pets[idx];
            let prev_x = pet.physics.x;

            let (cursor_delta_x, cursor_delta_y, cursor_approach_speed) = match (cursor_screen, self.last_cursor) {
                (Some((cx, cy)), Some((lx, ly))) => {
                    let dx = (cx - lx) as f32;
                    let dy = (cy - ly) as f32;
                    let tx = my_cx - lx as f32;
                    let ty = my_cy - ly as f32;
                    let dist = (tx * tx + ty * ty).sqrt();
                    let approach = if dist > 1.0 && dist < 380.0 && raw_dt > 0.001 {
                        ((dx * tx + dy * ty) / dist) / raw_dt
                    } else {
                        0.0
                    };
                    (dx, dy, approach)
                }
                _ => (0.0, 0.0, 0.0),
            };

            let local_cursor = pet.window.cursor_local_pos();
            let cursor_zone = local_cursor
                .map(|(lx, ly)| pet.canvas.hit_zone(lx, ly))
                .unwrap_or(HitZone::None);
            let cursor_on_body = cursor_zone != HitZone::None;
            // Localized petting: only head strokes feed BeingPetted cleanly.
            let petting_cursor_delta_x = if cursor_zone == HitZone::Head {
                cursor_delta_x
            } else {
                0.0
            };
            let petting_cursor_delta_y = if cursor_zone == HitZone::Head {
                cursor_delta_y
            } else {
                0.0
            };

            let effective_dock = placement_shelf.or(dock_floor);
            let step = if fullscreen_active && !suppress_stealth || self.stealth_hidden {
                None
            } else {
                Some(pet.physics.step(
                    raw_dt,
                    canvas_size,
                    &self.bounds,
                    effective_dock,
                    perch_floor,
                    pet.dragging,
                ))
            };

            let clamped_dt = step.map(|s| s.clamped_dt).unwrap_or(raw_dt.clamp(0.0, 0.05));
            let fsm_dt = if step.is_none() {
                raw_dt.clamp(0.0, 1.5)
            } else {
                clamped_dt
            };
            let grounded = step.map(|s| s.grounded).unwrap_or(pet.physics.grounded);
            let in_coyote = step.is_some_and(|s| s.in_coyote_shock);
            let landed_impact = step.map(|s| s.landed_impact).unwrap_or(0.0);
            let (outer_min_x, outer_min_y, outer_max_x, _) = self.bounds.union_rect();
            let at_outer_left_wall = pet.physics.x <= outer_min_x + 4.0;
            let at_outer_right_wall = pet.physics.x >= outer_max_x - canvas_size - 4.0;
            let in_no_fly = is_inside_no_fly_zone(
                &self.config.no_fly_zones,
                &self.bounds.monitors,
                my_cx,
                my_cy,
            );
            let allow_playful_autonomy =
                self.config.preset != "deep_focus" && !in_no_fly && placement_shelf.is_none();

            let fsm_out = pet.fsm.tick(FsmInput {
                dt: fsm_dt,
                grounded,
                in_coyote_shock: in_coyote,
                speed: pet.physics.speed(),
                dragging: pet.dragging,
                just_thrown: pet.just_thrown,
                cursor_on_body,
                file_drop_hover: pet.file_drop_hover,
                active_job: self.active_job,
                cursor_delta_x: petting_cursor_delta_x,
                cursor_delta_y: petting_cursor_delta_y,
                perched_on_window: pet.physics.perched_on_window,
                reduced_motion,
                fullscreen_active,
                media_playing: audio.smtc_playing || audio.peak > 0.05,
                audio_peak: self.audio_peak_ema,
                foreground_is_video: app_kind.is_video,
                foreground_is_reader: app_kind.is_reader,
                user_idle_secs: idle_secs,
                cursor_approach_speed,
                battery_saver: power.battery_saver,
                battery_percent: power.battery_percent,
                personality: pet.profile.personality,
                nearby_pet,
                suppress_stealth,
                suppress_cinema,
                suppress_coyote,
                suppress_fade_ghost,
                suppress_battery_saver,
                landed_impact,
                celebrate_trigger: self.celebrate_remaining > 0.0,
                wellness_nudge_active: self.wellness_nudge_active,
                allow_playful_autonomy,
                at_outer_left_wall,
                at_outer_right_wall,
                onboarding_wave: self.onboarding_pill_remaining > 0.0,
            });
            pet.just_thrown = false;
            pet.last_fps = fsm_out.target_fps;

            if fsm_out.should_hide {
                any_stealth_hide = true;
                fastest_interval_ms = fastest_interval_ms.min(fsm_out.timer_interval_ms);
                continue;
            }

            if fsm_out.state != pet.last_state {
                match (pet.last_state, fsm_out.state) {
                    (_, PetState::CoyoteShock) => self.foley.play(FoleySound::ShockBlip),
                    (_, PetState::BeingPetted) => {
                        self.foley.play(FoleySound::Purr);
                        bubble_queue.push((idx, "Hehe~ ♥", 2.0));
                    }
                    (PetState::Nap, PetState::Idle | PetState::Wander) => {
                        bubble_queue.push((idx, "Hoamm~ bangun!", 2.4));
                    }
                    (_, PetState::Stretch) => {
                        bubble_queue.push((idx, "Yuk peregangan~", 2.4));
                    }
                    _ => {}
                }
                pet.last_state = fsm_out.state;
            }
            if let Some(s) = step {
                if s.landed_impact > 180.0 {
                    self.foley.play(FoleySound::LandSoft);
                }
            }

            let follow_active = self.config.follow_cursor
                && !self.config.ghost_mode
                && self.config.preset != "deep_focus"
                && !fullscreen_active
                && !pet.dragging
                && grounded
                && matches!(
                    fsm_out.state,
                    PetState::Idle | PetState::Wander | PetState::VibingMusic
                );

            let desired_vx = if follow_active {
                cursor_screen.and_then(|(cx, _)| {
                    let fvx = compute_follow_cursor_vx(my_cx, cx as f32, FOLLOW_CURSOR_DEADZONE_PX, 78.0);
                    (fvx.abs() > 0.1).then_some(fvx)
                })
            } else {
                None
            };

            if let Some(fvx) = desired_vx {
                let next_cx = pet.physics.x + fvx * clamped_dt + canvas_size * 0.5;
                let next_cy = pet.physics.y + canvas_size * 0.5;
                if !is_inside_no_fly_zone(
                    &self.config.no_fly_zones,
                    &self.bounds.monitors,
                    next_cx,
                    next_cy,
                ) {
                    let accel = (clamped_dt * 6.0).min(1.0);
                    pet.physics.vx += (fvx - pet.physics.vx) * accel;
                }
            } else if !pet.dragging && grounded && fsm_out.wander_vx.abs() > 0.1 {
                let next_cx = pet.physics.x + fsm_out.wander_vx * clamped_dt + canvas_size * 0.5;
                let next_cy = pet.physics.y + canvas_size * 0.5;
                let target_vx = if is_inside_no_fly_zone(
                    &self.config.no_fly_zones,
                    &self.bounds.monitors,
                    next_cx,
                    next_cy,
                ) {
                    pet.fsm.set_facing_right(fsm_out.wander_vx < 0.0);
                    -fsm_out.wander_vx
                } else {
                    fsm_out.wander_vx
                };
                // Smooth ease-in / ease-out acceleration so starts & stops feel organic.
                let accel = (clamped_dt * 6.0).min(1.0);
                pet.physics.vx += (target_vx - pet.physics.vx) * accel;
            }

            pet.tap_wave_remaining = (pet.tap_wave_remaining - clamped_dt).max(0.0);
            pet.poke_shock_remaining = (pet.poke_shock_remaining - clamped_dt).max(0.0);

            if pet.physics.vx < -10.0 {
                pet.fsm.set_facing_right(false);
            } else if pet.physics.vx > 10.0 {
                pet.fsm.set_facing_right(true);
            } else if fsm_out.state == PetState::Idle && !pet.dragging {
                // Gentle cursor look-at when idle and cursor is nearby.
                if let Some((cx, cy)) = cursor_screen {
                    let dx = cx as f32 - my_cx;
                    let dy = cy as f32 - my_cy;
                    let dist = (dx * dx + dy * dy).sqrt();
                    if dx.abs() > 18.0 && dist < 240.0 {
                        pet.fsm.set_facing_right(dx > 0.0);
                    }
                }
            }

            let (min_x, _, max_x, _) = self.bounds.union_rect();
            if pet.physics.x <= min_x + 2.0 {
                pet.fsm.set_facing_right(true);
            } else if pet.physics.x >= max_x - canvas_size - 2.0 {
                pet.fsm.set_facing_right(false);
            }

            // Multi-pet personal space (keep siblings side-by-side instead of overlapping).
            if !pet.dragging && grounded && !follow_active && pet_snapshots.len() > 1 {
                let min_sep = canvas_size * 0.72;
                let sep_vx = compute_personal_space_vx(my_cx, my_cy, idx, &pet_snapshots, min_sep);
                if sep_vx.abs() > 0.1 {
                    let accel = (clamped_dt * 5.0).min(1.0);
                    pet.physics.vx += (sep_vx - pet.physics.vx) * accel;
                }
            }

            // Smart Cursor Dodge: gently sidestep when cursor rushes toward pet.
            if self.config.cursor_dodge
                && !self.config.follow_cursor
                && !self.config.ghost_mode
                && !pet.dragging
                && grounded
                && !left_btn_down
            {
                if let Some((cx, cy)) = cursor_screen {
                    let dodge_vx = compute_cursor_dodge_vx(
                        my_cx,
                        my_cy,
                        cx as f32,
                        cy as f32,
                        cursor_approach_speed,
                    );
                    if dodge_vx.abs() > 0.1 {
                        pet.physics.vx = dodge_vx;
                        pet.fsm.set_facing_right(dodge_vx > 0.0);
                    }
                }
            }

            // Keep pets neatly seated on their active corner/window-perch shelf.
            if let Some(sh) = placement_shelf {
                if !pet.dragging {
                    let shelf_max_x = (sh.right - canvas_size).max(sh.left);
                    if pet.physics.x < sh.left {
                        pet.physics.x = sh.left;
                        if pet.physics.vx < 0.0 {
                            pet.physics.vx = pet.physics.vx.abs() * 0.4;
                        }
                        pet.fsm.set_facing_right(true);
                    } else if pet.physics.x > shelf_max_x {
                        pet.physics.x = shelf_max_x;
                        if pet.physics.vx > 0.0 {
                            pet.physics.vx = -pet.physics.vx.abs() * 0.4;
                        }
                        pet.fsm.set_facing_right(false);
                    }
                    let target_y = sh.top - canvas_size;
                    if (pet.physics.y - target_y).abs() > canvas_size * 0.65 && pet.physics.vy.abs() < 40.0 {
                        pet.physics.y = target_y;
                        pet.physics.vy = 0.0;
                        pet.physics.grounded = true;
                    }
                }
            }

            total_dist_delta += f64::from((pet.physics.x - prev_x).abs());

            let eye_offset = if let Some((cx, cy)) = cursor_screen {
                let eye_wx = pet.physics.x + canvas_size * 0.5;
                let eye_wy = pet.physics.y + canvas_size * 0.44;
                let dx = cx as f32 - eye_wx;
                let dy = cy as f32 - eye_wy;
                let dist = (dx * dx + dy * dy).sqrt().max(1.0);
                let mag = (dist / 220.0).min(1.0) * 4.2;
                (dx / dist * mag, dy / dist * mag)
            } else {
                (0.0, 0.0)
            };

            if fsm_out.state == PetState::WallClimb && fsm_out.climb_vy.abs() > 0.1 {
                let next_y = (pet.physics.y + fsm_out.climb_vy * clamped_dt).max(outer_min_y + 12.0);
                if !is_inside_no_fly_zone(
                    &self.config.no_fly_zones,
                    &self.bounds.monitors,
                    my_cx,
                    next_y + canvas_size * 0.5,
                ) {
                    pet.physics.y = next_y;
                    pet.physics.vy = 0.0;
                    pet.physics.grounded = false;
                }
            } else if fsm_out.state == PetState::EdgePeek {
                if let Some(peek_right) = fsm_out.peek_edge {
                    let peek_margin = canvas_size * 0.28;
                    let target_x = if peek_right {
                        outer_max_x - canvas_size + peek_margin
                    } else {
                        outer_min_x - peek_margin
                    };
                    let (px_clamped, py_clamped) = self.bounds.clamp_position_with_peek(
                        target_x,
                        pet.physics.y,
                        canvas_size,
                        canvas_size,
                        peek_margin,
                    );
                    pet.physics.x = px_clamped;
                    pet.physics.y = py_clamped;
                }
            }

            pet.phase += clamped_dt * 1.4;
            let was_walking = pet.last_sprite_key.starts_with("walk_");
            let walk_speed_active = if was_walking {
                pet.physics.vx.abs() > 8.0
            } else {
                pet.physics.vx.abs() > 18.0
            };
            let is_moving_walk = fsm_out.state == PetState::Wander
                || (matches!(fsm_out.state, PetState::Idle | PetState::VibingMusic)
                    && walk_speed_active);
            if is_moving_walk || fsm_out.state == PetState::WallClimb {
                pet.walk_anim_secs += clamped_dt;
            }
            let walk_frame_idx = ((pet.walk_anim_secs / 0.12) as u32) % 4;
            let climb_frame_two = ((pet.walk_anim_secs / 0.22) as u32) % 2 == 1;
            let synced_walk_cycle = if is_moving_walk {
                pet.walk_anim_secs * (std::f32::consts::PI / 0.24)
            } else {
                0.0
            };
            let drag_swing_dir = if fsm_out.state == PetState::Dragged {
                pet.physics.drag_swing_dir()
            } else {
                None
            };
            let drag_tilt = if fsm_out.state == PetState::Dragged {
                (pet.physics.vx / 1400.0).clamp(-0.18, 0.18)
            } else {
                0.0
            };
            let facing_right = drag_swing_dir.unwrap_or(fsm_out.facing_right);
            if self.active_job.is_some() {
                self.action_phase += clamped_dt;
            }
            let action_anim = match self.active_job {
                Some(ActiveJobKind::Compressing) => ActionAnim::Compressing,
                Some(ActiveJobKind::Zipping) => ActionAnim::Zipping,
                Some(ActiveJobKind::ScanningOcr) => ActionAnim::ScanningOcr,
                Some(ActiveJobKind::Organizing) => ActionAnim::Organizing,
                None => ActionAnim::None,
            };
            let accent_rgba = parse_hex_rgba(&pet.profile.accent_hex, 0xFF);
            let pose = RenderPose {
                phase: pet.phase,
                facing_right,
                squash_x: pet.physics.squash_x.pos,
                squash_y: pet.physics.squash_y.pos,
                eye_offset,
                ear_spring: pet.physics.ear_spring.pos,
                tail_spring: pet.physics.tail_spring.pos,
                expression: fsm_out.expression,
                show_exclamation: fsm_out.show_exclamation,
                show_headphones: fsm_out.show_headphones,
                show_glasses: pet.profile.glasses || action_anim == ActionAnim::ScanningOcr,
                show_greeting: fsm_out.show_greeting || self.celebrate_remaining > 0.0,
                show_drop_glow: pet.file_drop_hover,
                show_wellness_nudge: self.wellness_nudge_active,
                pomodoro_progress,
                pomodoro_is_break: self.pomodoro_is_break,
                rare_quirk_phase: fsm_out.rare_quirk_phase,
                action_anim,
                action_phase: self.action_phase,
                held_item: self.held_item,
                head_bob: fsm_out.head_bob,
                walk_cycle: synced_walk_cycle,
                drag_tilt,
                bass_pulse,
                transition_t: 1.0,
                is_singing: lyric_active_now,
                accent_rgba,
            };

            let w = pet.canvas.width();
            let h = pet.canvas.height();
            if let Some(sp) = Self::resolve_sprite_pack(&self.pack_cache, &pet.profile.pack_id) {
                let base_key = map_state_to_sprite_key(
                    fsm_out.state,
                    self.active_job,
                    self.held_item.is_some(),
                    app_kind.is_coding,
                    pet.profile.glasses,
                    fsm_out.is_blinking,
                    pet.physics.vy,
                    drag_swing_dir.is_some(),
                    walk_frame_idx,
                    climb_frame_two,
                );
                let state_key = if pet.poke_shock_remaining > 0.0 && !pet.dragging {
                    "coyote_shock"
                } else if pet.tap_wave_remaining > 0.0
                    && matches!(fsm_out.state, PetState::Idle | PetState::Wander)
                    && !pet.dragging
                {
                    "wave"
                } else if is_moving_walk {
                    match walk_frame_idx % 4 {
                        0 => "walk_1",
                        1 => "walk_2",
                        2 => "walk_3",
                        _ => "walk_4",
                    }
                } else {
                    base_key
                };

                let fx_enabled = !reduced_motion && !power.battery_saver;
                if state_key != pet.last_sprite_key {
                    let family_changed = pose_family(state_key) != pose_family(&pet.last_sprite_key);
                    pet.prev_sprite_key = Some(pet.last_sprite_key.clone());
                    pet.last_sprite_key = state_key.to_string();
                    if family_changed {
                        pet.transition_elapsed = if fx_enabled { 0.0 } else { 0.12 };
                    }
                } else {
                    pet.transition_elapsed = (pet.transition_elapsed + clamped_dt).min(0.12);
                }
                let mut draw_pose = pose;
                draw_pose.transition_t = if fx_enabled {
                    (pet.transition_elapsed / 0.12).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                pet.canvas.render_sprite_pose_with_transition(
                    &sp,
                    state_key,
                    pet.prev_sprite_key.as_deref(),
                    &draw_pose,
                    DEFAULT_RIM_RGBA,
                    self.held_thumb.as_ref(),
                );
            } else {
                pet.canvas
                    .render_noctis_pose_with_thumb(&pose, DEFAULT_RIM_RGBA, self.held_thumb.as_ref());
            }

            let (px, py) = (pet.physics.x.round() as i32, pet.physics.y.round() as i32);
            let pos_arg = if (px, py) != pet.last_pos_px {
                pet.last_pos_px = (px, py);
                Some((px, py))
            } else {
                None
            };
            let mut master_alpha = (fsm_out.opacity * 255.0).round().clamp(51.0, 255.0) as u8;
            if self.config.ghost_mode {
                master_alpha = master_alpha.min(115);
            }
            let _ = pet
                .window
                .present_with_alpha(pet.canvas.bgra_pixels(), w, h, pos_arg, master_alpha);

            if self.config.ghost_mode {
                pet.window.set_click_through(true);
            } else if pet.dragging || pet.file_drop_hover || (left_btn_down && cursor_on_body) {
                pet.window.set_click_through(false);
            } else {
                pet.window
                    .set_click_through(fsm_out.force_click_through || !cursor_on_body);
            }

            if pet.transition_elapsed < 0.12 || (follow_active && pet.physics.vx.abs() > 12.0) {
                fastest_interval_ms = fastest_interval_ms.min(33);
            }
            fastest_interval_ms = fastest_interval_ms.min(fsm_out.timer_interval_ms);
        }

        self.last_cursor = cursor_screen;

        for (b_idx, text, dur) in bubble_queue {
            self.show_bubble(b_idx, text, dur, false);
        }
        if audio.smtc_playing
            && self.config.should_show_music_lyrics(any_cinema_ghost)
            && !self.stealth_hidden
            && !self.user_hidden
        {
            if let Some(ref track) = audio.track {
                let track_key = format!(
                    "{}::{}",
                    track.artist.trim().to_ascii_lowercase(),
                    track.title.trim().to_ascii_lowercase()
                );
                if track_key != self.last_lyric_track_key {
                    self.last_lyric_track_key = track_key;
                    self.last_lyric_text.clear();
                }
                let pos = track.estimated_position_secs(Instant::now());
                match self.lyrics.poll_and_lookup(track, pos) {
                    LyricDisplay::SyncedLine(line) => {
                        if line != self.last_lyric_text
                            && !self
                                .user_bubble_until
                                .is_some_and(|until| Instant::now() < until)
                        {
                            self.last_lyric_text = line.clone();
                            let formatted = format_lyric_bubble(&line);
                            self.show_lyric_bubble(0, &formatted, 6.0);
                            if let Some(pet0) = self.pets.get_mut(0) {
                                pet0.physics.squash_y.vel += 1.4;
                            }
                        }
                    }
                    LyricDisplay::TrackBanner(banner) => {
                        let marker = format!("__banner__:{banner}");
                        if self.last_lyric_text != marker {
                            self.last_lyric_text = marker;
                            let formatted = format_lyric_bubble(&banner);
                            self.show_lyric_bubble(0, &formatted, 4.5);
                        }
                    }
                    LyricDisplay::None => {}
                }
            }
        } else if !audio.smtc_playing {
            self.last_lyric_text.clear();
            self.last_lyric_track_key.clear();
        }
        if let Some(pet) = self.pets.get(self.bubble_pet_idx) {
            if !self.config.should_show_speech_bubble(pet.last_state == PetState::CinemaGhost)
                || self.stealth_hidden
                || self.user_hidden
            {
                self.hide_bubble();
            } else if let Some(bubble) = self.speech_bubble.as_mut() {
                let cw = pet.canvas.width() as f32;
                let ch = pet.canvas.height() as i32;
                let ax = (pet.physics.x + cw * 0.5).round() as i32;
                let ay = pet.physics.y.round() as i32;
                bubble.tick(ax, ay, ch, raw_dt.clamp(0.0, 0.25));
                if bubble.is_visible() {
                    fastest_interval_ms = fastest_interval_ms.min(33);
                }
            }
        }

        if any_stealth_hide {
            if !self.stealth_hidden {
                self.stealth_hidden = true;
                self.hide_bubble();
                for pet in &mut self.pets {
                    pet.window.set_visible(false);
                }
                tracing::info!("P0 STEALTH_FREEZE entered");
            }
        } else if self.stealth_hidden {
            self.stealth_hidden = false;
            if !self.user_hidden {
                for pet in &mut self.pets {
                    let w = pet.canvas.width();
                    let h = pet.canvas.height();
                    let (px, py) = (pet.physics.x.round() as i32, pet.physics.y.round() as i32);
                    pet.last_pos_px = (px, py);
                    pet.window.set_visible(true);
                    let _ = pet.window.present_with_alpha(
                        pet.canvas.bgra_pixels(),
                        w,
                        h,
                        Some((px, py)),
                        255,
                    );
                }
            }
            fastest_interval_ms = fastest_interval_ms.min(33);
            tracing::info!("P0 STEALTH_FREEZE exited");
        }

        // Accumulate Zero-Guilt Milestones gently (flush to disk at most once per minute).
        self.config.milestones.distance_px += total_dist_delta;
        self.config.milestones.companion_secs += f64::from(raw_dt.clamp(0.0, 1.0));
        if self.last_milestone_save.elapsed().as_secs() >= 60 {
            self.last_milestone_save = Instant::now();
            self.save_config();
        }

        self.set_timer_interval(fastest_interval_ms);
    }
}

thread_local! {
    static DAEMON_STATE: RefCell<Option<DaemonState>> = const { RefCell::new(None) };
}

fn parse_hex_rgba(hex: &str, alpha: u8) -> [u8; 4] {
    let clean = hex.trim().trim_start_matches('#');
    // Byte-length 6 is not enough: "€€" is 6 bytes and slicing it at
    // offset 2 panics (abort) on a non-char-boundary.
    if clean.len() == 6 && clean.is_ascii() {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&clean[0..2], 16),
            u8::from_str_radix(&clean[2..4], 16),
            u8::from_str_radix(&clean[4..6], 16),
        ) {
            return [r, g, b, alpha];
        }
    }
    [0x63, 0x66, 0xF1, alpha]
}

fn is_inside_no_fly_zone(
    zones: &[NoFlyZone],
    monitors: &[pet_core::MonitorInfo],
    wx: f32,
    wy: f32,
) -> bool {
    for z in zones {
        let Some(m) = monitors.get(z.monitor_index).or_else(|| monitors.first()) else {
            continue;
        };
        let left = m.x as f32 + z.x_norm * m.width as f32;
        let top = m.y as f32 + z.y_norm * m.height as f32;
        let right = left + z.w_norm * m.width as f32;
        let bottom = top + z.h_norm * m.height as f32;
        if wx >= left && wx <= right && wy >= top && wy <= bottom {
            return true;
        }
    }
    false
}

fn cursor_screen_pos() -> Option<(i32, i32)> {
    let mut pt = POINT::default();
    unsafe { GetCursorPos(&mut pt).ok()? };
    Some((pt.x, pt.y))
}

fn primary_corner_pos(
    monitors: &[pet_core::MonitorInfo],
    canvas_w: u32,
    canvas_h: u32,
    index: usize,
) -> (i32, i32) {
    if let Some(m) = monitors
        .iter()
        .find(|m| m.is_primary)
        .or_else(|| monitors.first())
    {
        let offset_x = (index as i32) * 140;
        let x = (m.work_x + m.work_width - canvas_w as i32 - 24 - offset_x).max(m.work_x);
        let y = m.work_y + m.work_height - canvas_h as i32;
        (x, y)
    } else {
        (100 + index as i32 * 120, 100)
    }
}

fn load_or_init_config(config_path: &PathBuf) -> AppConfig {
    match fs::read_to_string(config_path) {
        Ok(raw) => {
            let (cfg, fallback) = AppConfig::parse_or_default(&raw);
            if fallback {
                // Preserve the unreadable/future-schema config for manual
                // recovery instead of silently destroying every setting.
                let backup = config_path.with_extension("toml.bak");
                tracing::warn!(
                    "config.toml invalid or unknown schema_version; backing up to {backup:?} and restoring defaults"
                );
                let _ = atomic_write_file(&backup, raw.as_bytes());
                if let Ok(encoded) = cfg.to_toml_string() {
                    let _ = atomic_write_file(config_path, encoded.as_bytes());
                }
            }
            cfg
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let cfg = AppConfig::default();
            if let Ok(encoded) = cfg.to_toml_string() {
                let _ = atomic_write_file(config_path, encoded.as_bytes());
            }
            cfg
        }
        Err(e) => {
            // Permission/transient errors must not overwrite the real config.
            tracing::warn!("could not read config.toml ({e}); using defaults for this session only");
            AppConfig::default()
        }
    }
}

fn create_host_window() -> Result<HWND, String> {
    let class_name: PCWSTR = w!("PetCompanionHostWindow");
    let hinstance = unsafe { GetModuleHandleW(None).map_err(|e| e.to_string())? };
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(host_wnd_proc),
        hInstance: hinstance.into(),
        lpszClassName: class_name,
        ..Default::default()
    };
    unsafe {
        RegisterClassExW(&wc);
        CreateWindowExW(
            Default::default(),
            class_name,
            w!("PetCompanionHost"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            hinstance,
            None,
        )
        .map_err(|e| e.to_string())
    }
}

unsafe extern "system" fn pet_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    if msg == WM_SETCURSOR {
        if let Ok(cursor) = LoadCursorW(None, IDC_ARROW) {
            let _ = SetCursor(cursor);
        }
        return LRESULT(1);
    }

    let mut handled = false;
    let mut tap_bubble: Option<(usize, &'static str, f32)> = None;
    DAEMON_STATE.with(|slot| {
        if let Ok(mut guard) = slot.try_borrow_mut() {
            if let Some(state) = guard.as_mut() {
                let pet_idx_opt = state.pets.iter().position(|p| p.window.hwnd() == hwnd);
                if let Some(pet_idx) = pet_idx_opt {
                    let pet = &mut state.pets[pet_idx];
                    match msg {
                        WM_LBUTTONDOWN => {
                            if let Some((cx, cy)) = cursor_screen_pos() {
                                pet.dragging = true;
                                pet.drag_start_cursor = (cx, cy);
                                pet.drag_offset = (
                                    cx - pet.physics.x.round() as i32,
                                    cy - pet.physics.y.round() as i32,
                                );
                                pet.physics.start_drag(pet.physics.x, pet.physics.y);
                                pet.window.set_click_through(false);
                                state.set_timer_interval(16);
                                let _ = SetCapture(hwnd);
                            }
                            handled = true;
                        }
                        WM_RBUTTONUP => {
                            if let Some((cx, cy)) = cursor_screen_pos() {
                                state.quick_menu_pet_idx = pet_idx;
                                let next_pack_name = state
                                    .next_pack_for_pet(pet_idx)
                                    .map(|(_, n)| n)
                                    .unwrap_or_default();
                                let qstate = QuickMenuState {
                                    ghost_mode: state.config.ghost_mode,
                                    follow_cursor: state.config.follow_cursor,
                                    pomodoro_running: state.pomodoro_running,
                                    next_pack_name,
                                };
                                if let Some(qm) = state.quick_menu.as_mut() {
                                    qm.show(cx, cy, qstate);
                                } else {
                                    unsafe {
                                        let _ = PostMessageW(
                                            state.host_hwnd,
                                            WM_TRAY_ICON,
                                            WPARAM(0),
                                            LPARAM(WM_RBUTTONUP as isize),
                                        );
                                    }
                                }
                            }
                            handled = true;
                        }
                        WM_MOUSEMOVE if pet.dragging => {
                            if let Some((cx, cy)) = cursor_screen_pos() {
                                let now = Instant::now();
                                let dt = now.duration_since(state.last_tick).as_secs_f32();
                                let nx = (cx - pet.drag_offset.0) as f32;
                                let ny = (cy - pet.drag_offset.1) as f32;
                                pet.physics.update_drag(nx, ny, dt);
                                let (px, py) = (nx.round() as i32, ny.round() as i32);
                                if (px, py) != pet.last_pos_px {
                                    let _ = pet.window.move_without_redraw(px, py);
                                    pet.last_pos_px = (px, py);
                                }
                            }
                            handled = true;
                        }
                        WM_LBUTTONUP | WM_CAPTURECHANGED if pet.dragging => {
                            pet.dragging = false;
                            let _ = ReleaseCapture();
                            let is_tap = msg == WM_LBUTTONUP
                                && cursor_screen_pos().is_some_and(|(cx, cy)| {
                                    (cx - pet.drag_start_cursor.0).abs()
                                        + (cy - pet.drag_start_cursor.1).abs()
                                        <= 6
                                });
                            let snap_floor = state.window_tracker.last_edge().map(|e| FloorSurface {
                                left: e.left,
                                right: e.right,
                                top: e.top,
                                active: true,
                            });
                            let (vx, vy) = pet
                                .physics
                                .release_drag(snap_floor, pet.canvas.width() as f32);
                            if is_tap {
                                let zone = pet
                                    .window
                                    .cursor_local_pos()
                                    .map(|(lx, ly)| pet.canvas.hit_zone(lx, ly))
                                    .unwrap_or(HitZone::Head);
                                let now = Instant::now();
                                let is_double = pet
                                    .last_tap_at
                                    .is_some_and(|prev| now.duration_since(prev).as_millis() <= 380);
                                if is_double {
                                    pet.last_tap_at = None;
                                    pet.tap_wave_remaining = 0.0;
                                    pet.poke_shock_remaining = 0.0;
                                    pet.physics.vy = -240.0;
                                    pet.physics.grounded = false;
                                    state.celebrate_remaining = 2.0;
                                    state.foley.play(FoleySound::Purr);
                                    tap_bubble = Some((pet_idx, "Yeay~! ✦", 2.2));
                                } else if zone == HitZone::Body {
                                    pet.last_tap_at = Some(now);
                                    pet.tap_wave_remaining = 0.0;
                                    pet.poke_shock_remaining = 0.65;
                                    pet.physics.vy = -195.0;
                                    pet.physics.grounded = false;
                                    pet.physics.squash_x.vel += 2.2;
                                    pet.physics.squash_y.vel -= 2.2;
                                    state.foley.play(FoleySound::ShockBlip);
                                    tap_bubble = Some((pet_idx, "Eh?! Geli~", 2.0));
                                } else {
                                    pet.last_tap_at = Some(now);
                                    pet.tap_wave_remaining = 1.2;
                                    pet.poke_shock_remaining = 0.0;
                                    pet.physics.vy = -155.0;
                                    pet.physics.grounded = false;
                                    tap_bubble = Some((pet_idx, "Hai~! ✨", 2.2));
                                }
                                pet.just_thrown = false;
                                state.set_timer_interval(16);
                            } else {
                                pet.just_thrown = (vx * vx + vy * vy).sqrt() > 260.0;
                            }
                            handled = true;
                        }
                        WM_DPICHANGED => {
                            let new_dpi = (wparam.0 & 0xFFFF) as u32;
                            // lparam is attacker-controllable via SendMessage
                            // from same-integrity processes: never deref null.
                            if lparam.0 != 0 {
                                let suggested = *(lparam.0 as *const RECT);
                                pet.physics.x = suggested.left as f32;
                                pet.physics.y = suggested.top as f32;
                                pet.last_pos_px = (suggested.left, suggested.top);
                            }
                            let sp = DaemonState::resolve_sprite_pack(&state.pack_cache, &pet.profile.pack_id);
                            pet.resize_for_scale(state.config.logical_size, new_dpi, &state.bounds, sp.as_deref());
                            handled = true;
                        }
                        _ => {}
                    }
                }
                if let Some((idx, text, dur)) = tap_bubble {
                    state.show_bubble(idx, text, dur, true);
                }
            }
        }
    });

    if handled {
        LRESULT(0)
    } else {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

unsafe extern "system" fn host_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_DESTROY {
        unregister_toggle_hide_hotkey(hwnd);
        unregister_ai_hotkey(hwnd);
        let _ = KillTimer(hwnd, TIMER_TICK_ID);
        PostQuitMessage(0);
        return LRESULT(0);
    }


    struct TrayMenuCtx {
        visible: bool,
        ghost_mode: bool,
        exclude_from_capture: bool,
        muted: bool,
        active_dock: Option<String>,
        candidates: Vec<DockCandidate>,
    }
    let mut menu_ctx: Option<TrayMenuCtx> = None;
    let mut handled = false;

    DAEMON_STATE.with(|slot| {
        if let Ok(mut guard) = slot.try_borrow_mut() {
            if let Some(state) = guard.as_mut() {
                if msg == state.msg_taskbar_created && state.msg_taskbar_created != 0 {
                    if let Some(tray) = state.tray.as_mut() {
                        tray.recreate();
                    }
                    state.dock_tracker.on_taskbar_created();
                    WIN_EVENT_DIRTY.store(true, Ordering::Relaxed);
                    state.recall_all();
                    handled = true;
                } else if msg == state.msg_activate_instance && state.msg_activate_instance != 0 {
                    state.open_settings_studio();
                    handled = true;
                } else {
                    match msg {
                        WM_TIMER if wparam.0 == TIMER_TICK_ID => {
                            state.tick();
                            handled = true;
                        }
                        WM_IPC_WAKE => {
                            state.process_ipc_queue();
                            handled = true;
                        }
                        WM_WEBHOOK_ACTION => {
                            state.process_webhook_queue();
                            handled = true;
                        }
                        WM_ASYNC_NOTICE => {
                            state.process_notice_queue();
                            handled = true;
                        }
                        WM_ARC_ACTION => {
                            let act = decode_arc_action(wparam.0);
                            state.handle_arc_action(act);
                            handled = true;
                        }
                        WM_QUICK_MENU_ACTION => {
                            if let Some(act) = decode_quick_action(wparam.0) {
                                state.handle_quick_menu_action(act);
                            }
                            handled = true;
                        }
                        WM_DROP_EVENT => {
                            while let Ok(ev) = state.drop_rx.try_recv() {
                                match ev {
                                    DropEvent::DragEnter { hwnd: dh } | DropEvent::DragOver { hwnd: dh } => {
                                        if let Some(pet) = state.pets.iter_mut().find(|p| p.window.hwnd().0 as isize == dh) {
                                            pet.file_drop_hover = true;
                                        }
                                        state.set_timer_interval(33);
                                    }
                                    DropEvent::DragLeave { hwnd: dh } => {
                                        if let Some(pet) = state.pets.iter_mut().find(|p| p.window.hwnd().0 as isize == dh) {
                                            pet.file_drop_hover = false;
                                        }
                                    }
                                    DropEvent::Drop {
                                        hwnd: dh,
                                        files,
                                        text,
                                        screen_x,
                                        screen_y,
                                    } => {
                                        if let Some(pet) = state.pets.iter_mut().find(|p| p.window.hwnd().0 as isize == dh) {
                                            pet.file_drop_hover = false;
                                        }
                                        // Direct .petpack drop onto pet window: validate via 6-layer sandbox & apply.
                                        if files.len() == 1
                                            && files[0]
                                                .extension()
                                                .and_then(|e| e.to_str())
                                                .is_some_and(|s| s.eq_ignore_ascii_case("petpack"))
                                        {
                                            let src = &files[0];
                                            if let PackLoadOutcome::Loaded(pack) =
                                                load_petpack_or_fallback(src)
                                            {
                                                let out_dir = logging::resolve_data_dir().join("packs");
                                                let _ = fs::create_dir_all(&out_dir);
                                                let safe_id: String = pack
                                                    .manifest
                                                    .pack
                                                    .id
                                                    .chars()
                                                    .filter(|c| {
                                                        c.is_ascii_alphanumeric()
                                                            || *c == '-'
                                                            || *c == '_'
                                                    })
                                                    .collect();
                                                let safe_id = if safe_id.is_empty() {
                                                    "imported-pack".to_string()
                                                } else {
                                                    safe_id
                                                };
                                                let out_file =
                                                    out_dir.join(format!("{safe_id}.petpack"));
                                                let same_file = fs::canonicalize(src).ok().is_some()
                                                    && fs::canonicalize(src).ok()
                                                        == fs::canonicalize(&out_file).ok();
                                                let copy_ok = same_file
                                                    || fs::copy(src, &out_file).is_ok();
                                                if copy_ok {
                                                    let pack_id = pack.manifest.pack.id.clone();
                                                    let pack_name = pack.manifest.pack.name.clone();
                                                    state.config.active_pack_path = Some(
                                                        out_file.to_string_lossy().into_owned(),
                                                    );
                                                    state.reload_packs();
                                                    let target_idx = state
                                                        .pets
                                                        .iter()
                                                        .position(|p| {
                                                            p.window.hwnd().0 as isize == dh
                                                        })
                                                        .or_else(|| {
                                                            (!state.pets.is_empty()).then_some(0)
                                                        });
                                                    if let Some(idx) = target_idx {
                                                        let pet = &mut state.pets[idx];
                                                        let pid = pet.profile.id.clone();
                                                        pet.profile.pack_id = pack_id.clone();
                                                        pet.profile.name = pack_name.clone();
                                                        if let Some(cfg_pet) = state
                                                            .config
                                                            .pets
                                                            .iter_mut()
                                                            .find(|p| p.id == pid)
                                                        {
                                                            cfg_pet.pack_id = pack_id;
                                                            cfg_pet.name = pack_name;
                                                        }
                                                    }
                                                    state.celebrate_remaining = 1.6;
                                                    state.save_config();
                                                    state.set_timer_interval(33);
                                                    continue;
                                                }
                                            }
                                        }
                                        let category = DropCategory::classify(&files);
                                        state.held_item = Some(match category {
                                            DropCategory::Image => HeldItemKind::Image,
                                            DropCategory::Video => HeldItemKind::Video,
                                            DropCategory::Folder => HeldItemKind::Folder,
                                            DropCategory::Document => HeldItemKind::Document,
                                        });
                                        state.held_thumb = if category == DropCategory::Image {
                                            files
                                                .first()
                                                .and_then(|p| load_mini_thumbnail(p, 32))
                                                .map(|(w, h, rgba)| HeldThumbnail {
                                                    width: w,
                                                    height: h,
                                                    rgba,
                                                })
                                        } else {
                                            None
                                        };
                                        let ai_enabled = state.config.ai.enabled;
                                        state.pending_drop = Some(PendingDropContext {
                                            files,
                                            text,
                                            category,
                                        });
                                        if let Some(arc) = state.arc_menu.as_mut() {
                                            arc.show(screen_x, screen_y, category, ai_enabled);
                                        }
                                    }
                                }
                            }
                            handled = true;
                        }
                        WM_PILL_ACTION => {
                            match wparam.0 {
                                1 => {
                                    let id = lparam.0 as u64;
                                    if state.recycle_queue.cancel(id) {
                                        tracing::info!("Delayed recycle #{id} cancelled by Undo");
                                    }
                                    if let Some(pill) = state.pill.as_ref() {
                                        pill.hide();
                                    }
                                }
                                2 => {
                                    if let Some(txt) = FloatingPill::take_last_text() {
                                        let _ = write_clipboard_text(&txt);
                                    }
                                    if let Some(pill) = state.pill.as_ref() {
                                        pill.hide();
                                    }
                                }
                                4 => {
                                    if let Some(plan) = state.pending_folder_plan.take() {
                                        let count = plan.moves.len();
                                        let tx = state.notice_tx.clone();
                                        let wake_raw = state.host_hwnd.0 as isize;
                                        state.active_job = Some(ActiveJobKind::Organizing);
                                        state.set_timer_interval(22);
                                        spawn_organize_job(plan, move |res| {
                                            let notice = match res {
                                                Ok(manifest) => AsyncNotice::OrganizeDone { manifest, count },
                                                Err(e) => AsyncNotice::JobToast(format!("Organize gagal: {e}")),
                                            };
                                            let _ = tx.send(notice);
                                            unsafe {
                                                let _ = PostMessageW(
                                                    HWND(wake_raw as *mut core::ffi::c_void),
                                                    WM_ASYNC_NOTICE,
                                                    WPARAM(0),
                                                    LPARAM(0),
                                                );
                                            }
                                        });
                                    }
                                    if let Some(pill) = state.pill.as_ref() {
                                        pill.hide();
                                    }
                                }
                                5 => {
                                    if let Some(manifest) = state.last_organize_manifest.take() {
                                        let msg = match undo_folder_organization(&manifest) {
                                            Ok(n) => format!("Undo selesai: {n} file dikembalikan"),
                                            Err(e) => format!("Undo gagal: {e}"),
                                        };
                                        state.show_pill_near_primary(msg, "OK", PillActionKind::Dismiss);
                                    }
                                }
                                6 => {
                                    if let Some((img_path, txt)) = state.last_ocr_result.take() {
                                        let msg = match save_ocr_text_sidecar(&img_path, &txt) {
                                            Ok(out) => format!(
                                                "Disimpan: {}",
                                                out.file_name()
                                                    .map(|s| s.to_string_lossy().into_owned())
                                                    .unwrap_or_default()
                                            ),
                                            Err(e) => format!("Gagal simpan TXT: {e}"),
                                        };
                                        state.show_pill_near_primary(msg, "OK", PillActionKind::Dismiss);
                                    }
                                }
                                _ => {
                                    if let Some(pill) = state.pill.as_ref() {
                                        pill.hide();
                                    }
                                }
                            }
                            handled = true;
                        }
                        WM_HOTKEY if wparam.0 as i32 == HOTKEY_TOGGLE_HIDE_ID => {
                            state.toggle_visible();
                            handled = true;
                        }
                        WM_HOTKEY if wparam.0 as i32 == HOTKEY_AI_ACTION_ID => {
                            if state.config.ai.enabled {
                                if let Some(text) = read_clipboard_text() {
                                    state.dispatch_ai_from_text(AiAction::Explain, text);
                                }
                            }
                            handled = true;
                        }
                        WM_DISPLAYCHANGE => {
                            state.handle_display_change();
                            handled = true;
                        }
                        WM_TRAY_ICON => {
                            let event = (lparam.0 & 0xFFFF) as u32;
                            if event == WM_RBUTTONUP || event == WM_CONTEXTMENU {
                                let candidates = enumerate_dock_candidates(hwnd);
                                menu_ctx = Some(TrayMenuCtx {
                                    visible: !state.user_hidden,
                                    ghost_mode: state.config.ghost_mode,
                                    exclude_from_capture: state.config.exclude_from_capture,
                                    muted: state.foley.is_muted(),
                                    active_dock: state
                                        .dock_tracker
                                        .custom_process()
                                        .map(|s| s.to_string()),
                                    candidates,
                                });
                                handled = true;
                            } else if event == WM_LBUTTONDBLCLK {
                                state.open_settings_studio();
                                handled = true;
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    });

    if let Some(ctx) = menu_ctx {
        if let Some(cmd) = show_context_menu(
            hwnd,
            ctx.visible,
            ctx.ghost_mode,
            ctx.exclude_from_capture,
            ctx.muted,
            ctx.active_dock.as_deref(),
            &ctx.candidates,
        ) {
            DAEMON_STATE.with(|slot| {
                if let Ok(mut guard) = slot.try_borrow_mut() {
                    if let Some(state) = guard.as_mut() {
                        match cmd {
                            TrayCommand::OpenSettings => state.open_settings_studio(),
                            TrayCommand::ToggleVisible => state.toggle_visible(),
                            TrayCommand::ToggleGhostMode => {
                                state.config.ghost_mode = !state.config.ghost_mode;
                                state.save_config();
                                state.set_timer_interval(33);
                            }
                            TrayCommand::ToggleScreenSharePrivacy => {
                                state.set_screen_share_privacy(!state.config.exclude_from_capture)
                            }
                            TrayCommand::ToggleMute => state.set_muted(!state.foley.is_muted()),
                            TrayCommand::RecallPet => state.recall_all(),
                            TrayCommand::SelectDockAuto => {
                                state.dock_tracker.set_auto();
                                state.config.target_dock_process = None;
                                state.save_config();
                            }
                            TrayCommand::SelectDock { hwnd, process_name } => {
                                state.dock_tracker.set_custom_target(hwnd, process_name.clone());
                                state.config.target_dock_process = Some(process_name);
                                state.save_config();
                            }
                            TrayCommand::Exit => {
                                state.save_config();
                                let _ = PostMessageW(hwnd, WM_DESTROY, WPARAM(0), LPARAM(0));
                            }
                        }
                    }
                }
            });
        }
    }

    if handled {
        LRESULT(0)
    } else {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

fn main() {
    if std::env::args().any(|arg| arg == "--smoke-test") {
        attach_parent_console();
        std::process::exit(smoke_test::run());
    }

    let data_dir = logging::resolve_data_dir();
    let _log_guard = logging::init(&data_dir).ok();
    tracing::info!("Starting pet-daemon v1.2.0 (Noctis)");

    let msg_activate_instance =
        unsafe { RegisterWindowMessageW(w!("PetCompanion_ActivateInstance")) };
    let msg_taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };

    let instance_guard = match SingleInstanceGuard::acquire(SINGLE_INSTANCE_MUTEX) {
        Ok(guard) => guard,
        Err(err) => {
            tracing::error!("Failed to acquire single-instance mutex: {err}");
            std::process::exit(1);
        }
    };
    if !instance_guard.is_primary() {
        tracing::info!("Existing instance detected; signaling settings open and exiting");
        if msg_activate_instance != 0 {
            unsafe {
                let _ = PostMessageW(HWND_BROADCAST, msg_activate_instance, WPARAM(0), LPARAM(0));
            }
        }
        return;
    }

    enable_per_monitor_v2_dpi();
    let _ole_guard = OleRuntimeGuard::init();

    let config_path = data_dir.join("config.toml");
    let mut config = load_or_init_config(&config_path);
    let (pack_paths, installed_packs) = discover_pack_catalog(&data_dir);
    let mut pack_cache: HashMap<String, Arc<SpriteSheetPack>> = HashMap::new();
    if config.active_pack_path.is_none() {
        if let Ok(exe_path) = std::env::current_exe() {
            if let Some(dir) = exe_path.parent() {
                let default_assets = dir.join("assets").join("default-pet");
                if let Ok(entries) = fs::read_dir(&default_assets) {
                    for entry in entries.flatten() {
                        let path = entry.path();
                        if path.extension().and_then(|e| e.to_str()).is_some_and(|s| s.eq_ignore_ascii_case("petpack")) {
                            if let PackLoadOutcome::Loaded(_) = load_petpack_or_fallback(&path) {
                                tracing::info!("Auto-loaded default pet pack from {:?}", path);
                                config.active_pack_path = Some(path.display().to_string());
                                break;
                            }
                        }
                    }
                }
            }
        }
    }

    let host_hwnd = match create_host_window() {
        Ok(h) => h,
        Err(err) => {
            tracing::error!("Failed to create host message window: {err}");
            std::process::exit(1);
        }
    };

    let (drop_tx, drop_rx) = mpsc::channel::<DropEvent>();
    let (webhook_tx, webhook_rx) = mpsc::channel::<WebhookAction>();
    let (notice_tx, notice_rx) = mpsc::channel::<AsyncNotice>();
    let pill = FloatingPill::new(host_hwnd, WM_PILL_ACTION).ok();
    let arc_menu = GlassArcMenu::new(host_hwnd, WM_ARC_ACTION).ok();

    let monitors = enumerate_monitors();
    let initial_dpi = monitors
        .iter()
        .find(|m| m.is_primary)
        .or_else(|| monitors.first())
        .map(|m| m.dpi_x)
        .unwrap_or(96);

    let mut pets = Vec::new();
    for (idx, profile) in config.pets.iter().take(MAX_ACTIVE_PETS).cloned().enumerate() {
        let base_px = physical_canvas_size(config.logical_size, initial_dpi);
        let (sx, sy) = primary_corner_pos(&monitors, base_px, base_px, idx);
        // Lazy-load ONLY packs referenced by active spawned pets.
        let effective_id = if pack_paths.contains_key(&profile.pack_id) {
            profile.pack_id.as_str()
        } else if profile.pack_id == "cyber-neko-indigo" && pack_paths.contains_key("noctis") {
            "noctis"
        } else {
            ""
        };
        if !effective_id.is_empty() && !pack_cache.contains_key(effective_id) {
            if let Some(path) = pack_paths.get(effective_id) {
                if let Some(loaded) = load_sprite_pack_from_path(path) {
                    pack_cache.insert(effective_id.to_string(), Arc::new(loaded));
                }
            }
        }
        let sprite_pack = DaemonState::resolve_sprite_pack(&pack_cache, &profile.pack_id);
        match PetEntity::spawn(
            profile,
            &config,
            sx,
            sy,
            initial_dpi,
            (idx as u64 + 1) * 7919,
            host_hwnd,
            drop_tx.clone(),
            sprite_pack.as_deref(),
        ) {
            Ok(mut entity) => {
                entity.window.set_visible(true);
                pets.push(entity);
            }
            Err(err) => tracing::error!("Failed to spawn pet #{idx}: {err}"),
        }
    }
    if pets.is_empty() {
        tracing::error!("No pet entities could be spawned");
        unsafe {
            let _ = DestroyWindow(host_hwnd);
        }
        std::process::exit(1);
    }

    if let Err(err) = register_toggle_hide_hotkey(host_hwnd) {
        tracing::warn!("Could not register Ctrl+Shift+H hotkey: {err}");
    }

    let _fg_hook = OutOfContextWinEventHook::install(
        EVENT_SYSTEM_FOREGROUND,
        EVENT_SYSTEM_FOREGROUND,
        win_event_callback,
    );
    let _loc_hook = OutOfContextWinEventHook::install(
        EVENT_OBJECT_LOCATIONCHANGE,
        EVENT_OBJECT_LOCATIONCHANGE,
        win_event_callback,
    );
    let _min_hook = OutOfContextWinEventHook::install(
        EVENT_SYSTEM_MINIMIZESTART,
        EVENT_SYSTEM_MINIMIZEEND,
        win_event_callback,
    );

    let (ipc_tx, ipc_rx) = mpsc::channel::<IpcCommand>();
    let ipc_tx_shared = Arc::new(Mutex::new(ipc_tx));
    let host_hwnd_raw = host_hwnd.0 as isize;
    let ipc_handler: RequestHandler = Arc::new(move |_client_pid, env| {
        if env.msg_type == "ping" {
            return IpcEnvelope::ok("pong", serde_json::json!({ "ok": true }));
        }
        let (reply_tx, reply_rx) = mpsc::channel();
        if let Ok(tx) = ipc_tx_shared.lock() {
            if tx.send(IpcCommand { env, reply_tx }).is_ok() {
                unsafe {
                    let _ = PostMessageW(
                        HWND(host_hwnd_raw as *mut core::ffi::c_void),
                        WM_IPC_WAKE,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
                if let Ok(reply) = reply_rx.recv_timeout(std::time::Duration::from_secs(3)) {
                    return reply;
                }
            }
        }
        IpcEnvelope::err("daemon UI thread timed out handling IPC request")
    });

    let _ipc_server = match NamedPipeServer::start(PIPE_NAME, ipc_handler) {
        Ok(srv) => Some(srv),
        Err(err) => {
            tracing::warn!("Failed to start Named Pipe server {PIPE_NAME}: {err}");
            None
        }
    };

    let tray = TrayIcon::new(host_hwnd, "Ambient Desktop Pet Companion");
    let dock_tracker = DockTracker::new(config.target_dock_process.clone());
    let bounds = WorldBounds::new(monitors);
    let audio_monitor = AudioMonitor::start();
    let foley = MicroFoleyPlayer::new(config.muted, config.volume);
    let next_pet_seq = pets.len() as u64;

    unsafe {
        let _ = SetTimer(host_hwnd, TIMER_TICK_ID, INITIAL_TIMER_MS, None);
    }

    let initial_pomo_secs = (config.pomodoro.focus_minutes.max(1) * 60) as f32;
    DAEMON_STATE.with(|slot| {
        let mut state = DaemonState {
            host_hwnd,
            config,
            config_path,
            pets,
            bounds,
            dock_tracker,
            window_tracker: ActiveWindowTracker::default(),
            virtual_desktop: VirtualDesktopPolicy::new(),
            audio_monitor,
            foley,
            tray: Some(tray),
            ipc_rx,
            drop_tx,
            drop_rx,
            webhook_tx,
            webhook_rx,
            notice_tx,
            notice_rx,
            webhook_server: None,
            recycle_queue: DelayedRecycleQueue::new(),
            pill,
            arc_menu,
            speech_bubble: SpeechBubble::new().ok(),
            quick_menu: GlassQuickMenu::new(host_hwnd, WM_QUICK_MENU_ACTION).ok(),
            audio_peak_ema: 0.0,
            audio_bass_env: 0.0,
            beat_cooldown: 0.0,
            auto_placement_target: "top_right".to_string(),
            auto_placement_pending: None,
            manual_drag_pause_until: None,
            any_was_dragging: false,
            lyrics: LyricsManager::default(),
            last_lyric_track_key: String::new(),
            last_lyric_text: String::new(),
            user_bubble_until: None,
            last_bubble_at: None,
            bubble_pet_idx: 0,
            quick_menu_pet_idx: 0,
            pending_drop: None,
            pending_folder_plan: None,
            last_organize_manifest: None,
            last_ocr_result: None,
            active_job: None,
            action_phase: 0.0,
            held_item: None,
            held_thumb: None,
            ai_hotkey_active: false,
            pomodoro_running: false,
            pomodoro_is_break: false,
            pomodoro_remaining_secs: initial_pomo_secs,
            active_streak_secs: 0.0,
            wellness_nudge_active: false,
            celebrate_remaining: 0.0,
            onboarding_waiting_landing: false,
            onboarding_pill_remaining: 0.0,
            last_pill_sec: 0,
            last_tick: Instant::now(),
            last_milestone_save: Instant::now(),
            timer_interval_ms: INITIAL_TIMER_MS,
            user_hidden: false,
            stealth_hidden: false,
            last_cursor: None,
            msg_taskbar_created,
            msg_activate_instance,
            next_pet_seq,
            pack_paths,
            pack_cache,
            installed_packs,
        };
        state.sync_ai_hotkey();
        state.sync_webhook_server();
        state.config.run_at_startup = is_run_at_startup_enabled();
        if !state.config.onboarding_completed {
            state.run_onboarding_welcome();
        }
        *slot.borrow_mut() = Some(state);
    });

    let mut msg = MSG::default();
    unsafe {
        loop {
            // GetMessageW returns -1 on error; BOOL(-1).as_bool() is true,
            // which would busy-loop dispatching a stale MSG.
            let ret = GetMessageW(&mut msg, None, 0, 0).0;
            if ret <= 0 {
                break;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    DAEMON_STATE.with(|slot| {
        if let Some(state) = slot.borrow_mut().take() {
            state.save_config();
            drop(state);
        }
    });
    unsafe {
        let _ = DestroyWindow(host_hwnd);
    }
    tracing::info!("pet-daemon exited cleanly");
}

fn discover_pack_catalog(
    data_dir: &Path,
) -> (HashMap<String, PathBuf>, Vec<InstalledPackInfo>) {
    let mut paths_map: HashMap<String, PathBuf> = HashMap::new();
    let mut list: Vec<InstalledPackInfo> = Vec::new();
    let mut scan_dirs: Vec<(PathBuf, bool)> = Vec::new();

    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(dir) = exe_path.parent() {
            scan_dirs.push((dir.join("assets").join("default-pet"), true));
            scan_dirs.push((dir.join("assets").join("packs"), true));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        scan_dirs.push((cwd.join("assets").join("default-pet"), true));
        scan_dirs.push((cwd.join("assets").join("packs"), true));
    }
    scan_dirs.push((data_dir.join("packs"), false));

    for (dir, is_builtin) in scan_dirs {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case("petpack"))
            })
            .collect();
        paths.sort();

        for path in paths {
            match load_petpack_or_fallback(&path) {
                PackLoadOutcome::Loaded(pack) => {
                    let id = pack.manifest.pack.id.clone();
                    if paths_map.contains_key(&id) {
                        continue;
                    }
                    if pack.manifest.pack.render_mode == RenderMode::SpriteSheet {
                        let preview_data_url = pack
                            .assets
                            .get("preview.png")
                            .or_else(|| pack.assets.get("sprites/idle.png"))
                            .and_then(|bytes| encode_preview_thumbnail_data_url(bytes, 64));
                        tracing::info!("Indexed sprite pack '{}' (lazy) from {:?}", id, path);
                        paths_map.insert(id.clone(), path);
                        list.push(InstalledPackInfo {
                            id,
                            name: pack.manifest.pack.name.clone(),
                            author: pack.manifest.pack.author.clone(),
                            description: pack.manifest.pack.description.clone(),
                            accent_hex: pack.manifest.canvas.rim_outline_color.clone(),
                            is_builtin,
                            preview_data_url,
                        });
                    }
                }
                PackLoadOutcome::FallbackDefault { reason } => {
                    tracing::warn!("Rejected .petpack {:?}: {reason}", path);
                }
            }
        }
    }

    list.sort_by_key(|p| match p.id.as_str() {
        "noctis" => (0, p.name.clone()),
        "selene" => (1, p.name.clone()),
        _ if p.is_builtin => (2, p.name.clone()),
        _ => (3, p.name.clone()),
    });

    (paths_map, list)
}

fn load_sprite_pack_from_path(path: &Path) -> Option<SpriteSheetPack> {
    match load_petpack_or_fallback(path) {
        PackLoadOutcome::Loaded(pack) => match decode_loaded_sprite_pack(&pack) {
            Ok(sp) => {
                tracing::info!(
                    "Lazy-loaded sprite pack '{}' ({} states, {} unique textures) from {:?}",
                    pack.manifest.pack.id,
                    sp.sprite_count(),
                    sp.unique_texture_count(),
                    path
                );
                Some(sp)
            }
            Err(err) => {
                tracing::warn!("Failed to decode sprite pack {:?}: {err}", path);
                None
            }
        },
        PackLoadOutcome::FallbackDefault { reason } => {
            tracing::warn!("Rejected .petpack {:?}: {reason}", path);
            None
        }
    }
}

fn decode_loaded_sprite_pack(pack: &LoadedPetPack) -> Result<SpriteSheetPack, String> {
    let mut state_paths: Vec<(String, String)> = Vec::new();
    for (state_name, spec) in &pack.manifest.states {
        if let Some(body_path) = spec.body.as_deref() {
            state_paths.push((state_name.clone(), body_path.to_string()));
        }
    }
    if state_paths.is_empty() && pack.assets.contains_key("preview.png") {
        state_paths.push(("idle".to_string(), "preview.png".to_string()));
    }
    SpriteSheetPack::from_manifest_assets(
        pack.manifest.pack.id.clone(),
        pack.manifest.canvas.auto_flip_x,
        &state_paths,
        &pack.assets,
    )
}

fn pose_family(state_key: &str) -> &str {
    match state_key {
        "walk_1" | "walk_2" | "walk_3" | "walk_4" => "walk",
        "idle" | "idle_blink" => "idle",
        "climb_1" | "climb_2" => "climb",
        other => other,
    }
}

#[allow(clippy::too_many_arguments)]
fn map_state_to_sprite_key(
    state: PetState,
    active_job: Option<ActiveJobKind>,
    has_held_item: bool,
    is_coding: bool,
    _glasses: bool,
    is_blinking: bool,
    vy: f32,
    is_drag_swinging: bool,
    walk_frame_idx: u32,
    climb_frame_two: bool,
) -> &'static str {
    if let Some(job) = active_job {
        return match job {
            ActiveJobKind::Compressing => "compress_stomp",
            ActiveJobKind::Zipping | ActiveJobKind::ScanningOcr | ActiveJobKind::Organizing => {
                "holding"
            }
        };
    }
    match state {
        PetState::FileDropHover => "holding",
        PetState::Compressing => "compress_stomp",
        PetState::Zipping | PetState::ScanningOcr | PetState::Organizing => "holding",
        PetState::CoyoteShock => "coyote_shock",
        PetState::Falling | PetState::Thrown => {
            if vy < -80.0 {
                "jump"
            } else {
                "coyote_shock"
            }
        }
        PetState::LandSquish => "land_squish",
        PetState::Celebrate => "celebrate",
        PetState::Dragged => {
            if is_drag_swinging {
                "drag_swing"
            } else {
                "dragged"
            }
        }
        PetState::VibingMusic => "vibing_music",
        PetState::BeingPetted => "petted",
        PetState::Greeting => "wave",
        PetState::Stretch => "stretch",
        PetState::WallClimb => {
            if climb_frame_two {
                "climb_2"
            } else {
                "climb_1"
            }
        }
        PetState::EdgePeek => "peek",
        PetState::PerchOnWindow => "perch",
        PetState::Nap => "sleep",
        PetState::Wander => match walk_frame_idx % 4 {
            0 => "walk_1",
            1 => "walk_2",
            2 => "walk_3",
            _ => "walk_4",
        },
        PetState::Idle if is_blinking => "idle_blink",
        PetState::Idle if is_coding => "coding_buddy",
        _ if has_held_item => "holding",
        _ => "idle",
    }
}

fn resolve_auto_placement_mode(
    monitor_height: f32,
    work_height: f32,
    work_y: f32,
    canvas_size: f32,
    base_perch: Option<FloorSurface>,
) -> &'static str {
    if let Some(p) = base_perch {
        if p.top >= work_y + canvas_size * 0.65 && (p.right - p.left) >= canvas_size * 1.1 {
            return "window_perch";
        }
    }
    if (monitor_height - work_height).abs() < 8.0 {
        "top_right"
    } else {
        "bottom_right"
    }
}

fn compute_placement_shelf(
    mode: &str,
    primary_work: (f32, f32, f32, f32),
    canvas_size: f32,
    pet_count: usize,
    base_perch: Option<FloorSurface>,
) -> Option<FloorSurface> {
    let (wx, wy, ww, wh) = primary_work;
    let wr = wx + ww;
    let wb = wy + wh;
    let zone_w = (360.0_f32)
        .max(pet_count.max(1) as f32 * canvas_size * 1.15)
        .min((ww - 16.0).max(canvas_size));
    let top_shelf_y = wy + canvas_size + 12.0;

    match mode {
        "top_right" => Some(FloorSurface {
            left: (wr - zone_w).max(wx + 8.0),
            right: wr - 8.0,
            top: top_shelf_y,
            active: true,
        }),
        "top_left" => Some(FloorSurface {
            left: wx + 8.0,
            right: (wx + 8.0 + zone_w).min(wr - 8.0),
            top: top_shelf_y,
            active: true,
        }),
        "bottom_right" => Some(FloorSurface {
            left: (wr - zone_w).max(wx + 8.0),
            right: wr - 8.0,
            top: wb,
            active: true,
        }),
        "window_perch" => {
            if let Some(p) = base_perch {
                if p.top >= wy + canvas_size * 0.65 && (p.right - p.left) >= canvas_size * 1.1 {
                    return Some(p);
                }
            }
            Some(FloorSurface {
                left: (wr - zone_w).max(wx + 8.0),
                right: wr - 8.0,
                top: top_shelf_y,
                active: true,
            })
        }
        _ => None,
    }
}

fn compute_personal_space_vx(
    my_cx: f32,
    my_cy: f32,
    idx: usize,
    others: &[(f32, f32, f32, bool)],
    min_sep: f32,
) -> f32 {
    let mut push = 0.0_f32;
    for (j, &(ox, oy, osize, ogrounded)) in others.iter().enumerate() {
        if j == idx || !ogrounded {
            continue;
        }
        let ocx = ox + osize * 0.5;
        let ocy = oy + osize * 0.5;
        if (my_cy - ocy).abs() >= min_sep * 0.7 {
            continue;
        }
        let dx = my_cx - ocx;
        if dx.abs() < min_sep {
            let dir = if dx.abs() < 1.0 {
                if idx < j { -1.0 } else { 1.0 }
            } else {
                dx.signum()
            };
            push += dir * 44.0;
        }
    }
    push.clamp(-88.0, 88.0)
}

fn compute_cursor_dodge_vx(
    my_cx: f32,
    my_cy: f32,
    cursor_x: f32,
    cursor_y: f32,
    approach_speed: f32,
) -> f32 {
    if approach_speed <= 320.0 {
        return 0.0;
    }
    let dx = my_cx - cursor_x;
    let dy = my_cy - cursor_y;
    let dist = (dx * dx + dy * dy).sqrt();
    if dist < 92.0 {
        let dir = if dx.abs() < 1.0 { 1.0 } else { dx.signum() };
        dir * 115.0
    } else {
        0.0
    }
}

#[cfg(test)]
mod placement_tests {
    use super::*;

    #[test]
    fn compute_placement_shelf_supports_corners_and_perch_fallback() {
        let work = (0.0, 0.0, 1920.0, 1080.0);
        assert!(compute_placement_shelf("bottom_floor", work, 160.0, 2, None).is_none());

        let tr = compute_placement_shelf("top_right", work, 160.0, 2, None).expect("top_right");
        assert!(tr.right <= 1912.0);
        assert!((tr.top - 172.0).abs() < 0.01);

        let tl = compute_placement_shelf("top_left", work, 160.0, 2, None).expect("top_left");
        assert!((tl.left - 8.0).abs() < 0.01);

        let br =
            compute_placement_shelf("bottom_right", work, 160.0, 2, None).expect("bottom_right");
        assert!((br.top - 1080.0).abs() < 0.01);

        let valid_win = FloorSurface {
            left: 200.0,
            right: 900.0,
            top: 260.0,
            active: true,
        };
        assert_eq!(
            compute_placement_shelf("window_perch", work, 160.0, 2, Some(valid_win)),
            Some(valid_win)
        );
        // Falls back to top_right when active window is near top edge (maximized).
        let max_win = FloorSurface {
            left: 0.0,
            right: 1920.0,
            top: 0.0,
            active: true,
        };
        assert_eq!(
            compute_placement_shelf("window_perch", work, 160.0, 2, Some(max_win)),
            Some(tr)
        );
    }

    #[test]
    fn personal_space_separates_overlapping_grounded_pets() {
        let pets = vec![(500.0, 900.0, 160.0, true), (500.0, 900.0, 160.0, true)];
        let v0 = compute_personal_space_vx(580.0, 980.0, 0, &pets, 115.0);
        let v1 = compute_personal_space_vx(580.0, 980.0, 1, &pets, 115.0);
        assert!(v0 < 0.0);
        assert!(v1 > 0.0);
    }

    #[test]
    fn cursor_dodge_triggers_only_on_fast_close_approach() {
        assert_eq!(compute_cursor_dodge_vx(500.0, 500.0, 470.0, 500.0, 100.0), 0.0);
        assert_eq!(compute_cursor_dodge_vx(500.0, 500.0, 300.0, 500.0, 500.0), 0.0);
        assert!(compute_cursor_dodge_vx(500.0, 500.0, 470.0, 500.0, 450.0) > 0.0);
    }

    #[test]
    fn resolve_auto_placement_prefers_perch_then_top_right_on_autohide() {
        let valid_win = FloorSurface {
            left: 200.0,
            right: 900.0,
            top: 260.0,
            active: true,
        };
        assert_eq!(
            resolve_auto_placement_mode(1080.0, 1080.0, 0.0, 160.0, Some(valid_win)),
            "window_perch"
        );
        // Auto-hide taskbar + no valid perch -> top_right
        assert_eq!(
            resolve_auto_placement_mode(1080.0, 1080.0, 0.0, 160.0, None),
            "top_right"
        );
        // Persistent taskbar + no valid perch -> bottom_right
        assert_eq!(
            resolve_auto_placement_mode(1080.0, 1032.0, 0.0, 160.0, None),
            "bottom_right"
        );
    }
}
