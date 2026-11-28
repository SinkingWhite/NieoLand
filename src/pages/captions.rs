use super::{label, menu};
use crate::{live, settings::TranslateSettings, theme::Palette};
use egui::Ui;

pub(super) fn languages(
    ui: &mut Ui,
    p: Palette,
    config: &mut TranslateSettings,
    enabled: bool,
) -> bool {
    let mut changed = false;
    ui.scope(|ui| {
        menu::style(ui, p);
        menu::controls_style(ui, p);
        ui.add_enabled_ui(enabled, |ui| {
            ui.horizontal(|ui| {
                ui.label(label("模型", 12.0, p.secondary));
                let selected = live::models::selected(&config.caption_model).ok();
                egui::ComboBox::from_id_salt("caption-model")
                    .width(220.0)
                    .selected_text(selected.map_or("选择识别模型", |model| model.title))
                    .show_ui(ui, |ui| {
                        menu::animate(ui);
                        for model in live::models::MODELS {
                            if menu::item(
                                ui,
                                model.id,
                                model.title,
                                config.caption_model == model.id,
                                p,
                            ) {
                                changed |= config.caption_model != model.id;
                                config.caption_model = model.id.into();
                                ui.close_menu();
                            }
                        }
                    });
                if let Ok(model) = live::models::selected(&config.caption_model) {
                    ui.label(label(
                        format!(
                            "{} · {:.0} MB",
                            if model.ready() {
                                "已下载"
                            } else {
                                "未下载"
                            },
                            model.megabytes()
                        ),
                        11.0,
                        p.secondary,
                    ));
                }
            });
            ui.horizontal(|ui| {
                ui.label(label("识别", 12.0, p.secondary));
                egui::ComboBox::from_id_salt("caption-source")
                    .width(96.0)
                    .selected_text(live::language_name(&config.caption_source))
                    .show_ui(ui, |ui| {
                        menu::animate(ui);
                        for (code, title) in live::LANGUAGES {
                            if menu::item(ui, code, title, config.caption_source == *code, p) {
                                changed |= config.caption_source != *code;
                                config.caption_source = (*code).into();
                                ui.close_menu();
                            }
                        }
                    });
                ui.add_space(6.0);
                ui.label(label("翻译为", 12.0, p.secondary));
                egui::ComboBox::from_id_salt("caption-target")
                    .width(112.0)
                    .selected_text(&config.caption_target)
                    .show_ui(ui, |ui| {
                        menu::animate(ui);
                        for target in live::TARGETS {
                            if menu::item(ui, target, target, config.caption_target == *target, p) {
                                changed |= config.caption_target != *target;
                                config.caption_target = (*target).into();
                                ui.close_menu();
                            }
                        }
                    });
            });
        })
        .response
        .on_hover_text("开始聆听前选择语言；更改时先停止聆听");
    });
    changed
}

pub(super) fn model_license(ui: &mut Ui, config: &TranslateSettings) {
    if config.caption_model == "sensevoice-small" {
        ui.hyperlink_to(
            "SenseVoice 权重：FunASR 模型许可（非 MIT）",
            "https://github.com/modelscope/FunASR/blob/main/MODEL_LICENSE",
        );
    }
}

#[derive(Default)]
pub(super) struct SettingsPopup {
    draft: Option<TranslateSettings>,
    tab: usize,
}

impl SettingsPopup {
    pub fn open(&mut self, config: &TranslateSettings) {
        self.draft = Some(config.clone());
        self.tab = 0;
    }

    pub fn is_open(&self) -> bool {
        self.draft.is_some()
    }

