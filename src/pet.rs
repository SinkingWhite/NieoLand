//! The island's face, ported from the original Wisland `wisland/ui/compact.py::PetFace`.
//!
//! The original draws with QPainter paths; here the same geometry is rebuilt from
//! egui meshes so it stays vector sharp at any DPI and follows the surface tint
//! instead of being baked into a texture. Spring constants, mood tables, blink
//! timing, the eye glow, the cheek blush and the mouth curves are taken from the
//! reference implementation so the expression reads the same.

use crate::geometry::Spring;
use eframe::egui::{pos2, vec2, Color32, Painter, Pos2, Rect, Shape, Stroke, Ui};

const MOODS: [Mood; 7] = [
    Mood::Happy,
    Mood::Wink,
    Mood::Love,
    Mood::Star,
    Mood::Shy,
    Mood::Pout,
    Mood::Squint,
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mood {
    Default,
    Happy,
    Wink,
    Love,
    Star,
    Shy,
    Pout,
    Squint,
    Surprise,
    Laugh,
}

impl Mood {
    fn from_index(index: usize) -> Self {
        MOODS[index % MOODS.len()]
    }

    fn lid(self) -> f32 {
        match self {
            Mood::Happy | Mood::Laugh | Mood::Wink => 1.0,
            Mood::Shy => 0.55,
            _ => 0.0,
        }
    }
}

pub struct Pet {
    ex: Spring,
    ey: Spring,
    lh: Spring,
    rh: Spring,
    tired: Spring,
    wide: Spring,
    morph: Spring,
    blush: Spring,
    mood: Mood,
    last_mood: Option<Mood>,
    near: bool,
    blink_at: f64,
    last_attention: f64,
    surprise_until: f64,
    last_t: Option<f64>,
    spread: f32,
    tilt: f32,
    seed: u64,
    shown: Mood,
    blink: f32,
}

impl Default for Pet {
    fn default() -> Self {
        Self {
            ex: Spring::new(0.0),
            ey: Spring::new(0.0),
            lh: Spring::new(0.0),
            rh: Spring::new(0.0),
            tired: Spring::new(0.0),
            wide: Spring::new(0.0),
            morph: Spring::new(0.0),
            blush: Spring::new(0.0),
            mood: Mood::Default,
            last_mood: None,
            near: false,
            blink_at: 2.5,
            last_attention: 0.0,
            surprise_until: 0.0,
            last_t: None,
            spread: 0.0,
            tilt: 0.0,
            seed: 0x9e37_79b9_7f4a_7c15,
            shown: Mood::Default,
            blink: 0.0,
        }
    }
}

impl Pet {
    fn random(&mut self) -> u64 {
        let mut x = self.seed;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.seed = x;
        x
    }

    fn pick(&mut self) {
        let index = (self.random() % MOODS.len() as u64) as usize;
        let mut mood = Mood::from_index(index);
        if Some(mood) == self.last_mood {
            mood = Mood::from_index(index + 1);
        }
        self.mood = mood;
        self.last_mood = Some(mood);
    }

    /// 0 when idle, 1 when the pointer presses the face; mirrors `spread`/`tilt`.
    pub fn press(&mut self, amount: f32) {
        self.spread = amount * 9.0;
        self.tilt = amount * 14.0;
    }

    fn step(&mut self, look: eframe::egui::Vec2, near: bool, now: f64) {
        let dt = self
            .last_t
            .map(|last| (now - last).clamp(0.001, 0.05) as f32)
            .unwrap_or(0.016);
        self.last_t = Some(now);
        if near && !self.near {
            self.pick();
        } else if !near && self.near {
            self.mood = Mood::Default;
        }
        self.near = near;
        if near {
            self.last_attention = now;
        }
        let mut mood = if near { self.mood } else { Mood::Default };
        if now < self.surprise_until {
            mood = Mood::Surprise;
        }
        self.shown = mood;
        // 视线：靠近时跟随光标，远离时缓慢扫视。
        let (mut tx, mut ty): (f32, f32) = if !near && look.x.abs() > 420.0 {
            (
                ((now * 0.55).sin() * 0.8 + (now * 1.7).sin() * 0.15) as f32,
                ((now * 0.37).sin() * 0.35) as f32,
            )
        } else {
            (
                (look.x / 90.0).clamp(-1.0, 1.0),
                (look.y / 60.0).clamp(-1.0, 1.0),
            )
        };
        if mood == Mood::Shy {
            tx = tx * 0.3 + 0.5;
            ty = 0.75;
        }
        self.ex.target = tx;
        self.ey.target = ty;
        let left = if mood == Mood::Wink { 0.0 } else { mood.lid() };
        self.lh.target = left;
        self.rh.target = mood.lid();
        self.tired.target = if now - self.last_attention > 60.0 && mood == Mood::Default {
            0.55
        } else {
            0.0
        };
        self.wide.target = match mood {
            Mood::Star => 0.3,
            Mood::Surprise => 0.35,
            _ => 0.0,
        };
        self.morph.target = if matches!(mood, Mood::Love | Mood::Squint | Mood::Pout) {
            1.0
        } else {
            0.0
        };
        self.blush.target = match mood {
            Mood::Shy => 1.0,
            Mood::Love => 0.8,
            Mood::Happy => 0.5,
            Mood::Laugh => 0.6,
            Mood::Wink => 0.5,
            _ => 0.0,
        };
        // Same stiffness/ratio as the reference springs.
        self.ex.step(dt, 140.0, 0.8);
        self.ey.step(dt, 140.0, 0.8);
        self.lh.step(dt, 160.0, 0.75);
        self.rh.step(dt, 160.0, 0.75);
        self.tired.step(dt, 60.0, 1.0);
        self.wide.step(dt, 220.0, 0.45);
        self.morph.step(dt, 200.0, 0.7);
        self.blush.step(dt, 120.0, 0.9);
        // 眨眼：特殊表情不眨。
        let duration = 0.16 + 0.18 * self.tired.x;
        if now >= self.blink_at + duration as f64 {
            let gap = 2.4 + ((now * 12.9898).sin() * 0.5 + 0.5) * 3.2;
            self.blink_at = now + gap * if self.tired.x > 0.3 { 1.6 } else { 1.0 };
        }
        self.blink = if self.blink_at <= now
            && now < self.blink_at + duration as f64
            && matches!(mood, Mood::Default | Mood::Pout | Mood::Shy | Mood::Star)
        {
            (((now - self.blink_at) / duration as f64 * std::f64::consts::PI).sin() as f32).max(0.0)
        } else {
            0.0
        };
    }

    /// Draw the face centred on `center`; `scale` 1.0 matches the compact capsule,
    /// the home page uses 2.3 like the original `PetWidget`.
    // Keep the immediate-mode drawing/context parameters explicit.
    #[allow(clippy::too_many_arguments)]
    pub fn paint(
        &mut self,
        ui: &mut Ui,
        center: Pos2,
        scale: f32,
        color: Color32,
        accent: Color32,
        dark: bool,
        press: f32,
    ) {
        if std::env::var_os("NIEOLAND_PET_SIMPLE").is_some() {
            // Bisection switch for the idle-CPU measurement: plain pills, no meshes.
            let painter = ui.painter();
            for side in [-1.0f32, 1.0] {
                let point = center + vec2(side * 30.0 * scale, 0.0);
                if dark {
                    for (radius, alpha) in [(24.0, 0.08), (21.0, 0.10), (18.0, 0.12)] {
                        painter.circle_filled(point, radius * scale, accent.gamma_multiply(alpha));
                    }
                }
                painter.rect_filled(
                    Rect::from_center_size(point, vec2(11.0, 15.0) * scale),
                    11.0 * scale * 0.4,
                    color,
                );
            }
            return;
        }
        let now = ui.input(|input| input.time);
        let pointer = ui.input(|input| input.pointer.hover_pos());
        let look = pointer.map_or(vec2(0.0, 0.0), |point| point - center);
        // A missing pointer means "nowhere near": the previous version defaulted the
        // look vector to zero and then read that as near, which kept the capsule
        // repainting at display refresh forever.
        let near = pointer.is_some_and(|point| {
            let offset = point - center;
            offset.x.abs() < 64.0 * scale + 24.0 && offset.y.abs() < 40.0 * scale + 24.0
        });
        let smile_gesture = press > 0.0;
        self.press(press);
        let _ = smile_gesture;
        self.step(look, near, now);
        let mood = self.shown;
        let s = scale;
        let tired = self.tired.x.clamp(0.0, 1.0);
        let wide = self.wide.x.clamp(-0.3, 1.0);
        let morph = self.morph.x.clamp(0.0, 1.0);
        let (look_x, look_y) = (self.ex.x, self.ey.x);
        let bounce = if mood == Mood::Laugh {
            ((now * 16.0).sin() * 1.6) as f32 * s
        } else {
            0.0
        };
        let base_w = 11.0 * s;
        let base_h = 15.0 * s;
        let gap = 15.0 * s;
        let painter = ui.painter();
        let pink = Color32::from_rgb(255, 92, 138);
        let mut centers = Vec::with_capacity(2);
        for side in [-1.0f32, 1.0] {
            let happy = if side < 0.0 { self.lh.x } else { self.rh.x }.clamp(0.0, 1.0);
            let curious = 1.0 + 0.22 * (look_x * side).max(0.0);
            let w = base_w * (1.0 + 0.12 * wide) * (1.0 + 0.25 * self.blink);
            let h = base_h * curious * (1.0 + 0.18 * wide) * (1.0 - 0.88 * self.blink);
            let ex = center.x
                + side * (gap / 2.0 + base_w / 2.0 + self.spread * s / 2.0)
                + look_x * 5.0 * s;
            let ey = center.y + look_y * 3.0 * s + bounce;
            centers.push((ex, ey));
            let rect = Rect::from_center_size(pos2(ex, ey), vec2(w.max(1.6 * s), h.max(1.6 * s)));
            // 光晕：原版是径向渐变，这里用几层同形低透明度近似。
            if dark {
                let halo = if mood == Mood::Love { pink } else { accent };
                for (extra, alpha) in [(9.0, 0.05), (6.0, 0.08), (3.0, 0.11)] {
                    let glow = rect.expand(extra * s * 0.5);
                    painter.rect_filled(glow, glow.height() * 0.5, halo.gamma_multiply(alpha));
                }
            }
            if mood == Mood::Love && morph > 0.05 {
                let pulse = 1.0 + 0.08 * ((now * 7.0).sin() as f32);
                heart(
                    painter,
                    pos2(ex, ey),
                    15.0 * s * pulse * (0.6 + 0.4 * morph),
                    pink.gamma_multiply(morph),
                );
                continue;
            }
            if mood == Mood::Squint && morph > 0.05 {
                let d = -side;
                let k = 5.5 * s * morph;
                let stroke = Stroke::new(2.6 * s, color);
                painter.add(Shape::line(
                    vec![
                        pos2(ex - d * k, ey - k),
                        pos2(ex + d * k, ey),
                        pos2(ex - d * k, ey + k),
                    ],
                    stroke,
                ));
                continue;
            }
            let radius = (w.min(rect.height()) * 0.42).max(1.0);
            let cut = if tired > 0.01 {
                Cut::Top(rect.height() * 0.5 * tired)
            } else if mood == Mood::Pout && morph > 0.05 {
                Cut::Wedge {
                    dir: -side,
                    slope: 1.25 * morph,
                }
            } else if happy > 0.01 {
                let cut_radius = w * 0.9;
                let offset = cut_radius - rect.height() * 0.62 * happy;
                Cut::Circle(pos2(rect.center().x, rect.bottom() + offset), cut_radius)
            } else {
                Cut::None
            };
            eye(painter, rect, radius, cut, color);
            if mood == Mood::Star && rect.height() > 6.0 * s {
                let shade = if dark {
                    Color32::from_rgb(30, 30, 40)
                } else {
                    Color32::from_rgb(20, 20, 26)
                };
                sparkle(painter, pos2(ex + 1.4 * s, ey - 2.2 * s), 3.4 * s, shade);
                sparkle(painter, pos2(ex - 2.2 * s, ey + 3.0 * s), 1.6 * s, shade);
            }
        }
        // 腮红
        let blush = self.blush.x.clamp(0.0, 1.0);
        if blush > 0.02 {
            for ((ex, ey), side) in centers.iter().zip([-1.0f32, 1.0]) {
                let rect = Rect::from_center_size(
                    pos2(ex + side * 7.5 * s, ey + base_h * 0.55),
                    vec2(8.8 * s, 4.8 * s),
                );
                painter.rect_filled(
                    rect,
                    rect.height() * 0.5,
                    Color32::from_rgba_unmultiplied(255, 124, 162, (150.0 * blush) as u8),
                );
            }
        }
        // 嘴
        let mx = center.x + look_x * 5.0 * s;
        let my = center.y + base_h * 0.66 + look_y * 3.0 * s + bounce;
        let mouth_color = color.gamma_multiply(0.9);
        match mood {
            Mood::Happy | Mood::Wink | Mood::Love | Mood::Shy => {
                arc(
                    painter,
                    pos2(mx, my),
                    7.0 * s,
                    4.2 * s,
                    Stroke::new(1.8 * s, mouth_color),
                );
            }
            Mood::Squint => {
                arc(
                    painter,
                    pos2(mx, my),
                    6.0 * s,
                    3.5 * s,
                    Stroke::new(1.8 * s, mouth_color),
                );
            }
            Mood::Laugh => {
                let half = 4.5 * s;
                painter.add(Shape::convex_polygon(
                    vec![
                        pos2(mx - half, my - 0.5 * s),
                        pos2(mx + half, my - 0.5 * s),
                        pos2(mx, my + 8.5 * s),
                    ],
                    mouth_color,
                    Stroke::NONE,
                ));
            }
            Mood::Star | Mood::Surprise => {
                let rect = Rect::from_center_size(pos2(mx, my + 1.5 * s), vec2(4.8 * s, 5.6 * s));
                painter.rect_filled(rect, rect.height() * 0.5, mouth_color);
            }
            Mood::Pout => {
                painter.line_segment(
                    [
                        pos2(mx - 3.0 * s, my + 1.5 * s),
                        pos2(mx + 3.0 * s, my + 1.5 * s),
                    ],
                    Stroke::new(1.8 * s, mouth_color),
                );
            }
            Mood::Default => {}
        }
        // Only pointer tracking is worth a full-rate repaint. A blink or an idle
        // expression is paced at 60 Hz: repainting at display refresh for 160 ms
        // per blink cost several percent of a core for a 150x34 capsule.
        if near {
            ui.ctx().request_repaint();
        } else if mood != Mood::Default || self.blink > 0.0 {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(16));
        } else {
            let until_blink = (self.blink_at - now).max(0.05);
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(until_blink));
        }
    }
}

