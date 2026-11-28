use super::{
    control_layout::{Control, Tile},
    glyph, label, paint_text, ready, run,
};
use crate::{
    native,
    services::{audio_controls as audio, system_controls as system},
    settings::ControlSettings,
    theme::Palette,
};
use egui::{self, pos2, vec2, Align2, Color32, Rect, Response, Sense, Ui};
use std::{
    collections::HashMap,
    sync::mpsc::Receiver,
    time::{Duration, Instant},
};

#[derive(Clone)]
enum Action {
    Audio(audio::Command),
    Dark(bool),
    Scheme(String),
}
impl Action {
    fn key(&self) -> String {
        match self {
            Self::Audio(action) => action.key(),
            Self::Dark(_) => "dark".into(),
            Self::Scheme(_) => "power".into(),
        }
    }
}
struct Reply {
    audio: Result<audio::Snapshot, String>,
    system: system::Snapshot,
    icons: Vec<(String, Option<egui::ColorImage>)>,
    error: String,
}

#[derive(Default)]
pub(super) struct Panel {
    audio: audio::Snapshot,
    system: system::Snapshot,
    job: Option<Receiver<Reply>>,
    commands: Vec<Action>,
    next_poll: Option<Instant>,
    last_job: Option<Instant>,
    icons: HashMap<String, Option<egui::TextureHandle>>,
    preview: HashMap<String, (f32, Instant)>,
    status: String,
}

impl Panel {
    pub fn poll(&mut self, ui: &Ui, config: &ControlSettings) {
        if let Some(reply) = ready(&mut self.job) {
            self.system = reply.system;
            self.status = reply.error;
            match reply.audio {
                Ok(snapshot) => self.audio = snapshot,
                Err(error) => self.status = error,
            }
            self.preview
                .retain(|_, (_, at)| at.elapsed() < Duration::from_millis(900));
            for app in &mut self.audio.apps {
                if let Some((value, _)) = self.preview.get(&app.id) {
                    app.volume = *value;
                }
            }
            self.icons
                .retain(|path, _| self.audio.apps.iter().any(|app| &app.path == path));
            for (path, icon) in reply.icons {
                let texture = icon.map(|icon| {
                    ui.ctx()
                        .load_texture(path.clone(), icon, egui::TextureOptions::LINEAR)
                });
                self.icons.insert(path, texture);
            }
            self.next_poll = Some(Instant::now() + Duration::from_millis(900));
        }
        let enabled = ["mixer", "output", "microphone", "dark_mode", "power"]
            .iter()
            .any(|key| config.enabled(key));
        if !enabled || self.job.is_some() {
            return;
        }
        if self
            .last_job
            .is_some_and(|at| at.elapsed() < Duration::from_millis(40))
        {
            ui.ctx().request_repaint_after(Duration::from_millis(40));
            return;
        }
        if self.commands.is_empty() {
            if let Some(wait) = self
                .next_poll
                .and_then(|at| at.checked_duration_since(Instant::now()))
            {
                ui.ctx().request_repaint_after(wait);
                return;
            }
        }
        let actions = std::mem::take(&mut self.commands);
        let known: Vec<_> = self.icons.keys().cloned().collect();
        let mixer_enabled = config.enabled("mixer");
        let want_audio = mixer_enabled || config.enabled("output") || config.enabled("microphone");
        self.last_job = Some(Instant::now());
        self.job = Some(run(ui, move || {
            let mut error = String::new();
            for action in actions {
                let result = match action {
                    Action::Audio(action) => audio::apply(action),
                    Action::Dark(value) => system::set_dark(value),
                    Action::Scheme(id) => system::set_scheme(&id),
                };
                if let Err(message) = result {
                    error = message;
                }
            }
            let audio = if want_audio {
                audio::snapshot(mixer_enabled)
            } else {
                Ok(audio::Snapshot::default())
            };
            let mut icons = Vec::new();
            if mixer_enabled {
                if let Ok(snapshot) = &audio {
                    for app in &snapshot.apps {
                        if !app.path.is_empty() && !known.contains(&app.path) {
                            icons.push((app.path.clone(), native::executable_icon(&app.path)));
                        }
                    }
                }
            }
            Reply {
                audio,
                system: system::snapshot(),
                icons,
                error,
            }
        }));
    }

    fn enqueue(&mut self, ui: &Ui, action: Action) {
        let key = action.key();
        self.commands.retain(|old| old.key() != key);
        self.commands.push(action);
        self.next_poll = None;
        ui.ctx().request_repaint();
    }

