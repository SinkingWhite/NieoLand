use crate::settings::WeatherSettings;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs, io,
    path::PathBuf,
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};
#[cfg(windows)]
use windows::{
    Devices::Radios::{Radio, RadioAccessStatus, RadioKind, RadioState},
    Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session,
        GlobalSystemMediaTransportControlsSessionManager as SessionManager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as PlaybackStatus,
    },
    Win32::{
        Devices::Display::{
            DestroyPhysicalMonitors, GetMonitorBrightness, GetNumberOfPhysicalMonitorsFromHMONITOR,
            GetPhysicalMonitorsFromHMONITOR, SetMonitorBrightness, PHYSICAL_MONITOR,
        },
        Foundation::{POINT, SYSTEMTIME},
        Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONEAREST},
        Media::Audio::{
            eMultimedia, eRender, Endpoints::IAudioEndpointVolume, IMMDeviceEnumerator,
            MMDeviceEnumerator,
        },
        System::{
            Com::{
                CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
            },
            SystemInformation::{GetLocalTime, GetSystemTimeAsFileTime},
        },
        UI::Input::KeyboardAndMouse::{
            keybd_event, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VK_MEDIA_NEXT_TRACK,
            VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK,
        },
    },
};

#[cfg(windows)]
pub mod audio_controls;
#[cfg(windows)] // Linux Clash port is a TODO (process lifecycle is Win32); see DECISIONS.md.
pub mod clash;
mod codex;
#[cfg(windows)]
pub mod mail;
mod stock_alerts;
#[cfg(windows)]
pub mod system_controls;
pub mod translation;
pub mod usage;
pub use codex::codex_limits;
pub use stock_alerts::StockAlerts;

pub fn task<T: Send + 'static>(
    wake: impl FnOnce() + Send + 'static,
    job: impl FnOnce() -> T + Send + 'static,
) -> Receiver<T> {
    let (send, recv) = mpsc::sync_channel(1);
    thread::spawn(move || {
        if send.send(job()).is_ok() {
            wake();
        }
    });
    recv
}

#[derive(Serialize, Deserialize)]
pub enum ResidentFetch {
    Weather(WeatherSettings),
    Stocks(Vec<String>),
    Lyrics(String, String, f32),
    LyricsForSource(crate::music_lyrics::Request),
    Notifications,
}

pub fn fetch_for_resident<T: DeserializeOwned>(request: ResidentFetch) -> Option<T> {
    let mut child = Command::new(std::env::current_exe().ok()?)
        .arg("--fetch")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let sent = child
        .stdin
        .take()
        .is_some_and(|pipe| serde_json::to_writer(pipe, &request).is_ok());
    let output = child.wait_with_output().ok()?;
    if sent && output.status.success() {
        serde_json::from_slice(&output.stdout).ok()
    } else {
        None
    }
}

pub fn fetch_in_worker() -> serde_json::Result<()> {
    let request = serde_json::from_reader(io::stdin().lock())?;
    let output = io::stdout().lock();
    match request {
        ResidentFetch::Weather(settings) => {
            let compact =
                forecast(settings).map(|w| (w.current.temperature_2m, w.current.weather_code));
            serde_json::to_writer(output, &compact)
        }
        ResidentFetch::Stocks(symbols) => serde_json::to_writer(output, &quotes(symbols)),
        ResidentFetch::Lyrics(title, artist, duration) => {
            serde_json::to_writer(output, &lyrics(title, artist, duration))
        }
        ResidentFetch::LyricsForSource(request) => {
            let result = crate::music_lyrics::fetch_for_source(&request)
                .map_err(|error| error.label().to_owned());
            serde_json::to_writer(output, &result)
        }
        ResidentFetch::Notifications => serde_json::to_writer(output, &notification_ids()),
    }
}

fn http() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(8)))
        .user_agent("NieoLand/0.1")
        .build()
        .into()
}