#[derive(Clone, Copy)]
enum Cut {
    None,
    /// Clip a flat band of the given height from the top (the tired eyelid).
    Top(f32),
    /// Slice the inner-top corner along a straight brow: `dir` points at the
    /// face centre, `slope` is depth per horizontal pixel (the pout expression).
    Wedge {
        dir: f32,
        slope: f32,
    },
    /// Clip everything below the given circle, the "happy" lid.
    Circle(Pos2, f32),
}

fn eye(painter: &Painter, rect: Rect, radius: f32, cut: Cut, color: Color32) {
    if rect.width() <= 0.0 || rect.height() <= 0.0 {
        return;
    }
    let radius = radius.min(rect.height() * 0.5).min(rect.width() * 0.5);
    // One closed boundary, with feathering only on its outside. Separate vertical
    // strips and an expanded second fill left bright side slivers as lids moved.
    let samples = (rect.width() * painter.ctx().pixels_per_point() * 2.0)
        .ceil()
        .max(8.0) as usize;
    let mut top_edge = Vec::with_capacity(samples + 1);
    let mut bottom_edge = Vec::with_capacity(samples + 1);
    for index in 0..=samples {
        let x = egui::lerp(rect.left()..=rect.right(), index as f32 / samples as f32);
        if let Some((top, bottom)) = span_at(x, rect, radius, cut) {
            top_edge.push(pos2(x, top));
            bottom_edge.push(pos2(x, bottom));
        }
    }
    top_edge.extend(bottom_edge.into_iter().rev());
    let mut mesh = crate::geometry::feathered_mesh(&top_edge, painter.ctx().pixels_per_point());
    for vertex in &mut mesh.vertices {
        vertex.color = color.gamma_multiply(vertex.color.a() as f32 / 255.0);
    }
    painter.add(Shape::mesh(mesh));
}

