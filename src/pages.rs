use crate::{
    clipboard, live, native, pet, services,
    settings::Settings,
    theme::{heading_family, icon_font, rgba, Palette},
};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, FontId, Pos2, Rect, RichText, Sense, Shape, Stroke, Ui,
};
use services::{MediaAction, Quote, Track};
use std::{
    collections::HashMap,
    sync::mpsc::Receiver,
    time::{Duration, Instant},
};

mod wordbook;

mod captions;
mod clash_controls;
mod clipboard_page;
mod clipboard_preview;
mod code_badge;
mod control_layout;
mod home;
mod launcher;
mod lyrics;
mod mail;
mod menu;
mod messages;
mod music_visual;
mod preferences;
mod provider_icons;
mod selection;
mod system_widgets;
mod transition;
mod translation;
mod usage;
mod weather;
pub use preferences::PreferencesChange;

#[derive(Default)]
pub struct Pages {
    track: Option<Track>,
    lyrics: Option<std::sync::Arc<services::Lyrics>>,
    artwork: Option<egui::TextureHandle>,
    music_visual: music_visual::MusicVisual,
    lyrics_status: String,
    lyric_view: lyrics::LyricView,
    media_actions: Vec<MediaAction>,
    weather: weather::Panel,
    stocks: Option<Vec<Quote>>,
    stocks_job: Option<Receiver<Vec<Quote>>>,
    stock_market: usize,
    stock_input: String,
    stock_matches: Vec<(String, String)>,
    stock_search: Option<Receiver<Vec<(String, String)>>>,
    stock_selected: Option<String>,
    stocks_updated: Option<String>,
    chart_job: Option<Receiver<Vec<f32>>>,
    chart: Vec<f32>,
    add_stock: bool,
    radio: Option<[Option<bool>; 2]>,
    radio_job: Option<Receiver<[Option<bool>; 2]>>,
    brightness: Option<Option<f32>>,
    brightness_job: Option<Receiver<Option<f32>>>,
    brightness_retry_at: Option<Instant>,
    clash: clash_controls::Panel,
    system_widgets: system_widgets::Panel,
    control_canvas: control_layout::Canvas,
    clips: Option<Vec<clipboard::Item>>,
    clip_category: clipboard::Category,
    clip_scroll_top: bool,
    messages: messages::Messages,
    translation: usize,
    text_translation: translation::Panel,
    caption_selection: Option<selection::Collection>,
    translation_settings: captions::SettingsPopup,
    wordbook: wordbook::View,
    usage: usage::Panel,
    copied_clip: Option<(u64, Instant)>,
    clip_images: HashMap<String, Option<egui::TextureHandle>>,
    clip_file_previews: clipboard_preview::Cache,
    launcher: launcher::LauncherStrip,
    pet: pet::Pet,
    preferences: preferences::Preferences,
}

pub enum Action {
    SettingsChanged(PreferencesChange),
    Command(&'static str),
    KeepOpen,
    Pass,
    Subtitles,
    ToggleCaption,
    DownloadCaptionModel,
    RetryLyrics,
    TranslationSettings,
}

fn run<T: Send + 'static>(ui: &Ui, job: impl FnOnce() -> T + Send + 'static) -> Receiver<T> {
    let ctx = ui.ctx().clone();
    services::task(move || ctx.request_repaint(), job)
}

fn ready<T>(pending: &mut Option<Receiver<T>>) -> Option<T> {
    let result = pending.as_ref()?.try_recv();
    match result {
        Ok(value) => {
            *pending = None;
            Some(value)
        }
        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
            *pending = None;
            None
        }
        Err(std::sync::mpsc::TryRecvError::Empty) => None,
    }
}

fn label(text: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(text).size(size).color(color)
}

fn paint_text(
    ui: &Ui,
    position: Pos2,
    align: Align2,
    text: impl ToString,
    size: f32,
    color: Color32,
) {
    ui.painter()
        .text(position, align, text, FontId::proportional(size), color);
}

fn glyph(ui: &Ui, position: Pos2, value: char, size: f32, color: Color32) {
    ui.painter().text(
        position,
        Align2::CENTER_CENTER,
        value,
        icon_font(size),
        color,
    );
}

fn icon(
    ui: &mut Ui,
    center: Pos2,
    value: char,
    size: f32,
    hint: &str,
    p: Palette,
) -> egui::Response {
    let rect = Rect::from_center_size(center, vec2(34.0, 34.0));
    let response = ui
        .interact(rect, ui.id().with(hint), Sense::click())
        .on_hover_text(hint);
    if response.hovered() {
        ui.painter().rect_filled(rect, 17, p.hover);
    }
    glyph(ui, center, value, size, p.text);
    response
}

