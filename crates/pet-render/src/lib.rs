use std::f32::consts::TAU;

use pet_core::{PetExpression, HITBOX_ALPHA_THRESHOLD};
use tiny_skia::{
    Color, FillRule, FilterQuality, LineCap, Paint, PathBuilder, Pixmap, PixmapPaint, Stroke,
    Transform,
};

pub mod sprite;
pub use sprite::{encode_preview_thumbnail_data_url, SpriteSheetPack};

/// Localized vertical hitbox zone relative to the sprite's opaque content bbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitZone {
    None,
    Head,
    Body,
}

/// Computes an elastic micro-squash `(scale_x, scale_y)` curve over transition progress `t ∈ [0, 1]`.
pub fn transition_micro_squash(t: f32) -> (f32, f32) {
    if t <= 0.0 || t >= 1.0 {
        return (1.0, 1.0);
    }
    let env = (1.0 - t) * (1.0 - t);
    let e = env * (t * std::f32::consts::PI * 1.5).sin() * 0.08;
    (1.0 + e, 1.0 - e)
}

/// Literal background utility animation rendered directly on Noctis (v0.9.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActionAnim {
    #[default]
    None,
    Compressing,
    Zipping,
    ScanningOcr,
    Organizing,
}

/// Visual icon category for tangible file holding in Noctis's paws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeldItemKind {
    Image,
    Video,
    Document,
    Folder,
    Archive,
    Generic,
}

/// Compact RGBA thumbnail (~32×32) held directly in Noctis's paws during drop/processing.
#[derive(Debug, Clone)]
pub struct HeldThumbnail {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Dynamic rig pose rendered into the persistent `tiny-skia` canvas.
#[derive(Debug, Clone, Copy)]
pub struct RenderPose {
    pub phase: f32,
    pub facing_right: bool,
    pub squash_x: f32,
    pub squash_y: f32,
    pub eye_offset: (f32, f32),
    pub ear_spring: f32,
    pub tail_spring: f32,
    pub expression: PetExpression,
    pub show_exclamation: bool,
    pub show_headphones: bool,
    pub show_glasses: bool,
    pub show_greeting: bool,
    pub show_drop_glow: bool,
    pub show_wellness_nudge: bool,
    pub pomodoro_progress: Option<f32>,
    pub pomodoro_is_break: bool,
    pub rare_quirk_phase: f32,
    pub action_anim: ActionAnim,
    pub action_phase: f32,
    pub held_item: Option<HeldItemKind>,
    pub head_bob: f32,
    pub walk_cycle: f32,
    pub drag_tilt: f32,
    pub bass_pulse: f32,
    pub transition_t: f32,
    pub is_singing: bool,
    pub accent_rgba: [u8; 4],
}

impl Default for RenderPose {
    fn default() -> Self {
        Self {
            phase: 0.0,
            facing_right: true,
            squash_x: 1.0,
            squash_y: 1.0,
            eye_offset: (0.0, 0.0),
            ear_spring: 0.0,
            tail_spring: 0.0,
            expression: PetExpression::Normal,
            show_exclamation: false,
            show_headphones: false,
            show_glasses: false,
            show_greeting: false,
            show_drop_glow: false,
            show_wellness_nudge: false,
            pomodoro_progress: None,
            pomodoro_is_break: false,
            rare_quirk_phase: 0.0,
            action_anim: ActionAnim::None,
            action_phase: 0.0,
            held_item: None,
            head_bob: 0.0,
            walk_cycle: 0.0,
            drag_tilt: 0.0,
            bass_pulse: 0.0,
            transition_t: 1.0,
            is_singing: false,
            accent_rgba: [0x63, 0x66, 0xF1, 0xFF],
        }
    }
}

/// Persistent software rasterizer holding reusable RGBA pixmap, body hit mask, and BGRA output.
pub struct PetCanvas {
    pixmap: Pixmap,
    hit_mask: Vec<u8>,
    content_y_bounds: Option<(u32, u32)>,
    bgra_buffer: Vec<u8>,
}

impl PetCanvas {
    pub fn new(width: u32, height: u32) -> Option<Self> {
        let pixmap = Pixmap::new(width, height)?;
        let pixel_count = (width as usize) * (height as usize);
        Some(Self {
            pixmap,
            hit_mask: vec![0; pixel_count],
            content_y_bounds: None,
            bgra_buffer: vec![0; pixel_count * 4],
        })
    }

    /// Resizes internal buffers only when dimensions actually change.
    /// Returns `true` if reallocated, `false` if already matching (or invalid zero size).
    pub fn resize(&mut self, width: u32, height: u32) -> bool {
        if self.pixmap.width() == width && self.pixmap.height() == height {
            return false;
        }
        let Some(pixmap) = Pixmap::new(width, height) else {
            return false;
        };
        let pixel_count = (width as usize) * (height as usize);
        self.pixmap = pixmap;
        self.hit_mask.resize(pixel_count, 0);
        self.bgra_buffer.resize(pixel_count * 4, 0);
        true
    }

    pub fn width(&self) -> u32 {
        self.pixmap.width()
    }

    pub fn height(&self) -> u32 {
        self.pixmap.height()
    }

    pub fn bgra_pixels(&self) -> &[u8] {
        &self.bgra_buffer
    }

    /// Returns true if `(x, y)` lies inside the body hitbox (`alpha >= 32`), excluding the 1px rim.
    pub fn is_hit(&self, x: i32, y: i32) -> bool {
        if x < 0 || y < 0 {
            return false;
        }
        let (x, y) = (x as u32, y as u32);
        let w = self.pixmap.width();
        let h = self.pixmap.height();
        if x >= w || y >= h {
            return false;
        }
        let idx = (y as usize) * (w as usize) + (x as usize);
        self.hit_mask[idx] >= HITBOX_ALPHA_THRESHOLD
    }

    /// Returns whether `(x, y)` hits the Head (upper 45% of content bbox), Body (lower 55%), or None.
    pub fn hit_zone(&self, x: i32, y: i32) -> HitZone {
        if !self.is_hit(x, y) {
            return HitZone::None;
        }
        let Some((min_y, max_y)) = self.content_y_bounds else {
            return HitZone::Body;
        };
        let span = max_y.saturating_sub(min_y).max(1) as f32;
        let rel = (y as f32 - min_y as f32) / span;
        if rel <= 0.45 {
            HitZone::Head
        } else {
            HitZone::Body
        }
    }

    /// Renders Noctis the Cyber Cat with a default neutral pose and 1px dynamic rim outline.
    pub fn render_noctis(&mut self, phase: f32, rim_rgba: [u8; 4]) {
        self.render_noctis_pose(
            &RenderPose {
                phase,
                ..RenderPose::default()
            },
            rim_rgba,
        );
    }

    /// Renders Noctis the Cyber Cat with squash/stretch, spring ears/tail, eye-tracking,
    /// expression state, optional `!` Coyote Time badge, and 1px dynamic rim outline.
    pub fn render_noctis_pose(&mut self, pose: &RenderPose, rim_rgba: [u8; 4]) {
        self.render_noctis_pose_with_thumb(pose, rim_rgba, None);
    }

