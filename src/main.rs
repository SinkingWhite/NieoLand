#![cfg_attr(windows, windows_subsystem = "windows")]

// Cross-platform modules.
mod activity;
#[cfg(windows)]
mod branding;
#[cfg(windows)]
mod capture;
mod clipboard;
mod compact_lyrics;
#[cfg(windows)]
mod credentials;
#[cfg(windows)]
mod drop_target;
mod geometry;
#[cfg(windows)]
mod hotkeys;
mod lyric_paint;
#[cfg(windows)]
mod media_artwork;
mod music_lyrics;
#[cfg(windows)]
mod netease_playback;
mod notices;
#[cfg(windows)]
mod notification_feed;
mod page_registry;
#[cfg(windows)]
mod pet;
#[cfg(windows)]
mod presentation;
mod services;
mod settings;
mod theme;
mod verification_code;
mod weather_locations;

// Windows-only: Win32 capsule/tray/services and the eframe OpenGL renderer.
#[cfg(windows)]
mod live;
#[cfg(windows)]
mod media_feed;
#[cfg(windows)]
mod native;
#[cfg(windows)]
mod pages;
#[cfg(windows)]
mod resident;
#[cfg(windows)]
mod tray;

#[cfg(windows)]
use eframe::egui::{self, pos2, vec2, Align2, FontId, Pos2, Rect, Sense, Shape, Stroke, Vec2};
#[cfg(windows)]
use geometry::{Edge, Spring};
#[cfg(windows)]
pub use page_registry::PAGES;
#[cfg(windows)]
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
#[cfg(windows)]
use settings::Settings;
#[cfg(windows)]
use std::io::Read;
#[cfg(windows)]
use std::sync::mpsc::{self, Receiver, TryRecvError};
#[cfg(windows)]
use std::time::{Duration, Instant};
#[cfg(windows)]
use theme::Palette;
#[cfg(windows)]
use windows::Win32::{Foundation::HWND, System::SystemInformation::GetLocalTime};

#[cfg(windows)]
const WINDOW_TITLE: &str = "NieoLand";
#[cfg(windows)]
const FRAME: Duration = Duration::from_millis(16);

#[cfg(windows)]
fn main() {
    if std::env::args_os().any(|arg| arg == "--licenses") {
        let _ = std::fs::create_dir_all(settings::data_dir());
        let path = settings::data_dir().join("LICENSES.txt");
        if std::fs::write(&path, licenses_text()).is_ok() {
            native::open(path);
        }
        return;
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|arg| arg == "--autostart") {
        native::wait_for_desktop();
    }
    if args.first().is_some_and(|arg| arg == "--media") {
        media_feed::run_child();
    } else if args
        .first()
        .is_some_and(|arg| arg == "--system-widgets-probe")
        && cfg!(any(debug_assertions, feature = "dev-tools"))
    {
        let audio=services::audio_controls::snapshot(true).map(|audio| serde_json::json!({
            "output_count":audio.outputs.len(),"app_count":audio.apps.len(),
            "selected_output_count":audio.outputs.iter().filter(|output|output.selected).count(),
            "has_microphone":audio.microphone.is_some(),
        }));
        let system = services::system_controls::snapshot();
        let _ = serde_json::to_writer(
            std::io::stdout().lock(),
            &serde_json::json!({"audio":audio,"system":system}),
        );
    } else if args
        .first()
        .is_some_and(|arg| arg == "--caption-model-download")
    {
        live::download_model();
    } else if args.first().is_some_and(|arg| arg == "--listen") {
        live::run();
    } else if args.first().is_some_and(|arg| arg == "--fetch") {
        if services::fetch_in_worker().is_err() {
            std::process::exit(1);
        }
    } else if args.first().is_some_and(|arg| arg == "--expanded") {
        trace_hover("renderer-entry");
        let owner = args
            .get(1)
            .and_then(|value| value.parse::<isize>().ok())
            .unwrap_or(0);
        let mode = args.get(2).map(String::as_str).unwrap_or("hover");
        let speculative = args.get(3).is_some_and(|arg| arg == "preload");
        let mut backdrop = None;
        if speculative || args.get(3).is_some_and(|arg| arg == "backdrop") {
            let mut colors = [64; native::BACKDROP_BYTES];
            if std::io::stdin().read_exact(&mut colors).is_ok() {
                backdrop = Some(colors);
            }
        }
        run_egui(Some((owner, mode.to_owned())), backdrop, speculative);
    } else if args.first().is_some_and(|arg| arg == "--legacy-resident")
        && cfg!(any(debug_assertions, feature = "dev-tools"))
    {
        if let Err(error) = resident::run() {
            let _ = std::fs::create_dir_all(settings::data_dir());
            let _ = std::fs::write(settings::data_dir().join("startup.log"), error.to_string());
        }
    } else {
        // Direct launch and the historical --eframe-resident alias share one entry.
        run_egui(None, None, false);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("NieoLand currently supports Windows only.");
}

#[cfg(windows)]
fn run_egui(
    worker: Option<(isize, String)>,
    backdrop: Option<[u8; native::BACKDROP_BYTES]>,
    speculative: bool,
) {
    let settings = Settings::load();
    let monitor = native::monitor_named(&settings.island.screen_name);
    let page = initial_page(&settings);
    let size = initial_size(&settings, worker.is_some(), page);
    let work = Rect::from_min_max(
        monitor.work.min / monitor.scale,
        monitor.work.max / monitor.scale,
    );
    let body = settings
        .island
        .edge
        .body(work, size, settings.island.pos.clamp(0.0, 1.0));
    let viewport = Rect::from_points(&geometry::attached(body, settings.island.edge, 17.0, false))
        .intersect(work);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(WINDOW_TITLE)
            .with_icon(branding::icon_data(256))
            .with_decorations(false)
            .with_transparent(true)
            .with_resizable(false)
            .with_taskbar(false)
            .with_active(false)
            .with_always_on_top()
            .with_drag_and_drop(true)
            .with_position(viewport.min)
            .with_inner_size(viewport.size()),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    trace_hover("eframe-enter");
    if let Err(error) = eframe::run_native(
        WINDOW_TITLE,
        options,
        Box::new(move |cc| {
            trace_hover("eframe-app-creation");
            let mut island = Island::new(cc, settings, monitor, worker, backdrop);
            if speculative {
                if !native::cloak(island.hwnd, true) {
                    return Err("DWM could not hide the speculative renderer".into());
                }
                let repaint = cc.egui_ctx.clone();
                let (send, receive) = mpsc::channel();
                std::thread::spawn(move || {
                    let committed = std::io::stdin().read_exact(&mut [0_u8]).is_ok();
                    let _ = send.send(committed);
                    repaint.request_repaint();
                });
                island.hover_commit = Some(receive);
            }
            Ok(Box::new(island))
        }),
    ) {
        let _ = std::fs::create_dir_all(settings::data_dir());
        let _ = std::fs::write(settings::data_dir().join("startup.log"), error.to_string());
    }
}

/// License bundle for the application and its bundled assets.
pub(crate) fn licenses_text() -> String {
    concat!(
        include_str!("../LICENSE"),
        "\nNoto Sans CJK SC. Copyright 2014-2021 Adobe.\n",
        include_str!("../assets/OFL.txt"),
        "\nSherpa ONNX\n",
        include_str!("../assets/sherpa-onnx.LICENSE"),
        "\nWhisper · OpenAI\n",
        include_str!("../assets/whisper.LICENSE"),
        "\nWhisperLive (caption workflow reference)\n",
        include_str!("../assets/whisperlive.LICENSE"),
        "\nWhisper-Streaming (algorithm research reference)\n",
        include_str!("../assets/whisper-streaming.LICENSE"),
        "\nSenseVoice code\n",
        include_str!("../assets/sensevoice-code.LICENSE"),
        "\nSenseVoice model weights · FunASR Model License\n",
        include_str!("../assets/sensevoice-model.LICENSE"),
        "\nDaozai\n",
        include_str!("../assets/daozai.LICENSE"),
        "\nLyrix\n",
        include_str!("../assets/lyrix.LICENSE"),
        "\nAreaCity\n",
        include_str!("../assets/area-city.LICENSE"),
        "\nOfficial provider icons · source and trademark notices\n",
        include_str!("../assets/provider-icons/NOTICE.md"),
        "\nSVG rendering libraries\n",
        include_str!("../assets/svg-rendering.LICENSE"),
        "\nIMAP client\n",
        include_str!("../assets/mail-imap.LICENSE"),
        "\nIMAP protocol parser\n",
        include_str!("../assets/mail-imap-proto.LICENSE"),
        "\nMail MIME parser\n",
        include_str!("../assets/mail-parser.LICENSE"),
        "\nLettre SMTP\n",
        include_str!("../assets/mail-lettre.LICENSE"),
        "\nNative TLS\n",
        include_str!("../assets/mail-native-tls.LICENSE")
    )
    .to_string()
}

/// Sample the desktop behind the capsule without ever blocking the renderer.
/// `GetPixel` costs milliseconds per call and a `BitBlt` of the screen still
/// stalls the frame, so the whole read happens on this thread; the UI thread
/// only drains the channel.
fn spawn_backdrop_sampler() -> (std::sync::Arc<std::sync::Mutex<Pos2>>, Receiver<[u8; 3]>) {
    let point = std::sync::Arc::new(std::sync::Mutex::new(pos2(0.0, 0.0)));
    let shared = point.clone();
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(1500));
        let sample = *shared.lock().unwrap_or_else(|error| error.into_inner());
        if sample == pos2(0.0, 0.0) {
            continue;
        }
        let color = native::desktop_color(sample);
        let [red, green, blue, _] = color.to_array();
        if send.send([red, green, blue]).is_err() {
            break;
        }
    });
    (point, receive)
}

fn trace_enabled() -> bool {
    std::env::var("NIEOLAND_TRACE_HOVER").is_ok_and(|value| value == "1")
}

fn trace_hover(event: &str) {
    if trace_enabled() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_micros();
        eprintln!("nieoland-hover {now} {} {event}", std::process::id());
    }
}

/// Environment flags use the `NIEOLAND_` prefix. The old `WISLAND_` names
/// still work as fallbacks so existing test scripts keep working.
pub fn env_flag(suffix: &str) -> bool {
    std::env::var_os(format!("NIEOLAND_{suffix}")).is_some()
        || std::env::var_os(format!("WISLAND_{suffix}")).is_some()
}