#[cfg(windows)]
fn with_com<T>(f: impl FnOnce() -> T) -> T {
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
    let result = f();
    if com {
        unsafe {
            CoUninitialize();
        }
    }
    result
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Weather {
    pub current: Conditions,
    pub hourly: Hours,
    pub daily: Days,
    #[serde(default)]
    pub city: String,
    #[serde(default)]
    pub fetched_at: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Conditions {
    pub time: String,
    pub temperature_2m: f32,
    pub relative_humidity_2m: f32,
    pub apparent_temperature: f32,
    pub weather_code: u16,
    pub wind_speed_10m: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Hours {
    pub time: Vec<String>,
    pub temperature_2m: Vec<Option<f32>>,
    pub weather_code: Vec<Option<u16>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Days {
    pub time: Vec<String>,
    pub temperature_2m_max: Vec<Option<f32>>,
    pub temperature_2m_min: Vec<Option<f32>>,
    pub weather_code: Vec<Option<u16>>,
}

pub fn weather_label(code: u16) -> (&'static str, char) {
    match code {
        0 => ("晴", '\u{e706}'),
        1..=3 => ("多云", '\u{e753}'),
        45 | 48 => ("雾", '\u{e753}'),
        71..=77 | 85 | 86 => ("雪", '\u{e9c8}'),
        95..=99 => ("雷暴", '\u{e945}'),
        _ => ("雨", '\u{e9c4}'),
    }
}

pub fn forecast(settings: WeatherSettings) -> Option<Weather> {
    let cached = cached_forecast(&settings);
    if cached.as_ref().is_some_and(Weather::is_fresh) {
        return cached;
    }
    refresh_forecast(settings).or(cached)
}

fn location_coordinates(settings: &WeatherSettings) -> Option<[f64; 2]> {
    if let (Some(lat), Some(lon)) = (settings.lat, settings.lon) {
        if lat.is_finite() && lon.is_finite() && lat.abs() <= 90.0 && lon.abs() <= 180.0 {
            return Some([lat, lon]);
        }
        return None;
    }
    if let Some(center) = crate::weather_locations::coordinates(settings) {
        return Some(center);
    }
    #[derive(Deserialize)]
    struct Locations {
        #[serde(default)]
        results: Vec<Place>,
    }
    #[derive(Deserialize)]
    struct Place {
        latitude: f64,
        longitude: f64,
        #[serde(default)]
        admin1: String,
        #[serde(default)]
        admin2: String,
    }
    let query = if settings.district.is_empty() {
        crate::weather_locations::city_name(&settings.city)
    } else {
        &settings.district
    };
    let locations: Locations = http()
        .get("https://geocoding-api.open-meteo.com/v1/search")
        .query("name", query)
        .query("count", "100")
        .query("language", "zh")
        .call()
        .ok()?
        .body_mut()
        .read_json()
        .ok()?;
    let place = locations.results.iter().find(|place| {
        (settings.province.is_empty()
            || crate::weather_locations::city_name(&place.admin1).trim_end_matches('省')
                == crate::weather_locations::city_name(&settings.province).trim_end_matches('省'))
            && (settings.district.is_empty()
                || crate::weather_locations::city_name(&place.admin2)
                    == crate::weather_locations::city_name(&settings.city))
    })?;
    Some([place.latitude, place.longitude])
}

pub fn refresh_forecast(settings: WeatherSettings) -> Option<Weather> {
    let [lat, lon] = location_coordinates(&settings)?;
    let agent = http();
    let mut result: Weather = agent
        .get("https://api.open-meteo.com/v1/forecast")
        .query("latitude", lat.to_string())
        .query("longitude", lon.to_string())
        .query(
            "current",
            "temperature_2m,relative_humidity_2m,apparent_temperature,weather_code,wind_speed_10m",
        )
        .query("hourly", "temperature_2m,weather_code")
        .query(
            "daily",
            "weather_code,temperature_2m_max,temperature_2m_min",
        )
        .query("forecast_days", "5")
        .query("timezone", "auto")
        .call()
        .ok()?
        .body_mut()
        .read_json()
        .ok()?;
    result.city = if settings.district.trim().is_empty() {
        settings.city.clone()
    } else {
        format!("{} {}", settings.city, settings.district)
    };
    result.fetched_at = chrono::Utc::now().timestamp().max(0) as u64;
    store_weather_cache(&settings, &result);
    Some(result)
}

impl Weather {
    pub fn is_fresh(&self) -> bool {
        let now = chrono::Utc::now().timestamp().max(0) as u64;
        self.fetched_at > 0 && self.fetched_at <= now && now - self.fetched_at < 15 * 60
    }
}

pub fn weather_cache_key(settings: &WeatherSettings) -> String {
    serde_json::to_string(&(
        &settings.province,
        &settings.city,
        &settings.district,
        settings.lat,
        settings.lon,
    ))
    .expect("weather location is serializable")
}

fn weather_cache_path(settings: &WeatherSettings) -> PathBuf {
    use sha1::{Digest, Sha1};
    let digest = Sha1::digest(weather_cache_key(settings).as_bytes());
    crate::settings::data_dir()
        .join("weather-cache")
        .join(format!("{digest:x}.json"))
}

pub fn cached_forecast(settings: &WeatherSettings) -> Option<Weather> {
    fs::read(weather_cache_path(settings))
        .ok()
        .and_then(|data| serde_json::from_slice(&data).ok())
}

fn store_weather_cache(settings: &WeatherSettings, forecast: &Weather) {
    let path = weather_cache_path(settings);
    let Some(directory) = path.parent() else {
        return;
    };
    let Ok(data) = serde_json::to_vec(forecast) else {
        return;
    };
    if fs::create_dir_all(directory).is_err() {
        return;
    }
    let temporary = path.with_extension(format!(
        "{}.{}.tmp",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    if fs::write(&temporary, data).is_ok() && fs::rename(&temporary, &path).is_err() {
        let _ = fs::remove_file(temporary);
    }
}

#[cfg(test)]
mod weather_tests {
    use super::*;

    fn sample() -> Weather {
        serde_json::from_value(serde_json::json!({
            "current": {"time":"2026-11-26T12:00", "temperature_2m":12.0,
                "relative_humidity_2m":50.0, "apparent_temperature":11.0,
                "weather_code":0, "wind_speed_10m":8.0},
            "hourly":{"time":[], "temperature_2m":[], "weather_code":[]},
            "daily":{"time":[], "temperature_2m_max":[], "temperature_2m_min":[], "weather_code":[]},
            "city":"杭州市 西湖区", "fetched_at":chrono::Utc::now().timestamp()
        })).unwrap()
    }

    #[test]
    fn weather_cache_preserves_location_and_freshness() {
        let weather = sample();
        let cached: Weather =
            serde_json::from_slice(&serde_json::to_vec(&weather).unwrap()).unwrap();
        assert_eq!(cached.city, "杭州市 西湖区");
        assert_eq!(cached.fetched_at, weather.fetched_at);
        assert!(cached.is_fresh());
    }

    #[test]
    fn stale_and_future_cache_entries_are_refreshed() {
        let mut weather = sample();
        weather.fetched_at -= 16 * 60;
        assert!(!weather.is_fresh());
        weather.fetched_at = chrono::Utc::now().timestamp() as u64 + 3600;
        assert!(!weather.is_fresh());
        weather.fetched_at = 0;
        assert!(!weather.is_fresh());
    }

    #[test]
    fn changing_coordinates_cannot_reuse_another_locations_weather() {
        let mut settings = WeatherSettings::default();
        let city = weather_cache_key(&settings);
        settings.lat = Some(31.2);
        settings.lon = Some(121.4);
        let first = weather_cache_key(&settings);
        settings.lon = Some(121.5);
        let second = weather_cache_key(&settings);
        assert_ne!(city, first);
        assert_ne!(first, second);
    }
}

pub const INITIAL_STOCKS: [&str; 7] = [
    "sh000001", "sz399001", "sz399006", "hk00700", "usAAPL", "usNVDA", "usQQQ",
];

#[derive(Debug, Serialize, Deserialize)]
pub struct Quote {
    pub code: String,
    pub name: String,
    pub price: f64,
    pub percent: f64,
}

pub fn quotes(codes: Vec<String>) -> Vec<Quote> {
    let list = codes
        .into_iter()
        .filter(|symbol| {
            !symbol.is_empty()
                && symbol
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'.')
        })
        .collect::<Vec<_>>()
        .join(",");
    let url = format!("https://qt.gtimg.cn/q={list}");
    let Ok(mut response) = http()
        .get(&url)
        .header("Referer", "https://gu.qq.com/")
        .call()
    else {
        return Vec::new();
    };
    let Ok(bytes) = response
        .body_mut()
        .with_config()
        .limit(250_000)
        .read_to_vec()
    else {
        return Vec::new();
    };
    let (content, _, _) = encoding_rs::GBK.decode(&bytes);
    content
        .split(';')
        .filter_map(|line| {
            let (code, data) = line.split_once("=\"")?;
            let fields: Vec<_> = data.split('~').collect();
            Some(Quote {
                code: code.trim().strip_prefix("v_")?.into(),
                name: (*fields.get(1)?).into(),
                price: fields.get(3)?.parse().ok()?,
                percent: fields.get(32)?.parse().ok()?,
            })
        })
        .collect()
}

pub fn stock_search(query: String) -> Vec<(String, String)> {
    let Ok(mut response) = http()
        .get("https://smartbox.gtimg.cn/s3/")
        .query("t", "all")
        .query("q", query)
        .call()
    else {
        return Vec::new();
    };
    let Ok(bytes) = response
        .body_mut()
        .with_config()
        .limit(100_000)
        .read_to_vec()
    else {
        return Vec::new();
    };
    let (raw, _, _) = encoding_rs::GBK.decode(&bytes);
    raw.split_once('"')
        .and_then(|(_, tail)| tail.split_once('"'))
        .map_or_else(Vec::new, |(entries, _)| {
            entries
                .split('^')
                .filter_map(|entry| {
                    let mut fields = entry.split('~');
                    let market = fields.next()?;
                    if !["sh", "sz", "hk", "us", "bj"].contains(&market) {
                        return None;
                    }
                    let symbol = fields.next()?;
                    let symbol = if market == "us" {
                        symbol.split('.').next()?.to_ascii_uppercase()
                    } else {
                        symbol.to_owned()
                    };
                    let name = fields.next()?;
                    Some((format!("{market}{symbol}"), name.into()))
                })
                .take(12)
                .collect()
        })
}

pub fn stock_chart(code: String) -> Vec<f32> {
    let Ok(mut response) = http()
        .get("https://web.ifzq.gtimg.cn/appstock/app/minute")
        .query("code", &code)
        .call()
    else {
        return Vec::new();
    };
    let Ok(json) = response.body_mut().read_json::<Value>() else {
        return Vec::new();
    };
    json["data"][&code]["data"]["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            row.as_str()?
                .split_ascii_whitespace()
                .nth(1)?
                .parse::<f32>()
                .ok()
        })
        .collect()
}

#[derive(Clone, Debug)]
pub struct Track {
    pub song_id: Option<u64>,
    pub timeline_known: bool,
    pub cover_url: String,
    pub source: String,
    pub cover: Option<std::sync::Arc<String>>,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub can_seek: bool,
    pub playing: bool,
    pub elapsed: f32,
    pub duration: f32,
    pub playback_rate: f32,
    sampled: Instant,
}

impl Track {
    /// Build a track from externally sampled values (MPRIS on Linux).
    pub fn new(title: String, artist: String, playing: bool, elapsed: f32, duration: f32) -> Self {
        Self {
            song_id: None,
            timeline_known: true,
            cover_url: String::new(),
            source: String::new(),
            cover: None,
            title,
            artist,
            album: String::new(),
            album_artist: String::new(),
            can_seek: false,
            playing,
            elapsed: if elapsed.is_finite() {
                elapsed.max(0.0)
            } else {
                0.0
            },
            duration: if duration.is_finite() {
                duration.max(0.0)
            } else {
                0.0
            },
            playback_rate: 1.0,
            sampled: Instant::now(),
        }
    }

    pub fn position(&self) -> f32 {
        let position = self.elapsed
            + if self.playing {
                if self.timeline_known {
                    self.sampled.elapsed().as_secs_f32() * self.playback_rate
                } else {
                    0.0
                }
            } else {
                0.0
            };
        if self.duration > 0.0 {
            position.min(self.duration)
        } else {
            position
        }
    }
}

#[derive(Clone, Copy)]
pub enum MediaAction {
    Prev,
    Play,
    Next,
    Seek(f32),
}

#[cfg(windows)]
pub struct Media {
    commands: mpsc::Sender<MediaAction>,
    pub updates: Receiver<Option<Track>>,
}

#[cfg(windows)]
pub(crate) fn active_session(manager: &Option<SessionManager>) -> Option<Session> {
    let manager = manager.as_ref()?;
    let current = manager.GetCurrentSession().ok();
    manager
        .GetSessions()
        .ok()
        .and_then(|sessions| {
            sessions.into_iter().max_by_key(|session| {
                let source = session
                    .SourceAppUserModelId()
                    .map(|id| id.to_string_lossy())
                    .unwrap_or_default();
                let playing = session
                    .GetPlaybackInfo()
                    .ok()
                    .and_then(|info| info.PlaybackStatus().ok())
                    == Some(PlaybackStatus::Playing);
                session_priority(&source, playing, current.as_ref() == Some(session))
            })
        })
        .or(current)
}

pub(crate) fn session_priority(source: &str, playing: bool, current: bool) -> (bool, bool, bool) {
    (
        playing,
        playing && crate::music_lyrics::player_for_source(source).is_some(),
        current,
    )
}

#[cfg(windows)]
pub(crate) fn track(session: Session) -> Option<Track> {
    let properties = crate::media_artwork::wait(session.TryGetMediaPropertiesAsync().ok()?)?;
    let title = properties.Title().ok()?.to_string_lossy();
    if title.is_empty() {
        return None;
    }
    let playback = session.GetPlaybackInfo().ok()?;
    let playing = playback.PlaybackStatus().ok()? == PlaybackStatus::Playing;
    let timeline = session.GetTimelineProperties().ok();
    let start = timeline
        .as_ref()
        .and_then(|t| t.StartTime().ok())
        .map_or(0, |t| t.Duration);
    let offset = timeline
        .as_ref()
        .and_then(|t| t.Position().ok())
        .map_or(0, |t| t.Duration.saturating_sub(start));
    let end = timeline
        .as_ref()
        .and_then(|t| t.EndTime().ok())
        .map_or(0, |t| t.Duration.saturating_sub(start));
    let rate = playback
        .PlaybackRate()
        .ok()
        .and_then(|rate| rate.Value().ok())
        .map(|rate| rate as f32)
        .filter(|rate| rate.is_finite() && *rate >= 0.0)
        .unwrap_or(1.0);
    let mut elapsed = (offset as f64 / 10_000_000.0).max(0.0);
    let updated = timeline
        .as_ref()
        .and_then(|t| t.LastUpdatedTime().ok())
        .map(|time| time.UniversalTime);
    if playing {
        if let Some(updated) = updated {
            let now = unsafe { GetSystemTimeAsFileTime() };
            let ticks = ((now.dwHighDateTime as i64) << 32) | now.dwLowDateTime as i64;
            let lag = (ticks - updated) as f64 / 10_000_000.0;
            if (0.0..86_400.0).contains(&lag) {
                elapsed += lag * rate as f64;
            }
        }
    }
    let mut track = Track::new(
        title,
        properties.Artist().ok()?.to_string_lossy(),
        playing,
        elapsed as f32,
        (end as f64 / 10_000_000.0) as f32,
    );
    track.timeline_known = offset > 0 || end > 0;
    track.source = session
        .SourceAppUserModelId()
        .ok()
        .map(|id| id.to_string_lossy())
        .unwrap_or_default();
    track.album = properties
        .AlbumTitle()
        .map(|s| s.to_string_lossy())
        .unwrap_or_default();
    track.album_artist = properties
        .AlbumArtist()
        .map(|s| s.to_string_lossy())
        .unwrap_or_default();
    track.can_seek = playback
        .Controls()
        .and_then(|c| c.IsPlaybackPositionEnabled())
        .unwrap_or(false);
    track.playback_rate = rate;
    Some(track)
}

#[cfg(windows)]
fn media_key(action: MediaAction) {
    let key = match action {
        MediaAction::Prev => VK_MEDIA_PREV_TRACK,
        MediaAction::Play => VK_MEDIA_PLAY_PAUSE,
        MediaAction::Next => VK_MEDIA_NEXT_TRACK,
        MediaAction::Seek(_) => return,
    };
    unsafe {
        keybd_event(key.0 as u8, 0, KEYBD_EVENT_FLAGS(0), 0);
        keybd_event(key.0 as u8, 0, KEYEVENTF_KEYUP, 0);
    }
}

#[cfg(windows)]
pub(crate) fn media_command(session: Option<Session>, action: MediaAction) {
    let success = session.is_some_and(|session| media_command_to(session, action));
    if !success {
        media_key(action);
    }
}

#[cfg(windows)]
pub(crate) fn media_command_to(session: Session, action: MediaAction) -> bool {
    (|| {
        let operation = match action {
            MediaAction::Prev => session.TrySkipPreviousAsync(),
            MediaAction::Play => session.TryTogglePlayPauseAsync(),
            MediaAction::Next => session.TrySkipNextAsync(),
            MediaAction::Seek(seconds) => {
                if !seconds.is_finite()
                    || !session
                        .GetPlaybackInfo()
                        .ok()?
                        .Controls()
                        .ok()?
                        .IsPlaybackPositionEnabled()
                        .ok()?
                {
                    return None;
                }
                let timeline = session.GetTimelineProperties().ok()?;
                let start = timeline.StartTime().ok()?.Duration;
                let end = timeline.EndTime().ok()?.Duration.max(start);
                let position =
                    start.saturating_add((seconds.max(0.0) as f64 * 10_000_000.0) as i64);
                session.TryChangePlaybackPositionAsync(position.clamp(start, end))
            }
        }
        .ok()?;
        crate::media_artwork::wait(operation)
    })()
    .unwrap_or(false)
}

#[cfg(windows)]
impl Media {
    pub fn new(wake: impl Fn() + Send + 'static) -> Self {
        let (commands, recv) = mpsc::channel();
        let (send, updates) = mpsc::channel();
        thread::spawn(move || {
            let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
            let manager = SessionManager::RequestAsync()
                .ok()
                .and_then(|operation| operation.get().ok());
            let mut last: Option<Track> = None;
            let mut first = true;
            loop {
                let current = active_session(&manager).and_then(track);
                let changed = match (&last, &current) {
                    (Some(a), Some(b)) => {
                        a.title != b.title
                            || a.artist != b.artist
                            || a.playing != b.playing
                            || a.duration != b.duration
                            || (a.elapsed - b.elapsed).abs() > 1.0
                    }
                    _ => last.is_some() != current.is_some(),
                };
                if first || changed {
                    if send.send(current.clone()).is_err() {
                        break;
                    }
                    wake();
                    last = current;
                    first = false;
                }
                match recv.recv_timeout(Duration::from_secs(2)) {
                    Ok(action) => media_command(active_session(&manager), action),
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
            drop(manager);
            if com {
                unsafe {
                    CoUninitialize();
                }
            }
        });
        Self { commands, updates }
    }

    pub fn control(&self, action: MediaAction) {
        let _ = self.commands.send(action);
    }
}

pub use crate::music_lyrics::Lyrics;

pub fn lyrics(title: String, artist: String, duration: f32) -> Option<Lyrics> {
    crate::music_lyrics::fetch(&title, &artist, duration as f64).ok()
}

#[cfg(windows)]
pub fn with_audio<T>(
    f: impl FnOnce(IAudioEndpointVolume) -> windows::core::Result<T>,
) -> Option<T> {
    unsafe {
        let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let result = (|| {
            let audio: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = audio.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
            f(device.Activate(CLSCTX_ALL, None)?)
        })()
        .ok();
        if com {
            CoUninitialize();
        }
        result
    }
}

#[cfg(windows)]
pub fn audio() -> (f32, bool) {
    with_audio(|device| unsafe {
        Ok((
            device.GetMasterVolumeLevelScalar()?,
            device.GetMute()?.as_bool(),
        ))
    })
    .unwrap_or((0.0, false))
}

#[cfg(windows)]
pub fn set_volume(value: f32) {
    let _ =
        with_audio(|device| unsafe { device.SetMasterVolumeLevelScalar(value, std::ptr::null()) });
}

#[cfg(windows)]
pub fn toggle_mute() {
    let _ = with_audio(|device| unsafe {
        device.SetMute(!device.GetMute()?.as_bool(), std::ptr::null())
    });
}

#[cfg(windows)]
pub fn brightness(point: (i32, i32), change: Option<f32>) -> Option<f32> {
    unsafe {
        let handle = MonitorFromPoint(
            POINT {
                x: point.0,
                y: point.1,
            },
            MONITOR_DEFAULTTONEAREST,
        );
        let mut count = 0;
        GetNumberOfPhysicalMonitorsFromHMONITOR(handle, &mut count).ok()?;
        let mut monitors = vec![PHYSICAL_MONITOR::default(); count as usize];
        GetPhysicalMonitorsFromHMONITOR(handle, &mut monitors).ok()?;
        let result = monitors.iter().find_map(|monitor| {
            let handle = monitor.hPhysicalMonitor;
            let (mut min, mut current, mut max) = (0, 0, 0);
            if GetMonitorBrightness(handle, &mut min, &mut current, &mut max) == 0 || max <= min {
                return None;
            }
            if let Some(value) = change {
                if !value.is_finite() {
                    return None;
                }
                let new = min + ((max - min) as f32 * value.clamp(0.0, 1.0)).round() as u32;
                if SetMonitorBrightness(handle, new) == 0 {
                    return None;
                }
                current = new;
            }
            Some((current.saturating_sub(min)) as f32 / (max - min) as f32)
        });
        let _ = DestroyPhysicalMonitors(&monitors);
        result
    }
}

#[cfg(windows)]
pub fn radio_state() -> [Option<bool>; 2] {
    with_com(|| {
        let mut states = [None; 2];
        if let Ok(radios) = Radio::GetRadiosAsync().and_then(|op| op.get()) {
            for radio in radios {
                let slot = match radio.Kind().ok() {
                    Some(RadioKind::WiFi) => 0,
                    Some(RadioKind::Bluetooth) => 1,
                    _ => continue,
                };
                if let Ok(state) = radio.State() {
                    states[slot] = Some(state == RadioState::On || states[slot] == Some(true));
                }
            }
        }
        states
    })
}

#[cfg(windows)]
pub fn set_radio(index: usize, target: bool) -> bool {
    with_com(|| {
        let kind = if index == 0 {
            RadioKind::WiFi
        } else {
            RadioKind::Bluetooth
        };
        let state = if target {
            RadioState::On
        } else {
            RadioState::Off
        };
        Radio::GetRadiosAsync()
            .and_then(|op| op.get())
            .ok()
            .is_some_and(|radios| {
                radios
                    .into_iter()
                    .filter(|radio| radio.Kind().ok() == Some(kind))
                    .any(|radio| {
                        radio.SetStateAsync(state).and_then(|op| op.get()).ok()
                            == Some(RadioAccessStatus::Allowed)
                    })
            })
    })
}

// Non-Windows device controls report unsupported.
#[cfg(not(windows))]
pub fn audio() -> (f32, bool) {
    // TODO: volume/mute via PipeWire/PulseAudio.
    (0.0, false)
}

#[cfg(not(windows))]
pub fn set_volume(_value: f32) {
    // TODO: volume via PipeWire/PulseAudio (see audio()).
}

#[cfg(not(windows))]
pub fn toggle_mute() {
    // TODO: mute via PipeWire/PulseAudio (see audio()).
}

#[cfg(not(windows))]
pub fn brightness(_point: (i32, i32), _change: Option<f32>) -> Option<f32> {
    // TODO: brightness via D-Bus (UPower / desktop settings) or sysfs.
    None
}

#[cfg(not(windows))]
pub fn radio_state() -> [Option<bool>; 2] {
    // TODO: Wi-Fi/Bluetooth state via NetworkManager / rfkill over D-Bus.
    [None, None]
}

#[cfg(not(windows))]
pub fn set_radio(_index: usize, _target: bool) -> bool {
    // TODO: see radio_state().
    false
}

#[derive(Deserialize, Serialize, Default)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
}

impl Usage {
    fn path() -> PathBuf {
        crate::settings::data_dir().join("usage.json")
    }

    pub fn read() -> Self {
        fs::read(Self::path())
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default()
    }

    fn add(input: u64, output: u64) {
        Self::add_at(&Self::path(), input, output);
    }

    fn add_at(path: &std::path::Path, input: u64, output: u64) {
        let Ok(lock) = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(path.with_extension("lock"))
        else {
            return;
        };
        if lock.lock().is_err() {
            return;
        }
        let mut usage: Self = fs::read(path)
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default();
        usage.input = usage.input.saturating_add(input);
        usage.output = usage.output.saturating_add(output);
        if let Ok(data) = serde_json::to_vec(&usage) {
            let _ = fs::write(path, data);
        }
    }
}

pub fn translate(
    settings: crate::settings::TranslateSettings,
    text: String,
) -> Result<String, String> {
    if settings.api_key.trim().is_empty() {
        return Err("未配置 DeepSeek API Key".into());
    }
    let url = translation::endpoint(&settings.base_url)?;
    let client: ureq::Agent = ureq::Agent::config_builder()
        .max_redirects(0)
        .timeout_global(Some(std::time::Duration::from_secs(30)))
        .build()
        .into();
    let result: Value = client
        .post(&url)
        .header("Authorization", format!("Bearer {}", settings.api_key))
        .send_json(serde_json::json!({
            "model": settings.model,
            "messages": [
                { "role": "system", "content": "将下列日语翻译成简体中文，仅输出译文。" },
                { "role": "user", "content": text }
            ]
        }))
        .map_err(|_| "翻译失败".to_owned())?
        .body_mut()
        .read_json()
        .map_err(|_| "翻译失败".to_owned())?;
    if let (Some(input), Some(output)) = (
        result["usage"]["prompt_tokens"].as_u64(),
        result["usage"]["completion_tokens"].as_u64(),
    ) {
        Usage::add(input, output);
    }
    result["choices"][0]["message"]["content"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "翻译失败".into())
}

pub fn latest_codex_tokens() -> Option<u64> {
    use std::io::{BufRead, BufReader};
    let root = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(|root| PathBuf::from(root).join(".codex")))
        .or_else(|| std::env::var_os("HOME").map(|root| PathBuf::from(root).join(".codex")))?
        .join("sessions");
    let mut folders = vec![root];
    let mut recent = None;
    while let Some(folder) = folders.pop() {
        for file in fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = file.path();
            if file.file_type().is_ok_and(|entry| entry.is_dir()) {
                folders.push(path);
            } else if path.extension().is_some_and(|ext| ext == "jsonl") {
                if let Ok(modified) = file.metadata().and_then(|meta| meta.modified()) {
                    if recent.as_ref().is_none_or(|(time, _)| modified > *time) {
                        recent = Some((modified, path));
                    }
                }
            }
        }
    }
    let mut result = None;
    let file = fs::File::open(recent?.1).ok()?;
    for line in BufReader::new(file)
        .lines()
        .map_while(Result::ok)
        .filter(|line| line.contains("\"token_count\""))
    {
        if let Ok(row) = serde_json::from_str::<Value>(&line) {
            result = row["payload"]["info"]["total_token_usage"]["total_tokens"]
                .as_u64()
                .or(result);
        }
    }
    result
}

#[cfg(not(windows))]
pub fn time_text() -> String {
    // Local wall-clock time via libc (respects TZ / /etc/localtime).
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&now, &mut tm).is_null() {
            return "00:00".into();
        }
        format!("{:02}:{:02}", tm.tm_hour, tm.tm_min)
    }
}

#[cfg(windows)]
pub fn time_text() -> String {
    let SYSTEMTIME { wHour, wMinute, .. } = unsafe { GetLocalTime() };
    format!("{wHour:02}:{wMinute:02}")
}

/// Minimal civil-time fields, shared by both platforms. Replaces the Win32
/// SYSTEMTIME the market clock used to carry, so the market-session logic
/// stays identical on Linux.
#[derive(Clone, Copy, Default)]
pub struct CivilTime {
    pub year: u16,
    pub month: u16,
    pub day: u16,
    /// 0 = Sunday, like SYSTEMTIME's wDayOfWeek.
    pub weekday: u16,
    pub hour: u16,
    pub minute: u16,
}

/// Epoch seconds to civil time (Howard Hinnant's civil-from-days algorithm).
fn civil_from_epoch(secs: u64) -> CivilTime {
    let days = (secs / 86_400) as i64;
    let secs_of_day = secs % 86_400;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u16;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u16;
    let year = if month <= 2 { y + 1 } else { y } as u16;
    // 1970-01-01 was a Thursday; weekday 0 = Sunday.
    let weekday = (days + 4).rem_euclid(7) as u16;
    CivilTime {
        year,
        month,
        day,
        weekday,
        hour: (secs_of_day / 3600) as u16,
        minute: ((secs_of_day % 3600) / 60) as u16,
    }
}

pub fn stock_market_status(market: usize) -> &'static str {
    exchange_clock(8).map_or("", |now| stock_market_status_at(market, now))
}

