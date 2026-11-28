// Adapted from Daozai 0615f19786d3d5b6b4c2c74be987fbe855e9fe03, src/netease_playback.rs.
// Copyright (c) 2026 小唐的Token and Daozai contributors. MIT; assets/daozai.LICENSE.
//! 网易云原生播放事件：只读增量日志，不依赖 SMTC 或特定 DLL 版本。

use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
    sync::mpsc,
    time::{Duration, Instant},
};

const MAX_READ: u64 = 4 * 1024 * 1024;
const MAX_LINE: usize = 256 * 1024;

fn monotonic_millis() -> u64 {
    static CLOCK: std::sync::OnceLock<(Instant, u64)> = std::sync::OnceLock::new();
    let (start, epoch) = CLOCK.get_or_init(|| {
        (
            Instant::now(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64,
        )
    });
    epoch.saturating_add(start.elapsed().as_millis() as u64)
}

// 初次读取历史记录时，使用可读的本地日期恢复进度；实时推进只依赖 Instant。
fn historical_millis(line: &str, now: u64) -> Option<u64> {
    use chrono::{Datelike, TimeZone};
    let date = line.strip_prefix('[')?.split(':').nth(2)?;
    let current = chrono::Local
        .timestamp_millis_opt(i64::try_from(now).ok()?)
        .single()?;
    for year in [current.year(), current.year() - 1] {
        if year < current.year() && !(current.month() == 1 && date.starts_with("12")) {
            break;
        }
        let Some(time) =
            chrono::NaiveDateTime::parse_from_str(&format!("{year}/{date}"), "%Y/%m%d/%H%M%S")
                .ok()
                .and_then(|date| chrono::Local.from_local_datetime(&date).single())
        else {
            continue;
        };
        let Ok(millis) = u64::try_from(time.timestamp_millis()) else {
            continue;
        };
        if millis <= now.saturating_add(1000) {
            return Some(millis.min(now));
        }
    }
    None
}

// elog 的逐字节替换格式，参考 https://github.com/344272586-sketch/dsh-pet-qqmusic/blob/main/lib/netease-elog.js
fn decode(byte: u8) -> u8 {
    let high = byte >> 4;
    let low = byte & 15;
    ((high ^ ((low + 8) & 15)) << 4) | ((byte >> 6) << 2) | (!high & 3)
}

fn song_id(value: &serde_json::Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|id| *id > 0)
}

fn cover_url(value: &str) -> Option<String> {
    if value.len() > 4096 {
        return None;
    }
    let mut url = url::Url::parse(value).ok()?;
    let host = url.host_str()?;
    if !matches!(url.scheme(), "http" | "https")
        || !(host == "music.126.net" || host.ends_with(".music.126.net"))
    {
        return None;
    }
    url.set_scheme("https").ok()?;
    url.set_query(Some("param=256y256"));
    url.set_fragment(None);
    Some(url.into())
}

fn track(value: &serde_json::Value) -> Option<(NowPlaying, String)> {
    let t = value.get("track").unwrap_or(value);
    let id = song_id(t.get("id")?)?;
    let title = t.get("name")?.as_str()?.trim().to_owned();
    let artist = t
        .get("artists")
        .and_then(|a| a.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|a| a.get("name")?.as_str())
                .collect::<Vec<_>>()
                .join("/")
        })
        .unwrap_or_default();
    let album = t
        .pointer("/album/name")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    if title.is_empty() {
        return None;
    }
    if [title.len(), artist.len(), album.len()]
        .into_iter()
        .any(|size| size > 4096)
    {
        return None;
    }
    let duration = t
        .get("duration")
        .and_then(|v| v.as_f64())
        .unwrap_or_default()
        / 1000.0;
    if !duration.is_finite() || !(0.0..86400.0).contains(&duration) {
        return None;
    }
    let cover = t
        .pointer("/album/picUrl")
        .and_then(|v| v.as_str())
        .and_then(cover_url)
        .unwrap_or_default();
    Some((
        NowPlaying {
            title,
            artist,
            album: album.into(),
            source: "cloudmusic.exe".into(),
            song_id: Some(id),
            duration,
            playback_type: MediaKind::Music,
            ..Default::default()
        },
        cover,
    ))
}

