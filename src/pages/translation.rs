use super::{label, menu, selection, Action};
use crate::{
    services::translation::{self, Record, Request},
    settings::{Settings, TranslateSettings},
    theme::Palette,
};
use egui::{Context, Ui};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver},
    Arc,
};

enum Event {
    Delta(String),
    Finished(Result<Record, String>, bool),
}

struct Job {
    events: Receiver<Event>,
    cancelled: Arc<AtomicBool>,
    received: bool,
}

#[derive(Default)]
pub(super) struct Panel {
    input: String,
    output: String,
    previous: String,
    transition: Option<f64>,
    job: Option<Job>,
    last: Option<Request>,
    error: Option<String>,
    status: String,
    history: Vec<Record>,
    history_job: Option<Receiver<Vec<Record>>>,
    history_loaded: bool,
    selection: String,
    input_selection: Option<LookupSelection>,
    lookup: Option<LookupSelection>,
    output_request: Option<Request>,
    copied_at: Option<f64>,
}

pub(super) use super::selection::Collection as LookupSelection;

impl Drop for Panel {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Panel {
    fn cancel(&mut self) {
        if let Some(job) = self.job.take() {
            job.cancelled.store(true, Ordering::Relaxed);
            self.status = "已停止".into();
        }
    }

    fn start(&mut self, ctx: &Context, config: &TranslateSettings, request: Request) {
        self.cancel();
        self.error = None;
        self.last = Some(request.clone());
        if request.input.trim().is_empty() {
            self.error = Some("请输入要翻译的内容".into());
            return;
        }
        if config.api_key.trim().is_empty() {
            self.error = Some("请先配置翻译服务的 API Key".into());
            return;
        }
        self.status = "等待译文…".into();
        let (tx, events) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        self.job = Some(Job {
            events,
            cancelled: cancelled.clone(),
            received: false,
        });
        let config = config.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = translation::stream(&config, &request, &cancelled, |delta| {
                if cancelled.load(Ordering::Relaxed) || tx.send(Event::Delta(delta)).is_err() {
                    return false;
                }
                ctx.request_repaint_after(std::time::Duration::from_millis(33));
                true
            })
            .map(|output| Record {
                request,
                output,
                time: chrono::Local::now().format("%m-%d %H:%M").to_string(),
            });
            if cancelled.load(Ordering::Relaxed) {
                return;
            }
            let saved = result
                .as_ref()
                .is_ok_and(|record| translation::save_history(record.clone()).is_ok());
            let _ = tx.send(Event::Finished(result, saved));
            ctx.request_repaint();
        });
    }

    pub(super) fn poll(&mut self, ctx: &Context) {
        if let Some(loaded) = super::ready(&mut self.history_job) {
            for record in loaded {
                if !self.history.iter().any(|old| old.request == record.request) {
                    self.history.push(record);
                }
            }
            self.history.truncate(20);
        }
        loop {
            let event = self.job.as_ref().map(|job| job.events.try_recv());
            match event {
                Some(Ok(Event::Delta(delta))) => {
                    let job = self.job.as_mut().unwrap();
                    if !job.received {
                        job.received = true;
                        self.output_request = self.last.clone();
                        self.selection.clear();
                        self.previous = std::mem::take(&mut self.output);
                        self.transition = Some(ctx.input(|i| i.time));
                    }
                    self.output.push_str(&delta);
                    self.status = "正在翻译…".into();
                }
                Some(Ok(Event::Finished(result, saved))) => {
                    self.job = None;
                    match result {
                        Ok(record) => {
                            self.output = record.output.clone();
                            translation::insert_record(&mut self.history, record);
                            self.status = if saved {
                                "翻译完成"
                            } else {
                                "翻译完成 · 历史保存失败"
                            }
                            .into();
                        }
                        Err(error) => {
                            self.error = Some(error);
                            self.status = "翻译失败".into();
                        }
                    }
                }
                Some(Err(mpsc::TryRecvError::Disconnected)) => {
                    self.job = None;
                    self.error = Some("翻译任务中断，请重试".into());
                }
                _ => break,
            }
        }
    }

    fn paste(&mut self) -> bool {
        match arboard::Clipboard::new().and_then(|mut clipboard| clipboard.get_text()) {
            Ok(text) if !text.trim().is_empty() => {
                self.input = text;
                self.input_selection = None;
                self.error = None;
                true
            }
            _ => {
                self.error = Some("剪贴板中没有可翻译的文本".into());
                false
            }
        }
    }

    pub(super) fn translate_clipboard(&mut self, ctx: &Context, config: &TranslateSettings) {
        if self.paste() {
            self.start(ctx, config, Request::new(self.input.clone(), config));
        }
    }

    pub(super) fn take_lookup(&mut self) -> Option<LookupSelection> {
        self.lookup.take()
    }

    fn request_lookup(&mut self) {
        let term = self.selection.trim();
        if term.is_empty() || term.chars().count() > 120 {
            return;
        }
        self.lookup = Some(LookupSelection {
            term: term.into(),
            original: self
                .output_request
                .as_ref()
                .map_or_else(|| self.input.clone(), |request| request.input.clone()),
            translated: self.output.clone(),
            language: self
                .output_request
                .as_ref()
                .map_or_else(String::new, |request| request.target.clone()),
        });
    }

    fn input_context<'a>(&'a self, config: &'a TranslateSettings) -> selection::Context<'a> {
        let paired = self
            .output_request
            .as_ref()
            .is_some_and(|request| request.input == self.input)
            && self.job.is_none();
        selection::Context {
            original: &self.input,
            translated: if paired { &self.output } else { "" },
            language: &config.source_language,
        }
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        p: Palette,
        settings: &mut Settings,
    ) -> Option<Action> {
        if !self.history_loaded {
            self.history_loaded = true;
            self.history_job = Some(super::run(ui, translation::load_history));
        }
        let mut action = None;
        let mut changed = false;
        menu::style(ui, p);
        menu::controls_style(ui, p);
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            changed |= language(
                ui,
                "source-language",
                &mut settings.translate.source_language,
                true,
                p,
            );
            if swap_button(ui, settings.translate.source_language != "自动识别", p).clicked() {
                self.cancel();
                std::mem::swap(
                    &mut settings.translate.source_language,
                    &mut settings.translate.target_language,
                );
                std::mem::swap(&mut self.input, &mut self.output);
                self.output_request = None;
                self.selection.clear();
                self.previous.clear();
                self.transition = None;
                self.error = None;
                self.status.clear();
                changed = true;
            }
            changed |= language(
                ui,
                "target-language",
                &mut settings.translate.target_language,
                false,
                p,
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.menu_button("最近翻译", |ui| {
                    menu::animate(ui);
                    if self.history.is_empty() {
                        ui.label("暂无翻译记录");
                    }
                    let mut selected = None;
                    egui::ScrollArea::vertical()
                        .max_height(224.0)
                        .show(ui, |ui| {
                            for (i, record) in self.history.iter().enumerate() {
                                let preview: String = record
                                    .request
                                    .input
                                    .split_whitespace()
                                    .collect::<Vec<_>>()
                                    .join(" ")
                                    .chars()
                                    .take(24)
                                    .collect();
                                let title = format!("{} · {}", record.time, preview);
                                if menu::item(ui, i, &title, false, p) {
                                    selected = Some(i);
                                }
                            }
                        });
                    if let Some(i) = selected {
                        self.cancel();
                        let record = self.history[i].clone();
                        self.input = record.request.input.clone();
                        self.output = record.output;
                        settings.translate.source_language = record.request.source.clone();
                        settings.translate.target_language = record.request.target.clone();
                        self.output_request = Some(record.request.clone());
                        self.selection.clear();
                        self.last = Some(record.request);
                        self.error = None;
                        self.status = "历史译文".into();
                        self.transition = None;
                        self.previous.clear();
                        changed = true;
                        ui.close_menu();
                    }
                });
            });
        });
        if changed {
            self.input_selection = None;
            settings.save();
        }
        let submit = ui.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::Enter));
        ui.add_space(10.0);
        card(ui, p, |ui| {
            ui.horizontal(|ui| {
                ui.label(label("原文", 12.0, p.secondary));
                ui.label(label(
                    format!("{} 字符", self.input.chars().count()),
                    10.5,
                    p.subtle,
                ));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_enabled_ui(self.input_selection.is_some(), |ui| {
                        if button(ui, "划词查询", false, p) {
                            self.lookup = self.input_selection.clone();
                        }
                    });
                    if button(ui, "清空", false, p) {
                        self.input.clear();
                        self.input_selection = None;
                    }
                    if button(ui, "粘贴", false, p) {
                        self.paste();
                    }
                });
            });
            egui::ScrollArea::vertical()
                .id_salt("translation-input-scroll")
                .max_height(70.0)
                .show(ui, |ui| {
                    let output = egui::TextEdit::multiline(&mut self.input)
                        .id_salt("translation-input")
                        .desired_width(ui.available_width())
                        .desired_rows(2)
                        .frame(false)
                        .text_color(p.text)
                        .font(egui::FontId::proportional(15.0))
                        .hint_text(label("输入或粘贴需要翻译的内容", 15.0, p.subtle))
                        .show(ui);
                    let selected = selection::from_output(
                        &output,
                        &self.input,
                        self.input_context(&settings.translate),
                        p,
                        true,
                    );
                    if output.response.changed() {
                        self.input_selection = None;
                    }
                    if selected.focused {
                        self.input_selection = selected.current;
                    }
                    if let Some(item) = selected.requested {
                        self.lookup = Some(item);
                    }
                });
        });
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            if self.job.is_some() {
                if button(ui, "停止翻译", false, p) {
                    self.cancel();
                }
            } else if button(ui, "翻译", true, p) {
                self.start(
                    ui.ctx(),
                    &settings.translate,
                    Request::new(self.input.clone(), &settings.translate),
                );
            }
            if button(ui, "翻译剪贴板", false, p) {
                self.translate_clipboard(ui.ctx(), &settings.translate);
            }
            if self.error.is_some() && self.last.is_some() && button(ui, "重试", false, p) {
                self.start(ui.ctx(), &settings.translate, self.last.clone().unwrap());
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(label("Ctrl + Enter 翻译", 10.5, p.subtle));
            });
        });
        if submit {
            self.start(
                ui.ctx(),
                &settings.translate,
                Request::new(self.input.clone(), &settings.translate),
            );
        }
        if settings.translate.api_key.trim().is_empty() {
            ui.horizontal(|ui| {
                ui.label(label("配置翻译服务后即可使用", 11.5, p.secondary));
                if button(ui, "设置翻译服务", false, p) {
                    action = Some(Action::TranslationSettings);
                }
            });
        }
        if let Some(error) = &self.error {
            ui.label(label(error, 11.5, p.accent));
        }
        let now = ui.input(|i| i.time);
        let t = self
            .transition
            .map_or(1.0, |start| ((now - start) / 0.18).clamp(0.0, 1.0) as f32);
        if t < 1.0 {
            ui.ctx().request_repaint();
        } else {
            self.previous.clear();
            self.transition = None;
        }
        card(ui, p, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(label("译文", 12.0, p.secondary));
                if self.job.is_some() {
                    ui.add(egui::Spinner::new().size(12.0));
                }
                ui.add_space(6.0);
                ui.label(label(&self.status, 11.0, p.secondary));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let valid = !self.selection.is_empty()
                        && self.selection.chars().count() <= 120
                        && self.job.is_none();
                    ui.add_enabled_ui(valid, |ui| {
                        if button(ui, "划词查询", false, p) {
                            self.request_lookup();
                        }
                    })
                    .response
                    .on_hover_text("选中译文中的单词或短语，查看释义并加入单词本（最多 120 字符）");
                    let copied = self.copied_at.is_some_and(|at| now - at < 1.5);
                    ui.add_enabled_ui(!self.output.is_empty(), |ui| {
                        if button(ui, if copied { "已复制" } else { "复制译文" }, false, p) {
                            ui.ctx().copy_text(self.output.clone());
                            self.copied_at = Some(now);
                            ui.ctx()
                                .request_repaint_after(std::time::Duration::from_millis(1500));
                        }
                    });
                });
            });
            egui::ScrollArea::vertical()
                .id_salt("translation-output-scroll")
                .auto_shrink([false, false])
                .max_height(ui.available_height().max(48.0))
                .show(ui, |ui| {
                    ui.set_min_height(48.0);
                    if self.output.is_empty() {
                        ui.label(label("译文将在这里显示", 14.0, p.subtle));
                    } else {
                        let origin = ui.cursor().min;
                        if !self.previous.is_empty() && t < 1.0 {
                            let galley = ui.painter().layout(
                                self.previous.clone(),
                                egui::FontId::proportional(15.0),
                                p.text.gamma_multiply(1.0 - t),
                                ui.available_width(),
                            );
                            ui.painter()
                                .galley(origin, galley, p.text.gamma_multiply(1.0 - t));
                        }
                        ui.scope(|ui| {
                            ui.set_opacity(t);
                            let selected = selection::readonly(
                                ui,
                                "translation-result",
                                &self.output,
                                selection::Context {
                                    original: self
                                        .output_request
                                        .as_ref()
                                        .map_or(self.input.as_str(), |request| &request.input),
                                    translated: &self.output,
                                    language: self
                                        .output_request
                                        .as_ref()
                                        .map_or("", |request| &request.target),
                                },
                                p,
                                15.0,
                                self.job.is_none(),
                            );
                            if selected.focused {
                                self.selection =
                                    selected.current.map_or_else(String::new, |item| item.term);
                            }
                            if self.job.is_none() {
                                if let Some(item) = selected.requested {
                                    self.lookup = Some(item);
                                }
                            }
                        });
                    }
                });
        });
        action
    }
}