pub fn env_value(suffix: &str) -> Option<std::ffi::OsString> {
    std::env::var_os(format!("NIEOLAND_{suffix}"))
        .or_else(|| std::env::var_os(format!("WISLAND_{suffix}")))
}

#[cfg(windows)]
fn initial_page(config: &Settings) -> usize {
    PAGES
        .iter()
        .position(|def| {
            def.key == config.island.default_tab
                && !config
                    .island
                    .hidden_pages
                    .iter()
                    .any(|hidden| hidden == def.key)
        })
        .unwrap_or(0)
}

#[cfg(windows)]
fn initial_size(config: &Settings, expanded: bool, page: usize) -> Vec2 {
    let mut size = size_for(config, expanded, page, false);
    if expanded && PAGES[page].key == "clip" && clipboard::read().is_empty() {
        size.y = 216.0;
    }
    size
}

#[cfg(windows)]
fn size_for(settings: &Settings, expanded: bool, page: usize, weather: bool) -> Vec2 {
    if expanded {
        vec2(
            640.0,
            if PAGES[page].key == "ctl" {
                settings.controls.height()
            } else {
                PAGES[page].expanded_height
            } + 66.0,
        )
    } else if settings.island.edge_strip {
        if settings.island.edge.horizontal() {
            vec2(96.0, 4.0)
        } else {
            vec2(4.0, 96.0)
        }
    } else if settings.island.compact_view == "music" {
        vec2(190.0, 36.0)
    } else if weather {
        // The original widens the capsule to fit the weather beside the clock.
        vec2(214.0, 34.0)
    } else {
        vec2(150.0, 34.0)
    }
}

#[cfg(windows)]
struct Drag {
    center_offset: Vec2,
    previous: Pos2,
    velocity: Vec2,
}

#[cfg(windows)]
enum ThemeLeave {
    Page(usize),
    Command(String),
}

#[cfg(windows)]
struct Island {
    config: Settings,
    monitor: native::Monitor,
    hwnd: HWND,
    tray: tray::Tray,
    worker: Option<isize>,
    worker_frames: u8,
    preview_page_to_ack: Option<usize>,
    hover_commit: Option<Receiver<bool>>,
    expanded: bool,
    page: usize,
    width: Spring,
    height: Spring,
    compact_alpha: Spring,
    last: Instant,
    hover_since: Option<Instant>,
    out_since: Option<Instant>,
    down_since: Option<Instant>,
    drag: Option<Drag>,
    last_outline: Vec<Pos2>,
    last_bounds: Rect,
    pages: pages::Pages,
    nav_widths: [Spring; PAGES.len()],
    backdrop: [u8; native::BACKDROP_BYTES],
    texture: theme::assets::SurfaceCache,
    backdrop_sampled: Instant,
    presentation: presentation::Presentation,
    /// Capture exclusion actually applied, so the alpha probe can run with the
    /// window capturable and exclusion is restored afterwards.
    excluded: Option<bool>,
    /// A screen read costs ~6 ms per pixel here, so the adaptive-theme sample
    /// runs on its own thread and lands through this channel.
    sample_point: std::sync::Arc<std::sync::Mutex<Pos2>>,
    sample_rx: Receiver<[u8; 3]>,
    /// Compact capsule weather: (temperature, Open-Meteo code).
    weather: Option<(f32, u16)>,
    weather_job: Option<Receiver<Option<(f32, u16)>>>,
    weather_at: Instant,
    /// Drag state: whether the capsule is still attached to its edge.
    connected: bool,
    drip: Option<(f32, Instant)>,
    drip_outline: Vec<Pos2>,
    caption: Option<std::process::Child>,
    /// Compact-capsule face; the home page keeps its own instance.
    capsule_pet: pet::Pet,
    /// Compact music view: SMTC session (from the `--media` child), lyrics and the play button.
    capsule_track: Option<services::Track>,
    music_visibility: media_feed::MusicVisibility,
    capsule_lyrics: Option<std::sync::Arc<services::Lyrics>>,
    capsule_lyrics_job: Option<Receiver<Result<services::Lyrics, String>>>,
    capsule_artwork: Option<(std::sync::Arc<String>, egui::TextureHandle)>,
    capsule_lyrics_status: String,
    lyrics_retry_at: Option<Instant>,
    lyrics_attempts: u8,
    capsule_song: (String, String),
    capsule_lyric_width: f32,
    play_rect: Rect,
    bars: [f32; 4],
    compact_lyrics: compact_lyrics::View,
    /// Live subtitle snapshot for the capsule (running + last row + freshness).
    caption_state: live::State,
    caption_visible: bool,
    caption_checked: Instant,
    /// Cached left-elided subtitle lines: (ja, zh, width, [ja_shown, zh_shown]).
    subtitle_cache: (String, String, f32, Vec<String>),
    /// Geometry of the two content layers, in window-local logical coordinates.
    /// Both are laid out at their final size and cross-faded, so neither drifts
    /// while the shell morphs.
    compact_body: Rect,
    expanded_body: Rect,
    capsule_size: Vec2,
    capsule_alpha: f32,
    page_alpha: f32,
    shelf_target: Option<drop_target::Target>,
    shelf_hovered: bool,
    shelf_pending: Vec<drop_target::Payload>,
    shelf_job: Option<Receiver<usize>>,
    shelf_feedback: Option<(String, Instant)>,
    activity_watch: activity::Watcher,
    activity_now: Option<(activity::Activity, Instant)>,
    media_feed: Option<media_feed::MediaFeed>,
    _mail_background: Option<services::mail::Background>,
    hotkeys: Option<hotkeys::Watcher>,
    cycle_at: Instant,
    theme_leave: Option<ThemeLeave>,
    theme_preview_expanded: Option<bool>,
}

#[cfg(windows)]
impl Island {
    fn new(
        cc: &eframe::CreationContext<'_>,
        mut config: Settings,
        monitor: native::Monitor,
        worker: Option<(isize, String)>,
        backdrop: Option<[u8; native::BACKDROP_BYTES]>,
    ) -> Self {
        let handle = cc.window_handle().expect("Windows window").as_raw();
        let RawWindowHandle::Win32(handle) = handle else {
            unreachable!()
        };
        let hwnd = HWND(handle.hwnd.get() as *mut _);
        native::remove_frame(hwnd);
        theme::install_fonts(&cc.egui_ctx);
        let page = initial_page(&config);
        let now = Instant::now();
        let size = initial_size(&config, worker.is_some(), page);
        let compact_alpha = if worker.is_some() { 0.0 } else { 1.0 };
        if worker.as_ref().is_some_and(|(_, mode)| mode == "always") {
            config.island.expand_mode = "always".into();
        }
        let repaint = cc.egui_ctx.clone();
        let tray = if worker.is_some() {
            tray::Tray::menu_only(move || repaint.request_repaint())
        } else {
            tray::Tray::new(&config.island, move || repaint.request_repaint())
        };
        let (sample_point, sample_rx) = spawn_backdrop_sampler();
        let watch_off = env_flag("NO_WATCH");
        let activity_watch = activity::Watcher::start(
            {
                let repaint = cc.egui_ctx.clone();
                move || repaint.request_repaint()
            },
            worker.is_none() && !watch_off,
        );
        let hotkeys = (!watch_off)
            .then(|| {
                hotkeys::Watcher::start(&config.hotkeys, {
                    let repaint = cc.egui_ctx.clone();
                    move || repaint.request_repaint()
                })
            })
            .flatten();
        if worker.is_none() {
            let state = live::read();
            if state.running || state.downloading {
                live::stopped();
            }
        }
        let mut pages = pages::Pages::default();
        if PAGES[page].key == "trans" && live::read().running {
            pages.subtitles();
        }
        let mail_background = worker.is_none().then(services::mail::start_background);
        let mut app = Self {
            _mail_background: mail_background,
            tray,
            expanded: worker.is_some() || config.island.expand_mode == "always",
            worker: worker.map(|(owner, _)| owner),
            worker_frames: 0,
            preview_page_to_ack: None,
            hover_commit: None,
            pages,
            nav_widths: std::array::from_fn(|index| {
                Spring::new(if index == page { 104.0 } else { 34.0 })
            }),
            config,
            monitor,
            hwnd,
            page,
            width: Spring::new(size.x),
            height: Spring::new(size.y),
            compact_alpha: Spring::new(compact_alpha),
            last: now,
            hover_since: None,
            out_since: Some(now + Duration::from_millis(750)),
            down_since: None,
            drag: None,
            last_outline: Vec::new(),
            last_bounds: Rect::NOTHING,
            backdrop: backdrop.unwrap_or([64; native::BACKDROP_BYTES]),
            texture: Default::default(),
            backdrop_sampled: now - Duration::from_secs(1),
            presentation: presentation::Presentation::new(),
            excluded: None,
            sample_point,
            sample_rx,
            weather: None,
            weather_job: None,
            weather_at: now - Duration::from_secs(3600),
            connected: true,
            drip: None,
            drip_outline: Vec::new(),
            caption: None,
            capsule_pet: pet::Pet::default(),
            capsule_track: None,
            music_visibility: media_feed::MusicVisibility::default(),
            capsule_lyrics: None,
            capsule_lyrics_job: None,
            capsule_artwork: None,
            capsule_lyrics_status: String::new(),
            lyrics_retry_at: None,
            lyrics_attempts: 0,
            capsule_song: (String::new(), String::new()),
            capsule_lyric_width: 0.0,
            play_rect: Rect::NOTHING,
            bars: [0.0; 4],
            compact_lyrics: compact_lyrics::View::default(),
            caption_state: live::State::default(),
            caption_visible: false,
            caption_checked: now - Duration::from_secs(1),
            subtitle_cache: (String::new(), String::new(), 0.0, Vec::new()),
            compact_body: Rect::NOTHING,
            expanded_body: Rect::NOTHING,
            capsule_size: Vec2::ZERO,
            capsule_alpha: 1.0,
            page_alpha: 0.0,
            shelf_target: drop_target::Target::new(hwnd, cc.egui_ctx.clone())
                .map_err(|error| eprintln!("shelf drop target: {error}"))
                .ok(),
            shelf_hovered: false,
            shelf_pending: Vec::new(),
            shelf_job: None,
            shelf_feedback: None,
            activity_watch,
            activity_now: None,
            media_feed: None,
            hotkeys,
            cycle_at: now,
            theme_leave: None,
            theme_preview_expanded: None,
        };
        app.place(native::cursor());
        app.apply_native();
        native::compositor_alpha(hwnd);
        if let Some(owner) = app.worker {
            native::keep_below(hwnd, HWND(owner as *mut _));
        }
        app
    }