    /// Renders Noctis with optional tangible held thumbnail & 4 literal v0.9.5 action animations.
    pub fn render_noctis_pose_with_thumb(
        &mut self,
        pose: &RenderPose,
        rim_rgba: [u8; 4],
        thumb: Option<&HeldThumbnail>,
    ) {
        self.pixmap.fill(Color::TRANSPARENT);

        let w = self.pixmap.width() as f32;
        let h = self.pixmap.height() as f32;
        let s = w.min(h) / 256.0;
        let cx = w * 0.5;
        let cy = h * 0.5;
        let stomp_bob = if pose.action_anim == ActionAnim::Compressing {
            -((pose.action_phase * 9.0).sin().abs()) * 20.0
        } else {
            0.0
        };
        let bob = (pose.phase.sin() * 2.5
            + if pose.show_headphones {
                pose.head_bob * 4.5
            } else {
                0.0
            }
            + stomp_bob)
            * s;
        let tail_sway = ((pose.phase * 1.6).cos() * 6.0 + pose.tail_spring) * s;
        let ear_deflect = pose.ear_spring * s;
        let blink = pose.expression == PetExpression::Normal && (pose.phase.rem_euclid(TAU)) > 5.95;

        let eye_dx = pose.eye_offset.0.clamp(-4.5, 4.5) * s;
        let eye_dy = pose.eye_offset.1.clamp(-4.5, 4.5) * s;
        let left_paw_lift = if pose.walk_cycle > 0.0 {
            (pose.walk_cycle.sin().max(0.0)) * 5.0 * s
        } else {
            0.0
        };
        let right_paw_lift = if pose.walk_cycle > 0.0 {
            ((-pose.walk_cycle.sin()).max(0.0)) * 5.0 * s
        } else {
            0.0
        };

        // Bottom-anchored squash & stretch + rare quirk tilt + horizontal flip (`auto_flip_x`).
        let flip_x = if pose.facing_right { 1.0 } else { -1.0 };
        let foot_y = cy + 83.0 * s;
        let quirk_skew = if pose.rare_quirk_phase > 0.0 {
            (pose.rare_quirk_phase).sin() * 0.14
        } else {
            0.0
        };
        let mut effective_pose = *pose;
        if pose.action_anim == ActionAnim::ScanningOcr {
            effective_pose.show_glasses = true;
        }
        let breath = (pose.phase * 1.15).sin() * 0.025;
        let ear_twitch = if (pose.phase * 0.45).sin() > 0.96 {
            (pose.phase * 18.0).sin() * 3.0
        } else {
            0.0
        };
        let rig_tx = Transform::from_translate(-cx, -foot_y)
            .post_concat(Transform::from_skew(quirk_skew, 0.0))
            .post_scale(
                pose.squash_x * flip_x * (1.0 - breath * 0.7) * if pose.action_anim == ActionAnim::Compressing {
                    1.0 + (pose.action_phase * 9.0).cos() * 0.06
                } else {
                    1.0
                },
                pose.squash_y * (1.0 + breath) * if pose.action_anim == ActionAnim::Compressing {
                    1.0 - (pose.action_phase * 9.0).cos() * 0.06
                } else {
                    1.0
                },
            )
            .post_translate(cx, foot_y);
        let _ = effective_pose;

        // Higher-contrast cel-shaded palette so Noctis pops cleanly on dark IDEs/wallpapers.
        let body_color = Color::from_rgba8(0x1B, 0x23, 0x42, 0xFF);
        let crown_highlight = Color::from_rgba8(0x2E, 0x3C, 0x6B, 0xC8);
        let slate_color = Color::from_rgba8(0x26, 0x33, 0x5C, 0xFF);
        let scarf_color = Color::from_rgba8(0x43, 0x38, 0xCA, 0xFF);
        let inner_ear_color = Color::from_rgba8(0xA5, 0xB4, 0xFC, 0xFF);
        let bell_gold = Color::from_rgba8(0xFB, 0xBF, 0x24, 0xFF);
        let blush_pink = Color::from_rgba8(0xF4, 0x72, 0xB6, if pose.expression == PetExpression::Happy { 0x99 } else { 0x55 });
        let white_catch = Color::from_rgba8(0xFF, 0xFF, 0xFF, 0xFF);
        let seam_color = Color::from_rgba8(0x33, 0x44, 0x77, 0xFF);
        let indigo = Color::from_rgba8(
            pose.accent_rgba[0],
            pose.accent_rgba[1],
            pose.accent_rgba[2],
            pose.accent_rgba[3],
        );
        let glint = Color::from_rgba8(0xE0, 0xE7, 0xFF, 0xFF);

        // 1. Cyber tail behind body.
        if let Some(tail_path) = {
            let mut pb = PathBuilder::new();
            pb.move_to(cx + 28.0 * s, cy + 54.0 * s + bob);
            pb.cubic_to(
                cx + 76.0 * s + tail_sway * 0.4,
                cy + 58.0 * s + bob,
                cx + 88.0 * s + tail_sway,
                cy + 14.0 * s + bob,
                cx + 66.0 * s + tail_sway,
                cy - 8.0 * s + bob,
            );
            pb.finish()
        } {
            let mut paint = Paint::default();
            paint.set_color(body_color);
            paint.anti_alias = true;
            let stroke = Stroke {
                width: 14.0 * s,
                line_cap: LineCap::Round,
                ..Stroke::default()
            };
            self.pixmap
                .stroke_path(&tail_path, &paint, &stroke, rig_tx, None);

            let mut tip_paint = Paint::default();
            tip_paint.set_color(indigo);
            tip_paint.anti_alias = true;
            fill_ellipse_tx(
                &mut self.pixmap,
                cx + 66.0 * s + tail_sway,
                cy - 8.0 * s + bob,
                5.0 * s,
                5.0 * s,
                &tip_paint,
                rig_tx,
            );
        }

        // 2. Torso, paws, and chest patch.
        let mut body_paint = Paint::default();
        body_paint.set_color(body_color);
        body_paint.anti_alias = true;
        fill_ellipse_tx(
            &mut self.pixmap,
            cx,
            cy + 36.0 * s + bob,
            48.0 * s,
            44.0 * s,
            &body_paint,
            rig_tx,
        );

        fill_ellipse_tx(
            &mut self.pixmap,
            cx - 22.0 * s,
            cy + 74.0 * s + bob - left_paw_lift,
            14.0 * s,
            9.0 * s,
            &body_paint,
            rig_tx,
        );
        fill_ellipse_tx(
            &mut self.pixmap,
            cx + 22.0 * s,
            cy + 74.0 * s + bob - right_paw_lift,
            14.0 * s,
            9.0 * s,
            &body_paint,
            rig_tx,
        );

        let mut chest_paint = Paint::default();
        chest_paint.set_color(slate_color);
        chest_paint.anti_alias = true;
        fill_ellipse_tx(
            &mut self.pixmap,
            cx,
            cy + 44.0 * s + bob,
            24.0 * s,
            21.0 * s,
            &chest_paint,
            rig_tx,
        );

        // 3. Fluffy chibi ears (outer silhouette + soft #A5B4FC inner ears + micro twitch).
        let left_ear_outer = [
            (cx - 50.0 * s, cy - 28.0 * s + bob),
            (cx - 54.0 * s - ear_deflect * 0.35, cy - 86.0 * s + bob + ear_deflect + ear_twitch),
            (cx - 10.0 * s, cy - 54.0 * s + bob),
        ];
        let right_ear_outer = [
            (cx + 50.0 * s, cy - 28.0 * s + bob),
            (cx + 54.0 * s + ear_deflect * 0.35, cy - 86.0 * s + bob + ear_deflect - ear_twitch * 0.4),
            (cx + 10.0 * s, cy - 54.0 * s + bob),
        ];
        fill_triangle_tx(&mut self.pixmap, left_ear_outer, &body_paint, rig_tx);
        fill_triangle_tx(&mut self.pixmap, right_ear_outer, &body_paint, rig_tx);

        let mut indigo_paint = Paint::default();
        indigo_paint.set_color(indigo);
        indigo_paint.anti_alias = true;
        let mut inner_ear_paint = Paint::default();
        inner_ear_paint.set_color(inner_ear_color);
        inner_ear_paint.anti_alias = true;
        let left_ear_inner = [
            (cx - 41.0 * s, cy - 39.0 * s + bob),
            (cx - 44.0 * s - ear_deflect * 0.25, cy - 70.0 * s + bob + ear_deflect * 0.8 + ear_twitch * 0.8),
            (cx - 21.0 * s, cy - 52.0 * s + bob),
        ];
        let right_ear_inner = [
            (cx + 41.0 * s, cy - 39.0 * s + bob),
            (cx + 44.0 * s + ear_deflect * 0.25, cy - 70.0 * s + bob + ear_deflect * 0.8 - ear_twitch * 0.3),
            (cx + 21.0 * s, cy - 52.0 * s + bob),
        ];
        fill_triangle_tx(&mut self.pixmap, left_ear_inner, &inner_ear_paint, rig_tx);
        fill_triangle_tx(&mut self.pixmap, right_ear_inner, &inner_ear_paint, rig_tx);

        // 4. Rounder chibi head, soft crown cel-shading highlight, scarf & golden bell.
        fill_ellipse_tx(
            &mut self.pixmap,
            cx,
            cy - 17.0 * s + bob,
            56.0 * s,
            47.0 * s,
            &body_paint,
            rig_tx,
        );

        let mut crown_paint = Paint::default();
        crown_paint.set_color(crown_highlight);
        crown_paint.anti_alias = true;
        fill_ellipse_tx(
            &mut self.pixmap,
            cx - 8.0 * s,
            cy - 44.0 * s + bob,
            32.0 * s,
            13.0 * s,
            &crown_paint,
            rig_tx,
        );

        let mut seam_paint = Paint::default();
        seam_paint.set_color(seam_color);
        seam_paint.anti_alias = true;

        // Cozy indigo scarf/collar + shining golden bell.
        let mut scarf_paint = Paint::default();
        scarf_paint.set_color(scarf_color);
        scarf_paint.anti_alias = true;
        fill_ellipse_tx(
            &mut self.pixmap,
            cx,
            cy + 20.0 * s + bob,
            36.0 * s,
            9.5 * s,
            &scarf_paint,
            rig_tx,
        );
        let mut bell_paint = Paint::default();
        bell_paint.set_color(bell_gold);
        bell_paint.anti_alias = true;
        fill_ellipse_tx(
            &mut self.pixmap,
            cx,
            cy + 25.0 * s + bob,
            7.2 * s,
            7.2 * s,
            &bell_paint,
            rig_tx,
        );
        let mut white_paint = Paint::default();
        white_paint.set_color(white_catch);
        white_paint.anti_alias = true;
        fill_ellipse_tx(
            &mut self.pixmap,
            cx - 2.2 * s,
            cy + 22.8 * s + bob,
            2.1 * s,
            2.1 * s,
            &white_paint,
            rig_tx,
        );

        // Two clear chibi front paws resting forward (visible when holding items).
        fill_ellipse_tx(
            &mut self.pixmap,
            cx - 26.0 * s,
            cy + 36.0 * s + bob,
            11.0 * s,
            9.5 * s,
            &slate_color_paint(slate_color),
            rig_tx,
        );
        fill_ellipse_tx(
            &mut self.pixmap,
            cx + 26.0 * s,
            cy + 36.0 * s + bob,
            11.0 * s,
            9.5 * s,
            &slate_color_paint(slate_color),
            rig_tx,
        );

        // Soft cheek blush (brighter pink/lavender on Happy).
        let mut blush_paint = Paint::default();
        blush_paint.set_color(blush_pink);
        blush_paint.anti_alias = true;
        fill_ellipse_tx(&mut self.pixmap, cx - 33.0 * s, cy - 2.0 * s + bob, 9.0 * s, 5.2 * s, &blush_paint, rig_tx);
        fill_ellipse_tx(&mut self.pixmap, cx + 33.0 * s, cy - 2.0 * s + bob, 9.0 * s, 5.2 * s, &blush_paint, rig_tx);

        // 5. Eyes by expression (Normal + blink, Happy arcs, Shock wide + glint).
        let mut glint_paint = Paint::default();
        glint_paint.set_color(glint);
        glint_paint.anti_alias = true;

        match pose.expression {
            PetExpression::Happy => {
                let stroke = Stroke {
                    width: 4.0 * s,
                    line_cap: LineCap::Round,
                    ..Stroke::default()
                };
                for sign in [-1.0_f32, 1.0_f32] {
                    let ex = cx + sign * 20.0 * s;
                    let ey = cy - 14.0 * s + bob;
                    let mut pb = PathBuilder::new();
                    pb.move_to(ex - 9.0 * s, ey + 3.0 * s);
                    pb.quad_to(ex, ey - 10.0 * s, ex + 9.0 * s, ey + 3.0 * s);
                    if let Some(path) = pb.finish() {
                        self.pixmap
                            .stroke_path(&path, &indigo_paint, &stroke, rig_tx, None);
                    }
                }
            }
            PetExpression::Shock => {
                for sign in [-1.0_f32, 1.0_f32] {
                    let ex = cx + sign * 20.0 * s;
                    let ey = cy - 16.0 * s + bob;
                    fill_ellipse_tx(&mut self.pixmap, ex, ey, 11.5 * s, 13.5 * s, &indigo_paint, rig_tx);
                    fill_ellipse_tx(
                        &mut self.pixmap,
                        ex + eye_dx * 0.4,
                        ey + eye_dy * 0.4,
                        3.5 * s,
                        3.5 * s,
                        &glint_paint,
                        rig_tx,
                    );
                }
            }
            PetExpression::Sleepy => {
                let stroke = Stroke {
                    width: 3.5 * s,
                    line_cap: LineCap::Round,
                    ..Stroke::default()
                };
                for sign in [-1.0_f32, 1.0_f32] {
                    let ex = cx + sign * 20.0 * s;
                    let ey = cy - 15.0 * s + bob;
                    let mut pb = PathBuilder::new();
                    pb.move_to(ex - 9.0 * s, ey - 2.0 * s);
                    pb.quad_to(ex, ey + 6.0 * s, ex + 9.0 * s, ey - 2.0 * s);
                    if let Some(path) = pb.finish() {
                        self.pixmap
                            .stroke_path(&path, &indigo_paint, &stroke, rig_tx, None);
                    }
                }
            }
            PetExpression::Normal if blink => {
                let stroke = Stroke {
                    width: 3.5 * s,
                    line_cap: LineCap::Round,
                    ..Stroke::default()
                };
                for sign in [-1.0_f32, 1.0_f32] {
                    let mut pb = PathBuilder::new();
                    pb.move_to(cx + (sign * 20.0 - 9.0) * s, cy - 16.0 * s + bob);
                    pb.line_to(cx + (sign * 20.0 + 9.0) * s, cy - 16.0 * s + bob);
                    if let Some(path) = pb.finish() {
                        self.pixmap
                            .stroke_path(&path, &indigo_paint, &stroke, rig_tx, None);
                    }
                }
            }
            PetExpression::Normal => {
                for sign in [-1.0_f32, 1.0_f32] {
                    let ex = cx + sign * 21.0 * s;
                    let ey = cy - 15.0 * s + bob;
                    fill_ellipse_tx(&mut self.pixmap, ex, ey, 11.2 * s, 13.0 * s, &indigo_paint, rig_tx);
                    // Primary bright white catchlight + secondary sparkle dot.
                    fill_ellipse_tx(
                        &mut self.pixmap,
                        ex + 2.8 * s + eye_dx * flip_x * 0.8,
                        ey - 4.0 * s + eye_dy * 0.8,
                        4.0 * s,
                        4.5 * s,
                        &white_paint,
                        rig_tx,
                    );
                    fill_ellipse_tx(
                        &mut self.pixmap,
                        ex - 3.2 * s + eye_dx * flip_x * 0.5,
                        ey + 3.8 * s + eye_dy * 0.5,
                        2.1 * s,
                        2.1 * s,
                        &glint_paint,
                        rig_tx,
                    );
                }
            }
        }

        // Cute small nose + `:3` cat mouth.
        let nose = [
            (cx - 3.8 * s, cy - 3.5 * s + bob),
            (cx + 3.8 * s, cy - 3.5 * s + bob),
            (cx, cy + 1.2 * s + bob),
        ];
        fill_triangle_tx(&mut self.pixmap, nose, &inner_ear_paint, rig_tx);
        let mouth_stroke = Stroke {
            width: 2.2 * s,
            line_cap: LineCap::Round,
            ..Stroke::default()
        };
        let mut ml = PathBuilder::new();
        ml.move_to(cx, cy + 1.5 * s + bob);
        ml.quad_to(cx - 4.5 * s, cy + 7.0 * s + bob, cx - 8.5 * s, cy + 2.8 * s + bob);
        if let Some(p) = ml.finish() {
            self.pixmap.stroke_path(&p, &inner_ear_paint, &mouth_stroke, rig_tx, None);
        }
        let mut mr = PathBuilder::new();
        mr.move_to(cx, cy + 1.5 * s + bob);
        mr.quad_to(cx + 4.5 * s, cy + 7.0 * s + bob, cx + 8.5 * s, cy + 2.8 * s + bob);
        if let Some(p) = mr.finish() {
            self.pixmap.stroke_path(&p, &inner_ear_paint, &mouth_stroke, rig_tx, None);
        }

        // Contextual prop: headphones for VibingMusic.
        if pose.show_headphones {
            let mut band_paint = Paint::default();
            band_paint.set_color(Color::from_rgba8(0x25, 0x32, 0x5C, 0xFF));
            band_paint.anti_alias = true;
            let band_stroke = Stroke {
                width: 8.0 * s,
                line_cap: LineCap::Round,
                ..Stroke::default()
            };
            let mut pb = PathBuilder::new();
            pb.move_to(cx - 52.0 * s, cy - 18.0 * s + bob);
            pb.cubic_to(
                cx - 54.0 * s,
                cy - 76.0 * s + bob,
                cx + 54.0 * s,
                cy - 76.0 * s + bob,
                cx + 52.0 * s,
                cy - 18.0 * s + bob,
            );
            if let Some(band) = pb.finish() {
                self.pixmap
                    .stroke_path(&band, &band_paint, &band_stroke, rig_tx, None);
            }
            for sign in [-1.0_f32, 1.0_f32] {
                let hx = cx + sign * 53.0 * s;
                let hy = cy - 14.0 * s + bob;
                fill_ellipse_tx(&mut self.pixmap, hx, hy, 12.0 * s, 18.0 * s, &band_paint, rig_tx);
                fill_ellipse_tx(&mut self.pixmap, hx, hy, 6.0 * s, 10.0 * s, &indigo_paint, rig_tx);
            }
        }

        // Contextual prop: sleek cyber glasses.
        if pose.show_glasses {
            let mut frame_paint = Paint::default();
            frame_paint.set_color(Color::from_rgba8(0x81, 0x8C, 0xF8, 0xFF));
            frame_paint.anti_alias = true;
            let frame_stroke = Stroke {
                width: 3.0 * s,
                line_cap: LineCap::Round,
                ..Stroke::default()
            };
            for sign in [-1.0_f32, 1.0_f32] {
                let gx = cx + sign * 20.0 * s;
                let gy = cy - 16.0 * s + bob;
                let mut pb = PathBuilder::new();
                pb.move_to(gx - 13.0 * s, gy - 8.0 * s);
                pb.line_to(gx + 13.0 * s, gy - 8.0 * s);
                pb.line_to(gx + 12.0 * s, gy + 9.0 * s);
                pb.line_to(gx - 12.0 * s, gy + 9.0 * s);
                pb.close();
                if let Some(lens) = pb.finish() {
                    self.pixmap
                        .stroke_path(&lens, &frame_paint, &frame_stroke, rig_tx, None);
                }
            }
            let mut bridge = PathBuilder::new();
            bridge.move_to(cx - 7.0 * s, cy - 16.0 * s + bob);
            bridge.line_to(cx + 7.0 * s, cy - 16.0 * s + bob);
            if let Some(bp) = bridge.finish() {
                self.pixmap
                    .stroke_path(&bp, &frame_paint, &frame_stroke, rig_tx, None);
            }
        }

        // Subtle floating greeting heart/spark badge when two pets pass each other.
        if pose.show_greeting {
            let hx = cx;
            let hy = cy - 92.0 * s + (pose.phase * 3.0).sin() * 3.0 * s;
            fill_ellipse_tx(&mut self.pixmap, hx - 5.0 * s, hy, 6.0 * s, 6.0 * s, &indigo_paint, Transform::identity());
            fill_ellipse_tx(&mut self.pixmap, hx + 5.0 * s, hy, 6.0 * s, 6.0 * s, &indigo_paint, Transform::identity());
            let tip = [
                (hx - 10.5 * s, hy + 2.0 * s),
                (hx + 10.5 * s, hy + 2.0 * s),
                (hx, hy + 14.0 * s),
            ];
            fill_triangle_tx(&mut self.pixmap, tip, &indigo_paint, Transform::identity());
        }

        // Subtle upright "z" badge while napping.
        if pose.expression == PetExpression::Sleepy {
            let zx = cx + 44.0 * s;
            let zy = cy - 72.0 * s + (pose.phase * 1.1).sin() * 4.0 * s;
            let z_stroke = Stroke {
                width: 3.5 * s,
                line_cap: LineCap::Round,
                ..Stroke::default()
            };
            let mut pb = PathBuilder::new();
            pb.move_to(zx - 8.0 * s, zy - 8.0 * s);
            pb.line_to(zx + 8.0 * s, zy - 8.0 * s);
            pb.line_to(zx - 8.0 * s, zy + 8.0 * s);
            pb.line_to(zx + 8.0 * s, zy + 8.0 * s);
            if let Some(zpath) = pb.finish() {
                self.pixmap
                    .stroke_path(&zpath, &glint_paint, &z_stroke, Transform::identity(), None);
            }
        }

        // Optional upright `!` Coyote Time alert badge (never flipped).
        if pose.show_exclamation {
            draw_exclamation_badge(&mut self.pixmap, cx, cy, s);
        }

        // Optional FileDropHover soft indigo glow halo inside canvas bounds.
        if pose.show_drop_glow {
            draw_drop_glow(&mut self.pixmap, cx, cy, s);
        }

        // Optional Visual Pomodoro progress aura ring around Noctis.
        if let Some(progress) = pose.pomodoro_progress {
            draw_pomodoro_ring(&mut self.pixmap, cx, cy, s, progress, pose.pomodoro_is_break);
        }

        // Optional subtle water-drop Wellness Nudge icon (60+ min continuous activity).
        if pose.show_wellness_nudge {
            draw_wellness_nudge(&mut self.pixmap, cx, cy, s);
        }

        // Tangible File Holding & 4 Literal v0.9.5 Action Animations inside safe bounds.
        if pose.action_anim == ActionAnim::Compressing {
            let squish = 0.55 + ((pose.action_phase * 9.0).sin().abs()) * 0.45;
            let fw = 48.0 * s;
            let fh = 26.0 * s * squish;
            let fx = cx - fw * 0.5;
            let fy = cy + 84.0 * s - fh;
            draw_held_card(&mut self.pixmap, fx, fy, fw, fh, HeldItemKind::Image, thumb);
        } else if pose.action_anim == ActionAnim::Zipping {
            let fw = 52.0 * s;
            let fh = 38.0 * s;
            let fx = cx - fw * 0.5;
            let fy = cy + 32.0 * s + bob * 0.4;
            draw_held_card(&mut self.pixmap, fx, fy, fw, fh, HeldItemKind::Folder, None);
            // Zipper track & moving slider pulling closed.
            let zip_t = ((pose.action_phase * 1.4).sin() * 0.5 + 0.5).clamp(0.05, 0.95);
            let mut z_paint = Paint::default();
            z_paint.set_color(Color::from_rgba8(0xC7, 0xD2, 0xFE, 0xFF));
            z_paint.anti_alias = true;
            let z_stroke = Stroke {
                width: 3.0 * s,
                line_cap: LineCap::Round,
                ..Stroke::default()
            };
            let mut pb = PathBuilder::new();
            pb.move_to(fx + 6.0 * s, fy + fh * 0.5);
            pb.line_to(fx + fw - 6.0 * s, fy + fh * 0.5);
            if let Some(p) = pb.finish() {
                self.pixmap
                    .stroke_path(&p, &z_paint, &z_stroke, Transform::identity(), None);
            }
            let pull_x = fx + 8.0 * s + (fw - 16.0 * s) * zip_t;
            let mut pull_paint = Paint::default();
            pull_paint.set_color(Color::from_rgba8(0x63, 0x66, 0xF1, 0xFF));
            fill_ellipse_tx(
                &mut self.pixmap,
                pull_x,
                fy + fh * 0.5,
                5.0 * s,
                5.0 * s,
                &pull_paint,
                Transform::identity(),
            );
        } else if pose.action_anim == ActionAnim::ScanningOcr {
            // Ensure glasses appear on Noctis while scanning text.
            let mut g_paint = Paint::default();
            g_paint.set_color(Color::from_rgba8(0xC7, 0xD2, 0xFE, 0xDD));
            g_paint.anti_alias = true;
            let g_stroke = Stroke {
                width: 3.0 * s,
                ..Stroke::default()
            };
            stroke_arc(&mut self.pixmap, cx - 18.0 * s, cy - 16.0 * s + bob, 11.0 * s, 0.0, TAU, &g_paint, &g_stroke);
            stroke_arc(&mut self.pixmap, cx + 18.0 * s, cy - 16.0 * s + bob, 11.0 * s, 0.0, TAU, &g_paint, &g_stroke);

            let fw = 44.0 * s;
            let fh = 50.0 * s;
            let fx = cx - fw * 0.5;
            let fy = cy + 24.0 * s + bob * 0.2;
            draw_held_card(&mut self.pixmap, fx, fy, fw, fh, HeldItemKind::Document, thumb);
            let scan_y = fy + 6.0 * s + ((pose.action_phase * 2.2).sin() * 0.5 + 0.5) * (fh - 12.0 * s);
            let mut beam = Paint::default();
            beam.set_color(Color::from_rgba8(0x63, 0x66, 0xF1, 0xE6));
            let b_stroke = Stroke {
                width: 3.5 * s,
                line_cap: LineCap::Round,
                ..Stroke::default()
            };
            let mut pb = PathBuilder::new();
            pb.move_to(fx - 4.0 * s, scan_y);
            pb.line_to(fx + fw + 4.0 * s, scan_y);
            if let Some(p) = pb.finish() {
                self.pixmap.stroke_path(&p, &beam, &b_stroke, Transform::identity(), None);
            }
        } else if pose.action_anim == ActionAnim::Organizing {
            let sway = (pose.action_phase * 5.0).sin() * 10.0 * s;
            draw_held_card(
                &mut self.pixmap,
                cx - 64.0 * s,
                cy + 26.0 * s + sway,
                34.0 * s,
                28.0 * s,
                HeldItemKind::Folder,
                None,
            );
            draw_held_card(
                &mut self.pixmap,
                cx + 30.0 * s,
                cy + 26.0 * s - sway,
                34.0 * s,
                28.0 * s,
                HeldItemKind::Archive,
                None,
            );
        } else if let Some(kind) = pose.held_item {
            let fw = 40.0 * s;
            let fh = 40.0 * s;
            draw_held_card(
                &mut self.pixmap,
                cx - fw * 0.5,
                cy + 28.0 * s + bob * 0.5,
                fw,
                fh,
                kind,
                thumb,
            );
        }

        // Snapshot body alpha into hit_mask BEFORE adding the 1px rim outline.
        let width = self.pixmap.width() as usize;
        let height = self.pixmap.height() as usize;
        self.content_y_bounds = snapshot_hit_mask(&self.pixmap, &mut self.hit_mask);

        // Apply 1px dynamic rim outline on transparent pixels 4-adjacent to the body silhouette.
        let rim_a = rim_rgba[3];
        let rim_pm_r = premultiply(rim_rgba[0], rim_a);
        let rim_pm_g = premultiply(rim_rgba[1], rim_a);
        let rim_pm_b = premultiply(rim_rgba[2], rim_a);
        let dst = self.pixmap.data_mut();
        for y in 0..height {
            let row = y * width;
            for x in 0..width {
                let idx = row + x;
                if self.hit_mask[idx] >= HITBOX_ALPHA_THRESHOLD {
                    continue;
                }
                let has_neighbor = (x > 0 && self.hit_mask[idx - 1] >= HITBOX_ALPHA_THRESHOLD)
                    || (x + 1 < width && self.hit_mask[idx + 1] >= HITBOX_ALPHA_THRESHOLD)
                    || (y > 0 && self.hit_mask[idx - width] >= HITBOX_ALPHA_THRESHOLD)
                    || (y + 1 < height && self.hit_mask[idx + width] >= HITBOX_ALPHA_THRESHOLD);
                if has_neighbor {
                    let o = idx * 4;
                    dst[o] = rim_pm_r;
                    dst[o + 1] = rim_pm_g;
                    dst[o + 2] = rim_pm_b;
                    dst[o + 3] = rim_a;
                }
            }
        }

        // Convert premultiplied RGBA -> premultiplied BGRA for Win32 DIBSection.
        rgba_to_bgra(&self.pixmap, &mut self.bgra_buffer);
    }

