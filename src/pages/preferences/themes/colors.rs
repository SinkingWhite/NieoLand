use crate::theme::model::Color;
use egui::{ecolor::Hsva, pos2, vec2, Color32, Id, RichText, Sense, Stroke, Ui};

#[derive(Clone)]
struct Input {
    text: String,
    color: Color,
    hsv: Hsva,
}

fn hex(color: Color) -> String {
    let [r, g, b, a] = color.0;
    format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
}

fn parse(text: &str) -> Option<Color> {
    let text = text.trim();
    let text = text.strip_prefix('#').unwrap_or(text);
    if !matches!(text.len(), 6 | 8) || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut channels = [255; 4];
    for (i, pair) in text.as_bytes().chunks_exact(2).enumerate() {
        channels[i] = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(Color(channels))
}

/// A single expanded picker per editor. Inputs remain outside popups so they
/// fit narrow islands and keep their keyboard focus while the draft repaints.
#[derive(Default)]
pub(super) struct Picker {
    active: Option<Id>,
}

impl Picker {
    pub fn row(
        &mut self,
        ui: &mut Ui,
        key: &str,
        label: &str,
        color: &mut Color,
        overridden: Option<bool>,
    ) -> (bool, bool) {
        ui.push_id(key, |ui| {
            let id = ui.id().with("input");
            let before = *color;
            let mut reset = false;
            let mut input = ui
                .data_mut(|data| data.get_temp::<Input>(id))
                .unwrap_or_else(|| Input {
                    text: hex(*color),
                    color: *color,
                    hsv: Hsva::from_srgba_unmultiplied(color.0),
                });
            if input.color != *color {
                input = Input {
                    text: hex(*color),
                    color: *color,
                    hsv: Hsva::from_srgba_unmultiplied(color.0),
                };
            }
            let label_id = ui
                .horizontal(|ui| {
                    let response = ui.label(RichText::new(label).size(12.0));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if let Some(overridden) = overridden {
                            reset = ui
                                .add_enabled(overridden, egui::Button::new("跟随主题").small())
                                .clicked();
                        }
                    });
                    response.id
                })
                .inner;
            ui.horizontal(|ui| {
                let (rect, response) = ui.allocate_exact_size(vec2(46.0, 30.0), Sense::click());
                egui::widgets::color_picker::show_color_at(
                    ui.painter(),
                    color.egui(),
                    rect.shrink(2.0),
                );
                let selected = self.active == Some(id);
                let border = if selected || response.has_focus() {
                    ui.visuals().selection.bg_fill
                } else {
                    ui.visuals().widgets.inactive.bg_stroke.color
                };
                ui.painter().rect_stroke(
                    rect,
                    5.0,
                    Stroke::new(1.5, border),
                    egui::StrokeKind::Inside,
                );
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Button,
                        true,
                        format!("编辑{label}"),
                    )
                });
                if response.clicked() {
                    self.active = if selected { None } else { Some(id) };
                }
                response.on_hover_text("展开色板；也可输入 HEX 色值");
                let field = ui
                    .add(
                        egui::TextEdit::singleline(&mut input.text)
                            .id(id.with("hex"))
                            .font(egui::TextStyle::Monospace)
                            .char_limit(9)
                            .desired_width(100.0)
                            .hint_text("#RRGGBBAA"),
                    )
                    .labelled_by(label_id)
                    .on_hover_text("HEX 颜色，支持 6 位 RGB 或 8 位 RGBA");
                if field.changed() {
                    if let Some(value) = parse(&input.text) {
                        *color = value;
                        input.hsv = Hsva::from_srgba_unmultiplied(value.0);
                    }
                }
                if field.lost_focus() && parse(&input.text).is_some() {
                    input.text = hex(*color);
                }
                ui.label(
                    RichText::new(format!("{:.0}%", f32::from(color.0[3]) / 2.55))
                        .weak()
                        .size(11.0),
                )
                .on_hover_text("颜色不透明度");
            });
            if parse(&input.text).is_none() {
                ui.label(
                    RichText::new("请输入 6 或 8 位十六进制色值，当前颜色已保留。").size(11.0),
                );
            }
            if self.active == Some(id) {
                egui::Frame::new()
                    .fill(ui.visuals().extreme_bg_color)
                    .corner_radius(9)
                    .inner_margin(12)
                    .show(ui, |ui| {
                        let previous = input.hsv;
                        saturation(ui, &mut input.hsv);
                        hue(ui, &mut input.hsv);
                        ui.horizontal_wrapped(|ui| {
                            for (label, value, max) in [
                                ("色相", &mut input.hsv.h, 360.0),
                                ("饱和", &mut input.hsv.s, 100.0),
                                ("明度", &mut input.hsv.v, 100.0),
                            ] {
                                let mut number = *value * max;
                                ui.label(RichText::new(label).size(11.0));
                                if ui
                                    .add(
                                        egui::DragValue::new(&mut number)
                                            .range(0.0..=max)
                                            .speed(1.0),
                                    )
                                    .changed()
                                {
                                    *value = number / max;
                                }
                            }
                        });
                        ui.add(
                            egui::Slider::new(&mut input.hsv.a, 0.0..=1.0)
                                .text("不透明度")
                                .custom_formatter(|value, _| format!("{:.0}%", value * 100.0)),
                        );
                        if input.hsv != previous {
                            *color = Color(input.hsv.to_srgba_unmultiplied());
                            input.text = hex(*color);
                        }
                        ui.horizontal_wrapped(|ui| {
                            let mut rgb_changed = false;
                            for (label, channel) in
                                ["R", "G", "B"].into_iter().zip(&mut color.0[..3])
                            {
                                ui.label(label);
                                rgb_changed |= ui
                                    .add(egui::DragValue::new(channel).range(0..=255).speed(1.0))
                                    .changed();
                            }
                            if rgb_changed {
                                input.text = hex(*color);
                                input.hsv = Hsva::from_srgba_unmultiplied(color.0);
                            }
                        });
                    });
            }
            input.color = *color;
            if reset {
                ui.data_mut(|data| data.remove::<Input>(id));
            } else {
                ui.data_mut(|data| data.insert_temp(id, input));
            }
            ui.add_space(4.0);
            (*color != before, reset)
        })
        .inner
    }
}