fn button(ui: &mut Ui, text: &str, selected: bool, p: Palette) -> bool {
    ui.add(
        p.select_button(text, 13.0, selected)
            .corner_radius(13)
            .min_size(vec2(0.0, 26.0)),
    )
    .clicked()
}

fn card(ui: &mut Ui, p: Palette, inner: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(p.card)
        .corner_radius(15)
        .inner_margin(12)
        .show(ui, inner);
}

fn small_icon(ui: &mut Ui, value: char, hint: &str, p: Palette) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(28., 26.), Sense::click());
    let response = response.on_hover_text(hint);
    if response.hovered() {
        ui.painter().rect_filled(rect, 13, p.hover);
    }
    glyph(ui, rect.center(), value, 12., p.secondary);
    response.clicked()
}

fn segmented(ui: &mut Ui, labels: &[&str], active: usize, width: f32, p: Palette) -> usize {
    // Reference Segmented: height 28, selection inset 2 with r12.
    let (rect, _) = ui.allocate_exact_size(vec2(width, 28.), Sense::hover());
    let width = rect.width() / labels.len() as f32;
    let mut selection = active;
    for (index, label) in labels.iter().enumerate() {
        let area = Rect::from_min_size(
            rect.min + vec2(index as f32 * width, 0.),
            vec2(width, rect.height()),
        );
        let response = ui.interact(area, ui.id().with(("segment", label)), Sense::click());
        if index == active || response.hovered() {
            let block = if index == active {
                area.shrink2(vec2(2.0, 2.0))
            } else {
                area
            };
            ui.painter().rect_filled(
                block,
                if index == active { 12.0 } else { 14.0 },
                if index == active { p.pill } else { p.hover },
            );
        }
        paint_text(
            ui,
            area.center(),
            Align2::CENTER_CENTER,
            label,
            12.,
            if index == active {
                p.selected
            } else {
                p.secondary
            },
        );
        if response.clicked() {
            selection = index;
        }
    }
    selection
}

// Keep the immediate-mode drawing/context parameters explicit.
#[allow(clippy::too_many_arguments)]
fn control_slider(
    ui: &mut Ui,
    rect: Rect,
    value: f32,
    symbol: char,
    hint: &str,
    caption: Option<&str>,
    enabled: bool,
    p: Palette,
) -> (bool, Option<f32>) {
    let value = value.clamp(0., 1.);
    let (icon_area, drag_area) = rect.split_left_right_at_x(rect.left() + 30.);
    let press = ui
        .interact(icon_area, ui.id().with((hint, "icon")), Sense::click())
        .on_hover_text(hint);
    let drag = ui.interact(
        drag_area,
        ui.id().with((hint, "value")),
        Sense::click_and_drag(),
    );
    let outline = rect.shrink(0.5);
    ui.painter().rect_filled(outline, 17, p.hover);
    if value > 0. {
        let fill = Rect::from_min_size(
            outline.min,
            vec2(
                (outline.width() * value).max(outline.height()),
                outline.height(),
            ),
        );
        ui.painter().rect_filled(fill, 17, Color32::from_gray(242));
    }
    let ink = if value > 0. {
        Color32::from_rgb(30, 30, 34)
    } else {
        p.secondary
    };
    glyph(ui, icon_area.center(), symbol, 14., ink);
    let number = format!("{:.0}", value * 100.);
    paint_text(
        ui,
        rect.right_center() - vec2(12., 0.),
        Align2::RIGHT_CENTER,
        caption.unwrap_or(&number),
        11.5,
        if value > 0.9 { ink } else { p.secondary },
    );
    let moved = (enabled && (drag.clicked() || drag.dragged() || drag.drag_stopped()))
        .then(|| drag.interact_pointer_pos())
        .flatten()
        .map(|point| ((point.x - rect.left()) / rect.width()).clamp(0., 1.));
    (press.clicked(), moved)
}

fn input(ui: &mut Ui, text: &mut String, hint: &str, p: Palette) -> egui::Response {
    ui.add(
        egui::TextEdit::singleline(text)
            .hint_text(hint)
            .text_color(p.text)
            .background_color(p.card)
            .desired_width(195.0),
    )
}

