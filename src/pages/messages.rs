use super::{glyph, paint_text};
use crate::{native, notices, theme::Palette};
use egui::{self, pos2, vec2, Align2, Color32, Rect, RichText, Sense, Ui};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Messages {
    mail_selected: bool,
    section_fade: super::transition::Swap,
    mail: super::mail::Panel,
    selected: usize,
    records: Vec<notices::Notice>,
    refreshed: Option<Instant>,
    status: String,
}

impl Messages {
    pub(super) fn mail_busy(&self) -> bool {
        self.mail.busy()
    }
    pub(super) fn poll_mail(&mut self, ctx: &egui::Context) {
        self.mail.poll(ctx);
    }

    pub(super) fn show(&mut self, ui: &mut Ui, p: Palette) {
        section_tabs(ui, p, &mut self.mail_selected);
        ui.add_space(10.0);
        let (alpha, moving) = self
            .section_fade
            .frame(u64::from(self.mail_selected), ui.input(|i| i.time));
        if moving {
            ui.ctx().request_repaint();
        }
        ui.scope(|ui| {
            ui.multiply_opacity(alpha);
            if moving {
                ui.disable();
            }
            if self.section_fade.visible == 1 {
                self.mail.show(ui, p);
            } else {
                self.show_notifications(ui, p);
            }
        });
    }
    fn show_notifications(&mut self, ui: &mut Ui, p: Palette) {
        const REFRESH: Duration = Duration::from_secs(1);
        if self.refreshed.is_none_or(|at| at.elapsed() >= REFRESH) {
            self.records = notices::read();
            self.refreshed = Some(Instant::now());
        }
        ui.ctx().request_repaint_after(REFRESH);
        let bounds = ui.available_rect_before_wrap();
        let sidebar = Rect::from_min_size(bounds.min, vec2(140.0, bounds.height()));
        let content = Rect::from_min_max(sidebar.right_top() + vec2(12.0, 0.0), bounds.max);
        ui.painter().rect_filled(sidebar, 16.0, p.card);
        ui.scope_builder(egui::UiBuilder::new().max_rect(sidebar.shrink(8.0)), |ui| {
            egui::ScrollArea::vertical()
                .id_salt("message-sources")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    for index in 0..=notices::GROUPS.len() {
                        let (name, icon, color) = source(index, p);
                        let count = self
                            .records
                            .iter()
                            .filter(|record| index == 0 || record.group + 1 == index)
                            .count();
                        let (rect, response) = ui
                            .allocate_exact_size(vec2(ui.available_width(), 53.0), Sense::click());
                        let active = self.selected == index;
                        let t = ui.ctx().animate_bool_with_time(
                            response.id.with("selected"),
                            active,
                            0.16,
                        );
                        if t > 0.0 {
                            ui.painter()
                                .rect_filled(rect, 11.0, color.gamma_multiply(0.16 * t));
                        }
                        if response.hovered() {
                            ui.painter().rect_filled(rect, 11.0, p.hover);
                        }
                        if active {
                            ui.painter().rect_filled(
                                Rect::from_center_size(
                                    pos2(rect.left() + 1.5, rect.center().y),
                                    vec2(3.0, 17.0),
                                ),
                                2.0,
                                color,
                            );
                        }
                        let center = rect.min + vec2(22.0, 18.0);
                        ui.painter().circle_filled(center, 11.0, color);
                        glyph(ui, center, icon, 12.0, Color32::WHITE);
                        paint_text(
                            ui,
                            center + vec2(17.0, 0.0),
                            Align2::LEFT_CENTER,
                            name,
                            12.5,
                            p.text,
                        );
                        paint_text(
                            ui,
                            rect.min + vec2(13.0, 40.0),
                            Align2::LEFT_CENTER,
                            count,
                            16.0,
                            if count == 0 { p.secondary } else { p.text },
                        );
                        paint_text(
                            ui,
                            rect.min + vec2(42.0, 41.0),
                            Align2::LEFT_CENTER,
                            "条记录",
                            10.5,
                            p.secondary,
                        );
                        if response.has_focus() {
                            ui.painter().rect_stroke(
                                rect,
                                11.0,
                                egui::Stroke::new(1.0, color),
                                egui::StrokeKind::Inside,
                            );
                        }
                        response.widget_info(|| {
                            egui::WidgetInfo::selected(
                                egui::WidgetType::SelectableLabel,
                                ui.is_enabled(),
                                active,
                                format!("{name}，{count} 条记录"),
                            )
                        });
                        if response
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            self.selected = index;
                            self.status.clear();
                        }
                    }
                });
        });

        let (name, _, _) = source(self.selected, p);
        let count = self
            .records
            .iter()
            .filter(|record| self.selected == 0 || record.group + 1 == self.selected)
            .count();
        let header = Rect::from_min_size(content.min, vec2(content.width(), 38.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(header), |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(if self.selected == 0 {
                        "全部消息"
                    } else {
                        name
                    })
                    .size(15.0)
                    .color(p.text),
                );
                ui.label(
                    RichText::new(format!("{count} 条"))
                        .size(11.0)
                        .color(p.secondary),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if action_button(ui, p, "全部已读", 78.0) {
                        notices::clear();
                        self.records.clear();
                        self.status.clear();
                    }
                    if self.selected > 0
                        && action_button(
                            ui,
                            p,
                            if self.selected == 3 {
                                "打开邮箱"
                            } else {
                                "打开应用"
                            },
                            76.0,
                        )
                    {
                        self.open_source();
                    }
                });
            });
        });
        let list = Rect::from_min_max(content.min + vec2(0.0, 44.0), content.max);
        ui.scope_builder(egui::UiBuilder::new().max_rect(list), |ui| {
            ui.set_clip_rect(ui.clip_rect().intersect(list));
            if !self.status.is_empty() {
                ui.label(RichText::new(&self.status).size(11.0).color(p.secondary));
            }
            let filtered: Vec<_> = self
                .records
                .iter()
                .filter(|record| self.selected == 0 || record.group + 1 == self.selected)
                .collect();
            if filtered.is_empty() {
                ui.painter()
                    .rect_filled(list, 16.0, p.card.gamma_multiply(0.6));
                let center = list.center() - vec2(0.0, 10.0);
                ui.painter()
                    .circle_filled(center - vec2(0.0, 27.0), 22.0, p.track);
                glyph(ui, center - vec2(0.0, 27.0), '\u{e8bd}', 19.0, p.secondary);
                paint_text(
                    ui,
                    center + vec2(0.0, 9.0),
                    Align2::CENTER_CENTER,
                    "暂无消息",
                    14.0,
                    p.text,
                );
                paint_text(
                    ui,
                    center + vec2(0.0, 33.0),
                    Align2::CENTER_CENTER,
                    "新的通知记录会显示在这里",
                    11.0,
                    p.secondary,
                );
            } else {
                egui::ScrollArea::vertical()
                    .id_salt(("message-content", self.selected))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 8.0;
                        for record in filtered {
                            let Some(&(name, _, icon, color)) = notices::GROUPS.get(record.group)
                            else {
                                continue;
                            };
                            let color = Color32::from_rgb(color[0], color[1], color[2]);
                            egui::Frame::NONE
                                .fill(p.card)
                                .corner_radius(14.0)
                                .inner_margin(14.0)
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        let (rect, _) = ui
                                            .allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                                        ui.painter().circle_filled(rect.center(), 11.0, color);
                                        glyph(ui, rect.center(), icon, 12.0, Color32::WHITE);
                                        ui.label(RichText::new(name).size(12.0).color(p.text));
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.label(
                                                    RichText::new(&record.time)
                                                        .size(11.0)
                                                        .color(p.secondary),
                                                );
                                            },
                                        );
                                    });
                                    ui.add_space(5.0);
                                    let title = if record.title.is_empty() {
                                        if record.group == 2 {
                                            "收到一条新邮件通知"
                                        } else {
                                            "收到一条新消息通知"
                                        }
                                    } else {
                                        &record.title
                                    };

                                    let body = if record.body.is_empty() {
                                        "此记录未提供正文，请打开应用查看"
                                    } else {
                                        &record.body
                                    };
                                    if let Some(code) = record.detected_code() {
                                        if ui.available_width() < 280.0 {
                                            ui.label(RichText::new(title).size(13.0).color(p.text));
                                            ui.label(
                                                RichText::new(body).size(12.0).color(p.secondary),
                                            );
                                            super::code_badge::show(ui, p, &code, 28.0);
                                        } else {
                                            ui.horizontal_top(|ui| {
                                                let width = (ui.available_width()
                                                    - code.len() as f32 * 18.0
                                                    - 38.0)
                                                    .max(70.0);
                                                ui.allocate_ui_with_layout(
                                                    vec2(width, 0.0),
                                                    egui::Layout::top_down(egui::Align::Min),
                                                    |ui| {
                                                        ui.label(
                                                            RichText::new(title)
                                                                .size(13.0)
                                                                .color(p.text),
                                                        );
                                                        ui.label(
                                                            RichText::new(body)
                                                                .size(12.0)
                                                                .color(p.secondary),
                                                        );
                                                    },
                                                );
                                                super::code_badge::show(ui, p, &code, 28.0);
                                            });
                                        }
                                    } else {
                                        ui.label(RichText::new(title).size(13.0).color(p.text));
                                        ui.label(RichText::new(body).size(12.0).color(p.secondary));
                                    }

                                    if record.mail.is_some() {
                                        let open = ui
                                            .add_enabled_ui(!self.mail.busy(), |ui| {
                                                action_button(ui, p, "查看邮件", 78.0)
                                            })
                                            .inner;
                                        if open {
                                            self.mail_selected = true;
                                            self.mail.open_notice(ui.ctx(), record);
                                            ui.ctx().request_repaint();
                                        }
                                    }
                                });
                        }
                    });
            }
        });
    }

    fn open_source(&mut self) {
        if self.selected == 3 {
            self.mail_selected = true;
            return;
        }
        let (name, exe, _, _) = notices::GROUPS[self.selected - 1];
        let name = name.to_lowercase();
        let app = exe.trim_end_matches(".exe");
        if let Some((hwnd, _)) = native::windows().into_iter().find(|(_, title)| {
            let title = title.to_lowercase();
            title.contains(&name) || title.contains(app)
        }) {
            native::wake_window(hwnd);
            self.status.clear();
        } else {
            self.status = "未找到应用窗口，请先打开对应应用".into();
        }
    }
}