#[derive(Default)]
struct Playback {
    media: NowPlaying,
    artwork_url: String,
    at: u64,
    observed_at: u64,
    ready: bool,
}
impl Playback {
    fn position(&self, now: u64) -> f64 {
        let position = self.media.position
            + if self.media.playing {
                now.saturating_sub(self.observed_at) as f64 / 1000.0
            } else {
                0.0
            };
        if self.media.duration > 0.0 {
            position.min(self.media.duration)
        } else {
            position
        }
    }
    fn metadata(&mut self, (metadata, cover): (NowPlaying, String)) {
        self.media.title = metadata.title;
        if !metadata.artist.is_empty() {
            self.media.artist = metadata.artist;
        }
        if !metadata.album.is_empty() {
            self.media.album = metadata.album;
        }
        if metadata.duration > 0.0 {
            self.media.duration = metadata.duration;
        }
        self.media.source = metadata.source;
        self.media.playback_type = metadata.playback_type;
        if !cover.is_empty() {
            self.artwork_url = cover;
        }
    }
    fn line(&mut self, line: &str, pid: u32, now: u64) {
        let Some((header, body)) = line.strip_prefix('[').and_then(|s| s.split_once(']')) else {
            return;
        };
        let mut parts = header.split(':');
        if parts.next().and_then(|s| s.parse::<u32>().ok()) != Some(pid) {
            return;
        }
        // 日志计数只比较事件先后，不能与本机单调时钟相减。
        let Some(at) = parts
            .nth(2)
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|at| *at >= self.at)
        else {
            return;
        };
        if body.contains("\"exitApp\"") {
            *self = Self::default();
            return;
        }
        // 只解析播放事件；音频签名链接、Cookie 等其他日志内容不会进入状态或缓存。
        let Some((_, body)) = body.split_once("【playing】,") else {
            return;
        };
        let Some((event, args)) = body
            .trim()
            .strip_prefix('"')
            .and_then(|s| s.split_once("\","))
        else {
            return;
        };
        if matches!(event, "playOneTrackInPlayingList" | "checkPlayPrivilege") {
            let Some(metadata) = serde_json::from_str(args).ok().as_ref().and_then(track) else {
                return;
            };
            if self.media.song_id != metadata.0.song_id {
                if event == "checkPlayPrivilege" && self.media.song_id.is_some() {
                    return;
                }
                *self = Self {
                    media: metadata.0,
                    artwork_url: metadata.1,
                    at,
                    observed_at: now,
                    ready: false,
                };
            } else {
                self.metadata(metadata);
            }
        } else if event.starts_with("native") && event.contains("load完成") {
            let Some(id) = serde_json::from_str::<serde_json::Value>(args)
                .ok()
                .and_then(|v| song_id(v.get("songId")?))
            else {
                return;
            };
            if self.media.song_id != Some(id) {
                *self = Self::default();
                self.media.song_id = Some(id);
            }
            self.media.position = 0.0;
            self.media.playing = true;
            self.at = at;
            self.observed_at = now;
            self.ready = true;
        } else if event == "setPlayingPosition" && self.media.song_id.is_some() {
            let Some(position) = args
                .split(',')
                .next()
                .and_then(|s| s.trim().parse::<f64>().ok())
                .filter(|p| p.is_finite() && (0.0..86400.0).contains(p))
            else {
                return;
            };
            self.media.position = position;
            self.at = at;
            self.observed_at = now;
            self.ready = true;
        } else if event.starts_with("native")
            && event.ends_with("state")
            && self.media.song_id.is_some()
        {
            let Some(status) = args
                .split(',')
                .next()
                .and_then(|s| s.trim().parse::<u8>().ok())
                .filter(|s| matches!(s, 1 | 2))
            else {
                return;
            };
            self.media.position = self.position(now);
            self.media.playing = status == 1;
            self.at = at;
            self.observed_at = now;
            self.ready = true;
        }
    }
    fn snapshot(&self, now: u64) -> Option<NowPlaying> {
        if !self.ready || !self.media.is_music() {
            return None;
        }
        let mut media = self.media.clone();
        media.position = self.position(now);
        media.sampled_at = Some(std::time::Instant::now());
        media.event_time_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .map(|utc| {
                (utc.as_millis() as u64).saturating_sub(now.saturating_sub(self.observed_at))
            });
        Some(media)
    }
}

