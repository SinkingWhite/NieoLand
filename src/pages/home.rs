//! Independent Home components and the space shared by face and lyrics.
use super::*;

impl Pages {
    pub(super) fn home(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        p: Palette,
        settings: &mut Settings,
    ) -> Option<Action> {
        let music = settings.island.home_music;
        let controls = settings.island.home_actions;
        // Launcher remains a separate strip. Component slots never overlap it.
        let upper = Rect::from_min_max(r.min, pos2(r.right(), r.bottom() - 66.0));
        let left = Rect::from_min_max(upper.min, pos2(upper.left() + 200.0, upper.bottom()));
        let right = Rect::from_min_max(pos2(upper.right() - 160.0, upper.top()), upper.max);
        let has_lyrics = settings.media.lyrics
            && self.track.is_some()
            && self
                .lyrics
                .as_ref()
                .is_some_and(|lyrics| lyrics.rows().any(|line| !line.trim().is_empty()));
        let mut action = None;
        if music {
            self.home_music(ui, r, p);
        }
        if controls {
            action = self.home_actions(ui, r, p, settings);
        }

        let mut face_rect = Rect::from_min_max(
            pos2(if music { left.right() } else { upper.left() }, upper.top()),
            pos2(
                if controls {
                    right.left()
                } else {
                    upper.right()
                },
                upper.bottom(),
            ),
        );
        let lyric_rect = if has_lyrics && !music {
            face_rect.min.x = left.right();
            Rect::from_center_size(
                left.center(),
                vec2(left.width() - 16.0, left.height() - 16.0),
            )
        } else if has_lyrics && !controls {
            face_rect.max.x = right.left();
            Rect::from_center_size(
                right.center(),
                vec2(right.width() - 12.0, right.height() - 16.0),
            )
        } else {
            let center = pos2(face_rect.center().x, upper.top() + 48.0);
            Rect::from_min_max(
                pos2(center.x - 120.0, center.y + 42.0),
                pos2(center.x + 120.0, center.y + 114.0),
            )
        };
        let center_lyrics = has_lyrics && music && controls;
        let face_center = if center_lyrics {
            pos2(face_rect.center().x, upper.top() + 48.0)
        } else {
            face_rect.center()
        };
        let face_scale = if center_lyrics {
            2.3
        } else {
            (face_rect.width() / 70.0)
                .min(face_rect.height() / 43.0)
                .clamp(2.3, 5.2)
        };
        // Animate in content coordinates: window resizing must not move the face
        // independently of the Home page's anchored layout.
        let face_center = pos2(
            r.left()
                + ui.ctx().animate_value_with_time(
                    ui.id().with("face-x"),
                    face_center.x - r.left(),
                    0.22,
                ),
            r.top()
                + ui.ctx().animate_value_with_time(
                    ui.id().with("face-y"),
                    face_center.y - r.top(),
                    0.22,
                ),
        );
        let face_scale =
            ui.ctx()
                .animate_value_with_time(ui.id().with("face-scale"), face_scale, 0.22);
        let press = if ui.input(|input| input.pointer.primary_down()) {
            1.0
        } else {
            0.0
        };
        self.pet
            .paint(ui, face_center, face_scale, p.text, p.accent, p.dark, press);

        if has_lyrics {
            if let Some(next) = self.home_lyrics(ui, lyric_rect, p, settings) {
                action = Some(next);
            }
        } else if settings.media.lyrics && self.track.is_some() && !self.lyrics_status.is_empty() {
            let status = Rect::from_center_size(
                pos2(face_rect.center().x, upper.bottom() - 10.0),
                vec2(face_rect.width().min(230.0), 20.0),
            );
            let busy = self.lyrics_status == "正在获取歌词…";
            let response = ui.put(
                status,
                egui::Button::new(label(&self.lyrics_status, 10.5, p.subtle)).frame(false),
            );
            if !busy && response.on_hover_text("点击重新获取歌词").clicked() {
                action = Some(Action::RetryLyrics);
            }
        }
        let launchers = Rect::from_min_max(
            pos2(r.left(), r.bottom() - 58.0),
            pos2(r.right(), r.bottom() - 4.0),
        );
        self.launcher.show(ui, launchers, p, settings);
        action
    }

