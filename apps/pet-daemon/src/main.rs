#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod logging;
mod smoke_test;

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Instant;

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
use pet_fsm::{ActiveJobKind, FsmInput, PetFsm, PetState};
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
    ActionAnim, HeldItemKind, HeldThumbnail, PetCanvas, RenderPose, SpriteSheetPack,
};
use pet_win32::{
    atomic_write_file, attach_parent_console, classify_foreground_app, decode_arc_action,
    delete_secret, enable_per_monitor_v2_dpi, enumerate_dock_candidates, enumerate_monitors,
    has_secret, is_fullscreen_app_active, is_portable_mode, is_reduced_motion_enabled,
    is_run_at_startup_enabled, move_to_recycle_bin, query_power_status, read_clipboard_text,
    read_secret, register_ai_hotkey, register_toggle_hide_hotkey, set_run_at_startup,
    show_context_menu, store_secret, unregister_ai_hotkey, unregister_toggle_hide_hotkey, user_idle_seconds, window_dpi,
    working_set_bytes, write_clipboard_text, ActiveWindowTracker, ArcAction, AudioMonitor,
    DelayedRecycleQueue, DockCandidate, DockTracker, DropCategory, DropEvent,
    DropTargetRegistration, FloatingPill, FoleySound, GlassArcMenu, MicroFoleyPlayer,
    OleRuntimeGuard, OutOfContextWinEventHook, PetWindow, PillActionKind, SingleInstanceGuard,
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
        for (idx, pet) in self.pets.iter_mut().enumerate() {
            let size = pet.canvas.width() as i32;
            let (x, y) = if let Some(ref m) = primary {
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
            None => {
                let t = generate_webhook_token();
                let _ = store_secret(CRED_TARGET_WEBHOOK_TOKEN, &t);
                t
            }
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

    fn process_webhook_queue(&mut self) {
        while let Ok(action) = self.webhook_rx.try_recv() {
            match action {
                WebhookAction::Celebrate => self.trigger_celebrate(),
                WebhookAction::Alert => {
                    self.foley.play(FoleySound::ShockBlip);
                    self.show_pill_near_primary(
                        "Webhook Alert diterima!".to_string(),
                        "OK",
                        PillActionKind::Dismiss,
                    );
                }
                WebhookAction::PomodoroStart => self.trigger_pomodoro("start"),
                WebhookAction::PomodoroPause => self.trigger_pomodoro("pause"),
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
                let input = ctx
                    .text
                    .or_else(read_clipboard_text)
                    .unwrap_or_else(|| {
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
                    if let Ok(zones) = serde_json::from_value::<Vec<NoFlyZone>>(raw_zones.clone()) {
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
                    self.config.pomodoro.focus_minutes = (fm as u32).clamp(1, 120);
                    if !self.pomodoro_running && !self.pomodoro_is_break {
                        self.pomodoro_remaining_secs = (self.config.pomodoro.focus_minutes * 60) as f32;
                    }
                    self.save_config();
                }
                if let Some(bm) = env.payload.get("break_minutes").and_then(|v| v.as_u64()) {
                    self.config.pomodoro.break_minutes = (bm as u32).clamp(1, 60);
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
                    self.config.wellness.interval_minutes = (mins as u32).clamp(15, 240);
                }
                self.save_config();
                self.telemetry_envelope()
            }
            "converter.update" => {
                if let Some(fmt) = env.payload.get("default_format").and_then(|v| v.as_str()) {
                    self.config.converter.default_format = fmt.to_ascii_lowercase();
                }
                if let Some(mw) = env.payload.get("max_width").and_then(|v| v.as_u64()) {
                    self.config.converter.max_width = mw as u32;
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
                    self.config.webhook.port = (port as u16).max(1024);
                }
                self.sync_webhook_server();
                self.save_config();
                self.telemetry_envelope()
            }
            "webhook.rotate_token" => {
                let token = generate_webhook_token();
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
                    if let Ok(rules) = serde_json::from_value::<Vec<RuleEntry>>(raw_rules.clone()) {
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
                            self.config.active_pack_path = Some(path_str.to_string());
                            self.save_config();
                            self.reload_packs();
                            IpcEnvelope::ok("pack.imported", serde_json::json!({ "id": pack.manifest.pack.id, "path": path_str }))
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

        // Pre-snapshot centers for multi-pet Greeting & Totem Stack detection.
        let pet_snapshots: Vec<(f32, f32, f32, bool)> = self
            .pets
            .iter()
            .map(|p| (p.physics.x, p.physics.y, p.canvas.width() as f32, p.physics.grounded))
            .collect();

        let mut fastest_interval_ms = 250_u32;
        let mut any_stealth_hide = false;
        let mut total_dist_delta = 0.0_f64;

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
            let cursor_on_body = local_cursor.is_some_and(|(lx, ly)| pet.canvas.is_hit(lx, ly));

            let step = if fullscreen_active && !suppress_stealth || self.stealth_hidden {
                None
            } else {
                Some(pet.physics.step(
                    raw_dt,
                    canvas_size,
                    &self.bounds,
                    dock_floor,
                    perch_floor,
                    pet.dragging,
                ))
            };

            let clamped_dt = step.map(|s| s.clamped_dt).unwrap_or(raw_dt.clamp(0.0, 0.05));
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
            let allow_playful_autonomy = self.config.preset != "deep_focus" && !in_no_fly;

            let fsm_out = pet.fsm.tick(FsmInput {
                dt: clamped_dt,
                grounded,
                in_coyote_shock: in_coyote,
                speed: pet.physics.speed(),
                dragging: pet.dragging,
                just_thrown: pet.just_thrown,
                cursor_on_body,
                file_drop_hover: pet.file_drop_hover,
                active_job: self.active_job,
                cursor_delta_x,
                cursor_delta_y,
                perched_on_window: pet.physics.perched_on_window,
                reduced_motion,
                fullscreen_active,
                media_playing: audio.smtc_playing || audio.peak > 0.05,
                audio_peak: audio.peak,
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
                match fsm_out.state {
                    PetState::CoyoteShock => self.foley.play(FoleySound::ShockBlip),
                    PetState::BeingPetted => self.foley.play(FoleySound::Purr),
                    _ => {}
                }
                pet.last_state = fsm_out.state;
            }
            if let Some(s) = step {
                if s.landed_impact > 180.0 {
                    self.foley.play(FoleySound::LandSoft);
                }
            }

            if !pet.dragging && grounded && fsm_out.wander_vx.abs() > 0.1 {
                let next_cx = pet.physics.x + fsm_out.wander_vx * clamped_dt + canvas_size * 0.5;
                let next_cy = pet.physics.y + canvas_size * 0.5;
                if is_inside_no_fly_zone(&self.config.no_fly_zones, &self.bounds.monitors, next_cx, next_cy) {
                    pet.fsm.set_facing_right(fsm_out.wander_vx < 0.0);
                    pet.physics.vx = -fsm_out.wander_vx;
                } else {
                    pet.physics.vx = fsm_out.wander_vx;
                }
            }

            if pet.physics.vx < -10.0 {
                pet.fsm.set_facing_right(false);
            } else if pet.physics.vx > 10.0 {
                pet.fsm.set_facing_right(true);
            }

            let (min_x, _, max_x, _) = self.bounds.union_rect();
            if pet.physics.x <= min_x + 2.0 {
                pet.fsm.set_facing_right(true);
            } else if pet.physics.x >= max_x - canvas_size - 2.0 {
                pet.fsm.set_facing_right(false);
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
            if fsm_out.state == PetState::Wander || fsm_out.state == PetState::WallClimb {
                pet.walk_anim_secs += clamped_dt;
            }
            let walk_frame_idx = ((pet.walk_anim_secs / 0.15) as u32) % 4;
            let climb_frame_two = ((pet.walk_anim_secs / 0.22) as u32) % 2 == 1;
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
                show_headphones: fsm_out.show_headphones || pet.profile.headphones,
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
                walk_cycle: fsm_out.walk_cycle,
                drag_tilt,
                accent_rgba,
            };

            let w = pet.canvas.width();
            let h = pet.canvas.height();
            if let Some(sp) = Self::resolve_sprite_pack(&self.pack_cache, &pet.profile.pack_id) {
                let state_key = map_state_to_sprite_key(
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
                pet.canvas.render_sprite_pose(
                    &sp,
                    state_key,
                    &pose,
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
            let master_alpha = (fsm_out.opacity * 255.0).round().clamp(51.0, 255.0) as u8;
            let _ = pet
                .window
                .present_with_alpha(pet.canvas.bgra_pixels(), w, h, pos_arg, master_alpha);

            if pet.dragging || pet.file_drop_hover || (left_btn_down && cursor_on_body) {
                pet.window.set_click_through(false);
            } else {
                pet.window
                    .set_click_through(fsm_out.force_click_through || !cursor_on_body);
            }

            fastest_interval_ms = fastest_interval_ms.min(fsm_out.timer_interval_ms);
        }

        self.last_cursor = cursor_screen;

        if any_stealth_hide {
            if !self.stealth_hidden {
                self.stealth_hidden = true;
                for pet in &mut self.pets {
                    pet.window.set_visible(false);
                }
                tracing::info!("P0 STEALTH_FREEZE entered");
            }
        } else if self.stealth_hidden {
            self.stealth_hidden = false;
            if !self.user_hidden {
                for pet in &mut self.pets {
                    pet.window.set_visible(true);
                }
            }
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
    if clean.len() == 6 {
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
                tracing::warn!("config.toml invalid or unknown schema_version; restoring defaults");
                if let Ok(encoded) = cfg.to_toml_string() {
                    let _ = atomic_write_file(config_path, encoded.as_bytes());
                }
            }
            cfg
        }
        Err(_) => {
            let cfg = AppConfig::default();
            if let Ok(encoded) = cfg.to_toml_string() {
                let _ = atomic_write_file(config_path, encoded.as_bytes());
            }
            cfg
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
    DAEMON_STATE.with(|slot| {
        if let Ok(mut guard) = slot.try_borrow_mut() {
            if let Some(state) = guard.as_mut() {
                if let Some(pet) = state.pets.iter_mut().find(|p| p.window.hwnd() == hwnd) {
                    match msg {
                        WM_LBUTTONDOWN => {
                            if let Some((cx, cy)) = cursor_screen_pos() {
                                pet.dragging = true;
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
                            let snap_floor = state.window_tracker.last_edge().map(|e| FloorSurface {
                                left: e.left,
                                right: e.right,
                                top: e.top,
                                active: true,
                            });
                            let (vx, vy) = pet
                                .physics
                                .release_drag(snap_floor, pet.canvas.width() as f32);
                            pet.just_thrown = (vx * vx + vy * vy).sqrt() > 260.0;
                            handled = true;
                        }
                        WM_DPICHANGED => {
                            let new_dpi = (wparam.0 & 0xFFFF) as u32;
                            let suggested = *(lparam.0 as *const RECT);
                            pet.physics.x = suggested.left as f32;
                            pet.physics.y = suggested.top as f32;
                            pet.last_pos_px = (suggested.left, suggested.top);
                            let sp = DaemonState::resolve_sprite_pack(&state.pack_cache, &pet.profile.pack_id);
                            pet.resize_for_scale(state.config.logical_size, new_dpi, &state.bounds, sp.as_deref());
                            handled = true;
                        }
                        _ => {}
                    }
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
    tracing::info!("Starting pet-daemon v1.1.0 (Noctis)");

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
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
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
                        tracing::info!("Indexed sprite pack '{}' (lazy) from {:?}", id, path);
                        paths_map.insert(id.clone(), path);
                        list.push(InstalledPackInfo {
                            id,
                            name: pack.manifest.pack.name.clone(),
                            author: pack.manifest.pack.author.clone(),
                            description: pack.manifest.pack.description.clone(),
                            accent_hex: pack.manifest.canvas.rim_outline_color.clone(),
                            is_builtin,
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

#[allow(clippy::too_many_arguments)]
fn map_state_to_sprite_key(
    state: PetState,
    active_job: Option<ActiveJobKind>,
    has_held_item: bool,
    is_coding: bool,
    glasses: bool,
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
        PetState::Idle if is_coding || glasses => "coding_buddy",
        _ if has_held_item => "holding",
        _ => "idle",
    }
}
