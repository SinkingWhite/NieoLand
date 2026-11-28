use crate::settings::{ControlSettings, CONTROL_COMPONENTS};
use egui::{pos2, vec2, PointerButton, Pos2, Rect, Sense, Ui, Vec2};

#[derive(Clone, Copy, Hash)]
pub(super) enum Control {
    Radio(usize),
    Sysproxy,
    Tun,
    Output,
    Microphone,
    DarkMode,
    Power,
    Screenshot,
}

impl Control {
    pub fn key(self) -> &'static str {
        match self {
            Self::Radio(0) => "wifi",
            Self::Radio(_) => "bluetooth",
            Self::Sysproxy => "sysproxy",
            Self::Tun => "tun",
            Self::Output => "output",
            Self::Microphone => "microphone",
            Self::DarkMode => "dark_mode",
            Self::Power => "power",
            Self::Screenshot => "screenshot",
        }
    }
}

pub(super) struct Tile {
    pub control: Control,
    pub title: &'static str,
    pub symbol: char,
    pub state: Option<bool>,
}

#[derive(Clone)]
pub(super) struct Placement {
    pub key: &'static str,
    pub rect: Rect,
}

fn default_rect(key: &str) -> Rect {
    let (x, y, width, height) = match key {
        "volume" => (0., 0., 332., 34.),
        "brightness" => (0., 44., 332., 34.),
        "clash" => (0., 90., 332., 86.),
        "mixer" => (0., 188., 332., 202.),
        "wifi" => (344., 0., 132., 56.),
        "bluetooth" => (484., 0., 132., 56.),
        "output" => (344., 64., 132., 56.),
        "microphone" => (484., 64., 132., 56.),
        "dark_mode" => (344., 128., 132., 56.),
        "power" => (484., 128., 132., 56.),
        "sysproxy" => (344., 192., 132., 56.),
        "tun" => (484., 192., 132., 56.),
        _ => (344., 256., 132., 56.),
    };
    Rect::from_min_size(pos2(x, y), vec2(width, height))
}

fn clamp_position(position: Vec2, size: Vec2, canvas: Vec2) -> Vec2 {
    position.clamp(Vec2::ZERO, (canvas - size).max(Vec2::ZERO))
}

const GAP: f32 = 8.;
const SNAP: f32 = 10.;

fn overlaps(a: Rect, b: Rect) -> bool {
    a.left() < b.right() + GAP - 0.01
        && a.right() + GAP - 0.01 > b.left()
        && a.top() < b.bottom() + GAP - 0.01
        && a.bottom() + GAP - 0.01 > b.top()
}

fn axes(size: Vec2, bounds: Rect, occupied: &[Rect]) -> [Vec<f32>; 2] {
    let mut x = vec![bounds.left(), bounds.right() - size.x];
    let mut y = vec![bounds.top(), bounds.bottom() - size.y];
    for rect in occupied {
        x.extend([
            rect.left(),
            rect.right() - size.x,
            rect.left() - size.x - GAP,
            rect.right() + GAP,
        ]);
        y.extend([
            rect.top(),
            rect.bottom() - size.y,
            rect.top() - size.y - GAP,
            rect.bottom() + GAP,
        ]);
    }
    [x, y]
}

fn nearest_free(size: Vec2, preferred: Pos2, bounds: Rect, occupied: &[Rect]) -> Option<Rect> {
    let [mut xs, mut ys] = axes(size, bounds, occupied);
    xs.push(preferred.x);
    ys.push(preferred.y);
    let mut best = None;
    let mut distance = f32::INFINITY;
    for x in xs {
        for &y in &ys {
            let rect = Rect::from_min_size(pos2(x, y), size);
            let d = rect.min.distance_sq(preferred);
            if d < distance
                && bounds.contains_rect(rect)
                && !occupied.iter().any(|other| overlaps(rect, *other))
            {
                best = Some(rect);
                distance = d;
            }
        }
    }
    best
}

