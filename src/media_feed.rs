//! SMTC（Windows 媒体会话）轮询搬进子进程。
//!
//! WHY: WinRT 的媒体栈（Media_Control + 它拉起来的 COM/林间代理）实测占 ~50 MB
//! 常驻 RSS，而且这块内存由 COM 的堆持有，进程里 drop 掉 SessionManager 之后
//! 分配器也不会还给系统——参考 services::task 注释里 --fetch 的处理方式，凡是
//! "一次性成本高、结果很小"的 Windows API 都放到子进程，子进程退出即回收。
//!
//! 父子之间只有两条管道：
//! - 子 → 父：每行一条 JSON，`null` 表示当前没有会放；只在曲目真变了的时候才写
//!   （标题/艺人/播放态/时长变了，或进度漂移超过 1 s），所以父进程平时是静默的。
//! - 父 → 子：每行一条命令（`play` / `prev` / `next` / `seek:12.5`），转发给
//!   services::media_command。父进程关掉 stdin（或整个进程没了）子进程就退出，
//!   不会留下孤儿。

// 非 Windows 平台没有 SMTC，整块 Windows 专用
// 代码在那边只剩纯函数，别让 dead_code 刷屏。
#![cfg_attr(not(windows), allow(dead_code))]

use crate::services::{MediaAction, Track};
use serde::{Deserialize, Serialize};
use std::{
    io::{BufRead, BufReader, Write},
    sync::mpsc,
    thread,
    time::Duration,
};

/// Keeps the compact music face visible briefly after playback pauses.
#[derive(Default)]
pub(crate) struct MusicVisibility {
    paused_since: Option<std::time::Instant>,
    has_track: bool,
}

impl MusicVisibility {
    const PAUSE_DELAY: Duration = Duration::from_secs(10);

    pub(crate) fn observe(&mut self, track: Option<&Track>, now: std::time::Instant) {
        self.has_track = track.is_some_and(|track| !track.title.is_empty());
        if !self.has_track || track.is_some_and(|track| track.playing) {
            self.paused_since = None;
        } else {
            self.paused_since.get_or_insert(now);
        }
    }

    pub(crate) fn visible(&self, now: std::time::Instant) -> bool {
        self.has_track
            && self
                .paused_since
                .is_none_or(|since| now.saturating_duration_since(since) < Self::PAUSE_DELAY)
    }

    pub(crate) fn hide_after(&self, now: std::time::Instant) -> Option<Duration> {
        self.paused_since
            .and_then(|since| Self::PAUSE_DELAY.checked_sub(now.saturating_duration_since(since)))
            .filter(|remaining| !remaining.is_zero())
    }
}

/// 采样节奏：2 s 一轮，和原来 services::Media 的 recv_timeout 一致。
const POLL: Duration = Duration::from_millis(250);
/// 进度漂移阈值。低于 1 s 的差别对胶囊上的歌词/进度没意义，不值得一行 JSON。
const DRIFT: f32 = 1.0;
/// 子进程写 stdout 的上限。管道满了又没人读，说明父进程已经没了。
const WRITE_TIMEOUT: Duration = Duration::from_secs(60);

/// `Track` 里带着 `Instant`（进度基准时刻），过不了管道，所以子进程只发这五个值，
/// 父进程收到后用 `Track::new` 重新起算——`position()` 的语义因此保持不变。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct WireTrack {
    #[serde(default)]
    album: String,
    #[serde(default)]
    album_artist: String,
    #[serde(default)]
    can_seek: bool,
    #[serde(default = "default_playback_rate")]
    playback_rate: f32,
    #[serde(default)]
    song_id: Option<u64>,
    #[serde(default)]
    timeline_known: bool,
    #[serde(default)]
    source: String,
    #[serde(default)]
    cover_png: Option<String>,
    title: String,
    artist: String,
    playing: bool,
    elapsed: f32,
    duration: f32,
}

fn default_playback_rate() -> f32 {
    1.0
}

