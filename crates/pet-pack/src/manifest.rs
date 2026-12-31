use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const PACK_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RenderMode {
    #[default]
    LayeredRig,
    SpriteSheet,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackManifest {
    pub pack: PackMeta,
    #[serde(default)]
    pub canvas: CanvasSpec,
    #[serde(default)]
    pub physics: PhysicsSpec,
    #[serde(default)]
    pub rig: RigSpec,
    #[serde(default)]
    pub props: BTreeMap<String, PropSpec>,
    #[serde(default)]
    pub states: BTreeMap<String, StateSpec>,
    #[serde(default)]
    pub audio: AudioSpec,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackMeta {
    pub schema_version: u32,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub author: String,
    #[serde(default = "default_version")]
    pub version: String,
    #[serde(default)]
    pub render_mode: RenderMode,
    #[serde(default)]
    pub license: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CanvasSpec {
    #[serde(default = "default_dim")]
    pub logical_width: u32,
    #[serde(default = "default_dim")]
    pub logical_height: u32,
    #[serde(default = "default_foot_anchor")]
    pub foot_anchor: [u32; 2],
    #[serde(default = "default_scale_min")]
    pub scale_min: f32,
    #[serde(default = "default_scale_max")]
    pub scale_max: f32,
    #[serde(default = "default_true")]
    pub auto_flip_x: bool,
    #[serde(default)]
    pub pixelated: bool,
    #[serde(default = "default_rim_color")]
    pub rim_outline_color: String,
    #[serde(default = "default_rim_alpha")]
    pub rim_outline_alpha: f32,
    #[serde(default = "default_hitbox")]
    pub hitbox_alpha_threshold: u8,
}

impl Default for CanvasSpec {
    fn default() -> Self {
        Self {
            logical_width: default_dim(),
            logical_height: default_dim(),
            foot_anchor: default_foot_anchor(),
            scale_min: default_scale_min(),
            scale_max: default_scale_max(),
            auto_flip_x: true,
            pixelated: false,
            rim_outline_color: default_rim_color(),
            rim_outline_alpha: default_rim_alpha(),
            hitbox_alpha_threshold: default_hitbox(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PhysicsSpec {
    #[serde(default = "default_one")]
    pub mass: f32,
    #[serde(default = "default_bounce")]
    pub bounciness: f32,
    #[serde(default = "default_friction")]
    pub friction: f32,
    #[serde(default = "default_coyote")]
    pub coyote_time_ms: u32,
    #[serde(default = "default_stiffness")]
    pub spring_stiffness: f32,
    #[serde(default = "default_damping")]
    pub spring_damping: f32,
}

impl Default for PhysicsSpec {
    fn default() -> Self {
        Self {
            mass: default_one(),
            bounciness: default_bounce(),
            friction: default_friction(),
            coyote_time_ms: default_coyote(),
            spring_stiffness: default_stiffness(),
            spring_damping: default_damping(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RigSpec {
    #[serde(default = "default_eye_center")]
    pub eye_center: [f32; 2],
    #[serde(default = "default_eye_offset")]
    pub eye_max_offset: f32,
    #[serde(default = "default_blink_interval")]
    pub blink_interval_sec: [f32; 2],
    #[serde(default)]
    pub springs: Vec<SpringPartSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpringPartSpec {
    pub name: String,
    pub asset: String,
    pub pivot: [f32; 2],
    #[serde(default)]
    pub z_index: i32,
    #[serde(default = "default_one")]
    pub lag_factor: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PropSpec {
    pub asset: String,
    pub anchor: [f32; 2],
    #[serde(default)]
    pub z_index: i32,
    pub trigger_state: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StateSpec {
    pub body: Option<String>,
    pub body_sheet: Option<String>,
    pub frame_size: Option<[u32; 2]>,
    pub frame_count: Option<u32>,
    pub eyes: Option<String>,
    pub sfx: Option<String>,
    #[serde(default = "default_fps")]
    pub fps: u32,
    #[serde(default = "default_true")]
    pub loop_anim: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioSpec {
    #[serde(default = "default_volume")]
    pub default_volume: f32,
}

impl Default for AudioSpec {
    fn default() -> Self {
        Self {
            default_volume: default_volume(),
        }
    }
}

impl PackManifest {
    /// Resolves a requested animation state using the deterministic fallback chain
    /// mandated by `PROJECT_BRIEF.md` Section 5.
    pub fn resolve_state(&self, state_name: &str) -> Option<&StateSpec> {
        let chain: &[&str] = match state_name {
            "idle_blink" => &["idle_blink", "idle"],
            "walk_1" => &["walk_1", "walk", "idle"],
            "walk_2" => &["walk_2", "walk_1", "walk", "idle"],
            "walk_3" => &["walk_3", "walk_1", "walk", "idle"],
            "walk_4" => &["walk_4", "walk_2", "walk_1", "walk", "idle"],
            "walk" => &["walk", "walk_1", "idle"],
            "wave" => &["wave", "petted", "idle"],
            "sleep" => &["sleep", "idle"],
            "drag_swing" => &["drag_swing", "dragged", "coyote_shock", "fall", "idle"],
            "dragged" => &["dragged", "coyote_shock", "fall", "idle"],
            "petted" => &["petted", "vibing_music", "idle"],
            "vibing_music" => &["vibing_music", "idle"],
            "coding_buddy" => &["coding_buddy", "idle"],
            "celebrate" => &["celebrate", "wave", "petted", "vibing_music", "idle"],
            "night_owl" => &["night_owl", "idle"],
            "cinema_ghost" => &["cinema_ghost", "idle"],
            "coyote_shock" => &["coyote_shock", "fall", "idle"],
            "fall" => &["fall", "coyote_shock", "idle"],
            "jump" => &["jump", "coyote_shock", "fall", "idle"],
            "land_squish" => &["land_squish", "idle"],
            "compress_stomp" => &["compress_stomp", "holding", "idle"],
            "holding" | "file_drop_hover" | "zipping" | "scanning_ocr" | "organizing" => {
                &[state_name, "holding", "idle"]
            }
            "perch" => &["perch", "idle"],
            "stretch" => &["stretch", "idle"],
            "peek" => &["peek", "idle"],
            "climb_1" => &["climb_1", "perch", "idle"],
            "climb_2" => &["climb_2", "climb_1", "perch", "idle"],
            other => &[other, "idle"],
        };
        for name in chain {
            if let Some(spec) = self.states.get(*name) {
                return Some(spec);
            }
        }
        None
    }
}

fn default_version() -> String {
    "1.0.0".to_string()
}
fn default_dim() -> u32 {
    128
}
fn default_foot_anchor() -> [u32; 2] {
    [64, 120]
}
fn default_scale_min() -> f32 {
    0.5
}
fn default_scale_max() -> f32 {
    2.0
}
fn default_true() -> bool {
    true
}
fn default_rim_color() -> String {
    "#6366F1".to_string()
}
fn default_rim_alpha() -> f32 {
    0.35
}
fn default_hitbox() -> u8 {
    pet_core::HITBOX_ALPHA_THRESHOLD
}
fn default_one() -> f32 {
    1.0
}
fn default_bounce() -> f32 {
    0.32
}
fn default_friction() -> f32 {
    0.85
}
fn default_coyote() -> u32 {
    140
}
fn default_stiffness() -> f32 {
    180.0
}
fn default_damping() -> f32 {
    14.0
}
fn default_eye_center() -> [f32; 2] {
    [64.0, 56.0]
}
fn default_eye_offset() -> f32 {
    4.5
}
fn default_blink_interval() -> [f32; 2] {
    [3.0, 7.5]
}
fn default_fps() -> u32 {
    4
}
fn default_volume() -> f32 {
    0.25
}