    fn home_music(&mut self, ui: &mut Ui, r: Rect, p: Palette) {
        let track = self.track.as_ref();
        let cover = pos2(r.left() + 100.0, r.top() + 40.0);
        let cover_rect = Rect::from_center_size(cover, vec2(58.0, 58.0));
        let title_rect = Rect::from_min_size(
            pos2(cover.x - 90.0, cover_rect.bottom() + 8.0),
            vec2(180.0, 22.0),
        );
        self.music_visual
            .paint(ui, cover_rect, title_rect, track, self.artwork.as_ref(), p);
        let elapsed = track.map_or(0.0, Track::position);
        let duration = track.map_or(0.0, |track| track.duration);
        let progress = Rect::from_min_size(
            pos2(title_rect.left(), title_rect.bottom() + 12.0),
            vec2(180.0, 4.0),
        );
        ui.painter().rect_filled(progress, 2, p.track);
        paint_text(
            ui,
            progress.left_bottom() + vec2(0., 3.),
            Align2::LEFT_TOP,
            if track.is_some_and(|track| track.timeline_known) {
                time(elapsed)
            } else {
                "--:--".into()
            },
            10.5,
            p.subtle,
        );
        if duration > 0.0 {
            let response = ui.interact(
                progress.expand2(vec2(0., 6.)),
                ui.id().with("media-seek"),
                if track.is_some_and(|track| track.can_seek) {
                    Sense::click_and_drag()
                } else {
                    Sense::hover()
                },
            );
            let x = response
                .interact_pointer_pos()
                .map(|point| ((point.x - progress.left()) / progress.width()).clamp(0., 1.));
            let ratio = x
                .filter(|_| response.dragged())
                .unwrap_or_else(|| (elapsed / duration).clamp(0., 1.));
            let fill = Rect::from_min_size(
                progress.min,
                vec2(progress.width() * ratio, progress.height()),
            );
            ui.painter().rect_filled(fill, 2, p.text);
            if track.is_some_and(|track| track.can_seek)
                && (response.clicked() || response.drag_stopped())
            {
                if let Some(x) = x {
                    self.media_actions.push(MediaAction::Seek(x * duration));
                }
            }
            paint_text(
                ui,
                progress.right_bottom() + vec2(0.0, 3.0),
                Align2::RIGHT_TOP,
                time(duration),
                10.5,
                p.subtle,
            );
            if track.is_some_and(|media| media.playing) {
                ui.ctx().request_repaint_after(Duration::from_millis(500));
            }
        }
        let playing = track.is_some_and(|track| track.playing);
        for (index, (action, value, hint)) in [
            (MediaAction::Prev, '\u{e892}', "上一首"),
            (
                MediaAction::Play,
                if playing { '\u{e769}' } else { '\u{e768}' },
                "播放 / 暂停",
            ),
            (MediaAction::Next, '\u{e893}', "下一首"),
        ]
        .into_iter()
        .enumerate()
        {
            let position = pos2(
                cover.x + (index as f32 - 1.0) * 45.0,
                progress.bottom() + 40.0,
            );
            if index == 1 {
                ui.painter().circle_filled(position, 19.0, p.card);
            }
            if icon(ui, position, value, 16.0, hint, p).clicked() {
                self.media_actions.push(action);
            }
        }
    }