impl From<&Track> for WireTrack {
    fn from(track: &Track) -> Self {
        Self {
            album: track.album.clone(),
            album_artist: track.album_artist.clone(),
            can_seek: track.can_seek,
            playback_rate: track.playback_rate,
            song_id: track.song_id,
            timeline_known: track.timeline_known,
            source: track.source.clone(),
            cover_png: track.cover.as_ref().map(|cover| cover.as_ref().clone()),
            title: track.title.clone(),
            artist: track.artist.clone(),
            playing: track.playing,
            elapsed: track.position(),
            duration: track.duration,
        }
    }
}

impl WireTrack {
    /// 收端重建：`sampled` 取收到的那一刻，播放中的进度由 `Track::position` 续推。
    fn into_track(self) -> Track {
        let mut track = Track::new(
            self.title,
            self.artist,
            self.playing,
            self.elapsed,
            self.duration,
        );
        track.source = self.source;
        track.album = self.album;
        track.album_artist = self.album_artist;
        track.can_seek = self.can_seek;
        track.playback_rate = if self.playback_rate.is_finite() && self.playback_rate >= 0.0 {
            self.playback_rate
        } else {
            1.0
        };
        track.song_id = self.song_id;
        track.timeline_known = self.timeline_known;
        track.cover = self.cover_png.map(std::sync::Arc::new);
        track
    }
}

/// 是否值得写一行。`last` 为 `None` 表示还没发过任何东西——首帧必须发，否则父进程
/// 在"当前没在放歌"的情况下要等到第一首歌结束才知道状态。
fn should_emit(last: Option<&Option<WireTrack>>, current: &Option<WireTrack>) -> bool {
    let Some(last) = last else { return true };
    match (last, current) {
        (Some(last), Some(current)) => {
            last.title != current.title
                || last.album != current.album
                || last.album_artist != current.album_artist
                || last.can_seek != current.can_seek
                || last.playback_rate != current.playback_rate
                || last.song_id != current.song_id
                || last.timeline_known != current.timeline_known
                || last.source != current.source
                || last.cover_png != current.cover_png
                || last.artist != current.artist
                || last.playing != current.playing
                || last.duration != current.duration
                || (last.elapsed - current.elapsed).abs() > DRIFT
        }
        (None, None) => false,
        _ => true,
    }
}

/// 父进程发给子进程的命令行。和 `parse_command` 是一对，`seek` 用 f32 默认格式，
/// `format!("seek:{}", 12.5)` 就是 `seek:12.5`。
fn command_line(action: MediaAction) -> String {
    match action {
        MediaAction::Play => "play".into(),
        MediaAction::Prev => "prev".into(),
        MediaAction::Next => "next".into(),
        MediaAction::Seek(seconds) => format!("seek:{seconds}"),
    }
}

/// 解析一行命令。脏行返回 `None` 而不是报错：管道另一头出什么问题都不该让子进程退出。
fn parse_command(line: &str) -> Option<MediaAction> {
    let line = line.trim().to_ascii_lowercase();
    match line.as_str() {
        "play" | "toggle" | "pause" => Some(MediaAction::Play),
        "prev" | "previous" => Some(MediaAction::Prev),
        "next" => Some(MediaAction::Next),
        _ => {
            let seconds = line.strip_prefix("seek:")?.trim().parse::<f32>().ok()?;
            seconds
                .is_finite()
                .then(|| MediaAction::Seek(seconds.max(0.0)))
        }
    }
}

/// 常驻进程侧的门把手。`updates` 每来一条是 `Option<Track>`：`Some` 是在放的东西，
/// `None` 是"没有会话了"或者子进程已经退出。
pub struct MediaFeed {
    pub updates: mpsc::Receiver<Option<Track>>,
    /// 命令通道，`None` 表示子进程没起来（`start` 里 spawn 失败）。
    commands: Option<mpsc::Sender<(String, MediaAction)>>,
    child: Option<std::process::Child>,
}