    /// Renders a sprite from a loaded `.petpack` with bottom-anchored breathing, music head-bob,
    /// `auto_flip_x`, Pomodoro aura ring, Coyote `!` badge, wellness nudge, and `alpha >= 32` hitbox.
    pub fn render_sprite_pose(
        &mut self,
        pack: &SpriteSheetPack,
        state_key: &str,
        pose: &RenderPose,
        rim_rgba: [u8; 4],
        thumb: Option<&HeldThumbnail>,
    ) {
        self.render_sprite_pose_with_transition(pack, state_key, None, pose, rim_rgba, thumb);
    }

    pub fn render_sprite_pose_with_transition(
        &mut self,
        pack: &SpriteSheetPack,
        state_key: &str,
        _prev_state_key: Option<&str>,
        pose: &RenderPose,
        _rim_rgba: [u8; 4],
        thumb: Option<&HeldThumbnail>,
    ) {
        self.pixmap.fill(Color::TRANSPARENT);

        let w = self.pixmap.width() as f32;
        let h = self.pixmap.height() as f32;
        let s = w.min(h) / 256.0;
        let cx = w * 0.5;
        let cy = h * 0.5;

        let Some(sprite_pm) = pack.resolve_sprite(state_key) else {
            rgba_to_bgra(&self.pixmap, &mut self.bgra_buffer);
            self.hit_mask.fill(0);
            return;
        };

        let sw = sprite_pm.width() as f32;
        let sh = sprite_pm.height() as f32;
        // Leave a small margin so Pomodoro ring & breathing never clip at canvas edges.
        let fit_scale = (w.min(h) * 0.90) / sw.max(sh).max(1.0);
        let flip_x = if pack.auto_flip_x && !pose.facing_right {
            -1.0
        } else {
            1.0
        };

        // Idle breathing (±2% squash-stretch) + smooth rhythmic groove nod + stomp/walk hops.
        let breath = (pose.phase * 1.15).sin() * 0.02;
        let bass = if state_key == "vibing_music" {
            pose.bass_pulse.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let groove = if state_key == "vibing_music" {
            (pose.phase * 2.4).sin().abs()
        } else {
            0.0
        };
        let music_sway = if state_key == "vibing_music" {
            (pose.phase * 1.2).sin() * 0.042
        } else {
            0.0
        };
        let sing_pulse = if pose.is_singing && state_key == "vibing_music" {
            (pose.phase * 5.2).sin().abs() * 0.015
        } else {
            0.0
        };
        let music_bounce = if state_key == "vibing_music" {
            groove * 0.018 + bass * 0.022 + sing_pulse
        } else if state_key == "petted" {
            pose.head_bob.abs() * 0.022
        } else {
            0.0
        };
        let stomp_y = if pose.action_anim == ActionAnim::Compressing {
            -((pose.action_phase * 9.0).sin().abs()) * 14.0 * s
        } else {
            0.0
        };
        let is_walking = state_key.starts_with("walk_");
        let walk_hop = if is_walking && pose.walk_cycle > 0.0 {
            -((pose.walk_cycle.sin().abs()) * 3.5 * s)
        } else {
            0.0
        };
        let walk_skew = if is_walking && pose.walk_cycle > 0.0 {
            pose.walk_cycle.cos() * 0.032
        } else {
            0.0
        };
        let climb_bob = if state_key == "climb_1" || state_key == "climb_2" {
            (pose.phase * 5.2).sin() * 4.0 * s
        } else {
            0.0
        };
        let bob_y = (if state_key == "vibing_music" {
            -(groove * 3.2 + bass * 2.6) * s
        } else if state_key == "petted" {
            -pose.head_bob.abs() * 4.0 * s
        } else {
            0.0
        }) + stomp_y
            + walk_hop
            + climb_bob;
        let quirk_skew = if pose.rare_quirk_phase > 0.0 {
            pose.rare_quirk_phase.sin() * 0.10
        } else if pose.drag_tilt.abs() > 0.001 {
            pose.drag_tilt.clamp(-0.22, 0.22)
        } else if state_key == "vibing_music" {
            music_sway
        } else {
            walk_skew
        };

        let foot_y = h - 6.0 * s;
        let (tr_sx, tr_sy) = transition_micro_squash(pose.transition_t);
        let scale_x =
            fit_scale * pose.squash_x * tr_sx * flip_x * (1.0 - breath * 0.65 + music_bounce * 0.5);
        let scale_y = fit_scale * pose.squash_y * tr_sy * (1.0 + breath + music_bounce);

        let tx = Transform::from_translate(-sw * 0.5, -sh)
            .post_concat(Transform::from_skew(quirk_skew, 0.0))
            .post_scale(scale_x, scale_y)
            .post_translate(cx, foot_y + bob_y);

        let paint = PixmapPaint {
            opacity: 1.0,
            quality: FilterQuality::Bilinear,
            ..PixmapPaint::default()
        };
        self.pixmap.draw_pixmap(0, 0, sprite_pm.as_ref(), &paint, tx, None);

        // Optional overlays (never flipped)
        if pose.show_exclamation {
            draw_exclamation_badge(&mut self.pixmap, cx, cy, s);
        }
        if pose.show_drop_glow {
            draw_drop_glow(&mut self.pixmap, cx, cy, s);
        }
        if let Some(progress) = pose.pomodoro_progress {
            draw_pomodoro_ring(&mut self.pixmap, cx, cy, s, progress, pose.pomodoro_is_break);
        }
        if pose.show_wellness_nudge {
            draw_wellness_nudge(&mut self.pixmap, cx, cy, s);
        }
        if pose.action_anim == ActionAnim::ScanningOcr {
            let fx = cx - 28.0 * s;
            let fw = 56.0 * s;
            let scan_y = cy + 20.0 * s + ((pose.action_phase * 2.4).sin() * 0.5 + 0.5) * 44.0 * s;
            let mut beam = Paint::default();
            beam.set_color(Color::from_rgba8(0x63, 0x66, 0xF1, 0xE6));
            let b_stroke = Stroke {
                width: 3.5 * s,
                line_cap: LineCap::Round,
                ..Stroke::default()
            };
            let mut pb = PathBuilder::new();
            pb.move_to(fx, scan_y);
            pb.line_to(fx + fw, scan_y);
            if let Some(p) = pb.finish() {
                self.pixmap
                    .stroke_path(&p, &beam, &b_stroke, Transform::identity(), None);
            }
        }
        if let Some(th) = thumb {
            draw_held_card(
                &mut self.pixmap,
                cx - 18.0 * s,
                cy + 36.0 * s + bob_y * 0.3,
                36.0 * s,
                36.0 * s,
                pose.held_item.unwrap_or(HeldItemKind::Image),
                Some(th),
            );
        }

        // Accurate hitbox directly from sprite alpha (`alpha >= HITBOX_ALPHA_THRESHOLD`)
        self.content_y_bounds = snapshot_hit_mask(&self.pixmap, &mut self.hit_mask);

        // Floating click-through mini emote particles (never inflate hitbox)
        let emote_key = if pose.show_headphones && state_key != "vibing_music" && state_key != "petted" {
            "vibing_music"
        } else {
            state_key
        };
        draw_sprite_emotes(&mut self.pixmap, emote_key, cx, cy, s, pose.phase, pose.accent_rgba);

        rgba_to_bgra(&self.pixmap, &mut self.bgra_buffer);
    }
}

fn snapshot_hit_mask(pixmap: &Pixmap, hit_mask: &mut [u8]) -> Option<(u32, u32)> {
    let src = pixmap.data();
    let w = pixmap.width() as usize;
    let h = pixmap.height() as usize;
    let mut min_y: Option<u32> = None;
    let mut max_y: Option<u32> = None;
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let idx = row + x;
            let a = src[idx * 4 + 3];
            hit_mask[idx] = a;
            if a >= HITBOX_ALPHA_THRESHOLD {
                let yu = y as u32;
                min_y = Some(min_y.map_or(yu, |m| m.min(yu)));
                max_y = Some(max_y.map_or(yu, |m| m.max(yu)));
            }
        }
    }
    min_y.zip(max_y)
}

