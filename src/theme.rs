#[cfg(windows)]
use egui::FontData;
use egui::{self, Color32, FontFamily, FontId, Pos2, Rect};
pub mod assets;
pub mod model;
pub mod package;
pub mod resolve;
#[cfg(windows)]
use memmap2::Mmap;
#[cfg(windows)]
use std::{fs::File, path::PathBuf, sync::OnceLock};

// Bundled CJK fallback font for Windows.
#[cfg(windows)]
const NOTO: &[u8] = include_bytes!("../assets/NotoSansCJKsc-Regular.otf");

#[cfg(windows)]
fn font_path(file: &str) -> Option<PathBuf> {
    Some(
        PathBuf::from(std::env::var_os("WINDIR")?)
            .join("Fonts")
            .join(file),
    )
}

#[cfg(windows)]
fn windows_font(file: &str) -> Option<Mmap> {
    let file = File::open(font_path(file)?).ok()?;
    // System font files are read-only to normal users and remain mapped for the app lifetime.
    unsafe { Mmap::map(&file).ok() }
}

/// Preferred CJK font family for native Windows text.
#[cfg(windows)]
pub fn native_cjk() -> windows::core::PCWSTR {
    use windows::{core::w, Win32::Graphics::Gdi::AddFontMemResourceEx};
    static HAS_YAHEI: OnceLock<bool> = OnceLock::new();
    static NOTO_REGISTERED: OnceLock<bool> = OnceLock::new();
    if *HAS_YAHEI.get_or_init(|| font_path("msyh.ttc").is_some_and(|file| file.is_file())) {
        return w!("Microsoft YaHei UI");
    }
    if *NOTO_REGISTERED.get_or_init(|| {
        let mut count = 0;
        unsafe {
            !AddFontMemResourceEx(
                NOTO.as_ptr().cast(),
                NOTO.len() as u32,
                None,
                &raw mut count,
            )
            .is_invalid()
        }
    }) {
        w!("Noto Sans CJK SC")
    } else {
        w!("Segoe UI")
    }
}

/// Installs the eframe fallback fonts.
#[cfg(windows)]
pub fn install_fonts(ctx: &egui::Context) {
    static YAH: OnceLock<Option<Mmap>> = OnceLock::new();
    static YAH_BOLD: OnceLock<Option<Mmap>> = OnceLock::new();
    static ICONS: OnceLock<Option<Mmap>> = OnceLock::new();
    static SEGOE: OnceLock<Option<Mmap>> = OnceLock::new();
    static SEGOE_SEMIBOLD: OnceLock<Option<Mmap>> = OnceLock::new();
    static MALGUN: OnceLock<Option<Mmap>> = OnceLock::new();
    let mut fonts = egui::FontDefinitions::default();
    let cn = YAH.get_or_init(|| windows_font("msyh.ttc")).as_deref();
    let mut cjk = FontData::from_static(cn.unwrap_or(NOTO));
    // Microsoft YaHei UI is the second face in Microsoft's collection.
    cjk.index = u32::from(cn.is_some());
    fonts.font_data.insert("cjk".into(), cjk.into());
    let proportional = fonts.families.entry(FontFamily::Proportional).or_default();
    if let Some(segoe) = SEGOE
        .get_or_init(|| windows_font("SegUIVar.ttf").or_else(|| windows_font("segoeui.ttf")))
        .as_deref()
    {
        fonts
            .font_data
            .insert("segoe".into(), FontData::from_static(segoe).into());
        proportional.insert(0, "segoe".into());
    }
    proportional.insert(1.min(proportional.len()), "cjk".into());
    let korean = MALGUN.get_or_init(|| windows_font("malgun.ttf")).as_deref();
    fonts.font_data.insert(
        "korean".into(),
        FontData::from_static(korean.unwrap_or(NOTO)).into(),
    );
    proportional.insert(2.min(proportional.len()), "korean".into());
    let fallback = proportional.clone();
    fonts
        .families
        .entry(FontFamily::Monospace)
        .or_default()
        .extend(["cjk".into(), "korean".into()]);
    let mut headings = Vec::new();
    if let Some(segoe) = SEGOE_SEMIBOLD
        .get_or_init(|| windows_font("seguisb.ttf"))
        .as_deref()
    {
        fonts
            .font_data
            .insert("segoe-semibold".into(), FontData::from_static(segoe).into());
        headings.push("segoe-semibold".into());
    }
    if let Some(yahei) = YAH_BOLD
        .get_or_init(|| windows_font("msyhbd.ttc"))
        .as_deref()
    {
        let mut font = FontData::from_static(yahei);
        font.index = 1;
        fonts.font_data.insert("cjk-bold".into(), font.into());
        headings.push("cjk-bold".into());
    }
    headings.extend(fallback.iter().cloned());
    fonts.families.insert(heading_family(), headings);
    if let Some(icons) = ICONS
        .get_or_init(|| windows_font("SegoeIcons.ttf").or_else(|| windows_font("segmdl2.ttf")))
        .as_deref()
    {
        fonts
            .font_data
            .insert("icons".into(), FontData::from_static(icons).into());
        fonts
            .families
            .insert(FontFamily::Name("icons".into()), vec!["icons".into()]);
    } else {
        fonts
            .families
            .insert(FontFamily::Name("icons".into()), fallback);
    }
    ctx.set_fonts(fonts);
}

