//! The application mark supplied by the project maintainer.
use std::sync::OnceLock;

pub fn rgba(size: u32) -> image::RgbaImage {
    static LOGO: OnceLock<image::RgbaImage> = OnceLock::new();
    let logo = LOGO.get_or_init(|| {
        image::load_from_memory(include_bytes!("../assets/nieoland.png"))
            .expect("bundled NieoLand logo must be a valid PNG")
            .to_rgba8()
    });
    image::imageops::resize(logo, size, size, image::imageops::FilterType::Lanczos3)
}

pub fn icon_data(size: u32) -> egui::IconData {
    egui::IconData {
        rgba: rgba(size).into_raw(),
        width: size,
        height: size,
    }
}