fn rgba_to_bgra(pixmap: &Pixmap, bgra_buffer: &mut [u8]) {
    let src = pixmap.data();
    let count = (pixmap.width() as usize) * (pixmap.height() as usize);
    for i in 0..count {
        let o = i * 4;
        bgra_buffer[o] = src[o + 2];
        bgra_buffer[o + 1] = src[o + 1];
        bgra_buffer[o + 2] = src[o];
        bgra_buffer[o + 3] = src[o + 3];
    }
}

fn draw_sprite_emotes(
    pixmap: &mut Pixmap,
    state_key: &str,
    cx: f32,
    cy: f32,
    s: f32,
    phase: f32,
    accent: [u8; 4],
) {
    match state_key {
        "petted" => {
            // 3 rising rosy hearts
            for i in 0..3 {
                let t = (phase * 0.65 + i as f32 * 0.33).fract();
                let alpha = ((1.0 - t) * (t * 6.0).min(1.0) * 235.0) as u8;
                if alpha < 12 {
                    continue;
                }
                let hx = cx + ((i as f32 - 1.0) * 32.0 + (phase * 2.4 + i as f32 * 1.9).sin() * 8.0) * s;
                let hy = cy - (58.0 + t * 54.0) * s;
                let hs = (0.75 + (1.0 - t) * 0.35) * s;
                let mut paint = Paint::default();
                paint.set_color(Color::from_rgba8(0xFB, 0x71, 0x85, alpha));
                paint.anti_alias = true;
                fill_ellipse_tx(pixmap, hx - 4.0 * hs, hy, 4.8 * hs, 4.8 * hs, &paint, Transform::identity());
                fill_ellipse_tx(pixmap, hx + 4.0 * hs, hy, 4.8 * hs, 4.8 * hs, &paint, Transform::identity());
                fill_triangle_tx(
                    pixmap,
                    [
                        (hx - 8.4 * hs, hy + 1.6 * hs),
                        (hx + 8.4 * hs, hy + 1.6 * hs),
                        (hx, hy + 11.0 * hs),
                    ],
                    &paint,
                    Transform::identity(),
                );
            }
        }
        "vibing_music" => {
            // 2 rising musical notes
            for i in 0..2 {
                let t = (phase * 0.55 + i as f32 * 0.5).fract();
                let alpha = ((1.0 - t) * (t * 6.0).min(1.0) * 235.0) as u8;
                if alpha < 12 {
                    continue;
                }
                let side = if i == 0 { -1.0_f32 } else { 1.0_f32 };
                let nx = cx + side * (56.0 + (phase * 3.0 + i as f32 * 2.0).sin() * 7.0) * s;
                let ny = cy - (48.0 + t * 52.0) * s;
                let mut paint = Paint::default();
                paint.set_color(Color::from_rgba8(accent[0], accent[1], accent[2], alpha));
                paint.anti_alias = true;
                fill_ellipse_tx(pixmap, nx, ny, 5.2 * s, 3.9 * s, &paint, Transform::identity());
                let stroke = Stroke {
                    width: 2.6 * s,
                    line_cap: LineCap::Round,
                    ..Stroke::default()
                };
                let mut pb = PathBuilder::new();
                pb.move_to(nx + 4.2 * s, ny);
                pb.line_to(nx + 4.2 * s, ny - 15.0 * s);
                pb.line_to(nx + 11.5 * s, ny - 11.5 * s);
                if let Some(p) = pb.finish() {
                    pixmap.stroke_path(&p, &paint, &stroke, Transform::identity(), None);
                }
            }
        }
        "celebrate" | "wave" => {
            let count = if state_key == "celebrate" { 4 } else { 2 };
            let offsets = [(-58.0, -56.0), (58.0, -64.0), (-36.0, -92.0), (36.0, -94.0)];
            for (i, &(ox, oy)) in offsets.iter().take(count).enumerate() {
                let pulse = ((phase * 3.6 + i as f32 * 1.4).sin() * 0.5 + 0.5).max(0.18);
                let r = (7.0 + pulse * 6.5) * s;
                let sx = cx + ox * s;
                let sy = cy + oy * s - pulse * 10.0 * s;
                let alpha = (pulse * 240.0) as u8;
                let mut paint = Paint::default();
                paint.set_color(Color::from_rgba8(0xFE, 0xF0, 0x8A, alpha));
                paint.anti_alias = true;
                let mut pb = PathBuilder::new();
                pb.move_to(sx, sy - r);
                pb.quad_to(sx + r * 0.18, sy - r * 0.18, sx + r, sy);
                pb.quad_to(sx + r * 0.18, sy + r * 0.18, sx, sy + r);
                pb.quad_to(sx - r * 0.18, sy + r * 0.18, sx - r, sy);
                pb.quad_to(sx - r * 0.18, sy - r * 0.18, sx, sy - r);
                pb.close();
                if let Some(star) = pb.finish() {
                    pixmap.fill_path(&star, &paint, FillRule::Winding, Transform::identity(), None);
                }
            }
        }
        "sleep" => {
            // 3 drifting Zzz glyphs
            for i in 0..3 {
                let t = (phase * 0.32 + i as f32 * 0.33).fract();
                let alpha = ((1.0 - t) * (t * 5.0).min(1.0) * 220.0) as u8;
                if alpha < 12 {
                    continue;
                }
                let zx = cx + (30.0 + t * 44.0) * s;
                let zy = cy - (56.0 + t * 50.0) * s;
                let sz = (4.8 + t * 4.2) * s;
                let mut paint = Paint::default();
                paint.set_color(Color::from_rgba8(0xE0, 0xE7, 0xFF, alpha));
                paint.anti_alias = true;
                let stroke = Stroke {
                    width: 2.3 * s,
                    line_cap: LineCap::Round,
                    ..Stroke::default()
                };
                let mut pb = PathBuilder::new();
                pb.move_to(zx - sz, zy - sz);
                pb.line_to(zx + sz, zy - sz);
                pb.line_to(zx - sz, zy + sz);
                pb.line_to(zx + sz, zy + sz);
                if let Some(p) = pb.finish() {
                    pixmap.stroke_path(&p, &paint, &stroke, Transform::identity(), None);
                }
            }
        }
        _ => {}
    }
}