fn snap_rect(size: Vec2, desired: Pos2, bounds: Rect, occupied: &[Rect]) -> Rect {
    let clamped = bounds.min + clamp_position(desired - bounds.min, size, bounds.size());
    let [xs, ys] = axes(size, bounds, occupied);
    let snap = |value: f32, anchors: Vec<f32>, origin: f32| {
        anchors
            .into_iter()
            .min_by(|a, b| (a - value).abs().total_cmp(&(b - value).abs()))
            .filter(|anchor| (*anchor - value).abs() <= SNAP)
            .unwrap_or(origin + ((value - origin) / 4.).round() * 4.)
    };
    let point = pos2(
        snap(clamped.x, xs, bounds.left()),
        snap(clamped.y, ys, bounds.top()),
    );
    Rect::from_min_size(
        bounds.min + clamp_position(point - bounds.min, size, bounds.size()),
        size,
    )
}

fn arrange_drag(origin: &[Placement], key: &str, desired: Pos2, bounds: Rect) -> Vec<Placement> {
    let mut result = origin.to_vec();
    let moving = result.iter().position(|item| item.key == key).unwrap();
    let obstacles: Vec<_> = origin
        .iter()
        .filter(|item| item.key != key)
        .map(|item| item.rect)
        .collect();
    let target = snap_rect(result[moving].rect.size(), desired, bounds, &obstacles);
    for (index, other) in origin.iter().enumerate() {
        let current = origin[moving].rect;
        if index == moving
            || !overlaps(target, other.rect)
            || (current.width() - other.rect.width()).abs() > 0.1
            || (current.left() - other.rect.left()).abs() > 0.1
            || (target.left() - other.rect.left()).abs() > SNAP
            || target.center().distance_sq(other.rect.center())
                >= target.center().distance_sq(current.center())
        {
            continue;
        }
        let top = current.top().min(other.rect.top());
        let bottom = current.bottom().max(other.rect.bottom());
        let mut swapped = origin.to_vec();
        let (moving_y, other_y) = if current.top() < other.rect.top() {
            (bottom - current.height(), top)
        } else {
            (top, bottom - other.rect.height())
        };
        swapped[moving].rect = Rect::from_min_size(pos2(current.left(), moving_y), current.size());
        swapped[index].rect =
            Rect::from_min_size(pos2(other.rect.left(), other_y), other.rect.size());
        if swapped.iter().enumerate().all(|(i, item)| {
            bounds.contains_rect(item.rect)
                && swapped[i + 1..]
                    .iter()
                    .all(|other| !overlaps(item.rect, other.rect))
        }) {
            return swapped;
        }
    }
    let displaced: Vec<_> = origin
        .iter()
        .enumerate()
        .filter(|(i, item)| *i != moving && overlaps(target, item.rect))
        .map(|(i, _)| i)
        .collect();
    let mut occupied: Vec<_> = origin
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != moving && !displaced.contains(i))
        .map(|(_, item)| item.rect)
        .collect();
    occupied.push(target);
    result[moving].rect = target;
    for index in displaced {
        if let Some(rect) = nearest_free(
            origin[index].rect.size(),
            origin[index].rect.min,
            bounds,
            &occupied,
        ) {
            result[index].rect = rect;
            occupied.push(rect);
        } else {
            // If a large card cannot yield, keep the other cards and use the nearest vacant slot.
            result = origin.to_vec();
            if let Some(rect) =
                nearest_free(result[moving].rect.size(), target.min, bounds, &obstacles)
            {
                result[moving].rect = rect;
            }
            break;
        }
    }
    result
}

fn repair_layout(mut items: Vec<Placement>, bounds: Rect) -> Vec<Placement> {
    items.sort_by(|a, b| b.rect.area().total_cmp(&a.rect.area()));
    let mut occupied = Vec::new();
    for item in &mut items {
        let Some(rect) = nearest_free(item.rect.size(), item.rect.min, bounds, &occupied) else {
            for item in &mut items {
                item.rect = default_rect(item.key).translate(bounds.min.to_vec2());
            }
            return items;
        };
        item.rect = rect;
        occupied.push(rect);
    }
    items
}

struct Drag {
    key: &'static str,
    grab: Vec2,
    origin: Vec<Placement>,
    preview: Vec<Placement>,
}

#[derive(Clone, Copy)]
enum MenuTarget {
    Hide(&'static str),
    Add,
}

#[derive(Default)]
pub(super) struct Canvas {
    drag: Option<Drag>,
    menu: Option<(MenuTarget, Pos2)>,
}

impl Canvas {
    pub fn animated(&self, ui: &Ui, mut item: Placement, content: Rect) -> Placement {
        let local = item.rect.min - content.min;
        let duration = if self.dragging(item.key) { 0. } else { 0.14 };
        let x = ui
            .ctx()
            .animate_value_with_time(ui.id().with((item.key, "x")), local.x, duration);
        let y = ui
            .ctx()
            .animate_value_with_time(ui.id().with((item.key, "y")), local.y, duration);
        item.rect = Rect::from_min_size(content.min + vec2(x, y), item.rect.size());
        item
    }