impl MediaFeed {
    /// 拉起 `current_exe() --media` 并开始收会话。任何一步失败都返回一个通道已关闭的
    /// Feed，绝不 panic——媒体是锦上添花，不能拖垮胶囊。
    pub fn start(wake: impl Fn() + Send + 'static) -> Self {
        let (send, updates) = mpsc::channel();
        let Some((child, stdin, stdout)) = spawn_child() else {
            drop(send);
            return Self {
                updates,
                commands: None,
                child: None,
            };
        };
        let (command_send, command_receive) = mpsc::channel();
        spawn_writer(stdin, command_receive);
        spawn_reader(stdout, send, wake);
        Self {
            updates,
            commands: Some(command_send),
            child: Some(child),
        }
    }

    pub fn control(&self, source: &str, action: MediaAction) {
        if let Some(commands) = &self.commands {
            let _ = commands.send((source.to_owned(), action));
        }
    }
}

impl Drop for MediaFeed {
    fn drop(&mut self) {
        // 丢掉命令通道 → 写线程退出 → 子进程 stdin EOF → 子进程自己走。
        // `Child::wait` 会阻塞，回收必须甩到独立线程，否则这里就卡住 UI 线程了。
        self.commands = None;
        let Some(mut child) = self.child.take() else {
            return;
        };
        thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

/// 起子进程：stdin/stdout 走管道，stderr 丢掉（WinRT 的失败信息对用户没意义，
/// 留着就会弹控制台或写满父进程的重定向缓冲）。GUI 子系统进程加 CREATE_NO_WINDOW，
/// 否则会闪一个黑框。
#[cfg(windows)]
fn spawn_child() -> Option<(
    std::process::Child,
    std::process::ChildStdin,
    std::process::ChildStdout,
)> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    use std::{os::windows::process::CommandExt, process::Stdio};

    let exe = std::env::current_exe().ok()?;
    let mut child = std::process::Command::new(exe)
        .arg("--media")
        .env("NIEOLAND_MEDIA_PARENT_PID", std::process::id().to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .ok()?;
    let stdin = child.stdin.take()?;
    let stdout = child.stdout.take()?;
    Some((child, stdin, stdout))
}

/// 没有 SMTC 的平台不起子进程。
#[cfg(not(windows))]
fn spawn_child() -> Option<(
    std::process::Child,
    std::process::ChildStdin,
    std::process::ChildStdout,
)> {
    None
}

/// 写线程独占 stdin：`control` 只往通道里丢动作，管道写满也不会堵住渲染线程。
fn spawn_writer(
    mut stdin: std::process::ChildStdin,
    commands: mpsc::Receiver<(String, MediaAction)>,
) {
    thread::spawn(move || {
        while let Ok((source, action)) = commands.recv() {
            let message = serde_json::json!({"source":source,"command":command_line(action)});
            if writeln!(stdin, "{message}")
                .and_then(|()| stdin.flush())
                .is_err()
            {
                break;
            }
        }
        // 这里返回即 drop stdin：子进程读到 EOF 退出。
    });
}

/// 读线程：一行一条 JSON，`null` 就是无会话。子进程 EOF 时补一条 `None`，让 UI 知道
/// 媒体进程没了，不要一直挂着最后一首歌。
fn spawn_reader(
    stdout: std::process::ChildStdout,
    send: mpsc::Sender<Option<Track>>,
    wake: impl Fn() + Send + 'static,
) {
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            let Ok(wire) = serde_json::from_str::<Option<WireTrack>>(line.trim()) else {
                continue;
            };
            if send.send(wire.map(WireTrack::into_track)).is_err() {
                return;
            }
            wake();
        }
        let _ = send.send(None);
        wake();
    });
}

/// `--media` 的进程体：采样会话、按变化写行、再把命令转给 SMTC。父进程关掉 stdin
/// 就退出，所以父进程一死这里必定结束。
pub fn run_child() -> ! {
    // Waiting for parent exit must not block SMTC initialization and stdout.
    thread::spawn(watch_parent);
    std::process::exit(child_main())
}