fn exchange_clock(utc_offset_hours: u64) -> Option<CivilTime> {
    // The original displays exchange hours against Beijing time all year.
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs()
        .checked_add(utc_offset_hours * 3600)?;
    Some(civil_from_epoch(secs))
}

fn stock_market_status_at(market: usize, now: CivilTime) -> &'static str {
    let weekday = (now.weekday + 6) % 7;
    let hhmm = now.hour * 100 + now.minute;
    if market == 2 {
        let first_weekday = (now.weekday + 7 - (now.day - 1) % 7) % 7;
        let first_sunday = 1 + (7 - first_weekday) % 7;
        let daylight_time = match now.month {
            3 => now.day > first_sunday + 7,
            4..=10 => true,
            11 => now.day <= first_sunday,
            _ => false,
        };
        let (open, close) = if daylight_time {
            (2130, 400)
        } else {
            (2230, 500)
        };
        if hhmm >= open {
            return if weekday < 5 { "交易中" } else { "休市" };
        }
        if hhmm < close {
            return if (1..=5).contains(&weekday) {
                "交易中"
            } else {
                "休市"
            };
        }
        return "已收盘";
    }
    if weekday >= 5 {
        return "休市";
    }
    let (lunch, close) = if market == 1 {
        (1200, 1600)
    } else {
        (1130, 1500)
    };
    match hhmm {
        915..=929 if market == 0 => "集合竞价",
        930.. if hhmm < lunch || (1300..close).contains(&hhmm) => "交易中",
        1130..=1259 if hhmm >= lunch => "午间休市",
        _ => "已收盘",
    }
}