fn draw_exclamation_badge(pixmap: &mut Pixmap, cx: f32, cy: f32, s: f32) {
    let bx = cx;
    let by = cy - 92.0 * s;
    let mut badge_paint = Paint::default();
    badge_paint.set_color(Color::from_rgba8(0xF5, 0x9E, 0x0B, 0xFF)); // amber alert
    badge_paint.anti_alias = true;
    let stroke = Stroke {
        width: 6.5 * s,
        line_cap: LineCap::Round,
        ..Stroke::default()
    };
    let mut pb = PathBuilder::new();
    pb.move_to(bx, by - 16.0 * s);
    pb.line_to(bx, by);
    if let Some(bar) = pb.finish() {
        pixmap.stroke_path(&bar, &badge_paint, &stroke, Transform::identity(), None);
    }
    fill_ellipse_tx(
        pixmap,
        bx,
        by + 10.0 * s,
        3.8 * s,
        3.8 * s,
        &badge_paint,
        Transform::identity(),
    );
}

fn draw_drop_glow(pixmap: &mut Pixmap, cx: f32, cy: f32, s: f32) {
    let mut halo_paint = Paint::default();
    halo_paint.set_color(Color::from_rgba8(0x63, 0x66, 0xF1, 0xAA));
    halo_paint.anti_alias = true;
    let halo_stroke = Stroke {
        width: 4.5 * s,
        ..Stroke::default()
    };
    stroke_arc(
        pixmap,
        cx,
        cy + 6.0 * s,
        96.0 * s,
        0.0,
        TAU,
        &halo_paint,
        &halo_stroke,
    );
}

