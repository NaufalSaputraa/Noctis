use pet_core::MonitorInfo;

/// Maximum timestep allowed per frame to prevent teleporting after sleep/wake or stalls.
pub const MAX_DT_SEC: f32 = 0.05;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhysicsConfig {
    pub gravity: f32,
    pub bounciness: f32,
    pub friction: f32,
    pub coyote_time_ms: f32,
    pub spring_stiffness: f32,
    pub spring_damping: f32,
    pub max_throw_speed: f32,
}

impl Default for PhysicsConfig {
    fn default() -> Self {
        Self {
            gravity: 980.0,
            bounciness: 0.32,
            friction: 0.85,
            coyote_time_ms: 140.0,
            spring_stiffness: 180.0,
            spring_damping: 14.0,
            max_throw_speed: 1400.0,
        }
    }
}

/// Horizontal supporting surface (taskbar, custom floating dock, or active window title bar).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FloorSurface {
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub active: bool,
}

impl FloorSurface {
    pub fn supports_center_x(&self, center_x: f32) -> bool {
        self.active && center_x >= self.left && center_x <= self.right
    }
}

/// Virtual desktop bounds computed from active monitors (supports negative X/Y coordinates).
#[derive(Debug, Clone, Default)]
pub struct WorldBounds {
    pub monitors: Vec<MonitorInfo>,
}

impl WorldBounds {
    pub fn new(monitors: Vec<MonitorInfo>) -> Self {
        Self { monitors }
    }

    /// Returns `(min_x, min_y, max_x, max_y)` spanning all active monitors.
    pub fn union_rect(&self) -> (f32, f32, f32, f32) {
        if self.monitors.is_empty() {
            return (0.0, 0.0, 1920.0, 1080.0);
        }
        let mut min_x = i32::MAX;
        let mut min_y = i32::MAX;
        let mut max_x = i32::MIN;
        let mut max_y = i32::MIN;
        for m in &self.monitors {
            min_x = min_x.min(m.x);
            min_y = min_y.min(m.y);
            max_x = max_x.max(m.x + m.width);
            max_y = max_y.max(m.y + m.height);
        }
        (min_x as f32, min_y as f32, max_x as f32, max_y as f32)
    }

    /// Returns the monitor containing `(cx, cy)`, or the primary/first monitor as fallback.
    pub fn monitor_at(&self, cx: f32, cy: f32) -> Option<&MonitorInfo> {
        self.monitors
            .iter()
            .find(|m| {
                cx >= m.x as f32
                    && cx < (m.x + m.width) as f32
                    && cy >= m.y as f32
                    && cy < (m.y + m.height) as f32
            })
            .or_else(|| self.monitors.iter().find(|m| m.is_primary))
            .or_else(|| self.monitors.first())
    }

    /// Clamps `(x, y)` inside the virtual desktop union bounds.
    /// Returns `(clamped_x, clamped_y, hit_wall_x, hit_floor_y)`.
    pub fn clamp_position(
        &self,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    ) -> (f32, f32, bool, bool) {
        let (min_x, min_y, max_x, max_y) = self.union_rect();
        let max_left = (max_x - width).max(min_x);
        let max_top = (max_y - height).max(min_y);

        let cx = x.clamp(min_x, max_left);
        let hit_wall_x = (cx - x).abs() > f32::EPSILON;

        let mut cy = y;
        let mut hit_floor_y = false;
        if cy < min_y {
            cy = min_y;
        }
        if cy >= max_top {
            cy = max_top;
            hit_floor_y = true;
        }

        // Prevent falling into dead space beneath a shorter secondary monitor.
        if let Some(m) = self.monitor_at(cx + width * 0.5, cy + height * 0.5) {
            let mon_floor = (m.y + m.height) as f32 - height;
            if cy >= mon_floor {
                cy = mon_floor;
                hit_floor_y = true;
            }
        }

        (cx, cy, hit_wall_x, hit_floor_y)
    }

