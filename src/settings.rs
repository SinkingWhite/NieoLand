use crate::geometry::Edge;
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf};

pub const THEMES: [(&str, &str); 5] = [
    ("auto", "跟随背景自动"),
    ("light", "浅色毛玻璃"),
    ("dark", "深色毛玻璃"),
    ("rouge", "胭脂撞色"),
    ("sky", "晴空渐变"),
];
pub const MODES: [(&str, &str); 3] = [
    ("hover", "悬停展开"),
    ("always", "常驻展开"),
    ("never", "长关"),
];

pub const RENDERERS: [(&str, &str); 1] = [("glow", "OpenGL")];

pub const CONTROL_COMPONENTS: [(&str, &str); 13] = [
    ("volume", "系统音量"),
    ("brightness", "屏幕亮度"),
    ("mixer", "应用音量合成器"),
    ("output", "音频输出设备"),
    ("microphone", "麦克风静音"),
    ("dark_mode", "Windows 深色模式"),
    ("power", "电源与电池"),
    ("wifi", "WLAN"),
    ("bluetooth", "蓝牙"),
    ("clash", "Clash 控制"),
    ("sysproxy", "系统代理"),
    ("tun", "TUN 模式"),
    ("screenshot", "截图入口"),
];

#[derive(Deserialize, Serialize)]
#[serde(default)]
pub struct ControlSettings {
    pub hidden: Vec<String>,
    pub positions: std::collections::BTreeMap<String, [f32; 2]>,
    pub order: Vec<String>,
}

impl Default for ControlSettings {
    fn default() -> Self {
        Self {
            hidden: vec!["screenshot".into()],
            positions: Default::default(),
            order: Vec::new(),
        }
    }
}

impl ControlSettings {
    pub fn enabled(&self, key: &str) -> bool {
        !self.hidden.iter().any(|hidden| hidden == key)
    }
    pub fn height(&self) -> f32 {
        390.0
    }
}

#[derive(Deserialize, Serialize)]
#[serde(default)]
pub struct Settings {
    pub island: IslandSettings,
    pub appearance: crate::theme::model::Appearance,
    pub hotkeys: Hotkeys,
    pub weather: WeatherSettings,
    pub launcher: Vec<Launcher>,
    pub stocks: StockSettings,
    pub media: MediaSettings,
    pub translate: TranslateSettings,
    pub learn: LearnSettings,
    pub usage: UsageSettings,
    pub clash: ClashSettings,
    pub controls: ControlSettings,
    #[serde(flatten)]
    rest: serde_json::Map<String, serde_json::Value>,
}

#[derive(Deserialize, Serialize)]
#[serde(default)]
pub struct Hotkeys {
    pub toggle: String,
    pub translate: String,
    pub clipboard: String,
}

