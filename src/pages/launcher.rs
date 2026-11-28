//! File drops and middle-button ordering for the Home launcher strip.
use crate::{
    native,
    settings::{Launcher, Settings},
    theme::{self, Palette},
};
use egui::{self, pos2, vec2, Align2, Color32, PointerButton, Pos2, Rect, Sense, Stroke, Ui};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct LauncherStrip {
    icons: HashMap<String, Option<egui::TextureHandle>>,
    dragging: Option<Drag>,
    drop_point: Option<Pos2>,
}

struct Drag {
    path: String,
    from: usize,
    target: usize,
}

impl LauncherStrip {
    pub fn dragging(&self) -> bool {
        self.dragging.is_some()
    }
    pub fn set_drop_point(&mut self, point: Pos2) {
        self.drop_point = Some(point);
    }

    pub fn show(&mut self, ui: &mut Ui, rect: Rect, palette: Palette, settings: &mut Settings) {
        const SLOT: f32 = 45.0;
        let visible = rect.intersect(ui.clip_rect());
        let hovered_files = ui.input(|input| !input.raw.hovered_files.is_empty());
        let drop_here = ui.is_enabled() && self.drop_point.is_some_and(|p| visible.contains(p));
        if hovered_files && drop_here {
            ui.painter().rect_filled(rect, 12, palette.hover);
            ui.painter().rect_stroke(
                rect.shrink(1.0),
                12,
                Stroke::new(1.0, palette.accent),
                egui::StrokeKind::Inside,
            );
        }
        let dropped = ui.input(|input| input.raw.dropped_files.clone());
        if drop_here && !dropped.is_empty() {
            let mut added = false;
            for file in dropped {
                let Some(path) = file.path.filter(|path| path.exists()) else {
                    continue;
                };
                let path_string = path.to_string_lossy().into_owned();
                if settings
                    .launcher
                    .iter()
                    .any(|item| item.path.eq_ignore_ascii_case(&path_string))
                {
                    continue;
                }
                let name = path
                    .file_stem()
                    .or_else(|| path.file_name())
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path_string.clone());
                settings.launcher.push(Launcher {
                    name,
                    path: path_string,
                });
                added = true;
            }
            if added {
                settings.save();
            }
        }
        let middle_down = ui.input(|input| input.pointer.button_down(PointerButton::Middle));
        let escape = ui.input(|input| input.key_pressed(egui::Key::Escape));
        if escape || !ui.is_enabled() {
            self.dragging = None;
        }
        let mut content_left = rect.left();
        let mut remove = None;
        ui.scope_builder(
            egui::UiBuilder::new()
                .id_salt("home-launcher")
                .max_rect(rect),
            |ui| {
                ui.set_clip_rect(visible);
                egui::ScrollArea::horizontal()
                    .id_salt("launcher-scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        content_left = ui.cursor().min.x;
                        if let Some(drag) = &mut self.dragging {
                            if let Some(point) = ui.input(|input| input.pointer.interact_pos()) {
                                drag.target = (((point.x - content_left) / SLOT).floor().max(0.0)
                                    as usize)
                                    .min(settings.launcher.len().saturating_sub(1));
                            }
                        }
                        ui.set_min_size(vec2(
                            (settings.launcher.len() as f32 * SLOT).max(rect.width()),
                            rect.height() - 4.0,
                        ));
                        for (index, item) in settings.launcher.iter().enumerate() {
                            let mut slot = index;
                            if let Some(drag) = &self.dragging {
                                if index == drag.from {
                                    slot = drag.target;
                                } else if drag.from < index && index <= drag.target {
                                    slot -= 1;
                                } else if drag.target <= index && index < drag.from {
                                    slot += 1;
                                }
                            }
                            let animated_slot = ui.ctx().animate_value_with_time(
                                ui.id().with(("launcher-position", &item.path)),
                                slot as f32,
                                0.16,
                            );
                            let center =
                                pos2(content_left + 22.0 + animated_slot * SLOT, rect.center().y);
                            let hit = Rect::from_center_size(center, vec2(42.0, 42.0));
                            let response =
                                ui.interact(hit, ui.id().with(&item.path), Sense::click_and_drag());
                            if response.drag_started_by(PointerButton::Middle) {
                                self.dragging = Some(Drag {
                                    path: item.path.clone(),
                                    from: index,
                                    target: index,
                                });
                            }
                            if response.hovered() && self.dragging.is_none() {
                                ui.painter().rect_filled(hit, 12, palette.hover);
                            }
                            let moving = self
                                .dragging
                                .as_ref()
                                .is_some_and(|drag| drag.path == item.path);
                            let tint =
                                Color32::WHITE.gamma_multiply(if moving { 0.0 } else { 1.0 });
                            let texture =
                                self.icons.entry(item.path.clone()).or_insert_with(|| {
                                    native::executable_icon(&item.path).map(|image| {
                                        ui.ctx().load_texture(
                                            format!("launcher:{}", item.path),
                                            image,
                                            egui::TextureOptions::LINEAR,
                                        )
                                    })
                                });
                            if let Some(texture) = texture {
                                ui.painter().image(
                                    texture.id(),
                                    Rect::from_center_size(center, vec2(28.0, 28.0)),
                                    Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                                    tint,
                                );
                            } else {
                                ui.painter().text(
                                    center,
                                    Align2::CENTER_CENTER,
                                    '\u{e8b7}',
                                    theme::icon_font(27.0),
                                    palette.secondary.gamma_multiply(if moving {
                                        0.0
                                    } else {
                                        1.0
                                    }),
                                );
                            }
                            if response.clicked_by(PointerButton::Primary)
                                && self.dragging.is_none()
                            {
                                native::open(&item.path);
                            }
                            if self.dragging.is_none() {
                                response.context_menu(|ui| {
                                    super::menu::animate(ui);
                                    super::menu::style(ui, palette);
                                    ui.set_width(super::menu::WIDTH);
                                    if super::menu::item(
                                        ui,
                                        "remove-launcher",
                                        "删除快捷启动",
                                        false,
                                        palette,
                                    ) {
                                        remove = Some(item.path.clone());
                                        ui.close_menu();
                                    }
                                });
                                response.on_hover_text(format!(
                                    "{}\n中键拖动排序 · 右键删除",
                                    item.name
                                ));
                            }
                        }
                    });
            },
        );
        if let Some(path) = remove {
            settings.launcher.retain(|item| item.path != path);
            self.icons.remove(&path);
            settings.save();
        }
        if settings.launcher.is_empty() {
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                "拖入文件或快捷方式，添加快捷启动",
                egui::FontId::proportional(12.0),
                palette.subtle,
            );
        }
        if let Some(drag) = &mut self.dragging {
            if let Some(point) = ui.input(|input| input.pointer.interact_pos()) {
                drag.target = (((point.x - content_left) / SLOT).floor().max(0.0) as usize)
                    .min(settings.launcher.len().saturating_sub(1));
                let marker = (content_left + drag.target as f32 * SLOT + 22.0)
                    .clamp(rect.left() + 2.0, rect.right() - 2.0);
                let painter = ui.painter().with_clip_rect(visible);
                painter.rect_filled(
                    Rect::from_center_size(pos2(marker, rect.center().y), vec2(38.0, 38.0)),
                    10,
                    palette.hover,
                );
                painter.line_segment(
                    [
                        pos2(marker, rect.bottom() - 5.0),
                        pos2(marker, rect.bottom() - 2.0),
                    ],
                    Stroke::new(3.0, palette.accent),
                );
                if let Some(Some(texture)) = self.icons.get(&drag.path) {
                    painter.image(
                        texture.id(),
                        Rect::from_center_size(point, vec2(32.0, 32.0)),
                        Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                } else {
                    painter.text(
                        point,
                        Align2::CENTER_CENTER,
                        '\u{e8b7}',
                        theme::icon_font(29.0),
                        palette.text,
                    );
                }
            }
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            ui.ctx().request_repaint();
            if !middle_down {
                let drag = self.dragging.take().unwrap();
                let inside = ui
                    .input(|input| input.pointer.interact_pos())
                    .is_some_and(|point| visible.contains(point));
                if inside
                    && drag.from != drag.target
                    && settings
                        .launcher
                        .get(drag.from)
                        .is_some_and(|item| item.path == drag.path)
                {
                    let item = settings.launcher.remove(drag.from);
                    settings.launcher.insert(drag.target, item);
                    settings.save();
                }
            }
        }
    }
}