    /// Clamps `(x, y)` allowing bounded off-screen horizontal clip (`<= peek_margin`)
    /// strictly at the outer virtual-desktop edges (for `EdgePeek`).
    pub fn clamp_position_with_peek(
        &self,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        peek_margin: f32,
    ) -> (f32, f32) {
        let (min_x, min_y, max_x, max_y) = self.union_rect();
        let margin = peek_margin.max(0.0);
        let min_left = min_x - margin;
        let max_left = (max_x - width + margin).max(min_left);
        let max_top = (max_y - height).max(min_y);
        (x.clamp(min_left, max_left), y.clamp(min_y, max_top))
    }

    /// Recovers pet position back inside active monitors after `WM_DISPLAYCHANGE`.
    pub fn pull_into_active_monitors(&self, x: f32, y: f32, width: f32, height: f32) -> (f32, f32) {
        let cx = x + width * 0.5;
        let cy = y + height * 0.5;
        let inside_any = self.monitors.iter().any(|m| {
            cx >= m.x as f32
                && cx < (m.x + m.width) as f32
                && cy >= m.y as f32
                && cy < (m.y + m.height) as f32
        });
        if inside_any {
            let (rx, ry, _, _) = self.clamp_position(x, y, width, height);
            return (rx, ry);
        }

        if let Some(target) = self
            .monitors
            .iter()
            .find(|m| m.is_primary)
            .or_else(|| self.monitors.first())
        {
            let tx = (target.work_x + target.work_width) as f32 - width - 24.0;
            let ty = (target.work_y + target.work_height) as f32 - height;
            (
                tx.max(target.x as f32),
                ty.max(target.y as f32),
            )
        } else {
            (100.0, 100.0)
        }
    }
}

/// Critically- or under-damped 1D spring for secondary motion (ears, tail, squash & stretch).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DampedSpring {
    pub pos: f32,
    pub vel: f32,
}

impl DampedSpring {
    pub fn new(initial: f32) -> Self {
        Self {
            pos: initial,
            vel: 0.0,
        }
    }

    pub fn step(&mut self, target: f32, stiffness: f32, damping: f32, dt: f32) {
        let force = (target - self.pos) * stiffness - self.vel * damping;
        self.vel += force * dt;
        self.pos += self.vel * dt;
    }
}

/// Fixed-capacity ring buffer tracking recent drag deltas for smooth throw momentum.
#[derive(Debug, Clone)]
pub struct DragTracker {
    samples: [(f32, f32, f32); 6], // (dx, dy, dt)
    count: usize,
    head: usize,
    last_pos: Option<(f32, f32)>,
}

impl Default for DragTracker {
    fn default() -> Self {
        Self {
            samples: [(0.0, 0.0, 0.0); 6],
            count: 0,
            head: 0,
            last_pos: None,
        }
    }
}

impl DragTracker {
    pub fn begin(&mut self, x: f32, y: f32) {
        self.samples = [(0.0, 0.0, 0.0); 6];
        self.count = 0;
        self.head = 0;
        self.last_pos = Some((x, y));
    }

    pub fn record(&mut self, x: f32, y: f32, dt: f32) {
        if let Some((lx, ly)) = self.last_pos {
            let safe_dt = dt.clamp(0.001, MAX_DT_SEC);
            self.samples[self.head] = (x - lx, y - ly, safe_dt);
            self.head = (self.head + 1) % self.samples.len();
            self.count = (self.count + 1).min(self.samples.len());
        }
        self.last_pos = Some((x, y));
    }