impl Default for Hotkeys {
    fn default() -> Self {
        Self {
            toggle: "Ctrl+Alt+I".into(),
            translate: "Ctrl+Alt+J".into(),
            clipboard: "Ctrl+Alt+V".into(),
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(default)]
pub struct IslandSettings {
    pub edge: Edge,
    pub pos: f32,
    pub screen_name: String,
    pub theme: String,
    pub renderer: String,
    pub expand_mode: String,
    pub edge_strip: bool,
    pub passthrough: bool,
    pub exclude_from_capture: bool,
    pub capture_protection: bool,
    pub hover_expand_ms: u64,
    pub collapse_delay_ms: u64,
    pub auto_cycle_s: u64,
    pub compact_view: String,
    pub default_tab: String,
    pub hidden_pages: Vec<String>,
    pub home_music: bool,
    pub home_actions: bool,
    pub compact_message_mode: String,
    pub compact_verification_codes: bool,
    #[serde(flatten)]
    rest: serde_json::Map<String, serde_json::Value>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct WeatherSettings {
    pub province: String,
    pub city: String,
    pub district: String,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub cities: Vec<City>,
    #[serde(flatten)]
    rest: serde_json::Map<String, serde_json::Value>,
}

#[derive(Clone, PartialEq, Deserialize, Serialize)]
pub struct City {
    pub name: String,
    #[serde(default)]
    pub province: String,
    #[serde(default)]
    pub district: String,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
}

#[derive(Deserialize, Serialize)]
#[serde(default)]
pub struct StockSettings {
    pub watchlist: Vec<String>,
    pub pct_alert: f64,
    pub alerts: std::collections::BTreeMap<String, PriceAlert>,
    #[serde(flatten)]
    rest: serde_json::Map<String, serde_json::Value>,
}

#[derive(Deserialize, Serialize)]
pub struct PriceAlert {
    pub above: Option<f64>,
    pub below: Option<f64>,
}

#[derive(Deserialize, Serialize)]
#[serde(default)]
pub struct MediaSettings {
    pub auto_show: bool,
    pub lyrics: bool,
    pub spotify_cookie: String,
    pub lyric_highlight_rgb: Option<[u8; 3]>,
    #[serde(flatten)]
    rest: serde_json::Map<String, serde_json::Value>,
}

impl MediaSettings {
    pub fn lyric_highlight_color(&self, fallback: egui::Color32) -> egui::Color32 {
        self.lyric_highlight_rgb
            .map_or(fallback, |[r, g, b]| egui::Color32::from_rgb(r, g, b))
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct TranslateSettings {
    pub api_key: String,
    pub base_url: String,
    pub model: String,
    pub source_language: String,
    pub target_language: String,
    pub caption_model: String,
    pub caption_source: String,
    pub caption_target: String,
    pub caption_prompt: String,
    #[serde(flatten)]
    rest: serde_json::Map<String, serde_json::Value>,
}

pub const DEFAULT_CAPTION_PROMPT: &str = "你是一名视频字幕译者。将用户提供的{源语言}语音转写翻译成{目标语言}。

忠实传达原意、语气和说话者意图，使用自然流畅的日常表达，避免逐词直译、照搬原文语序和不必要的书面措辞。
保留人名、数字、否定、程度及重要信息，不增添原文没有的内容。
原文可能包含口头重复、自我修正或未完句；按实际内容翻译，不要擅自补全未说出的意思。
只输出当前片段的译文，不解释，不附原文或额外标签。";

#[derive(Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct UsageSettings {
    pub deepseek_enabled: bool,
    pub codex_enabled: bool,
    pub claude_enabled: bool,
    pub gemini_enabled: bool,
    pub cursor_enabled: bool,
    pub kimi_enabled: bool,
    pub glm_enabled: bool,
    pub minimax_enabled: bool,
    pub glm_region: String,
    pub minimax_region: String,
    pub auto_refresh: bool,
    pub refresh_seconds: u64,
    pub show_local_tokens: bool,
}
impl Default for UsageSettings {
    fn default() -> Self {
        Self {
            deepseek_enabled: true,
            codex_enabled: true,
            claude_enabled: true,
            gemini_enabled: true,
            cursor_enabled: true,
            kimi_enabled: true,
            glm_enabled: true,
            minimax_enabled: true,
            glm_region: "cn".into(),
            minimax_region: "cn".into(),
            auto_refresh: true,
            refresh_seconds: 300,
            show_local_tokens: true,
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct LearnSettings {
    pub anki_enabled: bool,
    pub deck: String,
    pub ankiconnect_url: String,
    pub auto_sync: bool,
    pub source: String,
    #[serde(flatten)]
    rest: serde_json::Map<String, serde_json::Value>,
}

impl Default for LearnSettings {
    fn default() -> Self {
        Self {
            anki_enabled: false,
            deck: "NieoLand::生词".into(),
            ankiconnect_url: String::new(),
            auto_sync: false,
            source: String::new(),
            rest: Default::default(),
        }
    }
}

impl LearnSettings {
    pub fn deck(&self) -> &str {
        if self.deck.trim().is_empty() {
            "NieoLand::生词"
        } else {
            &self.deck
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct ClashSettings {
    pub config_dir: String,
    pub proxy_port: u16,
    pub app: String,
}

impl Default for ClashSettings {
    fn default() -> Self {
        Self {
            #[cfg(windows)]
            config_dir: "%APPDATA%/io.github.clash-verge-rev.clash-verge-rev".into(),
            // Linux Clash Verge config dir. TODO: the clash process wrapper
            // (services/clash.rs) is still Windows-only; expand this path
            // when the Linux Clash port lands.
            #[cfg(not(windows))]
            config_dir: "~/.config/clash-verge".into(),
            proxy_port: 7897,
            app: String::new(),
        }
    }
}

#[derive(Deserialize, Serialize)]
pub struct Launcher {
    pub name: String,
    pub path: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            island: IslandSettings::default(),
            appearance: Default::default(),
            hotkeys: Hotkeys::default(),
            weather: WeatherSettings::default(),
            stocks: StockSettings::default(),
            media: MediaSettings::default(),
            translate: TranslateSettings::default(),
            learn: LearnSettings::default(),
            usage: UsageSettings::default(),
            clash: ClashSettings::default(),
            controls: ControlSettings::default(),
            launcher: vec![Launcher {
                #[cfg(windows)]
                name: "文件资源管理器".into(),
                #[cfg(windows)]
                path: "C:/Windows/explorer.exe".into(),
                // Linux: xdg-open opens the file manager (or the default app
                // for a path). The launcher list is user-editable in settings.
                #[cfg(not(windows))]
                name: "文件管理器".into(),
                #[cfg(not(windows))]
                path: "xdg-open".into(),
            }],
            rest: Default::default(),
        }
    }
}

impl Default for IslandSettings {
    fn default() -> Self {
        Self {
            edge: Edge::Top,
            pos: 0.5,
            screen_name: String::new(),
            theme: "auto".into(),
            renderer: "glow".into(),
            expand_mode: "hover".into(),
            edge_strip: false,
            passthrough: false,
            exclude_from_capture: false,
            capture_protection: false,
            hover_expand_ms: 120,
            collapse_delay_ms: 320,
            auto_cycle_s: 30,
            compact_view: "clock".into(),
            default_tab: "home".into(),
            hidden_pages: Vec::new(),
            home_music: true,
            home_actions: true,
            compact_message_mode: "notice".into(),
            compact_verification_codes: true,
            rest: Default::default(),
        }
    }
}

impl Default for WeatherSettings {
    fn default() -> Self {
        Self {
            province: "上海市".into(),
            city: "上海市".into(),
            district: String::new(),
            lat: None,
            lon: None,
            cities: Vec::new(),
            rest: Default::default(),
        }
    }
}

impl Default for StockSettings {
    fn default() -> Self {
        Self {
            watchlist: crate::services::INITIAL_STOCKS.map(str::to_owned).to_vec(),
            pct_alert: 3.0,
            alerts: Default::default(),
            rest: Default::default(),
        }
    }
}

impl Default for MediaSettings {
    fn default() -> Self {
        Self {
            auto_show: true,
            lyrics: true,
            spotify_cookie: String::new(),
            lyric_highlight_rgb: None,
            rest: Default::default(),
        }
    }
}

impl Default for TranslateSettings {
    fn default() -> Self {
        Self {
            api_key: String::new(),
            base_url: "https://api.deepseek.com".into(),
            model: "deepseek-flash".into(),
            source_language: "自动识别".into(),
            target_language: "简体中文".into(),
            caption_model: "sensevoice-small".into(),
            caption_source: "ja".into(),
            caption_target: "简体中文".into(),
            caption_prompt: DEFAULT_CAPTION_PROMPT.into(),
            rest: Default::default(),
        }
    }
}

/// Windows keeps settings, caches and models beside the executable in `data`.
/// Developers can explicitly select an absolute isolated directory for QA.
#[cfg(windows)]
pub fn data_dir() -> PathBuf {
    executable_data_dir(
        &std::env::current_exe().expect("无法定位 NieoLand 安装目录"),
        std::env::var_os("NIEOLAND_DATA_DIR").as_deref(),
    )
}

#[cfg(windows)]
fn executable_data_dir(exe: &std::path::Path, override_dir: Option<&std::ffi::OsStr>) -> PathBuf {
    override_dir
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| {
            exe.parent()
                .expect("NieoLand 程序路径缺少目录")
                .join("data")
        })
}

#[cfg(not(windows))]
pub fn data_dir() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local").join("share"))
        })
        .unwrap_or_else(std::env::temp_dir)
        .join("NieoLand")
}

pub fn config_path() -> PathBuf {
    data_dir().join("config.json")
}

impl Settings {
    fn disk_bytes(&self) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        let mut value = serde_json::to_value(self)?;
        let translate = value["translate"].as_object_mut().ok_or("翻译配置无效")?;
        translate.remove("api_key");
        if !self.translate.api_key.is_empty() {
            #[cfg(windows)]
            {
                use base64::{engine::general_purpose::STANDARD, Engine};
                let sealed = crate::credentials::protect(self.translate.api_key.as_bytes())?;
                translate.insert("api_key_dpapi".into(), STANDARD.encode(sealed).into());
            }
            #[cfg(not(windows))]
            return Err("此系统暂不支持安全保存翻译密钥".into());
        }
        let media = value["media"].as_object_mut().ok_or("音乐配置无效")?;
        let name = "spotify_cookie";
        let envelope = format!("{name}_dpapi");
        media.remove(name);
        // Retain an unreadable envelope, but remove one after a successful
        // decrypt when the user explicitly clears the plaintext field.
        if !self.media.spotify_cookie.is_empty() {
            #[cfg(windows)]
            {
                use base64::{engine::general_purpose::STANDARD, Engine};
                let sealed = crate::credentials::protect(self.media.spotify_cookie.as_bytes())?;
                media.insert(format!("{name}_dpapi"), STANDARD.encode(sealed).into());
            }
            #[cfg(not(windows))]
            return Err("此系统暂不支持安全保存音乐凭据".into());
        } else if !self.media.rest.contains_key(&envelope) {
            media.remove(&envelope);
        }
        Ok(serde_json::to_vec_pretty(&value)?)
    }

    fn from_value(mut value: serde_json::Value) -> Option<Self> {
        value.as_object_mut()?.remove("wechat");
        let mut settings: Self = serde_json::from_value(value).ok()?;
        let envelope = "spotify_cookie_dpapi";
        if settings.media.rest.contains_key(envelope) {
            settings.media.spotify_cookie.clear();
            #[cfg(windows)]
            {
                use base64::{engine::general_purpose::STANDARD, Engine};
                let decoded = settings.media.rest[envelope]
                    .as_str()
                    .and_then(|text| STANDARD.decode(text).ok())
                    .and_then(|bytes| crate::credentials::unprotect(&bytes).ok())
                    .and_then(|bytes| String::from_utf8(bytes).ok());
                if let Some(decoded) = decoded {
                    settings.media.spotify_cookie = decoded;
                    settings.media.rest.remove(envelope);
                }
            }
        }
        if settings.translate.rest.contains_key("api_key_dpapi") {
            // An unreadable encrypted key must not fall back to plaintext or be
            // erased by unrelated settings changes. Keep its envelope on failure.
            settings.translate.api_key.clear();
            #[cfg(windows)]
            {
                use base64::{engine::general_purpose::STANDARD, Engine};
                let key = settings.translate.rest["api_key_dpapi"]
                    .as_str()
                    .and_then(|text| STANDARD.decode(text).ok())
                    .and_then(|bytes| crate::credentials::unprotect(&bytes).ok())
                    .and_then(|bytes| String::from_utf8(bytes).ok());
                if let Some(key) = key {
                    settings.translate.api_key = key;
                    settings.translate.rest.remove("api_key_dpapi");
                }
            }
        }
        Some(settings)
    }

    pub fn load() -> Self {
        let (mut settings, legacy_key) = fs::read(config_path())
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .and_then(|value| {
                let legacy = value["translate"]["api_key"]
                    .as_str()
                    .is_some_and(|key| !key.is_empty())
                    && value["translate"].get("api_key_dpapi").is_none();
                Self::from_value(value).map(|settings| (settings, legacy))
            })
            .unwrap_or_default();
        let previous_appearance = settings.appearance.clone();
        match crate::theme::package::migrate_builtin_overrides(
            &mut settings.appearance,
            &settings.island.theme,
        ) {
            Ok(true) => {
                if let Err(error) = settings.try_save() {
                    settings.appearance = previous_appearance;
                    eprintln!("主题迁移未保存，保留原外观：{error}");
                }
            }
            Ok(false) => {}
            Err(error) => eprintln!("主题迁移未完成，保留原外观：{error}"),
        }
        // Re-saving also migrates legacy plaintext keys to current-user DPAPI.
        if !config_path().exists() || legacy_key {
            Self::save(&settings);
        }
        settings
    }

    pub fn save(&self) {
        let _ = self.save_at(&config_path());
    }

    pub fn try_save(&self) -> Result<(), Box<dyn std::error::Error>> {
        self.save_at(&config_path())
    }

    fn save_at(&self, path: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
        use std::io::Write;
        let data = self.disk_bytes()?;
        fs::create_dir_all(path.parent().ok_or("设置目录无效")?)?;
        // Independent workers may migrate a legacy config at the same time.
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let tmp = path.with_extension(format!("{}-{stamp}.tmp", std::process::id()));
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        let result = (|| -> std::io::Result<()> {
            file.write_all(&data)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&tmp, path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        result.map_err(Into::into)
    }
}

#[cfg(all(test, windows))]
// Fixtures are mutated step by step to exercise state transitions.
#[allow(clippy::field_reassign_with_default)]
mod security_tests {
    use super::*;

    #[test]
    fn installed_and_worker_processes_share_adjacent_data_and_qa_can_isolate_it() {
        let exe = std::path::Path::new(r"C:\Apps\NieoLand\nieoland.exe");
        assert_eq!(
            executable_data_dir(exe, None),
            PathBuf::from(r"C:\Apps\NieoLand\data")
        );
        assert_eq!(
            executable_data_dir(exe, Some(std::ffi::OsStr::new(r"D:\QA\profile"))),
            PathBuf::from(r"D:\QA\profile")
        );
        assert_eq!(
            executable_data_dir(exe, Some(std::ffi::OsStr::new(""))),
            executable_data_dir(exe, None)
        );
        assert_eq!(
            executable_data_dir(exe, Some(std::ffi::OsStr::new("relative"))),
            executable_data_dir(exe, None)
        );
    }

    #[test]
    fn translation_key_is_not_written_as_plaintext() {
        let mut settings = Settings::default();
        settings.translate.api_key = "synthetic-translation-secret".into();
        let bytes = settings.disk_bytes().unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("synthetic-translation-secret"));
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(value["translate"]["api_key"].is_null());
        assert!(value["translate"]["api_key_dpapi"].is_string());
        assert_eq!(
            Settings::from_value(value).unwrap().translate.api_key,
            "synthetic-translation-secret"
        );
    }

    #[test]
    fn music_credentials_are_encrypted_round_trip_and_can_be_cleared() {
        let mut settings = Settings::default();
        settings.media.spotify_cookie = "synthetic-spotify-cookie".into();
        let bytes = settings.disk_bytes().unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("synthetic-"));
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(value["media"]["spotify_cookie"].is_null());
        let mut restored = Settings::from_value(value).unwrap();
        assert_eq!(restored.media.spotify_cookie, settings.media.spotify_cookie);
        restored.media.spotify_cookie.clear();
        let value: serde_json::Value =
            serde_json::from_slice(&restored.disk_bytes().unwrap()).unwrap();
        assert!(value["media"].get("spotify_cookie_dpapi").is_none());
    }

    #[test]
    fn unreadable_music_credentials_survive_unrelated_saves() {
        let settings = Settings::from_value(serde_json::json!({"media": {
            "spotify_cookie": "must-not-fall-back", "spotify_cookie_dpapi": "invalid-envelope"
        }}))
        .unwrap();
        assert!(settings.media.spotify_cookie.is_empty());
        let saved: serde_json::Value =
            serde_json::from_slice(&settings.disk_bytes().unwrap()).unwrap();
        assert_eq!(saved["media"]["spotify_cookie_dpapi"], "invalid-envelope");
        assert!(saved["media"]["spotify_cookie"].is_null());
    }

    #[test]
    fn old_plaintext_music_credentials_migrate_and_can_be_removed() {
        let settings = Settings::from_value(serde_json::json!({"media": {
            "spotify_cookie": "synthetic-legacy-cookie"
        }}))
        .unwrap();
        assert_eq!(settings.media.spotify_cookie, "synthetic-legacy-cookie");
        let value: serde_json::Value =
            serde_json::from_slice(&settings.disk_bytes().unwrap()).unwrap();
        assert!(value["media"]["spotify_cookie"].is_null());
        assert!(value["media"]["spotify_cookie_dpapi"].is_string());
        assert!(!value.to_string().contains("synthetic-legacy"));
        let mut cleared = Settings::from_value(value).unwrap();
        cleared.media.spotify_cookie.clear();
        let value: serde_json::Value =
            serde_json::from_slice(&cleared.disk_bytes().unwrap()).unwrap();
        assert!(value["media"].get("spotify_cookie_dpapi").is_none());
    }

    #[test]
    fn unreadable_key_survives_unrelated_saves_without_plaintext_fallback() {
        let value = serde_json::json!({"translate": {
            "api_key": "must-not-fall-back", "api_key_dpapi": "invalid-envelope",
            "model": "saved-model"
        }});
        let settings = Settings::from_value(value).unwrap();
        assert!(settings.translate.api_key.is_empty());
        assert_eq!(settings.translate.model, "saved-model");
        let saved: serde_json::Value =
            serde_json::from_slice(&settings.disk_bytes().unwrap()).unwrap();
        assert_eq!(saved["translate"]["api_key_dpapi"], "invalid-envelope");
        assert!(saved["translate"]["api_key"].is_null());
    }

    #[test]
    fn legacy_key_is_migrated_and_can_be_cleared_after_unlocking() {
        let settings = Settings::from_value(serde_json::json!({"translate": {
            "api_key": "synthetic-legacy-key"
        }}))
        .unwrap();
        let saved: serde_json::Value =
            serde_json::from_slice(&settings.disk_bytes().unwrap()).unwrap();
        let mut settings = Settings::from_value(saved).unwrap();
        assert_eq!(settings.translate.api_key, "synthetic-legacy-key");
        settings.translate.api_key.clear();
        let saved: serde_json::Value =
            serde_json::from_slice(&settings.disk_bytes().unwrap()).unwrap();
        assert!(saved["translate"].get("api_key_dpapi").is_none());
    }

    #[test]
    fn config_file_is_encrypted_and_can_be_atomically_replaced() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "nieoland-config-security-{}-{stamp}.json",
            std::process::id()
        ));
        let mut settings = Settings::default();
        settings.translate.api_key = "synthetic-disk-key-one".into();
        settings.save_at(&path).unwrap();
        settings.translate.api_key = "synthetic-disk-key-two".into();
        settings.save_at(&path).unwrap();
        let bytes = fs::read(&path).unwrap();
        fs::remove_file(&path).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("synthetic-disk-key"));
        let restored = Settings::from_value(serde_json::from_slice(&bytes).unwrap()).unwrap();
        assert_eq!(restored.translate.api_key, "synthetic-disk-key-two");
    }
}
