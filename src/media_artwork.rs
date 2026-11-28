// Adapted from Daozai 0615f197, src/smtc.rs and src/cover_search.rs.
// Copyright (c) 2026 小唐的Token and Daozai contributors. MIT; assets/daozai.LICENSE.
//! One artwork worker: late thumbnail retries, then matching online cover fallback.
use base64::{engine::general_purpose::STANDARD, Engine};
use std::{
    io::{Cursor, Read},
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};
use windows::Media::Control::GlobalSystemMediaTransportControlsSession as Session;

type Request = (String, Session, String, String, f32, String, bool);

pub struct Artwork {
    requests: mpsc::Sender<Request>,
    results: mpsc::Receiver<(String, Option<String>)>,
    key: String,
    cover: Option<Arc<String>>,
    pending: bool,
    changed: Instant,
    retry: Instant,
    online_attempts: u8,
    previous_cover: Option<Arc<String>>,
}

impl Artwork {
    pub fn new() -> Self {
        let (requests, receive) = mpsc::channel::<Request>();
        let (send, results) = mpsc::channel();
        std::thread::spawn(move || {
            use windows::Win32::System::Com::{
                CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED,
            };
            let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
            while let Ok((key, session, title, artist, duration, native_url, online)) =
                receive.recv()
            {
                // A song-specific URL is authoritative. SMTC may still expose
                // the old thumbnail under the new metadata for several seconds.
                let image = if !native_url.is_empty() {
                    download_cover(&native_url)
                } else {
                    read_thumbnail(&session, &title, &artist)
                        .and_then(|bytes| thumbnail_png(&bytes))
                }
                .or_else(|| online.then(|| search(&title, &artist, duration)).flatten());
                if send.send((key, image)).is_err() {
                    break;
                }
            }
            if initialized {
                unsafe {
                    CoUninitialize();
                }
            }
        });
        let now = Instant::now();
        Self {
            requests,
            results,
            key: String::new(),
            cover: None,
            pending: false,
            changed: now,
            retry: now,
            online_attempts: 0,
            previous_cover: None,
        }
    }

    pub fn poll(
        &mut self,
        session: Session,
        track: &crate::services::Track,
    ) -> Option<Arc<String>> {
        let now = Instant::now();
        let key = format!(
            "{}|{:?}|{}|{}|{}",
            track.source, track.song_id, track.title, track.artist, track.cover_url
        );
        if self.key != key {
            self.previous_cover = self.cover.take();
            self.key = key.clone();
            self.changed = now;
            self.retry = now;
            self.online_attempts = 0;
        }
        while let Ok((loaded, image)) = self.results.try_recv() {
            self.pending = false;
            if loaded == key {
                if let Some(image) = image {
                    let stale = track.cover_url.is_empty()
                        && self.cover.is_none()
                        && now.duration_since(self.changed) < Duration::from_secs(4)
                        && self
                            .previous_cover
                            .as_ref()
                            .is_some_and(|previous| previous.as_str() == image);
                    if !stale {
                        self.cover = Some(Arc::new(image));
                    }
                }
                let delay = if !track.cover_url.is_empty() && self.cover.is_some() {
                    30000
                } else if now.duration_since(self.changed) < Duration::from_secs(8) {
                    500
                } else if self.cover.is_none() {
                    2000
                } else {
                    10000
                };
                self.retry = now + Duration::from_millis(delay);
            }
        }
        if !self.pending && now >= self.retry {
            let online = self.cover.is_none()
                && self.online_attempts < 2
                && now.duration_since(self.changed) >= Duration::from_secs(4);
            if online {
                self.online_attempts += 1;
            }
            self.pending = self
                .requests
                .send((
                    key,
                    session,
                    track.title.clone(),
                    track.artist.clone(),
                    track.duration,
                    track.cover_url.clone(),
                    online,
                ))
                .is_ok();
        }
        self.cover.clone()
    }
}

