use crate::music_lyrics::LyricsLine;
use crate::theme::Palette;
use egui::{pos2, vec2, Color32, FontId, Rect, Stroke, Ui};
use std::time::Duration;

#[derive(Default)]
pub(crate) struct View {
    layers: Vec<Line>,
    current: Option<String>,
    last_time: Option<f64>,
}

struct Line {
    text: Option<String>,
    opacity: f32,
    y: f32,
    started: f64,
}

impl View {
    fn update(&mut self, text: Option<&str>, now: f64) -> bool {
        let text = text.filter(|text| !text.trim().is_empty());
        let dt = self
            .last_time
            .map_or(0., |last| (now - last).clamp(0., 0.05) as f32);
        self.last_time = Some(now);
        if self.layers.is_empty() {
            self.current = text.map(str::to_owned);
            self.layers.push(Line {
                text: self.current.clone(),
                opacity: 1.,
                y: 0.,
                started: now,
            });
        } else if self.current.as_deref() != text {
            self.current = text.map(str::to_owned);
            if let Some(line) = self
                .layers
                .iter_mut()
                .find(|line| line.text == self.current)
            {
                line.started = now;
            } else {
                self.layers.push(Line {
                    text: self.current.clone(),
                    opacity: 0.,
                    y: 9.,
                    started: now,
                });
            }
        }
        let blend = 1. - (-dt / 0.065).exp();
        let mut moving = false;
        for line in &mut self.layers {
            let active = line.text == self.current;
            let opacity = if active { 1. } else { 0. };
            let y = if active { 0. } else { -9. };
            line.opacity += (opacity - line.opacity) * blend;
            line.y += (y - line.y) * blend;
            moving |= (opacity - line.opacity).abs() > 0.002 || (y - line.y).abs() > 0.02;
        }
        self.layers
            .retain(|line| line.text == self.current || line.opacity > 0.002);
        while self.layers.len() > 4 {
            let index = self
                .layers
                .iter()
                .enumerate()
                .filter(|(_, line)| line.text != self.current)
                .min_by(|(_, a), (_, b)| a.opacity.total_cmp(&b.opacity))
                .unwrap()
                .0;
            self.layers.remove(index);
        }
        moving
    }

    pub fn paint(
        &mut self,
        ui: &Ui,
        rect: Rect,
        timed: Option<(&LyricsLine, f32)>,
        playing: bool,
        alpha: f32,
        p: Palette,
    ) {
        let now = ui.input(|i| i.time);
        let moving = self.update(timed.map(|(line, _)| line.text.as_str()), now);
        let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
        let width = (rect.width() - 4.).max(1.);
        let mut scrolling = false;
        let mut notes = false;
        for line in &self.layers {
            if line.opacity < 0.002 {
                continue;
            }
            let color = p.text.gamma_multiply(alpha * line.opacity);
            let center = rect.center() + vec2(0., line.y);
            if let Some(text) = &line.text {
                let font = FontId::proportional(13.);
                let measured = painter
                    .layout_no_wrap(text.clone(), font, Color32::WHITE)
                    .size()
                    .x;
                let size = (13. * (width / measured.max(1.)).min(1.)).max(11.);
                let galley = painter.layout_no_wrap(
                    text.clone(),
                    FontId::proportional(size),
                    Color32::WHITE,
                );
                let overflow = (galley.size().x - width).max(0.);
                let x = if overflow > 0.5 {
                    let travel = (overflow / 28.).max(1.) as f64;
                    let phase = (now - line.started).max(0.) % (2. * (travel + 1.));
                    let t = if phase < 1. {
                        0.
                    } else if phase < 1. + travel {
                        (phase - 1.) / travel
                    } else if phase < 2. + travel {
                        1.
                    } else {
                        1. - (phase - 2. - travel) / travel
                    } as f32;
                    scrolling |= playing;
                    rect.left() + 2. - overflow * t * t * (3. - 2. * t)
                } else {
                    center.x - galley.size().x / 2.
                };
                crate::lyric_paint::paint(
                    &painter,
                    pos2(x, center.y - galley.size().y / 2.),
                    galley,
                    timed.filter(|(active, _)| active.text == *text),
                    color,
                    p.accent.gamma_multiply(alpha * line.opacity),
                );
            } else {
                notes = true;
                for index in 0..3 {
                    let phase = if playing {
                        now as f32 * 2.4 + index as f32 * 1.6
                    } else {
                        0.
                    };
                    let head =
                        center + vec2((index as f32 - 1.) * 20. - 3., phase.sin() * 2.5 + 3.);
                    let ink = color.gamma_multiply(0.65 + 0.25 * phase.cos().powi(2));
                    painter.add(egui::Shape::ellipse_filled(head, vec2(3.2, 2.1), ink));
                    let top = head + vec2(2.5, -10.);
                    painter.line_segment([head + vec2(2.5, 0.), top], Stroke::new(1.5, ink));
                    painter.add(egui::Shape::line(
                        vec![top, top + vec2(4., 2.), top + vec2(5., 5.)],
                        Stroke::new(1.5, ink),
                    ));
                }
            }
        }
        if moving {
            ui.ctx().request_repaint_after(Duration::from_millis(16));
        } else if playing
            && (notes || scrolling || timed.is_some_and(|(line, _)| !line.words.is_empty()))
        {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_and_whitespace_lyrics_use_notes_and_repeated_rows_do_not_restart() {
        let mut view = View::default();
        view.update(Some("   "), 0.);
        assert!(view.layers[0].text.is_none());
        view.update(Some("第一句"), 0.02);
        let started = view.layers.last().unwrap().started;
        view.update(Some("第一句"), 0.04);
        assert_eq!(view.layers.last().unwrap().started, started);
        assert!(view
            .layers
            .iter()
            .any(|line| line.text.is_none() && line.opacity > 0.));
        assert!(view
            .layers
            .iter()
            .any(|line| line.text.is_some() && line.opacity > 0.));
    }

    #[test]
    fn interrupted_transitions_reuse_visible_rows_and_never_leave_an_empty_view() {
        let mut view = View::default();
        view.update(Some("A"), 0.);
        view.update(Some("B"), 0.03);
        let opacity = view
            .layers
            .iter()
            .find(|line| line.text.as_deref() == Some("A"))
            .unwrap()
            .opacity;
        view.update(Some("A"), 0.03);
        assert_eq!(view.layers.len(), 2);
        assert_eq!(
            view.layers
                .iter()
                .find(|line| line.text.as_deref() == Some("A"))
                .unwrap()
                .opacity,
            opacity
        );
        for i in 1..80 {
            view.update(
                if i % 2 == 0 { Some("C") } else { None },
                0.04 + i as f64 * 0.01,
            );
            assert!(view.layers.len() <= 4);
            assert!(view.layers.iter().map(|line| line.opacity).sum::<f32>() > 0.5);
        }
    }
}