fn span_at(x: f32, rect: Rect, radius: f32, cut: Cut) -> Option<(f32, f32)> {
    if x < rect.left() - 0.01 || x > rect.right() + 0.01 {
        return None;
    }
    let round = |edge: f32, sign: f32| {
        let (center_x, center_y) = (
            if x < rect.center().x {
                rect.left() + radius
            } else {
                rect.right() - radius
            },
            edge + sign * radius,
        );
        // At the extreme left/right, rounding can put dx a few ulps past
        // radius. Clamp to the arc endpoint instead of jumping to a full edge.
        let dx = (x - center_x).abs().min(radius);
        center_y - sign * (radius * radius - dx * dx).max(0.0).sqrt()
    };
    let mut top = if radius > 0.01 && (x < rect.left() + radius || x > rect.right() - radius) {
        round(rect.top(), 1.0)
    } else {
        rect.top()
    };
    let mut bottom = if radius > 0.01 && (x < rect.left() + radius || x > rect.right() - radius) {
        round(rect.bottom(), -1.0)
    } else {
        rect.bottom()
    };
    match cut {
        Cut::None => {}
        Cut::Top(height) => {
            top = top.max(rect.top() + height);
        }
        Cut::Wedge { dir, slope } => {
            let offset = (x - rect.center().x) * dir;
            if offset > 0.0 {
                top = top.max(rect.top() + offset * slope);
            }
        }
        Cut::Circle(center, radius) => {
            let dx = (x - center.x).abs();
            if dx < radius {
                let dy = (radius * radius - dx * dx).sqrt();
                bottom = bottom.min(center.y - dy);
            }
        }
    }
    (bottom > top + 0.25).then_some((top, bottom))
}

