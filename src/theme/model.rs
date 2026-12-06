use egui::Color32;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;

pub type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color(pub [u8; 4]);

impl Color {
    pub fn egui(self) -> Color32 {
        let [r, g, b, a] = self.0;
        Color32::from_rgba_unmultiplied(r, g, b, a)
    }

    pub fn from_egui(color: Color32) -> Self {
        Self(color.to_srgba_unmultiplied())
    }
}

impl Serialize for Color {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let [r, g, b, a] = self.0;
        serializer.serialize_str(&format!("#{r:02X}{g:02X}{b:02X}{a:02X}"))
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        let hex = text.strip_prefix('#').unwrap_or("");
        if !matches!(hex.len(), 6 | 8) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(serde::de::Error::custom("颜色应为 #RRGGBB 或 #RRGGBBAA"));
        }
        let mut channels = [255; 4];
        for (index, pair) in hex.as_bytes().chunks_exact(2).enumerate() {
            channels[index] = u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16)
                .map_err(serde::de::Error::custom)?;
        }
        Ok(Self(channels))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Light,
    Dark,
    #[default]
    Auto,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackgroundKind {
    #[default]
    Solid,
    Gradient,
    Image,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageFit {
    #[default]
    Cover,
    Contain,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Background {
    pub kind: BackgroundKind,
    pub color: Color,
    pub color2: Color,
    pub asset: String,
    pub fit: ImageFit,
    pub overlay: Color,
    pub opacity: f32,
    pub blur: bool,
}

impl Default for Background {
    fn default() -> Self {
        Self {
            kind: BackgroundKind::Solid,
            color: Color([28, 28, 34, 255]),
            color2: Color([60, 80, 120, 255]),
            asset: String::new(),
            fit: ImageFit::Cover,
            overlay: Color([0, 0, 0, 0]),
            opacity: 0.75,
            blur: true,
        }
    }
}

impl Background {
    pub fn validate(&self) -> Result<()> {
        if !self.opacity.is_finite() || !(0.0..=1.0).contains(&self.opacity) {
            return Err("背景不透明度应在 0～100% 之间".into());
        }
        if self.kind == BackgroundKind::Image && !super::package::safe_asset_path(&self.asset) {
            return Err("背景图片路径无效".into());
        }
        Ok(())
    }
}

pub type Colors = BTreeMap<String, Color>;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Overrides {
    pub colors: Colors,
    pub background: Option<Background>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Edits {
    pub light: Overrides,
    pub dark: Overrides,
}

impl Edits {
    pub fn variant(&self, dark: bool) -> &Overrides {
        if dark {
            &self.dark
        } else {
            &self.light
        }
    }

    pub fn variant_mut(&mut self, dark: bool) -> &mut Overrides {
        if dark {
            &mut self.dark
        } else {
            &mut self.light
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Variant {
    pub base_preset: String,
    #[serde(default)]
    pub colors: Colors,
    #[serde(default)]
    pub background: Option<Background>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Variants {
    pub light: Option<Variant>,
    pub dark: Option<Variant>,
}

impl Variants {
    pub fn get(&self, dark: bool) -> Option<&Variant> {
        if dark {
            self.dark.as_ref()
        } else {
            self.light.as_ref()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Document {
    pub format: String,
    pub schema_version: u32,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub author: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub license: String,
    #[serde(default)]
    pub asset_licenses: BTreeMap<String, String>,
    pub mode: Mode,
    pub variants: Variants,
}

impl Document {
    pub fn validate(&self) -> Result<()> {
        if self.format != "nieoland-theme" || self.schema_version != 1 {
            return Err("不支持的主题包格式或版本（当前支持版本 1）".into());
        }
        if self.id.is_empty()
            || self.id.len() > 128
            || self.name.trim().is_empty()
            || self.name.len() > 256
            || self.author.len() > 256
            || self.version.len() > 64
            || self.description.len() > 4096
            || self.license.len() > 4096
        {
            return Err("主题名称、标识或元数据长度无效".into());
        }
        for dark in [false, true] {
            let required =
                self.mode == Mode::Auto || self.mode == if dark { Mode::Dark } else { Mode::Light };
            let Some(variant) = self.variants.get(dark) else {
                if required {
                    return Err("主题缺少所需的浅色或深色变体".into());
                }
                continue;
            };
            if !matches!(
                (dark, variant.base_preset.as_str()),
                (true, "dark" | "rouge") | (false, "light" | "sky")
            ) {
                return Err("基础预设与主题变体的浅深模式不一致".into());
            }
            if let Some(background) = &variant.background {
                background.validate()?;
                if background.kind == BackgroundKind::Image
                    && !background.asset.starts_with("assets/")
                {
                    return Err("主题包图片必须位于 assets/ 内".into());
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Installed {
    pub key: String,
    pub document: Document,
}

impl Installed {
    pub fn valid(&self) -> bool {
        safe_key(&self.key) && self.document.validate().is_ok()
    }
}

pub fn safe_key(key: &str) -> bool {
    key.len() == 40 && key.bytes().all(|b| b.is_ascii_hexdigit())
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub selected: Option<Installed>,
    pub overrides: BTreeMap<String, Edits>,
}

impl Appearance {
    pub fn key<'a>(&'a self, legacy: &'a str) -> &'a str {
        self.selected
            .as_ref()
            .filter(|theme| theme.valid())
            .map_or(legacy, |theme| theme.key.as_str())
    }
}
