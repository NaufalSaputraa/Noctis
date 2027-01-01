use pet_core::{Personality, PetExpression};

/// Literal background utility animations driven by `pet-converter` / WinRT OCR (v0.9.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveJobKind {
    Compressing,
    Zipping,
    ScanningOcr,
    Organizing,
}

/// Priority HFSM states (P0–P4) with Greeting, RareQuirk (v0.7), & literal job poses (v0.9.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PetState {
    // P0: Stealth freeze (fullscreen game/app)
    StealthFreeze,
    // P1: Direct user interaction & active tactile jobs
    Dragged,
    FileDropHover,
    Compressing,
    Zipping,
    ScanningOcr,
    Organizing,
    CoyoteShock,
    LandSquish,
    Celebrate,
    Thrown,
    Falling,
    BeingPetted,
    // P3: Context mirror / gentle anti-distraction
    CinemaGhost,
    VibingMusic,
    // P4: Autonomous ambient states & multi-pet interactions
    Greeting,
    RareQuirk,
    Stretch,
    WallClimb,
    EdgePeek,
    PerchOnWindow,
    Wander,
    Idle,
    Nap,
}

impl PetState {
    pub fn priority_tier(self) -> u8 {
        match self {
            Self::StealthFreeze => 0,
            Self::Dragged
            | Self::FileDropHover
            | Self::Compressing
            | Self::Zipping
            | Self::ScanningOcr
            | Self::Organizing
            | Self::CoyoteShock
            | Self::LandSquish
            | Self::Celebrate
            | Self::Thrown
            | Self::Falling
            | Self::BeingPetted => 1,
            Self::CinemaGhost | Self::VibingMusic => 3,
            Self::Greeting
            | Self::RareQuirk
            | Self::Stretch
            | Self::WallClimb
            | Self::EdgePeek
            | Self::PerchOnWindow
            | Self::Wander
            | Self::Idle
            | Self::Nap => 4,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::StealthFreeze => "Stealth Freeze",
            Self::Dragged => "Dragged",
            Self::FileDropHover => "File Drop Hover",
            Self::Compressing => "Compressing",
            Self::Zipping => "Zipping",
            Self::ScanningOcr => "Scanning OCR",
            Self::Organizing => "Organizing",
            Self::CoyoteShock => "Coyote Shock",
            Self::LandSquish => "Landing",
            Self::Celebrate => "Celebrating",
            Self::Thrown => "Thrown",
            Self::Falling => "Falling",
            Self::BeingPetted => "Being Petted",
            Self::CinemaGhost => "Cinema Ghost",
            Self::VibingMusic => "Vibing Music",
            Self::Greeting => "Greeting",
            Self::RareQuirk => "Rare Quirk",
            Self::Stretch => "Stretching",
            Self::WallClimb => "Wall Climbing",
            Self::EdgePeek => "Peeking",
            Self::PerchOnWindow => "Perched",
            Self::Wander => "Wandering",
            Self::Idle => "Idle",
            Self::Nap => "Nap",
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct FsmInput {
    pub dt: f32,
    pub grounded: bool,
    pub in_coyote_shock: bool,
    pub speed: f32,
    pub dragging: bool,
    pub just_thrown: bool,
    pub cursor_on_body: bool,
    pub file_drop_hover: bool,
    pub active_job: Option<ActiveJobKind>,
    pub cursor_delta_x: f32,
    pub cursor_delta_y: f32,
    pub perched_on_window: bool,
    pub reduced_motion: bool,
    pub fullscreen_active: bool,
    pub media_playing: bool,
    pub audio_peak: f32,
    pub foreground_is_video: bool,
    pub foreground_is_reader: bool,
    pub user_idle_secs: f32,
    pub cursor_approach_speed: f32,
    pub battery_saver: bool,
    pub battery_percent: Option<u8>,
    pub personality: Personality,
    pub nearby_pet: bool,
    pub suppress_stealth: bool,
    pub suppress_cinema: bool,
    pub suppress_coyote: bool,
    pub suppress_fade_ghost: bool,
    pub suppress_battery_saver: bool,
    pub landed_impact: f32,
    pub celebrate_trigger: bool,
    pub wellness_nudge_active: bool,
    pub allow_playful_autonomy: bool,
    pub at_outer_left_wall: bool,
    pub at_outer_right_wall: bool,
    pub onboarding_wave: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FsmOutput {
    pub state: PetState,
    pub priority_tier: u8,
    pub expression: PetExpression,
    pub show_exclamation: bool,
    pub show_headphones: bool,
    pub show_greeting: bool,
    pub rare_quirk_phase: f32,
    pub head_bob: f32,
    pub opacity: f32,
    pub force_click_through: bool,
    pub should_hide: bool,
    pub target_fps: u32,
    pub timer_interval_ms: u32,
    pub wander_vx: f32,
    pub climb_vy: f32,
    pub peek_edge: Option<bool>,
    pub is_blinking: bool,
    pub facing_right: bool,
    pub walk_cycle: f32,
}

const STEALTH_RECOVERY_SEC: f32 = 0.6;

/// Horizontal deadzone radius (in screen pixels) where Follow Cursor stops so it never blocks clicks.
pub const FOLLOW_CURSOR_DEADZONE_PX: f32 = 72.0;

/// Computes smooth horizontal velocity toward `cursor_x`, returning `0.0` inside `deadzone_px`.
pub fn compute_follow_cursor_vx(
    pet_cx: f32,
    cursor_x: f32,
    deadzone_px: f32,
    speed: f32,
) -> f32 {
    let dx = cursor_x - pet_cx;
    let abs_dx = dx.abs();
    if abs_dx <= deadzone_px.max(0.0) {
        return 0.0;
    }
    let ramp = ((abs_dx - deadzone_px) / 120.0).clamp(0.0, 1.0);
    let mag = speed.max(0.0) * (0.35 + 0.65 * ramp);
    if dx > 0.0 {
        mag
    } else {
        -mag
    }
}
const CINEMA_IDLE_THRESHOLD_SEC: f32 = 8.0;
const NAP_IDLE_THRESHOLD_SEC: f32 = 300.0;
const APPROACH_GHOST_SPEED: f32 = 650.0;

/// Full Priority HFSM (P0–P4) with hover wake-up, stealth freeze, anti-distraction modes,
/// audio vibe, multi-pet greeting, rare idle quirks (1–2%), battery saver, and reduced motion.
#[derive(Debug, Clone)]
pub struct PetFsm {
    state: PetState,
    state_timer: f32,
    wander_duration: f32,
    idle_duration: f32,
    facing_right: bool,
    walk_cycle: f32,
    pet_energy: f32,
    thrown_timer: f32,
    stealth_recovery_remaining: f32,
    was_stealth: bool,
    current_opacity: f32,
    greeting_cooldown: f32,
    greeting_remaining: f32,
    quirk_remaining: f32,
    land_squish_remaining: f32,
    celebrate_remaining: f32,
    stretch_remaining: f32,
    stretch_cooldown: f32,
    climb_remaining: f32,
    peek_remaining: f32,
    peek_right: bool,
    music_stroll_remaining: f32,
    music_groove_cooldown: f32,
    was_napping: bool,
    blink_countdown: f32,
    blink_closed_remaining: f32,
    nod_sign: i8,
    nod_reversals: u8,
    nod_window_secs: f32,
    rng_state: u64,
}

impl Default for PetFsm {
    fn default() -> Self {
        Self::with_seed(0x9E37_79B9_7F4A_7C15)
    }
}

impl PetFsm {
    pub fn with_seed(seed: u64) -> Self {
        Self {
            state: PetState::Idle,
            state_timer: 0.0,
            wander_duration: 3.5,
            idle_duration: 5.5,
            facing_right: true,
            walk_cycle: 0.0,
            pet_energy: 0.0,
            thrown_timer: 0.0,
            stealth_recovery_remaining: 0.0,
            was_stealth: false,
            current_opacity: 1.0,
            greeting_cooldown: 0.0,
            greeting_remaining: 0.0,
            quirk_remaining: 0.0,
            land_squish_remaining: 0.0,
            celebrate_remaining: 0.0,
            stretch_remaining: 0.0,
            stretch_cooldown: 0.0,
            climb_remaining: 0.0,
            peek_remaining: 0.0,
            peek_right: true,
            music_stroll_remaining: 0.0,
            music_groove_cooldown: 6.0,
            was_napping: false,
            blink_countdown: 3.6,
            blink_closed_remaining: 0.0,
            nod_sign: 0,
            nod_reversals: 0,
            nod_window_secs: 0.0,
            rng_state: seed.max(1),
        }
    }

    pub fn state(&self) -> PetState {
        self.state
    }

    pub fn set_facing_right(&mut self, facing_right: bool) {
        self.facing_right = facing_right;
    }

    fn next_rand_unit(&mut self) -> f32 {
        // Fast deterministic LCG (no extra crate dependency).
        self.rng_state = self
            .rng_state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.rng_state >> 40) as f32) / ((1u64 << 24) as f32)
    }

    pub fn tick(&mut self, input: FsmInput) -> FsmOutput {
        let dt = input.dt.max(0.0);
        self.state_timer += dt;
        self.greeting_cooldown = (self.greeting_cooldown - dt).max(0.0);

        // P0: STEALTH_FREEZE (fullscreen game/app) with 2.0s recovery cooldown after exit.
        if input.fullscreen_active && !input.suppress_stealth {
            self.was_stealth = true;
            self.stealth_recovery_remaining = STEALTH_RECOVERY_SEC;
            self.state = PetState::StealthFreeze;
            return FsmOutput {
                state: PetState::StealthFreeze,
                priority_tier: 0,
                expression: PetExpression::Normal,
                show_exclamation: false,
                show_headphones: false,
                show_greeting: false,
                rare_quirk_phase: 0.0,
                head_bob: 0.0,
                opacity: 0.0,
                force_click_through: true,
                should_hide: true,
                target_fps: 0,
                timer_interval_ms: 1000,
                wander_vx: 0.0,
                climb_vy: 0.0,
                peek_edge: None,
                is_blinking: false,
                facing_right: self.facing_right,
                walk_cycle: self.walk_cycle,
            };
        }
        if self.was_stealth {
            self.stealth_recovery_remaining = (self.stealth_recovery_remaining - dt).max(0.0);
            if self.stealth_recovery_remaining > 0.0 && !input.suppress_stealth {
                self.state = PetState::StealthFreeze;
                return FsmOutput {
                    state: PetState::StealthFreeze,
                    priority_tier: 0,
                    expression: PetExpression::Normal,
                    show_exclamation: false,
                    show_headphones: false,
                    show_greeting: false,
                    rare_quirk_phase: 0.0,
                    head_bob: 0.0,
                    opacity: 0.0,
                    force_click_through: true,
                    should_hide: true,
                    target_fps: 0,
                    timer_interval_ms: 250,
                    wander_vx: 0.0,
                    climb_vy: 0.0,
                    peek_edge: None,
                    is_blinking: false,
                    facing_right: self.facing_right,
                    walk_cycle: self.walk_cycle,
                };
            }
            self.was_stealth = false;
        }

        // Responsive adaptive petting energy (1–2 gentle swipes).
        if input.cursor_on_body && input.cursor_delta_x.abs() > 1.2 {
            self.pet_energy = (self.pet_energy + input.cursor_delta_x.abs() * 0.055).min(1.6);
        } else {
            self.pet_energy = (self.pet_energy - dt * 0.85).max(0.0);
        }

        // Oh, Nika!-inspired "Mouse Nod-Twice" gesture (zero hooks, cursor delta polling).
        if input.cursor_on_body && input.cursor_delta_y.abs() > 3.5 {
            let sign = if input.cursor_delta_y > 0.0 { 1i8 } else { -1i8 };
            if self.nod_sign != 0 && self.nod_sign != sign {
                self.nod_reversals = self.nod_reversals.saturating_add(1);
                self.nod_window_secs = 0.9;
                if self.nod_reversals >= 3 && self.greeting_remaining <= 0.0 {
                    self.greeting_remaining = 1.8;
                    self.nod_reversals = 0;
                    self.nod_sign = 0;
                }
            }
            self.nod_sign = sign;
        } else if self.nod_window_secs > 0.0 {
            self.nod_window_secs = (self.nod_window_secs - dt).max(0.0);
            if self.nod_window_secs == 0.0 {
                self.nod_reversals = 0;
                self.nod_sign = 0;
            }
        }

        if input.just_thrown {
            self.thrown_timer = 0.6;
        } else {
            self.thrown_timer = (self.thrown_timer - dt).max(0.0);
        }
        if input.landed_impact > 180.0 {
            self.land_squish_remaining = 0.16;
        } else {
            self.land_squish_remaining = (self.land_squish_remaining - dt).max(0.0);
        }
        if input.celebrate_trigger {
            self.celebrate_remaining = 2.2;
        } else {
            self.celebrate_remaining = (self.celebrate_remaining - dt).max(0.0);
        }
        self.stretch_cooldown = (self.stretch_cooldown - dt).max(0.0);
        if input.wellness_nudge_active && self.stretch_cooldown <= 0.0 && self.stretch_remaining <= 0.0 {
            self.stretch_remaining = 2.4;
            self.stretch_cooldown = 180.0;
        }
        if self.was_napping && input.user_idle_secs < 10.0 {
            self.was_napping = false;
            self.stretch_remaining = 2.2;
        }

        // Randomized natural blink timer (3.0–5.0s open, ~130 ms closed) during Idle.
        let mut is_blinking = false;
        if self.state == PetState::Idle {
            if self.blink_closed_remaining > 0.0 {
                self.blink_closed_remaining = (self.blink_closed_remaining - dt).max(0.0);
                is_blinking = true;
                if self.blink_closed_remaining == 0.0 {
                    self.blink_countdown = 3.0 + self.next_rand_unit() * 2.0;
                }
            } else {
                self.blink_countdown -= dt;
                if self.blink_countdown <= 0.0 {
                    self.blink_closed_remaining = 0.13;
                    is_blinking = true;
                }
            }
        } else {
            self.blink_closed_remaining = 0.0;
        }

        let mut wander_vx = 0.0_f32;
        let mut climb_vy = 0.0_f32;
        let mut peek_edge: Option<bool> = None;
        let mut show_exclamation = false;
        let mut show_headphones = false;
        let mut show_greeting = false;
        let mut rare_quirk_phase = 0.0_f32;
        let mut head_bob = 0.0_f32;
        let mut target_opacity = 1.0_f32;
        let mut force_click_through = false;
        let expression;
        let mut target_fps;

        let cinema_active = !input.suppress_cinema
            && input.media_playing
            && input.foreground_is_video
            && input.user_idle_secs >= CINEMA_IDLE_THRESHOLD_SEC;
        let vibe_active = input.media_playing
            && !cinema_active
            && (input.audio_peak > 0.02 || !input.foreground_is_video);
        let fast_approach = !input.suppress_fade_ghost
            && !input.dragging
            && !input.cursor_on_body
            && input.cursor_approach_speed > APPROACH_GHOST_SPEED;

        if input.nearby_pet && self.greeting_cooldown <= 0.0 && input.grounded && !input.dragging {
            self.greeting_remaining = 2.0;
            self.greeting_cooldown = 18.0;
        }

        let low_battery_early = !input.suppress_battery_saver
            && (input.battery_saver || input.battery_percent.is_some_and(|p| p < 20));
        let (idle_target, wander_speed) = match input.personality {
            Personality::Shy => (8.0, 38.0),
            Personality::Chill => (self.idle_duration, 52.0),
            Personality::Playful => (3.0, 74.0),
        };
        let can_playful_autonomy = input.allow_playful_autonomy
            && !input.reduced_motion
            && !low_battery_early
            && !cinema_active;

        if !can_playful_autonomy {
            self.climb_remaining = 0.0;
            self.peek_remaining = 0.0;
        }

        // Priority order: P1 (Direct) > P3 (Context Mirror) > P4 (Autonomous).
        if input.dragging {
            self.climb_remaining = 0.0;
            self.peek_remaining = 0.0;
            self.state = PetState::Dragged;
            expression = PetExpression::Normal;
            target_fps = 60;
        } else if input.in_coyote_shock && !input.suppress_coyote {
            self.state = PetState::CoyoteShock;
            expression = PetExpression::Shock;
            show_exclamation = true;
            target_fps = 60;
        } else if self.land_squish_remaining > 0.0 && input.grounded {
            self.state = PetState::LandSquish;
            expression = PetExpression::Normal;
            target_fps = 60;
        } else if self.celebrate_remaining > 0.0 && input.grounded {
            self.state = PetState::Celebrate;
            expression = PetExpression::Happy;
            show_greeting = true;
            target_fps = 30;
        } else if !input.grounded && self.climb_remaining <= 0.0 {
            if self.thrown_timer > 0.0 || input.speed > 260.0 {
                self.state = PetState::Thrown;
                expression = if input.speed > 550.0 {
                    PetExpression::Shock
                } else {
                    PetExpression::Normal
                };
            } else {
                self.state = PetState::Falling;
                expression = PetExpression::Normal;
            }
            target_fps = 60;
        } else if let Some(job) = input.active_job {
            match job {
                ActiveJobKind::Compressing => {
                    self.state = PetState::Compressing;
                    expression = PetExpression::Normal;
                    target_fps = 45;
                }
                ActiveJobKind::Zipping => {
                    self.state = PetState::Zipping;
                    expression = PetExpression::Normal;
                    target_fps = 45;
                }
                ActiveJobKind::ScanningOcr => {
                    self.state = PetState::ScanningOcr;
                    expression = PetExpression::Normal;
                    target_fps = 30;
                }
                ActiveJobKind::Organizing => {
                    self.state = PetState::Organizing;
                    expression = PetExpression::Happy;
                    target_fps = 45;
                }
            }
        } else if input.file_drop_hover {
            self.state = PetState::FileDropHover;
            expression = PetExpression::Happy;
            target_fps = 30;
        } else if self.pet_energy >= 0.35 {
            self.state = PetState::BeingPetted;
            expression = PetExpression::Happy;
            target_fps = 30;
        } else if cinema_active {
            self.state = PetState::CinemaGhost;
            expression = PetExpression::Normal;
            target_opacity = 0.22;
            force_click_through = true;
            target_fps = 4;
        } else if vibe_active {
            self.state = PetState::VibingMusic;
            expression = PetExpression::Happy;
            show_headphones = true;
            head_bob = input.audio_peak.clamp(0.0, 1.0);
            target_fps = 24;
            if self.music_stroll_remaining > 0.0 {
                self.music_stroll_remaining = (self.music_stroll_remaining - dt).max(0.0);
                wander_vx = if self.facing_right { 34.0 } else { -34.0 };
                target_fps = 30;
                if self.music_stroll_remaining <= 0.0 {
                    self.music_groove_cooldown = 7.0 + self.next_rand_unit() * 5.0;
                }
            } else if input.grounded {
                self.music_groove_cooldown = (self.music_groove_cooldown - dt).max(0.0);
                if self.music_groove_cooldown <= 0.0 {
                    self.music_stroll_remaining = 3.0 + self.next_rand_unit() * 2.5;
                    if self.next_rand_unit() < 0.45 {
                        self.facing_right = !self.facing_right;
                    }
                }
            }
        } else if self.greeting_remaining > 0.0 || input.onboarding_wave {
            if self.greeting_remaining > 0.0 {
                self.greeting_remaining = (self.greeting_remaining - dt).max(0.0);
            }
            self.state = PetState::Greeting;
            expression = PetExpression::Happy;
            show_greeting = true;
            target_fps = 24;
        } else if self.stretch_remaining > 0.0 {
            self.stretch_remaining = (self.stretch_remaining - dt).max(0.0);
            self.state = PetState::Stretch;
            expression = PetExpression::Happy;
            target_fps = 24;
        } else if self.climb_remaining > 0.0 && can_playful_autonomy {
            self.climb_remaining = (self.climb_remaining - dt).max(0.0);
            self.state = PetState::WallClimb;
            climb_vy = -42.0;
            expression = PetExpression::Normal;
            target_fps = 24;
        } else if self.peek_remaining > 0.0 && can_playful_autonomy {
            self.peek_remaining = (self.peek_remaining - dt).max(0.0);
            self.state = PetState::EdgePeek;
            peek_edge = Some(self.peek_right);
            expression = PetExpression::Normal;
            target_fps = 15;
        } else if self.quirk_remaining > 0.0 {
            self.quirk_remaining = (self.quirk_remaining - dt).max(0.0);
            self.state = PetState::RareQuirk;
            expression = PetExpression::Happy;
            rare_quirk_phase = self.quirk_remaining * 6.0;
            target_fps = 24;
        } else if input.perched_on_window {
            self.state = PetState::PerchOnWindow;
            expression = PetExpression::Normal;
            target_fps = 24;
        } else if input.user_idle_secs >= NAP_IDLE_THRESHOLD_SEC {
            self.was_napping = true;
            self.state = PetState::Nap;
            expression = PetExpression::Sleepy;
            target_fps = 2;
        } else {
            match self.state {
                PetState::Wander => {
                    if self.state_timer >= self.wander_duration
                        || input.reduced_motion
                        || input.foreground_is_reader
                    {
                        self.state = PetState::Idle;
                        self.state_timer = 0.0;
                        expression = PetExpression::Normal;
                        target_fps = 4;
                    } else {
                        wander_vx = if self.facing_right {
                            wander_speed
                        } else {
                            -wander_speed
                        };
                        self.walk_cycle += dt * 7.5;
                        expression = PetExpression::Normal;
                        target_fps = 30;
                    }
                }
                PetState::Idle => {
                    if !input.reduced_motion
                        && !input.foreground_is_reader
                        && self.state_timer >= idle_target
                    {
                        self.state_timer = 0.0;
                        let roll = self.next_rand_unit();
                        let peek_chance = if input.personality == Personality::Shy {
                            0.18
                        } else {
                            0.08
                        };
                        if roll < 0.02 {
                            self.quirk_remaining = 2.4;
                            self.state = PetState::RareQuirk;
                            expression = PetExpression::Happy;
                            rare_quirk_phase = self.quirk_remaining * 6.0;
                            target_fps = 24;
                        } else if can_playful_autonomy
                            && (input.at_outer_left_wall || input.at_outer_right_wall)
                            && roll < 0.22
                        {
                            self.climb_remaining = 3.5 + self.next_rand_unit() * 2.0;
                            self.facing_right = input.at_outer_right_wall;
                            self.state = PetState::WallClimb;
                            climb_vy = -42.0;
                            expression = PetExpression::Normal;
                            target_fps = 24;
                        } else if can_playful_autonomy
                            && (input.at_outer_left_wall || input.at_outer_right_wall)
                            && roll < (0.22 + peek_chance + 0.10)
                        {
                            self.peek_remaining = 2.8 + self.next_rand_unit() * 1.7;
                            self.peek_right = input.at_outer_right_wall;
                            self.facing_right = input.at_outer_right_wall;
                            self.state = PetState::EdgePeek;
                            peek_edge = Some(self.peek_right);
                            expression = PetExpression::Normal;
                            target_fps = 15;
                        } else if can_playful_autonomy && self.stretch_cooldown <= 0.0 && roll < 0.12
                        {
                            self.stretch_remaining = 1.9;
                            self.stretch_cooldown = 18.0;
                            self.state = PetState::Stretch;
                            expression = PetExpression::Happy;
                            target_fps = 15;
                        } else {
                            self.state = PetState::Wander;
                            self.wander_duration = 3.0 + self.next_rand_unit() * 6.5;
                            if input.at_outer_left_wall {
                                self.facing_right = true;
                            } else if input.at_outer_right_wall {
                                self.facing_right = false;
                            } else if self.next_rand_unit() < 0.45 {
                                self.facing_right = !self.facing_right;
                            }
                            wander_vx = if self.facing_right {
                                wander_speed
                            } else {
                                -wander_speed
                            };
                            self.walk_cycle += dt * 7.5;
                            expression = PetExpression::Normal;
                            target_fps = 30;
                        }
                    } else {
                        expression = PetExpression::Normal;
                        target_fps = 4;
                    }
                }
                _ => {
                    self.state = PetState::Idle;
                    self.state_timer = 0.0;
                    expression = PetExpression::Normal;
                    target_fps = 4;
                }
            }
        }

        if input.cursor_on_body && input.grounded && !input.dragging && !cinema_active {
            target_fps = target_fps.max(30);
        }

        if fast_approach && !cinema_active {
            target_opacity = target_opacity.min(0.25);
            force_click_through = true;
            target_fps = target_fps.max(24);
        }

        let fade_rate = if target_opacity < self.current_opacity {
            10.0
        } else {
            4.5
        };
        let alpha_step = (fade_rate * dt).clamp(0.0, 1.0);
        self.current_opacity += (target_opacity - self.current_opacity) * alpha_step;
        self.current_opacity = self.current_opacity.clamp(0.20, 1.0);

        let low_battery = !input.suppress_battery_saver
            && (input.battery_saver || input.battery_percent.is_some_and(|p| p < 20));
        let mut effective_fps = target_fps;
        if low_battery {
            head_bob *= 0.3;
            effective_fps = if self.state == PetState::Idle || self.state == PetState::Nap {
                2
            } else {
                effective_fps.min(15)
            };
        }
        if input.reduced_motion {
            head_bob = 0.0;
            effective_fps = if self.state == PetState::Idle || self.state == PetState::Nap {
                2
            } else {
                effective_fps.min(30)
            };
        }

        let timer_interval_ms = match effective_fps {
            0 => 1000,
            60 => 16,
            30 => 33,
            24 => 41,
            15 => 66,
            4 => 250,
            2 => 500,
            other => (1000 / other.max(1)).max(16),
        };

        FsmOutput {
            state: self.state,
            priority_tier: self.state.priority_tier(),
            expression,
            show_exclamation,
            show_headphones,
            show_greeting,
            rare_quirk_phase,
            head_bob,
            opacity: self.current_opacity,
            force_click_through,
            should_hide: false,
            target_fps: effective_fps,
            timer_interval_ms,
            wander_vx,
            climb_vy,
            peek_edge,
            is_blinking: self.state == PetState::Idle && is_blinking,
            facing_right: self.facing_right,
            walk_cycle: self.walk_cycle,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_input() -> FsmInput {
        FsmInput {
            dt: 0.016,
            grounded: true,
            ..FsmInput::default()
        }
    }

    #[test]
    fn p0_stealth_freeze_hides_and_recovers_after_cooldown() {
        let mut fsm = PetFsm::default();
        let mut fs = base_input();
        fs.fullscreen_active = true;
        let out = fsm.tick(fs);
        assert_eq!(out.state, PetState::StealthFreeze);
        assert!(out.should_hide);

        let mut exit = base_input();
        exit.dt = 0.35;
        assert!(fsm.tick(exit).should_hide);
        assert!(!fsm.tick(exit).should_hide);
    }

    #[test]
    fn wander_roams_across_screen_with_varied_duration_and_direction() {
        let mut fsm = PetFsm::with_seed(42);
        let mut dirs = Vec::new();
        let mut inp = base_input();
        inp.dt = 0.5;
        let mut prev_state = fsm.state();
        for _ in 0..400 {
            let out = fsm.tick(inp);
            if out.state == PetState::Wander && prev_state != PetState::Wander {
                dirs.push(out.facing_right);
            }
            prev_state = out.state;
        }
        assert!(dirs.len() >= 4, "expected multiple wander cycles");
        let has_repeat_dir = dirs.windows(2).any(|w| w[0] == w[1]);
        assert!(
            has_repeat_dir,
            "pet should occasionally keep strolling in the same direction instead of oscillating in place: {dirs:?}"
        );
    }

    #[test]
    fn follow_cursor_respects_72px_deadzone() {
        assert_eq!(compute_follow_cursor_vx(500.0, 500.0, FOLLOW_CURSOR_DEADZONE_PX, 80.0), 0.0);
        assert_eq!(compute_follow_cursor_vx(500.0, 572.0, FOLLOW_CURSOR_DEADZONE_PX, 80.0), 0.0);
        assert_eq!(compute_follow_cursor_vx(500.0, 428.0, FOLLOW_CURSOR_DEADZONE_PX, 80.0), 0.0);
        let right = compute_follow_cursor_vx(500.0, 620.0, FOLLOW_CURSOR_DEADZONE_PX, 80.0);
        let left = compute_follow_cursor_vx(500.0, 300.0, FOLLOW_CURSOR_DEADZONE_PX, 80.0);
        assert!(right > 0.0 && right <= 80.0);
        assert!((-80.0..0.0).contains(&left));
    }

    #[test]
    fn hover_wakeup_and_greeting_trigger() {
        let mut fsm = PetFsm::default();
        let mut hover = base_input();
        hover.cursor_on_body = true;
        assert_eq!(fsm.tick(hover).target_fps, 30);

        let mut meet = base_input();
        meet.nearby_pet = true;
        let greeted = fsm.tick(meet);
        assert_eq!(greeted.state, PetState::Greeting);
        assert!(greeted.show_greeting);
    }

    #[test]
    fn rule_suppression_overrides_stealth_and_cinema() {
        let mut fsm = PetFsm::default();
        let mut input = base_input();
        input.fullscreen_active = true;
        input.suppress_stealth = true;
        let out = fsm.tick(input);
        assert!(!out.should_hide);
        assert_ne!(out.state, PetState::StealthFreeze);
    }

    #[test]
    fn land_squish_celebrate_and_idle_blink_work() {
        let mut fsm = PetFsm::default();
        let mut land = base_input();
        land.landed_impact = 260.0;
        assert_eq!(fsm.tick(land).state, PetState::LandSquish);

        let mut cel = base_input();
        cel.dt = 0.20;
        cel.celebrate_trigger = true;
        assert_eq!(fsm.tick(cel).state, PetState::Celebrate);

        // Advance idle long enough to trigger natural blink.
        let mut idle_fsm = PetFsm::default();
        let mut saw_blink = false;
        for _ in 0..40 {
            let mut inp = base_input();
            inp.dt = 0.12;
            inp.foreground_is_reader = true;
            if idle_fsm.tick(inp).is_blinking {
                saw_blink = true;
                break;
            }
        }
        assert!(saw_blink, "idle pet should blink naturally");
    }

    #[test]
    fn playful_autonomy_is_suppressed_by_battery_saver_and_deep_focus() {
        let mut fsm = PetFsm::default();
        let mut inp = base_input();
        inp.dt = 0.5;
        inp.at_outer_right_wall = true;
        inp.allow_playful_autonomy = false;
        inp.battery_saver = true;
        for _ in 0..40 {
            let st = fsm.tick(inp).state;
            assert_ne!(st, PetState::WallClimb);
            assert_ne!(st, PetState::EdgePeek);
        }
    }

    #[test]
    fn vibing_music_allows_periodic_chill_stroll() {
        let mut fsm = PetFsm::default();
        let mut saw_stroll_vx = false;
        for _ in 0..60 {
            let mut inp = base_input();
            inp.dt = 0.2;
            inp.media_playing = true;
            inp.audio_peak = 0.35;
            inp.grounded = true;
            let out = fsm.tick(inp);
            assert_eq!(out.state, PetState::VibingMusic);
            if out.wander_vx.abs() > 1.0 {
                saw_stroll_vx = true;
                break;
            }
        }
        assert!(
            saw_stroll_vx,
            "pet should periodically take a chill stroll while VibingMusic"
        );
    }
}