    pub fn cancel(&mut self, ctx: &egui::Context) {
        self.drag = None;
        if self.menu.take().is_some() {
            ctx.memory_mut(|m| m.close_popup());
        }
    }

    pub fn active(&self) -> bool {
        self.drag.is_some() || self.menu.is_some()
    }

    pub fn dragging(&self, key: &str) -> bool {
        self.drag.as_ref().is_some_and(|drag| drag.key == key)
    }

    pub fn placements(&self, content: Rect, config: &ControlSettings) -> Vec<Placement> {
        let mut items: Vec<_> = CONTROL_COMPONENTS
            .iter()
            .filter(|(key, _)| config.enabled(key))
            .map(|&(key, _)| {
                let default = default_rect(key);
                let saved = config
                    .positions
                    .get(key)
                    .copied()
                    .filter(|xy| xy.iter().all(|v| v.is_finite()))
                    .map(|[x, y]| vec2(x, y))
                    .unwrap_or(default.min.to_vec2());
                let position = self
                    .drag
                    .as_ref()
                    .and_then(|drag| drag.preview.iter().find(|item| item.key == key))
                    .map_or(saved, |item| item.rect.min - content.min);
                Placement {
                    key,
                    rect: Rect::from_min_size(
                        content.min + clamp_position(position, default.size(), content.size()),
                        default.size(),
                    ),
                }
            })
            .collect();
        items.sort_by_key(|item| {
            (
                self.dragging(item.key),
                config
                    .order
                    .iter()
                    .position(|key| key == item.key)
                    .map_or(0, |i| i + 1),
            )
        });
        items
    }

