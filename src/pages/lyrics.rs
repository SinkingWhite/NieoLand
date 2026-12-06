//! Continuous lyric scrolling and complete text layout within the active slot.
use crate::{services::Lyrics, theme::Palette};
use egui::{self, vec2, Color32, FontId, Rect, Ui};
use std::sync::Arc;

#[derive(Default)]
pub(super) struct LyricView {
    source: Option<Arc<Lyrics>>,
    lines: Vec<Line>,
    last_time: Option<f64>,
    last_position: Option<f32>,
    index: Option<usize>,
}

struct Line {
    index: usize,
    y: f32,
    target_y: f32,
    opacity: f32,
    target_opacity: f32,
    emphasis: f32,
    target_emphasis: f32,
    scroll_started: f64,
}

impl LyricView {
    pub fn paint(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        lyrics: Arc<Lyrics>,
        index: Option<usize>,
        seconds: f32,
        palette: Palette,
    ) {
        let now = ui.input(|input| input.time);
        let wall_dt = self
            .last_time
            .map_or(1.0 / 60.0, |last| (now - last).clamp(0.0, 0.05) as f32);
        let position_dt = self.last_position.map_or(wall_dt, |last| {
            (seconds - last).abs().clamp(0.0, wall_dt * 2.0 + 0.005)
        });
        let dt = if lyrics.synced {
            position_dt.max(0.001)
        } else {
            wall_dt
        };
        self.last_time = Some(now);
        self.last_position = Some(seconds);
        if !self
            .source
            .as_ref()
            .is_some_and(|source| Arc::ptr_eq(source, &lyrics))
        {
            self.lines.clear();
            self.index = None;
            self.source = Some(lyrics.clone());
        }
        let width = (rect.width() - 12.0).max(20.0);
        let row_height = (rect.height() / 3.0).min(32.0);
        let preferred = (row_height * 0.62).clamp(14.0, 20.0);
        let changed = self.index != index;
        let forward = match (self.index, index) {
            (Some(old), Some(new)) => new >= old,
            _ => true,
        };
        for line in &mut self.lines {
            let offset = index.map_or(4.0, |i| line.index as f32 - i as f32);
            line.target_y = offset.clamp(-2.0, 2.0);
            line.target_opacity = if offset.abs() <= 1.0 { 1.0 } else { 0.0 };
            if changed && offset == 0.0 {
                line.scroll_started = now;
            }
            line.target_emphasis = if offset == 0.0 { 1.0 } else { 0.0 };
        }
        if let Some(index) = index {
            for offset in [-1isize, 0, 1] {
                let Some(i) = index
                    .checked_add_signed(offset)
                    .filter(|i| *i < lyrics.lines.len())
                else {
                    continue;
                };
                if self.lines.iter().any(|line| line.index == i) {
                    continue;
                }
                let y = offset as f32;
                self.lines.push(Line {
                    index: i,
                    y: y + if changed {
                        if forward {
                            0.65
                        } else {
                            -0.65
                        }
                    } else {
                        0.0
                    },
                    target_y: y,
                    opacity: 0.0,
                    target_opacity: 1.0,
                    scroll_started: now,
                    emphasis: if offset == 0 { 1.0 } else { 0.0 },
                    target_emphasis: if offset == 0 { 1.0 } else { 0.0 },
                });
            }
        }
        self.index = index;
        // Exponential interpolation starts at the current position on every
        // retarget, including seeking backwards or changing lines mid-animation.
        let blend = 1.0 - (-dt / 0.075).exp();
        let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
        let mut moving = false;
        for line in &mut self.lines {
            line.y += (line.target_y - line.y) * blend;
            line.opacity += (line.target_opacity - line.opacity) * blend;
            line.emphasis += (line.target_emphasis - line.emphasis) * blend;
            moving |= (line.target_y - line.y).abs() > 0.005
                || (line.target_opacity - line.opacity).abs() > 0.005
                || (line.target_emphasis - line.emphasis).abs() > 0.005;
            if line.opacity < 0.005 {
                continue;
            }
            let text = lyrics.line(line.index).unwrap_or_default();
            if text.is_empty() {
                continue;
            }
            let preferred = preferred * (0.76 + 0.24 * line.emphasis);
            let galley = fit(ui, text, width, preferred);
            let tint = Color32::from_rgba_premultiplied(
                egui::lerp(
                    palette.subtle.r() as f32..=palette.text.r() as f32,
                    line.emphasis,
                ) as u8,
                egui::lerp(
                    palette.subtle.g() as f32..=palette.text.g() as f32,
                    line.emphasis,
                ) as u8,
                egui::lerp(
                    palette.subtle.b() as f32..=palette.text.b() as f32,
                    line.emphasis,
                ) as u8,
                egui::lerp(
                    palette.subtle.a() as f32..=palette.text.a() as f32,
                    line.emphasis,
                ) as u8,
            )
            .gamma_multiply(line.opacity);
            let center = rect.center() + vec2(0.0, line.y * row_height);
            let overflow = (galley.size().x - width).max(0.0);
            let x = if overflow > 0.5 {
                // Hold the start, then travel to the end and back with eased
                // turns. Keep every lyric a single line, without elision.
                let travel = (overflow / 24.0).max(1.0) as f64;
                let phase = (now - line.scroll_started).max(0.0) % (2.0 * (travel + 1.0));
                let t = if phase < 1.0 {
                    0.0
                } else if phase < 1.0 + travel {
                    (phase - 1.0) / travel
                } else if phase < 2.0 + travel {
                    1.0
                } else {
                    1.0 - (phase - 2.0 - travel) / travel
                };
                let eased = (t * t * (3.0 - 2.0 * t)) as f32;
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(16));
                rect.center().x - width * 0.5 - overflow * eased
            } else {
                center.x - galley.size().x * 0.5
            };
            crate::lyric_paint::paint(
                &painter,
                egui::pos2(x, center.y - galley.size().y * 0.5),
                galley,
                (Some(line.index) == index).then(|| (&lyrics.lines[line.index], seconds)),
                tint,
                palette.accent.gamma_multiply(line.opacity),
            );
        }
        self.lines
            .retain(|line| line.target_opacity > 0.0 || line.opacity > 0.005);
        if moving {
            ui.ctx().request_repaint();
        }
    }
}

fn fit(ui: &Ui, text: &str, width: f32, preferred: f32) -> Arc<egui::Galley> {
    let measured = ui.fonts(|fonts| {
        fonts
            .layout_no_wrap(
                text.to_owned(),
                FontId::proportional(preferred),
                Color32::WHITE,
            )
            .size()
            .x
    });
    let size = (preferred * (width / measured.max(1.0)).min(1.0))
        .max(11.0)
        .min(preferred);
    ui.fonts(|fonts| {
        fonts.layout_no_wrap(text.to_owned(), FontId::proportional(size), Color32::WHITE)
    })
}
