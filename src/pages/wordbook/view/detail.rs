use super::{label, Card};
use crate::theme::Palette;
use egui::{vec2, Button, Color32, Ui};

pub(super) struct Editor {
    original: Card,
    draft: Card,
    tab: usize,
    open: bool,
    discard: bool,
    error: String,
}

impl Editor {
    pub fn new(card: Card) -> Self {
        let mut draft = card.clone();
        if draft.reading.trim().is_empty() {
            let definition = crate::services::translation::parse_definition(&draft.meaning);
            if !definition.reading.is_empty() {
                draft.reading = definition.reading;
                draft.meaning = definition.meaning;
            }
        }
        Self {
            original: card,
            draft,
            tab: 0,
            open: true,
            discard: false,
            error: String::new(),
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    fn changed(&self) -> bool {
        self.draft != self.original
    }

    pub fn request_close(&mut self) {
        if self.changed() {
            self.discard = true;
        } else {
            self.open = false;
        }
    }

    pub fn show(&mut self, parent: &Ui, p: Palette, can_save: bool, anki_enabled: bool) -> bool {
        if !self.open {
            return false;
        }
        let p = if p.tint == Palette::new("dark").tint {
            Palette::new("dark")
        } else {
            Palette::new("light")
        };
        let dark = p.text.r() > 128;
        let foreground = if dark { Color32::BLACK } else { Color32::WHITE };
        let background = if dark {
            Color32::from_rgb(20, 24, 28)
        } else {
            Color32::from_rgb(248, 249, 251)
        };
        let screen = parent.ctx().screen_rect();
        let mut close = false;
        let mut save = false;
        let response = egui::Modal::new(egui::Id::new("wordbook-detail"))
            .frame(
                egui::Frame::new()
                    .fill(background)
                    .corner_radius(18)
                    .inner_margin(20)
                    .stroke(egui::Stroke::new(1.0, p.rim)),
            )
            .show(parent.ctx(), |ui| {
                super::super::super::preferences::style(ui, p);
                ui.set_width((screen.width() - 88.0).clamp(280.0, 440.0));
                ui.horizontal(|ui| {
                    ui.label(
                        label(
                            if self.draft.id == 0 {
                                "新增词条"
                            } else {
                                "词条详情"
                            },
                            18.0,
                            p.text,
                        )
                        .strong(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        close = ui.button("关闭").clicked();
                    });
                });
                ui.horizontal(|ui| {
                    for (index, title) in ["词条", "语境", "笔记"].iter().enumerate() {
                        let active = self.tab == index;
                        if ui
                            .add(
                                Button::new(label(
                                    *title,
                                    13.0,
                                    if active { foreground } else { p.text },
                                ))
                                .fill(if active { p.text } else { p.card })
                                .corner_radius(12)
                                .min_size(vec2(80.0, 30.0)),
                            )
                            .clicked()
                        {
                            self.tab = index;
                        }
                    }
                });
                egui::ScrollArea::vertical()
                    .id_salt(("wordbook-detail-body", self.tab))
                    .max_height((screen.height() - 272.0).max(90.0))
                    .auto_shrink([false, false])
                    .show(ui, |ui| match self.tab {
                        0 => {
                            field(ui, "词语 / 短语", &mut self.draft.word, 1);
                            ui.horizontal(|ui| {
                                ui.label("语言");
                                let selected = super::super::LANGUAGES
                                    .iter()
                                    .find(|(code, _)| *code == self.draft.language)
                                    .map_or("待确认", |(_, name)| *name);
                                egui::ComboBox::from_id_salt("wordbook-detail-language")
                                    .selected_text(selected)
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(
                                            &mut self.draft.language,
                                            String::new(),
                                            "待确认",
                                        );
                                        for (code, name) in super::super::LANGUAGES {
                                            ui.selectable_value(
                                                &mut self.draft.language,
                                                (*code).into(),
                                                *name,
                                            );
                                        }
                                    });
                            });
                            ui.checkbox(&mut self.draft.mastered, "已掌握（本机回顾）");
                            field(ui, "读音（可选）", &mut self.draft.reading, 1);
                            field(ui, "释义", &mut self.draft.meaning, 4);
                            if self.draft.language.is_empty() {
                                ui.label(label(
                                    "无法确定旧词条的语言，请按实际内容选择。",
                                    12.0,
                                    p.secondary,
                                ));
                            }
                        }
                        1 => {
                            field(ui, "原句", &mut self.draft.sentence, 3);
                            field(ui, "原句译文", &mut self.draft.sentence_zh, 3);
                            field(ui, "来源", &mut self.draft.source, 1);
                        }
                        _ => {
                            field(ui, "个人笔记", &mut self.draft.note, 6);
                            ui.label(label(
                                if anki_enabled {
                                    "修改后可同步更新 Anki；掌握状态只用于本机回顾。"
                                } else {
                                    "掌握状态只用于本机回顾。"
                                },
                                12.0,
                                p.secondary,
                            ));
                        }
                    });
                if !self.error.is_empty() {
                    ui.label(label(&self.error, 12.0, p.accent));
                }
                if !can_save {
                    ui.label(label("后台任务进行中，完成后可保存。", 12.0, p.secondary));
                } else if anki_enabled && self.original.exported > 0 {
                    ui.label(label(
                        "保存后可点击同步，更新对应 Anki 笔记。",
                        12.0,
                        p.secondary,
                    ));
                }
                ui.separator();
                if self.discard {
                    ui.label("有未保存的修改，是否放弃？");
                    ui.horizontal(|ui| {
                        if ui.button("继续编辑").clicked() {
                            self.discard = false;
                        }
                        if ui.button("放弃修改").clicked() {
                            self.open = false;
                        }
                    });
                } else {
                    ui.horizontal(|ui| {
                        let valid = can_save
                            && !self.draft.word.trim().is_empty()
                            && !self.draft.meaning.trim().is_empty()
                            && (self.draft.id == 0 || self.changed());
                        save = ui
                            .add_enabled(
                                valid,
                                Button::new(label("保存到本地", 13.0, foreground))
                                    .fill(p.text)
                                    .corner_radius(12)
                                    .min_size(vec2(112.0, 34.0)),
                            )
                            .clicked();
                        close |= ui
                            .add(Button::new("取消").min_size(vec2(76.0, 34.0)))
                            .clicked();
                    });
                }
            });
        if close || response.should_close() {
            self.request_close();
        }
        if save {
            match super::super::save(&self.draft) {
                Ok(_) => {
                    self.open = false;
                    return true;
                }
                Err(error) => self.error = error.to_string(),
            }
        }
        false
    }
}