/// 孤儿保护：父进程句柄上 `WaitForSingleObject`，父进程一消失就 `exit(0)`。
/// 和 src/live.rs 同一套做法；stdin EOF 是主路径，这只是保险（比如父进程被强杀，
/// 管道句柄还没回收的那一瞬间）。
#[cfg(windows)]
fn watch_parent() {
    use windows::Win32::{
        Foundation::CloseHandle,
        System::Threading::{OpenProcess, WaitForSingleObject, INFINITE, PROCESS_SYNCHRONIZE},
    };

    let Some(pid) = crate::env_value("MEDIA_PARENT_PID") else {
        return;
    };
    let Ok(pid) = pid.to_string_lossy().parse::<u32>() else {
        return;
    };
    // 句柄归这个子进程所有，子进程退出时由系统关掉。
    let Ok(parent) = (unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }) else {
        return;
    };
    unsafe {
        WaitForSingleObject(parent, INFINITE);
        let _ = CloseHandle(parent);
    }
    std::process::exit(0);
}

#[cfg(not(windows))]
fn watch_parent() {}

/// 子进程主体。COM 必须在本线程初始化（MTA），`SessionManager` 也只能在它之上用；
/// 采样循环本身跑在主线程，命令转发同样在主线程，避免 Session 跨线程。
#[cfg(windows)]
fn child_main() -> i32 {
    use windows::{
        Media::Control::GlobalSystemMediaTransportControlsSessionManager as SessionManager,
        Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED},
    };

    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
    let manager: Option<SessionManager> = SessionManager::RequestAsync()
        .ok()
        .and_then(|operation| operation.get().ok());

    // Daozai keeps transport controls off the metadata/cover polling lane.
    let stopped = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop = stopped.clone();
    let sampler = thread::current();
    let wake = sampler.clone();
    let control_manager = manager.clone();
    thread::spawn(move || {
        let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
        let stdin = std::io::stdin();
        for line in stdin.lock().lines() {
            let Ok(line) = line else {
                break;
            };
            let value = serde_json::from_str::<serde_json::Value>(&line).ok();
            let source = value
                .as_ref()
                .and_then(|v| v["source"].as_str())
                .unwrap_or_default();
            let command = value
                .as_ref()
                .and_then(|v| v["command"].as_str())
                .unwrap_or(line.as_str());
            let Some(action) = parse_command(command) else {
                continue;
            };
            let session = if source.is_empty() {
                crate::services::active_session(&control_manager)
            } else {
                control_manager
                    .as_ref()
                    .and_then(|manager| manager.GetSessions().ok())
                    .and_then(|sessions| {
                        sessions.into_iter().find(|session| {
                            session
                                .SourceAppUserModelId()
                                .ok()
                                .is_some_and(|id| id.to_string_lossy() == source)
                        })
                    })
            };
            let success =
                session.is_some_and(|session| crate::services::media_command_to(session, action));
            if !success && source.eq_ignore_ascii_case("cloudmusic.exe") {
                crate::netease_playback::control(action);
            }
            wake.unpark();
        }
        stop.store(true, std::sync::atomic::Ordering::Release);
        wake.unpark();
        if initialized {
            unsafe {
                CoUninitialize();
            }
        }
    });
    let mut events = manager
        .as_ref()
        .map(|manager| MediaEvents::new(manager.clone(), sampler));
    let mut native = crate::netease_playback::Reader::default();
    let mut last: Option<Option<WireTrack>> = None;
    let mut artwork = crate::media_artwork::Artwork::new();
    let code = loop {
        if stopped.load(std::sync::atomic::Ordering::Acquire) {
            break 0;
        }
        let session = crate::services::active_session(&manager);
        if let Some(events) = &mut events {
            events.bind(session.as_ref());
        }
        let selected_source = session
            .as_ref()
            .and_then(|session| {
                session
                    .SourceAppUserModelId()
                    .ok()
                    .map(|id| id.to_string_lossy())
            })
            .unwrap_or_default();
        let mut track = session.clone().and_then(crate::services::track);
        if let Some(local) = native.poll() {
            let use_local = selected_source.eq_ignore_ascii_case("cloudmusic.exe")
                && track.as_ref().is_none_or(|track| {
                    track.source.eq_ignore_ascii_case("cloudmusic.exe")
                        && crate::music_lyrics::same_song(&track.title, "", &local.title, "")
                });
            if use_local {
                track = Some(native_track(local, native.artwork_url(), track.as_ref()));
            }
        }
        if let (Some(session), Some(track)) = (session, track.as_mut()) {
            if session
                .SourceAppUserModelId()
                .ok()
                .is_some_and(|id| id.to_string_lossy() == track.source)
            {
                track.cover = artwork.poll(session, track);
            }
        }
        let current = track.as_ref().map(WireTrack::from);
        if should_emit(last.as_ref(), &current) {
            let line = serde_json::to_string(&current).unwrap_or_else(|_| "null".into());
            if !emit_line(&line) {
                break 1;
            }
            last = Some(current);
        }
        thread::park_timeout(POLL);
    };
    drop(events);
    drop(manager);
    if com {
        unsafe {
            CoUninitialize();
        }
    }
    code
}

