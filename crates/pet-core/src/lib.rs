pub mod config;

pub use config::{
    default_rules, AiConfig, AppConfig, ConverterConfig, MilestoneStats, NoFlyZone, Personality,
    PetProfile, PocketItem, PomodoroConfig, RuleEntry, WebhookConfig, WellnessConfig,
};

use serde::{Deserialize, Serialize};

/// Hitbox alpha cutoff; pixels below this value (including the 1px rim outline) click through.
pub const HITBOX_ALPHA_THRESHOLD: u8 = 32;

/// Default logical window/canvas edge size at 96 DPI (100% scale).
pub const DEFAULT_LOGICAL_SIZE: u32 = 128;

/// Single-instance mutex name scoped to the user session.
pub const SINGLE_INSTANCE_MUTEX: &str = "Local\\PetCompanion_SingleInstance";

/// Current `config.toml` schema version.
pub const CONFIG_SCHEMA_VERSION: u32 = 1;

/// Default 1px dynamic rim outline color: electric indigo `#6366F1` at ~35% alpha.
pub const DEFAULT_RIM_RGBA: [u8; 4] = [0x63, 0x66, 0xF1, 0x59];

/// Computes the DPI-scaled square canvas size in physical pixels (minimum 64px).
pub fn physical_canvas_size(logical_size: u32, dpi: u32) -> u32 {
    let effective_dpi = if dpi == 0 { 96 } else { dpi };
    let scaled = (f64::from(logical_size) * (f64::from(effective_dpi) / 96.0)).round() as u32;
    scaled.max(64)
}

/// Facial expression shared between `pet-fsm` and `pet-render`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PetExpression {
    #[default]
    Normal,
    Happy,
    Shock,
    Sleepy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonitorInfo {
    pub id: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub work_x: i32,
    pub work_y: i32,
    pub work_width: i32,
    pub work_height: i32,
    pub dpi_x: u32,
    pub dpi_y: u32,
    pub is_primary: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SmokeTestReport {
    pub status: String,
    pub gdi_before: u32,
    pub gdi_after: u32,
    pub gdi_delta: i32,
    pub user_handles_delta: i32,
    pub working_set_bytes: u64,
    pub working_set_mb: f64,
    pub dpi: u32,
    pub canvas_px: u32,
    pub move_ok: bool,
    pub physics_ok: bool,
    pub sandbox_ok: bool,
    pub audio_ok: bool,
    pub multi_pet_ok: bool,
    pub ipc_ok: bool,
    pub converter_ok: bool,
    pub webhook_ok: bool,
    pub monitors: Vec<MonitorInfo>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn physical_canvas_size_scales_with_dpi() {
        assert_eq!(physical_canvas_size(128, 96), 128);
        assert_eq!(physical_canvas_size(128, 120), 160);
        assert_eq!(physical_canvas_size(128, 144), 192);
        assert_eq!(physical_canvas_size(128, 192), 256);
        assert_eq!(physical_canvas_size(32, 96), 64);
        assert_eq!(physical_canvas_size(128, 0), 128);
    }

    #[test]
    fn app_config_defaults_and_fallbacks() {
        let valid = "schema_version = 1\nexclude_from_capture = true\nlogical_size = 192\n";
        let (cfg, fallback) = AppConfig::parse_or_default(valid);
        assert!(!fallback);
        assert!(cfg.exclude_from_capture);
        assert_eq!(cfg.logical_size, 192);

        let default_cfg = AppConfig::default();
        assert!(!default_cfg.exclude_from_capture);
        assert_eq!(default_cfg.schema_version, CONFIG_SCHEMA_VERSION);

        let (cfg_corrupt, fallback_corrupt) = AppConfig::parse_or_default("not = [valid toml");
        assert!(fallback_corrupt);
        assert_eq!(cfg_corrupt, AppConfig::default());

        let (cfg_ver, fallback_ver) =
            AppConfig::parse_or_default("schema_version = 99\nexclude_from_capture = true\n");
        assert!(fallback_ver);
        assert_eq!(cfg_ver, AppConfig::default());
    }

    #[test]
    fn app_config_roundtrips_toml() {
        let cfg = AppConfig {
            schema_version: CONFIG_SCHEMA_VERSION,
            exclude_from_capture: false,
            logical_size: 256,
            target_dock_process: Some("RocketDock.exe".to_string()),
            muted: true,
            volume: 0.25,
            active_pack_path: None,
            ..AppConfig::default()
        };
        let encoded = cfg.to_toml_string().expect("serialize config");
        let (decoded, fallback) = AppConfig::parse_or_default(&encoded);
        assert!(!fallback);
        assert_eq!(decoded, cfg);
    }

    #[test]
    fn legacy_cyber_neko_indigo_pack_id_migrates_to_noctis() {
        let legacy = r##"
schema_version = 1

[[pets]]
id = "noctis-1"
name = "Noctis"
pack_id = "cyber-neko-indigo"
accent_hex = "#6366F1"
scale = 1.0
"##;
        let (cfg, fallback) = AppConfig::parse_or_default(legacy);
        assert!(!fallback);
        assert_eq!(cfg.pets[0].pack_id, "noctis");
    }

    #[test]
    fn smoke_test_report_serializes_json() {
        let report = SmokeTestReport {
            status: "ok".to_string(),
            gdi_before: 10,
            gdi_after: 10,
            gdi_delta: 0,
            user_handles_delta: 0,
            working_set_bytes: 16 * 1024 * 1024,
            working_set_mb: 16.0,
            dpi: 96,
            canvas_px: 256,
            move_ok: true,
            physics_ok: true,
            sandbox_ok: true,
            audio_ok: true,
            multi_pet_ok: true,
            ipc_ok: true,
            converter_ok: true,
            webhook_ok: true,
            monitors: vec![MonitorInfo {
                id: "\\\\.\\DISPLAY1".to_string(),
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
                work_x: 0,
                work_y: 0,
                work_width: 1920,
                work_height: 1032,
                dpi_x: 96,
                dpi_y: 96,
                is_primary: true,
            }],
        };
        let json = serde_json::to_string(&report).expect("serialize report");
        let parsed: serde_json::Value = serde_json::from_str(&json).expect("parse report");
        assert_eq!(parsed["status"], "ok");
        assert_eq!(parsed["gdi_delta"], 0);
        assert_eq!(parsed["monitors"].as_array().unwrap().len(), 1);
    }
}