fn saturation(ui: &mut Ui, hsv: &mut Hsva) {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 128.0), Sense::click_and_drag());
    if let Some(pointer) = response.interact_pointer_pos() {
        response.request_focus();
        hsv.s = ((pointer.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
        hsv.v = (1.0 - (pointer.y - rect.top()) / rect.height()).clamp(0.0, 1.0);
    }
    if response.has_focus() {
        ui.input(|input| {
            hsv.s = (hsv.s + keyboard_step(input, egui::Key::ArrowRight, egui::Key::ArrowLeft))
                .clamp(0.0, 1.0);
            hsv.v = (hsv.v + keyboard_step(input, egui::Key::ArrowUp, egui::Key::ArrowDown))
                .clamp(0.0, 1.0);
        });
    }
    let mut mesh = egui::Mesh::default();
    const N: u32 = 16;
    for y in 0..=N {
        for x in 0..=N {
            let s = x as f32 / N as f32;
            let v = 1.0 - y as f32 / N as f32;
            mesh.colored_vertex(
                pos2(
                    rect.left() + s * rect.width(),
                    rect.top() + (1.0 - v) * rect.height(),
                ),
                Color32::from(Hsva {
                    h: hsv.h,
                    s,
                    v,
                    a: 1.0,
                }),
            );
            if x < N && y < N {
                let i = y * (N + 1) + x;
                mesh.add_triangle(i, i + 1, i + N + 1);
                mesh.add_triangle(i + 1, i + N + 2, i + N + 1);
            }
        }
    }
    ui.painter().add(egui::Shape::mesh(mesh));
    let center = pos2(
        rect.left() + hsv.s * rect.width(),
        rect.bottom() - hsv.v * rect.height(),
    );
    ui.painter()
        .circle_stroke(center, 6.0, Stroke::new(3.0, Color32::BLACK));
    ui.painter()
        .circle_stroke(center, 6.0, Stroke::new(1.5, Color32::WHITE));
    let stroke = if response.has_focus() {
        Stroke::new(2.0, ui.visuals().selection.bg_fill)
    } else {
        ui.visuals().widgets.inactive.bg_stroke
    };
    ui.painter()
        .rect_stroke(rect, 0.0, stroke, egui::StrokeKind::Inside);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Slider, true, "饱和度与明度，方向键微调")
    });
}

