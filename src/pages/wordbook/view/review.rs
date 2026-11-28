use super::{label, Card};
use crate::theme::Palette;
use egui::{vec2, Color32, Ui};

pub(super) struct Session {
    cards: Vec<Card>,
    index: usize,
    revealed: bool,
    open: bool,
    error: String,
}
impl Session {
    pub fn new(cards: Vec<Card>) -> Self {
        Self {
            cards,
            index: 0,
            revealed: false,
            open: true,
            error: String::new(),
        }
    }
    pub fn is_open(&self) -> bool {
        self.open
    }
    pub fn close(&mut self) {
        self.open = false;
    }
    pub fn show(&mut self, parent: &Ui, p: Palette) -> bool {
        if !self.open {
            return false;
        }
        let p = if p.tint == Palette::new("dark").tint {
            Palette::new("dark")
        } else {
            Palette::new("light")
        };
        let background = if p.text.r() > 128 {
            Color32::from_rgb(20, 24, 28)
        } else {
            Color32::from_rgb(248, 249, 251)
        };
        let mut close = false;
        let mut rate = None;
        let mut skip = false;
        let modal = egui::Modal::new(egui::Id::new("wordbook-review"))
            .frame(
                egui::Frame::new()
                    .fill(background)
                    .corner_radius(18)
                    .inner_margin(20),
            )
            .show(parent.ctx(), |ui| {
                super::super::super::preferences::style(ui, p);
                ui.set_width((ui.ctx().screen_rect().width() - 88.0).clamp(280.0, 440.0));
                ui.horizontal(|ui| {
                    ui.label(label("词条回顾", 18.0, p.text).strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        close = ui.button("关闭").clicked();
                    });
                });
                if let Some(card) = self.cards.get(self.index) {
                    ui.label(label(
                        format!(
                            "{} / {} · {}",
                            self.index + 1,
                            self.cards.len(),
                            if card.language.is_empty() {
                                "待确认"
                            } else {
                                super::language_title(&card.language)
                            }
                        ),
                        12.0,
                        p.secondary,
                    ));
                    egui::ScrollArea::vertical()
                        .id_salt(("review-body", self.index, self.revealed))
                        .auto_shrink([false, false])
                        .max_height((ui.ctx().screen_rect().height() - 240.0).max(90.0))
                        .show(ui, |ui| {
                            ui.label(label(&card.word, 25.0, p.text).strong());
                            if !card.reading.is_empty() {
                                ui.label(label(&card.reading, 14.0, p.accent));
                            }
                            if !card.sentence.is_empty() {
                                ui.add_space(8.0);
                                ui.label(label(&card.sentence, 14.0, p.secondary));
                            }
                            if self.revealed {
                                ui.separator();
                                ui.label(label(&card.meaning, 15.0, p.text));
                                if !card.sentence_zh.is_empty() {
                                    ui.label(label(&card.sentence_zh, 13.0, p.secondary));
                                }
                                if !card.note.is_empty() {
                                    ui.label(label(&card.note, 12.0, p.subtle));
                                }
                            } else {
                                ui.add_space(12.0);
                                ui.label(label("先回想含义，再揭晓答案。", 13.0, p.subtle));
                            }
                        });
                    if !self.error.is_empty() {
                        ui.add(egui::Label::new(label(&self.error, 12.0, p.accent)).truncate());
                    }
                    ui.separator();
                    ui.horizontal(|ui| {
                        if !self.revealed {
                            if ui
                                .add(egui::Button::new("揭晓答案").min_size(vec2(112.0, 34.0)))
                                .clicked()
                            {
                                self.revealed = true;
                            }
                        } else {
                            if ui
                                .add(egui::Button::new("还不熟").min_size(vec2(90.0, 34.0)))
                                .clicked()
                            {
                                rate = Some(false);
                            }
                            if ui
                                .add(egui::Button::new("已掌握").min_size(vec2(90.0, 34.0)))
                                .clicked()
                            {
                                rate = Some(true);
                            }
                        }
                        skip = ui.button("跳过").clicked();
                    });
                } else {
                    ui.add_space(24.0);
                    ui.label(label(
                        format!("本轮完成，共浏览 {} 条。", self.cards.len()),
                        18.0,
                        p.text,
                    ));
                    ui.add_space(24.0);
                    close |= ui.button("返回单词本").clicked();
                }
            });
        if close || modal.should_close() {
            self.open = false;
        }
        let mut changed = false;
        if let Some(mastered) = rate {
            match super::super::review(self.cards[self.index].id, mastered) {
                Ok(()) => {
                    changed = true;
                    self.index += 1;
                    self.revealed = false;
                    self.error.clear();
                }
                Err(error) => self.error = error.to_string(),
            }
        } else if skip {
            self.index += 1;
            self.revealed = false;
            self.error.clear();
        }
        changed
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn review_hides_meaning_and_translation_until_revealed_and_fits_small_viewports() {
        for revealed in [false, true] {
            let ctx = egui::Context::default();
            crate::theme::install_fonts(&ctx);
            let mut session = Session::new(vec![Card {
                id: 1,
                word: "memory".into(),
                meaning: "SECRET_DEFINITION".into(),
                sentence: "source sentence".into(),
                sentence_zh: "SECRET_TRANSLATION".into(),
                language: "en".into(),
                ..Default::default()
            }]);
            session.revealed = revealed;
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(640.0, 420.0));
            let mut last = Vec::new();
            for _ in 0..3 {
                last = ctx
                    .run(
                        egui::RawInput {
                            screen_rect: Some(screen),
                            ..Default::default()
                        },
                        |ctx| {
                            egui::CentralPanel::default().show(ctx, |ui| {
                                session.show(ui, Palette::new("dark"));
                            });
                        },
                    )
                    .shapes;
            }
            let text = last
                .iter()
                .filter_map(|shape| {
                    if let egui::Shape::Text(text) = &shape.shape {
                        Some(text.galley.text())
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            assert_eq!(text.contains("SECRET_DEFINITION"), revealed);
            assert_eq!(text.contains("SECRET_TRANSLATION"), revealed);
            let bounds = egui::containers::AreaState::load(&ctx, egui::Id::new("wordbook-review"))
                .unwrap()
                .rect();
            assert!(screen.contains_rect(bounds), "{bounds:?}");
        }
    }
}