    fn resolved_theme(&self) -> theme::resolve::Resolved {
        if let Some(preview) = self.pages.theme_preview() {
            return preview;
        }
        use native::{BACKDROP_H, BACKDROP_W};
        let center = (BACKDROP_H / 2 * BACKDROP_W + BACKDROP_W / 2) * 3;
        let rgb = &self.backdrop[center..center + 3];
        let behind = egui::Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
        theme::resolve::resolve(&self.config.appearance, &self.config.island.theme, behind)
    }

    fn backdrop_texture(
        &mut self,
        ctx: &egui::Context,
        body_size: Vec2,
    ) -> (egui::TextureId, Palette) {
        let resolved = self.resolved_theme();
        let previous_error = self.texture.error.clone();
        let empty = Default::default();
        let (pending, revision) = self.pages.theme_assets().unwrap_or((&empty, 0));
        let texture = self
            .texture
            .texture(ctx, &resolved, body_size, pending, revision);
        if self.texture.error != previous_error {
            if let Some(error) = &self.texture.error {
                self.pages.preferences_status(format!(
                    "{error}；已回退纯色背景，可在主题设置中重新选择图片"
                ));
            }
        }
        (texture, resolved.palette)
    }

    fn apply_native(&mut self) {
        native::pass_through(
            self.hwnd,
            self.config.island.passthrough
                && !self.pages.theme_live()
                && !(self.expanded && PAGES[self.page].key == "settings"),
        );
        self.sync_capture();
    }

    /// Screen-capture exclusion covers the owner canvas and both Daozai layers.
    /// It stays off until the one-shot alpha probe has read a frame back.
    fn sync_capture(&mut self) {
        capture::configure(
            self.config.island.exclude_from_capture,
            self.config.island.capture_protection,
        );
        let exclude = self.config.island.exclude_from_capture
            && self.config.island.capture_protection
            && !self.presentation.probing();
        if self.excluded != Some(exclude) {
            native::capture_layers(self.hwnd, exclude);
            self.excluded = Some(exclude);
        }
    }

    fn place(&mut self, cursor: Pos2) -> (Rect, Vec<Pos2>) {
        let edge = self.config.island.edge;
        let scale = self.monitor.scale;
        let work = Rect::from_min_max(
            (self.monitor.work.min.to_vec2() / scale).to_pos2(),
            (self.monitor.work.max.to_vec2() / scale).to_pos2(),
        );
        let raw = vec2(self.width.x.max(4.0), self.height.x.max(4.0));
        // Whole physical pixels: a fractional body against an integer window rect
        // made the drawn content crawl inside its own frame during the morph.
        let size = vec2(
            (raw.x * scale).round().max(4.0) / scale,
            (raw.y * scale).round().max(4.0) / scale,
        );
        let anchored = edge.body(work, size, self.config.island.pos.clamp(0.0, 1.0));
        let strip = !self.expanded && self.config.island.edge_strip && size.x.min(size.y) < 5.0;
        let radius = 17.0 + (size.y - 34.0).clamp(0.0, 240.0) / 240.0 * 12.0;
        let (body, outline) = if let Some(drag) = &self.drag {
            let center = (cursor.to_vec2() / scale + drag.center_offset).to_pos2();
            let body = Rect::from_center_size(center, size);
            // The capsule snaps free of its edge past BREAK and re-attaches inside
            // JOIN, exactly like the native entry; the neck fades out as a drip.
            let gap = edge.depth(work, body);
            if self.connected && gap >= geometry::BREAK {
                self.connected = false;
                self.drip = Some((edge.along(body.center()), Instant::now()));
            } else if gap <= geometry::JOIN {
                if !self.connected {
                    self.drip = None;
                }
                self.connected = true;
            }
            let contour = if self.connected {
                geometry::drag_outline(body, edge, work, drag.velocity)
            } else {
                geometry::detached(body, radius, drag.velocity)
            };
            (body, contour)
        } else {
            self.connected = true;
            (
                anchored,
                geometry::attached(anchored, edge, if strip { 1.0 } else { radius }, strip),
            )
        };
        self.drip_outline =
            self.drip
                .filter(|_| self.drag.is_some())
                .map_or_else(Vec::new, |(center, start)| {
                    let phase = (start.elapsed().as_secs_f32() / 0.38).clamp(0.0, 1.0);
                    geometry::drip(edge, work, center, 7.5 * (1.0 - phase).powi(2))
                });
        if self
            .drip
            .is_some_and(|(_, start)| start.elapsed().as_secs_f32() > 0.38)
        {
            self.drip = None;
        }
        let mut border = Rect::from_points(&outline).expand(2.0 / scale);
        if !self.drip_outline.is_empty() {
            border = border.union(Rect::from_points(&self.drip_outline));
        }
        if self.drag.is_none() {
            border = border.intersect(work);
        }
        // Tried and rejected here: holding one canvas for the whole morph (or
        // reserving it for the page's lifetime) does remove the per-frame resize,
        // but it measured *worse* - the blank gap came from the fade schedule, not
        // from the swapchain (verification/frames-r8, frames-r9).
        let physical = Rect::from_min_max(
            pos2(
                (border.left() * scale).floor(),
                (border.top() * scale).floor(),
            ),
            pos2(
                (border.right() * scale).ceil(),
                (border.bottom() * scale).ceil(),
            ),
        );
        let translation = -(physical.min.to_vec2() / scale);
        let outline: Vec<_> = outline.into_iter().map(|p| p + translation).collect();
        if self.last_bounds != physical {
            native::place(self.hwnd, physical);
            self.last_bounds = physical;
        }
        // Both content layers sit at their final geometry; only the shell morphs.
        // A drag moves the island itself, so the layers follow the body there.
        let fraction = self.config.island.pos.clamp(0.0, 1.0);
        if self.drag.is_some() {
            self.compact_body = body.translate(translation);
            self.expanded_body = self.compact_body;
        } else {
            let expanded = size_for(&self.config, true, self.page, false);
            self.compact_body = edge
                .body(work, self.capsule_size, fraction)
                .translate(translation);
            self.expanded_body = edge.body(work, expanded, fraction).translate(translation);
        }
        if self.last_outline != outline {
            // No SetWindowRgn: the region is an integer mask and was cutting the
            // antialiased shoulder and side edges. WM_NCHITTEST uses this polygon
            // to pass clicks through the transparent corners instead.
            native::hit_outline(&outline, scale);
            self.last_outline.clone_from(&outline);
        }
        (body.translate(translation), outline)
    }

