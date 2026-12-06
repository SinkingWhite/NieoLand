use crate::{
    clipboard,
    geometry::{self, Edge, Spring},
    live, native, notices,
    services::{self, ResidentFetch},
    settings,
    theme::{self, Palette},
    tray,
};
use eframe::egui::{pos2, vec2, Color32, Pos2, Rect, Vec2};
use std::{
    cell::RefCell,
    collections::HashSet,
    hash::{DefaultHasher, Hash, Hasher},
    io::Write,
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicU32, Ordering},
    sync::mpsc::Receiver,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tray_icon::menu::ContextMenu;
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{
        Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, SIZE, WPARAM},
        Graphics::Gdi::*,
        System::{
            DataExchange::AddClipboardFormatListener, LibraryLoader::GetModuleHandleW,
            SystemInformation::GetLocalTime,
        },
        UI::{
            HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2},
            Input::KeyboardAndMouse::{
                GetDoubleClickTime, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE,
                TRACKMOUSEEVENT,
            },
            WindowsAndMessaging::*,
        },
    },
};

pub const RENDERER_READY: u32 = WM_APP + 2;
pub const CAPTION_TOGGLE: u32 = WM_APP + 5;
const WAKE: u32 = WM_APP + 3;
const TRAY_EVENT: u32 = WM_APP + 1;
const HOVER: usize = 1;
const CLOCK: usize = 2;
const CYCLE: usize = 3;
const WORKER: usize = 4;
const PET: usize = 5;
const HOLD: usize = 6;
const SERVICES: usize = 7;
const WEATHER: usize = 8;
const STOCKS: usize = 9;
const MUSIC: usize = 10;
const ACTIVITY: usize = 11;
const AUDIO: usize = 12;
const CLICK: usize = 13;
const CAPTION: usize = 14;
const DRIP: usize = 15;
const TOASTS: usize = 16;
const PREVIEW: usize = 17;
const APPROACH: usize = 18;
const MUSIC_HIDE: usize = 19;
const CODE_NOTICE: usize = 20;
const DATA_READY: u32 = WM_APP + 4;
const WM_MOUSELEAVE: u32 = 0x02a3;
static SHELL_MESSAGE: AtomicU32 = AtomicU32::new(0);

thread_local! {
    static EVENTS: RefCell<Vec<(u32, usize)>> = const { RefCell::new(Vec::new()) };
}

pub fn notify(handle: isize, event: u32) {
    notify_with_value(handle, event, 0);
}

pub fn notify_with_value(handle: isize, event: u32, value: usize) {
    unsafe {
        let _ = PostMessageW(
            Some(HWND(handle as *mut _)),
            event,
            WPARAM(value),
            LPARAM(0),
        );
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg != 0 && msg == SHELL_MESSAGE.load(Ordering::Relaxed) && wp.0 == 0x8006 {
        EVENTS.with(|events| events.borrow_mut().push((msg, lp.0 as usize)));
        return LRESULT(0);
    }
    match msg {
        WM_CLOSE | WM_PAINT | WM_TIMER | WM_MOUSEMOVE | WM_MOUSELEAVE | WM_MOUSEWHEEL
        | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_RBUTTONUP | WM_DISPLAYCHANGE
        | WM_CLIPBOARDUPDATE | WM_HOTKEY | TRAY_EVENT | RENDERER_READY | WAKE | DATA_READY
        | CAPTION_TOGGLE => {
            EVENTS.with(|events| events.borrow_mut().push((msg, wp.0)));
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe {
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

pub fn run() -> windows::core::Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let mut profile = DefaultHasher::new();
        settings::data_dir().hash(&mut profile);
        let class = HSTRING::from(format!("NieoLand.Compact.{:016x}", profile.finish()));
        let class_name = PCWSTR(class.as_ptr());
        let existing = FindWindowW(class_name, PCWSTR::null());
        if let Ok(existing) = existing {
            notify(existing.0 as isize, WAKE);
            return Ok(());
        }
        let instance: HINSTANCE = GetModuleHandleW(PCWSTR::null())?.into();
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            lpszClassName: class_name,
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            style: CS_DBLCLKS,
            ..Default::default()
        });
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
            class_name,
            w!("NieoLand"),
            WS_POPUP,
            0,
            0,
            150,
            34,
            None,
            None,
            Some(instance),
            None,
        )?;
        let config = settings::Settings::load();
        let _mail_background = services::mail::start_background();
        live::reset();
        let monitor = native::monitor_named(&config.island.screen_name);
        let handle = hwnd.0 as isize;
        let tray = tray::Tray::new(&config.island, move || notify(handle, TRAY_EVENT));
        let mut resident = Resident {
            hwnd,
            config,
            monitor,
            tray,
            child: None,
            caption_child: None,
            caption_state: live::State::default(),
            caption_visible: false,
            bounds: Rect::NOTHING,
            body: Rect::NOTHING,
            pointer_inside: false,
            pressed: None,
            dragging: false,
            connected: true,
            drip: None,
            last_pointer: Pos2::ZERO,
            pet_near: false,
            mood: 0,
            pet_started: Instant::now(),
            blink: false,
            compact: CompactServices::default(),
            backdrop: Color32::from_gray(64),
            preview: None,
            outline: Vec::new(),
            drip_outline: Vec::new(),
            renderer_retry: None,
            preload: None,
            approach_sample: None,
            approach_next: Instant::now(),
            renderer_backend: if std::env::var_os("WGPU_BACKEND").is_none() {
                RendererBackend::Direct3D12
            } else {
                RendererBackend::Automatic
            },
        };
        resident.place(None);
        resident.sample_backdrop();
        resident.apply_settings();
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        resident.redraw();
        resident.timer(SERVICES, 500);
        let _ = AddClipboardFormatListener(hwnd);
        SHELL_MESSAGE.store(RegisterWindowMessageW(w!("SHELLHOOK")), Ordering::Relaxed);
        let _ = RegisterShellHookWindow(hwnd);
        native::hotkeys(hwnd, &resident.config.hotkeys);
        if resident.config.island.expand_mode == "always" {
            resident.expand(false);
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
            let events = EVENTS.with(|events| std::mem::take(&mut *events.borrow_mut()));
            for (message, data) in events {
                if !resident.event(message, data) {
                    resident.close_worker();
                    resident.close_caption();
                    DestroyWindow(hwnd)?;
                    return Ok(());
                }
            }
        }
    }
    Ok(())
}

struct Resident {
    hwnd: HWND,
    config: settings::Settings,
    monitor: native::Monitor,
    tray: tray::Tray,
    child: Option<Child>,
    caption_child: Option<Child>,
    caption_state: live::State,
    caption_visible: bool,
    bounds: Rect,
    body: Rect,
    pointer_inside: bool,
    pressed: Option<(Pos2, Vec2)>,
    dragging: bool,
    connected: bool,
    drip: Option<(f32, Instant)>,
    last_pointer: Pos2,
    pet_near: bool,
    mood: usize,
    pet_started: Instant,
    blink: bool,
    compact: CompactServices,
    backdrop: Color32,
    preview: Option<Preview>,
    outline: Vec<Pos2>,
    drip_outline: Vec<Pos2>,
    renderer_retry: Option<RendererRetry>,
    preload: Option<Preload>,
    approach_sample: Option<(Pos2, Instant)>,
    approach_next: Instant,
    renderer_backend: RendererBackend,
}

#[derive(Clone, Copy)]
enum RendererBackend {
    Direct3D12,
    Vulkan,
    Automatic,
}

impl RendererBackend {
    fn explicit(self) -> Option<&'static str> {
        match self {
            Self::Direct3D12 => Some("dx12"),
            Self::Vulkan => Some("vulkan"),
            Self::Automatic => None,
        }
    }

    fn fallback(self) -> Option<Self> {
        match self {
            Self::Direct3D12 => Some(Self::Vulkan),
            Self::Vulkan => Some(Self::Automatic),
            Self::Automatic => None,
        }
    }
}

struct Preview {
    width: Spring,
    height: Spring,
    compact_alpha: Spring,
    nav_alpha: Spring,
    pressed_page: Option<usize>,
    frame_at: Instant,
}

struct RendererRetry {
    requested_at: Instant,
    keep_open: bool,
    backdrop: [u8; native::BACKDROP_BYTES],
    probe: Option<Receiver<bool>>,
    rejected: bool,
}

struct Preload {
    child: Child,
    target: Vec2,
    backdrop: [u8; native::BACKDROP_BYTES],
    approach_deadline: Option<Instant>,
}

type ToastWindows = Vec<(u32, usize)>;

#[derive(Default)]
struct CompactServices {
    weather: Option<(f32, u16)>,
    forecast: Option<Receiver<Option<(f32, u16)>>>,
    quotes: Option<Receiver<Vec<services::Quote>>>,
    stock_alerts: Option<services::StockAlerts>,
    media: Option<services::Media>,
    track: Option<services::Track>,
    music_visibility: crate::media_feed::MusicVisibility,
    lyrics: Option<services::Lyrics>,
    lyrics_job: Option<Receiver<Option<services::Lyrics>>>,
    lyric_index: Option<usize>,
    previous_lyric: Option<usize>,
    lyric_width: Option<f32>,
    lyric_started: Option<Instant>,
    audio: Option<(f32, bool)>,
    audio_job: Option<Receiver<(f32, bool)>>,
    activity: Option<Activity>,
    toast_job: Option<Receiver<Option<ToastWindows>>>,
    toast_seen: Option<HashSet<u32>>,
    last_notice: [Option<Instant>; 3],
    code_seen: Option<(u64, String)>,
    code_initialized: bool,
    clipboard_translation: Option<Receiver<Result<String, String>>>,
}