pub fn heading_family() -> FontFamily {
    FontFamily::Name("heading".into())
}

/// Preferred numeric/display font family for the eframe fallback (Windows only).
#[cfg(windows)]
pub fn native_numeric() -> windows::core::PCWSTR {
    use windows::core::w;
    static HAS_VARIABLE: OnceLock<bool> = OnceLock::new();
    if *HAS_VARIABLE.get_or_init(|| font_path("SegUIVar.ttf").is_some_and(|file| file.is_file())) {
        w!("Segoe UI Variable Display")
    } else {
        w!("Segoe UI")
    }
}

pub fn icon_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

#[cfg(all(test, windows))]
mod font_tests {
    use super::*;

    #[test]
    fn system_font_fallback_covers_korean_and_existing_translation_languages() {
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            ctx.fonts(|fonts| {
                for family in [
                    FontFamily::Proportional,
                    FontFamily::Monospace,
                    heading_family(),
                ] {
                    let font = FontId::new(15.0, family);
                    for codepoint in 0xAC00..=0xD7A3 {
                        let ch = char::from_u32(codepoint).unwrap();
                        assert!(
                            fonts.has_glyph(&font, ch),
                            "Missing Korean glyph U+{codepoint:04X}"
                        );
                    }
                    assert!(fonts.has_glyphs(&font, "中文日本語EnglishFrançaisEspañolРусский"));
                    assert!(fonts.has_glyphs(
                        &font,
                        "이 노래를 들으면 작년 여름에 바닷가를 걸었던 기억이 나요."
                    ));
                }
            });
        });
    }
}

pub fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    let premultiply = |channel| ((u16::from(channel) * u16::from(a) + 127) / 255) as u8;
    Color32::from_rgba_premultiplied(premultiply(r), premultiply(g), premultiply(b), a)
}

pub fn composite(foreground: Color32, background: Color32) -> Color32 {
    let a = u16::from(255 - foreground.a());
    let channel = |fg: u8, bg: u8| (u16::from(fg) + u16::from(bg) * a / 255).min(255) as u8;
    Color32::from_rgb(
        channel(foreground.r(), background.r()),
        channel(foreground.g(), background.g()),
        channel(foreground.b(), background.b()),
    )
}