fn hue(ui: &mut Ui, hsv: &mut Hsva) {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::click_and_drag());
    if let Some(pointer) = response.interact_pointer_pos() {
        response.request_focus();
        hsv.h = ((pointer.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
    }
    if response.has_focus() {
        hsv.h = (hsv.h
            + ui.input(|input| keyboard_step(input, egui::Key::ArrowRight, egui::Key::ArrowLeft)))
        .clamp(0.0, 1.0);
    }
    let mut mesh = egui::Mesh::default();
    const N: u32 = 36;
    for i in 0..=N {
        let h = i as f32 / N as f32;
        let color = Color32::from(Hsva {
            h,
            s: 1.0,
            v: 1.0,
            a: 1.0,
        });
        let x = rect.left() + rect.width() * h;
        mesh.colored_vertex(pos2(x, rect.top()), color);
        mesh.colored_vertex(pos2(x, rect.bottom()), color);
        if i < N {
            let j = i * 2;
            mesh.add_triangle(j, j + 1, j + 2);
            mesh.add_triangle(j + 1, j + 3, j + 2);
        }
    }
    ui.painter().add(egui::Shape::mesh(mesh));
    let marker = egui::Rect::from_center_size(
        pos2(rect.left() + rect.width() * hsv.h, rect.center().y),
        vec2(5.0, 22.0),
    );
    ui.painter().rect_stroke(
        marker,
        2.0,
        Stroke::new(3.0, Color32::BLACK),
        egui::StrokeKind::Middle,
    );
    ui.painter().rect_stroke(
        marker,
        2.0,
        Stroke::new(1.5, Color32::WHITE),
        egui::StrokeKind::Middle,
    );
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(2.0),
            0.0,
            Stroke::new(1.0, ui.visuals().selection.bg_fill),
            egui::StrokeKind::Outside,
        );
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Slider, true, "色相，左右方向键微调")
    });
}

fn keyboard_step(input: &egui::InputState, increase: egui::Key, decrease: egui::Key) -> f32 {
    let direction = i32::from(input.key_pressed(increase)) - i32::from(input.key_pressed(decrease));
    direction as f32 * if input.modifiers.shift { 0.1 } else { 0.01 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_keeps_alpha_and_incomplete_input_never_replaces_color() {
        assert_eq!(parse("#12aB34"), Some(Color([18, 171, 52, 255])));
        assert_eq!(parse("12AB3480"), Some(Color([18, 171, 52, 128])));
        assert_eq!(parse(&hex(Color([0, 1, 2, 3]))), Some(Color([0, 1, 2, 3])));
        for invalid in ["", "#12", "#GG0000", "#123456789", "##123456"] {
            assert!(parse(invalid).is_none());
        }
    }

    #[test]
    fn expanded_picker_fits_narrow_content_without_changing_color() {
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx);
        let mut picker = Picker::default();
        let original = Color([20, 140, 200, 128]);
        let mut color = original;
        for pass in 0..2 {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(320.0, 700.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        super::super::super::style(ui, crate::theme::Palette::new("dark"));
                        let right = ui.max_rect().right();
                        if pass == 1 {
                            picker.active = Some(ui.id().with("color").with("input"));
                        }
                        assert_eq!(
                            picker.row(ui, "color", "主题色", &mut color, Some(true)),
                            (false, false)
                        );
                        assert!(ui.min_rect().right() <= right + 0.5);
                    });
                },
            );
        }
        assert_eq!(color, original);
    }
}
