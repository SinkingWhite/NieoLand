//! Separate short transitions for song metadata and asynchronous artwork.
use super::*;

#[derive(Default)]
pub(super) struct MusicVisual {
    title: String,
    old_title: String,
    title_at: f64,
    cover: Option<egui::TextureHandle>,
    old_cover: Option<egui::TextureHandle>,
    cover_at: f64,
    waiting_since: Option<f64>,
    old_cover_opacity: f32,
}

impl MusicVisual {
    pub fn paint(
        &mut self,
        ui: &mut Ui,
        cover_rect: Rect,
        title_rect: Rect,
        track: Option<&Track>,
        artwork: Option<&egui::TextureHandle>,
        p: Palette,
    ) {
        let now = ui.input(|input| input.time);
        let title = track.map_or("未在播放", |track| track.title.as_str());
        if self.title.is_empty() {
            self.title = title.to_owned();
            self.title_at = now - 1.0;
        }
        // Source/artist/ID often arrive in separate updates. Only an actual
        // displayed title change should restart its visual transition.
        if self.title != title {
            self.old_title = std::mem::replace(&mut self.title, title.to_owned());
            self.title_at = now;
        }
        let ease = |elapsed: f64, duration: f64| {
            let t = (elapsed / duration).clamp(0.0, 1.0) as f32;
            t * t * (3.0 - 2.0 * t)
        };
        if artwork.is_none() && self.cover.is_some() && track.is_some() {
            self.waiting_since.get_or_insert(now);
        }
        let waiting_opacity = self
            .waiting_since
            .map_or(1.0, |start| 1.0 - 0.55 * ease(now - start, 0.28));
        let waiting = artwork.is_none()
            && track.is_some()
            && self.waiting_since.is_some_and(|start| now - start < 1.25);
        if !waiting
            && self.cover.as_ref().map(|texture| texture.id())
                != artwork.map(|texture| texture.id())
        {
            self.old_cover = self.cover.take();
            self.old_cover_opacity = waiting_opacity;
            self.cover = artwork.cloned();
            self.cover_at = now;
            self.waiting_since = None;
        } else if artwork.is_some() {
            self.waiting_since = None;
        }
        let cover_progress = ease(now - self.cover_at, 0.28);
        let title_progress = ease(now - self.title_at, 0.22);
        ui.painter()
            .rect_filled(cover_rect, 13, p.card.gamma_multiply(2.8));
        let paint_cover = |image: Option<&egui::TextureHandle>, opacity: f32| {
            if let Some(texture) = image {
                egui::Image::new((texture.id(), cover_rect.size()))
                    .corner_radius(13.0)
                    .tint(Color32::WHITE.gamma_multiply(opacity))
                    .paint_at(ui, cover_rect);
            } else {
                glyph(
                    ui,
                    cover_rect.center(),
                    '\u{e8d6}',
                    22.0,
                    p.secondary.gamma_multiply(opacity),
                );
            }
        };
        if cover_progress < 1.0 {
            paint_cover(
                self.old_cover.as_ref(),
                (1.0 - cover_progress) * self.old_cover_opacity,
            );
        }
        paint_cover(
            self.cover.as_ref(),
            cover_progress * if waiting { waiting_opacity } else { 1.0 },
        );
        for (text, opacity) in [
            (self.old_title.as_str(), 1.0 - title_progress),
            (self.title.as_str(), title_progress),
        ] {
            if opacity <= 0.001 || text.is_empty() {
                continue;
            }
            ui.scope_builder(egui::UiBuilder::new().max_rect(title_rect), |ui| {
                ui.set_clip_rect(ui.clip_rect().intersect(title_rect));
                ui.set_opacity(opacity);
                ui.put(
                    title_rect,
                    egui::Label::new(label(text, 14.0, p.text).family(heading_family())).truncate(),
                );
            });
        }
        if cover_progress < 1.0 || title_progress < 1.0 {
            ui.ctx().request_repaint();
        }
        if waiting {
            ui.ctx().request_repaint_after(Duration::from_millis(16));
        }
        if cover_progress >= 1.0 {
            self.old_cover = None;
        }
        if title_progress >= 1.0 {
            self.old_title.clear();
        }
    }
}
