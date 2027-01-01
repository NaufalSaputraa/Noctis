pub mod action_pill;
pub mod audio;
pub mod clipboard;
pub mod credentials;
pub mod dib;
pub mod dock;
pub mod dpi;
pub mod drop_target;
pub mod foley;
pub mod fs;
pub mod glass_arc;
pub mod hotkey;
pub mod instance;
pub mod metrics;
pub mod quick_menu;
pub mod recycle;
pub mod sensors;
pub mod speech_bubble;
pub mod startup;
pub mod text_render;
pub mod tray;
pub mod virtual_desktop;
pub mod win_event;
pub mod window;
pub mod window_tracker;

pub use action_pill::{show_drop_action_menu, DropMenuAction, FloatingPill, PillActionKind};
pub use audio::{AudioMonitor, AudioSnapshot};
pub use clipboard::{read_clipboard_text, write_clipboard_text};
pub use credentials::{
    delete_secret, has_secret, is_portable_mode, read_secret, store_secret, CRED_TARGET_AI_KEY,
    CRED_TARGET_WEBHOOK_TOKEN, PORTABLE_AI_KEY_ENV,
};
pub use dib::PersistentDib;
pub use dock::{
    enumerate_dock_candidates, is_taskbar_autohide, DockCandidate, DockSurface, DockTracker,
};
pub use dpi::{enable_per_monitor_v2_dpi, enumerate_monitors, window_dpi};
pub use drop_target::{DropEvent, DropTargetRegistration, OleRuntimeGuard};
pub use foley::{FoleySound, MicroFoleyPlayer};
pub use fs::{atomic_write_file, attach_parent_console};
pub use glass_arc::{decode_arc_action, encode_arc_action, ArcAction, DropCategory, GlassArcMenu};
pub use hotkey::{
    register_ai_hotkey, register_toggle_hide_hotkey, unregister_ai_hotkey,
    unregister_toggle_hide_hotkey, HOTKEY_AI_ACTION_ID, HOTKEY_TOGGLE_HIDE_ID,
};
pub use instance::SingleInstanceGuard;
pub use metrics::{gdi_object_count, user_object_count, working_set_bytes};
pub use quick_menu::{
    decode_quick_action, encode_quick_action, GlassQuickMenu, QuickMenuAction, QuickMenuState,
};
pub use recycle::{move_to_recycle_bin, DelayedRecycleQueue, PendingRecycle, RECYCLE_UNDO_DELAY};
pub use sensors::{
    classify_foreground_app, is_fullscreen_app_active, query_power_status, user_idle_seconds,
    ForegroundAppKind, PowerStatus,
};
pub use speech_bubble::SpeechBubble;
pub use startup::{is_run_at_startup_enabled, set_run_at_startup};
pub use text_render::{
    draw_text_centered, draw_text_wrapped, fill_rounded_rect, measure_text_width,
    monitor_dpi_scale_for_point, pixmap_to_bgra, stroke_rounded_rect,
};
pub use tray::{show_context_menu, TrayCommand, TrayIcon, WM_TRAY_ICON};
pub use virtual_desktop::VirtualDesktopPolicy;
pub use win_event::OutOfContextWinEventHook;
pub use window::{PetWindow, WM_PET_RECREATE_REQUEST};
pub use window_tracker::{is_reduced_motion_enabled, ActiveWindowTracker, WindowEdge};