    fn command(&mut self, action: &str, ctx: &egui::Context) {
        if matches!(action, "exit" | "reload") && self.pages.theme_pending(&self.config) {
            self.pages.stop_theme_preview();
            self.theme_leave = Some(ThemeLeave::Command(action.into()));
            self.page = PAGES
                .iter()
                .position(|page| page.key == "settings")
                .unwrap_or(0);
            self.expanded = true;
            return;
        }
        let island = &mut self.config.island;
        match action {
            "exit" => {
                if let Some(owner) = self.worker {
                    resident::notify(owner, windows::Win32::UI::WindowsAndMessaging::WM_CLOSE);
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            "toggle" => self.expanded = !self.expanded,
            "wake" => {
                self.expanded = true;
                self.out_since = Some(Instant::now() + Duration::from_secs(2));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            "settings" => {
                self.page = PAGES
                    .iter()
                    .position(|page| page.key == "settings")
                    .unwrap_or(0);
                self.expanded = true;
                // The native hit test gives the settings page priority while expanded.
                self.out_since = None;
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            "strip" => island.edge_strip = !island.edge_strip,
            "pass" => island.passthrough = !island.passthrough,
            "capture" => island.exclude_from_capture = !island.exclude_from_capture,
            "config" => native::open(settings::config_path()),
            "directory" => native::open(settings::data_dir()),
            "startup" => native::toggle_autostart(),
            "reload" => {
                let in_settings = PAGES[self.page].key == "settings";
                self.config = Settings::load();
                self.expanded = in_settings || self.config.island.expand_mode == "always";
                self.pages.reset_preferences();
                self.texture = Default::default();
                self.apply_preferences(
                    ctx,
                    pages::PreferencesChange {
                        weather: true,
                        stocks: true,
                        clash: true,
                        hotkeys: true,
                    },
                );
            }
            action => match action.split_once(':') {
                Some(("renderer", value))
                    if settings::RENDERERS.iter().any(|(key, _)| *key == value) =>
                {
                    island.renderer = value.into();
                }
                Some(("theme", value)) => {
                    island.theme = value.into();
                    self.config.appearance.selected = None;
                }
                Some(("home", "music")) => island.home_music = !island.home_music,
                Some(("home", "actions")) => island.home_actions = !island.home_actions,
                Some(("mode", value)) => {
                    island.expand_mode = value.into();
                    self.expanded = value == "always";
                }
                Some(("page", value)) => {
                    if let Some(index) = island.hidden_pages.iter().position(|page| page == value) {
                        island.hidden_pages.remove(index);
                    } else {
                        island.hidden_pages.push(value.into());
                        if PAGES[self.page].key == value {
                            self.page = 0;
                        }
                    }
                }
                Some(("window", handle)) => {
                    if let Ok(handle) = handle.parse() {
                        native::wake_window(handle);
                    }
                }
                _ => return,
            },
        }
        self.apply_native();
        self.tray.refresh(&self.config.island);
        self.config.save();
    }

    fn apply_preferences(&mut self, ctx: &egui::Context, changes: pages::PreferencesChange) {
        self.config.island.renderer = "glow".into();
        self.cycle_at = Instant::now();
        self.monitor = native::monitor_named(&self.config.island.screen_name);
        self.apply_native();
        self.tray.refresh(&self.config.island);
        self.config.save();
        if changes.hotkeys {
            if let Some(watcher) = &self.hotkeys {
                watcher.rebind(&self.config.hotkeys);
            }
        }
        self.pages.invalidate_preferences(&changes);
        if changes.weather {
            self.weather_job = None;
            self.weather_at = Instant::now() - Duration::from_secs(15 * 60);
        }
        if !self.config.media.lyrics {
            self.capsule_lyrics = None;
            self.capsule_lyrics_job = None;
            self.capsule_lyrics_status.clear();
        } else if self.capsule_lyrics.is_none() && self.capsule_lyrics_job.is_none() {
            self.request_lyrics(ctx, false);
        }
        ctx.request_repaint();
    }

    fn hover(&mut self, ctx: &egui::Context, now: Instant, inside: bool, down: bool) {
        if self.pages.theme_live()
            || self.drag.is_some()
            || self.shelf_hovered
            || self.shelf_job.is_some()
            || !self.shelf_pending.is_empty()
            || self.pages.component_interaction_active()
            || self.pages.mail_busy()
            || (!self.expanded && self.compact_code().is_some())
            || ctx.is_context_menu_open()
            || ctx.memory(|m| m.any_popup_open())
            || ctx.wants_keyboard_input()
        {
            self.out_since = None;
            return;
        }
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON,
        };
        if self.pages.wordbook_active(
            !inside
                && unsafe {
                    GetAsyncKeyState(i32::from(VK_LBUTTON.0)) < 0
                        || GetAsyncKeyState(i32::from(VK_RBUTTON.0)) < 0
                },
        ) {
            self.out_since = None;
            if !inside {
                ctx.request_repaint_after(Duration::from_millis(25));
            }
            return;
        }
        let config = &self.config.island;
        if inside && (!config.passthrough || PAGES[self.page].key == "settings") {
            self.out_since = None;
            if !self.expanded && config.expand_mode == "hover" && !down {
                let start = *self.hover_since.get_or_insert(now);
                let delay = Duration::from_millis(config.hover_expand_ms);
                if now.saturating_duration_since(start) >= delay {
                    trace_hover("resident-gpu-expand");
                    self.expanded = true;
                    self.hover_since = None;
                    ctx.request_repaint();
                } else {
                    ctx.request_repaint_after(delay - now.saturating_duration_since(start));
                }
            }
        } else {
            self.hover_since = None;
            if self.expanded && config.expand_mode != "always" && !down {
                let start = *self.out_since.get_or_insert(now);
                let delay = Duration::from_millis(config.collapse_delay_ms);
                if now.saturating_duration_since(start) >= delay {
                    self.expanded = false;
                    self.out_since = None;
                    ctx.request_repaint();
                } else {
                    ctx.request_repaint_after(
                        start.saturating_duration_since(now) + delay
                            - now.saturating_duration_since(start),
                    );
                }
            }
        }
    }

    /// Collapsed size for the current view, including the wider music/subtitle
    /// cards and the weather extension of the clock.
    fn compact_size(&self, ctx: &egui::Context) -> Vec2 {
        let mut size = size_for(
            &self.config,
            false,
            self.page,
            self.weather.is_some() && self.capsule_view() == "clock",
        );
        match self.capsule_view() {
            "subtitle" => size = vec2(640.0, 60.0),
            "activity" => size = vec2(self.activity_width(ctx), 40.0),
            "music" => size = vec2(self.capsule_music_width(), 36.0),
            _ => {}
        }
        size
    }

    /// Which compact view is visible: the auto-show music state wins, otherwise
    /// the wheel-selected view. Mirrors the reference `view()`.
    fn capsule_view(&self) -> &'static str {
        if self
            .activity_now
            .as_ref()
            .is_some_and(|(event, since)| since.elapsed() < event.display_duration())
        {
            return "activity";
        }
        if self.caption_visible {
            return "subtitle";
        }
        if (self.config.media.auto_show || self.config.island.compact_view == "music")
            && self.music_visibility.visible(Instant::now())
        {
            return "music";
        }
        match self.config.island.compact_view.as_str() {
            "pet" => "pet",
            _ => "clock",
        }
    }

    /// Poll the SMTC session and synced lyrics for the compact music view.
    /// The lyrics always come from the `--fetch` child: the TLS stack is far too
    /// expensive to keep in a resident process.
    fn request_lyrics(&mut self, ctx: &egui::Context, manual: bool) {
        let Some(track) = &self.capsule_track else {
            return;
        };
        if !self.config.media.lyrics || track.title.is_empty() {
            return;
        }
        let request = services::ResidentFetch::LyricsForSource(music_lyrics::Request {
            source: track.source.clone(),
            title: track.title.clone(),
            artist: track.artist.clone(),
            album: track.album.clone(),
            album_artist: track.album_artist.clone(),
            duration: track.duration,
            song_id: track.song_id,
            manual,
        });
        if manual {
            self.lyrics_attempts = 0;
        }
        self.lyrics_attempts += 1;
        self.lyrics_retry_at = None;
        self.capsule_lyrics_status = "正在获取歌词…".into();
        let wake = ctx.clone();
        self.capsule_lyrics_job = Some(services::task(
            move || wake.request_repaint(),
            move || {
                services::fetch_for_resident(request)
                    .unwrap_or_else(|| Err("暂未获取歌词，请重试".into()))
            },
        ));
    }

    fn capsule_media_step(&mut self, ctx: &egui::Context, now: Instant) {
        // The shared feed stays alive through expansion, so collapse already knows
        // the lyric width and Home cannot select a different SMTC session.
        if self.media_feed.is_none()
            && (self.expanded
                || self.config.media.auto_show
                || self.config.island.compact_view == "music")
        {
            let wake = ctx.clone();
            self.media_feed = Some(media_feed::MediaFeed::start(move || wake.request_repaint()));
            trace_hover("media-feed-started");
        }
        let Some(media) = &self.media_feed else {
            return;
        };
        let received: Vec<_> = media.updates.try_iter().collect();
        if let Some(track) = received.last().cloned() {
            let song = track
                .as_ref()
                .map(|t| (t.title.clone(), t.artist.clone()))
                .unwrap_or_default();
            let source_changed =
                self.capsule_track.as_ref().map(|t| &t.source) != track.as_ref().map(|t| &t.source);
            let id_changed = self.capsule_track.as_ref().and_then(|t| t.song_id)
                != track.as_ref().and_then(|t| t.song_id);
            let metadata_changed =
                self.capsule_track
                    .as_ref()
                    .zip(track.as_ref())
                    .is_some_and(|(old, new)| {
                        old.album != new.album
                            || old.album_artist != new.album_artist
                            || old.duration <= 0.0 && new.duration > 0.0
                    });
            let changed =
                song != self.capsule_song || source_changed || id_changed || metadata_changed;
            self.capsule_track = track;
            if changed {
                self.capsule_song = song;
                self.capsule_lyrics = None;
                self.capsule_lyrics_job = None;
                self.capsule_lyrics_status.clear();
                self.lyrics_retry_at = None;
                self.lyrics_attempts = 0;
                self.capsule_lyric_width = 0.0;
                self.capsule_artwork = None;
                self.request_lyrics(ctx, false);
            }
            let cover = self.capsule_track.as_ref().and_then(|t| t.cover.as_ref());
            if let Some(cover) = cover {
                if self
                    .capsule_artwork
                    .as_ref()
                    .is_none_or(|(old, _)| old != cover)
                {
                    use base64::Engine;
                    let image = base64::engine::general_purpose::STANDARD
                        .decode(cover.as_bytes())
                        .ok()
                        .and_then(|bytes| image::load_from_memory(&bytes).ok());
                    if let Some(image) = image {
                        let rgba = image.to_rgba8();
                        let image = egui::ColorImage::from_rgba_unmultiplied(
                            [rgba.width() as usize, rgba.height() as usize],
                            rgba.as_raw(),
                        );
                        self.capsule_artwork = Some((
                            cover.clone(),
                            ctx.load_texture("music-cover", image, egui::TextureOptions::LINEAR),
                        ));
                    }
                }
            } else {
                self.capsule_artwork = None;
            }
            ctx.request_repaint();
        }
        self.music_visibility
            .observe(self.capsule_track.as_ref(), now);
        if let Some(delay) = self.music_visibility.hide_after(now) {
            ctx.request_repaint_after(delay);
        }
        let result = self
            .capsule_lyrics_job
            .as_ref()
            .and_then(|job| match job.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Disconnected) => Some(Err("暂未获取歌词，请重试".into())),
                Err(TryRecvError::Empty) => None,
            });
        if let Some(result) = result {
            self.capsule_lyrics_job = None;
            match result {
                Ok(lyrics) => {
                    self.capsule_lyrics_status = if lyrics.synced {
                        String::new()
                    } else {
                        "文本歌词 · 无同步时间轴".into()
                    };
                    self.capsule_lyric_width = lyrics
                        .rows()
                        .map(|row| {
                            ctx.fonts(|fonts| {
                                fonts
                                    .layout_no_wrap(
                                        row.to_owned(),
                                        FontId::proportional(13.0),
                                        egui::Color32::WHITE,
                                    )
                                    .rect
                                    .width()
                            })
                        })
                        .fold(0.0f32, f32::max)
                        + 120.0;
                    self.capsule_lyrics = Some(std::sync::Arc::new(lyrics));
                }
                Err(message) => {
                    self.capsule_lyrics_status = message;
                    if self.lyrics_attempts < 2 {
                        self.lyrics_retry_at = Some(now + Duration::from_secs(30));
                    }
                }
            }
            ctx.request_repaint();
        }
        if let Some(retry) = self.lyrics_retry_at {
            if now >= retry {
                self.request_lyrics(ctx, false);
            } else {
                ctx.request_repaint_after(retry - now);
            }
        }
        self.pages.set_music(
            self.capsule_track.clone(),
            self.capsule_lyrics.clone(),
            self.capsule_artwork
                .as_ref()
                .map(|(_, texture)| texture.clone()),
            self.capsule_lyrics_status.clone(),
        );
    }

    /// Global hotkeys and clipboard notifications from `hotkeys::Watcher`.
    fn drain_hotkeys(&mut self, ctx: &egui::Context) {
        let Some(watcher) = &self.hotkeys else {
            return;
        };
        while let Ok(status) = watcher.status.try_recv() {
            self.pages.preferences_status(status);
        }
        while let Ok(group) = watcher.notifications.try_recv() {
            self.activity_watch.flash(group);
        }
        let mut pressed = Vec::new();
        while let Ok(hotkey) = watcher.events.try_recv() {
            pressed.push(hotkey);
        }
        let mut copied = false;
        while watcher.clipboard.try_recv().is_ok() {
            copied = true;
        }
        for hotkey in pressed {
            match hotkey {
                hotkeys::Hotkey::Toggle => {
                    self.expanded = !self.expanded;
                    self.hover_since = None;
                    self.out_since = None;
                    if self.expanded {
                        native::raise(self.hwnd);
                    }
                }
                hotkeys::Hotkey::Clip => {
                    if let Some(index) = PAGES.iter().position(|page| page.key == "clip") {
                        self.page = index;
                        self.expanded = true;
                        self.out_since = None;
                        native::raise(self.hwnd);
                    }
                }
                hotkeys::Hotkey::Translate => {
                    self.pages.translate_clipboard(ctx, &self.config.translate);
                    if let Some(index) = PAGES.iter().position(|page| page.key == "trans") {
                        self.page = index;
                        self.expanded = true;
                        self.out_since = None;
                        native::raise(self.hwnd);
                    }
                }
            }
            ctx.request_repaint();
        }
        if copied {
            self.pages.refresh_clipboard();
            ctx.request_repaint();
        }
    }