    pub fn close(&mut self) {
        self.draft = None;
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        p: Palette,
        settings: &mut crate::settings::Settings,
    ) -> bool {
        let Some(draft) = &mut self.draft else {
            return false;
        };
        let mut apply = false;
        let mut close = false;
        let screen = ui.ctx().screen_rect();
        let popup_palette = if p.tint == Palette::new("dark").tint {
            Palette::new("dark")
        } else {
            Palette::new("light")
        };
        let dark = popup_palette.text.r() > 128;
        let background = if dark {
            egui::Color32::from_rgba_unmultiplied(20, 24, 28, 176)
        } else {
            egui::Color32::from_rgba_unmultiplied(248, 249, 251, 206)
        };
        let response = egui::Modal::new(egui::Id::new("translation-settings-popup"))
            .backdrop_color(egui::Color32::from_black_alpha(32))
            .frame(
                egui::Frame::new()
                    .fill(background)
                    .stroke(egui::Stroke::new(1.0, popup_palette.rim))
                    .corner_radius(18)
                    .inner_margin(20),
            )
            .show(ui.ctx(), |ui| {
                super::preferences::style(ui, popup_palette);
                ui.set_width((screen.width() - 88.0).clamp(280.0, 440.0));
                ui.horizontal(|ui| {
                    ui.label(label("翻译设置", 18.0, popup_palette.text).strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        close |= ui.button("关闭").clicked();
                    });
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    for (index, title) in ["翻译服务", "实时字幕"].iter().enumerate() {
                        let active = self.tab == index;
                        let text = if active {
                            if dark {
                                egui::Color32::BLACK
                            } else {
                                egui::Color32::WHITE
                            }
                        } else {
                            popup_palette.text
                        };
                        if ui
                            .add(
                                egui::Button::new(label(*title, 13.0, text))
                                    .fill(if active {
                                        popup_palette.text
                                    } else {
                                        popup_palette.card
                                    })
                                    .corner_radius(12)
                                    .min_size(egui::vec2(96.0, 30.0)),
                            )
                            .clicked()
                        {
                            self.tab = index;
                        }
                    }
                });
                ui.add_space(8.0);
                egui::ScrollArea::vertical()
                    .id_salt(("translation-settings-content", self.tab))
                    .auto_shrink([false, false])
                    .max_height((screen.height() - 236.0).max(80.0))
                    .show(ui, |ui| {
                        // Keep field padding and focus treatment identical to settings.
                        if self.tab == 0 {
                            for (title, value, secret) in [
                                ("API Key", &mut draft.api_key, true),
                                ("服务地址", &mut draft.base_url, false),
                                ("翻译模型", &mut draft.model, false),
                            ] {
                                let name = ui.label(label(title, 12.0, popup_palette.secondary));
                                ui.add(
                                    egui::TextEdit::singleline(value)
                                        .password(secret)
                                        .font(egui::FontId::proportional(13.0))
                                        .margin(egui::Margin::symmetric(10, 8))
                                        .desired_width(ui.available_width()),
                                )
                                .labelled_by(name.id);
                                ui.add_space(4.0);
                            }
                            ui.label(label(
                                "文本翻译与实时字幕共用此服务。",
                                12.0,
                                popup_palette.secondary,
                            ));
                        } else {
                            let state = live::read();
                            languages(
                                ui,
                                popup_palette,
                                draft,
                                !state.running && !state.downloading,
                            );
                            model_license(ui, draft);
                            ui.label(label(
                                "更改模型或语言前请先停止聆听。",
                                12.0,
                                popup_palette.secondary,
                            ));
                            ui.add_space(8.0);
                            let name = ui
                                .label(label("字幕翻译提示词", 13.0, popup_palette.text).strong());
                            ui.label(label(
                                "支持 {源语言}、{目标语言}；留空使用默认值，重新开始聆听后生效。",
                                12.0,
                                popup_palette.secondary,
                            ));
                            ui.add(
                                egui::TextEdit::multiline(&mut draft.caption_prompt)
                                    .desired_rows(8)
                                    .margin(egui::Margin::same(10))
                                    .desired_width(ui.available_width())
                                    .font(egui::TextStyle::Body),
                            )
                            .labelled_by(name.id);
                            if ui.button("恢复默认提示词").clicked() {
                                draft.caption_prompt =
                                    crate::settings::DEFAULT_CAPTION_PROMPT.into();
                            }
                        }
                        ui.add_space(4.0);
                    });
                ui.add_space(12.0);
                ui.separator();
                ui.add_space(4.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let foreground = if dark {
                        egui::Color32::BLACK
                    } else {
                        egui::Color32::WHITE
                    };
                    apply = ui
                        .add(
                            egui::Button::new(label("应用更改", 13.0, foreground))
                                .fill(popup_palette.text)
                                .corner_radius(12)
                                .min_size(egui::vec2(100.0, 34.0)),
                        )
                        .clicked();
                    close |= ui
                        .add(egui::Button::new("取消").min_size(egui::vec2(76.0, 34.0)))
                        .clicked();
                });
            });
        if apply {
            settings.translate = self.draft.take().unwrap();
        } else if close || response.should_close() {
            self.draft = None;
        }
        apply
    }
}
