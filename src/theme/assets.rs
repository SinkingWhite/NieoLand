use super::{model::*, resolve::Resolved};
use egui::{Color32, Pos2, Rect, Vec2};
use image::{ImageReader, RgbaImage};
use std::{collections::BTreeMap, io::Cursor, path::PathBuf};

pub fn decode(bytes: &[u8]) -> Result<RgbaImage> {
    if bytes.len() > super::package::MAX_IMAGE {
        return Err("图片超过 16 MiB".into());
    }
    let format = image::guess_format(bytes).map_err(|_| "无法识别图片格式")?;
    match format {
        image::ImageFormat::Png => {
            let png = image::codecs::png::PngDecoder::new(Cursor::new(bytes))
                .map_err(|_| "PNG 图片损坏")?;
            if png.is_apng().map_err(|_| "PNG 格式无效")? {
                return Err("首版仅支持静态图片".into());
            }
        }
        image::ImageFormat::WebP => {
            let webp = image::codecs::webp::WebPDecoder::new(Cursor::new(bytes))
                .map_err(|_| "WebP 图片损坏")?;
            if webp.has_animation() {
                return Err("首版仅支持静态图片".into());
            }
        }
        image::ImageFormat::Jpeg => {}
        _ => return Err("请选择 PNG、JPEG 或静态 WebP 图片".into()),
    }
    let (width, height) = ImageReader::with_format(Cursor::new(bytes), format)
        .into_dimensions()
        .map_err(|_| "无法读取图片尺寸")?;
    if width == 0
        || height == 0
        || width > 8192
        || height > 8192
        || u64::from(width) * u64::from(height) > 16_000_000
    {
        return Err("图片单边不能超过 8192，且最多 1600 万像素".into());
    }
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    reader
        .decode()
        .map(|image| image.into_rgba8())
        .map_err(|_| "图片解码失败或超过内存限制".into())
}

#[derive(Default)]
pub struct SurfaceCache {
    texture: Option<egui::TextureHandle>,
    previous: Option<(Resolved, [usize; 2], Vec2, u64)>,
    source: Option<(Option<PathBuf>, String, u64)>,
    image: Option<RgbaImage>,
    scaled: Option<([usize; 2], ImageFit, RgbaImage)>,
    pub error: Option<String>,
}