fn section_tabs(ui: &mut Ui, p: Palette, mail_selected: &mut bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(168.0, 32.0), Sense::hover());
    ui.painter().rect_filled(rect, 16.0, p.card);
    let t =
        ui.ctx()
            .animate_bool_with_time(ui.id().with("message-tab-motion"), *mail_selected, 0.18);
    let pill = Rect::from_min_size(rect.min + vec2(84.0 * t, 0.0), vec2(84.0, 32.0)).shrink(3.0);
    ui.painter().rect_filled(pill, 13.0, p.fill);
    for (index, title) in ["通知", "邮箱"].iter().enumerate() {
        let area = Rect::from_min_size(rect.min + vec2(index as f32 * 84.0, 0.0), vec2(84.0, 32.0));
        let response = ui.interact(
            area,
            ui.id().with(("message-section", index)),
            Sense::click(),
        );
        let selected = *mail_selected == (index == 1);
        if response.hovered() && !selected {
            ui.painter().rect_filled(area.shrink(3.0), 13.0, p.hover);
        }
        if response.has_focus() {
            ui.painter().rect_stroke(
                area.shrink(2.0),
                14.0,
                egui::Stroke::new(1.0, p.accent),
                egui::StrokeKind::Inside,
            );
        }
        let weight = if index == 1 { t } else { 1.0 - t };
        let text = egui::Color32::from(
            egui::Rgba::from(p.text) * (1.0 - weight) + egui::Rgba::from(p.selected) * weight,
        );
        paint_text(ui, area.center(), Align2::CENTER_CENTER, title, 12.5, text);
        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::SelectableLabel,
                ui.is_enabled(),
                selected,
                *title,
            )
        });
        if response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            *mail_selected = index == 1;
        }
    }
}