pub(crate) fn wait<T: windows::core::RuntimeType + 'static>(
    operation: windows_future::IAsyncOperation<T>,
) -> Option<T> {
    let start = Instant::now();
    while operation.Status().ok()? == windows_future::AsyncStatus::Started {
        if start.elapsed() >= Duration::from_millis(500) {
            let _ = operation.Cancel();
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let result = operation.GetResults().ok();
    let _ = operation.Close();
    result
}

fn read_thumbnail(session: &Session, title: &str, artist: &str) -> Option<Vec<u8>> {
    use windows::{core::Interface, Storage::Streams::DataReader};
    let properties = wait(session.TryGetMediaPropertiesAsync().ok()?)?;
    if properties.Title().ok()?.to_string_lossy() != title {
        return None;
    }
    let current_artist = properties.Artist().ok()?.to_string_lossy();
    if !artist.is_empty()
        && !current_artist.is_empty()
        && !crate::music_lyrics::same_song(title, artist, title, &current_artist)
    {
        return None;
    }
    let stream = wait(properties.Thumbnail().ok()?.OpenReadAsync().ok()?)?;
    let size = stream.Size().ok()?;
    if size == 0 || size > 8 * 1024 * 1024 {
        return None;
    }
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0).ok()?).ok()?;
    let count = wait::<u32>(reader.LoadAsync(size as u32).ok()?.cast().ok()?)?;
    if count != size as u32 {
        return None;
    }
    let mut bytes = vec![0; count as usize];
    reader.ReadBytes(&mut bytes).ok()?;
    let _ = reader.Close();
    let _ = stream.Close();
    Some(bytes)
}

fn thumbnail_png(bytes: &[u8]) -> Option<String> {
    if bytes.len() > 8 * 1024 * 1024 {
        return None;
    }
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().ok()?.thumbnail(256, 256);
    let mut png = Cursor::new(Vec::new());
    image.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(STANDARD.encode(png.into_inner()))
}

fn search(title: &str, artist: &str, duration: f32) -> Option<String> {
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(5)))
        .build()
        .new_agent();
    let mut response = agent
        .get("https://music.163.com/api/cloudsearch/pc")
        .query("s", format!("{title} {artist}"))
        .query("type", "1")
        .query("limit", "10")
        .header("Referer", "https://music.163.com")
        .call()
        .ok()?;
    let json: serde_json::Value = response
        .body_mut()
        .with_config()
        .limit(512 * 1024)
        .read_json()
        .ok()?;
    let songs = json.pointer("/result/songs")?.as_array()?;
    let url = songs.iter().find_map(|song| {
        let name = song["name"].as_str()?;
        let singers = song
            .get("ar")
            .or_else(|| song.get("artists"))?
            .as_array()?
            .iter()
            .filter_map(|singer| singer["name"].as_str())
            .collect::<Vec<_>>()
            .join("/");
        let length = song
            .get("dt")
            .or_else(|| song.get("duration"))
            .and_then(|v| v.as_f64())
            .unwrap_or_default()
            / 1000.0;
        let same = crate::music_lyrics::same_song(title, artist, name, &singers);
        let timed = duration <= 0.0
            || length <= 0.0
            || (length - duration as f64).abs() <= (duration as f64 * 0.03).max(10.0);
        if !same
            || !timed
            || (artist.trim().is_empty()
                && (duration <= 0.0 || (length - duration as f64).abs() > 3.0))
        {
            return None;
        }
        song.pointer("/al/picUrl")
            .or_else(|| song.pointer("/album/picUrl"))?
            .as_str()
    })?;
    download_cover(url)
}

fn download_cover(url: &str) -> Option<String> {
    let host = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?
        .split('/')
        .next()?;
    if !host.ends_with(".music.126.net") {
        return None;
    }
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(5)))
        .build()
        .new_agent();
    let mut url = url::Url::parse(url).ok()?;
    url.set_scheme("https").ok()?;
    url.set_query(Some("param=256y256"));
    let mut response = agent.get(url.as_str()).call().ok()?;
    let mut bytes = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(8 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    thumbnail_png(&bytes)
}