impl SurfaceCache {
    pub fn texture(
        &mut self,
        ctx: &egui::Context,
        theme: &Resolved,
        size: Vec2,
        pending: &BTreeMap<String, Vec<u8>>,
        revision: u64,
    ) -> egui::TextureId {
        let image_background = theme
            .background
            .as_ref()
            .filter(|b| b.kind == BackgroundKind::Image);
        let dimensions = if image_background.is_some() {
            let scale = ctx.pixels_per_point();
            [
                (size.x * scale).round().clamp(1.0, 1280.0) as usize,
                (size.y * scale).round().clamp(1.0, 1280.0) as usize,
            ]
        } else {
            [12, 8]
        };
        let key = (theme.clone(), dimensions, size, revision);
        if self.previous.as_ref() == Some(&key) {
            return self.texture.as_ref().unwrap().id();
        }
        if let Some(background) = image_background {
            let source = (theme.image_path.clone(), background.asset.clone(), revision);
            if self.source.as_ref() != Some(&source) {
                let pending_key = theme
                    .image_path
                    .as_ref()
                    .and_then(|path| path.strip_prefix(super::package::root()).ok())
                    .map(|path| path.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_else(|| background.asset.clone());
                self.image = pending
                    .get(&pending_key)
                    .cloned()
                    .map(Ok)
                    .unwrap_or_else(|| {
                        theme
                            .image_path
                            .as_ref()
                            .ok_or_else(|| "背景图片缺失".into())
                            .and_then(|path| super::package::read_asset(path))
                    })
                    .and_then(|bytes| decode(&bytes))
                    .map_err(|error| {
                        self.error = Some(error);
                    })
                    .ok();
                if self.image.is_some() {
                    self.error = None;
                }
                self.source = Some(source);
                self.scaled = None;
            }
            if let Some(image) = &self.image {
                if self.scaled.as_ref().is_none_or(|(previous, fit, _)| {
                    *previous != dimensions || *fit != background.fit
                }) {
                    self.scaled = Some((
                        dimensions,
                        background.fit,
                        fit_image(image, dimensions, background.fit),
                    ));
                }
            }
        } else {
            self.image = None;
            self.scaled = None;
            self.source = None;
            self.error = None;
        }
        let rect = Rect::from_min_size(Pos2::ZERO, size.max(Vec2::splat(1.0)));
        let mut pixels = Vec::with_capacity(dimensions[0] * dimensions[1]);
        for y in 0..dimensions[1] {
            for x in 0..dimensions[0] {
                let point = egui::pos2(
                    x as f32 / (dimensions[0] - 1).max(1) as f32 * rect.width(),
                    y as f32 / (dimensions[1] - 1).max(1) as f32 * rect.height(),
                );
                let image = self.scaled.as_ref().map(|(_, _, image)| {
                    let [r, g, b, a] = image.get_pixel(x as u32, y as u32).0;
                    Color32::from_rgba_unmultiplied(r, g, b, a)
                });
                pixels.push(surface(theme, point, rect, image));
            }
        }
        let image = egui::ColorImage {
            size: dimensions,
            pixels,
        };
        if let Some(texture) = &mut self.texture {
            texture.set(image, egui::TextureOptions::LINEAR);
        } else {
            self.texture =
                Some(ctx.load_texture("theme-surface", image, egui::TextureOptions::LINEAR));
        }
        self.previous = Some(key);
        self.texture.as_ref().unwrap().id()
    }
}

fn fit_image(image: &RgbaImage, size: [usize; 2], fit: ImageFit) -> RgbaImage {
    let target = [size[0] as u32, size[1] as u32];
    let ratios = [
        target[0] as f64 / image.width() as f64,
        target[1] as f64 / image.height() as f64,
    ];
    let scale = if fit == ImageFit::Cover {
        ratios[0].max(ratios[1])
    } else {
        ratios[0].min(ratios[1])
    };
    let width = (image.width() as f64 * scale).round().max(1.0) as u32;
    let height = (image.height() as f64 * scale).round().max(1.0) as u32;
    // Crop the source before resizing extreme aspect ratios.
    if fit == ImageFit::Cover {
        let crop_width = (target[0] as f64 / scale)
            .round()
            .clamp(1.0, image.width() as f64) as u32;
        let crop_height = (target[1] as f64 / scale)
            .round()
            .clamp(1.0, image.height() as f64) as u32;
        let crop = image::imageops::crop_imm(
            image,
            (image.width() - crop_width) / 2,
            (image.height() - crop_height) / 2,
            crop_width,
            crop_height,
        )
        .to_image();
        image::imageops::resize(
            &crop,
            target[0],
            target[1],
            image::imageops::FilterType::Triangle,
        )
    } else {
        let scaled =
            image::imageops::resize(image, width, height, image::imageops::FilterType::Triangle);
        let mut result = RgbaImage::new(target[0], target[1]);
        image::imageops::overlay(
            &mut result,
            &scaled,
            i64::from(target[0].saturating_sub(width) / 2),
            i64::from(target[1].saturating_sub(height) / 2),
        );
        result
    }
}

pub fn surface(theme: &Resolved, point: Pos2, rect: Rect, image: Option<Color32>) -> Color32 {
    let Some(background) = &theme.background else {
        return theme.palette.surface(point, rect, true);
    };
    let base = match background.kind {
        BackgroundKind::Gradient => {
            let t = ((point.y - rect.top()) / rect.height().max(1.0)).clamp(0.0, 1.0);
            Color32::from(egui::lerp(
                egui::Rgba::from(background.color.egui())
                    ..=egui::Rgba::from(background.color2.egui()),
                t,
            ))
        }
        _ => background.color.egui(),
    };
    let color = image.map_or(base, |image| over(image, base));
    over(background.overlay.egui(), color).gamma_multiply(background.opacity)
}

fn over(foreground: Color32, background: Color32) -> Color32 {
    let remaining = u16::from(255 - foreground.a());
    let channel =
        |front: u8, back: u8| (u16::from(front) + u16::from(back) * remaining / 255).min(255) as u8;
    Color32::from_rgba_premultiplied(
        channel(foreground.r(), background.r()),
        channel(foreground.g(), background.g()),
        channel(foreground.b(), background.b()),
        channel(foreground.a(), background.a()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_alpha_is_applied_once_without_changing_foreground() {
        let mut theme =
            super::super::resolve::resolve(&Appearance::default(), "dark", Color32::BLACK);
        let text = theme.palette.text;
        let mut background = Background {
            color: Color([100, 140, 200, 255]),
            opacity: 0.5,
            ..Default::default()
        };
        theme.background = Some(background.clone());
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(100.0));
        assert!((i16::from(surface(&theme, rect.center(), rect, None).a()) - 128).abs() <= 1);
        assert_eq!(theme.palette.text, text);
        background.opacity = 0.0;
        theme.background = Some(background);
        assert_eq!(
            surface(&theme, rect.center(), rect, None),
            Color32::TRANSPARENT
        );
    }

    #[test]
    fn image_decoding_rejects_non_images_and_large_dimensions_before_pixels() {
        assert!(decode(b"not an image").is_err());
        let image = image::DynamicImage::ImageRgba8(RgbaImage::from_pixel(
            2,
            3,
            image::Rgba([10, 20, 30, 255]),
        ));
        let mut png = Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png).unwrap();
        assert_eq!(decode(png.get_ref()).unwrap().dimensions(), (2, 3));
        let fit = fit_image(&image.into_rgba8(), [8, 8], ImageFit::Contain);
        assert_eq!(fit.get_pixel(0, 0).0[3], 0);
    }
}
