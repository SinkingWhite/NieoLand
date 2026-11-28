use super::*;

pub(super) fn show(ui: &mut Ui, p: Palette, texture: &mut Option<egui::TextureHandle>) {
    card(ui, p, "支持 NieoLand", |ui| {
        ui.add(
            egui::Label::new(
                RichText::new("请Iris喝杯咖啡？让我们把NieoLand做得更好！")
                    .size(13.)
                    .color(p.text),
            )
            .wrap(),
        );
        ui.add_space(6.);
        egui::CollapsingHeader::new("查看赞赏码")
            .id_salt("nieoland-support-code")
            .default_open(false)
            .show(ui, |ui| {
                let texture = texture.get_or_insert_with(|| {
                    let image =
                        image::load_from_memory(include_bytes!("../../../assets/iris-support.jpg"))
                            .expect("bundled Iris support code must be a valid image")
                            .to_rgba8();
                    ui.ctx().load_texture(
                        "iris-support-code",
                        egui::ColorImage::from_rgba_unmultiplied(
                            [image.width() as usize, image.height() as usize],
                            image.as_raw(),
                        ),
                        egui::TextureOptions::LINEAR,
                    )
                });
                let size = ui.available_width().min(420.);
                ui.add(
                    egui::Image::new(&*texture)
                        .fit_to_exact_size(vec2(size, size))
                        .alt_text("Iris 的微信赞赏码"),
                );
            });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn support_code_is_loaded_only_when_expanded_and_fits_narrow_panels() {
        for width in [260., 400.] {
            for theme in ["dark", "light"] {
                let ctx = egui::Context::default();
                crate::theme::install_fonts(&ctx);
                ctx.style_mut(|style| style.animation_time = 0.);
                let mut texture = None;
                for expanded in [false, true] {
                    ctx.memory_mut(|memory| memory.set_everything_is_visible(expanded));
                    for _ in 0..2 {
                        let _ = ctx.run(
                            egui::RawInput {
                                screen_rect: Some(egui::Rect::from_min_size(
                                    egui::Pos2::ZERO,
                                    vec2(width, 600.),
                                )),
                                ..Default::default()
                            },
                            |ctx| {
                                egui::CentralPanel::default().show(ctx, |ui| {
                                    let right = ui.max_rect().right();
                                    show(ui, Palette::new(theme), &mut texture);
                                    assert!(ui.min_rect().right() <= right + 0.5);
                                });
                            },
                        );
                    }
                    assert_eq!(texture.is_some(), expanded);
                }
            }
        }
    }
}