    fn home_actions(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        p: Palette,
        settings: &Settings,
    ) -> Option<Action> {
        let (_, muted) = services::audio();
        let always = settings.island.expand_mode == "always";
        let actions = [
            (
                if always { "\u{e718}" } else { "\u{e890}" },
                if always {
                    "常驻展开"
                } else {
                    "悬停展开"
                },
                always,
            ),
            ("\u{e8b0}", "可穿透", settings.island.passthrough),
            (
                if muted { "\u{e74f}" } else { "\u{e767}" },
                if muted { "已静音" } else { "静音" },
                muted,
            ),
            ("\u{e720}", "实时字幕", false),
        ];
        let mut action = None;
        for (index, (value, text, active)) in actions.into_iter().enumerate() {
            let point = pos2(
                r.right() - 110.0 + (index % 2) as f32 * 70.0,
                r.top() + 43.0 + (index / 2) as f32 * 70.0,
            );
            let hitbox = Rect::from_center_size(point + vec2(0.0, 12.0), vec2(66.0, 58.0));
            let response = ui.interact(hitbox, ui.id().with(text), Sense::click());
            if response.hovered() {
                ui.painter().rect_filled(hitbox, 16, p.hover);
            }
            let color = if active { p.accent } else { p.secondary };
            glyph(
                ui,
                point,
                value.chars().next().unwrap_or_default(),
                18.0,
                color,
            );
            paint_text(
                ui,
                point + vec2(0.0, 24.0),
                Align2::CENTER_CENTER,
                text,
                11.5,
                color,
            );
            if response.clicked() {
                match index {
                    0 => action = Some(Action::KeepOpen),
                    1 => action = Some(Action::Pass),
                    2 => services::toggle_mute(),
                    _ => action = Some(Action::Subtitles),
                }
            }
        }
        action
    }

    fn home_lyrics(
        &mut self,
        ui: &mut Ui,
        lyric_rect: Rect,
        p: Palette,
        settings: &Settings,
    ) -> Option<Action> {
        let track = self.track.as_ref();
        let elapsed = track.map_or(0.0, Track::position);
        let mut action = None;
        ui.scope_builder(
            egui::UiBuilder::new()
                .id_salt("home-lyrics")
                .max_rect(lyric_rect),
            |ui| {
                ui.set_clip_rect(ui.clip_rect().intersect(lyric_rect));
                if let Some(lyrics) = &self.lyrics {
                    let known = track.is_some_and(|track| track.timeline_known);
                    let index = if !known && lyrics.synced {
                        None
                    } else if lyrics.synced {
                        lyrics.index_at(elapsed)
                    } else {
                        Some(0)
                    };
                    if known || !lyrics.synced {
                        let lyric_palette = Palette {
                            text: p.lyric_text,
                            accent: settings.media.lyric_highlight_color(p.lyric_highlight),
                            ..p
                        };
                        self.lyric_view.paint(
                            ui,
                            lyric_rect,
                            lyrics.clone(),
                            index,
                            elapsed,
                            lyric_palette,
                        );
                    } else {
                        ui.painter().text(
                            lyric_rect.center(),
                            Align2::CENTER_CENTER,
                            "等待播放器进度",
                            FontId::proportional(13.0),
                            p.subtle,
                        );
                    }
                    if track.is_some_and(|track| track.playing) {
                        ui.ctx().request_repaint_after(Duration::from_millis(33));
                    }
                } else if track.is_some() && settings.media.lyrics {
                    ui.put(
                        lyric_rect.shrink2(vec2(0.0, 20.0)),
                        egui::Label::new(label(&self.lyrics_status, 11.0, p.subtle)).wrap(),
                    );
                }
            },
        );
        if self.track.is_some()
            && settings.media.lyrics
            && !self.lyrics_status.is_empty()
            && self.lyrics_status != "正在获取歌词…"
        {
            let retry = Rect::from_center_size(
                pos2(lyric_rect.center().x, lyric_rect.bottom() + 7.0),
                vec2(100.0, 18.0),
            );
            if ui
                .put(
                    retry,
                    egui::Button::new(label("重新获取歌词", 10.5, p.secondary)).frame(false),
                )
                .clicked()
            {
                action = Some(Action::RetryLyrics);
            }
        }
        action
    }
}
