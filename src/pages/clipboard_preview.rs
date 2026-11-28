use super::*;
use crate::clipboard::{Entry, Item};
use std::path::{Path, PathBuf};

#[derive(Default)]
pub(super) struct Cache {
    items: HashMap<PathBuf, Images>,
    job: Option<Receiver<Reply>>,
    generation: u64,
}

struct Images {
    icon: Option<egui::TextureHandle>,
    preview: Option<egui::TextureHandle>,
    preview_loaded: bool,
    generation: u64,
}

struct Reply {
    path: PathBuf,
    generation: u64,
    icon: Option<egui::ColorImage>,
    preview: Option<egui::ColorImage>,
    preview_loaded: bool,
}

fn load(path: PathBuf, generation: u64, preview: bool) -> Reply {
    let icon = native::file_image(&path, false)
        .or_else(|| native::executable_icon(&path.to_string_lossy()));
    let image = if preview {
        native::file_image(&path, true).or_else(|| {
            let mut reader = image::ImageReader::open(&path)
                .ok()?
                .with_guessed_format()
                .ok()?;
            let mut limits = image::Limits::default();
            limits.max_alloc = Some(64 * 1024 * 1024);
            reader.limits(limits);
            let image = reader.decode().ok()?.thumbnail(480, 480).into_rgba8();
            Some(egui::ColorImage::from_rgba_unmultiplied(
                [image.width() as usize, image.height() as usize],
                image.as_raw(),
            ))
        })
    } else {
        None
    };
    Reply {
        path,
        generation,
        icon,
        preview: image,
        preview_loaded: preview,
    }
}

impl Cache {
    pub fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn poll(&mut self, ui: &Ui, history: &[Item]) {
        let present = |path: &PathBuf| {
            history
                .iter()
                .any(|item| matches!(&item.content, Entry::Files(paths) if paths.contains(path)))
        };
        if let Some(reply) = ready(&mut self.job) {
            if reply.generation == self.generation && present(&reply.path) {
                let upload = |kind, image: egui::ColorImage| {
                    ui.ctx().load_texture(
                        format!("clipboard-{kind}:{}", reply.path.display()),
                        image,
                        egui::TextureOptions::LINEAR,
                    )
                };
                let images = Images {
                    icon: reply.icon.map(|image| upload("icon", image)),
                    preview: reply.preview.map(|image| upload("preview", image)),
                    preview_loaded: reply.preview_loaded,
                    generation: reply.generation,
                };
                self.items.insert(reply.path, images);
            }
        }
        self.items.retain(|path, _| present(path));
    }

    fn request(&mut self, ui: &Ui, path: &Path, preview: bool) {
        if self.job.is_some()
            || self.items.get(path).is_some_and(|images| {
                images.generation == self.generation && (!preview || images.preview_loaded)
            })
        {
            return;
        }
        let path = path.to_owned();
        let generation = self.generation;
        self.job = Some(run(ui, move || load(path, generation, preview)));
    }

    pub fn paint(&mut self, ui: &Ui, body: Rect, paths: &[PathBuf], media: bool, p: Palette) {
        if !ui.is_rect_visible(body) {
            return;
        }
        let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(body));
        let visible = if media { 2 } else { 4 };
        let columns = paths.len().min(visible).max(1);
        for (index, path) in paths.iter().take(visible).enumerate() {
            self.request(ui, path, media);
            let images = self.items.get(path);
            let name = path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy();
            if media {
                let width = (body.width() - 8. * (columns - 1) as f32) / columns as f32;
                let tile = Rect::from_min_size(
                    body.min + vec2(index as f32 * (width + 8.), 0.),
                    vec2(width, body.height()),
                );
                let image_area = Rect::from_min_max(tile.min, tile.max - vec2(0., 25.));
                if let Some(texture) = images.and_then(|images| images.preview.as_ref()) {
                    let size = texture.size_vec2();
                    let scale = (image_area.width() / size.x).min(image_area.height() / size.y);
                    let dest = Rect::from_center_size(image_area.center(), size * scale);
                    painter.image(
                        texture.id(),
                        dest,
                        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                        Color32::WHITE,
                    );
                } else if let Some(icon) = images.and_then(|images| images.icon.as_ref()) {
                    painter.image(
                        icon.id(),
                        Rect::from_center_size(image_area.center(), vec2(48., 48.)),
                        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                        Color32::WHITE,
                    );
                } else {
                    painter.text(
                        image_area.center(),
                        Align2::CENTER_CENTER,
                        '\u{e8b2}',
                        crate::theme::icon_font(30.),
                        p.secondary,
                    );
                }
                let title = if index + 1 == columns && paths.len() > columns {
                    format!("{name}  +{}", paths.len() - columns)
                } else {
                    name.into_owned()
                };
                text(
                    &painter,
                    pos2(tile.left(), tile.bottom() - 19.),
                    width,
                    &title,
                    p,
                );
            } else {
                let row = Rect::from_min_size(
                    body.min + vec2(0., index as f32 * 35.),
                    vec2(body.width(), 32.),
                );
                let icon =
                    Rect::from_center_size(row.left_center() + vec2(16., 0.), vec2(30., 30.));
                if let Some(texture) = images.and_then(|images| images.icon.as_ref()) {
                    painter.image(
                        texture.id(),
                        icon,
                        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                        Color32::WHITE,
                    );
                } else {
                    painter.text(
                        icon.center(),
                        Align2::CENTER_CENTER,
                        '\u{e8b7}',
                        crate::theme::icon_font(26.),
                        p.secondary,
                    );
                }
                let title = if index == visible - 1 && paths.len() > visible {
                    format!("{name}  +{}", paths.len() - visible)
                } else {
                    name.into_owned()
                };
                text(
                    &painter,
                    row.min + vec2(42., 8.),
                    row.width() - 42.,
                    &title,
                    p,
                );
            }
        }
    }
}

fn text(painter: &egui::Painter, position: Pos2, width: f32, text: &str, p: Palette) {
    let mut job = egui::text::LayoutJob::simple_singleline(
        text.to_owned(),
        FontId::proportional(12.),
        p.text,
    );
    job.wrap.max_rows = 1;
    job.wrap.max_width = width.max(1.);
    let galley = painter.layout_job(job);
    painter.galley(position, galley, p.text);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_png_has_a_bounded_preview_and_a_windows_file_icon() {
        let path =
            std::env::temp_dir().join(format!("nieoland-preview-{}.png", std::process::id()));
        let image = image::RgbaImage::from_pixel(64, 32, image::Rgba([220, 30, 50, 255]));
        image.save(&path).unwrap();
        let loaded = load(path.clone(), 0, true);
        let _ = std::fs::remove_file(&path);
        assert!(loaded.icon.is_some());
        let preview = loaded.preview.expect("PNG should have a thumbnail");
        assert!(preview.size[0] <= 1024 && preview.size[1] <= 1024);
        assert!(preview
            .pixels
            .iter()
            .any(|pixel| pixel.r() > 150 && pixel.g() < 100));
    }
}