    pub fn release_velocity(&mut self, max_speed: f32) -> (f32, f32) {
        self.last_pos = None;
        if self.count == 0 {
            return (0.0, 0.0);
        }
        let mut sum_dx = 0.0_f32;
        let mut sum_dy = 0.0_f32;
        let mut sum_dt = 0.0_f32;
        for sample in self.samples.iter().take(self.count) {
            sum_dx += sample.0;
            sum_dy += sample.1;
            sum_dt += sample.2;
        }
        if sum_dt <= 0.001 {
            return (0.0, 0.0);
        }
        let mut vx = sum_dx / sum_dt;
        let mut vy = sum_dy / sum_dt;
        let speed = (vx * vx + vy * vy).sqrt();
        if speed > max_speed && speed > 0.0 {
            let scale = max_speed / speed;
            vx *= scale;
            vy *= scale;
        }
        self.count = 0;
        self.head = 0;
        (vx, vy)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhysicsStepResult {
    pub clamped_dt: f32,
    pub grounded: bool,
    pub in_coyote_shock: bool,
    pub landed_impact: f32,
    pub moved: bool,
}

/// EMA-smoothed drag swing detector with hysteresis (`enter |vx| > 95`, `exit |vx| < 35`, min-hold 80 ms).
#[derive(Debug, Clone, Default)]
pub struct DragSwingState {
    pub ema_vx: f32,
    swing_dir: Option<bool>,
    hold_secs: f32,
}

impl DragSwingState {
    pub fn reset(&mut self) {
        self.ema_vx = 0.0;
        self.swing_dir = None;
        self.hold_secs = 0.0;
    }

    pub fn update(&mut self, inst_vx: f32, dt: f32) -> Option<bool> {
        const ALPHA: f32 = 0.28;
        const ENTER_SPEED: f32 = 95.0;
        const EXIT_SPEED: f32 = 35.0;
        const MIN_HOLD_SECS: f32 = 0.08;

        self.ema_vx += ALPHA * (inst_vx - self.ema_vx);
        self.hold_secs += dt.max(0.0);

        match self.swing_dir {
            None => {
                if self.ema_vx.abs() > ENTER_SPEED {
                    self.swing_dir = Some(self.ema_vx > 0.0);
                    self.hold_secs = 0.0;
                }
            }
            Some(dir) => {
                let speed = self.ema_vx.abs();
                if self.hold_secs >= MIN_HOLD_SECS {
                    if speed < EXIT_SPEED {
                        self.swing_dir = None;
                        self.hold_secs = 0.0;
                    } else if speed > ENTER_SPEED && (self.ema_vx > 0.0) != dir {
                        self.swing_dir = Some(self.ema_vx > 0.0);
                        self.hold_secs = 0.0;
                    }
                }
            }
        }
        self.swing_dir
    }

    pub fn dir(&self) -> Option<bool> {
        self.swing_dir
    }
}

/// Complete 2D pet physics state with Coyote Time, lift-up bounce, and secondary springs.
#[derive(Debug, Clone)]
pub struct PetPhysics {
    pub config: PhysicsConfig,
    pub x: f32,
    pub y: f32,
    pub vx: f32,
    pub vy: f32,
    pub grounded: bool,
    pub perched_on_window: bool,
    pub last_floor_y: Option<f32>,
    pub coyote_remaining_ms: f32,
    pub squash_x: DampedSpring,
    pub squash_y: DampedSpring,
    pub ear_spring: DampedSpring,
    pub tail_spring: DampedSpring,
    pub drag: DragTracker,
    pub drag_swing: DragSwingState,
}

impl PetPhysics {
    pub fn new(x: f32, y: f32, config: PhysicsConfig) -> Self {
        Self {
            config,
            x,
            y,
            vx: 0.0,
            vy: 0.0,
            grounded: true,
            perched_on_window: false,
            last_floor_y: None,
            coyote_remaining_ms: 0.0,
            squash_x: DampedSpring::new(1.0),
            squash_y: DampedSpring::new(1.0),
            ear_spring: DampedSpring::new(0.0),
            tail_spring: DampedSpring::new(0.0),
            drag: DragTracker::default(),
            drag_swing: DragSwingState::default(),
        }
    }

    pub fn drag_swing_dir(&self) -> Option<bool> {
        self.drag_swing.dir()
    }

    pub fn speed(&self) -> f32 {
        (self.vx * self.vx + self.vy * self.vy).sqrt()
    }

    pub fn start_drag(&mut self, x: f32, y: f32) {
        self.drag.begin(x, y);
        self.drag_swing.reset();
        self.vx = 0.0;
        self.vy = 0.0;
        self.grounded = false;
        self.perched_on_window = false;
        self.coyote_remaining_ms = 0.0;
        self.last_floor_y = None;
    }

    pub fn update_drag(&mut self, x: f32, y: f32, raw_dt: f32) {
        let dt = raw_dt.clamp(0.0, MAX_DT_SEC);
        let inst_vx = if dt > 0.0005 { (x - self.x) / dt } else { 0.0 };
        self.drag_swing.update(inst_vx, dt);
        self.vx = self.drag_swing.ema_vx;
        self.drag.record(x, y, dt);
        self.x = x;
        self.y = y;
    }

    pub fn release_drag(&mut self, snap_floor: Option<FloorSurface>, canvas_size: f32) -> (f32, f32) {
        self.drag_swing.reset();
        let (vx, vy) = self.drag.release_velocity(self.config.max_throw_speed);
        self.vx = vx;
        self.vy = vy;

        // Snap gently onto a nearby title-bar perch if released softly near its top edge.
        let speed = (vx * vx + vy * vy).sqrt();
        if speed < 350.0 {
            if let Some(floor) = snap_floor {
                let cx = self.x + canvas_size * 0.5;
                let feet_y = self.y + canvas_size;
                if floor.supports_center_x(cx) && (feet_y - floor.top).abs() <= 40.0 {
                    self.y = floor.top - canvas_size;
                    self.vy = 0.0;
                    self.vx *= 0.2;
                    self.grounded = true;
                    self.perched_on_window = true;
                    self.last_floor_y = Some(floor.top);
                    self.squash_x.pos = 1.12;
                    self.squash_y.pos = 0.88;
                }
            }
        }
        (vx, vy)
    }

    pub fn pull_into_bounds(&mut self, bounds: &WorldBounds, canvas_size: f32) {
        let (nx, ny) = bounds.pull_into_active_monitors(self.x, self.y, canvas_size, canvas_size);
        self.x = nx;
        self.y = ny;
        self.vx = 0.0;
        self.vy = 0.0;
    }

    /// Advances physics simulation by `raw_dt` (clamped to `<= 0.05s`).
    pub fn step(
        &mut self,
        raw_dt: f32,
        canvas_size: f32,
        bounds: &WorldBounds,
        dock_floor: Option<FloorSurface>,
        perch_floor: Option<FloorSurface>,
        dragging: bool,
    ) -> PhysicsStepResult {
        let dt = raw_dt.clamp(0.0, MAX_DT_SEC);
        let prev_x = self.x;
        let prev_y = self.y;
        let prev_grounded = self.grounded;
        let mut in_coyote_shock = false;
        let mut landed_impact = 0.0_f32;

        if dragging {
            self.step_springs(dt);
            return PhysicsStepResult {
                clamped_dt: dt,
                grounded: false,
                in_coyote_shock: false,
                landed_impact: 0.0,
                moved: false,
            };
        }

        let center_x = self.x + canvas_size * 0.5;
        let (candidate_floor_y, is_perch) =
            choose_supporting_floor(center_x, self.y + canvas_size, dock_floor, perch_floor);

        // Compute monitor bottom floor as the ultimate physical floor.
        let screen_floor_y = bounds
            .monitor_at(center_x, self.y + canvas_size * 0.5)
            .map(|m| (m.y + m.height) as f32)
            .unwrap_or(1080.0);

        let effective_floor_y = candidate_floor_y.unwrap_or(screen_floor_y);
        let floor_changed_down = match (prev_grounded, self.last_floor_y) {
            (true, Some(old_y)) => effective_floor_y > old_y + 6.0,
            _ => false,
        };
        let floor_changed_up = match (prev_grounded, self.last_floor_y) {
            (true, Some(old_y)) => effective_floor_y < old_y - 2.0,
            _ => false,
        };

        // 1. Trigger Coyote Time when the supporting dock/title bar disappears beneath a grounded pet.
        if self.coyote_remaining_ms <= 0.0 && floor_changed_down && self.vy >= -10.0 {
            self.coyote_remaining_ms = self.config.coyote_time_ms;
            self.grounded = false;
            self.perched_on_window = false;
            self.vy = 0.0;
        }

        if self.coyote_remaining_ms > 0.0 {
            self.coyote_remaining_ms = (self.coyote_remaining_ms - dt * 1000.0).max(0.0);
            in_coyote_shock = true;
            // Brief mid-air suspension before gravity kicks in.
            self.vy = 0.0;
            if self.coyote_remaining_ms <= 0.0 {
                self.last_floor_y = None;
                self.vy = 40.0; // subtle drop start
            }
        } else if floor_changed_up && self.vy >= -20.0 {
            // 2. Lift-up bounce when the auto-hide dock rises back up beneath the pet.
            self.y = effective_floor_y - canvas_size;
            self.vy = -180.0;
            self.grounded = false;
            self.perched_on_window = is_perch;
            self.last_floor_y = Some(effective_floor_y);
            self.squash_x.pos = 0.90;
            self.squash_y.pos = 1.12;
        } else {
            // 3. Integrate gravity & velocity.
            let was_on_floor =
                prev_grounded && (self.y + canvas_size - effective_floor_y).abs() <= 4.0;
            if was_on_floor && self.vy >= 0.0 {
                self.y = effective_floor_y - canvas_size;
                self.vy = 0.0;
                self.last_floor_y = Some(effective_floor_y);
                self.perched_on_window = is_perch;
                self.grounded = true;
            } else {
                self.vy += self.config.gravity * dt;
                self.y += self.vy * dt;
                self.grounded = false;
            }

            self.x += self.vx * dt;

            // Ground collision & squash/stretch on landing.
            if self.y + canvas_size >= effective_floor_y && self.vy >= 0.0 {
                let impact = self.vy;
                self.y = effective_floor_y - canvas_size;
                self.last_floor_y = Some(effective_floor_y);
                self.perched_on_window = is_perch;

                if impact > 120.0 {
                    landed_impact = impact;
                    let bounce_vy = -impact * self.config.bounciness;
                    self.squash_x.pos = 1.18;
                    self.squash_y.pos = 0.82;
                    if bounce_vy.abs() > 75.0 {
                        self.vy = bounce_vy;
                        self.grounded = false;
                    } else {
                        self.vy = 0.0;
                        self.grounded = true;
                    }
                } else {
                    self.vy = 0.0;
                    self.grounded = true;
                }
            }
        }

        // Apply horizontal floor friction when grounded (scaled smoothly by dt).
        if self.grounded {
            let damp = self.config.friction.powf(dt * 60.0);
            self.vx *= damp;
            if self.vx.abs() < 2.0 {
                self.vx = 0.0;
            }
        }

        // Clamp against multi-monitor virtual bounds.
        let (cx, cy, hit_wall_x, hit_screen_floor) =
            bounds.clamp_position(self.x, self.y, canvas_size, canvas_size);
        self.x = cx;
        self.y = cy;
        if hit_wall_x {
            self.vx = -self.vx * 0.45;
        }
        if hit_screen_floor && self.vy >= 0.0 {
            if self.vy > 120.0 {
                landed_impact = landed_impact.max(self.vy);
                self.squash_x.pos = 1.18;
                self.squash_y.pos = 0.82;
            }
            self.vy = 0.0;
            self.grounded = true;
            self.last_floor_y = Some(self.y + canvas_size);
            self.perched_on_window = false;
        }

        self.step_springs(dt);

        let moved = (self.x - prev_x).abs() > 0.4 || (self.y - prev_y).abs() > 0.4;
        PhysicsStepResult {
            clamped_dt: dt,
            grounded: self.grounded,
            in_coyote_shock,
            landed_impact,
            moved,
        }
    }

    fn step_springs(&mut self, dt: f32) {
        let k = self.config.spring_stiffness;
        let d = self.config.spring_damping;

        self.squash_x.step(1.0, k, d, dt);
        self.squash_y.step(1.0, k, d, dt);
        self.squash_x.pos = self.squash_x.pos.clamp(0.75, 1.30);
        self.squash_y.pos = self.squash_y.pos.clamp(0.75, 1.30);

        let ear_target = (self.vy * 0.015).clamp(-10.0, 10.0) * 0.6;
        let tail_target = (-self.vx * 0.035).clamp(-18.0, 18.0) * 1.2;
        self.ear_spring.step(ear_target, k * 0.8, d * 0.8, dt);
        self.tail_spring.step(tail_target, k * 0.6, d * 0.7, dt);
    }
}

fn choose_supporting_floor(
    center_x: f32,
    feet_y: f32,
    dock_floor: Option<FloorSurface>,
    perch_floor: Option<FloorSurface>,
) -> (Option<f32>, bool) {
    let valid_perch = perch_floor
        .filter(|f| f.supports_center_x(center_x) && f.top >= feet_y - 16.0);
    let valid_dock = dock_floor
        .filter(|f| f.supports_center_x(center_x) && f.top >= feet_y - 48.0);

    match (valid_perch, valid_dock) {
        (Some(p), Some(d)) if p.top <= d.top => (Some(p.top), true),
        (Some(p), None) => (Some(p.top), true),
        (_, Some(d)) => (Some(d.top), false),
        (None, None) => (None, false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dual_monitor_bounds() -> WorldBounds {
        WorldBounds::new(vec![
            MonitorInfo {
                id: "SECONDARY".to_string(),
                x: -1920,
                y: 0,
                width: 1920,
                height: 1080,
                work_x: -1920,
                work_y: 0,
                work_width: 1920,
                work_height: 1080,
                dpi_x: 96,
                dpi_y: 96,
                is_primary: false,
            },
            MonitorInfo {
                id: "PRIMARY".to_string(),
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
                work_x: 0,
                work_y: 0,
                work_width: 1920,
                work_height: 1032,
                dpi_x: 120,
                dpi_y: 120,
                is_primary: true,
            },
        ])
    }

    #[test]
    fn dt_is_clamped_to_max_dt_sec() {
        let bounds = dual_monitor_bounds();
        let mut p = PetPhysics::new(100.0, 100.0, PhysicsConfig::default());
        p.grounded = false;
        let res = p.step(5.0, 256.0, &bounds, None, None, false);
        assert!((res.clamped_dt - MAX_DT_SEC).abs() < f32::EPSILON);
    }

    #[test]
    fn negative_coordinate_bounds_and_display_change_recovery() {
        let bounds = dual_monitor_bounds();
        // Negative X on secondary monitor is allowed.
        let (x, y, hit_x, _) = bounds.clamp_position(-800.0, 500.0, 256.0, 256.0);
        assert!((x - (-800.0)).abs() < 0.01);
        assert!((y - 500.0).abs() < 0.01);
        assert!(!hit_x);

        // Far beyond secondary monitor clamps to -1920.
        let (cx, _, hit_left, _) = bounds.clamp_position(-3000.0, 500.0, 256.0, 256.0);
        assert!((cx - (-1920.0)).abs() < 0.01);
        assert!(hit_left);

        // After unplugging secondary monitor, pet snaps back to primary.
        let single = WorldBounds::new(vec![bounds.monitors[1].clone()]);
        let (rx, ry) = single.pull_into_active_monitors(-900.0, 500.0, 256.0, 256.0);
        assert!((0.0..=1920.0 - 256.0).contains(&rx));
        assert!((0.0..=1080.0 - 256.0).contains(&ry));
    }

    #[test]
    fn coyote_time_holds_then_falls_and_squashes_on_landing() {
        let bounds = dual_monitor_bounds();
        let canvas = 256.0;
        let dock_up = Some(FloorSurface {
            left: 0.0,
            right: 1920.0,
            top: 900.0,
            active: true,
        });
        let mut p = PetPhysics::new(500.0, 900.0 - canvas, PhysicsConfig::default());
        p.last_floor_y = Some(900.0);
        p.grounded = true;

        // Dock hides -> Coyote Time starts (~140 ms).
        let res1 = p.step(0.05, canvas, &bounds, None, None, false);
        assert!(res1.in_coyote_shock);
        assert!((p.y - (900.0 - canvas)).abs() < 0.1, "pet should hang during coyote time");

        let res2 = p.step(0.05, canvas, &bounds, None, None, false);
        assert!(res2.in_coyote_shock);

        // Coyote expires after 140 ms -> gravity takes over.
        let _ = p.step(0.05, canvas, &bounds, None, None, false);
        let mut saw_fall = false;
        let mut saw_squash = false;
        for _ in 0..40 {
            let r = p.step(0.03, canvas, &bounds, None, None, false);
            if p.y > 900.0 - canvas + 10.0 {
                saw_fall = true;
            }
            if r.landed_impact > 120.0 || p.squash_x.pos > 1.05 {
                saw_squash = true;
            }
        }
        assert!(saw_fall, "pet should fall after coyote time ends");
        assert!(saw_squash, "pet should squash upon landing");

        // Dock rises back up -> lift-up bounce impulse.
        p.y = 900.0 - canvas;
        p.vy = 0.0;
        p.grounded = true;
        p.last_floor_y = Some(1080.0);
        let _ = p.step(0.016, canvas, &bounds, dock_up, None, false);
        assert!(p.vy < -100.0, "rising dock should impart upward bounce");
    }

    #[test]
    fn spring_converges_and_drag_velocity_clamps() {
        let mut spring = DampedSpring::new(0.0);
        for _ in 0..120 {
            spring.step(10.0, 180.0, 14.0, 0.016);
        }
        assert!((spring.pos - 10.0).abs() < 0.1);

        let mut drag = DragTracker::default();
        drag.begin(0.0, 0.0);
        drag.record(500.0, -500.0, 0.016);
        let (vx, vy) = drag.release_velocity(1400.0);
        let speed = (vx * vx + vy * vy).sqrt();
        assert!(speed <= 1400.5);
    }

    #[test]
    fn drag_swing_ema_and_hysteresis_prevent_jitter() {
        let mut swing = DragSwingState::default();
        // Low velocity stays neutral.
        assert_eq!(swing.update(50.0, 0.02), None);
        // Sustained fast drag right enters swinging right (> 95).
        let mut entered = None;
        for _ in 0..8 {
            entered = swing.update(260.0, 0.02);
        }
        assert_eq!(entered, Some(true));
        // Briefly dipping to zero stays held during min-hold (80 ms).
        assert_eq!(swing.update(0.0, 0.02), Some(true));
        // Once velocity decays below 35 and hold >= 80 ms, exits back to neutral.
        let mut exited = Some(true);
        for _ in 0..20 {
            exited = swing.update(0.0, 0.02);
        }
        assert_eq!(exited, None);
    }

    #[test]
    fn clamp_position_with_peek_allows_bounded_outer_clip_on_negative_monitor() {
        let bounds = WorldBounds::new(vec![
            MonitorInfo {
                id: "L".to_string(),
                x: -1920,
                y: 0,
                width: 1920,
                height: 1080,
                work_x: -1920,
                work_y: 0,
                work_width: 1920,
                work_height: 1080,
                dpi_x: 96,
                dpi_y: 96,
                is_primary: false,
            },
            MonitorInfo {
                id: "P".to_string(),
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
                work_x: 0,
                work_y: 0,
                work_width: 1920,
                work_height: 1080,
                dpi_x: 96,
                dpi_y: 96,
                is_primary: true,
            },
        ]);
        let (lx, _) = bounds.clamp_position_with_peek(-2100.0, 400.0, 160.0, 160.0, 48.0);
        assert_eq!(lx, -1968.0);
        let (rx, _) = bounds.clamp_position_with_peek(2000.0, 400.0, 160.0, 160.0, 48.0);
        assert_eq!(rx, 1808.0);
    }
}
