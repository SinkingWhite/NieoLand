use super::{glyph, label, paint_text, ready, run, segmented, small_icon};
use crate::{
    native,
    services::clash::{self, Action, Client, Snapshot, MODES},
    settings::ClashSettings,
    theme::Palette,
};
use eframe::egui::{self, pos2, vec2, Align2, Rect, Sense, Ui};
use std::{
    sync::mpsc::Receiver,
    time::{Duration, Instant},
};

#[derive(Default)]
pub(super) struct Panel {
    client: Option<Client>,
    job: Option<Receiver<(Client, Option<Snapshot>)>>,
    snapshot: Option<Snapshot>,
    command: Option<Action>,
    next_poll: Option<Instant>,
}

impl Panel {
    pub(super) fn refresh(&mut self, ui: &Ui, settings: &ClashSettings) {
        if let Some((client, snapshot)) = ready(&mut self.job) {
            self.client = Some(client);
            let next = if snapshot.is_some() { 1 } else { 3 };
            self.snapshot = snapshot;
            self.next_poll = Some(Instant::now() + Duration::from_secs(next));
        }
        if self.job.is_some() {
            return;
        }
        if let Some(wait) = self
            .next_poll
            .and_then(|next| next.checked_duration_since(Instant::now()))
        {
            if self.command.is_none() && !wait.is_zero() {
                ui.ctx().request_repaint_after(wait);
                return;
            }
        }
        let client = self
            .client
            .take()
            .unwrap_or_else(|| Client::new(settings.clone()));
        let command = self.command.take();
        self.job = Some(run(ui, move || client.update(command)));
    }

    pub(super) fn tile_states(&self) -> Option<(bool, bool)> {
        self.snapshot
            .as_ref()
            .map(|state| (state.sysproxy, state.tun))
    }

    pub(super) fn command(&mut self, action: Action) {
        self.command = Some(action);
        self.next_poll = None;
    }

    pub(super) fn show(&mut self, ui: &mut Ui, rect: Rect, p: Palette, settings: &ClashSettings) {
        ui.painter().rect_filled(rect, 18, p.card);
        let Some(state) = &self.snapshot else {
            paint_text(
                ui,
                rect.min + vec2(14., 19.),
                Align2::LEFT_CENTER,
                "Clash Verge",
                13.,
                p.text,
            );
            paint_text(
                ui,
                rect.min + vec2(14., 53.),
                Align2::LEFT_CENTER,
                "未启动 Clash Verge",
                12.,
                p.secondary,
            );
            if !settings.app.is_empty()
                && super::icon(
                    ui,
                    pos2(rect.right() - 25., rect.top() + 20.),
                    '\u{e8a7}',
                    14.,
                    "打开 Clash Verge",
                    p,
                )
                .clicked()
            {
                native::open(clash::expand(&settings.app));
            }
            return;
        };
        ui.scope_builder(
            egui::UiBuilder::new().max_rect(Rect::from_min_max(
                rect.min + vec2(14., 10.),
                rect.max - vec2(10., 10.),
            )),
            |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        label("Clash Verge", 13., p.text).family(crate::theme::heading_family()),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if small_icon(ui, '\u{e8a7}', "打开 Clash Verge", p)
                            && !settings.app.is_empty()
                        {
                            native::open(clash::expand(&settings.app));
                        }
                        ui.label(label(
                            format!("↑ {}   ↓ {}", bytes(state.up), bytes(state.down)),
                            11.5,
                            p.secondary,
                        ));
                    });
                });
                ui.add_space(-2.);
                ui.horizontal(|ui| {
                    let modes = MODES.map(|(_, label)| label);
                    let active = MODES
                        .iter()
                        .position(|(key, _)| *key == state.mode)
                        .unwrap_or(0);
                    let selected = segmented(ui, &modes, active, 168., p);
                    if selected != active {
                        self.command = Some(Action::Mode(MODES[selected].0));
                        ui.ctx().request_repaint();
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if let Some(action) = node_menu(ui, &state.nodes, p) {
                            self.command = Some(action);
                            ui.ctx().request_repaint();
                        }
                    });
                });
            },
        );
    }
}

fn short_node(name: &str) -> String {
    if let Some((_, host)) = name.split_once('@') {
        host.chars().take(5).collect()
    } else {
        name.to_owned()
    }
}

fn node_menu(ui: &mut Ui, nodes: &clash::Nodes, p: Palette) -> Option<Action> {
    let title = if nodes.current.is_empty() {
        "—".to_owned()
    } else {
        short_node(&nodes.current)
    };
    let title = if let Some(delay) = nodes.delay {
        format!("{title}  {delay}ms")
    } else if nodes.timed_out {
        format!("{title}  超时")
    } else {
        title
    };
    let text_width = ui.fonts(|fonts| {
        fonts
            .layout_no_wrap(title.clone(), egui::FontId::proportional(11.5), p.text)
            .size()
            .x
    });
    let width = (text_width + 38.).clamp(52., ui.available_width().clamp(52., 190.));
    let (rect, response) = ui.allocate_exact_size(vec2(width, 28.), Sense::click());
    ui.painter()
        .rect_filled(rect, 14, if response.hovered() { p.hover } else { p.card });
    glyph(
        ui,
        rect.left_center() + vec2(14., 0.),
        '\u{e774}',
        12.,
        p.secondary,
    );
    ui.painter()
        .with_clip_rect(ui.clip_rect().intersect(rect.shrink2(vec2(7., 0.))))
        .text(
            pos2(rect.left() + 26., rect.center().y),
            Align2::LEFT_CENTER,
            title,
            egui::FontId::proportional(11.5),
            p.text,
        );

    let popup = ui.id().with("clash nodes");
    if response.clicked() && !nodes.choices.is_empty() {
        ui.memory_mut(|mem| mem.toggle_popup(popup));
    }
    let mut action = None;
    super::menu::style(ui, p);
    egui::popup_below_widget(
        ui,
        popup,
        &response,
        egui::PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            super::menu::animate(ui);
            ui.set_width(super::menu::WIDTH);
            egui::ScrollArea::vertical()
                .max_height(125.)
                .show(ui, |ui| {
                    for name in nodes.choices.iter().take(60) {
                        let suffix = name
                            .split_once('@')
                            .map_or(String::new(), |(user, _)| format!("    {user}"));
                        let desc = format!("{}{suffix}", short_node(name));
                        if super::menu::item(ui, name, &desc, *name == nodes.current, p) {
                            action = Some(Action::Select(nodes.group.clone(), name.clone()));
                        }
                    }
                });
            ui.separator();
            if !nodes.current.is_empty()
                && super::menu::item(ui, "test-latency", "测试当前节点延迟", false, p)
            {
                action = Some(Action::Delay(nodes.current.clone()));
            }
        },
    );
    if action.is_some() {
        ui.memory_mut(|mem| mem.close_popup());
    }
    action
}

fn bytes(mut value: f64) -> String {
    let units = ["B/s", "K/s", "M/s", "G/s", "T/s"];
    let mut unit = 0;
    while value >= 1024. && unit < units.len() - 1 {
        value /= 1024.;
        unit += 1;
    }
    if unit == 0 || value >= 100. {
        format!("{value:.0}{}", units[unit])
    } else {
        format!("{value:.1}{}", units[unit])
    }
}