fn draw_pomodoro_ring(pixmap: &mut Pixmap, cx: f32, cy: f32, s: f32, progress: f32, is_break: bool) {
    let p = progress.clamp(0.0, 1.0);
    let mut track_paint = Paint::default();
    track_paint.set_color(Color::from_rgba8(0x25, 0x32, 0x5C, 0x70));
    track_paint.anti_alias = true;
    let ring_stroke = Stroke {
        width: 4.0 * s,
        line_cap: LineCap::Round,
        ..Stroke::default()
    };
    stroke_arc(
        pixmap,
        cx,
        cy + 6.0 * s,
        104.0 * s,
        0.0,
        TAU,
        &track_paint,
        &ring_stroke,
    );
    if p > 0.005 {
        let mut arc_paint = Paint::default();
        let color = if is_break {
            Color::from_rgba8(0x34, 0xD3, 0x99, 0xEE)
        } else {
            Color::from_rgba8(0x63, 0x66, 0xF1, 0xEE)
        };
        arc_paint.set_color(color);
        arc_paint.anti_alias = true;
        stroke_arc(
            pixmap,
            cx,
            cy + 6.0 * s,
            104.0 * s,
            -std::f32::consts::FRAC_PI_2,
            -std::f32::consts::FRAC_PI_2 + p * TAU,
            &arc_paint,
            &ring_stroke,
        );
    }
}

