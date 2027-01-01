use serde::{Deserialize, Serialize};

use crate::CONFIG_SCHEMA_VERSION;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Personality {
    Shy,
    #[default]
    Chill,
    Playful,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PetProfile {
    pub id: String,
    pub name: String,
    #[serde(default = "default_pack_id")]
    pub pack_id: String,
    #[serde(default = "default_accent_hex")]
    pub accent_hex: String,
    #[serde(default = "default_one")]
    pub scale: f32,
    #[serde(default)]
    pub personality: Personality,
    #[serde(default)]
    pub headphones: bool,
    #[serde(default)]
    pub glasses: bool,
}

impl PetProfile {
    pub fn default_noctis() -> Self {
        Self {
            id: "noctis-1".to_string(),
            name: "Noctis".to_string(),
            pack_id: default_pack_id(),
            accent_hex: default_accent_hex(),
            scale: 1.0,
            personality: Personality::Chill,
            headphones: false,
            glasses: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoFlyZone {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub monitor_index: usize,
    pub x_norm: f32,
    pub y_norm: f32,
    pub w_norm: f32,
    pub h_norm: f32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleEntry {
    pub id: String,
    pub condition: String,
    pub action: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PocketItem {
    pub id: String,
    pub label: String,
    pub path: String,
    pub kind: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct MilestoneStats {
    #[serde(default)]
    pub distance_px: f64,
    #[serde(default)]
    pub companion_secs: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PomodoroConfig {
    #[serde(default = "default_pomodoro_focus")]
    pub focus_minutes: u32,
    #[serde(default = "default_pomodoro_break")]
    pub break_minutes: u32,
}

impl Default for PomodoroConfig {
    fn default() -> Self {
        Self {
            focus_minutes: default_pomodoro_focus(),
            break_minutes: default_pomodoro_break(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WellnessConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_wellness_interval")]
    pub interval_minutes: u32,
}

impl Default for WellnessConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            interval_minutes: default_wellness_interval(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConverterConfig {
    #[serde(default = "default_convert_format")]
    pub default_format: String,
    #[serde(default)]
    pub max_width: u32,
    #[serde(default = "default_true")]
    pub strip_exif: bool,
    #[serde(default)]
    pub tier2_enabled: bool,
    #[serde(default)]
    pub tier2_cli_path: Option<String>,
}

impl Default for ConverterConfig {
    fn default() -> Self {
        Self {
            default_format: default_convert_format(),
            max_width: 0,
            strip_exif: true,
            tier2_enabled: false,
            tier2_cli_path: None,
        }
    }
}

/// Opt-in stateless AI config. NEVER stores plaintext API keys — secrets live strictly
/// in Windows Credential Manager (or `PET_AI_API_KEY` env var in Portable Mode).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_ai_provider")]
    pub provider: String,
    #[serde(default = "default_ai_endpoint")]
    pub endpoint_url: String,
    #[serde(default = "default_ai_model")]
    pub model: String,
    #[serde(default)]
    pub hotkey_enabled: bool,
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: default_ai_provider(),
            endpoint_url: default_ai_endpoint(),
            model: default_ai_model(),
            hotkey_enabled: false,
        }
    }
}

/// Opt-in hardened local webhook config. NEVER stores plaintext token — the 256-bit
/// token lives strictly in Windows Credential Manager.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebhookConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_webhook_port")]
    pub port: u16,
}

impl Default for WebhookConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            port: default_webhook_port(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub exclude_from_capture: bool,
    #[serde(default = "default_logical_size")]
    pub logical_size: u32,
    #[serde(default)]
    pub target_dock_process: Option<String>,
    #[serde(default)]
    pub muted: bool,
    #[serde(default = "default_volume")]
    pub volume: f32,
    #[serde(default)]
    pub active_pack_path: Option<String>,
    #[serde(default = "default_preset")]
    pub preset: String,
    #[serde(default = "default_gravity")]
    pub gravity: f32,
    #[serde(default = "default_bounciness")]
    pub bounciness: f32,
    #[serde(default = "default_true")]
    pub follow_virtual_desktop: bool,
    #[serde(default = "default_pets")]
    pub pets: Vec<PetProfile>,
    #[serde(default)]
    pub no_fly_zones: Vec<NoFlyZone>,
    #[serde(default = "default_rules")]
    pub rules: Vec<RuleEntry>,
    #[serde(default)]
    pub milestones: MilestoneStats,
    #[serde(default)]
    pub pomodoro: PomodoroConfig,
    #[serde(default)]
    pub wellness: WellnessConfig,
    #[serde(default)]
    pub converter: ConverterConfig,
    #[serde(default)]
    pub ai: AiConfig,
    #[serde(default)]
    pub webhook: WebhookConfig,
    #[serde(default)]
    pub pocket: Vec<PocketItem>,
    #[serde(default)]
    pub onboarding_completed: bool,
    #[serde(default)]
    pub run_at_startup: bool,
    #[serde(default = "default_true")]
    pub show_speech_bubbles: bool,
    #[serde(default = "default_true")]
    pub show_music_lyrics: bool,
    #[serde(default)]
    pub ghost_mode: bool,
    #[serde(default)]
    pub follow_cursor: bool,
    #[serde(default = "default_placement_mode")]
    pub placement_mode: String,
    #[serde(default = "default_true")]
    pub cursor_dodge: bool,
    #[serde(default = "default_registry_url")]
    pub registry_url: String,
}

pub fn default_rules() -> Vec<RuleEntry> {
    vec![
        RuleEntry {
            id: "fullscreen_stealth".to_string(),
            condition: "Fullscreen Game".to_string(),
            action: "Stealth Freeze (0% CPU)".to_string(),
            enabled: true,
        },
        RuleEntry {
            id: "cinema_ghost".to_string(),
            condition: "Menonton Video > 8 dtk".to_string(),
            action: "Cinema Ghost (20% Opacity)".to_string(),
            enabled: true,
        },
        RuleEntry {
            id: "dock_coyote".to_string(),
            condition: "Dock Auto-Hide".to_string(),
            action: "Coyote Shock & Jatuh".to_string(),
            enabled: true,
        },
        RuleEntry {
            id: "cursor_fade".to_string(),
            condition: "Kursor Mendekat Cepat".to_string(),
            action: "Fade-to-Ghost".to_string(),
            enabled: true,
        },
        RuleEntry {
            id: "battery_saver".to_string(),
            condition: "Baterai < 20%".to_string(),
            action: "Mode Hemat Daya (15 FPS)".to_string(),
            enabled: true,
        },
    ]
}

fn default_schema_version() -> u32 {
    CONFIG_SCHEMA_VERSION
}
fn default_logical_size() -> u32 {
    crate::DEFAULT_LOGICAL_SIZE
}
fn default_volume() -> f32 {
    0.25
}
fn default_pack_id() -> String {
    "noctis".to_string()
}
fn default_accent_hex() -> String {
    "#6366F1".to_string()
}
fn default_one() -> f32 {
    1.0
}
fn default_true() -> bool {
    true
}
fn default_preset() -> String {
    "chill".to_string()
}
fn default_gravity() -> f32 {
    980.0
}
fn default_bounciness() -> f32 {
    0.32
}
fn default_pomodoro_focus() -> u32 {
    25
}
fn default_pomodoro_break() -> u32 {
    5
}
fn default_wellness_interval() -> u32 {
    60
}
fn default_convert_format() -> String {
    "webp".to_string()
}
fn default_ai_provider() -> String {
    "openai".to_string()
}
fn default_ai_endpoint() -> String {
    "http://127.0.0.1:11434/v1/chat/completions".to_string()
}
fn default_ai_model() -> String {
    "llama3.2".to_string()
}
fn default_webhook_port() -> u16 {
    38471
}
fn default_placement_mode() -> String {
    "auto".to_string()
}

fn default_registry_url() -> String {
    "https://raw.githubusercontent.com/NaufalSaputraa/Noctis/main/registry.json".to_string()
}
fn default_pets() -> Vec<PetProfile> {
    vec![PetProfile::default_noctis()]
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            schema_version: CONFIG_SCHEMA_VERSION,
            exclude_from_capture: false,
            logical_size: crate::DEFAULT_LOGICAL_SIZE,
            target_dock_process: None,
            muted: false,
            volume: default_volume(),
            active_pack_path: None,
            preset: default_preset(),
            gravity: default_gravity(),
            bounciness: default_bounciness(),
            follow_virtual_desktop: true,
            pets: default_pets(),
            no_fly_zones: Vec::new(),
            rules: default_rules(),
            milestones: MilestoneStats::default(),
            pomodoro: PomodoroConfig::default(),
            wellness: WellnessConfig::default(),
            converter: ConverterConfig::default(),
            ai: AiConfig::default(),
            webhook: WebhookConfig::default(),
            pocket: Vec::new(),
            onboarding_completed: false,
            run_at_startup: false,
            show_speech_bubbles: true,
            show_music_lyrics: true,
            ghost_mode: false,
            follow_cursor: false,
            placement_mode: default_placement_mode(),
            cursor_dodge: true,
            registry_url: default_registry_url(),
        }
    }
}

impl AppConfig {
    /// Parses TOML config or falls back to defaults on corruption or unknown `schema_version`.
    /// Guarantees at least one active pet profile exists.
    pub fn parse_or_default(input: &str) -> (Self, bool) {
        match toml::from_str::<Self>(input) {
            Ok(mut cfg) if cfg.schema_version == CONFIG_SCHEMA_VERSION => {
                cfg.logical_size = cfg.logical_size.clamp(64, 512);
                cfg.volume = if cfg.volume.is_finite() {
                    cfg.volume.clamp(0.0, 1.0)
                } else {
                    default_volume()
                };
                // f32::clamp propagates NaN, so non-finite values must be
                // replaced explicitly or they poison physics/render forever.
                cfg.gravity = if cfg.gravity.is_finite() {
                    cfg.gravity.clamp(200.0, 2200.0)
                } else {
                    default_gravity()
                };
                cfg.bounciness = if cfg.bounciness.is_finite() {
                    cfg.bounciness.clamp(0.0, 0.90)
                } else {
                    default_bounciness()
                };
                cfg.milestones.distance_px = if cfg.milestones.distance_px.is_finite() {
                    cfg.milestones.distance_px.max(0.0)
                } else {
                    0.0
                };
                cfg.milestones.companion_secs = if cfg.milestones.companion_secs.is_finite() {
                    cfg.milestones.companion_secs.max(0.0)
                } else {
                    0.0
                };
                // Bound collections so a hostile/corrupt config cannot spawn
                // unbounded windows or bloat every telemetry payload.
                cfg.pets.truncate(8);
                cfg.no_fly_zones.truncate(64);
                cfg.rules.truncate(64);
                cfg.pocket.truncate(128);
                for zone in &mut cfg.no_fly_zones {
                    for v in [&mut zone.x_norm, &mut zone.y_norm, &mut zone.w_norm, &mut zone.h_norm] {
                        *v = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
                    }
                }
                cfg.converter.max_width = cfg.converter.max_width.min(16_384);
                if cfg.pets.is_empty() {
                    cfg.pets.push(PetProfile::default_noctis());
                }
                for pet in &mut cfg.pets {
                    pet.scale = if pet.scale.is_finite() {
                        pet.scale.clamp(0.5, 2.0)
                    } else {
                        1.0
                    };
                    if pet.pack_id == "cyber-neko-indigo" {
                        pet.pack_id = "noctis".to_string();
                    }
                }
                if cfg.rules.is_empty() {
                    cfg.rules = default_rules();
                }
                cfg.pomodoro.focus_minutes = cfg.pomodoro.focus_minutes.clamp(1, 120);
                cfg.pomodoro.break_minutes = cfg.pomodoro.break_minutes.clamp(1, 60);
                cfg.wellness.interval_minutes = cfg.wellness.interval_minutes.clamp(15, 240);
                if cfg.webhook.port < 1024 {
                    cfg.webhook.port = default_webhook_port();
                }
                if !matches!(
                    cfg.placement_mode.as_str(),
                    "auto"
                        | "bottom_floor"
                        | "top_right"
                        | "top_left"
                        | "bottom_right"
                        | "window_perch"
                ) {
                    cfg.placement_mode = default_placement_mode();
                }
                (cfg, false)
            }
            _ => (Self::default(), true),
        }
    }

    pub fn to_toml_string(&self) -> Result<String, toml::ser::Error> {
        toml::to_string_pretty(self)
    }

    pub fn is_rule_enabled(&self, id: &str) -> bool {
        self.rules
            .iter()
            .find(|r| r.id == id)
            .map(|r| r.enabled)
            .unwrap_or(true)
    }

    pub fn should_show_speech_bubble(&self, cinema_ghost: bool) -> bool {
        self.show_speech_bubbles && self.preset != "deep_focus" && !cinema_ghost
    }

    pub fn should_show_music_lyrics(&self, cinema_ghost: bool) -> bool {
        self.show_music_lyrics && self.should_show_speech_bubble(cinema_ghost)
    }
}

#[cfg(test)]
mod v12_tests {
    use super::*;

    #[test]
    fn speech_bubble_suppressed_in_deep_focus_and_cinema() {
        let mut cfg = AppConfig::default();
        assert!(cfg.should_show_speech_bubble(false));
        assert!(cfg.should_show_music_lyrics(false));
        assert!(!cfg.should_show_speech_bubble(true));
        assert!(!cfg.should_show_music_lyrics(true));

        cfg.preset = "deep_focus".to_string();
        assert!(!cfg.should_show_speech_bubble(false));
        assert!(!cfg.should_show_music_lyrics(false));

        cfg.preset = "chill".to_string();
        cfg.show_music_lyrics = false;
        assert!(cfg.should_show_speech_bubble(false));
        assert!(!cfg.should_show_music_lyrics(false));

        cfg.show_music_lyrics = true;
        cfg.show_speech_bubbles = false;
        assert!(!cfg.should_show_speech_bubble(false));
        assert!(!cfg.should_show_music_lyrics(false));
    }

    #[test]
    fn placement_mode_defaults_and_sanitizes() {
        let def = AppConfig::default();
        assert_eq!(def.placement_mode, "auto");
        assert!(def.cursor_dodge);

        let (valid, fallback) = AppConfig::parse_or_default(
            "schema_version = 1\nplacement_mode = \"top_right\"\ncursor_dodge = false\n",
        );
        assert!(!fallback);
        assert_eq!(valid.placement_mode, "top_right");
        assert!(!valid.cursor_dodge);

        let (sanitized, _) =
            AppConfig::parse_or_default("schema_version = 1\nplacement_mode = \"moon\"\n");
        assert_eq!(sanitized.placement_mode, "auto");
    }

    #[test]
    fn non_finite_and_oversized_config_values_are_sanitized() {
        let (cfg, fallback) = AppConfig::parse_or_default(
            "schema_version = 1\ngravity = nan\nbounciness = inf\n[converter]\nmax_width = 4294967295\n[[pets]]\nid = \"p1\"\nname = \"P\"\nscale = nan\n[[no_fly_zones]]\nid = \"z\"\nlabel = \"Z\"\nx_norm = nan\ny_norm = 2.0\nw_norm = 0.5\nh_norm = -1.0\n",
        );
        assert!(!fallback);
        assert!(cfg.gravity.is_finite());
        assert!(cfg.bounciness.is_finite());
        assert_eq!(cfg.converter.max_width, 16_384);
        assert_eq!(cfg.pets[0].scale, 1.0);
        assert_eq!(cfg.no_fly_zones[0].x_norm, 0.0);
        assert_eq!(cfg.no_fly_zones[0].y_norm, 1.0);
        assert_eq!(cfg.no_fly_zones[0].h_norm, 0.0);
    }
}
