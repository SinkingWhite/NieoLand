use crate::theme::Palette;
use egui::{RichText, Ui};
pub(super) fn show(ui: &mut Ui, p: Palette, code: &str, size: f32) {
    let mut button = egui::Button::new(
        RichText::new(code)
            .monospace()
            .size(size)
            .strong()
            .color(if p.custom { p.button_text } else { p.text }),
    )
    .corner_radius(8.0);
    if !p.custom {
        button = button
            .fill(p.accent.gamma_multiply(0.22))
            .stroke(egui::Stroke::new(1.0, p.accent.gamma_multiply(0.65)));
    }
    let response = ui.add(button);
    let id = response.id.with("code-copied");
    if response.clicked() {
        ui.ctx().copy_text(code.into());
        let now = ui.input(|i| i.time);
        ui.ctx().data_mut(|data| data.insert_temp(id, now));
    }
    let copied = ui
        .ctx()
        .data(|data| data.get_temp::<f64>(id))
        .is_some_and(|at| ui.input(|i| i.time) - at < 1.5);
    response.on_hover_text(if copied {
        "已复制验证码"
    } else {
        "点击复制验证码"
    });
}
pub(super) fn highlighted(text: &str, code: Option<&str>, p: Palette) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let normal = egui::TextFormat {
        font_id: egui::FontId::proportional(13.0),
        color: p.text,
        ..Default::default()
    };
    if let Some(code) = code.filter(|code| !code.is_empty()) {
        let emphasis = egui::TextFormat {
            font_id: egui::FontId::monospace(15.0),
            color: p.text,
            background: p.accent.gamma_multiply(0.25),
            ..Default::default()
        };
        let mut at = 0;
        for (index, _) in text.match_indices(code) {
            job.append(&text[at..index], 0.0, normal.clone());
            job.append(code, 0.0, emphasis.clone());
            at = index + code.len();
        }
        job.append(&text[at..], 0.0, normal);
    } else {
        job.append(text, 0.0, normal);
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clicking_code_copies_only_the_original_code() {
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx);
        let mut copied = false;
        for step in 0..5 {
            let pos = egui::pos2(45.0, 25.0);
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
            let frame = ctx.run(
                egui::RawInput {
                    events,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(320.0, 100.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        show(ui, Palette::new("dark"), "001234", 28.0);
                    });
                },
            );
            copied |= frame.platform_output.commands.iter().any(
                |command| matches!(command,egui::OutputCommand::CopyText(value) if value=="001234"),
            );
        }
        assert!(copied);
    }
}