fn source(index: usize, p: Palette) -> (&'static str, char, Color32) {
    if index == 0 {
        return ("全部", '\u{e8a9}', p.accent);
    }
    let (name, _, glyph, color) = notices::GROUPS[index - 1];
    (name, glyph, Color32::from_rgb(color[0], color[1], color[2]))
}

fn action_button(ui: &mut Ui, p: Palette, text: &str, width: f32) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(width, 28.0), Sense::click());
    ui.painter()
        .rect_filled(rect, 10.0, p.button_fill(&response));
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect,
            10.0,
            egui::Stroke::new(1.0, p.accent),
            egui::StrokeKind::Inside,
        );
    }
    paint_text(
        ui,
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        11.5,
        p.button_text,
    );
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), text));
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn large_message_codes_fit_narrow_and_wide_notification_cards() {
        for theme in ["dark", "light"] {
            for width in [420.0, 640.0] {
                let ctx = egui::Context::default();
                crate::theme::install_fonts(&ctx);
                let mut messages = Messages {
                    selected: 3,
                    records: vec![notices::Notice {
                        group: 2,
                        time: "12:34".into(),
                        title: "登录验证码测试邮件，包含较长的主题内容".into(),
                        body: "Sender <sender@example.com>".into(),
                        verification_code: Some("A1B2C3D4".into()),
                        mail: Some(Default::default()),
                        ..Default::default()
                    }],
                    ..Default::default()
                };
                for _ in 0..2 {
                    messages.refreshed = Some(Instant::now());
                    let _ = ctx.run(
                        egui::RawInput {
                            screen_rect: Some(Rect::from_min_size(
                                egui::Pos2::ZERO,
                                vec2(width, 400.0),
                            )),
                            ..Default::default()
                        },
                        |ctx| {
                            egui::CentralPanel::default().show(ctx, |ui| {
                                let bounds = ui.max_rect();
                                messages.show_notifications(ui, Palette::new(theme));
                                assert!(ui.min_rect().right() <= bounds.right() + 1.0);
                                assert!(ui.min_rect().bottom() <= bounds.bottom() + 1.0);
                            });
                        },
                    );
                }
            }
        }
    }
    #[test]
    fn message_tabs_have_padded_click_targets_and_visible_selection() {
        for theme in ["dark", "light"] {
            let ctx = egui::Context::default();
            crate::theme::install_fonts(&ctx);
            let mut selected = false;
            for step in 0..5 {
                let pos = pos2(155.0, 24.0);
                let events = if step == 2 || step == 3 {
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed: step == 2,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ]
                } else {
                    vec![]
                };
                let output = ctx.run(
                    egui::RawInput {
                        events,
                        screen_rect: Some(Rect::from_min_size(
                            egui::Pos2::ZERO,
                            vec2(320.0, 120.0),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            let before = ui.cursor().min;
                            section_tabs(ui, Palette::new(theme), &mut selected);
                            assert!(ui.cursor().min.y >= before.y + 32.0);
                            assert!(ui.min_rect().contains(before));
                        });
                    },
                );
                assert!(output.shapes.iter().any(|shape|matches!(&shape.shape,egui::Shape::Rect(rect) if rect.fill==Palette::new(theme).card && rect.rect.size()==vec2(168.0,32.0))),"tabs have a shared rounded container");
                assert!(output.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Rect(r) if r.fill==Palette::new(theme).fill)),"selected pill is painted");
            }
            assert!(selected, "clicking the padded edge switches to mailbox");
        }
    }
}
