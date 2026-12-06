// Adapted from Daozai 0615f19786d3d5b6b4c2c74be987fbe855e9fe03, src/lyrics.rs.
// Copyright (c) 2026 小唐的Token and Daozai contributors. MIT; assets/daozai.LICENSE.
//! 歌词：按播放器与歌曲信息匹配 QQ 音乐、网易云及 LRCLIB，同步歌词成功后缓存。

mod lyrix_source;
pub(crate) use lyrix_source::player as player_for_source;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Request {
    pub source: String,
    pub title: String,
    pub artist: String,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub album_artist: String,
    pub duration: f32,
    #[serde(default)]
    pub song_id: Option<u64>,
    pub manual: bool,
}

const MAX_TEXT: usize = 1024 * 1024;
const MAX_LINES: usize = 5000;
const MAX_LINE_TEXT: usize = 8192;
fn rejected_lyrics() -> Lyrics {
    Lyrics::default()
}

/// 确认「所有来源都没有同步歌词」后记住 7 天，期间不再联网；网络失败不会写入。
const NEGATIVE_TTL: std::time::Duration = std::time::Duration::from_secs(7 * 24 * 3600);
const TRACE_LIMIT: usize = 24;

thread_local! {static TRACE:std::cell::RefCell<Vec<String>>=const{std::cell::RefCell::new(Vec::new())};}
/// 记录本次查词经过的步骤，只写本机诊断日志，便于定位「为什么没词」。
fn trace(step: impl FnOnce() -> String) {
    TRACE.with(|trace| {
        let mut trace = trace.borrow_mut();
        if trace.len() < TRACE_LIMIT {
            trace.push(step());
        }
    });
}
fn take_trace() -> Vec<String> {
    TRACE.with(|trace| std::mem::take(&mut *trace.borrow_mut()))
}
fn outcome(result: &Result<Lyrics, FetchError>) -> String {
    match result {
        Ok(lyrics) if lyrics.synced => format!("同步{}行", lyrics.lines.len()),
        Ok(lyrics) => format!("文本{}行", lyrics.lines.len()),
        Err(error) => match error {
            FetchError::NotFound => "未找到".into(),
            FetchError::IncompleteMetadata => "信息不完整".into(),
            FetchError::Unavailable(_) => "网络失败".into(),
            FetchError::InvalidResponse(_) => "响应异常".into(),
        },
    }
}

fn is_native_script(c: char) -> bool {
    // 韩文音节与字母、日文假名：这类歌名对应的歌词正文应以同一种文字为主。
    matches!(c,'\u{AC00}'..='\u{D7A3}'|'\u{1100}'..='\u{11FF}'|'\u{3130}'..='\u{318F}'|'\u{3040}'..='\u{30FF}')
}

/// 歌名是韩文或日文假名，歌词正文却几乎全是拉丁字母：判定为罗马音（音译）版本。
/// 只看歌名不看歌手：韩国歌手唱英文歌（歌名是英文）时歌词本来就是英文，不能误判。
pub(crate) fn romanized(track: &str, lyrics: &Lyrics) -> bool {
    if !track.chars().any(is_native_script) {
        return false;
    }
    let (mut native, mut latin) = (0usize, 0usize);
    for line in lyrics.lines.iter().filter(|line| !is_credit(&line.text)) {
        for c in line.text.chars() {
            if is_native_script(c) {
                native += 1;
            } else if c.is_ascii_alphabetic() {
                latin += 1;
            }
        }
    }
    latin >= 40 && native * 20 < native + latin
}

fn negative_path(path: &std::path::Path) -> std::path::PathBuf {
    path.with_extension("none")
}
thread_local! {static SKIP_NEGATIVE:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};}
/// 用户手动点「重试」时，本线程的这次查询跳过「近期已确认没有歌词」的记录，真正重新联网。
/// 查询结束（含提前返回）后自动恢复，不影响之后的自动查询。
struct SkipNegative(bool);
impl SkipNegative {
    fn set(on: bool) -> Self {
        Self(SKIP_NEGATIVE.with(|skip| skip.replace(on)))
    }
}
impl Drop for SkipNegative {
    fn drop(&mut self) {
        SKIP_NEGATIVE.with(|skip| skip.set(self.0));
    }
}