    /// Volume / mute / new message cards, mirroring the reference `activity` view.
    fn drain_activity(&mut self) {
        if !self.config.island.compact_verification_codes
            && self
                .activity_now
                .as_ref()
                .is_some_and(|(event, _)| matches!(event.kind, activity::Kind::Code))
        {
            self.activity_now = None;
        }

        // Verification hook: `NIEOLAND_ACTIVITY_DEMO=1` shows one card 2 s after
        // start so the drawer can be photographed without touching the hardware.
        if self.activity_now.is_none()
            && cfg!(any(debug_assertions, feature = "dev-tools"))
            && std::env::var_os("NIEOLAND_ACTIVITY_DEMO").is_some()
            && self.last.elapsed() > Duration::ZERO
        {
            static DEMO: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
            let start = *DEMO.get_or_init(Instant::now);
            if start.elapsed() > Duration::from_millis(2000) {
                self.activity_now = Some((
                    activity::Activity {
                        kind: activity::Kind::Volume,
                        glyph: '\u{e767}',
                        title: "音量".into(),
                        sub: "42%".into(),
                        progress: Some(0.42),
                        color: None,
                        muted: false,
                    },
                    Instant::now() - Duration::from_millis(100),
                ));
            }
        }
        while let Ok(event) = self.activity_watch.events.try_recv() {
            if matches!(event.kind, activity::Kind::Code)
                && !self.config.island.compact_verification_codes
            {
                continue;
            }
            self.activity_now = Some((event, Instant::now()));
        }
        if self
            .activity_now
            .as_ref()
            .is_some_and(|(_, since)| since.elapsed() < Duration::from_millis(2600))
        {
            // Keep the card alive while it fades; 60 Hz is not needed for that.
        }
    }

    /// Poll the subtitle snapshot the `--listen` worker writes to `live.json`.
    fn caption_step(&mut self, ctx: &egui::Context, now: Instant) {
        let interval = if self.caption_state.running { 100 } else { 500 };
        if self.caption_checked.elapsed() < Duration::from_millis(interval) {
            return;
        }
        self.caption_checked = now;
        let snapshot = live::read();
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let visible = snapshot.running
            && snapshot.latest().is_some()
            && stamp.saturating_sub(snapshot.updated_ms) < 7_000;
        if visible {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if visible != self.caption_visible {
            self.caption_visible = visible;
            ctx.request_repaint();
        }
        self.caption_state = snapshot;
    }

    /// Two centred subtitle lines with left elision, so the newest words survive.
    fn capsule_subtitle(&mut self, ui: &mut egui::Ui, body: Rect, palette: Palette) {
        let Some(row) = self.caption_state.latest().cloned() else {
            return;
        };
        let alpha = self.capsule_alpha.clamp(0.0, 1.0);
        let width = body.width() - 36.0;
        // Laying the string out once per dropped character cost ~3 ms a frame; the
        // elision is a binary search and its result is cached per (text, width).
        if self.subtitle_cache.0 != row.text
            || self.subtitle_cache.1 != row.translated
            || (self.subtitle_cache.2 - width).abs() > 0.5
        {
            let elide = |text: &str, size: f32| -> String {
                let font = FontId::proportional(size);
                let measure = |value: &str| {
                    ui.fonts(|fonts| {
                        fonts
                            .layout_no_wrap(value.to_owned(), font.clone(), egui::Color32::WHITE)
                            .rect
                            .width()
                    })
                };
                let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
                if text.is_empty() || measure(&text) <= width {
                    return text;
                }
                let chars: Vec<char> = text.chars().collect();
                let suffix = |keep: usize| {
                    format!(
                        "…{}",
                        chars[chars.len().saturating_sub(keep)..]
                            .iter()
                            .collect::<String>()
                    )
                };
                let (mut low, mut high) = (0usize, chars.len());
                while low < high {
                    let middle = (low + high).div_ceil(2);
                    if measure(&suffix(middle)) <= width {
                        low = middle;
                    } else {
                        high = middle - 1;
                    }
                }
                suffix(low)
            };
            self.subtitle_cache = (
                row.text.clone(),
                row.translated.clone(),
                width,
                vec![elide(&row.text, 12.0), elide(&row.translated, 15.0)],
            );
        }
        let top = self.subtitle_cache.3.first().cloned().unwrap_or_default();
        let bottom = self.subtitle_cache.3.get(1).cloned().unwrap_or_default();
        if row.translated.is_empty() && !row.pending {
            ui.painter().text(
                body.center(),
                Align2::CENTER_CENTER,
                top,
                FontId::proportional(14.0),
                palette.text.gamma_multiply(alpha),
            );
        } else {
            ui.painter().text(
                pos2(body.center().x, body.center().y - 11.0),
                Align2::CENTER_CENTER,
                top,
                FontId::proportional(12.0),
                palette.secondary.gamma_multiply(0.62 * alpha),
            );
            ui.painter().text(
                pos2(body.center().x, body.center().y + 8.0),
                Align2::CENTER_CENTER,
                if bottom.is_empty() {
                    "…".to_owned()
                } else {
                    bottom
                },
                FontId::proportional(15.0),
                palette.text.gamma_multiply(alpha),
            );
        }
    }

    /// Activity card width: fixed for the volume slider, text driven otherwise.
    fn compact_code(&self) -> Option<&str> {
        if !self.config.island.compact_verification_codes || self.capsule_view() != "activity" {
            return None;
        }
        self.activity_now
            .as_ref()
            .filter(|(event, at)| {
                matches!(event.kind, activity::Kind::Code)
                    && at.elapsed() < event.display_duration()
            })
            .map(|(event, _)| event.title.as_str())
    }

    fn activity_width(&self, ctx: &egui::Context) -> f32 {
        let Some((event, _)) = &self.activity_now else {
            return 280.0;
        };
        if matches!(
            event.kind,
            activity::Kind::Volume | activity::Kind::Brightness
        ) {
            return 280.0;
        }
        let measure = |text: &str, size: f32| {
            ctx.fonts(|fonts| {
                fonts
                    .layout_no_wrap(
                        text.to_owned(),
                        FontId::proportional(size),
                        egui::Color32::WHITE,
                    )
                    .rect
                    .width()
            })
        };
        let width =
            70.0 + measure(
                &event.title,
                if matches!(event.kind, activity::Kind::Code) {
                    20.0
                } else {
                    13.0
                },
            ) + measure(&event.sub, 12.0);
        width.clamp(220.0, 460.0)
    }

    /// Draw the activity card exactly like the reference `_paint_activity`.
    fn capsule_activity(&mut self, ui: &mut egui::Ui, body: Rect, palette: Palette) {
        let Some((event, _)) = &self.activity_now else {
            return;
        };
        let alpha = self.capsule_alpha.clamp(0.0, 1.0);
        let center = body.center().y;
        let disc = Rect::from_center_size(pos2(body.left() + 22.0, center), vec2(26.0, 26.0));
        match event.color {
            Some((red, green, blue)) => {
                ui.painter().circle_filled(
                    disc.center(),
                    13.0,
                    egui::Color32::from_rgb(red, green, blue).gamma_multiply(alpha),
                );
                ui.painter().text(
                    disc.center(),
                    Align2::CENTER_CENTER,
                    event.glyph,
                    theme::icon_font(13.0),
                    egui::Color32::WHITE.gamma_multiply(alpha),
                );
            }
            None => {
                ui.painter().text(
                    disc.center(),
                    Align2::CENTER_CENTER,
                    event.glyph,
                    theme::icon_font(16.0),
                    palette.text.gamma_multiply(alpha),
                );
            }
        }
        let left = disc.right() + 10.0;
        if matches!(
            event.kind,
            activity::Kind::Volume | activity::Kind::Brightness
        ) {
            let value = event.progress.unwrap_or(0.0).clamp(0.0, 1.0);
            let width = (body.right() - 52.0 - left).max(20.0);
            let track = Rect::from_center_size(pos2(left + width / 2.0, center), vec2(width, 6.0));
            ui.painter()
                .rect_filled(track, 3.0, palette.track.gamma_multiply(alpha));
            let fill = Rect::from_min_size(track.min, vec2((width * value).max(6.0), 6.0));
            ui.painter()
                .rect_filled(fill, 3.0, palette.text.gamma_multiply(alpha));
            ui.painter().text(
                pos2(body.right() - 14.0, center),
                Align2::RIGHT_CENTER,
                if event.muted {
                    "静音".to_owned()
                } else {
                    format!("{}", (value * 100.0).round() as i32)
                },
                FontId::proportional(12.5),
                palette.text.gamma_multiply(alpha),
            );
            return;
        }
        let available = body.right() - 14.0 - left;
        let title_size = if matches!(event.kind, activity::Kind::Code) {
            20.0
        } else {
            13.0
        };
        if matches!(event.kind, activity::Kind::Code) && ui.rect_contains_pointer(body) {
            ui.output_mut(|out| out.cursor_icon = egui::CursorIcon::PointingHand);
        }
        ui.painter().text(
            pos2(left, center),
            Align2::LEFT_CENTER,
            &event.title,
            FontId::proportional(title_size),
            palette.text.gamma_multiply(alpha),
        );
        if !event.sub.is_empty() {
            let title_width = ui.fonts(|fonts| {
                fonts
                    .layout_no_wrap(
                        event.title.clone(),
                        FontId::proportional(title_size),
                        egui::Color32::WHITE,
                    )
                    .rect
                    .width()
            });
            if title_width + 10.0 < available {
                ui.painter().text(
                    pos2(left + title_width + 10.0, center),
                    Align2::LEFT_CENTER,
                    &event.sub,
                    FontId::proportional(12.0),
                    palette.secondary.gamma_multiply(alpha),
                );
            }
        }
    }

    /// Width the capsule needs for the music view, matching the reference sizing.
    fn capsule_music_width(&self) -> f32 {
        let playing = self
            .capsule_track
            .as_ref()
            .is_some_and(|track| track.playing);
        match &self.capsule_track {
            None => 190.0,
            Some(track) if track.title.is_empty() => 190.0,
            Some(_)
                if self
                    .capsule_lyrics
                    .as_ref()
                    .is_some_and(|lyrics| lyrics.synced)
                    && playing =>
            {
                self.capsule_lyric_width.clamp(300.0, 460.0)
            }
            Some(_) => 300.0,
        }
    }

    /// Draw the compact music view: cover, animated lyric/notes, level bars, play key.
    fn capsule_music(&mut self, ui: &mut egui::Ui, body: Rect, palette: Palette) {
        let alpha = self.capsule_alpha.clamp(0.0, 1.0);
        let center = body.center().y;
        let cover = Rect::from_center_size(pos2(body.left() + 21.0, center), vec2(26.0, 26.0));
        ui.painter()
            .rect_filled(cover, 7.0, palette.card.gamma_multiply(1.6 * alpha));
        if let Some((_, texture)) = &self.capsule_artwork {
            egui::Image::new((texture.id(), cover.size()))
                .corner_radius(7.0)
                .tint(egui::Color32::WHITE.gamma_multiply(alpha))
                .paint_at(ui, cover);
        } else {
            ui.painter().text(
                cover.center(),
                Align2::CENTER_CENTER,
                '\u{e8d6}',
                theme::icon_font(13.0),
                palette.secondary.gamma_multiply(alpha),
            );
        }
        let right = body.right() - 8.0;
        self.play_rect = Rect::from_center_size(pos2(right - 14.0, center), vec2(28.0, 28.0));
        let playing = self
            .capsule_track
            .as_ref()
            .is_some_and(|track| track.playing);
        let hovered = ui
            .input(|input| input.pointer.hover_pos())
            .is_some_and(|point| self.play_rect.contains(point));
        if hovered {
            ui.painter().circle_filled(
                self.play_rect.shrink(1.0).center(),
                13.0,
                palette.hover.gamma_multiply(alpha),
            );
        }
        ui.painter().text(
            self.play_rect.center(),
            Align2::CENTER_CENTER,
            if playing { '\u{e769}' } else { '\u{e768}' },
            theme::icon_font(14.0),
            palette.text.gamma_multiply(alpha),
        );
        // Level bars: the reference feeds them the system peak; here they follow
        // the play state with the same four-bar motion.
        let bars_right = self.play_rect.left() - 6.0;
        let time = ui.input(|input| input.time) as f32;
        for index in 0..4 {
            let target = if playing {
                0.18 + (time * (7.3 + index as f32 * 2.1) + index as f32 * 1.7)
                    .sin()
                    .powi(2)
                    * 0.6
            } else {
                0.12
            };
            self.bars[index] += (target - self.bars[index]) * 0.35;
            let height = 4.0 + 14.0 * self.bars[index];
            let bar = Rect::from_center_size(
                pos2(bars_right - (3 - index) as f32 * 7.0, center),
                vec2(3.6, height),
            );
            ui.painter()
                .rect_filled(bar, 1.8, palette.text.gamma_multiply(0.85 * alpha));
        }
        // The lyric layer also handles empty/prelude rows and asynchronous lyric loading.
        let text_left = cover.right() + 10.0;
        let text_right = bars_right - 7.0 * 4.0 - 8.0;
        let position = self
            .capsule_track
            .as_ref()
            .map_or(0.0, services::Track::position);
        let line = self
            .capsule_lyrics
            .as_ref()
            .filter(|lyrics| {
                !lyrics.synced
                    || self
                        .capsule_track
                        .as_ref()
                        .is_some_and(|track| track.timeline_known)
            })
            .and_then(|lyrics| {
                let index = if lyrics.synced {
                    lyrics.index_at(position)
                } else {
                    Some(0)
                }?;
                Some((&lyrics.lines[index], position))
            });
        let clip = Rect::from_min_max(
            pos2(text_left, body.top() + 2.0),
            pos2(text_right, body.bottom() - 2.0),
        );
        let lyric_palette = Palette {
            text: palette.lyric_text,
            accent: self
                .config
                .media
                .lyric_highlight_color(palette.lyric_highlight),
            ..palette
        };
        self.compact_lyrics
            .paint(ui, clip, line, playing, alpha, lyric_palette);
        if playing {
            ui.ctx().request_repaint_after(Duration::from_millis(
                if self
                    .capsule_lyrics
                    .as_ref()
                    .is_some_and(|lyrics| lyrics.lines.iter().any(|line| !line.words.is_empty()))
                {
                    33
                } else {
                    66
                },
            ));
        }
    }

    /// Start or stop the `--listen` subtitle worker. The native entry forwards
    /// this to its own process; here the eframe entry owns the child directly.
    fn caption_toggle(&mut self, ctx: &egui::Context) {
        if let Some(owner) = self.worker {
            resident::notify(owner, resident::CAPTION_TOGGLE);
            return;
        }
        match self.caption.take() {
            Some(mut child) => {
                let _ = child.kill();
                let _ = child.wait();
                live::stopped();
                trace_hover("caption-stop");
            }
            None => {
                self.caption = live::spawn_caption();
                trace_hover(if self.caption.is_some() {
                    "caption-start"
                } else {
                    "caption-spawn-failed"
                });
            }
        }
        ctx.request_repaint();
    }

    fn finish_drag(&mut self, cursor: Pos2) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        self.monitor = native::monitor_at(cursor);
        let scale = self.monitor.scale;
        let body = Rect::from_center_size(
            cursor + drag.center_offset * scale,
            vec2(self.width.x, self.height.x) * scale,
        );
        (self.config.island.edge, self.config.island.pos) = Edge::snap(self.monitor.work, body);
        self.config
            .island
            .screen_name
            .clone_from(&self.monitor.name);
        self.config.save();
    }
}