    pub fn tiles(&self, config: &ControlSettings) -> Vec<Tile> {
        let mut tiles = Vec::new();
        for (key, control, title, symbol, state) in [
            (
                "output",
                Control::Output,
                "音频输出",
                '\u{e7f5}',
                Some(!self.audio.outputs.is_empty()),
            ),
            (
                "microphone",
                Control::Microphone,
                "麦克风",
                '\u{e720}',
                self.audio.microphone.as_ref().map(|mic| !mic.muted),
            ),
            (
                "dark_mode",
                Control::DarkMode,
                "深色模式",
                '\u{e708}',
                self.system.dark,
            ),
            (
                "power",
                Control::Power,
                "电源电池",
                if self.system.power.charging {
                    '\u{e945}'
                } else {
                    '\u{e83f}'
                },
                self.system.power.online,
            ),
            (
                "screenshot",
                Control::Screenshot,
                "截图",
                '\u{e722}',
                Some(false),
            ),
        ] {
            if config.enabled(key) {
                tiles.push(Tile {
                    control,
                    title,
                    symbol,
                    state,
                });
            }
        }
        tiles
    }

    pub fn caption(&self, control: Control) -> Option<String> {
        match control {
            Control::Output => Some(
                self.audio
                    .outputs
                    .iter()
                    .find(|device| device.selected)
                    .map_or("无输出设备", |device| device.name.as_str())
                    .into(),
            ),
            Control::Microphone => Some(
                self.audio
                    .microphone
                    .as_ref()
                    .map_or("未检测到", |mic| {
                        if mic.muted {
                            "已静音"
                        } else {
                            "已开启"
                        }
                    })
                    .into(),
            ),
            Control::DarkMode => Some(
                self.system
                    .dark
                    .map_or("读取中…", |dark| if dark { "已开启" } else { "已关闭" })
                    .into(),
            ),
            Control::Power => {
                let power = &self.system.power;
                let state = if power.present == Some(false) {
                    "无电池".into()
                } else if let Some(percent) = power.percent {
                    format!(
                        "{percent}% · {}",
                        if power.charging {
                            "充电"
                        } else if power.online == Some(true) {
                            "已接电"
                        } else {
                            "电池供电"
                        }
                    )
                } else if power.online == Some(true) {
                    "接通电源".into()
                } else {
                    "读取中…".into()
                };
                Some(if power.simulated {
                    format!("模拟 {state}")
                } else {
                    state
                })
            }
            Control::Screenshot => Some("截取屏幕".into()),
            _ => None,
        }
    }

    pub fn click(&mut self, ui: &Ui, control: Control) {
        match control {
            Control::Microphone => {
                if let Some(mic) = &self.audio.microphone {
                    self.enqueue(ui, Action::Audio(audio::Command::Microphone(!mic.muted)));
                } else {
                    native::open("ms-settings:sound");
                }
            }
            Control::DarkMode => {
                if let Some(dark) = self.system.dark {
                    self.enqueue(ui, Action::Dark(!dark));
                }
            }
            Control::Screenshot => native::open("ms-screenclip:"),
            _ => {}
        }
    }

    pub fn menu(&mut self, ui: &mut Ui, response: &Response, control: Control, p: Palette) {
        if !matches!(control, Control::Output | Control::Power) {
            return;
        }
        let popup = response.id.with("device-menu");
        if response.clicked() {
            ui.memory_mut(|memory| memory.toggle_popup(popup));
        }
        let mut anchor = response.clone();
        anchor.rect = Rect::from_min_size(
            pos2(
                (response.rect.right() - 248.0).max(ui.ctx().screen_rect().left() + 16.0),
                response.rect.top(),
            ),
            vec2(248.0, response.rect.height()),
        );
        let mut action = None;
        ui.scope(|ui| {
            super::menu::style(ui, p);
            egui::popup_below_widget(
                ui,
                popup,
                &anchor,
                egui::PopupCloseBehavior::CloseOnClickOutside,
                |ui| {
                    super::menu::animate(ui);
                    ui.set_width(232.0);
                    egui::ScrollArea::vertical()
                        .max_height(180.0)
                        .show(ui, |ui| {
                            if matches!(control, Control::Output) {
                                if self.audio.outputs.is_empty() {
                                    ui.label(label(
                                        "没有可用的音频输出设备",
                                        12.0,
                                        super::menu::colors(p).secondary,
                                    ));
                                }
                                for device in &self.audio.outputs {
                                    if super::menu::item(
                                        ui,
                                        &device.id,
                                        &device.name,
                                        device.selected,
                                        p,
                                    ) {
                                        action = Some(Action::Audio(audio::Command::Output(
                                            device.id.clone(),
                                        )));
                                    }
                                }
                            } else {
                                if self.system.power.simulated {
                                    ui.label(label(
                                        "正在显示模拟电池状态",
                                        11.0,
                                        super::menu::colors(p).secondary,
                                    ));
                                }
                                for scheme in &self.system.schemes {
                                    if super::menu::item(
                                        ui,
                                        &scheme.id,
                                        &scheme.name,
                                        scheme.selected,
                                        p,
                                    ) {
                                        action = Some(Action::Scheme(scheme.id.clone()));
                                    }
                                }
                                if self.system.schemes.is_empty() {
                                    ui.label(label(
                                        "没有可用的电源计划",
                                        12.0,
                                        super::menu::colors(p).secondary,
                                    ));
                                }
                            }
                        });
                },
            );
        });
        if let Some(action) = action {
            ui.memory_mut(|memory| memory.close_popup());
            self.enqueue(ui, action);
        }
    }