fn field(ui: &mut Ui, title: &str, value: &mut String, rows: usize) {
    ui.push_id(title, |ui| {
        let name = ui.label(title);
        let edit = if rows == 1 {
            egui::TextEdit::singleline(value)
        } else {
            egui::TextEdit::multiline(value).desired_rows(rows)
        };
        ui.add(
            edit.font(egui::TextStyle::Body)
                .margin(egui::Margin::symmetric(10, 8))
                .desired_width(ui.available_width()),
        )
        .labelled_by(name.id);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_reading_is_suggested_without_changing_saved_content_or_overwriting_reading() {
        let card = Card {
            word: "abandon".into(),
            meaning: "abandon 读音 /əˈbændən/。动词：放弃".into(),
            ..Default::default()
        };
        let editor = Editor::new(card.clone());
        assert_eq!(editor.draft.reading, "/əˈbændən/");
        assert!(!editor.draft.meaning.contains("读音"));
        assert_eq!(editor.original, card);
        let mut manual = card;
        manual.reading = "手填读音".into();
        assert_eq!(Editor::new(manual.clone()).draft, manual);
    }
    #[test]
    fn detail_tabs_and_unsaved_confirmation_fit_the_small_island_viewport() {
        for size in [vec2(640.0, 460.0), vec2(640.0, 420.0)] {
            for tab in 0..3 {
                let ctx = egui::Context::default();
                crate::theme::install_fonts(&ctx);
                let mut editor = Editor::new(Card {
                    id: 1,
                    word: "memory".into(),
                    meaning: "完整释义\n".repeat(50),
                    sentence: "long context ".repeat(100),
                    exported: 2,
                    ..Default::default()
                });
                editor.tab = tab;
                editor.discard = true;
                editor.error = "同语言下已有此词，请打开已有词条编辑".into();
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
                for _ in 0..3 {
                    let _ = ctx.run(
                        egui::RawInput {
                            screen_rect: Some(screen),
                            ..Default::default()
                        },
                        |ctx| {
                            egui::CentralPanel::default().show(ctx, |ui| {
                                editor.show(ui, Palette::new("dark"), true, false);
                            });
                        },
                    );
                }
                let bounds =
                    egui::containers::AreaState::load(&ctx, egui::Id::new("wordbook-detail"))
                        .unwrap()
                        .rect();
                assert!(
                    screen.contains_rect(bounds),
                    "tab={tab} screen={screen:?} modal={bounds:?}"
                );
            }
        }
    }
    #[test]
    fn saved_details_open_without_lookup_and_cancel_discards_the_entire_draft() {
        let card = Card {
            id: 42,
            word: "memory".into(),
            language: "en".into(),
            meaning: "已保存的释义".into(),
            sentence: "original context".into(),
            sentence_zh: "原句译文".into(),
            note: "我的笔记".into(),
            source: "video".into(),
            reading: "/ˈmeməri/".into(),
            ..Default::default()
        };
        let mut editor = Editor::new(card.clone());
        assert_eq!(editor.draft, card);
        editor.request_close();
        assert!(!editor.is_open());
        let mut editor = Editor::new(card.clone());
        editor.draft.meaning = "edited".into();
        editor.request_close();
        assert!(editor.is_open() && editor.discard);
        assert_eq!(editor.original, card);
    }
}