    pub fn update(&mut self, ui: &Ui, content: Rect, config: &mut ControlSettings) -> bool {
        if !ui.is_enabled() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.drag = None;
            return false;
        }
        let mut items = self.placements(content, config);
        let mut changed = false;
        if self.drag.is_none()
            && items.iter().enumerate().any(|(i, item)| {
                items[i + 1..]
                    .iter()
                    .any(|other| overlaps(item.rect, other.rect))
            })
        {
            items = repair_layout(items, content);
            for item in &items {
                let position = item.rect.min - content.min;
                config
                    .positions
                    .insert(item.key.into(), [position.x, position.y]);
            }
            changed = true;
        }
        let popup = ui.id().with("component-menu");
        let pointer = ui.input(|i| i.pointer.clone());
        if let Some(point) = pointer.interact_pos() {
            let hit = items
                .iter()
                .rev()
                .find(|item| ui.rect_contains_pointer(item.rect));
            if self.drag.is_none() && !ui.memory(|m| m.any_popup_open()) {
                if let Some(item) = hit {
                    if pointer.button_pressed(PointerButton::Middle) {
                        self.drag = Some(Drag {
                            key: item.key,
                            grab: point - item.rect.min,
                            origin: items.clone(),
                            preview: items.clone(),
                        });
                    }
                }
            }
            if pointer.button_pressed(PointerButton::Secondary)
                && self.drag.is_none()
                && ui.rect_contains_pointer(content)
            {
                let target = hit.map_or(MenuTarget::Add, |item| MenuTarget::Hide(item.key));
                self.menu = Some((target, point));
                ui.memory_mut(|m| m.open_popup(popup));
            }
            if let Some(drag) = &mut self.drag {
                drag.preview = arrange_drag(&drag.origin, drag.key, point - drag.grab, content);
            }
        }
        if self.drag.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            ui.ctx().request_repaint();
            if !pointer.button_down(PointerButton::Middle) {
                let drag = self.drag.take().unwrap();
                for item in drag.preview {
                    let position = item.rect.min - content.min;
                    config
                        .positions
                        .insert(item.key.into(), [position.x, position.y]);
                }
                config.order.retain(|key| key != drag.key);
                config.order.push(drag.key.into());
                return true;
            }
        }
        changed
    }

    pub fn menu(
        &mut self,
        ui: &mut Ui,
        config: &mut ControlSettings,
        p: crate::theme::Palette,
        content: Rect,
    ) -> bool {
        let Some((target, point)) = self.menu else {
            return false;
        };
        let popup = ui.id().with("component-menu");
        let anchor = ui.interact(
            Rect::from_min_size(
                pos2(
                    point
                        .x
                        .min(content.right() - super::menu::WIDTH - 18.)
                        .max(content.left()),
                    point.y,
                ),
                vec2(super::menu::WIDTH + 16., 0.),
            ),
            ui.id().with("component-menu-anchor"),
            Sense::hover(),
        );
        let mut changed = false;
        let height = if matches!(target, MenuTarget::Add) {
            (CONTROL_COMPONENTS
                .iter()
                .filter(|(key, _)| !config.enabled(key))
                .count()
                .max(1) as f32
                * 36.)
                .min(216.)
                + 64.
        } else {
            96.
        };
        let above = point.y - content.top();
        let below = content.bottom() - point.y;
        let direction = if below < height && above > below {
            egui::AboveOrBelow::Above
        } else {
            egui::AboveOrBelow::Below
        };
        let list_height = (if direction == egui::AboveOrBelow::Above {
            above
        } else {
            below
        } - 64.)
            .clamp(32., 216.);
        egui::popup_above_or_below_widget(
            ui,
            popup,
            &anchor,
            direction,
            egui::PopupCloseBehavior::CloseOnClickOutside,
            |ui| {
                super::menu::animate(ui);
                ui.set_width(super::menu::WIDTH);
                let title = match target {
                    MenuTarget::Hide(key) => {
                        CONTROL_COMPONENTS
                            .iter()
                            .find(|(id, _)| *id == key)
                            .unwrap()
                            .1
                    }
                    MenuTarget::Add => "添加组件",
                };
                ui.label(
                    egui::RichText::new(title)
                        .size(11.)
                        .color(super::menu::colors(p).secondary),
                );
                ui.separator();
                match target {
                    MenuTarget::Hide(key) => {
                        if super::menu::item(ui, "hide", "隐藏组件", false, p) {
                            if config.enabled(key) {
                                config.hidden.push(key.into());
                            }
                            changed = true;
                        }
                    }
                    MenuTarget::Add => {
                        let occupied: Vec<_> = self
                            .placements(content, config)
                            .iter()
                            .map(|item| item.rect)
                            .collect();
                        let hidden: Vec<_> = CONTROL_COMPONENTS
                            .iter()
                            .filter(|(key, _)| !config.enabled(key))
                            .collect();
                        if hidden.is_empty() {
                            ui.label(
                                egui::RichText::new("全部组件已添加")
                                    .size(12.)
                                    .color(super::menu::colors(p).secondary),
                            );
                        }
                        egui::ScrollArea::vertical()
                            .max_height(list_height)
                            .show(ui, |ui| {
                                for &&(key, name) in &hidden {
                                    let slot = nearest_free(
                                        default_rect(key).size(),
                                        point,
                                        content,
                                        &occupied,
                                    );
                                    let title = if slot.is_some() {
                                        name.to_owned()
                                    } else {
                                        format!("{name}（空间不足）")
                                    };
                                    let selected = ui
                                        .add_enabled_ui(slot.is_some(), |ui| {
                                            super::menu::item(ui, key, &title, false, p)
                                        })
                                        .inner;
                                    if selected {
                                        let position = slot.unwrap().min - content.min;
                                        config.hidden.retain(|hidden| hidden != key);
                                        config
                                            .positions
                                            .insert(key.into(), [position.x, position.y]);
                                        changed = true;
                                    }
                                }
                            });
                    }
                }
                if changed {
                    ui.memory_mut(|m| m.close_popup());
                }
            },
        );
        if !ui.memory(|m| m.is_popup_open(popup)) {
            self.menu = None;
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canvas() -> Rect {
        Rect::from_min_size(pos2(12., 54.), vec2(616., 390.))
    }

    #[test]
    fn default_slots_are_independent_and_inside_canvas() {
        let config = ControlSettings {
            hidden: Vec::new(),
            ..Default::default()
        };
        let items = Canvas::default().placements(canvas(), &config);
        assert_eq!(items.len(), CONTROL_COMPONENTS.len());
        for (i, item) in items.iter().enumerate() {
            assert!(canvas().contains_rect(item.rect), "{}", item.key);
            for other in &items[i + 1..] {
                assert!(!item.rect.intersects(other.rect));
            }
        }
    }

    #[test]
    fn hiding_and_restoring_widgets_preserves_every_position_and_page_size() {
        let mut config = ControlSettings::default();
        config.positions.insert("wifi".into(), [344., 270.]);
        let original = Canvas::default().placements(canvas(), &config);
        let height = config.height();
        config
            .hidden
            .extend(["clash".into(), "mixer".into(), "wifi".into()]);
        let restored: ControlSettings =
            serde_json::from_str(&serde_json::to_string(&config).unwrap()).unwrap();
        for item in Canvas::default().placements(canvas(), &restored) {
            assert_eq!(
                item.rect,
                original
                    .iter()
                    .find(|old| old.key == item.key)
                    .unwrap()
                    .rect
            );
        }
        assert_eq!(config.height(), height);
        config.hidden.retain(|key| key != "wifi");
        let wifi = Canvas::default()
            .placements(canvas(), &config)
            .into_iter()
            .find(|item| item.key == "wifi")
            .unwrap();
        assert_eq!(wifi.rect.min, canvas().min + vec2(344., 270.));
    }

    #[test]
    fn dragging_onto_a_small_widget_swaps_it_into_the_vacated_slot() {
        let config = ControlSettings::default();
        let origin = Canvas::default().placements(canvas(), &config);
        let layout = arrange_drag(&origin, "wifi", canvas().min + vec2(481., 3.), canvas());
        let wifi = layout.iter().find(|item| item.key == "wifi").unwrap();
        let bluetooth = layout.iter().find(|item| item.key == "bluetooth").unwrap();
        assert_eq!(wifi.rect.min, canvas().min + vec2(484., 0.));
        assert_eq!(bluetooth.rect.min, canvas().min + vec2(344., 0.));
        assert!(config.positions.is_empty());
        for item in &origin {
            if !matches!(item.key, "wifi" | "bluetooth") {
                assert_eq!(
                    item.rect,
                    layout
                        .iter()
                        .find(|other| other.key == item.key)
                        .unwrap()
                        .rect
                );
            }
        }
    }

    #[test]
    fn different_height_cards_can_swap_without_overlap_or_resizing() {
        let origin = Canvas::default().placements(canvas(), &ControlSettings::default());
        let layout = arrange_drag(&origin, "clash", canvas().min + vec2(0., 230.), canvas());
        assert_valid_layout(&layout);
        let clash = layout.iter().find(|item| item.key == "clash").unwrap();
        let mixer = layout.iter().find(|item| item.key == "mixer").unwrap();
        assert_eq!(mixer.rect.min, canvas().min + vec2(0., 90.));
        assert_eq!(clash.rect.min, canvas().min + vec2(0., 304.));
        assert_eq!(mixer.rect.size(), default_rect("mixer").size());
        assert_eq!(clash.rect.size(), default_rect("clash").size());
    }

    #[test]
    fn every_drag_target_stays_in_bounds_and_has_no_overlapping_components() {
        let origin = Canvas::default().placements(canvas(), &ControlSettings::default());
        for item in &origin {
            for x in [-100., 0., 180., 344., 484., 800.] {
                for y in [-100., 0., 96., 188., 300., 600.] {
                    let layout =
                        arrange_drag(&origin, item.key, canvas().min + vec2(x, y), canvas());
                    assert_valid_layout(&layout);
                }
            }
        }
    }

    fn assert_valid_layout(items: &[Placement]) {
        for (i, item) in items.iter().enumerate() {
            assert!(canvas().contains_rect(item.rect), "{}", item.key);
            for other in &items[i + 1..] {
                assert!(
                    !overlaps(item.rect, other.rect),
                    "{} overlaps {}",
                    item.key,
                    other.key
                );
            }
        }
    }

    #[test]
    fn old_overlapping_positions_are_repaired_without_losing_any_widget() {
        let mut config = ControlSettings::default();
        config.positions.insert("wifi".into(), [10., 10.]);
        config.positions.insert("mixer".into(), [20., 20.]);
        let origin = Canvas::default().placements(canvas(), &config);
        let repaired = repair_layout(origin, canvas());
        assert_eq!(repaired.len(), CONTROL_COMPONENTS.len() - 1);
        assert_valid_layout(&repaired);
    }

    fn frame(
        ctx: &egui::Context,
        view: &mut Canvas,
        config: &mut ControlSettings,
        events: Vec<egui::Event>,
    ) -> bool {
        let mut changed = false;
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800., 600.))),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.set_clip_rect(canvas());
                    changed |= view.update(ui, canvas(), config);
                    changed |= view.menu(ui, config, crate::theme::Palette::new("dark"), canvas());
                    if view.menu.is_some() {
                        let rect = ui
                            .memory(|m| m.area_rect(ui.id().with("component-menu")))
                            .unwrap();
                        assert!(rect.width() >= super::super::menu::WIDTH);
                        if matches!(view.menu, Some((MenuTarget::Hide(_), _))) {
                            assert!(
                                rect.height() < 160.,
                                "menu title/actions must not wrap vertically"
                            );
                        }
                    }
                });
            },
        );
        changed
    }

    fn button(pos: Pos2, button: PointerButton, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: Default::default(),
        }
    }

    fn escape() -> egui::Event {
        egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }
    }

    #[test]
    fn middle_drag_saves_only_on_release_and_escape_cancels() {
        let ctx = egui::Context::default();
        let mut view = Canvas::default();
        let mut config = ControlSettings::default();
        frame(&ctx, &mut view, &mut config, Vec::new());
        let start = canvas().min + vec2(354., 10.);
        assert!(!frame(
            &ctx,
            &mut view,
            &mut config,
            vec![
                egui::Event::PointerMoved(start),
                button(start, PointerButton::Middle, true)
            ]
        ));
        assert!(view.dragging("wifi"));
        let end = start + vec2(0., 270.);
        assert!(!frame(
            &ctx,
            &mut view,
            &mut config,
            vec![egui::Event::PointerMoved(end)]
        ));
        assert!(config.positions.is_empty());
        assert!(frame(
            &ctx,
            &mut view,
            &mut config,
            vec![button(end, PointerButton::Middle, false)]
        ));
        assert_eq!(config.positions["wifi"], [344., 272.]);
        assert!(!view.active());

        frame(
            &ctx,
            &mut view,
            &mut config,
            vec![button(end, PointerButton::Middle, true)],
        );
        assert!(view.dragging("wifi"));
        frame(
            &ctx,
            &mut view,
            &mut config,
            vec![egui::Event::PointerMoved(start)],
        );
        assert!(!frame(&ctx, &mut view, &mut config, vec![escape()]));
        assert!(!view.active());
        assert_eq!(config.positions["wifi"], [344., 272.]);
    }

    #[test]
    fn right_click_menu_stays_open_after_release_and_escape_dismisses_it() {
        let ctx = egui::Context::default();
        let mut view = Canvas::default();
        let mut config = ControlSettings::default();
        frame(&ctx, &mut view, &mut config, Vec::new());
        let point = canvas().min + vec2(354., 10.);
        frame(
            &ctx,
            &mut view,
            &mut config,
            vec![
                egui::Event::PointerMoved(point),
                button(point, PointerButton::Secondary, true),
            ],
        );
        assert!(view.active());
        frame(
            &ctx,
            &mut view,
            &mut config,
            vec![button(point, PointerButton::Secondary, false)],
        );
        assert!(view.active());
        frame(&ctx, &mut view, &mut config, vec![escape()]);
        assert!(!view.active());
        assert!(config.enabled("wifi"));
    }

    #[test]
    fn right_clicking_blank_canvas_opens_add_menu_without_changing_saved_positions() {
        let ctx = egui::Context::default();
        let mut view = Canvas::default();
        let mut config = ControlSettings::default();
        frame(&ctx, &mut view, &mut config, Vec::new());
        let point = canvas().min + vec2(600., 360.);
        frame(
            &ctx,
            &mut view,
            &mut config,
            vec![
                egui::Event::PointerMoved(point),
                button(point, PointerButton::Secondary, true),
            ],
        );
        assert!(matches!(view.menu, Some((MenuTarget::Add, _))));
        frame(
            &ctx,
            &mut view,
            &mut config,
            vec![button(point, PointerButton::Secondary, false)],
        );
        assert!(view.active());
        assert!(!config.enabled("screenshot"));
        assert!(config.positions.is_empty());
        frame(&ctx, &mut view, &mut config, vec![escape()]);
        assert!(!view.active());
    }
}