pub(crate) fn time(seconds: f32) -> String {
    let seconds = seconds.max(0.0) as u32;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

impl Pages {
    pub fn component_interaction_active(&self) -> bool {
        self.launcher.dragging() || self.control_canvas.active()
    }
    pub fn set_launcher_drop_point(&mut self, point: Pos2) {
        self.launcher.set_drop_point(point);
    }
    pub fn set_music(
        &mut self,
        track: Option<Track>,
        lyrics: Option<std::sync::Arc<services::Lyrics>>,
        artwork: Option<egui::TextureHandle>,
        status: String,
    ) {
        self.track = track;
        self.lyrics = lyrics;
        self.artwork = artwork;
        self.lyrics_status = status;
    }

    pub fn take_media_actions(&mut self) -> Vec<MediaAction> {
        std::mem::take(&mut self.media_actions)
    }
    /// The clipboard page caches its list; the hotkey/clipboard listener calls
    /// this so the next paint re-reads history instead of showing a stale list.
    pub fn refresh_clipboard(&mut self) {
        self.clips = None;
        self.clip_file_previews.invalidate();
    }

    pub fn mail_busy(&self) -> bool {
        self.messages.mail_busy()
    }
    pub fn poll_mail(&mut self, ctx: &egui::Context) {
        self.messages.poll_mail(ctx);
    }

    pub fn wordbook_active(&mut self, outside_down: bool) -> bool {
        if outside_down {
            self.translation_settings.close();
        }
        self.wordbook.keep_open(outside_down) || self.translation_settings.is_open()
    }

    pub fn reset_preferences(&mut self) {
        self.preferences = preferences::Preferences::default();
    }

    pub fn theme_pending(&self, settings: &Settings) -> bool {
        self.preferences.theme_pending(settings)
    }

    pub fn theme_window(&mut self, ctx: &egui::Context, settings: &mut Settings) -> bool {
        self.preferences.theme_window(ctx, settings)
    }

    pub fn theme_live(&self) -> bool {
        self.preferences.theme_live()
    }

    pub fn stop_theme_preview(&mut self) {
        self.preferences.stop_theme_preview();
    }

    pub fn theme_preview(&self) -> Option<crate::theme::resolve::Resolved> {
        self.preferences.theme_preview()
    }

    pub fn theme_assets(&self) -> Option<(&std::collections::BTreeMap<String, Vec<u8>>, u64)> {
        self.preferences.theme_assets()
    }

    pub fn confirm_theme_leave(
        &mut self,
        ctx: &egui::Context,
        settings: &mut Settings,
    ) -> Option<bool> {
        self.preferences.confirm_theme_leave(ctx, settings)
    }

    pub fn preferences_status(&mut self, status: String) {
        self.preferences.status = status;
    }

    pub fn invalidate_preferences(&mut self, changes: &PreferencesChange) {
        if changes.weather {
            self.weather.invalidate();
        }
        if changes.stocks {
            self.stocks = None;
            self.stocks_job = None;
        }
        if changes.clash {
            self.clash = clash_controls::Panel::default();
        }
    }

    pub fn subtitles(&mut self) {
        self.translation = 1;
    }

    pub fn open_shelf(&mut self) {
        self.refresh_clipboard();
        self.clip_category = clipboard::Category::Shelf;
        self.clip_scroll_top = true;
    }

    pub fn clipboard_empty(&mut self) -> bool {
        self.clips.get_or_insert_with(clipboard::read).is_empty()
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        body: Rect,
        page: &str,
        p: Palette,
        settings: &mut Settings,
    ) -> Option<Action> {
        self.wordbook.configure(&settings.learn);
        if page != "ctl" {
            self.control_canvas.cancel(ui.ctx());
        }
        if page != "trans" {
            self.translation_settings.close();
        }
        menu::sync_context(ui.ctx(), p);
        let content = Rect::from_min_max(body.min + vec2(12.0, 54.0), body.max - vec2(12.0, 12.0));
        ui.scope_builder(
            egui::UiBuilder::new().id_salt(page).max_rect(content),
            |ui| {
                ui.set_clip_rect(ui.clip_rect().intersect(content));
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                ui.visuals_mut().override_text_color = Some(p.text);
                menu::style(ui, p);
                match page {
                    "home" => self.home(ui, content, p, settings),
                    "settings" => self.preferences.show(ui, p, settings),
                    "msg" => {
                        self.messages(ui, p);
                        None
                    }
                    "stock" => {
                        self.stocks(ui, p, settings);
                        None
                    }
                    "weather" => {
                        self.weather
                            .show(ui, p, settings)
                            .then_some(Action::SettingsChanged(PreferencesChange {
                                weather: true,
                                stocks: false,
                                clash: false,
                                hotkeys: false,
                            }))
                    }
                    "ctl" => {
                        self.controls(ui, p, settings);
                        None
                    }
                    "clip" => {
                        self.clipboard(ui, p);
                        None
                    }
                    "trans" => self.translate(ui, p, settings),
                    "usage" => {
                        self.usage.show(ui, p, settings);
                        None
                    }
                    _ => None,
                }
            },
        )
        .inner
    }

    fn messages(&mut self, ui: &mut Ui, p: Palette) {
        self.messages.show(ui, p);
    }

    fn stocks(&mut self, ui: &mut Ui, p: Palette, settings: &mut Settings) {
        if let Some(quotes) = ready(&mut self.stocks_job) {
            self.stocks = Some(quotes);
            self.stocks_updated = Some(services::time_text());
        }
        if let Some(results) = ready(&mut self.stock_search) {
            self.stock_matches = results;
        }
        if let Some(values) = ready(&mut self.chart_job) {
            self.chart = values;
        }
        let mut refresh = self.stocks.is_none();
        ui.horizontal(|ui| {
            let market = segmented(ui, &["A股", "港股", "美股"], self.stock_market, 180., p);
            if market != self.stock_market {
                self.stock_market = market;
                self.stock_selected = None;
                self.chart_job = None;
                self.chart.clear();
            }
            if self.add_stock {
                let response = input(ui, &mut self.stock_input, "代码 / 名称 / 拼音，回车搜索", p);
                if response.lost_focus()
                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                    && !self.stock_input.trim().is_empty()
                {
                    let query = self.stock_input.trim().to_owned();
                    self.stock_search = Some(run(ui, move || services::stock_search(query)));
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if small_icon(ui, '\u{e710}', "添加自选（代码 / 名称 / 拼音）", p) {
                    self.add_stock = !self.add_stock;
                }
                refresh |= small_icon(ui, '\u{e72c}', "刷新行情", p);
                if let Some(updated) = &self.stocks_updated {
                    let status = services::stock_market_status(self.stock_market);
                    ui.label(label(format!("{status}  {updated}"), 11.5, p.secondary));
                }
            });
        });
        if self.add_stock {
            let mut chosen = None;
            ui.horizontal_wrapped(|ui| {
                for (code, name) in &self.stock_matches {
                    if button(ui, &format!("{name} {code}"), false, p) {
                        chosen = Some(code.clone());
                    }
                }
            });
            if let Some(code) = chosen {
                if !settings.stocks.watchlist.contains(&code) {
                    settings.stocks.watchlist.push(code);
                    settings.save();
                }
                self.stock_matches.clear();
                self.add_stock = false;
                refresh = true;
            }
        }
        if refresh && self.stocks_job.is_none() {
            let codes = settings.stocks.watchlist.clone();
            self.stocks_job = Some(run(ui, move || services::quotes(codes)));
        }
        let selected = self.stock_selected.as_ref().and_then(|code| {
            self.stocks
                .as_ref()?
                .iter()
                .find(|quote| &quote.code == code)
        });
        if let Some(quote) = selected {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 82.), Sense::hover());
            ui.painter().rect_filled(r, 16, p.card);
            paint_text(
                ui,
                r.left_top() + vec2(12., 8.),
                Align2::LEFT_TOP,
                &quote.name,
                13.,
                p.text,
            );
            paint_text(
                ui,
                r.right_top() + vec2(-12., 8.),
                Align2::RIGHT_TOP,
                format!("{:.2}   {:+.2}%", quote.price, quote.percent),
                13.,
                p.text,
            );
            if self.chart.len() > 1 {
                let min = self.chart.iter().copied().fold(f32::INFINITY, f32::min);
                let max = self.chart.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                let graph = Rect::from_min_max(r.min + vec2(12., 24.), r.max - vec2(12., 8.));
                let points = self
                    .chart
                    .iter()
                    .enumerate()
                    .map(|(i, price)| {
                        pos2(
                            graph.left()
                                + graph.width() * (i as f32 / (self.chart.len() - 1) as f32),
                            graph.bottom()
                                - graph.height() * ((price - min) / (max - min).max(0.001)),
                        )
                    })
                    .collect();
                ui.painter()
                    .add(Shape::line(points, Stroke::new(1.5, p.accent)));
            }
        }
        let mut remove = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            let quotes = self.stocks.as_deref().unwrap_or_default();
            let prefix = ["s", "hk", "us"][self.stock_market];
            let mut shown = false;
            ui.spacing_mut().item_spacing.y = 0.;
            for quote in quotes.iter().filter(|quote| {
                quote.code.starts_with(prefix)
                    || (self.stock_market == 0 && quote.code.starts_with("bj"))
            }) {
                shown = true;
                let (rect, response) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 36.), Sense::click());
                if response.hovered() || self.stock_selected.as_ref() == Some(&quote.code) {
                    ui.painter().rect_filled(
                        rect.shrink2(vec2(0., 1.)),
                        12,
                        if response.hovered() { p.hover } else { p.card },
                    );
                }
                let y = rect.center().y;
                // Use the palette's up/down so rouge and sky themes keep matching
                // colours instead of the hard-coded dark-theme pair.
                let change = if quote.percent == 0.0 {
                    p.secondary
                } else if quote.percent < 0.0 {
                    p.down
                } else {
                    p.up
                };
                paint_text(
                    ui,
                    pos2(rect.left() + 12., y),
                    Align2::LEFT_CENTER,
                    &quote.name,
                    13.,
                    p.text,
                );
                paint_text(
                    ui,
                    pos2(rect.left() + 150., y),
                    Align2::LEFT_CENTER,
                    &quote.code,
                    10.5,
                    p.secondary,
                );
                let precision = if quote.price < 10. { 3 } else { 2 };
                paint_text(
                    ui,
                    pos2(rect.right() - 100., y),
                    Align2::RIGHT_CENTER,
                    format!("{:.precision$}", quote.price),
                    13.5,
                    p.text,
                );
                let badge = Rect::from_center_size(pos2(rect.right() - 49., y), vec2(78., 22.));
                ui.painter()
                    .rect_filled(badge, 11, rgba(change.r(), change.g(), change.b(), 46));
                paint_text(
                    ui,
                    badge.center(),
                    Align2::CENTER_CENTER,
                    format!("{:+.2}%", quote.percent),
                    12.5,
                    change,
                );
                if response.clicked() {
                    let code = quote.code.clone();
                    self.stock_selected = Some(code.clone());
                    self.chart.clear();
                    self.chart_job = Some(run(ui, move || services::stock_chart(code)));
                }
                response.context_menu(|ui| {
                    menu::animate(ui);
                    ui.set_width(menu::WIDTH);
                    if menu::item(ui, "remove-stock", "删除", false, p) {
                        remove = Some(quote.code.clone());
                        ui.close_menu();
                    }
                });
            }
            if !shown {
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), 40.),
                    egui::Layout::top_down(egui::Align::Center),
                    |ui| {
                        ui.label(label(
                            if self.stocks_job.is_some() {
                                "读取中…"
                            } else {
                                "自选为空，点右上角 + 添加"
                            },
                            12.,
                            p.subtle,
                        ));
                    },
                );
            }
        });
        if let Some(code) = remove {
            settings.stocks.watchlist.retain(|item| item != &code);
            if self.stock_selected.as_ref() == Some(&code) {
                self.stock_selected = None;
                self.chart_job = None;
            }
            self.stocks = None;
            settings.save();
            ui.ctx().request_repaint();
        }
    }

    fn controls(&mut self, ui: &mut Ui, p: Palette, settings: &mut Settings) {
        let components = &settings.controls;
        if ["clash", "sysproxy", "tun"]
            .iter()
            .any(|key| components.enabled(key))
        {
            self.clash.refresh(ui, &settings.clash);
        }
        self.system_widgets.poll(ui, components);
        if let Some(value) = ready(&mut self.radio_job) {
            self.radio = Some(value);
        }
        if let Some(value) = ready(&mut self.brightness_job) {
            if value.is_some() || self.brightness.flatten().is_none() {
                self.brightness = Some(value);
            }
            self.brightness_retry_at = value
                .is_none()
                .then(|| Instant::now() + Duration::from_secs(2));
        }
        let pointer = native::cursor();
        let position = (pointer.x as i32, pointer.y as i32);
        if self.radio.is_none() && self.radio_job.is_none() {
            self.radio_job = Some(run(ui, services::radio_state));
        }
        if self.brightness_job.is_none()
            && (self.brightness.is_none()
                || self
                    .brightness_retry_at
                    .is_some_and(|at| Instant::now() >= at))
        {
            self.brightness_retry_at = None;
            self.brightness_job = Some(run(ui, move || services::brightness(position, None)));
        }
        if let Some(at) = self.brightness_retry_at {
            ui.ctx()
                .request_repaint_after(at.saturating_duration_since(Instant::now()));
        }
        let (content, _) = ui.allocate_exact_size(
            vec2(ui.available_width(), ui.available_height()),
            Sense::hover(),
        );
        use control_layout::{Control, Tile};
        let clash = self.clash.tile_states();
        let mut tiles = vec![
            Tile {
                control: Control::Radio(0),
                title: "WLAN",
                symbol: '\u{e701}',
                state: self.radio.and_then(|states| states[0]),
            },
            Tile {
                control: Control::Radio(1),
                title: "蓝牙",
                symbol: '\u{e702}',
                state: self.radio.and_then(|states| states[1]),
            },
            Tile {
                control: Control::Sysproxy,
                title: "系统代理",
                symbol: '\u{e774}',
                state: clash.map(|(proxy, _)| proxy),
            },
            Tile {
                control: Control::Tun,
                title: "TUN 模式",
                symbol: '\u{e945}',
                state: clash.map(|(_, tun)| tun),
            },
        ];
        tiles.extend(self.system_widgets.tiles(components));
        let mut changed = self
            .control_canvas
            .update(ui, content, &mut settings.controls);
        let placements = self.control_canvas.placements(content, &settings.controls);
        let middle = ui.input(|i| {
            i.pointer.button_down(egui::PointerButton::Middle)
                || i.pointer.button_released(egui::PointerButton::Middle)
        });
        for item in placements {
            let item = self.control_canvas.animated(ui, item, content);
            let moving = self.control_canvas.dragging(item.key);
            ui.scope_builder(
                egui::UiBuilder::new().id_salt(item.key).max_rect(item.rect),
                |ui| {
                    ui.set_clip_rect(ui.clip_rect().intersect(item.rect));
                    if middle {
                        ui.disable();
                    }
                    ui.interact(item.rect, ui.id().with("placement-hint"), Sense::click())
                        .on_hover_text("中键拖动摆放 · 右键隐藏");
                    match item.key {
                        "volume" => {
                            let (volume, muted) = services::audio();
                            let symbol = if muted {
                                '\u{e74f}'
                            } else if volume < 0.34 {
                                '\u{e995}'
                            } else {
                                '\u{e767}'
                            };
                            let (mute, next) = control_slider(
                                ui,
                                item.rect,
                                volume,
                                symbol,
                                "音量",
                                muted.then_some("静音"),
                                true,
                                p,
                            );
                            if mute || (muted && next.is_some_and(|value| value > 0.001)) {
                                services::toggle_mute();
                            }
                            if let Some(value) = next {
                                services::set_volume(value);
                            }
                        }
                        "brightness" => {
                            let current = self.brightness.flatten();
                            let (open, next) = control_slider(
                                ui,
                                item.rect,
                                current.unwrap_or_default(),
                                '\u{e706}',
                                "亮度",
                                (self.brightness == Some(None)).then_some("不支持"),
                                current.is_some(),
                                p,
                            );
                            if open && current.is_none() {
                                native::open("ms-settings:display");
                            }
                            if let Some(value) = next {
                                if self.brightness_job.is_none() {
                                    self.brightness = Some(Some(value));
                                    self.brightness_job = Some(run(ui, move || {
                                        services::brightness(position, Some(value))
                                    }));
                                }
                            }
                        }
                        "clash" => self.clash.show(ui, item.rect, p, &settings.clash),
                        "mixer" => self.system_widgets.mixer(ui, item.rect, p),
                        key => {
                            if let Some(tile) = tiles.iter().find(|tile| tile.control.key() == key)
                            {
                                self.control_tile(ui, item.rect, tile, p);
                            }
                        }
                    }
                    if moving {
                        ui.painter().rect_stroke(
                            item.rect.shrink(0.5),
                            16,
                            Stroke::new(1.5, p.accent),
                            egui::StrokeKind::Inside,
                        );
                    }
                },
            );
        }
        changed |= self
            .control_canvas
            .menu(ui, &mut settings.controls, p, content);
        if changed {
            settings.save();
        }
    }

    fn control_tile(&mut self, ui: &mut Ui, rect: Rect, tile: &control_layout::Tile, p: Palette) {
        use control_layout::Control;
        let control = tile.control;
        let state = tile.state;
        let response = ui.interact(rect, ui.id().with("toggle"), Sense::click());
        ui.painter()
            .rect_filled(rect, 16, if response.hovered() { p.hover } else { p.card });
        let dot = pos2(rect.left() + 26., rect.center().y);
        let active = state == Some(true);
        ui.painter()
            .circle_filled(dot, 16., if active { p.accent } else { p.hover });
        glyph(
            ui,
            dot,
            tile.symbol,
            15.,
            if active { Color32::WHITE } else { p.secondary },
        );
        let caption = self.system_widgets.caption(control).unwrap_or_else(|| {
            match state {
                Some(true) if matches!(control, Control::Sysproxy) => "127.0.0.1",
                Some(true) => "已开启",
                Some(false) => "已关闭",
                None if matches!(control, Control::Sysproxy | Control::Tun) => "未启动",
                None if self.radio.is_some() => "未检测到",
                None => "检测中…",
            }
            .to_owned()
        });
        paint_text(
            ui,
            dot + vec2(24., -8.),
            Align2::LEFT_CENTER,
            tile.title,
            12.,
            p.text,
        );
        let text_area = Rect::from_min_max(pos2(dot.x + 24., dot.y + 2.), rect.max - vec2(8., 8.));
        let mut job = egui::text::LayoutJob::simple_singleline(
            caption.clone(),
            FontId::proportional(10.5),
            p.secondary,
        );
        job.wrap.max_width = text_area.width();
        job.wrap.max_rows = 1;
        let galley = ui.fonts(|f| f.layout_job(job));
        ui.painter()
            .with_clip_rect(ui.clip_rect().intersect(text_area))
            .galley(text_area.min, galley, p.secondary);
        self.system_widgets.menu(ui, &response, control, p);
        if response.clicked_by(egui::PointerButton::Primary) {
            ui.ctx().request_repaint();
            match control {
                Control::Sysproxy if state.is_some() => self
                    .clash
                    .command(services::clash::Action::Sysproxy(!active)),
                Control::Tun if state.is_some() => {
                    self.clash.command(services::clash::Action::Tun(!active))
                }
                Control::Sysproxy | Control::Tun => {}
                Control::Radio(index) => {
                    self.radio_job = Some(run(ui, move || {
                        if !state.is_some_and(|value| services::set_radio(index, !value)) {
                            native::open(
                                ["ms-settings:network-wifi", "ms-settings:bluetooth"][index],
                            );
                        }
                        services::radio_state()
                    }));
                }
                _ => self.system_widgets.click(ui, control),
            }
        }
        response.on_hover_text(format!(
            "{}\n{caption}\n中键拖动摆放 · 右键隐藏",
            tile.title
        ));
    }

    pub fn poll_translation(&mut self, ctx: &egui::Context) {
        self.text_translation.poll(ctx);
    }

    pub fn translate_clipboard(
        &mut self,
        ctx: &egui::Context,
        config: &crate::settings::TranslateSettings,
    ) {
        self.translation = 0;
        self.text_translation.translate_clipboard(ctx, config);
    }

    pub fn open_translation_settings(&mut self) {
        self.preferences.open_translation();
    }

    pub fn translation_settings_active(&self) -> bool {
        self.translation_settings.is_open()
    }

    fn translation_settings_popup(
        &mut self,
        ui: &mut Ui,
        p: Palette,
        settings: &mut Settings,
    ) -> Option<Action> {
        self.translation_settings
            .show(ui, p, settings)
            .then_some(Action::SettingsChanged(PreferencesChange {
                weather: false,
                stocks: false,
                clash: false,
                hotkeys: false,
            }))
    }

    fn translate(&mut self, ui: &mut Ui, p: Palette, settings: &mut Settings) -> Option<Action> {
        // Leave the existing system glass visible without painting page text
        // through the translucent settings surface.
        if self.translation_settings.is_open() {
            return self.translation_settings_popup(ui, p, settings);
        }
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            menu::controls_style(ui, p);
            for (i, name) in ["文本", "实时字幕", "单词本"].iter().enumerate() {
                let active = self.translation == i;
                let button = egui::Button::new(label(
                    *name,
                    13.,
                    if p.custom {
                        p.button_text
                    } else if active {
                        p.selected
                    } else {
                        p.secondary
                    },
                ))
                .fill(if active { p.pill } else { Color32::TRANSPARENT })
                .corner_radius(14);
                if ui.add_sized([76., 32.], button).clicked() {
                    self.translation = i;
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if small_icon(ui, '\u{e713}', "翻译设置", p) {
                    self.translation_settings.open(&settings.translate);
                }
            });
        });
        let mut action = None;
        match self.translation {
            0 => {
                action = self.text_translation.show(ui, p, settings);
                if let Some(selection) = self.text_translation.take_lookup() {
                    self.wordbook.open_translation_lookup(
                        ui,
                        selection.term,
                        &selection.original,
                        &selection.translated,
                        &settings.translate,
                        &selection.language,
                    );
                }
            }
            1 => {
                let state = live::read();
                let mut collect = None;
                if captions::languages(
                    ui,
                    p,
                    &mut settings.translate,
                    !state.running && !state.downloading,
                ) {
                    settings.save();
                }
                let selected_model = live::models::selected(&settings.translate.caption_model).ok();
                ui.label(label(
                    "本地识别电脑声音 · 原文实时更新，句末翻译",
                    11.0,
                    p.subtle,
                ));
                if settings.translate.api_key.trim().is_empty()
                    && settings.translate.caption_target != "仅原文"
                {
                    ui.label(label("未配置翻译服务，当前仅识别原文", 11.0, p.secondary));
                }
                ui.ctx().request_repaint_after(Duration::from_millis(100));
                ui.horizontal(|ui| {
                    menu::controls_style(ui, p);
                    let needs_download = selected_model.is_some_and(|model| !model.ready());
                    let title = if state.downloading {
                        "下载中 · 点击取消".to_owned()
                    } else if state.running {
                        format!(
                            "{} · 点击停止",
                            if state.status.is_empty() {
                                "聆听中"
                            } else {
                                &state.status
                            }
                        )
                    } else if needs_download {
                        "下载模型".to_owned()
                    } else {
                        "开始聆听".to_owned()
                    };
                    let response = ui
                        .add(
                            p.action_button(&title, 13.0, true)
                                .corner_radius(16)
                                .min_size(vec2(120.0, 32.0)),
                        )
                        .on_hover_text(if state.status.is_empty() {
                            "开始识别电脑播放声音"
                        } else {
                            &state.status
                        });
                    if response.clicked() {
                        action = Some(if needs_download && !state.downloading && !state.running {
                            Action::DownloadCaptionModel
                        } else {
                            Action::ToggleCaption
                        });
                    }
                    ui.add_enabled_ui(self.caption_selection.is_some(), |ui| {
                        if button(ui, "划词查询", false, p) {
                            collect = self.caption_selection.clone();
                        }
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if button(ui, "清空", false, p) {
                            live::clear();
                            self.caption_selection = None;
                        }
                    });
                });
                selection::hint(ui, p);
                let content_height = (ui.available_height() - 24.0).max(80.0);
                card(ui, p, |ui| {
                    ui.set_min_size(vec2(ui.available_width(), content_height));
                    if state.rows.is_empty() && state.partial.is_none() {
                        ui.centered_and_justified(|ui| {
                            ui.label(label(
                                "选择中 / 英 / 日语，播放视频后点「开始聆听」",
                                14.,
                                p.subtle,
                            ));
                        });
                    } else {
                        egui::ScrollArea::vertical()
                            .stick_to_bottom(true)
                            .max_height(content_height)
                            .show(ui, |ui| {
                                for row in &state.rows {
                                    ui.add_space(6.0);
                                    let original = selection::readonly(
                                        ui,
                                        ("caption-original", row.id),
                                        &row.text,
                                        selection::Context {
                                            original: &row.text,
                                            translated: &row.translated,
                                            language: &state.language,
                                        },
                                        p,
                                        12.5,
                                        true,
                                    );
                                    if original.focused {
                                        self.caption_selection = original.current;
                                    }
                                    if original.requested.is_some() {
                                        collect = original.requested;
                                    }
                                    if !row.translated.is_empty() {
                                        let translated = selection::readonly(
                                            ui,
                                            ("caption-translated", row.id),
                                            &row.translated,
                                            selection::Context {
                                                original: &row.text,
                                                translated: &row.translated,
                                                language: &state.target,
                                            },
                                            p,
                                            16.0,
                                            true,
                                        );
                                        if translated.focused {
                                            self.caption_selection = translated.current;
                                        }
                                        if translated.requested.is_some() {
                                            collect = translated.requested;
                                        }
                                    } else if row.pending {
                                        ui.label(label("正在翻译…", 11.0, p.subtle));
                                    }
                                    if !row.error.is_empty() {
                                        ui.label(label(&row.error, 11.0, p.secondary));
                                    }
                                }
                                if let Some(partial) = &state.partial {
                                    ui.add_space(8.0);
                                    ui.label(label(&partial.text, 16.0, p.text));
                                    ui.label(label(
                                        if state.running {
                                            "识别中 · 原文会随语音修正，句末自动翻译"
                                        } else {
                                            "未定稿"
                                        },
                                        10.5,
                                        p.subtle,
                                    ));
                                }
                            });
                    }
                });
                if let Some(item) = collect {
                    self.wordbook.open_translation_lookup(
                        ui,
                        item.term,
                        &item.original,
                        &item.translated,
                        &settings.translate,
                        &item.language,
                    );
                }
            }
            _ => self.wordbook.show(ui, p, settings),
        }
        if self.wordbook.show_lookup(ui, p, &settings.learn) {
            settings.learn.auto_sync = false;
            settings.save();
        }
        action
    }
}