#[cfg(test)]
mod market_tests {
    use super::*;

    #[test]
    fn markets_follow_beijing_sessions_and_us_daylight_time() {
        let monday = CivilTime {
            month: 3,
            day: 9,
            weekday: 1,
            hour: 11,
            minute: 45,
            ..Default::default()
        };
        assert_eq!(stock_market_status_at(0, monday), "午间休市");
        assert_eq!(stock_market_status_at(1, monday), "交易中");
        let evening = CivilTime { hour: 21, ..monday };
        assert_eq!(stock_market_status_at(2, evening), "交易中");
        assert_eq!(
            stock_market_status_at(
                2,
                CivilTime {
                    month: 11,
                    ..evening
                }
            ),
            "已收盘"
        );
    }
}

#[cfg(windows)]
fn notification_ids() -> Option<Vec<(u32, usize)>> {
    notification_snapshot().map(|items| {
        items
            .into_iter()
            .map(|item| (item.id, item.group))
            .collect()
    })
}

#[cfg(windows)]
pub(crate) fn notification_snapshot() -> Option<Vec<crate::notification_feed::SystemNotice>> {
    use windows::UI::Notifications::{
        Management::{UserNotificationListener, UserNotificationListenerAccessStatus},
        NotificationKinds,
    };
    with_com(|| {
        let listener = UserNotificationListener::Current().ok()?;
        if listener.GetAccessStatus().ok()? != UserNotificationListenerAccessStatus::Allowed {
            return None;
        }
        let notifications = listener
            .GetNotificationsAsync(NotificationKinds::Toast)
            .ok()?
            .get()
            .ok()?;
        Some(
            notifications
                .into_iter()
                .filter_map(|toast| {
                    let app = toast.AppInfo().ok()?;
                    let identifier = app
                        .AppUserModelId()
                        .ok()?
                        .to_string_lossy()
                        .to_ascii_lowercase();
                    let group = if identifier.contains("weixin") || identifier.contains("wechat") {
                        1
                    } else if identifier.contains("thunderbird") {
                        2
                    } else if identifier == "qq"
                        || identifier.contains("tencent.qq")
                        || identifier.contains("tencentqq")
                    {
                        0
                    } else {
                        return None;
                    };
                    let text: Vec<String> = toast
                        .Notification()
                        .ok()
                        .and_then(|notification| notification.Visual().ok())
                        .and_then(|visual| {
                            visual
                                .GetBinding(&windows::core::HSTRING::from("ToastGeneric"))
                                .ok()
                        })
                        .and_then(|binding| binding.GetTextElements().ok())
                        .map(|elements| {
                            elements
                                .into_iter()
                                .filter_map(|element| {
                                    element.Text().ok().map(|text| text.to_string_lossy())
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    Some(crate::notification_feed::SystemNotice {
                        id: toast.Id().ok()?,
                        group,
                        title: text.first().cloned().unwrap_or_default(),
                        body: text.iter().skip(1).cloned().collect::<Vec<_>>().join("\n"),
                    })
                })
                .collect(),
        )
    })
}

// Linux has no standard notification-history API (unlike WinRT's
// UserNotificationListener). Live capture via a D-Bus monitor is a TODO;
// until then the messages page only shows the persisted notices.json.
#[cfg(not(windows))]
fn notification_ids() -> Option<Vec<(u32, usize)>> {
    None
}

#[cfg(test)]
mod usage_concurrency_tests {
    use super::*;
    #[test]
    fn concurrent_subtitle_translations_keep_all_token_counts() {
        let root = std::env::temp_dir().join(format!(
            "nieoland-usage-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("usage.json");
        let workers: Vec<_> = (0..4)
            .map(|_| {
                let path = path.clone();
                std::thread::spawn(move || {
                    for _ in 0..20 {
                        Usage::add_at(&path, 1, 2);
                    }
                })
            })
            .collect();
        for worker in workers {
            worker.join().unwrap();
        }
        let usage: Usage = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(usage.input, 80);
        assert_eq!(usage.output, 160);
        fs::remove_file(path).unwrap();
        fs::remove_file(root.join("usage.lock")).unwrap();
        fs::remove_dir(root).unwrap();
    }
}

#[cfg(test)]
mod playback_tests {
    use super::*;

    #[test]
    fn active_music_beats_stale_sessions_and_paused_playback_keeps_current_session() {
        assert!(
            session_priority("Spotify.exe", true, false)
                > session_priority("cloudmusic.exe", false, true)
        );
        assert!(
            session_priority("QQMusic.exe", true, false)
                > session_priority("chrome.exe", true, true)
        );
        assert!(
            session_priority("chrome.exe", false, true)
                > session_priority("cloudmusic.exe", false, false)
        );
    }

    #[test]
    fn position_respects_pause_rate_unknown_timeline_and_duration() {
        let mut track = Track::new("Track".into(), "Artist".into(), true, 10.0, 100.0);
        track.sampled = Instant::now() - Duration::from_secs(2);
        track.playback_rate = 2.0;
        assert!((track.position() - 14.0).abs() < 0.1);
        track.playing = false;
        assert_eq!(track.position(), 10.0);
        track.playing = true;
        track.timeline_known = false;
        assert_eq!(track.position(), 10.0);
        track.timeline_known = true;
        track.duration = 12.0;
        assert_eq!(track.position(), 12.0);
        let invalid = Track::new("".into(), "".into(), false, f32::NAN, f32::INFINITY);
        assert_eq!(invalid.position(), 0.0);
        assert_eq!(invalid.duration, 0.0);
    }
}