fn language(ui: &mut Ui, id: &str, selected: &mut String, auto: bool, p: Palette) -> bool {
    let mut changed = false;
    egui::ComboBox::from_id_salt(id)
        .selected_text(selected.as_str())
        .width(132.0)
        .show_ui(ui, |ui| {
            menu::animate(ui);
            for value in translation::LANGUAGES.iter().skip(usize::from(!auto)) {
                if menu::item(ui, value, value, selected == value, p) {
                    changed |= selected != value;
                    *selected = (*value).into();
                    ui.close_menu();
                }
            }
        });
    changed
}

fn button(ui: &mut Ui, title: &str, primary: bool, p: Palette) -> bool {
    ui.add(
        p.action_button(title, 12.5, primary)
            .stroke(egui::Stroke::NONE)
            .corner_radius(12)
            .min_size(egui::vec2(0.0, 30.0)),
    )
    .clicked()
}

fn card(ui: &mut Ui, p: Palette, inner: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(p.card.gamma_multiply(0.7))
        .stroke(egui::Stroke::new(0.5, p.rim.gamma_multiply(0.35)))
        .corner_radius(16)
        .inner_margin(14)
        .show(ui, inner);
}

fn swap_button(ui: &mut Ui, enabled: bool, p: Palette) -> egui::Response {
    let response = ui
        .add_enabled(
            enabled,
            egui::Button::new("").min_size(egui::vec2(34.0, 30.0)),
        )
        .on_hover_text("交换语言和原文、译文；自动识别时请先选择原文语言");
    let color = if enabled { p.text } else { p.subtle };
    let center = response.rect.center();
    let stroke = egui::Stroke::new(1.3, color);
    for direction in [-1.0, 1.0] {
        let start = center + egui::vec2(-7.0 * direction, -4.0 * direction);
        let end = center + egui::vec2(7.0 * direction, -4.0 * direction);
        ui.painter().line_segment([start, end], stroke);
        ui.painter()
            .line_segment([end + egui::vec2(-3.0 * direction, -3.0), end], stroke);
        ui.painter()
            .line_segment([end + egui::vec2(-3.0 * direction, 3.0), end], stroke);
    }
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, "交换语言"));
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translation_actions_render_the_theme_button_background() {
        let ctx = Context::default();
        crate::theme::install_fonts(&ctx);
        let mut panel = Panel::default();
        panel.history_loaded = true;
        let mut settings = Settings::default();
        settings
            .appearance
            .overrides
            .entry("dark".into())
            .or_default()
            .dark
            .colors
            .insert(
                "button_background".into(),
                crate::theme::model::Color([123, 31, 67, 255]),
            );
        let p = crate::theme::resolve::resolve(&settings.appearance, "dark", egui::Color32::BLACK)
            .palette;
        for _ in 0..2 {
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(620.0, 400.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(ctx, |ui| {
                            panel.show(ui, p, &mut settings);
                        });
                },
            );
            for title in ["翻译", "翻译剪贴板", "设置翻译服务"] {
                let text = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.text() == title => Some(text),
                        _ => None,
                    })
                    .expect("translation action must be visible");
                let fill = output
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        egui::Shape::Rect(rect) if rect.rect.contains(text.pos) => Some(rect),
                        _ => None,
                    })
                    .min_by(|a, b| a.rect.area().total_cmp(&b.rect.area()))
                    .expect("action must have a background")
                    .fill;
                assert_eq!(fill, p.button, "{title} bypasses the theme");
            }
        }
    }

    #[test]
    fn text_controls_fit_the_translation_page_height() {
        let ctx = Context::default();
        crate::theme::install_fonts(&ctx);
        let mut panel = Panel::default();
        panel.history_loaded = true;
        panel.input = "이 노래를 들으면 작년 여름에 바닷가를 걸었던 기억이 나요.".into();
        panel.output =
            "When I hear this song, I remember walking along the beach last summer.".into();
        let mut settings = Settings::default();
        settings.translate.api_key = "local-test".into();
        for _ in 0..2 {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(620.0, 400.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(ctx, |ui| {
                            ui.add_space(32.0);
                            panel.show(ui, Palette::new("dark"), &mut settings);
                            assert!(
                                ui.min_rect().bottom() <= 400.1,
                                "Controls exceed page: {:?}",
                                ui.min_rect()
                            );
                        });
                },
            );
        }
    }

    #[test]
    fn unicode_selection_and_lookup_preserve_the_displayed_requests_context() {
        assert_eq!(
            selection::Context {
                original: "",
                translated: "",
                language: ""
            }
            .collect("这段한국어 text", 2..5)
            .unwrap()
            .term,
            "한국어"
        );
        let mut panel = Panel::default();
        panel.input = "未提交的新草稿".into();
        panel.output = "The previous translation".into();
        panel.output_request = Some(Request {
            input: "上次原文".into(),
            source: "自动识别".into(),
            target: "英语".into(),
        });
        panel.selection = "previous".into();
        panel.request_lookup();
        let lookup = panel.take_lookup().unwrap();
        assert_eq!(lookup.term, "previous");
        assert_eq!(lookup.language, "英语");
        assert_eq!(lookup.original, "上次原文");
        assert_eq!(lookup.translated, "The previous translation");
        panel.selection = "字".repeat(121);
        panel.request_lookup();
        assert!(panel.take_lookup().is_none());
    }

    #[test]
    fn first_delta_replaces_old_output_once_and_cancel_rejects_stale_updates() {
        let ctx = Context::default();
        let (send, events) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let mut panel = Panel::default();
        panel.output = "上次译文".into();
        panel.job = Some(Job {
            events,
            cancelled: cancelled.clone(),
            received: false,
        });
        panel.poll(&ctx);
        assert_eq!(panel.output, "上次译文");
        send.send(Event::Delta("新".into())).unwrap();
        panel.poll(&ctx);
        assert_eq!(panel.previous, "上次译文");
        assert_eq!(panel.output, "新");
        send.send(Event::Delta("译文".into())).unwrap();
        panel.poll(&ctx);
        assert_eq!(panel.previous, "上次译文");
        assert_eq!(panel.output, "新译文");
        panel.cancel();
        assert!(cancelled.load(Ordering::Relaxed));
        assert!(send.send(Event::Delta("旧任务".into())).is_err());
        panel.poll(&ctx);
        assert_eq!(panel.output, "新译文");
    }

    #[test]
    fn failure_keeps_partial_translation_separate_from_error() {
        let ctx = Context::default();
        let (send, events) = mpsc::channel();
        let mut panel = Panel::default();
        panel.job = Some(Job {
            events,
            cancelled: Arc::new(AtomicBool::new(false)),
            received: false,
        });
        send.send(Event::Delta("部分译文".into())).unwrap();
        send.send(Event::Finished(Err("连接中断".into()), false))
            .unwrap();
        panel.poll(&ctx);
        assert_eq!(panel.output, "部分译文");
        assert_eq!(panel.error.as_deref(), Some("连接中断"));
        assert!(panel.job.is_none());
        assert!(panel.history.is_empty());
    }
}
#[test]
fn original_selection_uses_current_input_and_never_pairs_it_with_an_old_translation() {
    let mut panel = Panel::default();
    let mut config = TranslateSettings::default();
    config.source_language = "英语".into();
    panel.input = "good morning".into();
    panel.output = "旧译文".into();
    panel.output_request = Some(Request {
        input: "different input".into(),
        source: "英语".into(),
        target: "简体中文".into(),
    });
    let selected = panel
        .input_context(&config)
        .collect(&panel.input, 0..4)
        .unwrap();
    assert_eq!(selected.term, "good");
    assert_eq!(selected.original, "good morning");
    assert_eq!(selected.translated, "");
    assert_eq!(selected.language, "英语");
    panel.output_request.as_mut().unwrap().input = panel.input.clone();
    panel.output = "早上好".into();
    let selected = panel
        .input_context(&config)
        .collect(&panel.input, 5..12)
        .unwrap();
    panel.input = "new draft".into();
    assert_eq!(selected.original, "good morning");
    assert_eq!(selected.translated, "早上好");
}