#[cfg(windows)]
fn native_track(
    local: crate::netease_playback::NowPlaying,
    artwork: &str,
    smtc: Option<&Track>,
) -> Track {
    let position = local.position
        + if local.playing {
            local
                .sampled_at
                .map_or(0.0, |at| at.elapsed().as_secs_f64())
        } else {
            0.0
        };
    let mut current = Track::new(
        local.title,
        local.artist,
        local.playing,
        position as f32,
        local.duration as f32,
    );
    current.source = local.source;
    current.album = local.album;
    if let Some(smtc) = smtc.filter(|track| track.source.eq_ignore_ascii_case(&current.source)) {
        current.can_seek = smtc.can_seek;
        if current.album.is_empty() {
            current.album = smtc.album.clone();
        }
        current.album_artist = smtc.album_artist.clone();
    }
    current.song_id = local.song_id;
    current.cover_url = artwork.to_owned();
    current
}

/// 没有 SMTC 的平台：没有东西可采样，只等 stdin 关闭。
#[cfg(not(windows))]
fn child_main() -> i32 {
    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        if line.is_err() {
            break;
        }
    }
    0
}

/// 写一行并 flush。写放在独立线程里等，才能给"父进程没了"设一个上限——直接
/// `write_all` 在管道满时会无限阻塞。
#[cfg(windows)]
fn emit_line(line: &str) -> bool {
    let line = line.to_owned();
    let (done, wait) = mpsc::channel();
    thread::spawn(move || {
        let mut out = std::io::stdout().lock();
        let ok = out
            .write_all(line.as_bytes())
            .and_then(|()| out.write_all(b"\n"))
            .and_then(|()| out.flush())
            .is_ok();
        let _ = done.send(ok);
    });
    matches!(wait.recv_timeout(WRITE_TIMEOUT), Ok(true))
}