fn arc(painter: &Painter, center: Pos2, half: f32, depth: f32, stroke: Stroke) {
    let mut points = Vec::with_capacity(9);
    for index in 0..=8 {
        let t = index as f32 / 8.0;
        let x = center.x - half + 2.0 * half * t;
        // Quadratic curve through (center, center + depth).
        let y = center.y + 2.0 * (1.0 - t) * t * depth + t * t * 0.0;
        points.push(pos2(x, y));
    }
    painter.add(Shape::line(points, stroke));
}

fn heart(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let w = size;
    for side in [-1.0f32, 1.0] {
        painter.circle_filled(
            pos2(center.x + side * w * 0.26, center.y - w * 0.32),
            w * 0.36,
            color,
        );
    }
    painter.add(Shape::convex_polygon(
        vec![
            pos2(center.x - w * 0.6, center.y - w * 0.18),
            pos2(center.x + w * 0.6, center.y - w * 0.18),
            pos2(center.x, center.y + w * 0.42),
        ],
        color,
        Stroke::NONE,
    ));
}

fn sparkle(painter: &Painter, center: Pos2, radius: f32, color: Color32) {
    for (dx, dy) in [(radius, 0.0f32), (0.0, radius)] {
        painter.add(Shape::convex_polygon(
            vec![
                pos2(center.x - dx, center.y - dy),
                pos2(center.x + dx, center.y - dy),
                pos2(center.x + dx, center.y + dy),
                pos2(center.x - dx, center.y + dy),
            ],
            color,
            Stroke::NONE,
        ));
    }
}
