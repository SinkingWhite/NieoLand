use super::{model::*, Palette};
use egui::Color32;
use std::path::PathBuf;

#[derive(Clone, PartialEq)]
pub struct Resolved {
    pub palette: Palette,
    pub background: Option<Background>,
    pub image_path: Option<PathBuf>,
}

pub fn resolve(appearance: &Appearance, legacy: &str, behind: Color32) -> Resolved {
    let installed = appearance.selected.as_ref().filter(|theme| theme.valid());
    let automatic_dark = super::choose("auto", behind) == "dark";
    let dark = installed.map_or_else(
        || !matches!(super::choose(legacy, behind), "light" | "sky"),
        |theme| match theme.document.mode {
            Mode::Auto => automatic_dark,
            Mode::Light => false,
            Mode::Dark => true,
        },
    );
    let variant = installed.and_then(|theme| theme.document.variants.get(dark));
    let preset = variant.map_or_else(|| super::choose(legacy, behind), |v| v.base_preset.as_str());
    let mut colors = variant.map_or_else(Colors::new, |v| v.colors.clone());
    let edits = appearance
        .overrides
        .get(appearance.key(legacy))
        .map(|edits| edits.variant(dark))
        .filter(|edits| !edits.colors.is_empty() || edits.background.is_some());
    if let Some(edits) = edits {
        colors.extend(edits.colors.clone());
    }
    let mut palette = Palette::new(preset);
    palette.dark = dark;
    palette.custom = installed.is_some() || edits.is_some();
    apply_colors(&mut palette, &colors);
    let background = edits
        .and_then(|e| e.background.clone())
        .or_else(|| variant.and_then(|v| v.background.clone()))
        .filter(|background| background.validate().is_ok());
    let image_path = background
        .as_ref()
        .filter(|b| b.kind == BackgroundKind::Image)
        .and_then(|b| {
            let root = if b.asset.starts_with("user-assets/") {
                super::package::root()
            } else {
                super::package::root().join(&installed?.key)
            };
            super::package::asset_path(&root, &b.asset).ok()
        });
    Resolved {
        palette,
        background,
        image_path,
    }
}

fn apply_colors(p: &mut Palette, colors: &Colors) {
    if let Some(primary) = colors.get("primary") {
        p.accent = primary.egui();
        p.button = p.accent.gamma_multiply(0.24);
        p.button_hover = p.accent.gamma_multiply(0.36);
        p.button_pressed = p.accent.gamma_multiply(0.50);
        p.pill = p.accent.gamma_multiply(0.35);
    }
    if let Some(secondary) = colors.get("secondary") {
        p.secondary_accent = secondary.egui();
        p.hover = p.secondary_accent.gamma_multiply(0.18);
        p.button_hover = p.secondary_accent.gamma_multiply(0.36);
    }
    p.lyric_highlight = p.accent;
    for (name, target) in [
        ("text_primary", &mut p.text),
        ("text_secondary", &mut p.secondary),
        ("text_hint", &mut p.subtle),
        ("card", &mut p.card),
        ("sidebar", &mut p.sidebar),
        ("input_background", &mut p.input),
        ("track", &mut p.track),
        ("button_background", &mut p.button),
        ("button_text", &mut p.button_text),
        ("button_hover", &mut p.button_hover),
        ("button_pressed", &mut p.button_pressed),
        ("button_selected", &mut p.pill),
        ("button_disabled", &mut p.button_disabled),
        ("border_outer", &mut p.rim),
        ("border_card", &mut p.card_border),
        ("border_input", &mut p.input_border),
        ("lyric_text", &mut p.lyric_text),
        ("lyric_highlight", &mut p.lyric_highlight),
    ] {
        if let Some(color) = colors.get(name) {
            *target = color.egui();
        }
    }
    if colors.contains_key("text_primary") && !colors.contains_key("lyric_text") {
        p.lyric_text = p.text;
    }
}

pub fn token(p: Palette, name: &str) -> Color32 {
    match name {
        "primary" => p.accent,
        "secondary" => p.secondary_accent,
        "text_primary" => p.text,
        "text_secondary" => p.secondary,
        "text_hint" => p.subtle,
        "card" => p.card,
        "sidebar" => p.sidebar,
        "input_background" => p.input,
        "track" => p.track,
        "button_background" => p.button,
        "button_text" => p.button_text,
        "button_hover" => p.button_hover,
        "button_pressed" => p.button_pressed,
        "button_selected" => p.pill,
        "button_disabled" => p.button_disabled,
        "border_outer" => p.rim,
        "border_card" => p.card_border,
        "border_input" => p.input_border,
        "lyric_text" => p.lyric_text,
        "lyric_highlight" => p.lyric_highlight,
        _ => p.text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_presets_are_unchanged_without_overrides() {
        for preset in ["light", "dark", "rouge", "sky"] {
            assert!(
                resolve(&Appearance::default(), preset, Color32::BLACK).palette
                    == Palette::new(preset)
            );
        }
        assert!(
            !resolve(&Appearance::default(), "auto", Color32::WHITE)
                .palette
                .dark
        );
        assert!(
            resolve(&Appearance::default(), "auto", Color32::BLACK)
                .palette
                .dark
        );
    }

    #[test]
    fn custom_text_does_not_change_mode_and_explicit_button_wins() {
        let mut appearance = Appearance::default();
        let colors = &mut appearance
            .overrides
            .entry("dark".into())
            .or_default()
            .dark
            .colors;
        colors.insert("text_primary".into(), Color([8, 16, 24, 255]));
        colors.insert("primary".into(), Color([30, 80, 220, 255]));
        colors.insert("button_background".into(), Color([90, 20, 40, 255]));
        let result = resolve(&appearance, "dark", Color32::WHITE);
        assert!(result.palette.dark);
        assert_eq!(result.palette.button, Color32::from_rgb(90, 20, 40));
        assert_eq!(result.palette.lyric_highlight, result.palette.accent);
        assert_eq!(
            crate::settings::MediaSettings::default()
                .lyric_highlight_color(result.palette.lyric_highlight),
            result.palette.accent
        );
    }
}
