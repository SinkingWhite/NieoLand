//! Official brand assets embedded at build time; no installed clients or runtime downloads are used.
use crate::{services::usage::platforms::Provider, theme::Palette};
use egui::{emath::GuiRounding, Color32, Context, Rect, TextureHandle, TextureOptions, Ui};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Brand {
    DeepSeek,
    Codex,
    Claude,
    Gemini,
    Cursor,
    Kimi,
    Glm,
    MiniMax,
}
impl From<Provider> for Brand {
    fn from(provider: Provider) -> Self {
        match provider {
            Provider::Claude => Self::Claude,
            Provider::Gemini => Self::Gemini,
            Provider::Cursor => Self::Cursor,
            Provider::Kimi => Self::Kimi,
            Provider::Glm => Self::Glm,
            Provider::MiniMax => Self::MiniMax,
        }
    }
}
impl Brand {
    fn name(self) -> &'static str {
        match self {
            Self::DeepSeek => "deepseek",
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::Gemini => "gemini",
            Self::Cursor => "cursor",
            Self::Kimi => "kimi",
            Self::Glm => "glm",
            Self::MiniMax => "minimax",
        }
    }
    fn bytes(self, dark: bool) -> &'static [u8] {
        match (self, dark) {
            (Self::DeepSeek, false) => {
                include_bytes!("../../assets/provider-icons/deepseek-light.svg")
            }
            (Self::DeepSeek, true) => {
                include_bytes!("../../assets/provider-icons/deepseek-dark.svg")
            }
            (Self::Codex, false) => include_bytes!("../../assets/provider-icons/codex-light.svg"),
            (Self::Codex, true) => include_bytes!("../../assets/provider-icons/codex-dark.svg"),
            (Self::Claude, _) => include_bytes!("../../assets/provider-icons/claude.svg"),
            (Self::Gemini, _) => include_bytes!("../../assets/provider-icons/gemini.svg"),
            (Self::Cursor, false) => include_bytes!("../../assets/provider-icons/cursor-light.svg"),
            (Self::Cursor, true) => include_bytes!("../../assets/provider-icons/cursor-dark.svg"),
            (Self::Kimi, false) => include_bytes!("../../assets/provider-icons/kimi-light.svg"),
            (Self::Kimi, true) => include_bytes!("../../assets/provider-icons/kimi-dark.svg"),
            (Self::Glm, _) => include_bytes!("../../assets/provider-icons/glm.svg"),
            (Self::MiniMax, _) => include_bytes!("../../assets/provider-icons/minimax.svg"),
        }
    }
}
fn rasterize(brand: Brand, dark: bool, size: [u32; 2]) -> Option<egui::ColorImage> {
    let mut options = resvg::usvg::Options::default();
    // All assets are embedded. External hrefs must never read the user's filesystem.
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    let tree = resvg::usvg::Tree::from_data(brand.bytes(dark), &options).ok()?;
    let mut pixels = resvg::tiny_skia::Pixmap::new(size[0], size[1])?;
    let scale = (size[0] as f32 / tree.size().width()).min(size[1] as f32 / tree.size().height());
    let dx = (size[0] as f32 - tree.size().width() * scale) * 0.5;
    let dy = (size[1] as f32 - tree.size().height() * scale) * 0.5;
    let transform = resvg::tiny_skia::Transform::from_row(scale, 0.0, 0.0, scale, dx, dy);
    resvg::render(&tree, transform, &mut pixels.as_mut());
    // resvg returns premultiplied alpha; keeping that convention avoids dark edge halos.
    Some(egui::ColorImage::from_rgba_premultiplied(
        [size[0] as usize, size[1] as usize],
        pixels.data(),
    ))
}
fn texture(ctx: &Context, brand: Brand, dark: bool, size: [u32; 2]) -> Option<TextureHandle> {
    let id = egui::Id::new(("official-provider-vector", brand.name(), dark, size));
    if let Some(texture) = ctx.data(|data| data.get_temp::<TextureHandle>(id)) {
        return Some(texture);
    }
    let image = rasterize(brand, dark, size)?;
    let texture = ctx.load_texture(
        format!(
            "official-provider-vector/{}/{dark}/{}x{}",
            brand.name(),
            size[0],
            size[1]
        ),
        image,
        TextureOptions::LINEAR,
    );
    ctx.data_mut(|data| data.insert_temp(id, texture.clone()));
    Some(texture)
}
pub(super) fn paint(ui: &Ui, rect: Rect, brand: Brand, p: Palette) {
    let density = ui.ctx().pixels_per_point();
    let rect = rect.round_to_pixels(density);
    let size = [
        (rect.width() * density).round().clamp(1.0, 512.0) as u32,
        (rect.height() * density).round().clamp(1.0, 512.0) as u32,
    ];
    if let Some(texture) = texture(ui.ctx(), brand, p.text.r() > 128, size) {
        ui.painter().image(
            texture.id(),
            rect,
            Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }
}
pub(super) fn show(ui: &mut Ui, brand: Brand, p: Palette, size: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    paint(ui, rect, brand, p);
}
pub(super) fn choice(ui: &mut Ui, p: Palette, value: &mut bool, brand: Brand, name: &str) -> bool {
    ui.horizontal(|ui| {
        let checkbox = ui.checkbox(value, "");
        let mut changed = checkbox.changed();
        show(ui, brand, p, 18.0);
        let text = ui.add(egui::Label::new(name).sense(egui::Sense::click()));
        checkbox.labelled_by(text.id);
        if text.clicked() {
            *value = !*value;
            changed = true;
        }
        changed
    })
    .inner
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn icon_choices_fit_the_settings_column_and_labels_toggle_the_checkbox() {
        let ctx = Context::default();
        crate::theme::install_fonts(&ctx);
        let screen = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 420.0));
        let mut values = [false; 8];
        let items = [
            (Brand::DeepSeek, "DeepSeek"),
            (Brand::Codex, "Codex"),
            (Brand::Claude, "Claude Code"),
            (Brand::Gemini, "Gemini CLI / Code Assist"),
            (Brand::Cursor, "Cursor"),
            (Brand::Kimi, "Kimi Code"),
            (Brand::Glm, "GLM Coding Plan"),
            (Brand::MiniMax, "MiniMax Coding Plan"),
        ];
        let mut label_center = None;
        let mut changed = false;
        for step in 0..5 {
            let mut events = Vec::new();
            if step >= 3 {
                let pos = label_center.unwrap();
                events.push(egui::Event::PointerMoved(pos));
                events.push(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: step == 3,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            let frame = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            ui.add_space(180.0);
                            egui::Grid::new("provider-choices-test")
                                .num_columns(2)
                                .show(ui, |ui| {
                                    for (index, (brand, name)) in items.iter().enumerate() {
                                        changed |= choice(
                                            ui,
                                            Palette::new("dark"),
                                            &mut values[index],
                                            *brand,
                                            name,
                                        );
                                        if index % 2 == 1 {
                                            ui.end_row();
                                        }
                                    }
                                });
                        });
                        assert!(screen.contains_rect(ui.min_rect()), "{:?}", ui.min_rect());
                    });
                },
            );
            for shape in frame.shapes {
                if let egui::Shape::Text(text) = shape.shape {
                    if text.galley.text() == "DeepSeek" {
                        label_center = Some(text.pos + text.galley.size() * 0.5);
                    }
                }
            }
        }
        assert!(changed && values[0]);
        assert!(values[1..].iter().all(|value| !*value));
    }
    #[test]
    fn official_vectors_render_at_each_physical_size_and_cache_per_dpi() {
        let ctx = Context::default();
        for brand in [
            Brand::DeepSeek,
            Brand::Codex,
            Brand::Claude,
            Brand::Gemini,
            Brand::Cursor,
            Brand::Kimi,
            Brand::Glm,
            Brand::MiniMax,
        ] {
            for dark in [false, true] {
                for pixels in [14, 18, 20, 25, 28, 30, 36, 40, 60] {
                    let image = rasterize(brand, dark, [pixels, pixels]).unwrap();
                    assert_eq!(image.size, [pixels as usize, pixels as usize]);
                    assert!(
                        image.pixels.iter().any(|pixel| pixel.a() > 0),
                        "{brand:?} {dark} {pixels}"
                    );
                    assert!(
                        image
                            .pixels
                            .iter()
                            .any(|pixel| pixel.a() > 0 && pixel.a() < 255),
                        "anti-aliasing {brand:?}"
                    );
                }
                let first = texture(&ctx, brand, dark, [20, 20]).unwrap();
                assert_eq!(
                    first.id(),
                    texture(&ctx, brand, dark, [20, 20]).unwrap().id()
                );
                assert_ne!(
                    first.id(),
                    texture(&ctx, brand, dark, [40, 40]).unwrap().id()
                );
            }
        }
    }
}