fn draw_wellness_nudge(pixmap: &mut Pixmap, cx: f32, cy: f32, s: f32) {
    let wx = cx + 76.0 * s;
    let wy = cy - 72.0 * s;
    let mut pb = PathBuilder::new();
    pb.move_to(wx, wy - 14.0 * s);
    pb.cubic_to(
        wx + 12.0 * s,
        wy + 2.0 * s,
        wx + 10.0 * s,
        wy + 12.0 * s,
        wx,
        wy + 12.0 * s,
    );
    pb.cubic_to(
        wx - 10.0 * s,
        wy + 12.0 * s,
        wx - 12.0 * s,
        wy + 2.0 * s,
        wx,
        wy - 14.0 * s,
    );
    pb.close();
    if let Some(drop_path) = pb.finish() {
        let mut drop_paint = Paint::default();
        drop_paint.set_color(Color::from_rgba8(0x38, 0xBD, 0xF8, 0xEB));
        drop_paint.anti_alias = true;
        pixmap.fill_path(
            &drop_path,
            &drop_paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

#[inline]
fn slate_color_paint(color: Color) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(color);
    p.anti_alias = true;
    p
}

#[inline]
fn premultiply(channel: u8, alpha: u8) -> u8 {
    ((u16::from(channel) * u16::from(alpha) + 127) / 255) as u8
}

fn draw_held_card(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    kind: HeldItemKind,
    thumb: Option<&HeldThumbnail>,
) {
    let mut bg = Paint::default();
    let accent = match kind {
        HeldItemKind::Image => Color::from_rgba8(0x63, 0x66, 0xF1, 0xFF),
        HeldItemKind::Video => Color::from_rgba8(0xF4, 0x72, 0xB6, 0xFF),
        HeldItemKind::Document => Color::from_rgba8(0xEE, 0xF2, 0xFF, 0xFF),
        HeldItemKind::Folder => Color::from_rgba8(0x38, 0xBD, 0xF8, 0xFF),
        HeldItemKind::Archive => Color::from_rgba8(0xA7, 0x8B, 0xFA, 0xFF),
        HeldItemKind::Generic => Color::from_rgba8(0x81, 0x8C, 0xF8, 0xFF),
    };
    bg.set_color(Color::from_rgba8(0x0E, 0x15, 0x2B, 0xF2));
    if let Some(rect) = tiny_skia::Rect::from_xywh(x, y, w.max(4.0), h.max(4.0)) {
        pixmap.fill_rect(rect, &bg, Transform::identity(), None);
    }

    if let Some(t) = thumb {
        if t.width > 0 && t.height > 0 && t.rgba.len() == (t.width * t.height * 4) as usize {
            let pad = 2.0f32;
            let inner_w = (w - pad * 2.0).max(2.0) as i32;
            let inner_h = (h - pad * 2.0).max(2.0) as i32;
            let pw = pixmap.width() as i32;
            let ph = pixmap.height() as i32;
            let dst = pixmap.data_mut();
            for dy in 0..inner_h {
                let py = y as i32 + pad as i32 + dy;
                if py < 0 || py >= ph {
                    continue;
                }
                let sy = ((dy as u32) * t.height / inner_h as u32).min(t.height - 1);
                for dx in 0..inner_w {
                    let px = x as i32 + pad as i32 + dx;
                    if px < 0 || px >= pw {
                        continue;
                    }
                    let sx = ((dx as u32) * t.width / inner_w as u32).min(t.width - 1);
                    let si = ((sy * t.width + sx) * 4) as usize;
                    let a = t.rgba[si + 3];
                    let di = ((py * pw + px) * 4) as usize;
                    dst[di] = premultiply(t.rgba[si], a);
                    dst[di + 1] = premultiply(t.rgba[si + 1], a);
                    dst[di + 2] = premultiply(t.rgba[si + 2], a);
                    dst[di + 3] = a.max(220);
                }
            }
        }
    } else if let Some(inner) = tiny_skia::Rect::from_xywh(
        x + 4.0,
        y + 4.0,
        (w - 8.0).max(2.0),
        (h - 8.0).max(2.0),
    ) {
        let mut inner_paint = Paint::default();
        inner_paint.set_color(accent);
        pixmap.fill_rect(inner, &inner_paint, Transform::identity(), None);
    }

    if let Some(rect) = tiny_skia::Rect::from_xywh(x, y, w.max(4.0), h.max(4.0)) {
        let mut border = Paint::default();
        border.set_color(Color::from_rgba8(0x81, 0x8C, 0xF8, 0xFF));
        let stroke = Stroke {
            width: 1.5,
            ..Stroke::default()
        };
        let path = PathBuilder::from_rect(rect);
        pixmap.stroke_path(&path, &border, &stroke, Transform::identity(), None);
    }
}

#[allow(clippy::too_many_arguments)]
fn stroke_arc(
    pixmap: &mut Pixmap,
    cx: f32,
    cy: f32,
    radius: f32,
    start_angle: f32,
    end_angle: f32,
    paint: &Paint,
    stroke: &Stroke,
) {
    let steps = 40usize;
    let mut pb = PathBuilder::new();
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let a = start_angle + (end_angle - start_angle) * t;
        let x = cx + a.cos() * radius;
        let y = cy + a.sin() * radius;
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    if let Some(path) = pb.finish() {
        pixmap.stroke_path(&path, paint, stroke, Transform::identity(), None);
    }
}

fn fill_ellipse_tx(
    pixmap: &mut Pixmap,
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    paint: &Paint<'_>,
    transform: Transform,
) {
    // 4-segment cubic Bezier approximation of an ellipse.
    const KAPPA: f32 = 0.552_284_8;
    let ox = rx * KAPPA;
    let oy = ry * KAPPA;
    let mut pb = PathBuilder::new();
    pb.move_to(cx - rx, cy);
    pb.cubic_to(cx - rx, cy - oy, cx - ox, cy - ry, cx, cy - ry);
    pb.cubic_to(cx + ox, cy - ry, cx + rx, cy - oy, cx + rx, cy);
    pb.cubic_to(cx + rx, cy + oy, cx + ox, cy + ry, cx, cy + ry);
    pb.cubic_to(cx - ox, cy + ry, cx - rx, cy + oy, cx - rx, cy);
    pb.close();
    if let Some(path) = pb.finish() {
        pixmap.fill_path(&path, paint, FillRule::Winding, transform, None);
    }
}

fn fill_triangle_tx(
    pixmap: &mut Pixmap,
    pts: [(f32, f32); 3],
    paint: &Paint<'_>,
    transform: Transform,
) {
    let mut pb = PathBuilder::new();
    pb.move_to(pts[0].0, pts[0].1);
    pb.line_to(pts[1].0, pts[1].1);
    pb.line_to(pts[2].0, pts[2].1);
    pb.close();
    if let Some(path) = pb.finish() {
        pixmap.fill_path(&path, paint, FillRule::Winding, transform, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pet_core::DEFAULT_RIM_RGBA;

    #[test]
    fn sprite_pose_renders_floating_emote_particles() {
        let mut pm = Pixmap::new(32, 32).expect("pixmap");
        pm.fill(Color::from_rgba8(0xAA, 0xAA, 0xAA, 0xFF));
        let png = pm.encode_png().expect("encode png");
        let pack = SpriteSheetPack::from_png_entries(
            "test".to_string(),
            true,
            &[("idle".to_string(), png)],
        )
        .expect("pack");

        let pose = RenderPose {
            phase: 0.65,
            ..RenderPose::default()
        };
        let mut c_base = PetCanvas::new(128, 128).expect("canvas");
        c_base.render_sprite_pose(&pack, "idle", &pose, DEFAULT_RIM_RGBA, None);
        let base_px = c_base.bgra_pixels().to_vec();

        for state in ["petted", "vibing_music", "celebrate", "sleep"] {
            let mut c_em = PetCanvas::new(128, 128).expect("canvas");
            c_em.render_sprite_pose(&pack, state, &pose, DEFAULT_RIM_RGBA, None);
            assert_ne!(
                c_em.bgra_pixels(),
                base_px.as_slice(),
                "emote state '{state}' must render floating particles"
            );
        }
    }

    #[test]
    fn hit_zone_distinguishes_head_body_and_transparent() {
        let mut pm = Pixmap::new(100, 100).expect("pixmap");
        pm.fill(Color::from_rgba8(0xAA, 0xAA, 0xAA, 0xFF));
        let png = pm.encode_png().expect("encode png");
        let pack = SpriteSheetPack::from_png_entries(
            "zone".to_string(),
            true,
            &[("idle".to_string(), png)],
        )
        .expect("pack");

        let mut canvas = PetCanvas::new(128, 128).expect("canvas");
        canvas.render_sprite_pose(&pack, "idle", &RenderPose::default(), DEFAULT_RIM_RGBA, None);
        assert_eq!(canvas.hit_zone(0, 0), HitZone::None);
        let (min_y, max_y) = canvas.content_y_bounds.expect("content bounds");
        let head_y = (min_y + (max_y - min_y) / 5) as i32;
        let body_y = (min_y + ((max_y - min_y) * 4) / 5) as i32;
        assert_eq!(canvas.hit_zone(64, head_y), HitZone::Head);
        assert_eq!(canvas.hit_zone(64, body_y), HitZone::Body);
    }

    #[test]
    fn transition_micro_squash_is_bounded_and_elastic() {
        assert_eq!(transition_micro_squash(0.0), (1.0, 1.0));
        assert_eq!(transition_micro_squash(1.0), (1.0, 1.0));
        let (sx, sy) = transition_micro_squash(0.3);
        assert!((sx - 1.0).abs() > 0.01 && (sx - 1.0).abs() <= 0.09);
        assert!(((sx + sy) - 2.0).abs() < 1e-4);
    }

    #[test]
    fn noctis_hitbox_includes_body_and_excludes_corner_and_rim() {
        let mut canvas = PetCanvas::new(256, 256).expect("create canvas");
        canvas.render_noctis(0.0, DEFAULT_RIM_RGBA);

        assert!(canvas.is_hit(128, 128), "center of Noctis should be clickable");
        assert!(!canvas.is_hit(0, 0), "top-left corner should click through");
        assert!(!canvas.is_hit(-1, 10), "out-of-bounds should not hit");

        let bgra = canvas.bgra_pixels();
        let mut found_rim_pixel = false;
        for y in 0..256 {
            for x in 0..256 {
                let alpha = bgra[(y * 256 + x) * 4 + 3];
                if alpha == DEFAULT_RIM_RGBA[3] && !canvas.is_hit(x as i32, y as i32) {
                    found_rim_pixel = true;
                    break;
                }
            }
            if found_rim_pixel {
                break;
            }
        }
        assert!(
            found_rim_pixel,
            "1px rim outline should be visible in BGRA output yet excluded from hitbox"
        );
    }

    #[test]
    fn resize_is_noop_when_size_matches() {
        let mut canvas = PetCanvas::new(128, 128).expect("create canvas");
        assert!(!canvas.resize(128, 128));
        assert!(canvas.resize(192, 192));
        assert_eq!(canvas.width(), 192);
        assert_eq!(canvas.height(), 192);
    }

    #[test]
    fn shock_and_happy_poses_render_with_badge_and_hitbox() {
        let mut canvas = PetCanvas::new(256, 256).expect("create canvas");
        canvas.render_noctis_pose(
            &RenderPose {
                expression: PetExpression::Shock,
                show_exclamation: true,
                squash_x: 1.15,
                squash_y: 0.85,
                facing_right: false,
                ..RenderPose::default()
            },
            DEFAULT_RIM_RGBA,
        );
        assert!(canvas.is_hit(128, 128));
        assert!(canvas.is_hit(128, 36), "exclamation badge should be rendered above head");

        canvas.render_noctis_pose(
            &RenderPose {
                expression: PetExpression::Happy,
                eye_offset: (2.5, -1.0),
                show_headphones: true,
                head_bob: 0.75,
                ..RenderPose::default()
            },
            DEFAULT_RIM_RGBA,
        );
        assert!(canvas.is_hit(128, 128));
        assert!(canvas.is_hit(75, 114), "left headphone earcup should be rendered");

        canvas.render_noctis_pose(
            &RenderPose {
                expression: PetExpression::Sleepy,
                ..RenderPose::default()
            },
            DEFAULT_RIM_RGBA,
        );
        assert!(canvas.is_hit(128, 128));
        assert!(!canvas.is_hit(0, 0));
    }

    #[test]
    fn noctis_renders_cleanly_at_160px_without_edge_clipping() {
        let mut canvas = PetCanvas::new(160, 160).expect("create 160x160 canvas");
        canvas.render_noctis_pose(
            &RenderPose {
                show_headphones: true,
                ear_spring: 6.0,
                tail_spring: 6.0,
                ..RenderPose::default()
            },
            DEFAULT_RIM_RGBA,
        );
        assert!(canvas.is_hit(80, 80), "center body should be solid at 160px");

        let bgra = canvas.bgra_pixels();
        for i in 0..160usize {
            for (x, y) in [(i, 0usize), (i, 159usize), (0usize, i), (159usize, i)] {
                let alpha = bgra[(y * 160 + x) * 4 + 3];
                assert_eq!(
                    alpha, 0,
                    "outer border pixel ({x}, {y}) should remain transparent at 160px (got alpha={alpha})"
                );
            }
        }
    }

    #[test]
    fn four_literal_action_poses_render_cleanly_at_160px_without_edge_clipping() {
        let mut canvas = PetCanvas::new(160, 160).expect("create 160x160 canvas");
        let thumb = HeldThumbnail {
            width: 2,
            height: 2,
            rgba: vec![
                99, 102, 241, 255, 56, 189, 248, 255, 52, 211, 153, 255, 244, 114, 182, 255,
            ],
        };
        for anim in [
            ActionAnim::Compressing,
            ActionAnim::Zipping,
            ActionAnim::ScanningOcr,
            ActionAnim::Organizing,
        ] {
            canvas.render_noctis_pose_with_thumb(
                &RenderPose {
                    action_anim: anim,
                    action_phase: 1.2,
                    held_item: Some(HeldItemKind::Image),
                    pomodoro_progress: Some(0.65),
                    ..RenderPose::default()
                },
                DEFAULT_RIM_RGBA,
                Some(&thumb),
            );
            assert!(canvas.is_hit(80, 80), "center body solid for {anim:?}");
            let bgra = canvas.bgra_pixels();
            for i in 0..160usize {
                for (x, y) in [(i, 0usize), (i, 159usize), (0usize, i), (159usize, i)] {
                    let alpha = bgra[(y * 160 + x) * 4 + 3];
                    assert_eq!(alpha, 0, "border ({x},{y}) clipped for {anim:?}");
                }
            }
        }
    }

    fn make_test_png(w: u32, h: u32, solid_rect: (u32, u32, u32, u32), rgba: [u8; 4]) -> Vec<u8> {
        let mut buf = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut buf, w, h);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            let mut data = vec![0u8; (w * h * 4) as usize];
            for y in solid_rect.1..solid_rect.3 {
                for x in solid_rect.0..solid_rect.2 {
                    let o = ((y * w + x) * 4) as usize;
                    data[o..o + 4].copy_from_slice(&rgba);
                }
            }
            writer.write_image_data(&data).unwrap();
        }
        buf
    }

    #[test]
    fn sprite_sheet_pack_decodes_flips_and_preserves_alpha_hitbox() {
        let idle_png = make_test_png(64, 64, (8, 16, 32, 60), [0x63, 0x66, 0xF1, 0xFF]);
        let pack = SpriteSheetPack::from_png_entries(
            "test-pack".to_string(),
            true,
            &[("idle".to_string(), idle_png)],
        )
        .expect("decode sprite pack");

        assert!(pack.resolve_sprite("coyote_shock").is_some(), "should fall back to idle");

        let mut canvas = PetCanvas::new(160, 160).expect("canvas");
        canvas.render_sprite_pose(
            &pack,
            "idle",
            &RenderPose {
                facing_right: true,
                pomodoro_progress: Some(0.5),
                ..RenderPose::default()
            },
            DEFAULT_RIM_RGBA,
            None,
        );
        // Sprite solid rect is on the LEFT half when facing right.
        assert!(canvas.is_hit(50, 100), "left side should be hit when facing right");
        assert!(!canvas.is_hit(110, 100), "right side should be transparent when facing right");
        assert!(!canvas.is_hit(2, 2), "outer corner should be transparent");

        canvas.render_sprite_pose(
            &pack,
            "idle",
            &RenderPose {
                facing_right: false,
                ..RenderPose::default()
            },
            DEFAULT_RIM_RGBA,
            None,
        );
        // When flipped horizontally, solid rect moves to the RIGHT half.
        assert!(canvas.is_hit(110, 100), "right side should be hit when flipped");
        assert!(!canvas.is_hit(50, 100), "left side should be transparent when flipped");
    }

    #[test]
    fn sprite_pack_deduplicates_shared_png_paths() {
        let png = make_test_png(32, 32, (8, 8, 24, 24), [0x63, 0x66, 0xF1, 0xFF]);
        let mut assets = std::collections::BTreeMap::new();
        assets.insert("sprites/holding.png".to_string(), png.clone());
        assets.insert("sprites/idle.png".to_string(), png);
        let state_paths = vec![
            ("idle".to_string(), "sprites/idle.png".to_string()),
            ("holding".to_string(), "sprites/holding.png".to_string()),
            ("zipping".to_string(), "sprites/holding.png".to_string()),
            ("scanning_ocr".to_string(), "sprites/holding.png".to_string()),
            ("organizing".to_string(), "sprites/holding.png".to_string()),
        ];
        let pack = SpriteSheetPack::from_manifest_assets(
            "dedup-test".to_string(),
            true,
            &state_paths,
            &assets,
        )
        .expect("decode");
        assert_eq!(pack.sprite_count(), 5);
        assert_eq!(pack.unique_texture_count(), 2);
        assert!(pack.resolve_sprite("climb_2").is_some());
        assert!(pack.resolve_sprite("celebrate").is_some());
    }
}