#[cfg(windows)]
impl Drop for Island {
    fn drop(&mut self) {
        if let Some(mut child) = self.caption.take() {
            let _ = child.kill();
            let _ = child.wait();
            live::stopped();
        }
    }
}

#[cfg(windows)]
impl eframe::App for Island {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if self.pages.theme_window(ctx, &mut self.config) {
            self.tray.refresh(&self.config.island);
        }
        if self.pages.theme_live() {
            self.theme_preview_expanded.get_or_insert(self.expanded);
            self.expanded = true;
            self.out_since = None;
        } else if let Some(expanded) = self.theme_preview_expanded.take() {
            self.expanded = expanded;
            self.out_since = None;
            self.hover_since = None;
        }
        if ctx.input(|input| input.viewport().close_requested())
            && self.pages.theme_pending(&self.config)
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.command("exit", ctx);
        }
        if self
            .caption
            .as_mut()
            .is_some_and(|child| child.try_wait().is_ok_and(|exit| exit.is_some()))
        {
            self.caption = None;
            live::child_exited();
            trace_hover("caption-exited");
        }
        if let Some(commit) = &self.hover_commit {
            match commit.try_recv() {
                Ok(true) if native::cloak(self.hwnd, false) => {
                    self.hover_commit = None;
                    trace_hover("renderer-uncloaked");
                }
                Err(TryRecvError::Empty) => return,
                _ => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    return;
                }
            }
        }
        while let Ok(action) = self.tray.actions.try_recv() {
            self.command(&action, ctx);
        }
        if std::env::var("NIEOLAND_TRACE_FRAME").is_ok_and(|value| value == "1") {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_micros();
            eprintln!(
                "nieoland-frame {stamp} {} {} {}",
                std::process::id(),
                self.width.x,
                self.height.x
            );
        }
        let now = Instant::now();
        self.presentation.probe(ctx);
        self.sync_capture();
        let dt = now
            .saturating_duration_since(self.last)
            .as_secs_f32()
            .clamp(0.001, 0.05);
        self.last = now;
        let was_expanded = self.expanded;
        if let Some(target) = &self.shelf_target {
            self.shelf_hovered = target.hovering();
            self.shelf_pending.extend(target.take());
        }
        if let Some(job) = &self.shelf_job {
            let result = job.try_recv();
            if !matches!(result, Err(std::sync::mpsc::TryRecvError::Empty)) {
                let count = result.unwrap_or_default();
                self.shelf_job = None;
                let message = if count > 0 {
                    format!("已置物 {count} 项")
                } else {
                    "置物失败，请重试".into()
                };
                self.shelf_feedback = Some((message, now));
                if count > 0 {
                    self.pages.open_shelf();
                    if let Some(page) = PAGES.iter().position(|page| page.key == "clip") {
                        self.page = page;
                    }
                    self.expanded = true;
                    self.out_since = None;
                }
            }
        }
        if self.shelf_job.is_none() && !self.shelf_pending.is_empty() {
            let payloads = std::mem::take(&mut self.shelf_pending);
            let wake = ctx.clone();
            self.shelf_job = Some(services::task(
                move || wake.request_repaint(),
                move || {
                    clipboard::shelve(
                        payloads
                            .into_iter()
                            .flat_map(drop_target::Payload::entries)
                            .collect(),
                    )
                },
            ));
            self.expanded = true;
        }
        if self.shelf_hovered && self.config.island.expand_mode != "never" {
            self.expanded = true;
        }
        if ctx.input(|input| !input.raw.hovered_files.is_empty())
            && self.config.island.expand_mode != "never"
        {
            self.expanded = true;
        }
        let cycle = Duration::from_secs(self.config.island.auto_cycle_s);
        if self.expanded || !matches!(self.capsule_view(), "clock" | "pet") {
            self.cycle_at = now;
        } else if self.worker.is_none()
            && !cycle.is_zero()
            && now.duration_since(self.cycle_at) >= cycle
        {
            self.config.island.compact_view = if self.capsule_view() == "clock" {
                "pet"
            } else {
                "clock"
            }
            .into();
            self.cycle_at = now;
        }
        let cursor = native::cursor();
        self.capsule_media_step(ctx, now);
        self.caption_step(ctx, now);
        self.drain_activity();
        self.drain_hotkeys(ctx);
        if self.pages.theme_live() {
            self.expanded = true;
        }
        self.pages.poll_translation(ctx);
        self.pages.poll_mail(ctx);
        self.capsule_size = self.compact_size(ctx);
        let mut target = size_for(
            &self.config,
            self.expanded,
            self.page,
            self.weather.is_some() && self.config.island.compact_view == "clock" && !self.expanded,
        );
        if !self.expanded {
            target = self.capsule_size;
        }
        if self.expanded && PAGES[self.page].key == "clip" && self.pages.clipboard_empty() {
            target.y = 216.0;
        }
        let mut expanded_size = size_for(&self.config, true, self.page, false);
        if PAGES[self.page].key == "clip" && self.pages.clipboard_empty() {
            expanded_size.y = 216.0;
        }
        let progress = geometry::expansion_progress(
            vec2(self.width.x, self.height.x),
            self.capsule_size,
            expanded_size,
        );
        let smooth = |t: f32| {
            let t = t.clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        // The capsule stays opaque until the page is already being revealed, then
        // leaves by 85 %: fading it out first left a hole where neither layer had
        // ink (2-10 blank frames in verification/frames-r8b and frames-r9).
        self.page_alpha = smooth((progress - 0.10) / 0.75);
        self.capsule_alpha = 1.0 - smooth((progress - 0.45) / 0.40);
        if self.expanded != was_expanded {
            // Expanding is the moment to reclaim the top of the z-order, like the
            // native entry: another topmost window must not swallow the island.
            native::raise(self.hwnd);
        }
        self.width.target = target.x;
        self.height.target = target.y;
        self.compact_alpha.target = if self.expanded { 0.0 } else { 1.0 };
        // The reference spring (300 / 0.62) overshoots ~8% and rings for most of a
        // second; at capsule scale that reads as the wheel bouncing back. The size
        // springs are near critically damped now: ~300 ms, no visible rebound.
        let (stiffness, damping) = (820.0, 1.0);
        let moving = self.width.step(dt, stiffness, damping)
            | self.height.step(dt, stiffness, damping)
            | self.compact_alpha.step(dt, 700.0, 1.0);
        if env_flag("TRACE_HOVER") && (moving || self.worker_frames < 2) {
            trace_hover(&format!(
                "resident-gpu-frame {} {} compact={} view={} expanded={}",
                self.width.x,
                self.height.x,
                self.capsule_size.x,
                self.capsule_view(),
                self.expanded
            ));
        }
        if let Some(owner) = self.worker {
            let resident = HWND(owner as *mut _);
            let mut painted_selection = false;
            if let Some(page) = self.preview_page_to_ack.take() {
                painted_selection = native::set_preview_page(resident, true, Some(page));
            }
            if let Some(page) =
                native::preview_page(resident, false).filter(|page| *page < PAGES.len())
            {
                if native::preview_page(resident, true) != Some(page) {
                    self.page = page;
                    self.config.island.default_tab = PAGES[page].key.into();
                    self.config.save();
                    self.preview_page_to_ack = Some(page);
                }
            }
            if self.hover_commit.is_none() && self.worker_frames < 8 && self.expanded {
                self.worker_frames += 1;
                if self.worker_frames == 1 {
                    trace_hover("renderer-first-update");
                }
                // The first render makes the winit window visible. Let the swapchain
                // present again after that transition before hiding the resident window.
                if self.worker_frames == 4 || (self.worker_frames > 4 && painted_selection) {
                    resident::notify_with_value(
                        owner,
                        resident::RENDERER_READY,
                        self.hwnd.0 as usize,
                    );
                }
                ctx.request_repaint_after(FRAME);
            } else if self.expanded && self.worker_frames >= 8 {
                if painted_selection {
                    resident::notify_with_value(
                        owner,
                        resident::RENDERER_READY,
                        self.hwnd.0 as usize,
                    );
                }
                if unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(resident) }
                    .as_bool()
                {
                    ctx.request_repaint_after(FRAME);
                }
            } else if !self.expanded && !moving {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        let down = ctx.input(|i| i.pointer.primary_down());
        if let Some(drag) = &mut self.drag {
            if down {
                if self.monitor.follow_drag(cursor) {
                    drag.velocity = Vec2::ZERO;
                } else {
                    drag.velocity = drag.velocity * 0.65
                        + (cursor - drag.previous) / (dt * self.monitor.scale) * 0.35;
                }
                drag.previous = cursor;
            } else {
                self.finish_drag(cursor);
            }
        }
        let marked = Instant::now();
        let (body, outline) = self.place(cursor);
        self.presentation.prepare_backdrop(
            self.hwnd,
            &outline,
            ctx.pixels_per_point(),
            self.resolved_theme()
                .background
                .as_ref()
                .is_none_or(|b| b.blur),
        );
        let placed = Instant::now();
        let local = ((cursor - self.last_bounds.min) / self.monitor.scale).to_pos2();
        self.pages.set_launcher_drop_point(local);
        if let Some(target) = &self.shelf_target {
            target.outline(
                outline
                    .iter()
                    .map(|point| self.last_bounds.min + point.to_vec2() * self.monitor.scale)
                    .collect(),
            );
        }
        let inside = body.expand(2.0).contains(local)
            || geometry::contains(&outline, local)
            || ctx.wants_keyboard_input();
        self.hover(ctx, now, inside, down);
        self.apply_native();

        if !self.expanded && !moving && self.worker.is_none() {
            let sample = match self.config.island.edge {
                Edge::Top => self.last_bounds.center_bottom() + vec2(0.0, 8.0),
                Edge::Bottom => self.last_bounds.center_top() - vec2(0.0, 8.0),
                Edge::Left => self.last_bounds.right_center() + vec2(8.0, 0.0),
                Edge::Right => self.last_bounds.left_center() - vec2(8.0, 0.0),
            };
            *self
                .sample_point
                .lock()
                .unwrap_or_else(|error| error.into_inner()) = sample;
            while let Ok([red, green, blue]) = self.sample_rx.try_recv() {
                for pixel in self.backdrop.chunks_exact_mut(3) {
                    pixel.copy_from_slice(&[red, green, blue]);
                }
                self.backdrop_sampled = now;
            }
            if let Some(job) = &self.weather_job {
                match job.try_recv() {
                    Ok(result) => {
                        self.weather = result;
                        self.weather_job = None;
                        self.weather_at = now;
                        ctx.request_repaint();
                    }
                    Err(TryRecvError::Disconnected) => {
                        self.weather_job = None;
                        self.weather_at = now;
                    }
                    Err(TryRecvError::Empty) => {}
                }
            }
            if self.weather_job.is_none()
                && self.weather_at.elapsed() >= Duration::from_secs(15 * 60)
                && !self
                    .config
                    .island
                    .hidden_pages
                    .iter()
                    .any(|page| page == "weather")
            {
                let city = self.config.weather.clone();
                let wake = ctx.clone();
                self.weather_at = now;
                // Fetch in the `--fetch` child, exactly like the native entry: the
                // TLS stack and the Open-Meteo JSON cost ~60 MB in-process and the
                // allocator keeps it, which is far too much for a resident capsule.
                self.weather_job = Some(services::task(
                    move || wake.request_repaint(),
                    move || services::fetch_for_resident(services::ResidentFetch::Weather(city)),
                ));
            }
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        let (texture, palette) = self.backdrop_texture(ctx, body.size());
        let prepared = Instant::now();
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                let painter = ui.painter();
                if !self.drip_outline.is_empty() {
                    let drip = geometry::mesh(&self.drip_outline, |point| {
                        palette.surface(point, body, true)
                    });
                    painter.add(Shape::mesh(drip));
                }
                let mut mesh = geometry::feathered_mesh(&outline, ctx.pixels_per_point());
                mesh.texture_id = texture;
                for vertex in &mut mesh.vertices {
                    vertex.uv = pos2(
                        ((vertex.pos.x - body.left()) / body.width()).clamp(0.0, 1.0),
                        ((vertex.pos.y - body.top()) / body.height()).clamp(0.0, 1.0),
                    );
                }
                painter.add(Shape::mesh(mesh));
                painter.add(Shape::closed_line(
                    outline,
                    Stroke::new(
                        1.0,
                        if self.shelf_hovered || self.shelf_job.is_some() {
                            palette.accent
                        } else {
                            palette.rim
                        },
                    ),
                ));
                if self.config.island.edge_strip && !self.expanded && body.size().min_elem() < 5.0 {
                    let response = ui.interact(body, ui.id().with("strip"), Sense::click());
                    if response.secondary_clicked() {
                        self.context_menu(ctx);
                    }
                    return;
                }

                let grab = if self.expanded {
                    Rect::from_min_size(body.min, vec2(body.width(), 47.0))
                } else {
                    body
                };
                let response = ui.interact(grab, ui.id().with("drag"), Sense::click_and_drag());
                if response.secondary_clicked() {
                    self.context_menu(ctx);
                }
                if response.double_clicked()
                    && self.drag.is_none()
                    && self.compact_code().is_none()
                    && !self.pages.theme_live()
                {
                    let next = if self.config.island.expand_mode == "never" {
                        "mode:hover"
                    } else {
                        "mode:never"
                    };
                    self.command(next, ctx);
                } else if response.clicked() && self.drag.is_none() && !self.expanded {
                    let play = response
                        .interact_pointer_pos()
                        .is_some_and(|point| self.play_rect.contains(point))
                        && self.capsule_view() == "music";
                    if let Some(code) = self.compact_code().map(str::to_owned) {
                        ctx.copy_text(code);
                        if let Some((event, _)) = &mut self.activity_now {
                            event.sub = "验证码 · 已复制".into();
                        }
                        ctx.request_repaint();
                    } else if play {
                        if let Some(media) = &self.media_feed {
                            media.control(
                                self.capsule_track
                                    .as_ref()
                                    .map_or("", |track| track.source.as_str()),
                                services::MediaAction::Play,
                            );
                        }
                        ctx.request_repaint();
                    } else if self.config.island.expand_mode != "never" {
                        trace_hover("resident-gpu-click-expand");
                        self.expanded = true;
                        self.hover_since = None;
                        self.out_since = None;
                        ctx.request_repaint();
                    }
                }
                if down && response.is_pointer_button_down_on() {
                    let start = *self.down_since.get_or_insert(now);
                    let threshold = Duration::from_millis(if self.expanded { 380 } else { 250 });
                    if response.dragged() || now.saturating_duration_since(start) >= threshold {
                        if self.drag.is_none() {
                            let scale = self.monitor.scale;
                            let screen_center =
                                self.last_bounds.min + body.center().to_vec2() * scale;
                            self.drag = Some(Drag {
                                center_offset: (screen_center - cursor) / scale,
                                previous: cursor,
                                velocity: Vec2::ZERO,
                            });
                        }
                    } else {
                        ctx.request_repaint_after(threshold - now.saturating_duration_since(start));
                    }
                } else if !down {
                    self.down_since = None;
                }
                // The page layer keeps drawing through the whole morph: it is laid
                // out at its final rect, clipped to the animated shell and faded by
                // the same progress that drives the capsule. No empty shell, no
                // content popping in, and the capsule cannot drift across the panel.
                let page_fade = self.page_alpha;
                if page_fade > 0.015 {
                    let layer = if self.drag.is_some() {
                        body
                    } else {
                        self.expanded_body
                    };
                    let shell = body;
                    let key = PAGES[self.page].key;
                    let interactive = page_fade > 0.55;
                    let mut action = None;
                    ui.scope_builder(egui::UiBuilder::new().max_rect(layer), |ui| {
                        ui.set_clip_rect(shell);
                        ui.set_opacity(page_fade);
                        if !interactive {
                            ui.disable();
                        }
                        if !self.pages.translation_settings_active() {
                            self.navigation(ui, layer, palette, dt);
                        }
                        action = self.pages.show(ui, layer, key, palette, &mut self.config);
                    });
                    match action {
                        Some(pages::Action::SettingsChanged(changes)) => {
                            self.apply_preferences(ctx, changes)
                        }
                        Some(pages::Action::Command(command)) => self.command(command, ctx),
                        Some(pages::Action::KeepOpen) => {
                            let pinned = self.config.island.expand_mode == "always";
                            self.config.island.expand_mode =
                                if pinned { "hover" } else { "always" }.into();
                            self.config.save();
                        }
                        Some(pages::Action::Pass) => self.command("pass", ctx),
                        Some(pages::Action::Subtitles) => {
                            if let Some(index) = PAGES.iter().position(|def| def.key == "trans") {
                                self.page = index;
                                self.pages.subtitles();
                                ctx.request_repaint();
                            }
                            self.caption_toggle(ctx);
                        }
                        Some(pages::Action::ToggleCaption) => self.caption_toggle(ctx),
                        Some(pages::Action::DownloadCaptionModel) => {
                            if self.caption.is_none() {
                                self.caption = live::spawn_model_download();
                            }
                            ctx.request_repaint();
                        }
                        Some(pages::Action::RetryLyrics) => self.request_lyrics(ctx, true),
                        Some(pages::Action::TranslationSettings) => {
                            self.command("settings", ctx);
                            self.pages.open_translation_settings();
                        }
                        None => {}
                    }
                }
                let capsule = if self.drag.is_some() {
                    body
                } else {
                    self.compact_body
                };
                let capsule_alpha = self.capsule_alpha;
                if capsule_alpha > 0.01 && self.capsule_view() == "activity" {
                    self.capsule_activity(ui, capsule, palette);
                } else if capsule_alpha > 0.01 && self.capsule_view() == "subtitle" {
                    self.capsule_subtitle(ui, capsule, palette);
                } else if capsule_alpha > 0.01 && self.capsule_view() == "music" {
                    self.capsule_music(ui, capsule, palette);
                } else if capsule_alpha > 0.01 && self.capsule_view() == "pet" {
                    let scale = ctx.pixels_per_point();
                    self.capsule_pet.paint(
                        ui,
                        capsule.center(),
                        scale,
                        palette.text,
                        palette.accent,
                        palette.dark,
                        0.0,
                    );
                } else if capsule_alpha > 0.01 {
                    let time = unsafe { GetLocalTime() };
                    let color = palette.text.gamma_multiply(capsule_alpha.clamp(0.0, 1.0));
                    ui.painter().text(
                        pos2(capsule.left() + 18.0, capsule.center().y),
                        Align2::LEFT_CENTER,
                        format!("{:02}:{:02}", time.wHour, time.wMinute),
                        FontId::proportional(15.0),
                        color,
                    );
                    if let Some((temperature, code)) = self.weather {
                        if capsule.width() > 180.0 {
                            ui.painter().text(
                                pos2(capsule.right() - 58.0, capsule.center().y),
                                Align2::CENTER_CENTER,
                                services::weather_label(code).1,
                                theme::icon_font(13.0),
                                palette.secondary.gamma_multiply(capsule_alpha),
                            );
                            ui.painter().text(
                                pos2(capsule.right() - 12.0, capsule.center().y),
                                Align2::RIGHT_CENTER,
                                format!("{temperature:.0}°"),
                                FontId::proportional(13.0),
                                palette.secondary.gamma_multiply(capsule_alpha),
                            );
                        }
                    }
                    ctx.request_repaint_after(Duration::from_millis(
                        60_020 - u64::from(time.wSecond) * 1000 - u64::from(time.wMilliseconds),
                    ));
                }
                let shelf_hint = if self.shelf_hovered {
                    Some("松开放入置物架")
                } else if self.shelf_job.is_some() {
                    Some("正在置物…")
                } else {
                    self.shelf_feedback
                        .as_ref()
                        .filter(|(_, at)| now.duration_since(*at) < Duration::from_secs(2))
                        .map(|(text, _)| text.as_str())
                };
                if let Some(hint) = shelf_hint {
                    // min/max intentionally provide a finite fallback for NaN geometry.
                    #[allow(clippy::manual_clamp)]
                    let rect = Rect::from_center_size(
                        pos2(body.center().x, body.bottom() - 24.),
                        vec2((body.width() - 24.).min(240.).max(1.), 32.),
                    );
                    if body.height() > 100. {
                        ui.painter().rect_filled(rect, 16., palette.pill);
                        ui.painter().text(
                            rect.center(),
                            Align2::CENTER_CENTER,
                            hint,
                            FontId::proportional(12.),
                            palette.text,
                        );
                    }
                    ctx.request_repaint_after(Duration::from_millis(33));
                }
            });
        let painted = Instant::now();
        if let Some(next) = self.theme_leave.take() {
            match self.pages.confirm_theme_leave(ctx, &mut self.config) {
                None => self.theme_leave = Some(next),
                Some(false) => {}
                Some(true) => match next {
                    ThemeLeave::Page(index) => self.select_page(index, ctx),
                    ThemeLeave::Command(command) => self.command(&command, ctx),
                },
            }
        }
        for action in self.pages.take_media_actions() {
            if let Some(media) = &self.media_feed {
                media.control(
                    self.capsule_track
                        .as_ref()
                        .map_or("", |track| track.source.as_str()),
                    action,
                );
            }
        }
        if moving || self.drag.is_some() {
            ctx.request_repaint_after(FRAME);
        }
        self.presentation.update(
            self.hwnd,
            ctx,
            &self.last_outline,
            moving || self.drag.is_some(),
        );
        if std::env::var("NIEOLAND_TRACE_FRAME").is_ok_and(|value| value == "1") {
            let span = |from: Instant, to: Instant| {
                to.saturating_duration_since(from).as_secs_f32() * 1000.0
            };
            let total = now.elapsed().as_secs_f32() * 1000.0;
            if total > 15.0 {
                eprintln!(
                    "nieoland-slow {total:.1} place={:.1} prep={:.1} paint={:.1} present={:.1} w={:.1}",
                    span(marked, placed),
                    span(placed, prepared),
                    span(prepared, painted),
                    span(painted, Instant::now()),
                    self.width.x
                );
            }
        }
    }
}