// Adapted from Daozai src/smtc.rs MediaEvents (MIT, assets/daozai.LICENSE).
#[cfg(windows)]
struct MediaEvents {
    manager: windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager,
    tokens: [Option<i64>; 2],
    current: Option<(
        windows::Media::Control::GlobalSystemMediaTransportControlsSession,
        [Option<i64>; 3],
    )>,
    wake: std::thread::Thread,
}
#[cfg(windows)]
impl MediaEvents {
    fn new(
        manager: windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager,
        wake: std::thread::Thread,
    ) -> Self {
        use windows::Foundation::TypedEventHandler;
        let a = wake.clone();
        let b = wake.clone();
        let tokens = [
            manager
                .SessionsChanged(&TypedEventHandler::new(move |_, _| {
                    a.unpark();
                    Ok(())
                }))
                .ok(),
            manager
                .CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
                    b.unpark();
                    Ok(())
                }))
                .ok(),
        ];
        Self {
            manager,
            tokens,
            current: None,
            wake,
        }
    }
    fn release_session(&mut self) {
        if let Some((session, tokens)) = self.current.take() {
            if let Some(token) = tokens[0] {
                let _ = session.RemoveMediaPropertiesChanged(token);
            }
            if let Some(token) = tokens[1] {
                let _ = session.RemovePlaybackInfoChanged(token);
            }
            if let Some(token) = tokens[2] {
                let _ = session.RemoveTimelinePropertiesChanged(token);
            }
        }
    }
    fn bind(
        &mut self,
        session: Option<&windows::Media::Control::GlobalSystemMediaTransportControlsSession>,
    ) {
        if self.current.as_ref().map(|(old, _)| old) == session {
            return;
        }
        self.release_session();
        if let Some(session) = session {
            use windows::Foundation::TypedEventHandler;
            let a = self.wake.clone();
            let b = self.wake.clone();
            let c = self.wake.clone();
            let tokens = [
                session
                    .MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
                        a.unpark();
                        Ok(())
                    }))
                    .ok(),
                session
                    .PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
                        b.unpark();
                        Ok(())
                    }))
                    .ok(),
                session
                    .TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| {
                        c.unpark();
                        Ok(())
                    }))
                    .ok(),
            ];
            self.current = Some((session.clone(), tokens));
        }
    }
}
#[cfg(windows)]
impl Drop for MediaEvents {
    fn drop(&mut self) {
        self.release_session();
        if let Some(token) = self.tokens[0] {
            let _ = self.manager.RemoveSessionsChanged(token);
        }
        if let Some(token) = self.tokens[1] {
            let _ = self.manager.RemoveCurrentSessionChanged(token);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(windows)]
    fn native_logs_only_allow_seeking_through_a_matching_capable_smtc_session() {
        let local = crate::netease_playback::NowPlaying {
            title: "Song".into(),
            artist: "Artist".into(),
            album: "Native Album".into(),
            source: "cloudmusic.exe".into(),
            ..Default::default()
        };
        assert!(!native_track(local.clone(), "", None).can_seek);
        let mut smtc = Track::new("Song".into(), "Artist".into(), true, 0.0, 60.0);
        smtc.source = "cloudmusic.exe".into();
        assert!(!native_track(local.clone(), "", Some(&smtc)).can_seek);
        smtc.can_seek = true;
        assert!(native_track(local.clone(), "", Some(&smtc)).can_seek);
        smtc.source = "Spotify.exe".into();
        let track = native_track(local, "", Some(&smtc));
        assert!(!track.can_seek);
        assert_eq!(track.album, "Native Album");
    }

    #[test]
    fn music_pause_hides_after_ten_seconds_without_resetting_on_updates() {
        let start = std::time::Instant::now();
        let mut visibility = MusicVisibility::default();
        let mut track = Track::new("Song".into(), "Artist".into(), true, 0.0, 60.0);
        visibility.observe(Some(&track), start);
        assert!(visibility.visible(start));
        assert!(visibility.hide_after(start).is_none());
        track.playing = false;
        visibility.observe(Some(&track), start);
        visibility.observe(Some(&track), start + Duration::from_secs(9));
        assert!(visibility.visible(start + Duration::from_millis(9999)));
        assert_eq!(
            visibility.hide_after(start + Duration::from_secs(9)),
            Some(Duration::from_secs(1))
        );
        assert!(!visibility.visible(start + Duration::from_secs(10)));
        assert!(visibility
            .hide_after(start + Duration::from_secs(10))
            .is_none());
        track.playing = true;
        visibility.observe(Some(&track), start + Duration::from_secs(11));
        assert!(visibility.visible(start + Duration::from_secs(11)));
        assert!(visibility
            .hide_after(start + Duration::from_secs(11))
            .is_none());
        track.playing = false;
        visibility.observe(Some(&track), start + Duration::from_secs(12));
        assert!(visibility.visible(start + Duration::from_secs(21)));
        assert!(!visibility.visible(start + Duration::from_secs(22)));
    }

    #[test]
    fn music_pause_cancels_on_resume_or_session_removal() {
        let start = std::time::Instant::now();
        let mut visibility = MusicVisibility::default();
        let mut track = Track::new("Song".into(), "Artist".into(), false, 0.0, 60.0);
        assert!(!visibility.visible(start));
        visibility.observe(Some(&track), start);
        track.playing = true;
        visibility.observe(Some(&track), start + Duration::from_secs(5));
        assert!(visibility.visible(start + Duration::from_secs(20)));
        visibility.observe(None, start + Duration::from_secs(21));
        assert!(!visibility.visible(start + Duration::from_secs(21)));
        assert!(visibility
            .hide_after(start + Duration::from_secs(21))
            .is_none());
        track.title.clear();
        visibility.observe(Some(&track), start + Duration::from_secs(22));
        assert!(!visibility.visible(start + Duration::from_secs(22)));
    }

    fn wire(title: &str, playing: bool, elapsed: f32) -> WireTrack {
        WireTrack {
            album: String::new(),
            album_artist: String::new(),
            can_seek: false,
            playback_rate: 1.0,
            song_id: None,
            timeline_known: true,
            source: String::new(),
            cover_png: None,
            title: title.into(),
            artist: "YOASOBI".into(),
            playing,
            elapsed,
            duration: 261.0,
        }
    }

    #[test]
    fn wire_track_round_trips_through_json() {
        let mut track = Track::new("夜に駆ける".into(), "YOASOBI".into(), true, 12.5, 261.0);
        track.album = "THE BOOK".into();
        track.album_artist = "YOASOBI".into();
        track.source = "Spotify.exe".into();
        track.can_seek = true;
        track.playback_rate = 1.5;
        let line = serde_json::to_string(&WireTrack::from(&track)).unwrap();
        let back = serde_json::from_str::<WireTrack>(&line).unwrap();
        assert_eq!(back.title, "夜に駆ける");
        assert_eq!(back.artist, "YOASOBI");
        assert!(back.playing);
        assert_eq!(back.duration, 261.0);
        assert!((back.elapsed - 12.5).abs() < 1e-4);
        // 过了管道之后进度从"收到那一刻"重新起算。
        let rebuilt = back.into_track();
        assert_eq!(rebuilt.album, "THE BOOK");
        assert_eq!(rebuilt.source, "Spotify.exe");
        assert!(rebuilt.can_seek);
        assert_eq!(rebuilt.playback_rate, 1.5);
        assert!((rebuilt.position() - 12.5).abs() < 0.5);
    }

    #[test]
    fn null_line_means_no_session() {
        let line = serde_json::to_string(&None::<WireTrack>).unwrap();
        assert_eq!(line, "null");
        assert!(serde_json::from_str::<Option<WireTrack>>(&line)
            .unwrap()
            .is_none());
    }

    #[test]
    fn seek_command_carries_seconds() {
        assert!(
            matches!(parse_command("seek:12.5"), Some(MediaAction::Seek(s)) if (s - 12.5).abs() < 1e-4)
        );
        assert!(
            matches!(parse_command(" seek: 3 "), Some(MediaAction::Seek(s)) if (s - 3.0).abs() < 1e-4)
        );
        assert!(matches!(parse_command("play"), Some(MediaAction::Play)));
        assert!(matches!(parse_command("PREV"), Some(MediaAction::Prev)));
        assert!(matches!(parse_command("next"), Some(MediaAction::Next)));
        assert!(parse_command("seek:abc").is_none());
        assert!(parse_command("seek:nan").is_none());
        assert!(parse_command("volume:9").is_none());
        assert!(parse_command("   ").is_none());
        // 发出去的格式必须能被自己解析回来。
        assert!(matches!(
            parse_command(&command_line(MediaAction::Seek(12.5))),
            Some(MediaAction::Seek(s)) if (s - 12.5).abs() < 1e-4
        ));
    }

    #[test]
    fn only_changed_tracks_are_emitted() {
        let first = Some(wire("a", true, 10.0));
        // 首帧一定要发，即便内容为空。
        assert!(should_emit(None, &first));
        assert!(should_emit(None, &None));
        // 一模一样：不发。
        assert!(!should_emit(Some(&first), &first));
        // 1 s 以内的漂移：不发。
        let drift = Some(wire("a", true, 10.9));
        assert!(!should_emit(Some(&first), &drift));
        // 超过 1 s：发。
        let later = Some(wire("a", true, 11.5));
        assert!(should_emit(Some(&first), &later));
        // 标题/播放态变了：发。
        assert!(should_emit(Some(&first), &Some(wire("b", true, 10.0))));
        assert!(should_emit(Some(&first), &Some(wire("a", false, 10.0))));
        // 会话没了 / 又出现了：发。
        assert!(should_emit(Some(&first), &None));
        assert!(should_emit(Some(&None), &first));
        assert!(!should_emit(Some(&None), &None));
    }
}