#[derive(Default)]
pub(super) struct DetailCache {
    id: Option<u64>,
    value: Option<(NowPlaying, String)>,
    failures: usize,
    retry_at: Option<Instant>,
    pending: Option<mpsc::Receiver<Option<(NowPlaying, String)>>>,
    worker: Option<std::thread::JoinHandle<()>>,
}
const DETAIL_RETRY: [Duration; 2] = [Duration::from_secs(10), Duration::from_secs(60)];
impl DetailCache {
    pub(super) fn get_with(
        &mut self,
        id: u64,
        load: impl FnOnce(u64) -> Option<(NowPlaying, String)> + Send + 'static,
    ) -> Option<(NowPlaying, String)> {
        // 换歌时丢弃旧请求的接收端，迟到的结果不能套到新歌上。
        if self.id != Some(id) {
            *self = Self {
                id: Some(id),
                worker: self.worker.take(),
                ..Default::default()
            };
        }
        if let Some(receiver) = &self.pending {
            match receiver.try_recv() {
                Ok(value) => {
                    self.pending = None;
                    match value.filter(|(media, _)| media.song_id == Some(id)) {
                        Some(value) => self.value = Some(value),
                        None => {
                            self.failures += 1;
                            self.retry_at = DETAIL_RETRY
                                .get(self.failures - 1)
                                .map(|wait| Instant::now() + *wait);
                        }
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.pending = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let due = self.failures == 0 || self.retry_at.is_some_and(|at| Instant::now() >= at);
        if self.value.is_none()
            && self.pending.is_none()
            && due
            && self
                .worker
                .as_ref()
                .is_none_or(|worker| worker.is_finished())
        {
            let (sender, receiver) = mpsc::channel();
            self.worker = spawn_download(move || {
                let _ = sender.send(load(id));
            });
            if self.worker.is_some() {
                self.pending = Some(receiver);
                self.retry_at = None;
            }
        }
        self.value.clone()
    }
}

fn fetch_detail(id: u64) -> Option<(NowPlaying, String)> {
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(5)))
        .build()
        .new_agent();
    let mut response = agent
        .get(format!("https://music.163.com/api/song/detail?ids=[{id}]"))
        .header("Referer", "https://music.163.com")
        .call()
        .ok()?;
    let value: serde_json::Value = response
        .body_mut()
        .with_config()
        .limit(512 * 1024)
        .read_json()
        .ok()?;
    detail_from(&value, id)
}

fn detail_from(value: &serde_json::Value, id: u64) -> Option<(NowPlaying, String)> {
    if value.get("code").and_then(|v| v.as_i64()) != Some(200) {
        return None;
    }
    value
        .get("songs")?
        .as_array()?
        .iter()
        .filter_map(track)
        .find(|(media, _)| media.song_id == Some(id))
}

#[derive(Default)]
pub(super) struct Reader {
    pid: u32,
    offset: u64,
    prefix: Vec<u8>,
    carry: Vec<u8>,
    skip_line: bool,
    playback: Playback,
    lookup: (Option<u64>, u64),
    queue_print: Vec<Option<(std::time::SystemTime, u64)>>,
    /// 本地队列确认查不到歌名的歌曲 ID：只对它们在线补全。
    queue_missed: Option<u64>,
    detail: DetailCache,
}
impl Reader {
    fn ingest(&mut self, bytes: &[u8], now: u64, replay: bool) {
        for byte in bytes.iter().copied().map(decode) {
            if byte == b'\n' {
                if !self.skip_line {
                    if let Ok(line) = std::str::from_utf8(&self.carry) {
                        let observed = if replay {
                            historical_millis(line, now).unwrap_or(now)
                        } else {
                            now
                        };
                        self.playback.line(line, self.pid, observed);
                    }
                }
                self.carry.clear();
                self.skip_line = false;
            } else if !self.skip_line {
                if self.carry.len() < MAX_LINE {
                    self.carry.push(byte);
                } else {
                    self.carry.clear();
                    self.skip_line = true;
                }
            }
        }
    }
    fn read(&mut self, path: &Path, pid: Option<u32>, now: u64) -> Option<NowPlaying> {
        let Some(pid) = pid else {
            *self = Self::default();
            return None;
        };
        if self.pid != pid {
            *self = Self {
                pid,
                ..Self::default()
            };
        }
        let mut file = match File::open(path) {
            Ok(file) => file,
            Err(_) => {
                *self = Self {
                    pid,
                    ..Self::default()
                };
                return None;
            }
        };
        let size = file.metadata().ok()?.len();
        let mut prefix = vec![0; 64.min(size as usize)];
        file.read_exact(&mut prefix).ok()?;
        if size < self.offset || !prefix.starts_with(&self.prefix) {
            *self = Self {
                pid,
                ..Self::default()
            };
        }
        self.prefix = prefix;
        if size > self.offset {
            let start = self.offset.max(size.saturating_sub(MAX_READ));
            if start > self.offset {
                self.carry.clear();
                self.skip_line = true;
            }
            file.seek(SeekFrom::Start(start)).ok()?;
            let mut bytes = vec![0; (size - start) as usize];
            file.read_exact(&mut bytes).ok()?;
            let replay = self.offset == 0;
            self.offset = size;
            self.ingest(&bytes, now, replay);
        }
        // 按歌曲 ID 补充不完整的元数据；有封面、歌名也可能仍缺少时长。
        let id = self.playback.media.song_id;
        if id.is_some()
            && (!self.playback.media.is_music()
                || self.playback.media.artist.is_empty()
                || self.playback.media.duration <= 0.0
                || self.playback.artwork_url.is_empty())
            && (self.lookup.0 != id || now.saturating_sub(self.lookup.1) >= 5000)
        {
            let root = path.parent()?;
            // 大歌单的队列文件可达数十 MB：同一首歌且文件没有变化时不重复查找（这首歌本来就没有封面时会一直满足上面的条件）。
            let print = queue_fingerprint(root);
            // 完整读过、确实没有这首歌（搜索、每日推荐等不在队列里的歌）也记下指纹：文件不变就不再整份重读，
            // 否则大歌单下每 5 秒都要解析几十 MB。只有读取失败（被占用、写入中途）才清空指纹，稍后重试。
            if self.lookup.0 != id || self.queue_print != print {
                match queue_lookup(root, id?) {
                    QueueLookup::Found(metadata) => {
                        self.playback.metadata(metadata);
                        self.queue_print = print;
                        self.queue_missed = None;
                    }
                    QueueLookup::Absent => {
                        self.queue_print = print;
                        self.queue_missed = id;
                    }
                    QueueLookup::Unreadable => {
                        self.queue_print.clear();
                        self.queue_missed = id;
                    }
                }
            }
            self.lookup = (id, now);
        }
        // 本地查不到歌名（漫游等模式）时按 ID 在线补全；每次轮询都取一下结果，查到后下一次采样就能显示。
        if let Some(id) = id.filter(|id| self.queue_missed == Some(*id)) {
            if !self.playback.media.is_music()
                || self.playback.media.artist.is_empty()
                || self.playback.media.duration <= 0.0
                || self.playback.artwork_url.is_empty()
            {
                let load: fn(u64) -> Option<(NowPlaying, String)> =
                    if cfg!(test) { |_| None } else { fetch_detail };
                if let Some(metadata) = self.detail.get_with(id, load) {
                    self.playback.metadata(metadata);
                }
            }
        }
        self.playback.snapshot(now)
    }
    pub(super) fn poll(&mut self) -> Option<NowPlaying> {
        let path = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
            .join("NetEase/CloudMusic/cloudmusic.elog");
        let sampled = std::time::Instant::now();
        let mut media = self.read(&path, process_id(), monotonic_millis())?;
        media.sampled_at = Some(sampled);
        Some(media)
    }
    pub(crate) fn artwork_url(&self) -> &str {
        &self.playback.artwork_url
    }
}

const QUEUE_FILES: [(&str, &str); 2] = [("playingList", "list"), ("fmPlay", "queue")];

fn queue_fingerprint(root: &Path) -> Vec<Option<(std::time::SystemTime, u64)>> {
    QUEUE_FILES
        .iter()
        .map(|(file, _)| {
            std::fs::metadata(root.join("webdata/file").join(file))
                .ok()
                .and_then(|meta| Some((meta.modified().ok()?, meta.len())))
        })
        .collect()
}

/// 队列文件只防异常：长期用户的「我喜欢」等大歌单可达上万首（约 2KB/首）。
const QUEUE_LIMIT: u64 = 256 * 1024 * 1024;

/// 队列查找结果：找到（可能缺时长）、两个队列都完整读过且没有这首歌、或有队列暂时读不了。
#[derive(Debug)]
enum QueueLookup {
    Found((NowPlaying, String)),
    Absent,
    Unreadable,
}

fn queue_lookup(root: &Path, id: u64) -> QueueLookup {
    let (mut partial, mut unreadable) = (None, false);
    for (file, key) in QUEUE_FILES {
        let found = (|| {
            let file = match File::open(root.join("webdata/file").join(file)) {
                Ok(file) => file,
                // 没有这个队列（比如从没用过私人 FM）不算读取失败。
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(_) => return Err(()),
            };
            // 超过上限的文件不变就一直超限，按「没有」处理，不反复尝试。
            if file.metadata().map_err(|_| ())?.len() > QUEUE_LIMIT {
                return Ok(None);
            }
            search_queue(std::io::BufReader::new(file), key, id)
        })();
        let found = match found {
            Ok(Some(found)) => found,
            Ok(None) => continue,
            Err(()) => {
                unreadable = true;
                continue;
            }
        };
        if found.0.duration > 0.0 {
            return QueueLookup::Found(found);
        }
        if partial.is_none() {
            partial = Some(found);
        }
    }
    match (partial, unreadable) {
        (Some(found), _) => QueueLookup::Found(found),
        (None, true) => QueueLookup::Unreadable,
        (None, false) => QueueLookup::Absent,
    }
}

/// 在 `{"<key>":[歌曲, …]}` 中逐首解析，找到第一首 ID 匹配的歌即停止：
/// 内存只保留一首歌（约 2KB），不再把整个队列解析成 JSON 树。
fn search_queue<R: Read>(
    reader: R,
    key: &str,
    id: u64,
) -> Result<Option<(NowPlaying, String)>, ()> {
    use serde::de::{
        DeserializeSeed, Deserializer as _, Error as _, IgnoredAny, MapAccess, SeqAccess, Visitor,
    };
    const FOUND: &str = "daozai:found";
    struct List<'a> {
        id: u64,
        found: &'a mut Option<(NowPlaying, String)>,
    }
    impl<'de> DeserializeSeed<'de> for List<'_> {
        type Value = ();
        fn deserialize<D: serde::Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
            deserializer.deserialize_seq(self)
        }
    }
    impl<'de> Visitor<'de> for List<'_> {
        type Value = ();
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("歌曲数组")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
            while let Some(value) = seq.next_element::<serde_json::Value>()? {
                if let Some(hit) = track(&value).filter(|t| t.0.song_id == Some(self.id)) {
                    *self.found = Some(hit);
                    return Err(A::Error::custom(FOUND));
                }
            }
            Ok(())
        }
    }
    struct Root<'a> {
        key: &'a str,
        id: u64,
        found: &'a mut Option<(NowPlaying, String)>,
    }
    impl<'de> Visitor<'de> for Root<'_> {
        type Value = ();
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("队列对象")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
            while let Some(name) = map.next_key::<String>()? {
                if name == self.key {
                    map.next_value_seed(List {
                        id: self.id,
                        found: &mut *self.found,
                    })?;
                } else {
                    map.next_value::<IgnoredAny>()?;
                }
            }
            Ok(())
        }
    }
    let mut found = None;
    // 找到后以约定错误提前结束解析；其余错误（格式不符、写入中途截断）视为暂时读不了。
    let result = serde_json::Deserializer::from_reader(reader).deserialize_map(Root {
        key,
        id,
        found: &mut found,
    });
    if found.is_some() {
        return Ok(found);
    }
    result.map(|_| None).map_err(|_| ())
}