fn read_negative(path: &std::path::Path) -> Option<Result<Lyrics, FetchError>> {
    use std::io::Read;
    if SKIP_NEGATIVE.with(|skip| skip.get()) {
        trace(|| "手动重试:跳过无歌词记录".into());
        return None;
    }
    let path = negative_path(path);
    let file = std::fs::File::open(&path).ok()?;
    let meta = file.metadata().ok()?;
    if meta.len() > MAX_TEXT as u64
        || meta
            .modified()
            .ok()?
            .elapsed()
            .map_or(true, |age| age > NEGATIVE_TTL)
    {
        return None;
    }
    let mut raw = String::new();
    file.take(MAX_TEXT as u64).read_to_string(&mut raw).ok()?;
    let lyrics = from_plain(&raw);
    Some(if lyrics.lines.is_empty() {
        Err(FetchError::NotFound)
    } else {
        Ok(lyrics)
    })
}
fn write_negative(path: &std::path::Path, plain: Option<&Lyrics>) {
    if let Some(parent) = path.parent() {
        if std::fs::create_dir_all(parent).is_err() {
            return;
        }
    }
    let raw = plain
        .map(|lyrics| {
            lyrics
                .lines
                .iter()
                .map(|line| line.text.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default();
    let _ = atomic_write(&negative_path(path), raw.as_bytes());
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct LyricsLine {
    pub t: f32,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<LyricsWord>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct LyricsWord {
    /// Seconds from the beginning of the track, including the line start.
    pub t: f32,
    pub duration: f32,
    pub text: String,
}

impl LyricsWord {
    pub fn progress(&self, seconds: f32) -> f32 {
        if seconds < self.t {
            0.0
        } else if self.duration <= 0.0 {
            1.0
        } else {
            ((seconds - self.t) / self.duration).clamp(0.0, 1.0)
        }
    }
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Lyrics {
    pub lines: Vec<LyricsLine>,
    pub synced: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FetchError {
    Unavailable(String),
    NotFound,
    InvalidResponse(String),
    IncompleteMetadata,
}
impl FetchError {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Unavailable(_) => "暂未获取歌词，请重试",
            Self::NotFound => "未找到匹配歌词",
            Self::InvalidResponse(_) => "歌词响应异常",
            Self::IncompleteMetadata => "播放器未提供完整歌曲信息",
        }
    }
}

impl Lyrics {
    /// 返回当前时间点应显示的行号。
    pub fn index_at(&self, secs: f32) -> Option<usize> {
        self.lines.iter().rposition(|line| line.t <= secs)
    }
}

fn parse_time(tag: &str) -> Option<f32> {
    // mm:ss.xx 或 mm:ss:xx
    let mut parts = tag.split(':');
    let m: u32 = parts.next()?.trim().parse().ok()?;
    let rest = parts.next()?.trim();
    let seconds = match parts.next() {
        Some(fraction) => format!("{rest}.{fraction}"),
        None => rest.replace(',', "."),
    };
    if parts.next().is_some() {
        return None;
    }
    let s: f32 = seconds.parse().ok()?;
    if !s.is_finite() || !(0.0..60.0).contains(&s) {
        return None;
    }
    Some(m as f32 * 60.0 + s)
}

pub fn parse_lrc(raw: &str) -> Lyrics {
    if raw.len() > MAX_TEXT {
        return rejected_lyrics();
    }
    let mut lines = Vec::new();
    let mut copied = 0usize;
    for line in raw.lines() {
        let mut times = Vec::new();
        let mut text = line;
        while text.starts_with('[') {
            let start = 0;
            let Some(end_rel) = text[start..].find(']') else {
                break;
            };
            let end = start + end_rel;
            let tag = &text[start + 1..end];
            if let Some(t) = parse_time(tag) {
                times.push(t);
            } else if !times.is_empty() {
                break;
            }
            text = &text[end + 1..];
        }
        let body = text.trim();
        copied = copied.saturating_add(body.len().saturating_mul(times.len()));
        if body.len() > MAX_LINE_TEXT
            || copied > 2 * MAX_TEXT
            || lines.len() + times.len() > MAX_LINES
        {
            return rejected_lyrics();
        }
        if body.is_empty() && times.is_empty() {
            continue;
        }
        for t in times {
            lines.push(LyricsLine {
                t,
                text: body.to_string(),
                words: Vec::new(),
            });
        }
    }
    lines.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
    let synced = !lines.is_empty();
    Lyrics { lines, synced }
}

/// 纯文本没有同步时间，保留正文但不伪造逐行时间戳。
pub fn from_plain(raw: &str) -> Lyrics {
    if raw.len() > MAX_TEXT
        || raw.lines().count() > MAX_LINES
        || raw.lines().any(|line| line.len() > MAX_LINE_TEXT)
    {
        return rejected_lyrics();
    }
    let lines: Vec<LyricsLine> = raw
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| LyricsLine {
            t: 0.0,
            text: l.trim().to_string(),
            words: Vec::new(),
        })
        .collect();
    Lyrics {
        lines,
        synced: false,
    }
}

pub fn fetch(track: &str, artist: &str, duration_secs: f64) -> Result<Lyrics, FetchError> {
    fetch_online(track, artist, duration_secs, Skip::None)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Skip {
    None,
    Netease,
    QqMusic,
}

/// 通用在线查询：网易云 → QQ 音乐 → LRCLIB，任一来源有同步歌词即返回；已查过的来源可跳过。
fn fetch_online(
    track: &str,
    artist: &str,
    duration_secs: f64,
    skip: Skip,
) -> Result<Lyrics, FetchError> {
    fetch_online_detail(track, artist, duration_secs, skip).0
}

/// 第二个返回值：是否有来源失败（结果可能不完整，调用方不应据此缓存「没有歌词」）。
fn fetch_online_detail(
    track: &str,
    artist: &str,
    duration_secs: f64,
    skip: Skip,
) -> (Result<Lyrics, FetchError>, bool) {
    if track.trim().is_empty() || artist.trim().is_empty() {
        return (Err(FetchError::IncompleteMetadata), true);
    }
    let path = cache_path(track, artist, duration_secs);
    // 旧版本可能缓存过罗马音版本：忽略它重新查找原文。
    if let Some(lyrics) = read_cache(&path).filter(|lyrics| !romanized(track, lyrics)) {
        trace(|| "本地缓存:命中".into());
        return (Ok(lyrics), false);
    }
    if let Some(remembered) = read_negative(&path) {
        trace(|| "近期已确认无同步歌词".into());
        return (remembered, false);
    }
    let netease = (skip != Skip::Netease).then_some("https://music.163.com");
    let qq = (skip != Skip::QqMusic).then_some("https://c.y.qq.com");
    let (result, failed) = fetch_with_sources_detail(
        netease,
        qq,
        Some("https://lrclib.net"),
        track,
        artist,
        duration_secs,
    );
    match &result {
        // 罗马音版本照常显示，但不缓存，下次仍尝试找原文。
        Ok(lyrics) if lyrics.synced => {
            if !romanized(track, lyrics) {
                write_cache(&path, lyrics);
            }
        }
        // 每个来源都正常回应却没有同步歌词，才记为「确认没有」；有来源断网或限流时下次照常重查。
        Ok(lyrics) if !failed => write_negative(&path, Some(lyrics)),
        Err(FetchError::NotFound) if !failed => write_negative(&path, None),
        _ => {}
    }
    (result, failed)
}

fn cache_path(track: &str, artist: &str, duration: f64) -> std::path::PathBuf {
    let key = format!("{}|{}|{duration:.0}", normalized(track), normalized(artist));
    let hash = key.bytes().fold(14695981039346656037u64, |h, b| {
        (h ^ b as u64).wrapping_mul(1099511628211)
    });
    crate::settings::data_dir()
        .join("lyrics")
        .join(format!("{hash:016x}.lrc"))
}

fn read_cache(path: &std::path::Path) -> Option<Lyrics> {
    use std::io::Read;
    let file = std::fs::File::open(path).ok()?;
    if file.metadata().ok()?.len() > MAX_TEXT as u64 {
        rejected_lyrics();
        return None;
    }
    let mut raw = String::new();
    file.take(MAX_TEXT as u64 + 1)
        .read_to_string(&mut raw)
        .ok()?;
    let lyrics = parse_lrc(&raw);
    (lyrics.synced && lyrics.lines.iter().any(|l| !l.text.is_empty())).then_some(lyrics)
}

fn write_cache(path: &std::path::Path, lyrics: &Lyrics) {
    if let Some(parent) = path.parent() {
        if std::fs::create_dir_all(parent).is_err() {
            return;
        }
    }
    let raw = lyrics
        .lines
        .iter()
        .map(|line| {
            format!(
                "[{:02}:{:06.3}]{}\n",
                (line.t / 60.0) as u32,
                line.t % 60.0,
                line.text
            )
        })
        .collect::<String>();
    let _ = atomic_write(path, raw.as_bytes());
}

/// 电台、DJ、部分网页播放器把「歌名 - 歌手」整个放进标题、歌手栏留空：拆成两半，只拆唯一的一个分隔符。
pub(crate) fn split_title_artist(title: &str) -> Option<(String, String)> {
    for separator in [" - ", " – ", " — "] {
        if title.matches(separator).count() != 1 {
            continue;
        }
        let (left, right) = title.split_once(separator)?;
        let (left, right) = (left.trim(), right.trim());
        if !left.is_empty() && !right.is_empty() {
            return Some((left.to_owned(), right.to_owned()));
        }
    }
    None
}

/// 去掉开头的节目标注（【电台】、[DJ]）和结尾的版本标注（(DJ版)、（伴奏）、【现场】），只留歌名本体。
pub(crate) fn bare_title(title: &str) -> String {
    static LEADING: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static TRAILING: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let leading =
        LEADING.get_or_init(|| regex::Regex::new(r"^\s*(?:【[^】]*】|\[[^\]]*\])\s*").unwrap());
    let trailing = TRAILING.get_or_init(|| {
        regex::Regex::new(r"\s*(?:\([^()]*\)|（[^（）]*）|\[[^\]]*\]|【[^】]*】)\s*$").unwrap()
    });
    let mut text = title.trim().to_owned();
    loop {
        let next = trailing
            .replace(&leading.replace(&text, ""), "")
            .trim()
            .to_owned();
        if next == text || next.is_empty() {
            return text;
        }
        text = next;
    }
}

/// 在线找词：先按播放器给的歌名、歌手找；落空时再按两种兜底各试一次——
/// 歌手为空时从标题里拆出歌手（两种顺序），以及去掉节目 / 版本标注（只在有时长时，靠时长校验避免套错版本）。
/// 有来源断网或限流时不再追加尝试，免得一首歌放大成多倍请求。
fn fetch_with_sources_detail(
    netease: Option<&str>,
    qq: Option<&str>,
    lrclib: Option<&str>,
    track: &str,
    artist: &str,
    duration: f64,
) -> (Result<Lyrics, FetchError>, bool) {
    let mut attempts = vec![(track.to_owned(), artist.to_owned())];
    if artist.trim().is_empty() {
        if let Some((left, right)) = split_title_artist(track) {
            attempts.push((left.clone(), right.clone()));
            attempts.push((right, left));
        }
    }
    let bare = bare_title(track);
    if duration > 0.0 && bare != track.trim() {
        attempts.push((bare, artist.to_owned()));
    }
    let mut best: Option<Result<Lyrics, FetchError>> = None;
    for (index, (title, singer)) in attempts.into_iter().enumerate() {
        if index > 0 {
            trace(|| {
                format!(
                    "兜底:{title} - {}",
                    if singer.is_empty() {
                        "（无歌手）"
                    } else {
                        &singer
                    }
                )
            });
        }
        let (result, failed) =
            fetch_with_sources_once(netease, qq, lrclib, &title, &singer, duration);
        if failed || result.as_ref().is_ok_and(|lyrics| lyrics.synced) {
            return (result, failed);
        }
        // 纯文本先留着，继续找同步版本；都没有时用第一份纯文本。
        if best
            .as_ref()
            .is_none_or(|kept| kept.is_err() && result.is_ok())
        {
            best = Some(result);
        }
    }
    (best.unwrap_or(Err(FetchError::NotFound)), false)
}

/// 按顺序尝试，命中同步歌词立即停止；全部只有纯文本时取第一个，网络类错误优先于「未找到」上报以便重试。
/// 第二个返回值表示是否有来源失败（断网、限流、响应异常），这时结果不能当作「确认没有」缓存。
fn fetch_with_sources_once(
    netease: Option<&str>,
    qq: Option<&str>,
    lrclib: Option<&str>,
    track: &str,
    artist: &str,
    duration: f64,
) -> (Result<Lyrics, FetchError>, bool) {
    let mut plain = None;
    let mut transliterated = None;
    let mut failure = None;
    type Fetch = fn(&str, &str, &str, f64) -> Result<Lyrics, FetchError>;
    let attempts: [(&str, Option<&str>, Fetch); 3] = [
        ("网易云", netease, fetch_netease),
        ("QQ音乐", qq, fetch_qqmusic),
        ("LRCLIB", lrclib, fetch_from),
    ];
    for (name, base, fetch) in attempts {
        let Some(base) = base else {
            continue;
        };
        let result = fetch(base, track, artist, duration);
        let roman = result
            .as_ref()
            .is_ok_and(|lyrics| lyrics.synced && romanized(track, lyrics));
        trace(|| {
            format!(
                "{name}:{}{}",
                outcome(&result),
                if roman { "(罗马音)" } else { "" }
            )
        });
        match result {
            // 罗马音版本先留作备选，继续向后面的来源找原文。
            Ok(lyrics) if roman => {
                if transliterated.is_none() {
                    transliterated = Some(lyrics);
                }
            }
            Ok(lyrics) if lyrics.synced => return (Ok(lyrics), failure.is_some()),
            Ok(lyrics) => {
                if plain.is_none() {
                    plain = Some(lyrics);
                }
            }
            Err(FetchError::NotFound) => {}
            Err(error) => {
                if failure.is_none() {
                    failure = Some(error);
                }
            }
        }
    }
    let failed = failure.is_some();
    // 没有原文同步歌词时，罗马音同步歌词仍比纯文本更有用（岛上能逐句显示）。
    if let Some(lyrics) = transliterated {
        return (Ok(lyrics), failed);
    }
    (
        match (plain, failure) {
            (Some(lyrics), _) => Ok(lyrics),
            (None, Some(error)) => Err(error),
            (None, None) => Err(FetchError::NotFound),
        },
        failed,
    )
}

/// 播放器两路来源（SMTC 与网易云日志）的歌名、歌手写法可能不同：统一规范化后再比较是否同一首。
pub(crate) fn same_song(title: &str, artist: &str, other_title: &str, other_artist: &str) -> bool {
    let (a, b) = (
        song_identity(title, artist),
        song_identity(other_title, other_artist),
    );
    !a.0.is_empty() && a.0 == b.0 && (a.1.is_empty() || b.1.is_empty() || a.1 == b.1)
}

fn normalized(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .filter(|c| c.is_alphanumeric())
        .collect()
}

pub(super) fn artist_set(artist: &str) -> Vec<String> {
    let mut parts = artist
        .split(['/', '、', ',', '，', '&', ';', '；'])
        .map(normalized)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    parts.sort();
    parts.dedup();
    parts
}

fn split_feature(text: &str) -> (&str, &str) {
    static FEATURE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let pattern = FEATURE.get_or_init(|| {
        regex::Regex::new(r"(?i)\b(?:feat(?:uring)?|ft)(?:\.\s*|\s+)([^()（）\[\]]+)[)）\]]?\s*$")
            .unwrap()
    });
    match pattern.captures(text) {
        Some(c) => (
            text[..c.get(0).unwrap().start()].trim_end_matches([' ', '(', '（', '[']),
            c.get(1).unwrap().as_str().trim(),
        ),
        None => (text.trim(), ""),
    }
}

/// 合唱署名可能位于歌名或歌手字段；只移动明确的署名，保留 Live、Remix 等版本信息。
fn song_identity(title: &str, artist: &str) -> (String, Vec<String>) {
    let cleaned = clean_title(title);
    let (title, guests) = split_feature(&cleaned);
    let (lead, featured) = split_feature(artist);
    let artists = if artist.trim().is_empty() {
        Vec::new()
    } else {
        artist_set(&format!("{lead}/{featured}/{guests}"))
    };
    (normalized(title), artists)
}

fn search_terms(track: &str, artist: &str) -> (String, String) {
    (
        split_feature(&clean_title(track)).0.to_owned(),
        split_feature(artist).0.to_owned(),
    )
}

/// 候选的歌名和歌手是否对得上。`lead_only` 为假时要求歌手集合完全相同；
/// 为真时是严格匹配落空后的第二轮：播放器（如网易云的系统媒体会话）常只上报主艺人，
/// 播放侧只有一位歌手、歌名不含 feat 时，允许候选为包含这位主艺人的合唱署名（#202）。
fn credit_match(
    played: &(String, Vec<String>),
    track: &str,
    candidate: &(String, Vec<String>),
    lead_only: bool,
) -> bool {
    if played.1.is_empty() || played.0 != candidate.0 {
        return false;
    }
    if !lead_only {
        return played.1 == candidate.1;
    }
    played.1.len() == 1
        && split_feature(&clean_title(track)).1.is_empty()
        && candidate.1.contains(&played.1[0])
}

fn netease_candidates(
    items: &[serde_json::Value],
    track: &str,
    artist: &str,
    duration: f64,
) -> Vec<u64> {
    let title = normalized(track);
    let identity = song_identity(track, artist);
    let mut matches = Vec::new();
    for lead_only in [false, true] {
        if !matches.is_empty() {
            break;
        }
        for item in items {
            let Some(id) = item.get("id").and_then(|v| v.as_u64()) else {
                continue;
            };
            let name = item
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            let exact = normalized(name) == title;
            let artists = item
                .get("artists")
                .or_else(|| item.get("ar"))
                .and_then(|v| v.as_array());
            let Some(artists) = artists else {
                continue;
            };
            let names = artists
                .iter()
                .filter_map(|a| a.get("name")?.as_str())
                .collect::<Vec<_>>()
                .join("、");
            if !credit_match(&identity, track, &song_identity(name, &names), lead_only) {
                continue;
            }
            let candidate_duration = item
                .get("duration")
                .or_else(|| item.get("dt"))
                .and_then(|v| v.as_f64())
                .unwrap_or_default()
                / 1000.0;
            let difference = if duration > 0.0 {
                (candidate_duration - duration).abs()
            } else {
                0.0
            };
            if duration > 0.0 && difference > (duration * 0.03).max(10.0) {
                continue;
            }
            matches.push((id, !exact, difference));
        }
    }
    matches.sort_by(|a, b| a.1.cmp(&b.1).then(a.2.total_cmp(&b.2)));
    matches.into_iter().map(|(id, _, _)| id).take(3).collect()
}

fn fetch_netease(
    base: &str,
    track: &str,
    artist: &str,
    duration: f64,
) -> Result<Lyrics, FetchError> {
    let (query_title, query_artist) = search_terms(track, artist);
    let mut candidates = Vec::new();
    // 「歌名 歌手」搜不到时再只按歌名搜一次：多歌手、译名歌手常让组合关键词落空，匹配仍校验歌手和时长。
    for (i, query) in [format!("{query_title} {query_artist}"), query_title.clone()]
        .into_iter()
        .enumerate()
    {
        let url = format!(
            "{base}/api/search/get/web?s={}&type=1&limit=30",
            urlencode(&query)
        );
        let result = match request_json(&url, base) {
            Ok(result) => result,
            Err(error) if i == 0 => return Err(error),
            Err(_) => break,
        };
        if result.get("code").and_then(|v| v.as_i64()) != Some(200) {
            if i == 0 {
                return Err(FetchError::Unavailable("网易云搜索未成功".into()));
            }
            break;
        }
        let items = result
            .pointer("/result/songs")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        candidates = netease_candidates(&items, track, artist, duration);
        if !candidates.is_empty() {
            break;
        }
    }
    let mut plain = None;
    let mut failure = FetchError::NotFound;
    for id in candidates {
        match fetch_netease_song(base, id) {
            Ok(lyrics) if lyrics.synced => return Ok(lyrics),
            Ok(lyrics) => plain = Some(lyrics),
            Err(FetchError::NotFound) => {}
            Err(error) => failure = error,
        }
    }
    plain.ok_or(failure)
}

fn fetch_netease_song(base: &str, id: u64) -> Result<Lyrics, FetchError> {
    let result = request_json(
        &format!("{base}/api/song/lyric?id={id}&lv=-1&kv=-1&tv=-1"),
        base,
    )?;
    if result.get("code").and_then(|v| v.as_i64()) != Some(200) {
        return Err(FetchError::Unavailable("网易云取词未成功".into()));
    }
    if result.get("nolyric").and_then(|v| v.as_bool()) == Some(true)
        || result.get("uncollected").and_then(|v| v.as_bool()) == Some(true)
    {
        return Err(FetchError::NotFound);
    }
    let raw = result
        .pointer("/lrc/lyric")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .ok_or(FetchError::NotFound)?;
    Ok(lyrics_from_text(raw))
}

fn is_credit(text: &str) -> bool {
    static CREDIT: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    CREDIT.get_or_init(||regex::Regex::new(r"^\s*(?:作词|作曲|编曲|词|曲|演唱|原唱|制作人|监制|混音|母带|和声|吉他|贝斯|鼓|弦乐|录音|出品|发行|OP|SP|Lyrics?|Lyricist|Composer|Arranger|Producer)\s*[:：]").unwrap()).is_match(text)
}

/// 网易云「暂无自动滚动」的歌常只有作词、作曲几行带时间，正文没有时间戳；这种不能当同步歌词，否则岛上会一直停在署名行。
fn lyrics_from_text(raw: &str) -> Lyrics {
    let lyrics = parse_lrc(raw);
    let body_timed = lyrics
        .lines
        .iter()
        .any(|line| !line.text.trim().is_empty() && !is_credit(&line.text));
    if lyrics.synced && body_timed {
        return lyrics;
    }
    // 去掉行首时间标签与网易云的 JSON 署名行，保留可读正文。
    let text = raw
        .lines()
        .filter(|line| !line.trim_start().starts_with("{\"t\""))
        .map(|line| {
            let mut rest = line.trim_start();
            while rest.starts_with('[') {
                match rest.find(']') {
                    Some(end) if parse_time(&rest[1..end]).is_some() => rest = &rest[end + 1..],
                    _ => break,
                }
            }
            rest
        })
        .collect::<Vec<_>>()
        .join("\n");
    from_plain(&text)
}

fn qq_candidates(
    items: &[serde_json::Value],
    track: &str,
    artist: &str,
    duration: f64,
) -> Vec<String> {
    // 统一字段后复用严格匹配，保留歌手、版本与时长约束。
    let candidates: Vec<_> = items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            serde_json::json!({
                "id":i,"name":item["songname"],"artists":item["singer"],
                "duration":item["interval"].as_f64().unwrap_or_default()*1000.0,
            })
        })
        .collect();
    netease_candidates(&candidates, track, artist, duration)
        .into_iter()
        .filter_map(|i| {
            items[i as usize]["songmid"]
                .as_str()
                .filter(|mid| !mid.is_empty() && mid.bytes().all(|b| b.is_ascii_alphanumeric()))
                .map(str::to_owned)
        })
        .collect()
}

fn fetch_qqmusic(
    base: &str,
    track: &str,
    artist: &str,
    duration: f64,
) -> Result<Lyrics, FetchError> {
    if track.trim().is_empty() || artist.trim().is_empty() {
        return Err(FetchError::IncompleteMetadata);
    }
    let (query_title, query_artist) = search_terms(track, artist);
    let query = urlencode(&format!("{query_title} {query_artist}"));
    let result = request_json_with_retry(
        &format!("{base}/soso/fcgi-bin/client_search_cp?w={query}&format=json&p=1&n=12"),
        "https://y.qq.com/",
        true,
    )?;
    if result["code"].as_i64() != Some(0) {
        return Err(FetchError::Unavailable("QQ 音乐搜索未成功".into()));
    }
    let items = result
        .pointer("/data/song/list")
        .and_then(|v| v.as_array())
        .ok_or_else(|| FetchError::InvalidResponse("QQ 音乐未返回歌曲列表".into()))?;
    let mut plain = None;
    let mut failure = FetchError::NotFound;
    for mid in qq_candidates(items, track, artist, duration) {
        let result=match request_json_with_retry(&format!("{base}/lyric/fcgi-bin/fcg_query_lyric_new.fcg?songmid={mid}&format=json&nobase64=1"),"https://y.qq.com/",true) {
            Ok(result)=>result,
            Err(error)=>{failure=error;continue;},
        };
        if result["code"].as_i64() != Some(0) {
            failure = FetchError::Unavailable("QQ 音乐取词未成功".into());
            continue;
        }
        if let Some(raw) = result["lyric"]
            .as_str()
            .filter(|raw| !raw.trim().is_empty())
        {
            let lyrics = lyrics_from_text(raw);
            if lyrics.synced {
                return Ok(lyrics);
            }
            if plain.is_none() {
                plain = Some(lyrics);
            }
        }
    }
    plain.ok_or(failure)
}

fn request_json(url: &str, referer: &str) -> Result<serde_json::Value, FetchError> {
    request_json_with_retry(url, referer, false)
}

fn request_json_with_retry(
    url: &str,
    referer: &str,
    retry: bool,
) -> Result<serde_json::Value, FetchError> {
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(5)))
        .build()
        .new_agent();
    let send = || {
        agent
            .get(url)
            .header("User-Agent", "NieoLand/0.1 (Daozai lyrics adaptation)")
            .header("Referer", referer)
            .header("Accept", "application/json")
            .call()
    };
    let mut result = send();
    if retry
        && result.as_ref().is_err_and(
            |e| !matches!(e,ureq::Error::StatusCode(code) if !matches!(code,408|500|502|503|504)),
        )
    {
        std::thread::sleep(std::time::Duration::from_millis(200));
        result = send();
    }
    let mut response = result.map_err(|e| FetchError::Unavailable(e.to_string()))?;
    use std::io::Read;
    let mut text = String::new();
    response
        .body_mut()
        .as_reader()
        .take((2 * MAX_TEXT + 1) as u64)
        .read_to_string(&mut text)
        .map_err(|e| FetchError::InvalidResponse(e.to_string()))?;
    if text.len() > 2 * MAX_TEXT {
        return Err(FetchError::InvalidResponse("歌词响应超过大小上限".into()));
    }
    serde_json::from_str(&text).map_err(|e| FetchError::InvalidResponse(e.to_string()))
}

fn clean_title(track: &str) -> String {
    static SUFFIX: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let suffix=SUFFIX.get_or_init(||regex::Regex::new(r"(?i)\s*[\(\[（【]\s*(?:official(?:\s+music)?\s+(?:video|audio)|lyrics?|lyric\s+video)\s*[\)\]）】]").unwrap());
    suffix
        .replace_all(track, "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn fetch_from(
    base: &str,
    track: &str,
    artist: &str,
    duration_secs: f64,
) -> Result<Lyrics, FetchError> {
    if track.trim().is_empty() {
        return Err(FetchError::NotFound);
    }
    let identity = song_identity(track, artist);
    let (query_title, query_artist) = search_terms(track, artist);
    let items = search(base, &query_title, &query_artist)?;
    lyrics_from_items(
        &lrclib_matches(items, track, &identity),
        track,
        duration_secs,
    )
}

/// LRCLIB 候选：先要求歌手完全相同，没有时再允许「播放器只报主艺人」的合唱署名。
fn lrclib_matches(
    items: Vec<serde_json::Value>,
    track: &str,
    identity: &(String, Vec<String>),
) -> Vec<serde_json::Value> {
    let pick = |lead_only| {
        items
            .iter()
            .filter(|item| {
                let name = item
                    .get("trackName")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                let singer = item
                    .get("artistName")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                credit_match(identity, track, &song_identity(name, singer), lead_only)
            })
            .cloned()
            .collect::<Vec<_>>()
    };
    let strict = pick(false);
    if strict.is_empty() {
        pick(true)
    } else {
        strict
    }
}

fn search(base: &str, track: &str, artist: &str) -> Result<Vec<serde_json::Value>, FetchError> {
    let url = format!(
        "{base}/api/search?track_name={}&artist_name={}",
        urlencode(track),
        urlencode(artist)
    );
    let arr = request_json(&url, base)?;
    arr.as_array()
        .cloned()
        .ok_or_else(|| FetchError::InvalidResponse("预期歌词列表".into()))
}

fn lyrics_from_items(
    items: &[serde_json::Value],
    track: &str,
    duration_secs: f64,
) -> Result<Lyrics, FetchError> {
    // LRCLIB 同一首韩文、日文歌常同时有原文和罗马音版本：原文优先，其次时长更接近。
    let mut synced: Option<(Lyrics, (bool, f64))> = None;
    let mut plain: Option<(Lyrics, f64)> = None;
    for it in items {
        let d = it.get("duration").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let score = if duration_secs > 0.0 {
            (d - duration_secs).abs()
        } else {
            0.0
        };
        if duration_secs > 0.0 && d > 0.0 && score > (duration_secs * 0.03).max(10.0) {
            continue;
        }
        if let Some(raw) = it.get("syncedLyrics").and_then(|v| v.as_str()) {
            let parsed = parse_lrc(raw);
            let rank = (romanized(track, &parsed), score);
            if !parsed.lines.is_empty()
                && synced
                    .as_ref()
                    .is_none_or(|(_, s)| !rank.0 & s.0 || rank.0 == s.0 && rank.1 < s.1)
            {
                synced = Some((parsed, rank));
            }
        }
        if let Some(raw) = it
            .get("plainLyrics")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
        {
            if plain.as_ref().is_none_or(|(_, s)| score < *s) {
                plain = Some((from_plain(raw), score));
            }
        }
    }
    synced
        .map(|(lyrics, _)| lyrics)
        .or(plain.map(|(lyrics, _)| lyrics))
        .ok_or(FetchError::NotFound)
}

fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char)
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn atomic_write(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    let pending = path.with_extension(format!("tmp-{}", std::process::id()));
    std::fs::write(&pending, bytes)?;
    std::fs::rename(pending, path)
}

impl Lyrics {
    pub fn rows(&self) -> impl Iterator<Item = &str> {
        self.lines.iter().map(|line| line.text.as_str())
    }
    pub fn line(&self, index: usize) -> Option<&str> {
        self.lines.get(index).map(|line| line.text.as_str())
    }
    pub fn at(&self, seconds: f32) -> Option<(usize, &str)> {
        if !self.synced {
            return None;
        }
        let index = self.index_at(seconds)?;
        Some((index, self.lines[index].text.as_str()))
    }
}

pub fn fetch_for_source(request: &Request) -> Result<Lyrics, FetchError> {
    take_trace();
    let _skip = SkipNegative::set(request.manual);
    let preferred = lyrix_source::fetch(request);
    if let Ok(lyrics) = &preferred {
        if lyrics.synced && !romanized(&request.title, lyrics) {
            return preferred;
        }
    }
    let result = fetch_legacy(request);
    let result = match result {
        Ok(lyrics) if lyrics.synced => Ok(lyrics),
        fallback => preferred.or(fallback),
    };
    let summary = outcome(&result);
    let steps = take_trace().join(" → ");
    let directory = crate::settings::data_dir().join("diagnostics");
    if std::fs::create_dir_all(&directory).is_ok() {
        use std::io::Write;
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(directory.join("lyrics.log"))
        {
            let _ = writeln!(
                file,
                "{} | {} | {} → {summary} {steps}",
                request.source, request.title, request.artist
            );
        }
    }
    result
}

fn fetch_legacy(request: &Request) -> Result<Lyrics, FetchError> {
    let Request {
        source,
        title: track,
        artist,
        song_id,
        ..
    } = request;
    let duration = request.duration as f64;
    if source.eq_ignore_ascii_case("cloudmusic.exe") {
        if let Some(id) = song_id.filter(|id| *id > 0) {
            let path = crate::settings::data_dir()
                .join("lyrics")
                .join(format!("netease-{id}.lrc"));
            if let Some(lyrics) = read_cache(&path) {
                return Ok(lyrics);
            }
            if let Ok(lyrics) = fetch_netease_song("https://music.163.com", id) {
                if lyrics.synced {
                    write_cache(&path, &lyrics);
                    return Ok(lyrics);
                }
            }
        }
    }
    if source.to_ascii_lowercase().contains("qqmusic") {
        let path = cache_path(track, artist, duration);
        if let Some(lyrics) = read_cache(&path).filter(|l| !romanized(track, l)) {
            return Ok(lyrics);
        }
        let preferred = fetch_qqmusic("https://c.y.qq.com", track, artist, duration);
        match preferred {
            Ok(lyrics) if lyrics.synced => {
                write_cache(&path, &lyrics);
                Ok(lyrics)
            }
            preferred => match fetch_online(track, artist, duration, Skip::QqMusic) {
                Ok(lyrics) => Ok(lyrics),
                Err(error) => preferred.or(Err(error)),
            },
        }
    } else {
        fetch(track, artist, duration)
    }
}