#[cfg(windows)]
impl Island {
    fn context_menu(&mut self, ctx: &egui::Context) {
        self.command("settings", ctx);
    }

    fn navigation(&mut self, ui: &mut egui::Ui, body: Rect, palette: Palette, dt: f32) {
        let visible: Vec<_> = PAGES
            .iter()
            .enumerate()
            .filter(|(_, def)| {
                def.key == "settings"
                    || !self
                        .config
                        .island
                        .hidden_pages
                        .iter()
                        .any(|page| page == def.key)
            })
            .collect();
        for &(index, def) in &visible {
            let width = if index == self.page {
                let text = ui.painter().layout_no_wrap(
                    def.label.into(),
                    FontId::proportional(13.0),
                    palette.text,
                );
                80.0 + text.size().x
            } else {
                34.0
            };
            let spring = &mut self.nav_widths[index];
            spring.target = width;
            if spring.step(dt, 260.0, 0.56) {
                ui.ctx().request_repaint_after(FRAME);
            }
        }
        let width_for = |index: usize| self.nav_widths[index].x.max(24.0);
        let widths: Vec<_> = visible.iter().map(|(index, _)| width_for(*index)).collect();
        let (mut x, gap) = geometry::navigation_span(body, &widths);
        let mut selected = None;
        for (index, def) in visible {
            let active = index == self.page;
            let width = width_for(index);
            let rect = Rect::from_min_size(pos2(x, body.top() + 12.0), vec2(width, 32.0));
            if trace_enabled() {
                // Screen-space centre of every nav item, so the QA harness clicks
                // the real widget instead of re-deriving the layout by hand.
                eprintln!(
                    "nieoland-nav {} {} {} {} {}",
                    def.key,
                    def.label,
                    (self.last_bounds.min.x + rect.center().x * self.monitor.scale).round() as i32,
                    (self.last_bounds.min.y + rect.center().y * self.monitor.scale).round() as i32,
                    (width * self.monitor.scale).round() as i32
                );
            }
            let response = ui.interact(rect, ui.id().with(def.key), Sense::click());
            let painter = ui.painter();
            let (color, fill) = if width > 40.0 {
                (palette.selected, palette.pill)
            } else if response.hovered() {
                (palette.text, palette.hover)
            } else {
                (palette.secondary, egui::Color32::TRANSPARENT)
            };
            painter.rect_filled(rect, 16.0, fill);
            let openness = ((width - 34.0) / 30.0).clamp(0.0, 1.0);
            let icon_x = rect.center().x + (rect.left() + 17.0 - rect.center().x) * openness;
            painter.text(
                pos2(icon_x, rect.center().y),
                Align2::CENTER_CENTER,
                def.glyph,
                theme::icon_font(15.0),
                color,
            );
            if active && width > 68.0 {
                painter.text(
                    pos2(rect.left() + 31.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    def.label,
                    FontId::new(12.0, theme::heading_family()),
                    color,
                );
            }
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, true, def.label)
            });
            if response.clicked() {
                selected = Some((index, def.key));
            }
            x += width + gap;
        }
        if let Some((index, id)) = selected {
            if id != "settings"
                && self.pages.theme_pending(&self.config)
                && !self.pages.theme_live()
            {
                self.theme_leave = Some(ThemeLeave::Page(index));
            } else {
                self.select_page(index, ui.ctx());
            }
        }
    }

    fn select_page(&mut self, index: usize, ctx: &egui::Context) {
        self.page = index;
        self.apply_native();
        if PAGES[index].key != "settings" {
            self.config.island.default_tab = PAGES[index].key.into();
        }
        self.config.save();
        ctx.request_repaint();
    }
}