struct Activity {
    title: String,
    subtitle: String,
    glyph: char,
    color: Option<Color32>,
    subtitle_color: Option<Color32>,
    volume: Option<f32>,
    copy_code: bool,
    duration: f32,
    width: f32,
    started: Instant,
}

impl Activity {
    fn text(glyph: char, title: String) -> Self {
        Self {
            title,
            subtitle: String::new(),
            glyph,
            color: None,
            subtitle_color: None,
            volume: None,
            copy_code: false,
            duration: 2.3,
            width: 280.0,
            started: Instant::now(),
        }
    }
}

impl Resident {
    fn start_job<T: Send + 'static>(
        &self,
        job: impl FnOnce() -> T + Send + 'static,
    ) -> Receiver<T> {
        let hwnd = self.hwnd.0 as isize;
        services::task(move || notify(hwnd, DATA_READY), job)
    }

    fn view(&self) -> &str {
        if self.caption_visible {
            "subtitle"
        } else if (self.config.media.auto_show || self.config.island.compact_view == "music")
            && self.compact.music_visibility.visible(Instant::now())
        {
            "music"
        } else if self.config.island.compact_view == "music" {
            "clock"
        } else {
            &self.config.island.compact_view
        }
    }

    fn current_lyric(&self) -> Option<(usize, &str)> {
        self.compact
            .lyrics
            .as_ref()?
            .at(self.compact.track.as_ref()?.position())
    }

    fn play_hit(&self, cursor: Pos2) -> bool {
        if self.view() != "music"
            || self.config.island.edge_strip
            || self.compact.activity.is_some()
        {
            return false;
        }
        let point = ((cursor - self.bounds.min) / self.monitor.scale).to_pos2();
        Rect::from_min_max(
            pos2(self.body.right() - 38.0, self.body.top()),
            self.body.right_bottom(),
        )
        .contains(point)
    }

    fn music_timer(&self) {
        self.cancel(MUSIC);
        if self.child.is_none()
            && !self.config.island.edge_strip
            && self.view() == "music"
            && self.compact.track.as_ref().is_some_and(|t| t.playing)
        {
            self.timer(MUSIC, 33);
        }
    }

    fn activity(&mut self, glyph: char, title: String) {
        self.show_activity(Activity::text(glyph, title));
    }

    fn show_activity(&mut self, mut activity: Activity) {
        if activity.copy_code {
            self.cancel_hover();
        }
        if self.config.island.edge_strip || self.child.is_some() || self.dragging {
            return;
        }
        if activity.volume.is_none() {
            let scale = self.monitor.scale;
            let font = theme::native_cjk();
            let content = unsafe {
                let dc = GetDC(Some(self.hwnd));
                let title = text_width(
                    dc,
                    [activity.title.as_str()],
                    ((if activity.copy_code { 20.0 } else { 13.0 }) * scale).round() as i32,
                    font,
                );
                let subtitle = text_width(
                    dc,
                    [activity.subtitle.as_str()],
                    (12.0 * scale).round() as i32,
                    font,
                );
                let _ = ReleaseDC(Some(self.hwnd), dc);
                (title + subtitle) as f32 / scale
            };
            activity.width = (94.0 + content).clamp(220.0, 460.0);
        }
        self.compact.activity = Some(activity);
        self.timer(ACTIVITY, 16);
        self.place(None);
    }

    fn code_active(&self) -> bool {
        self.config.island.compact_verification_codes
            && self
                .compact
                .activity
                .as_ref()
                .is_some_and(|a| a.copy_code && a.started.elapsed().as_secs_f32() < a.duration)
    }
    fn poll_codes(&mut self) {
        if !self.config.island.compact_verification_codes
            && self.compact.activity.as_ref().is_some_and(|a| a.copy_code)
        {
            self.compact.activity = None;
            if self.child.is_none() {
                self.place(None);
            }
        }
        let events = notices::read();
        let now = services::mail::epoch();
        let initialized = std::mem::replace(&mut self.compact.code_initialized, true);
        let Some(notice) = events.iter().find(|n| n.popup_code(now).is_some()) else {
            return;
        };
        let code = notice.popup_code(now).unwrap_or_default();
        let key = (notice.received_ms, code.clone());
        let previous = self.compact.code_seen.replace(key.clone());
        if !initialized
            || previous == Some(key)
            || !self.config.island.compact_verification_codes
            || self.child.is_some()
        {
            return;
        }
        self.show_activity(Activity {
            subtitle: "验证码 · 点击复制".into(),
            copy_code: true,
            duration: 8.0,
            color: Some(Color32::from_rgb(255, 159, 10)),
            ..Activity::text('\u{e715}', code)
        });
    }

    fn notice(&mut self, group: usize) {
        let Some(slot) = self.compact.last_notice.get_mut(group) else {
            return;
        };
        if slot.is_some_and(|time| time.elapsed().as_millis() < 2500) {
            return;
        }
        *slot = Some(Instant::now());
        notices::add(group);
        let (name, _, glyph, [r, g, b]) = notices::GROUPS[group];
        let show_body = self.config.island.compact_message_mode == "body";
        let body = if show_body {
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            notices::read()
                .into_iter()
                .find(|notice| {
                    notice.group == group
                        && !notice.body.trim().is_empty()
                        && now_ms.saturating_sub(notice.received_ms) < 5000
                })
                .map(|notice| {
                    if notice.detected_code().is_some() {
                        "收到验证码消息".into()
                    } else {
                        notice.body.chars().take(28).collect()
                    }
                })
        } else {
            None
        };
        self.show_activity(Activity {
            subtitle: body.unwrap_or_else(|| (if group == 2 { "新邮件" } else { "新消息" }).into()),
            color: Some(Color32::from_rgb(r, g, b)),
            duration: 4.0,
            ..Activity::text(glyph, name.into())
        });
    }

    fn update_services(&mut self) {
        fn read<T>(job: &mut Option<Receiver<T>>) -> Option<T> {
            let data = job.as_ref()?.try_recv();
            if !matches!(data, Err(std::sync::mpsc::TryRecvError::Empty)) {
                *job = None;
            }
            data.ok()
        }
        let probe = self
            .renderer_retry
            .as_mut()
            .and_then(|retry| read(&mut retry.probe));
        if let Some(white) = probe {
            if white {
                if let Some(retry) = &mut self.renderer_retry {
                    retry.rejected = true;
                }
                self.tick(WORKER);
            } else {
                self.reveal_renderer();
            }
        }
        let mut content_changed = false;
        if let Some(result) = read(&mut self.compact.clipboard_translation) {
            let text: String = result
                .unwrap_or_else(|error| error)
                .chars()
                .take(65)
                .collect();
            self.activity('\u{f2b7}', text);
        }
        if let Some(toasts) = read(&mut self.compact.toast_job) {
            if let Some(toasts) = toasts {
                let current = toasts.iter().map(|(id, _)| *id).collect();
                if let Some(previous) = self.compact.toast_seen.replace(current) {
                    for (id, group) in toasts {
                        if !previous.contains(&id) {
                            self.notice(group);
                        }
                    }
                }
            } else {
                self.cancel(TOASTS);
            }
        }
        if let Some(weather) = read(&mut self.compact.forecast) {
            content_changed = self.compact.weather != weather;
            self.compact.weather = weather;
        }
        if let Some(quotes) = read(&mut self.compact.quotes) {
            let alerts = self
                .compact
                .stock_alerts
                .get_or_insert_with(services::StockAlerts::read);
            let palette = theme::resolve::resolve(
                &self.config.appearance,
                &self.config.island.theme,
                self.backdrop,
            )
            .palette;
            for (title, subtitle, positive) in alerts.update(&self.config.stocks, &quotes) {
                let color = palette.stock_change(positive);
                self.show_activity(Activity {
                    subtitle,
                    color: Some(color),
                    subtitle_color: Some(color),
                    duration: 5.0,
                    ..Activity::text('\u{eafc}', title)
                });
            }
        }
        if let Some((level, muted)) = read(&mut self.compact.audio_job) {
            let changed =
                self.compact
                    .audio
                    .replace((level, muted))
                    .is_some_and(|(previous, was_muted)| {
                        (previous - level).abs() > 0.005 || was_muted != muted
                    });
            if changed {
                let text = if muted {
                    "静音".into()
                } else {
                    format!("{:.0}", level * 100.0)
                };
                self.show_activity(Activity {
                    volume: Some(level),
                    duration: 1.8,
                    ..Activity::text(if muted { '\u{e74f}' } else { '\u{e767}' }, text)
                });
            }
        }
        if let Some(lyrics) = read(&mut self.compact.lyrics_job) {
            self.compact.lyric_width = lyrics.as_ref().map(|lyrics| self.measure_lyrics(lyrics));
            self.compact.lyrics = lyrics;
            self.compact.lyric_index = None;
            self.compact.previous_lyric = None;
            content_changed = true;
        }
        if let Some(track) = self
            .compact
            .media
            .as_ref()
            .and_then(|media| media.updates.try_iter().last())
        {
            let song_key = |track: &services::Track| (track.title.clone(), track.artist.clone());
            if track.as_ref().map(song_key) != self.compact.track.as_ref().map(song_key) {
                self.compact.lyrics = None;
                self.compact.lyrics_job = None;
                self.compact.lyric_index = None;
                self.compact.previous_lyric = None;
                self.compact.lyric_width = None;
                self.compact.lyric_started = Some(Instant::now());
                if let Some(track) = &track {
                    if self.config.media.lyrics {
                        let (title, artist) = song_key(track);
                        let duration = track.duration;
                        self.compact.lyrics_job = Some(self.start_job(move || {
                            services::fetch_for_resident(ResidentFetch::Lyrics(
                                title, artist, duration,
                            ))
                            .flatten()
                        }));
                    }
                }
            }
            self.compact.track = track;
            let now = Instant::now();
            self.compact
                .music_visibility
                .observe(self.compact.track.as_ref(), now);
            self.cancel(MUSIC_HIDE);
            if let Some(delay) = self.compact.music_visibility.hide_after(now) {
                self.timer(MUSIC_HIDE, delay.as_millis().max(1) as u32);
            }
            content_changed = true;
        }
        if content_changed && self.child.is_none() && !self.dragging {
            self.place(None);
            self.music_timer();
        }
    }

    fn timer(&self, id: usize, delay: u32) {
        unsafe {
            SetTimer(Some(self.hwnd), id, delay, None);
        }
    }

    fn cancel(&self, id: usize) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), id);
        }
    }

    fn redraw(&self) {
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    fn cursor_on_window(&self) -> bool {
        use windows::Win32::Foundation::POINT;
        let cursor = native::cursor();
        unsafe {
            WindowFromPoint(POINT {
                x: cursor.x as i32,
                y: cursor.y as i32,
            }) == self.hwnd
        }
    }

    fn arm_hover(&mut self) {
        if self.code_active() {
            self.cancel_hover();
            return;
        }
        if self.config.island.expand_mode == "hover" && !self.config.island.passthrough {
            let dwell = self.config.island.hover_expand_ms.clamp(1, 2000) as u32;
            self.timer(HOVER, dwell);
            if self.play_hit(native::cursor()) {
                self.cancel_hover();
                self.timer(HOVER, dwell);
            } else if let Some(preload) = &mut self.preload {
                preload.approach_deadline = None;
            } else if self.can_preload() {
                self.preload_renderer(None);
            }
        }
    }

    fn can_preload(&self) -> bool {
        if self.code_active() {
            return false;
        }
        self.child.is_none()
            && self.config.island.expand_mode == "hover"
            && !self.config.island.passthrough
            && self.config.island.hover_expand_ms <= 300
            && self.renderer_backend.fallback().is_some()
            && !crate::env_flag("DISABLE_HOVER_PRELOAD")
    }

    fn preload_renderer(&mut self, approach_deadline: Option<Instant>) {
        let (target, bounds) = self.expansion_geometry();
        super::trace_hover(if approach_deadline.is_some() {
            "resident-approach-preload"
        } else {
            "resident-hover-preload"
        });
        if let Some(mut child) = self.spawn_renderer(false, None) {
            // Capture while Windows starts the child, with the pipe still open for confirmation.
            let backdrop = native::blurred_desktop(bounds);
            super::trace_hover("resident-hover-backdrop-ready");
            if child
                .stdin
                .as_mut()
                .is_some_and(|pipe| pipe.write_all(&backdrop).is_ok())
            {
                self.preload = Some(Preload {
                    child,
                    target,
                    backdrop,
                    approach_deadline,
                });
            } else {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    fn tick_approach(&mut self) {
        if self.child.is_some() || self.pressed.is_some() || self.pointer_inside {
            self.approach_sample = None;
            return;
        }
        let now = Instant::now();
        let point = native::cursor();
        let previous = self.approach_sample.replace((point, now));
        if let Some(preload) = &self.preload {
            if preload.approach_deadline.is_some_and(|deadline| {
                let center = self.bounds.center();
                deadline <= now
                    || previous.is_some_and(|(old, _)| {
                        point.distance(center) > old.distance(center) + 8.0 * self.monitor.scale
                    })
            }) {
                self.cancel_hover();
            }
            return;
        }
        let Some((previous, sampled_at)) = previous else {
            return;
        };
        if point == previous || now < self.approach_next || !self.can_preload() {
            return;
        }
        if geometry::approaches(
            self.bounds,
            previous,
            point,
            now.duration_since(sampled_at).as_secs_f32(),
            self.monitor.scale,
        ) {
            self.approach_next = now + Duration::from_secs(2);
            self.preload_renderer(Some(now + Duration::from_millis(475)));
        }
    }

    fn cancel_hover(&mut self) {
        self.cancel(HOVER);
        if let Some(mut preload) = self.preload.take() {
            let _ = preload.child.kill();
            let _ = preload.child.wait();
            super::trace_hover("resident-hover-cancelled");
        }
    }

    fn apply_settings(&self) {
        let config = &self.config.island;
        native::pass_through(self.hwnd, config.passthrough);
        native::capture(
            self.hwnd,
            config.exclude_from_capture && config.capture_protection,
        );
        self.clock_timer();
        self.pet_timer();
        self.cancel(CYCLE);
        self.cancel(APPROACH);
        if self.can_preload() && !crate::env_flag("DISABLE_HOVER_APPROACH") {
            self.timer(APPROACH, 27);
        }
        if config.auto_cycle_s != 0 {
            self.timer(CYCLE, (config.auto_cycle_s.clamp(1, 86400) * 1000) as u32);
        }
    }

    fn sample_backdrop(&mut self) {
        let scale = self.monitor.scale;
        let center = self.bounds.center();
        let margin = 24.0 * scale;
        let point = match self.config.island.edge {
            Edge::Top => pos2(center.x, self.bounds.bottom() + margin),
            Edge::Bottom => pos2(center.x, self.bounds.top() - margin),
            Edge::Left => pos2(self.bounds.right() + margin, center.y),
            Edge::Right => pos2(self.bounds.left() - margin, center.y),
        };
        self.backdrop = native::desktop_color(point);
    }

    fn clock_timer(&self) {
        self.cancel(CLOCK);
        if self.view() == "clock" && !self.config.island.edge_strip {
            let time = unsafe { GetLocalTime() };
            self.timer(
                CLOCK,
                60_020 - u32::from(time.wSecond) * 1000 - u32::from(time.wMilliseconds),
            );
        }
    }

    fn pet_timer(&self) {
        self.cancel(PET);
        if self.view() == "pet" && !self.config.island.edge_strip {
            self.timer(PET, 120);
        }
    }

    fn compact_size(&self) -> Vec2 {
        let size = super::size_for(&self.config, false, 0, false);
        if self.config.island.edge_strip {
            return size;
        }
        match (self.view(), &self.compact.activity) {
            (_, Some(activity)) if !self.dragging => vec2(activity.width, 40.0),
            ("subtitle", _) => vec2(640.0, 60.0),
            ("music", _) if self.compact.track.is_some() => {
                vec2(self.compact.lyric_width.unwrap_or(334.0), 36.0)
            }
            ("clock", _) if self.compact.weather.is_some() => vec2(214.0, 34.0),
            ("music", _) => vec2(190.0, 36.0),
            ("clock" | "pet", _) => vec2(150.0, 34.0),
            _ => size,
        }
    }

    fn place(&mut self, cursor: Option<Pos2>) {
        let config = &self.config.island;
        let edge = config.edge;
        let scale = self.monitor.scale;
        let logical = |p: Pos2| (p.to_vec2() / scale).to_pos2();
        let work = Rect::from_min_max(
            logical(self.monitor.work.min),
            logical(self.monitor.work.max),
        );
        let mut size = self.compact_size();
        if cursor.is_some() && config.edge_strip {
            size = vec2(150.0, 34.0);
        }
        if let Some(preview) = &self.preview {
            size = vec2(preview.width.x.max(4.0), preview.height.x.max(4.0));
        }
        let (body, outline) = match (cursor, self.pressed) {
            (Some(cursor), Some((_, offset))) => {
                let body = Rect::from_center_size(logical(cursor) + offset, size);
                let velocity = (cursor - self.last_pointer) * (40.0 / scale);
                let gap = edge.depth(work, body);
                if self.connected && gap >= geometry::BREAK {
                    self.connected = false;
                    self.drip = Some((edge.along(body.center()), Instant::now()));
                    self.timer(DRIP, 16);
                } else if gap <= geometry::JOIN {
                    self.connected = true;
                }
                let contour = if self.connected {
                    geometry::drag_outline(body, edge, work, velocity)
                } else {
                    geometry::detached(body, 17.0, velocity)
                };
                (body, contour)
            }
            _ => {
                let body = edge.body(work, size, config.pos.clamp(0.0, 1.0));
                let strip = config.edge_strip && size.min_elem() <= 5.0;
                let radius = if strip {
                    1.0
                } else {
                    17.0 + (size.y - 34.0).clamp(0.0, 240.0) / 20.0
                };
                (body, geometry::attached(body, edge, radius, strip))
            }
        };
        let drip =
            self.drip
                .filter(|_| cursor.is_some())
                .map_or_else(Vec::new, |(center, start)| {
                    let phase = (start.elapsed().as_secs_f32() / 0.38).clamp(0.0, 1.0);
                    geometry::drip(edge, work, center, 7.5 * (1.0 - phase).powi(2))
                });
        let mut limits = Rect::from_points(&outline);
        if !drip.is_empty() {
            limits = limits.union(Rect::from_points(&drip));
        }
        let limits = if cursor.is_none() {
            limits.intersect(work)
        } else {
            limits
        };
        self.bounds = Rect::from_min_max(
            pos2(
                (limits.left() * scale).floor(),
                (limits.top() * scale).floor(),
            ),
            pos2(
                (limits.right() * scale).ceil(),
                (limits.bottom() * scale).ceil(),
            ),
        );
        let translate = -logical(self.bounds.min).to_vec2();
        self.body = body.translate(translate);
        self.outline = outline.into_iter().map(|p| p + translate).collect();
        self.drip_outline = drip.into_iter().map(|p| p + translate).collect();
        self.present();
    }

    fn expansion_geometry(&self) -> (Vec2, Rect) {
        let page = super::initial_page(&self.config);
        let target = super::initial_size(&self.config, true, page);
        let edge = self.config.island.edge;
        let body = edge.body(
            self.monitor.work,
            target * self.monitor.scale,
            self.config.island.pos.clamp(0.0, 1.0),
        );
        (target, body.intersect(self.monitor.work))
    }

    fn expand(&mut self, keep_open: bool) {
        if self.child.is_some() {
            return;
        }
        self.cancel(HOVER);
        if keep_open {
            self.cancel_hover();
        }
        super::trace_hover("resident-expand");
        let requested_at = Instant::now();
        let (target, child) = if let Some(preload) = self.preload.take() {
            self.renderer_retry = self.renderer_backend.fallback().map(|_| RendererRetry {
                requested_at,
                keep_open,
                backdrop: preload.backdrop,
                probe: None,
                rejected: false,
            });
            (preload.target, Some(preload.child))
        } else {
            let (target, bounds) = self.expansion_geometry();
            (
                target,
                self.launch_renderer(keep_open, native::blurred_desktop(bounds)),
            )
        };
        if let Some(child) = child {
            self.clear_preview_page();
            self.child = Some(child);
            let mut width = Spring::new(self.body.width());
            let mut height = Spring::new(self.body.height());
            let mut compact_alpha = Spring::new(1.0);
            // Cover the WGPU window's one-pixel rim until the resident hands it off.
            width.target = target.x + 4.0;
            height.target = target.y + 4.0;
            compact_alpha.target = 0.0;
            self.preview = Some(Preview {
                width,
                height,
                compact_alpha,
                nav_alpha: Spring::new(0.0),
                pressed_page: None,
                frame_at: requested_at,
            });
            self.timer(PREVIEW, 15);
            self.timer(WORKER, 45);
        }
    }

    fn launch_renderer(
        &mut self,
        keep_open: bool,
        backdrop: [u8; native::BACKDROP_BYTES],
    ) -> Option<Child> {
        self.renderer_retry = None;
        native::set_preview_page(self.hwnd, true, None);
        loop {
            let requested_at = Instant::now();
            if let Some(child) = self.spawn_renderer(keep_open, Some(&backdrop)) {
                if self.renderer_backend.fallback().is_some() {
                    self.renderer_retry = Some(RendererRetry {
                        requested_at,
                        keep_open,
                        backdrop,
                        probe: None,
                        rejected: false,
                    });
                }
                return Some(child);
            }
            self.renderer_backend = self.renderer_backend.fallback()?;
        }
    }

    fn spawn_renderer(
        &self,
        keep_open: bool,
        backdrop: Option<&[u8; native::BACKDROP_BYTES]>,
    ) -> Option<Child> {
        let mut command = Command::new(std::env::current_exe().ok()?);
        command
            .arg("--expanded")
            .arg((self.hwnd.0 as isize).to_string())
            .arg(if keep_open {
                "wake"
            } else {
                &self.config.island.expand_mode
            })
            .arg(if backdrop.is_none() {
                "preload"
            } else {
                "backdrop"
            })
            .stdin(Stdio::piped());
        if let Some(backend) = self.renderer_backend.explicit() {
            command.env("WGPU_BACKEND", backend);
        }
        super::trace_hover("renderer-spawn");
        let mut child = command.spawn().ok()?;
        super::trace_hover("renderer-spawned");
        if let Some(backdrop) = backdrop {
            if let Some(mut pipe) = child.stdin.take() {
                let _ = pipe.write_all(backdrop);
            }
        }
        Some(child)
    }

    fn close_worker(&mut self) {
        self.cancel_hover();
        self.clear_preview_page();
        self.renderer_retry = None;
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.cancel(WORKER);
        self.cancel(PREVIEW);
        self.preview = None;
        self.place(None);
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
        self.clock_timer();
        self.pet_timer();
    }

    fn renderer_ready(&mut self, handle: usize) {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(HWND(handle as *mut _), Some(&mut pid)) };
        if self.preview.is_none() || self.child.as_ref().is_none_or(|child| child.id() != pid) {
            return;
        }
        super::trace_hover("renderer-ready");
        if self.renderer_retry.is_none() {
            self.reveal_renderer();
        } else if self
            .renderer_retry
            .as_ref()
            .is_some_and(|retry| retry.probe.is_none())
        {
            let job = self.start_job(move || native::renderer_is_white(HWND(handle as *mut _)));
            if let Some(retry) = &mut self.renderer_retry {
                retry.probe = Some(job);
            }
        }
    }

    fn reveal_renderer(&mut self) {
        if native::preview_page(self.hwnd, false) != native::preview_page(self.hwnd, true) {
            return;
        }
        super::trace_hover("resident-reveal");
        self.renderer_retry = None;
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
        self.cancel(PREVIEW);
        self.preview = None;
        self.clear_preview_page();
        self.cancel(PET);
        self.cancel(CLOCK);
        self.cancel(MUSIC);
    }

    fn close_caption(&mut self) {
        if let Some(mut child) = self.caption_child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.cancel(CAPTION);
        live::reset();
        self.caption_state = live::State::default();
        if std::mem::take(&mut self.caption_visible) && self.child.is_none() {
            self.place(None);
            self.clock_timer();
            self.pet_timer();
            self.music_timer();
        }
    }

    fn toggle_caption(&mut self) {
        if self.caption_child.is_some() {
            self.close_caption();
            return;
        }
        live::reset();
        if let Ok(exe) = std::env::current_exe() {
            if let Ok(child) = Command::new(exe)
                .arg("--listen")
                .env("NIEOLAND_LIVE_PARENT_PID", std::process::id().to_string())
                .spawn()
            {
                self.caption_child = Some(child);
                self.timer(CAPTION, 200);
            }
        }
    }

    fn tick_caption(&mut self) {
        if self
            .caption_child
            .as_mut()
            .is_some_and(|child| child.try_wait().is_ok_and(|exit| exit.is_some()))
        {
            self.caption_child = None;
            self.cancel(CAPTION);
            live::child_exited();
        }
        let snapshot = live::read();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let visible = snapshot.running
            && snapshot.latest().is_some()
            && now.saturating_sub(snapshot.updated_ms) < 7_000;
        let changed = visible != self.caption_visible
            || (visible && snapshot.latest() != self.caption_state.latest());
        self.caption_state = snapshot;
        self.caption_visible = visible;
        if changed && self.child.is_none() && !self.dragging {
            self.place(None);
            self.clock_timer();
            self.pet_timer();
            self.music_timer();
        }
    }

    fn command(&mut self, action: &str) -> bool {
        if self.preload.is_some() {
            self.cancel_hover();
        }
        match action {
            "exit" => return false,
            "wake" => self.expand(true),
            "settings" => self.expand_page("settings"),
            "toggle" => {
                if self.child.is_some() {
                    self.close_worker();
                } else {
                    self.expand(true);
                }
            }
            "config" => native::open(settings::config_path()),
            "directory" => native::open(settings::data_dir()),
            "startup" => native::toggle_autostart(),
            "reload" => {
                self.close_worker();
                self.config = settings::Settings::load();
                self.monitor = native::monitor_named(&self.config.island.screen_name);
                native::hotkeys(self.hwnd, &self.config.hotkeys);
                self.timer(TOASTS, 10_000);
                self.timer(CODE_NOTICE, 1000);
                self.poll_codes();
            }
            "strip" => self.config.island.edge_strip = !self.config.island.edge_strip,
            "pass" => self.config.island.passthrough = !self.config.island.passthrough,
            "capture" => {
                self.config.island.exclude_from_capture = !self.config.island.exclude_from_capture
            }
            action => match action.split_once(':') {
                Some(("renderer", value))
                    if settings::RENDERERS.iter().any(|(key, _)| *key == value) =>
                {
                    self.config.island.renderer = value.into();
                }
                Some(("mode", value)) => {
                    self.close_worker();
                    self.config.island.expand_mode = value.into();
                }
                Some(("theme", value)) => self.config.island.theme = value.into(),
                Some(("window", handle)) => {
                    if let Ok(handle) = handle.parse() {
                        native::wake_window(handle);
                    }
                }
                Some(("page", value)) => {
                    let hidden = &mut self.config.island.hidden_pages;
                    if let Some(index) = hidden.iter().position(|key| key == value) {
                        hidden.remove(index);
                    } else {
                        hidden.push(value.into());
                    }
                }
                _ => return true,
            },
        }
        self.config.save();
        self.tray.refresh(&self.config.island);
        self.apply_settings();
        self.place(None);
        if action.starts_with("mode:") && self.config.island.expand_mode == "always" {
            self.expand(false);
        } else if action.starts_with("mode:") {
            self.pointer_inside = false;
            if self.cursor_on_window() {
                self.arm_hover();
            }
        }
        true
    }

    fn event(&mut self, message: u32, data: usize) -> bool {
        if message == SHELL_MESSAGE.load(Ordering::Relaxed) {
            if let Some(group) = native::notification_group(HWND(data as *mut _)) {
                self.notice(group);
            }
            return true;
        }
        match message {
            WM_CLOSE => return false,
            CAPTION_TOGGLE => self.toggle_caption(),
            WAKE => self.expand(true),
            WM_PAINT => self.paint(),
            WM_CLIPBOARDUPDATE => clipboard::remember(),
            WM_HOTKEY if data == 1 => return self.command("toggle"),
            WM_HOTKEY if data == 2 => self.expand_page("clip"),
            WM_HOTKEY if data == 3 => self.translate_clipboard(),
            DATA_READY => self.update_services(),
            WM_DISPLAYCHANGE => {
                self.cancel_hover();
                self.monitor = native::monitor_named(&self.config.island.screen_name);
                self.place(None);
                self.sample_backdrop();
            }
            TRAY_EVENT => {
                while let Ok(action) = self.tray.actions.try_recv() {
                    if !self.command(&action) {
                        return false;
                    }
                }
            }
            RENDERER_READY => self.renderer_ready(data),
            WM_TIMER => self.tick(data),
            WM_MOUSEMOVE => {
                let cursor = native::cursor();
                if let Some((start, _)) = self.pressed {
                    self.dragging |= cursor.distance(start) > 5.0 * self.monitor.scale;
                    if self.dragging {
                        if self.monitor.follow_drag(cursor) {
                            self.connected = false;
                            self.drip = None;
                            self.cancel(DRIP);
                            self.last_pointer = cursor;
                        }
                        self.place(Some(cursor));
                    }
                } else if !self.pointer_inside {
                    self.pointer_inside = true;
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: self.hwnd,
                        dwHoverTime: 0,
                    };
                    unsafe {
                        let _ = TrackMouseEvent(&mut track);
                    }
                    self.arm_hover();
                }
                if self.view() == "pet" && !self.dragging {
                    self.redraw();
                }
                self.last_pointer = cursor;
            }
            WM_MOUSELEAVE => {
                self.pointer_inside = false;
                self.cancel_hover();
            }
            WM_LBUTTONDOWN => {
                self.cancel_hover();
                let page = self.preview_page_at_cursor();
                if let Some(preview) = &mut self.preview {
                    preview.pressed_page = page;
                    return true;
                }
                let cursor = native::cursor();
                if self.play_hit(cursor) {
                    if let Some(media) = &self.compact.media {
                        media.control(services::MediaAction::Play);
                    }
                    return true;
                }
                let center = self.bounds.min + self.body.center().to_vec2() * self.monitor.scale;
                self.pressed = Some((cursor, (center - cursor) / self.monitor.scale));
                unsafe {
                    SetCapture(self.hwnd);
                }
                self.timer(HOLD, 250);
                self.redraw();
            }
            WM_LBUTTONUP => {
                let page = self.preview_page_at_cursor();
                if let Some(preview) = &mut self.preview {
                    if let Some(selected) = preview
                        .pressed_page
                        .take()
                        .filter(|pressed| Some(*pressed) == page)
                    {
                        if native::set_preview_page(self.hwnd, false, Some(selected)) {
                            let size = super::initial_size(&self.config, true, selected);
                            preview.width.target = size.x + 4.0;
                            preview.height.target = size.y + 4.0;
                            self.timer(PREVIEW, 15);
                            super::trace_hover("resident-preview-click");
                            self.redraw();
                        }
                    }
                    return true;
                }
                self.cancel(HOLD);
                unsafe {
                    let _ = ReleaseCapture();
                }
                let pressed = self.pressed.take();
                if self.dragging {
                    self.dragging = false;
                    self.connected = true;
                    self.drip = None;
                    self.cancel(DRIP);
                    let cursor = native::cursor();
                    self.monitor = native::monitor_at(cursor);
                    let scale = self.monitor.scale;
                    let offset = pressed.map_or(Vec2::ZERO, |(_, offset)| offset);
                    let body =
                        Rect::from_center_size(cursor + offset * scale, self.body.size() * scale);
                    (self.config.island.edge, self.config.island.pos) =
                        Edge::snap(self.monitor.work, body);
                    self.config
                        .island
                        .screen_name
                        .clone_from(&self.monitor.name);
                    self.config.save();
                    self.place(None);
                    self.sample_backdrop();
                } else if pressed.is_some() && self.code_active() {
                    if let Some(activity) = &mut self.compact.activity {
                        activity.subtitle =
                            if clipboard::copy(&clipboard::Entry::Text(activity.title.clone())) {
                                "验证码 · 已复制"
                            } else {
                                "复制失败，请重试"
                            }
                            .into();
                    }
                    self.cancel(CLICK);
                    self.redraw();
                } else {
                    self.redraw();
                    if pressed.is_some() && self.config.island.expand_mode != "never" {
                        self.timer(CLICK, unsafe { GetDoubleClickTime() });
                    }
                }
            }
            WM_LBUTTONDBLCLK => {
                if self.code_active() {
                    return true;
                }
                self.cancel(CLICK);
                self.pressed = None;
                let action = if self.config.island.expand_mode == "never" {
                    "mode:hover"
                } else {
                    "mode:never"
                };
                self.cancel_hover();
                return self.command(action);
            }
            WM_MOUSEWHEEL => {
                let delta = (data >> 16) as i16;
                let views = ["clock", "pet", "music"];
                let index = views
                    .iter()
                    .position(|view| *view == self.config.island.compact_view)
                    .unwrap_or(0);
                self.set_view(views[(index + if delta < 0 { 1 } else { 2 }) % views.len()]);
                self.config.save();
            }
            WM_RBUTTONUP => self.show_menu(),
            _ => {}
        }
        true
    }

    fn show_menu(&mut self) {
        self.cancel_hover();
        let menu = tray::menu(&self.config.island, false);
        let handle = self.hwnd.0 as isize;
        unsafe {
            menu.attach_menu_subclass_for_hwnd(handle);
            menu.show_context_menu_for_hwnd(handle, None);
            menu.detach_menu_subclass_from_hwnd(handle);
        }
    }

    fn set_view(&mut self, view: &str) {
        self.config.island.compact_view = view.into();
        self.pet_timer();
        self.clock_timer();
        self.music_timer();
        self.place(None);
    }

    fn translate_clipboard(&mut self) {
        if self.compact.clipboard_translation.is_some() {
            return;
        }
        let text = arboard::Clipboard::new()
            .and_then(|mut clip| clip.get_text())
            .unwrap_or_default();
        if text.trim().is_empty() {
            self.activity('\u{f2b7}', "剪贴板里没有文字".into());
            return;
        }
        let settings = self.config.translate.clone();
        self.compact.clipboard_translation =
            Some(self.start_job(move || services::translate(settings, text)));
        self.activity('\u{f2b7}', "翻译中…".into());
    }

    fn tick(&mut self, id: usize) {
        match id {
            APPROACH => self.tick_approach(),
            CAPTION => self.tick_caption(),
            PREVIEW => {
                if let Some(preview) = &mut self.preview {
                    let dt = preview.frame_at.elapsed().as_secs_f32().clamp(0.001, 0.05);
                    preview.frame_at = Instant::now();
                    if preview.width.x >= preview.width.target - 5.0
                        && preview.height.x >= preview.height.target - 5.0
                    {
                        preview.nav_alpha.target = 1.0;
                    }
                    let nav_was_hidden = preview.nav_alpha.x <= 0.025;
                    let moving = preview.width.step(dt, 420.0, 0.62)
                        | preview.height.step(dt, 420.0, 0.62)
                        | preview.compact_alpha.step(dt, 900.0, 1.0)
                        | preview.nav_alpha.step(dt, 700.0, 1.0);
                    if nav_was_hidden && preview.nav_alpha.x > 0.025 {
                        super::trace_hover("resident-first-navigation");
                    }
                    let covers_renderer = preview.width.x >= preview.width.target - 1.0
                        && preview.height.x >= preview.height.target - 1.0;
                    if !moving {
                        self.cancel(PREVIEW);
                    }
                    self.place(None);
                    if covers_renderer {
                        if let Some(mut pipe) =
                            self.child.as_mut().and_then(|child| child.stdin.take())
                        {
                            let _ = pipe.write_all(&[1]);
                            super::trace_hover("resident-hover-committed");
                        }
                    }
                }
            }
            DRIP => {
                if self
                    .drip
                    .is_some_and(|(_, start)| start.elapsed().as_millis() >= 380)
                {
                    self.drip = None;
                    self.cancel(DRIP);
                }
                if self.dragging {
                    self.place(Some(native::cursor()));
                }
            }
            HOVER => {
                self.cancel(HOVER);
                if self.cursor_on_window()
                    && self.pressed.is_none()
                    && self.config.island.expand_mode == "hover"
                    && !self.config.island.passthrough
                    && !self.play_hit(native::cursor())
                    && !self.code_active()
                {
                    self.expand(false);
                } else {
                    self.cancel_hover();
                }
            }
            SERVICES => {
                self.cancel(SERVICES);
                let handle = self.hwnd.0 as isize;
                self.compact.media = Some(services::Media::new(move || notify(handle, DATA_READY)));
                self.timer(WEATHER, 15 * 60 * 1000);
                self.timer(STOCKS, 60 * 1000);
                self.timer(AUDIO, 1100);
                self.timer(TOASTS, 10_000);
                self.tick(WEATHER);
                self.tick(STOCKS);
                self.tick(TOASTS);
            }
            WEATHER if self.compact.forecast.is_none() => {
                let city = self.config.weather.clone();
                self.compact.forecast = Some(self.start_job(move || {
                    services::fetch_for_resident(ResidentFetch::Weather(city)).flatten()
                }));
            }
            STOCKS
                if self.compact.quotes.is_none()
                    && !self
                        .config
                        .island
                        .hidden_pages
                        .iter()
                        .any(|page| page == "stock") =>
            {
                let codes = self.config.stocks.watchlist.clone();
                self.compact.quotes = Some(self.start_job(move || {
                    services::fetch_for_resident(ResidentFetch::Stocks(codes)).unwrap_or_default()
                }));
            }
            AUDIO if self.compact.audio_job.is_none() => {
                self.compact.audio_job = Some(self.start_job(services::audio));
            }
            TOASTS if self.compact.toast_job.is_none() => {
                self.compact.toast_job = Some(self.start_job(|| {
                    services::fetch_for_resident(ResidentFetch::Notifications).flatten()
                }));
            }
            MUSIC => {
                let index = self.current_lyric().map(|(index, _)| index);
                if index != self.compact.lyric_index {
                    self.compact.lyric_started = Some(Instant::now());
                    self.compact.previous_lyric = self.compact.lyric_index;
                    self.compact.lyric_index = index;
                }
                self.redraw();
            }
            ACTIVITY => {
                let (elapsed, duration) = self.compact.activity.as_ref().map_or((0.0, 0.0), |a| {
                    (a.started.elapsed().as_secs_f32(), a.duration)
                });
                if elapsed >= duration {
                    self.compact.activity = None;
                    self.cancel(ACTIVITY);
                    self.place(None);
                } else if elapsed < 0.35 || elapsed > duration - 0.22 {
                    self.redraw();
                } else {
                    self.timer(ACTIVITY, 100);
                }
            }
            CODE_NOTICE => self.poll_codes(),
            MUSIC_HIDE => {
                self.cancel(MUSIC_HIDE);
                if let Some(delay) = self.compact.music_visibility.hide_after(Instant::now()) {
                    self.timer(MUSIC_HIDE, delay.as_millis().max(1) as u32);
                } else if self.child.is_none() && !self.dragging {
                    self.place(None);
                    self.music_timer();
                }
            }
            CLOCK => {
                self.clock_timer();
                self.sample_backdrop();
                self.redraw();
            }
            CYCLE if self.child.is_none() && !self.config.island.passthrough => match self.view() {
                "clock" => self.set_view("pet"),
                "pet" => self.set_view("clock"),
                _ => {}
            },
            WORKER => {
                let exited = self
                    .child
                    .as_mut()
                    .is_some_and(|child| child.try_wait().is_ok_and(|status| status.is_some()));
                let stalled = self.renderer_retry.as_ref().is_some_and(|retry| {
                    retry.rejected || retry.requested_at.elapsed() >= Duration::from_secs(2)
                });
                if exited || stalled {
                    if let Some(retry) = self.renderer_retry.take() {
                        if !exited {
                            if let Some(child) = &mut self.child {
                                let _ = child.kill();
                                let _ = child.wait();
                            }
                        }
                        if let Some(backend) = self.renderer_backend.fallback() {
                            self.renderer_backend = backend;
                            self.child = self.launch_renderer(retry.keep_open, retry.backdrop);
                            if self.child.is_some() {
                                return;
                            }
                        }
                    }
                    self.child = None;
                    self.cancel(WORKER);
                    self.cancel(PREVIEW);
                    self.preview = None;
                    self.clear_preview_page();
                    self.config = settings::Settings::load();
                    self.monitor = native::monitor_named(&self.config.island.screen_name);
                    self.place(None);
                    self.apply_settings();
                    self.music_timer();
                    unsafe {
                        let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                    }
                }
            }
            HOLD => {
                self.cancel(HOLD);
                if self.pressed.is_some() {
                    self.dragging = true;
                    self.place(Some(native::cursor()));
                }
            }
            CLICK => {
                self.cancel(CLICK);
                if self.config.island.expand_mode != "never" {
                    self.expand(true);
                }
            }
            PET => {
                let point = native::cursor();
                let near = self
                    .bounds
                    .expand(24.0 * self.monitor.scale)
                    .contains(point);
                let moved = point != self.last_pointer;
                let blink = !near && self.pet_started.elapsed().as_millis() % 4600 > 4430;
                if near && !self.pet_near {
                    let offset = (unsafe { GetLocalTime() }.wMilliseconds as usize % 6) + 1;
                    self.mood = (self.mood + offset) % 7;
                }
                if moved || near != self.pet_near || blink != self.blink {
                    self.last_pointer = point;
                    self.pet_near = near;
                    self.blink = blink;
                    self.redraw();
                }
            }
            _ => {}
        }
    }

    fn paint(&self) {
        let mut paint = PAINTSTRUCT::default();
        unsafe {
            let _ = BeginPaint(self.hwnd, &mut paint);
            let _ = EndPaint(self.hwnd, &paint);
        }
        self.present();
    }

    fn present(&self) {
        let region = native::shape_region(&[&self.outline, &self.drip_outline], self.monitor.scale);
        if !region.is_invalid() {
            native::present_layered(
                self.hwnd,
                self.bounds,
                region,
                |dc| self.paint_contents(dc, region),
                |_, _| {},
            );
            let _ = unsafe { DeleteObject(region.into()) };
        }
    }

    fn paint_contents(&self, dc: HDC, region: HRGN) {
        unsafe {
            let p = theme::resolve::resolve(
                &self.config.appearance,
                &self.config.island.theme,
                self.backdrop,
            )
            .palette;
            let s = self.monitor.scale;
            let full = RECT {
                left: 0,
                top: 0,
                right: self.bounds.width() as i32,
                bottom: self.bounds.height() as i32,
            };
            let scale = |v: f32| (v * s).round() as i32;
            if self.config.island.edge_strip && !self.dragging && self.body.size().min_elem() <= 5.0
            {
                fill(dc, full, p.accent);
                return;
            }
            let surface = |y: i32| {
                theme::composite(
                    p.surface(pos2(self.body.center().x, y as f32 / s), self.body, true),
                    self.backdrop,
                )
            };
            fill(dc, full, surface(full.bottom / 2));
            let y_start = scale(self.body.top()).max(0);
            let y_end = scale(self.body.bottom()).min(full.bottom);
            for y in y_start..y_end {
                fill(
                    dc,
                    RECT {
                        top: y,
                        bottom: y + 1,
                        ..full
                    },
                    surface(y),
                );
            }
            let line = CreateSolidBrush(rgb(theme::composite(
                p.rim.gamma_multiply(0.42),
                surface(full.bottom / 2),
            )));
            let _ = FrameRgn(dc, region, line, 1, 1);
            let _ = DeleteObject(line.into());
            if let Some(preview) = self.preview.as_ref() {
                let alpha = preview.nav_alpha.x.clamp(0.0, 1.0);
                if alpha > 0.025 {
                    self.paint_preview_navigation(
                        dc,
                        p,
                        surface(scale(self.body.top() + 28.0)),
                        alpha,
                    );
                }
            }
            let compact_alpha = self
                .preview
                .as_ref()
                .map_or(1.0, |preview| preview.compact_alpha.x.clamp(0.0, 1.0));
            if (!self.config.island.edge_strip || self.dragging) && compact_alpha > 0.025 {
                let dim = |color: Color32| {
                    theme::composite(
                        color.gamma_multiply(compact_alpha),
                        surface(scale(self.body.center().y)),
                    )
                };
                let body = self.body;
                let text_rect = RECT {
                    left: scale(body.left() + 18.0),
                    top: scale(body.top()),
                    right: scale(body.right() - 12.0),
                    bottom: scale(body.bottom()),
                };
                if let Some(activity) = &self.compact.activity {
                    let elapsed = activity.started.elapsed().as_secs_f32();
                    let ease = (1.0 - (1.0 - (elapsed / 0.35).min(1.0)).powi(3))
                        .min(((activity.duration - elapsed) / 0.22).clamp(0.0, 1.0));
                    let shift = scale((1.0 - ease) * 7.0);
                    let center_y = scale(body.center().y);
                    let ground = surface(center_y);
                    let fade =
                        |color: Color32| theme::composite(color.gamma_multiply(ease), ground);
                    let glyph_rect = RECT {
                        left: scale(body.left() + 9.0),
                        top: center_y - scale(13.0),
                        right: scale(body.left() + 35.0),
                        bottom: center_y + scale(13.0),
                    };
                    if let Some(color) = activity.color {
                        rounded(dc, glyph_rect, scale(26.0), fade(color));
                    }
                    let rect = RECT {
                        left: scale(body.left() + 45.0),
                        top: text_rect.top + shift,
                        bottom: text_rect.bottom + shift,
                        ..text_rect
                    };
                    draw_text(
                        dc,
                        &activity.glyph.to_string(),
                        glyph_rect,
                        scale(if activity.color.is_some() { 13.0 } else { 16.0 }),
                        fade(if activity.color.is_some() {
                            Color32::WHITE
                        } else {
                            p.text
                        }),
                        w!("Segoe MDL2 Assets"),
                        DT_CENTER,
                    );
                    if let Some(level) = activity.volume {
                        let track = RECT {
                            left: scale(body.left() + 45.0),
                            top: center_y - scale(3.0),
                            right: scale(body.right() - 52.0),
                            bottom: center_y + scale(3.0),
                        };
                        let progress = 1.0 - (1.0 - (elapsed / 0.35).min(1.0)).powi(3);
                        let width = (track.right - track.left) as f32;
                        let filled =
                            (width * level.clamp(0.0, 1.0) * progress).max(scale(6.0) as f32);
                        rounded(
                            dc,
                            track,
                            scale(6.0),
                            theme::composite(p.track, surface(center_y)),
                        );
                        rounded(
                            dc,
                            RECT {
                                right: track.left + filled.round() as i32,
                                ..track
                            },
                            scale(6.0),
                            fade(p.text),
                        );
                        draw_text(
                            dc,
                            &activity.title,
                            text_rect,
                            scale(12.5),
                            fade(p.text),
                            theme::native_cjk(),
                            DT_RIGHT,
                        );
                    } else {
                        let font = theme::native_cjk();
                        let title_width = text_width(
                            dc,
                            [activity.title.as_str()],
                            scale(if activity.copy_code { 20.0 } else { 13.0 }),
                            font,
                        );
                        let title = RECT {
                            right: rect.right.min(rect.left + title_width + scale(2.0)),
                            ..rect
                        };
                        draw_text(
                            dc,
                            &activity.title,
                            title,
                            scale(if activity.copy_code { 20.0 } else { 13.0 }),
                            fade(p.text),
                            font,
                            DT_LEFT,
                        );
                        if !activity.subtitle.is_empty() && title.right + scale(8.0) < rect.right {
                            draw_text(
                                dc,
                                &activity.subtitle,
                                RECT {
                                    left: title.right + scale(8.0),
                                    ..rect
                                },
                                scale(12.0),
                                fade(activity.subtitle_color.unwrap_or(p.secondary)),
                                font,
                                DT_LEFT,
                            );
                        }
                    }
                } else {
                    match self.view() {
                        "pet" => self.paint_pet(dc, p),
                        "music" => self.paint_music(dc, p),
                        "subtitle" => {
                            if let Some(row) = self.caption_state.latest() {
                                let upper = RECT {
                                    bottom: scale(body.top() + 29.0),
                                    ..text_rect
                                };
                                let lower = RECT {
                                    top: upper.bottom,
                                    ..text_rect
                                };
                                draw_styled_text(
                                    dc,
                                    &row.text,
                                    upper,
                                    scale(12.0),
                                    p.secondary,
                                    (theme::native_cjk(), 400),
                                    DT_LEFT,
                                );
                                draw_styled_text(
                                    dc,
                                    &row.translated,
                                    lower,
                                    scale(15.0),
                                    p.text,
                                    (theme::native_cjk(), 600),
                                    DT_LEFT,
                                );
                            }
                        }
                        _ => {
                            let time = GetLocalTime();
                            draw_styled_text(
                                dc,
                                &format!("{:02}:{:02}", time.wHour, time.wMinute),
                                text_rect,
                                scale(15.0),
                                dim(p.text),
                                (theme::native_numeric(), 600),
                                DT_LEFT,
                            );
                            if let Some((temperature, code)) = self.compact.weather {
                                let icon = services::weather_label(code).1.to_string();
                                let rect = RECT {
                                    left: scale(body.right() - 70.0),
                                    right: scale(body.right() - 50.0),
                                    ..text_rect
                                };
                                draw_text(
                                    dc,
                                    &icon,
                                    rect,
                                    scale(13.0),
                                    dim(p.secondary),
                                    w!("Segoe MDL2 Assets"),
                                    DT_CENTER,
                                );
                                draw_text(
                                    dc,
                                    &format!("{temperature:.0}°"),
                                    text_rect,
                                    scale(13.0),
                                    dim(p.secondary),
                                    theme::native_numeric(),
                                    DT_RIGHT,
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    fn clear_preview_page(&self) {
        native::set_preview_page(self.hwnd, false, None);
        native::set_preview_page(self.hwnd, true, None);
    }

    fn preview_navigation_layout(&self, dc: HDC, page: usize) -> Vec<(usize, Rect)> {
        let body = self.body.shrink(2.0);
        let scale = self.monitor.scale;
        let font_size = (13.0 * scale).round() as i32;
        let visible: Vec<_> = crate::PAGES
            .iter()
            .enumerate()
            .filter(|(_, def)| {
                !self
                    .config
                    .island
                    .hidden_pages
                    .iter()
                    .any(|hidden| hidden == def.key)
            })
            .collect();
        let widths: Vec<_> = visible
            .iter()
            .map(|(index, def)| {
                if *index == page {
                    80.0 + text_width(dc, [def.label], font_size, theme::native_cjk()) as f32
                        / scale
                } else {
                    34.0
                }
            })
            .collect();
        let (mut x, gap) = geometry::navigation_span(body, &widths);
        visible
            .iter()
            .zip(widths)
            .map(|((index, _), width)| {
                let rect = Rect::from_min_size(pos2(x, body.top() + 12.0), vec2(width, 32.0));
                x += width + gap;
                (*index, rect)
            })
            .collect()
    }

    fn preview_page_at_cursor(&self) -> Option<usize> {
        if self.config.island.passthrough || self.preview.as_ref()?.nav_alpha.x < 0.18 {
            return None;
        }
        let cursor = ((native::cursor() - self.bounds.min) / self.monitor.scale).to_pos2();
        let page = native::preview_page(self.hwnd, false)
            .unwrap_or_else(|| super::initial_page(&self.config));
        unsafe {
            let dc = GetDC(Some(self.hwnd));
            if dc.is_invalid() {
                return None;
            }
            let result = self
                .preview_navigation_layout(dc, page)
                .into_iter()
                .find_map(|(index, bounds)| bounds.contains(cursor).then_some(index));
            let _ = ReleaseDC(Some(self.hwnd), dc);
            result
        }
    }

    fn paint_preview_navigation(&self, dc: HDC, palette: Palette, surface: Color32, alpha: f32) {
        let page = native::preview_page(self.hwnd, false)
            .unwrap_or_else(|| super::initial_page(&self.config));
        let body = self.body.shrink(2.0);
        let scale = self.monitor.scale;
        let font = theme::native_cjk();
        let fade = |color: Color32| theme::composite(color.gamma_multiply(alpha), surface);
        let bounds = |x: f32, width: f32| {
            let rect = Rect::from_min_size(pos2(x, body.top() + 12.0), vec2(width, 32.0));
            winrect(Rect::from_min_max(rect.min * scale, rect.max * scale))
        };
        let icon_font = w!("Segoe MDL2 Assets");
        for (index, rect) in self.preview_navigation_layout(dc, page) {
            let def = &crate::PAGES[index];
            let label = def.label;
            let icon = def.glyph;
            let x = rect.left();
            let width = rect.width();
            let mut ink = fade(palette.secondary);
            if index == page {
                let face = fade(palette.pill);
                rounded(dc, bounds(x, width), (32.0 * scale).round() as i32, face);
                ink = theme::composite(palette.selected.gamma_multiply(alpha), face);
                draw_styled_text(
                    dc,
                    label,
                    bounds(x + 31.0, width - 31.0),
                    (12.0 * scale).round() as i32,
                    ink,
                    (font, 600),
                    DT_LEFT,
                );
            }
            draw_text(
                dc,
                &icon.to_string(),
                bounds(x, 34.0),
                (15.0 * scale).round() as i32,
                ink,
                icon_font,
                DT_CENTER,
            );
        }
        draw_text(
            dc,
            "\u{e713}",
            bounds(body.right() - 45.0, 34.0),
            (14.0 * scale).round() as i32,
            fade(palette.text),
            icon_font,
            DT_CENTER,
        );
    }

    fn expand_page(&mut self, page: &str) {
        self.close_worker();
        self.config.island.default_tab = page.into();
        self.config.save();
        self.expand(true);
    }

    fn paint_music(&self, dc: HDC, p: Palette) {
        let s = self.monitor.scale;
        let body = self.body;
        let logo =
            Rect::from_center_size(pos2(body.left() + 20.0, body.center().y), vec2(25.0, 25.0));
        let logo = scaled_rect(logo, s);
        rounded(dc, logo, (9.0 * s) as i32, p.card.to_opaque());
        draw_text(
            dc,
            "\u{e8d6}",
            logo,
            (13.0 * s) as i32,
            p.secondary,
            w!("Segoe MDL2 Assets"),
            DT_CENTER,
        );
        let track = self.compact.track.as_ref();
        let playing = track.is_some_and(|track| track.playing);
        let play = Rect::from_min_max(pos2(body.right() - 36.0, body.top()), body.right_bottom());
        let glyph = if playing { "\u{e769}" } else { "\u{e768}" };
        draw_text(
            dc,
            glyph,
            scaled_rect(play, s),
            (14.0 * s) as i32,
            p.text,
            w!("Segoe MDL2 Assets"),
            DT_CENTER,
        );
        for i in 0..4 {
            let angle = track.map_or(0.0, services::Track::position) * (7.0 + i as f32 * 2.1)
                + i as f32 * 1.7;
            let height = if playing {
                4.0 + angle.sin().abs() * 5.0
            } else {
                4.0
            };
            let center = pos2(play.left() - 30.0 + i as f32 * 7.0, body.center().y);
            let rect = Rect::from_center_size(center, vec2(3.4, height));
            rounded(dc, scaled_rect(rect, s), (3.0 * s) as i32, p.secondary);
        }
        let line = Rect::from_min_max(
            pos2(body.left() + 43., body.top()),
            pos2(play.left() - 40.0, body.bottom()),
        );
        let fallback = track.map_or_else(
            || "未在播放".into(),
            |track| {
                if track.artist.is_empty() {
                    track.title.clone()
                } else {
                    format!("{}  ·  {}", track.title, track.artist)
                }
            },
        );
        let lyric = self
            .current_lyric()
            .map(|(_, text)| text)
            .filter(|text| !text.is_empty());
        let text = lyric.unwrap_or(&fallback);
        let align = if lyric.is_some() { DT_CENTER } else { DT_LEFT };
        let age = self
            .compact
            .lyric_started
            .map_or(0.0, |start| start.elapsed().as_secs_f32());
        let progress = 1.0 - (1.0 - (age / 0.32).min(1.0)).powi(3);
        let font = theme::native_cjk();
        let height = (13.0 * s).round() as i32;
        let ground = theme::composite(p.surface(line.center(), body, true), self.backdrop);
        let clip = scaled_rect(line, s);
        let saved = unsafe { SaveDC(dc) };
        if saved == 0 {
            return;
        }
        unsafe { IntersectClipRect(dc, clip.left, clip.top, clip.right, clip.bottom) };
        let previous = self
            .compact
            .previous_lyric
            .and_then(|index| self.compact.lyrics.as_ref()?.line(index));
        let (line, color) = if let Some(previous) = previous.filter(|_| progress < 1.0) {
            let lifted = scaled_rect(line.translate(vec2(0.0, -9.0 * progress)), s);
            let fading = theme::composite(p.text.gamma_multiply(1.0 - progress), ground);
            draw_text(dc, previous, lifted, height, fading, font, DT_CENTER);
            (
                line.translate(vec2(0.0, 9.0 * (1.0 - progress))),
                theme::composite(p.text.gamma_multiply(progress), ground),
            )
        } else {
            (line, p.text)
        };
        let width = text_width(dc, [text], height, font) as f32 / s;
        if width <= line.width() {
            draw_text(dc, text, scaled_rect(line, s), height, color, font, align);
        } else {
            let period = (width + 40.0) / 34.0;
            let phase = if playing { age % (2.0 + period) } else { 0.0 };
            let left = line.left() - (phase - 2.0).max(0.0) * 34.0;
            for start in [left, left + width + 40.0] {
                let part =
                    Rect::from_min_size(pos2(start, line.top()), vec2(width + 4.0, line.height()));
                draw_text(dc, text, scaled_rect(part, s), height, color, font, DT_LEFT);
            }
        }
        let _ = unsafe { RestoreDC(dc, saved) };
    }

    fn measure_lyrics(&self, lyrics: &services::Lyrics) -> f32 {
        let scale = self.monitor.scale;
        unsafe {
            let dc = GetDC(Some(self.hwnd));
            let width = text_width(
                dc,
                lyrics.rows(),
                (13.0 * scale).round() as i32,
                theme::native_cjk(),
            ) as f32
                / scale;
            let _ = ReleaseDC(Some(self.hwnd), dc);
            (width + 160.0).clamp(640.0, 760.0)
        }
    }

    fn paint_pet(&self, dc: HDC, palette: Palette) {
        let center = self.body.center() * self.monitor.scale;
        let dpi = self.monitor.scale;
        let look = (native::cursor() - self.bounds.min - center.to_vec2()) / dpi;
        let press = if self.pressed.is_some() { 1.0 } else { 0.0 };
        let offset = vec2(
            (look.x / 90.0).clamp(-1.0, 1.0) * 5.0,
            (look.y / 60.0).clamp(-1.0, 1.0) * 3.0,
        );
        let smile = self.pet_near && matches!(self.mood, 0 | 2 | 4 | 5);
        let ground = theme::composite(
            palette.surface(self.body.center(), self.body, true),
            self.backdrop,
        );
        for eye in [-1.0, 1.0] {
            let c = center + (vec2(eye * (13.0 + press * 3.0), -1.0) + offset) * dpi;
            let h = match (self.pet_near, self.mood) {
                (true, 0 | 5) => 7.0,
                (true, 4) => 10.0,
                (true, 1) if eye > 0.0 => 4.0,
                (false, _) if self.blink => 3.0,
                _ => 15.0 - press * 4.0,
            };
            if palette.dark {
                for (extra, strength) in [(9.0, 0.08), (6.0, 0.13), (3.0, 0.17)] {
                    let rect = Rect::from_center_size(c, vec2(11.0 + extra, h + extra) * dpi);
                    let glow = theme::composite(palette.accent.gamma_multiply(strength), ground);
                    rounded(dc, winrect(rect), (14.0 * dpi) as i32, glow);
                }
            }
            if self.pet_near && self.mood == 2 {
                let rect = Rect::from_center_size(c, vec2(18.0, 19.0) * dpi);
                draw_text(
                    dc,
                    "♥",
                    winrect(rect),
                    (15.0 * dpi) as i32,
                    Color32::from_rgb(255, 92, 138),
                    w!("Segoe UI Symbol"),
                    DT_CENTER,
                );
            } else if self.pet_near && self.mood == 3 {
                let rect = Rect::from_center_size(c, vec2(18.0, 19.0) * dpi);
                draw_text(
                    dc,
                    "✦",
                    winrect(rect),
                    (15.0 * dpi) as i32,
                    palette.text,
                    w!("Segoe UI Symbol"),
                    DT_CENTER,
                );
            } else if self.pet_near && self.mood == 6 {
                let d = -eye * 4.0 * dpi;
                stroke(
                    dc,
                    &[
                        c + vec2(-d, -4.0 * dpi),
                        c + vec2(d, 0.0),
                        c + vec2(-d, 4.0 * dpi),
                    ],
                    palette.text,
                    2,
                );
            } else {
                let rect = Rect::from_center_size(c, vec2(11.0 + press * 2.0, h) * dpi);
                rounded(dc, winrect(rect), (9.0 * dpi) as i32, palette.text);
            }
            if smile {
                let blush = c + vec2(eye * 7.0, 9.0) * dpi;
                let cheeks = Rect::from_center_size(blush, vec2(7.0, 3.0) * dpi);
                rounded(
                    dc,
                    winrect(cheeks),
                    6,
                    theme::composite(theme::rgba(255, 92, 138, 95), ground),
                );
            }
        }
        if smile {
            let mouth = center + vec2(0.0, 10.5) * dpi + offset;
            stroke(
                dc,
                &[
                    mouth + vec2(-4.0, -1.0) * dpi,
                    mouth + vec2(-1.0, 1.0) * dpi,
                    mouth + vec2(1.0, 1.0) * dpi,
                    mouth + vec2(4.0, -1.0) * dpi,
                ],
                palette.text,
                1,
            );
        }
    }
}

fn stroke(dc: HDC, points: &[Pos2], color: Color32, width: i32) {
    use windows::Win32::Foundation::POINT;
    let points: Vec<_> = points
        .iter()
        .map(|p| POINT {
            x: p.x.round() as i32,
            y: p.y.round() as i32,
        })
        .collect();
    unsafe {
        let pen = CreatePen(PS_SOLID, width, rgb(color));
        let old = SelectObject(dc, pen.into());
        let _ = Polyline(dc, &points);
        SelectObject(dc, old);
        let _ = DeleteObject(pen.into());
    }
}

fn scaled_rect(rect: Rect, scale: f32) -> RECT {
    winrect(Rect::from_min_max(rect.min * scale, rect.max * scale))
}

fn winrect(rect: Rect) -> RECT {
    RECT {
        left: rect.left().round() as i32,
        top: rect.top().round() as i32,
        right: rect.right().round() as i32,
        bottom: rect.bottom().round() as i32,
    }
}

fn rgb(color: Color32) -> COLORREF {
    COLORREF(u32::from(color.r()) | (u32::from(color.g()) << 8) | (u32::from(color.b()) << 16))
}

fn fill(dc: HDC, rect: RECT, color: Color32) {
    unsafe {
        let brush = CreateSolidBrush(rgb(color));
        FillRect(dc, &rect, brush);
        let _ = DeleteObject(brush.into());
    }
}

fn rounded(dc: HDC, rect: RECT, radius: i32, color: Color32) {
    unsafe {
        let brush = CreateSolidBrush(rgb(color));
        let old_brush = SelectObject(dc, brush.into());
        let old_pen = SelectObject(dc, GetStockObject(NULL_PEN));
        let _ = RoundRect(
            dc,
            rect.left,
            rect.top,
            rect.right,
            rect.bottom,
            radius,
            radius,
        );
        SelectObject(dc, old_brush);
        SelectObject(dc, old_pen);
        let _ = DeleteObject(brush.into());
    }
}

fn create_font(height: i32, family: PCWSTR, weight: i32) -> HFONT {
    unsafe {
        CreateFontW(
            -height,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            ANTIALIASED_QUALITY,
            0,
            family,
        )
    }
}

fn text_width<'a>(
    dc: HDC,
    lines: impl IntoIterator<Item = &'a str>,
    height: i32,
    family: PCWSTR,
) -> i32 {
    unsafe {
        let font = create_font(height, family, 500);
        let old = SelectObject(dc, font.into());
        let mut encoded = Vec::new();
        let mut widest = 0;
        for line in lines {
            encoded.clear();
            encoded.extend(line.encode_utf16());
            let mut extent = SIZE::default();
            if GetTextExtentPoint32W(dc, &encoded, &mut extent).as_bool() {
                widest = widest.max(extent.cx);
            }
        }
        SelectObject(dc, old);
        let _ = DeleteObject(font.into());
        widest
    }
}

fn draw_text(
    dc: HDC,
    text: &str,
    rect: RECT,
    height: i32,
    color: Color32,
    font: PCWSTR,
    align: DRAW_TEXT_FORMAT,
) {
    draw_styled_text(dc, text, rect, height, color, (font, 500), align);
}

fn draw_styled_text(
    dc: HDC,
    text: &str,
    mut rect: RECT,
    height: i32,
    color: Color32,
    (font, weight): (PCWSTR, i32),
    align: DRAW_TEXT_FORMAT,
) {
    let mut text: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        let font = create_font(height, font, weight);
        let old = SelectObject(dc, font.into());
        SetTextColor(dc, rgb(color));
        SetBkMode(dc, TRANSPARENT);
        DrawTextW(
            dc,
            &mut text,
            &mut rect,
            align | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        SelectObject(dc, old);
        let _ = DeleteObject(font.into());
    }
}