    pub fn mixer(&mut self, ui: &mut Ui, rect: Rect, p: Palette) {
        ui.painter().rect_filled(rect, 18.0, p.card);
        paint_text(
            ui,
            rect.min + vec2(14.0, 18.0),
            Align2::LEFT_CENTER,
            "音量合成器",
            13.0,
            p.text,
        );
        let body = Rect::from_min_max(rect.min + vec2(12.0, 36.0), rect.max - vec2(12.0, 10.0));
        let mut actions = Vec::new();
        ui.scope_builder(
            egui::UiBuilder::new()
                .id_salt("app-volume-mixer")
                .max_rect(body),
            |ui| {
                ui.set_clip_rect(ui.clip_rect().intersect(body));
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if !self.status.is_empty() {
                            ui.label(label(&self.status, 11.0, p.secondary));
                        }
                        if self.audio.apps.is_empty() {
                            ui.label(label(
                                if self.job.is_some() {
                                    "正在读取应用音量…"
                                } else {
                                    "应用播放声音后会显示在这里"
                                },
                                12.0,
                                p.secondary,
                            ));
                        }
                        for app in &mut self.audio.apps {
                            ui.push_id(&app.id, |ui| {
                                let (row, _) = ui.allocate_exact_size(
                                    vec2(ui.available_width(), 42.0),
                                    Sense::hover(),
                                );
                                let icon = Rect::from_center_size(
                                    pos2(row.left() + 14.0, row.center().y),
                                    vec2(23.0, 23.0),
                                );
                                if let Some(Some(texture)) = self.icons.get(&app.path) {
                                    ui.painter().image(
                                        texture.id(),
                                        icon,
                                        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                                        Color32::WHITE,
                                    );
                                } else {
                                    glyph(ui, icon.center(), '\u{e767}', 18.0, p.secondary);
                                }
                                let response = ui
                                    .interact(
                                        icon.expand(3.0),
                                        ui.id().with("mute"),
                                        Sense::click(),
                                    )
                                    .on_hover_text(format!(
                                        "{} · 点击{}",
                                        app.name,
                                        if app.muted { "取消静音" } else { "静音" }
                                    ));
                                if response.clicked() {
                                    actions.push(Action::Audio(audio::Command::Mute(
                                        app.id.clone(),
                                        app.targets.clone(),
                                        !app.muted,
                                    )));
                                    app.muted = !app.muted;
                                }
                                let name = Rect::from_min_max(
                                    row.min + vec2(36.0, 0.0),
                                    pos2(row.right() - 42.0, row.top() + 17.0),
                                );
                                ui.put(
                                    name,
                                    egui::Label::new(label(&app.name, 11.0, p.secondary))
                                        .halign(egui::Align::Min)
                                        .truncate(),
                                );
                                paint_text(
                                    ui,
                                    pos2(row.right() - 2.0, row.top() + 8.5),
                                    Align2::RIGHT_CENTER,
                                    if app.muted {
                                        "静音".into()
                                    } else {
                                        format!("{:.0}%", app.volume * 100.0)
                                    },
                                    10.5,
                                    p.secondary,
                                );
                                let slider = Rect::from_min_max(
                                    pos2(row.left() + 36.0, row.top() + 18.0),
                                    row.max,
                                );
                                ui.scope_builder(egui::UiBuilder::new().max_rect(slider), |ui| {
                                    ui.spacing_mut().slider_width = slider.width();
                                    let response = ui.add_sized(
                                        slider.size(),
                                        egui::Slider::new(&mut app.volume, 0.0..=1.0)
                                            .show_value(false),
                                    );
                                    if response.changed() {
                                        self.preview
                                            .insert(app.id.clone(), (app.volume, Instant::now()));
                                        actions.push(Action::Audio(audio::Command::Volume(
                                            app.id.clone(),
                                            app.targets.clone(),
                                            app.volume,
                                        )));
                                        if app.muted && app.volume > 0.0 {
                                            app.muted = false;
                                            actions.push(Action::Audio(audio::Command::Mute(
                                                app.id.clone(),
                                                app.targets.clone(),
                                                false,
                                            )));
                                        }
                                    }
                                });
                            });
                        }
                    });
            },
        );
        for action in actions {
            self.enqueue(ui, action);
        }
    }
}