fn process_id() -> Option<u32> {
    use windows::{
        core::{w, PCWSTR},
        Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId},
    };
    unsafe {
        let window = FindWindowW(w!("OrpheusBrowserHost"), PCWSTR::null()).ok()?;
        let mut pid = 0;
        GetWindowThreadProcessId(window, Some(&mut pid));
        (pid != 0).then_some(pid)
    }
}

pub(crate) fn control(command: crate::services::MediaAction) {
    use windows::{
        core::{w, HSTRING, PCWSTR},
        Win32::{
            Foundation::{LPARAM, WPARAM},
            System::DataExchange::GlobalFindAtomW,
            UI::WindowsAndMessaging::{FindWindowW, PostMessageW, WM_HOTKEY},
        },
    };
    let name = match command {
        crate::services::MediaAction::Play => "play_pause_local",
        crate::services::MediaAction::Next => "next_local",
        crate::services::MediaAction::Prev => "prev_local",
        crate::services::MediaAction::Seek(_) => return,
    };
    unsafe {
        if let Ok(window) = FindWindowW(w!("OrpheusBrowserHost"), PCWSTR::null()) {
            let atom = GlobalFindAtomW(&HSTRING::from(name));
            if atom != 0 {
                let _ = PostMessageW(Some(window), WM_HOTKEY, WPARAM(atom as usize), LPARAM(0));
            }
        }
    }
}

#[derive(Clone, Default, Debug)]
pub(crate) struct NowPlaying {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub source: String,
    pub song_id: Option<u64>,
    pub duration: f64,
    pub position: f64,
    pub playing: bool,
    pub sampled_at: Option<Instant>,
    pub event_time_ms: Option<u64>,
    pub playback_type: MediaKind,
}
#[derive(Clone, Default, Debug)]
pub(crate) enum MediaKind {
    Music,
    #[default]
    Unknown,
}
impl NowPlaying {
    fn is_music(&self) -> bool {
        !self.title.is_empty() && matches!(self.playback_type, MediaKind::Music)
    }
}
fn spawn_download(job: impl FnOnce() + Send + 'static) -> Option<std::thread::JoinHandle<()>> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static ACTIVE: AtomicUsize = AtomicUsize::new(0);
    ACTIVE
        .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
            (n < 2).then_some(n + 1)
        })
        .ok()?;
    struct Lease;
    impl Drop for Lease {
        fn drop(&mut self) {
            ACTIVE.fetch_sub(1, Ordering::AcqRel);
        }
    }
    let lease = Lease;
    std::thread::Builder::new()
        .name("netease-detail".into())
        .spawn(move || {
            let _lease = lease;
            job();
        })
        .ok()
}