pub fn choose(theme: &str, behind: Color32) -> &str {
    if theme != "auto" {
        return theme;
    }
    let luma = 0.2126 * f32::from(behind.r())
        + 0.7152 * f32::from(behind.g())
        + 0.0722 * f32::from(behind.b());
    if luma > 255.0 * 0.64 {
        "light"
    } else {
        "dark"
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    pub custom: bool,
    pub text: Color32,
    pub secondary: Color32,
    pub subtle: Color32,
    pub card: Color32,
    pub hover: Color32,
    pub pill: Color32,
    pub fill: Color32,
    pub track: Color32,
    pub up: Color32,
    pub down: Color32,
    pub selected: Color32,
    pub accent: Color32,
    pub tint: [u8; 4],
    pub tint2: Option<[u8; 4]>,
    pub rim: Color32,
    pub secondary_accent: Color32,
    pub sidebar: Color32,
    pub input: Color32,
    pub card_border: Color32,
    pub input_border: Color32,
    pub button: Color32,
    pub button_text: Color32,
    pub button_hover: Color32,
    pub button_pressed: Color32,
    pub button_disabled: Color32,
    pub lyric_text: Color32,
    pub lyric_highlight: Color32,
}

impl Palette {
    pub fn new(theme: &str) -> Self {
        let dark = Self {
            dark: true,
            custom: false,
            text: Color32::WHITE,
            // The reference tints white down instead of using grey: on a bright
            // wallpaper the glass surface is ~lum 145, so an opaque grey 143/192
            // text disappears. Alpha keeps it readable on any backdrop.
            secondary: rgba(255, 255, 255, 168),
            subtle: rgba(255, 255, 255, 115),
            card: rgba(255, 255, 255, 26),
            hover: rgba(255, 255, 255, 30),
            pill: rgba(255, 255, 255, 52),
            fill: rgba(255, 255, 255, 235),
            track: rgba(255, 255, 255, 34),
            up: Color32::from_rgb(255, 90, 82),
            down: Color32::from_rgb(53, 201, 142),
            selected: Color32::from_rgb(20, 20, 24),
            accent: Color32::from_rgb(59, 130, 246),
            tint: [28, 28, 34, 120],
            tint2: None,
            rim: rgba(255, 255, 255, 55),
            secondary_accent: Color32::from_rgb(126, 214, 196),
            sidebar: Color32::TRANSPARENT,
            input: Color32::TRANSPARENT,
            card_border: Color32::TRANSPARENT,
            input_border: Color32::TRANSPARENT,
            button: Color32::TRANSPARENT,
            button_text: Color32::TRANSPARENT,
            button_hover: Color32::TRANSPARENT,
            button_pressed: Color32::TRANSPARENT,
            button_disabled: Color32::TRANSPARENT,
            lyric_text: Color32::TRANSPARENT,
            lyric_highlight: Color32::TRANSPARENT,
        };
        let mut result = match theme {
            "light" => Self {
                dark: false,
                text: Color32::from_rgb(16, 18, 24),
                secondary: Color32::from_rgb(54, 57, 65),
                subtle: Color32::from_rgb(91, 94, 100),
                card: rgba(255, 255, 255, 150),
                hover: rgba(0, 0, 0, 14),
                pill: rgba(255, 255, 255, 250),
                fill: Color32::WHITE,
                track: rgba(0, 0, 0, 30),
                up: Color32::from_rgb(212, 44, 37),
                down: Color32::from_rgb(8, 135, 90),
                selected: Color32::BLACK,
                accent: Color32::from_rgb(47, 111, 224),
                tint: [238, 240, 245, 205],
                rim: rgba(255, 255, 255, 200),
                ..dark
            },
            "rouge" => Self {
                card: rgba(255, 255, 255, 24),
                hover: rgba(255, 255, 255, 34),
                pill: rgba(255, 124, 162, 235),
                fill: Color32::from_rgb(255, 124, 162),
                track: rgba(255, 255, 255, 36),
                up: Color32::from_rgb(255, 124, 162),
                down: Color32::from_rgb(95, 224, 176),
                selected: Color32::BLACK,
                accent: Color32::from_rgb(255, 124, 162),
                tint: [0, 0, 0, 205],
                rim: rgba(255, 124, 162, 170),
                ..dark
            },
            "sky" => Self {
                dark: false,
                text: Color32::from_rgb(12, 32, 56),
                secondary: Color32::from_rgb(34, 57, 81),
                subtle: Color32::from_rgb(60, 85, 108),
                card: rgba(255, 255, 255, 105),
                hover: rgba(255, 255, 255, 120),
                pill: rgba(255, 255, 255, 190),
                fill: rgba(255, 255, 255, 250),
                track: rgba(12, 32, 56, 34),
                up: Color32::from_rgb(212, 44, 37),
                down: Color32::from_rgb(6, 128, 90),
                selected: Color32::from_rgb(12, 32, 56),
                accent: Color32::from_rgb(22, 103, 201),
                tint: [50, 171, 253, 215],
                tint2: Some([247, 239, 225, 230]),
                rim: rgba(255, 255, 255, 180),
                ..dark
            },
            _ => dark,
        };
        // These defaults retain the existing preset controls.
        result.sidebar = result.card;
        result.input = if result.dark {
            rgba(18, 28, 33, 155)
        } else {
            rgba(255, 255, 255, 165)
        };
        result.card_border = result.rim.gamma_multiply(0.5);
        result.input_border = result.rim;
        result.button = result.card;
        result.button_text = result.text;
        result.button_hover = result.hover;
        result.button_pressed = result.pill;
        result.button_disabled = result.card.gamma_multiply(0.4);
        result.lyric_text = result.text;
        result.lyric_highlight = result.accent;
        result
    }

    pub fn stock_change(self, positive: bool) -> Color32 {
        if positive {
            self.up
        } else {
            self.down
        }
    }

    /// The shared widget states used by buttons, combo boxes and popup controls.
    /// Text fields keep their own background through `extreme_bg_color`.
    pub fn apply_widgets(self, visuals: &mut egui::Visuals) {
        // Let each widget select its foreground; a global text override also
        // overrides plain ui.button labels and would mask button_text.
        visuals.override_text_color = None;
        for (widget, fill) in [
            (&mut visuals.widgets.inactive, self.button),
            (&mut visuals.widgets.hovered, self.button_hover),
            (&mut visuals.widgets.active, self.button_pressed),
            (&mut visuals.widgets.open, self.pill),
            (&mut visuals.widgets.noninteractive, self.button_disabled),
        ] {
            widget.bg_fill = fill;
            widget.weak_bg_fill = fill;
            widget.fg_stroke = egui::Stroke::new(1.0, self.button_text);
        }
        visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0, self.text);
    }

    pub fn action_button(self, title: &str, size: f32, primary: bool) -> egui::Button<'_> {
        let text = if self.custom {
            self.button_text
        } else if primary {
            self.selected
        } else {
            self.text
        };
        let button = egui::Button::new(egui::RichText::new(title).size(size).color(text));
        // Custom themes take all interaction states from apply_widgets; an
        // explicit fill here would mask the hovered/pressed/disabled tokens.
        if self.custom {
            button
        } else {
            button.fill(if primary { self.fill } else { self.card })
        }
    }

    pub fn select_button(self, title: &str, size: f32, selected: bool) -> egui::Button<'_> {
        if selected {
            let text = if self.custom {
                self.button_text
            } else {
                self.selected
            };
            egui::Button::new(egui::RichText::new(title).size(size).color(text)).fill(self.pill)
        } else {
            self.action_button(title, size, false)
        }
    }

    /// State colors for filled buttons that paint their own contents.
    pub fn button_fill(self, response: &egui::Response) -> Color32 {
        if !response.enabled() {
            self.button_disabled
        } else if response.is_pointer_button_down_on() {
            self.button_pressed
        } else if response.hovered() || response.has_focus() {
            self.button_hover
        } else {
            self.button
        }
    }

    pub fn surface(self, point: Pos2, body: Rect, blur: bool) -> Color32 {
        let v = ((point.y - body.top()) / body.height()).clamp(0.0, 1.0);
        let axis = egui::vec2(body.width() * 0.25, body.height());
        let amount = ((point - body.min).dot(axis) / axis.length_sq()).clamp(0.0, 1.0);
        let to = self.tint2.unwrap_or(self.tint);
        let top_gloss = if self.dark { 14.0 } else { 26.0 };
        let shine =
            ((1.0 - v * 2.0).max(0.0) * top_gloss + (v * 2.0 - 1.0).max(0.0) * 10.0) / 255.0;
        let channel = |i: usize| {
            let mixed = self.tint[i] as f32 * (1.0 - amount) + to[i] as f32 * amount;
            (mixed * (1.0 - shine) + 255.0 * shine).round() as u8
        };
        let alpha = if blur {
            channel(3)
        } else {
            channel(3).max(215)
        };
        rgba(channel(0), channel(1), channel(2), alpha)
    }
}
