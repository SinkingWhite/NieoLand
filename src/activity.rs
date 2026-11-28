//! Compact-capsule activity feed for the eframe entry.
//!
//! The Win32 resident capsule already pops short "activity" cards (volume,
//! mute, new QQ/WeChat/mail message, stock alert). This module is the data
//! source for the eframe/WGPU fallback: one background thread polls the
//! sources the capsule owns and publishes `Activity` records that the capsule
//! draws in its collapsed state.
//!
//! Behaviour that the UI relies on:
//! * the first sample of every source only seeds a baseline, so starting the
//!   watcher never fires a burst of stale activities;
//! * at most one activity is published per [`MIN_GAP`];
//! * the thread stops at the first failed `Sender::send`, i.e. once the
//!   receiver in [`Watcher`] is dropped.
//!
//! Stock alerts are deliberately silent: `services::stock_alerts::StockAlerts`
//! exposes only `update(&StockSettings, &[Quote])`, which fetches quotes *and*
//! consumes the persisted per-day trigger levels. A second consumer here would
//! race the resident, and whoever loses the race swallows the alert, so a
//! false/silent alert is avoided by not touching that state at all.

use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use crate::notices::{self, Notice, GROUPS};
use crate::services;

/// Volume/mute poll period.
pub const VOLUME_INTERVAL: Duration = Duration::from_millis(1100);
/// Notice-file poll period.
pub const NOTICES_INTERVAL: Duration = Duration::from_millis(2000);
/// Minimum spacing between two published activities.
pub const MIN_GAP: Duration = Duration::from_millis(200);
/// Smallest volume delta that counts as a visible change.
pub const VOLUME_STEP: f32 = 0.02;

/// Segoe MDL2 speaker glyph.
const VOLUME_GLYPH: char = '\u{e767}';
/// Segoe MDL2 muted-speaker glyph.
const MUTED_GLYPH: char = '\u{e74f}';
/// Segoe MDL2 chat glyph, used when a notice group has no mapped glyph.
const MESSAGE_GLYPH: char = '\u{e8bd}';

/// Which source produced an activity. `Brightness` and `Stock` exist so the
/// drawer can match exhaustively; this watcher does not publish them yet.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Volume,
    Brightness,
    Message,
    Code,
    Stock,
}

/// One short capsule card.
#[derive(Clone, Debug)]
pub struct Activity {
    pub kind: Kind,
    /// Segoe MDL2 codepoint to draw.
    pub glyph: char,
    pub title: String,
    pub sub: String,
    /// 0..1 for the volume bars, `None` otherwise.
    pub progress: Option<f32>,
    /// Icon disc colour, `None` = theme colour.
    pub color: Option<(u8, u8, u8)>,
    pub muted: bool,
}

impl Activity {
    pub fn display_duration(&self) -> Duration {
        Duration::from_millis(if matches!(self.kind, Kind::Code) {
            8000
        } else {
            2400
        })
    }
}

/// Volume/mute card.
fn volume_activity(value: f32, muted: bool) -> Activity {
    Activity {
        kind: Kind::Volume,
        glyph: if muted { MUTED_GLYPH } else { VOLUME_GLYPH },
        title: if muted {
            "已静音".into()
        } else {
            "音量".into()
        },
        sub: if muted {
            "静音中".into()
        } else {
            format!("{:.0}%", value * 100.0)
        },
        progress: Some(value),
        color: None,
        muted,
    }
}

/// Message card for the newest notice. The compact message preference chooses
/// between the notice body and a generic arrival label.
pub(crate) fn notice_activity(
    notice: &Notice,
    total: usize,
    show_body: bool,
    show_codes: bool,
) -> Activity {
    let mapped = GROUPS.get(notice.group).copied();
    let (title, glyph, color) = match mapped {
        Some((name, _, glyph, color)) => (
            name.to_string(),
            glyph,
            Some((color[0], color[1], color[2])),
        ),
        None => ("通知".to_string(), MESSAGE_GLYPH, None),
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    if let Some(code) = notice.popup_code(now).filter(|_| show_codes) {
        return Activity {
            kind: Kind::Code,
            glyph,
            title: code,
            sub: "验证码 · 点击复制".into(),
            progress: None,
            color,
            muted: false,
        };
    }
    let hidden_code = notice.detected_code().is_some();
    Activity {
        kind: Kind::Message,
        glyph,
        title,
        sub: if hidden_code {
            "收到验证码消息".into()
        } else if show_body {
            let body = notice.body.trim();
            if body.is_empty() {
                "有消息".to_string()
            } else {
                body.chars().take(28).collect()
            }
        } else if total > 1 {
            format!("{} · 共 {} 条", notice.time, total)
        } else {
            "有消息".into()
        },
        progress: None,
        color,
        muted: false,
    }
}

/// Pure change-detection state machine: feed it samples, get activities.
///
/// Every `observe_*` call records the sample even when it returns `None`, so a
/// change that the rate limiter suppressed still becomes the new baseline.
#[derive(Default)]
struct Detector {
    volume: Option<(f32, bool)>,
    /// `(count, group, time, body)` of the newest notice; `None` = no baseline.
    notices: Option<(usize, usize, String, String, u64, Option<String>)>,
    notices_seeded: bool,
}

impl Detector {
    fn new() -> Self {
        Self::default()
    }

    fn volume(&mut self, value: f32, muted: bool) -> Option<Activity> {
        let value = if value.is_finite() {
            value.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let previous = self.volume.replace((value, muted))?;
        let (previous_value, previous_muted) = previous;
        if previous_muted != muted || (previous_value - value).abs() >= VOLUME_STEP {
            Some(volume_activity(value, muted))
        } else {
            None
        }
    }

    fn notices(
        &mut self,
        events: &[Notice],
        show_body: bool,
        show_codes: bool,
    ) -> Option<Activity> {
        let key = events.first().map(|notice| {
            (
                events.len(),
                notice.group,
                notice.time.clone(),
                format!("{}\n{}", notice.title, notice.body),
                notice.received_ms,
                notice.detected_code(),
            )
        });
        let seeded = std::mem::replace(&mut self.notices_seeded, true);
        let previous = std::mem::replace(&mut self.notices, key.clone());
        let key = key?;
        if previous.is_none() {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            if seeded && show_codes && events[0].popup_code(now).is_some() {
                return Some(notice_activity(&events[0], key.0, show_body, show_codes));
            }
            return None;
        }
        if previous == Some(key.clone()) {
            // First sighting seeds the baseline; an unchanged head is quiet.
            return None;
        }
        Some(notice_activity(&events[0], key.0, show_body, show_codes))
    }
}

/// 200 ms publish gate.
#[derive(Default)]
struct Gate {
    last: Option<Instant>,
}

impl Gate {
    fn allow(&mut self, now: Instant) -> bool {
        if self
            .last
            .is_some_and(|last| now.saturating_duration_since(last) < MIN_GAP)
        {
            return false;
        }
        self.last = Some(now);
        true
    }
}

/// Handle to the polling thread. Drop it to stop the thread: the next
/// publication finds the receiver gone and returns.
pub struct Watcher {
    pub events: Receiver<Activity>,
    flashes: Sender<usize>,
}

impl Watcher {
    pub fn flash(&self, group: usize) {
        let _ = self.flashes.send(group);
    }
    /// Spawns one background thread. `wake` is called after each event so the UI
    /// can repaint.
    pub fn start(wake: impl Fn() + Send + 'static, capture: bool) -> Self {
        let (sender, events) = mpsc::channel();
        let (flashes, flash_rx) = mpsc::channel();
        // A failed spawn drops the closure, which closes the channel; the
        // receiver then simply never yields, no panic.
        let _ = thread::Builder::new()
            .name("wisland-activity".into())
            .spawn(move || run(sender, wake, flash_rx, capture));
        Self { events, flashes }
    }
}

fn run(sender: Sender<Activity>, wake: impl Fn(), flashes: Receiver<usize>, capture: bool) {
    let mut collector = crate::notification_feed::Capture::default();
    let mut next_toasts = Instant::now();
    let mut detector = Detector::new();
    let mut gate = Gate::default();
    let mut next_volume = Instant::now();
    let mut next_notices = Instant::now();
    loop {
        let now = Instant::now();
        if capture {
            while let Ok(group) = flashes.try_recv() {
                collector.flash(group, now);
            }
            let mut records = Vec::new();
            if now >= next_toasts {
                if let Some(snapshot) = services::notification_snapshot() {
                    records.extend(collector.toasts(snapshot, now));
                }
                next_toasts = now + Duration::from_secs(1);
            }
            records.extend(collector.flush(now));
            if !records.is_empty() {
                notices::add_records(records);
                wake();
            }
        }
        if now >= next_volume {
            let (value, muted) = services::audio();
            if publish(&sender, &wake, &mut gate, detector.volume(value, muted)) {
                return;
            }
            next_volume = now + VOLUME_INTERVAL;
        }
        if now >= next_notices {
            let events = notices::read();
            let settings = crate::settings::Settings::load();
            let show_body = settings.island.compact_message_mode == "body";
            if publish(
                &sender,
                &wake,
                &mut gate,
                detector.notices(
                    &events,
                    show_body,
                    settings.island.compact_verification_codes,
                ),
            ) {
                return;
            }
            next_notices = now + NOTICES_INTERVAL;
        }
        let next = next_volume.min(next_notices);
        let sleep = next
            .saturating_duration_since(Instant::now())
            .clamp(Duration::from_millis(10), Duration::from_millis(250));
        thread::sleep(sleep);
    }
}

/// Publishes one activity unless the gate is closed. Returns `true` when the
/// receiver is gone, i.e. the thread should exit.
fn publish(
    sender: &Sender<Activity>,
    wake: &impl Fn(),
    gate: &mut Gate,
    activity: Option<Activity>,
) -> bool {
    let Some(activity) = activity else {
        return false;
    };
    if !gate.allow(Instant::now()) {
        return false;
    }
    match sender.send(activity) {
        Ok(()) => {
            wake();
            false
        }
        Err(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice(group: usize, time: &str) -> Notice {
        Notice {
            group,
            time: time.into(),
            ..Default::default()
        }
    }

    #[test]
    fn first_volume_sample_only_seeds_the_baseline() {
        let mut detector = Detector::new();
        assert!(detector.volume(0.42, false).is_none());
        assert!(detector.volume(0.42, false).is_none());
        assert!(detector.volume(0.0, false).is_some());
    }

    #[test]
    fn volume_ignores_sub_threshold_jitter() {
        let mut detector = Detector::new();
        detector.volume(0.40, false);
        assert!(detector.volume(0.41, false).is_none());
        assert!(detector.volume(0.40, false).is_none());
        let activity = detector.volume(0.43, false).expect("0.03 step");
        assert_eq!(activity.kind, Kind::Volume);
        assert_eq!(activity.glyph, '\u{e767}');
        assert_eq!(activity.title, "音量");
        assert!(!activity.muted);
        assert_eq!(activity.color, None);
        assert_eq!(activity.sub, "43%");
        let progress = activity.progress.expect("progress bar");
        assert!((progress - 0.43).abs() < 1e-6);
        // The published sample is the next baseline.
        assert!(detector.volume(0.43, false).is_none());
        assert!(detector.volume(0.45, false).is_none());
        assert!(detector.volume(0.47, false).is_some());
    }

    #[test]
    fn mute_toggle_emits_without_a_level_change() {
        let mut detector = Detector::new();
        detector.volume(0.5, false);
        let muted = detector.volume(0.5, true).expect("mute toggle");
        assert_eq!(muted.glyph, '\u{e74f}');
        assert_eq!(muted.title, "已静音");
        assert!(muted.muted);
        assert_eq!(muted.progress, Some(0.5));
        let unmuted = detector.volume(0.5, false).expect("unmute toggle");
        assert_eq!(unmuted.glyph, '\u{e767}');
        assert_eq!(unmuted.title, "音量");
        assert!(!unmuted.muted);
    }

    #[test]
    fn volume_values_are_clamped_and_nan_is_quiet() {
        let mut detector = Detector::new();
        detector.volume(0.9, false);
        let over = detector.volume(1.4, false).expect("clamped step");
        assert_eq!(over.progress, Some(1.0));
        assert_eq!(over.sub, "100%");
        // NaN clamps to 0.0, which is a visible drop, not a panic.
        let nan = detector.volume(f32::NAN, false).expect("nan sample");
        assert_eq!(nan.progress, Some(0.0));
    }

    #[test]
    fn notices_emit_once_per_new_head_and_reseed_after_clear() {
        let mut detector = Detector::new();
        let first = [notice(1, "09:00")];
        assert!(detector.notices(&first, false, false).is_none());
        assert!(detector.notices(&first, false, false).is_none());
        let second = [notice(0, "09:01"), notice(1, "09:00")];
        let activity = detector.notices(&second, false, false).expect("new head");
        assert_eq!(activity.kind, Kind::Message);
        assert_eq!(activity.title, "QQ");
        assert_eq!(activity.glyph, '\u{e8f2}');
        assert_eq!(activity.color, Some((18, 183, 245)));
        assert!(activity.sub.starts_with("09:01"));
        assert_eq!(activity.progress, None);
        assert!(!activity.muted);
        assert!(detector.notices(&second, false, false).is_none());
        // Clearing is a new baseline, not an activity.
        assert!(detector.notices(&[], false, false).is_none());
        assert!(detector
            .notices(&[notice(2, "09:05")], false, false)
            .is_none());
        let third = [notice(2, "09:06")];
        let later = detector
            .notices(&third, false, false)
            .expect("reseeded then new");
        assert_eq!(later.title, "邮件");
        assert_eq!(later.glyph, '\u{e715}');
        assert_eq!(later.color, Some((255, 159, 10)));
    }

    #[test]
    fn notice_count_is_reflected_in_the_excerpt() {
        let mut detector = Detector::new();
        detector.notices(&[notice(1, "10:00")], false, false);
        let activity = detector
            .notices(&[notice(1, "10:05"), notice(1, "10:00")], false, false)
            .expect("new head");
        assert_eq!(activity.sub, "10:05 · 共 2 条");
    }

    #[test]
    fn message_activity_can_show_body_or_fall_back_to_generic_notice() {
        let mut with_body = notice(1, "10:00");
        with_body.body = "会议改到三点".into();
        let body_activity = notice_activity(&with_body, 1, true, false);
        assert_eq!(body_activity.sub, "会议改到三点");

        let without_body = notice(1, "10:00");
        let generic_activity = notice_activity(&without_body, 1, true, false);
        assert_eq!(generic_activity.sub, "有消息");

        let generic_mode = notice_activity(&with_body, 1, false, false);
        assert_eq!(generic_mode.sub, "有消息");
    }

    #[test]
    fn body_upgrade_is_a_new_activity_for_direct_mode() {
        let mut detector = Detector::new();
        let mut placeholder = notice(1, "10:00");
        assert!(detector
            .notices(&[placeholder.clone()], false, false)
            .is_none());
        placeholder.body = "正文到达".into();
        let activity = detector
            .notices(&[placeholder], true, false)
            .expect("body upgrade");
        assert_eq!(activity.sub, "正文到达");
    }

    #[test]
    fn unknown_notice_group_falls_back_to_the_default_glyph() {
        let mut detector = Detector::new();
        detector.notices(&[notice(0, "10:00")], false, false);
        let activity = detector
            .notices(&[notice(7, "10:01")], false, false)
            .expect("new head");
        assert_eq!(activity.title, "通知");
        assert_eq!(activity.glyph, '\u{e8bd}');
        assert_eq!(activity.color, None);
    }

    #[test]
    fn verification_code_popup_obeys_toggle_expiry_and_first_arrival_after_empty() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let mut code = Notice {
            group: 2,
            title: "验证码通知".into(),
            body: "验证码 114514".into(),
            received_ms: now * 1000,
            verification_code: Some("114514".into()),
            code_popup_until: now + 300,
            mail: Some(Default::default()),
            ..Default::default()
        };
        let shown = notice_activity(&code, 1, false, true);
        assert_eq!(shown.kind, Kind::Code);
        assert_eq!(shown.title, "114514");
        assert_eq!(shown.display_duration(), Duration::from_secs(8));
        let hidden = notice_activity(&code, 1, true, false);
        assert_eq!(hidden.kind, Kind::Message);
        assert!(!hidden.sub.contains("114514"));
        assert!(!hidden.title.contains("114514"));
        let mut detector = Detector::new();
        assert!(detector.notices(&[], false, true).is_none());
        assert_eq!(
            detector.notices(&[code.clone()], false, true).unwrap().kind,
            Kind::Code
        );
        assert!(detector.notices(&[code.clone()], false, true).is_none());
        code.code_popup_until = now - 1;
        assert_eq!(notice_activity(&code, 1, true, true).kind, Kind::Message);
    }
    #[test]
    fn gate_stays_closed_for_two_hundred_milliseconds() {
        let mut gate = Gate::default();
        let start = Instant::now();
        assert!(gate.allow(start));
        assert!(!gate.allow(start + Duration::from_millis(199)));
        assert!(gate.allow(start + Duration::from_millis(200)));
        // A rejected attempt must not push the window forward.
        assert!(!gate.allow(start + Duration::from_millis(250)));
        assert!(gate.allow(start + Duration::from_millis(400)));
    }

    #[test]
    fn burst_of_changes_publishes_one_activity_per_window() {
        let start = Instant::now();
        let mut detector = Detector::new();
        let mut gate = Gate::default();
        detector.volume(0.2, false);
        let mut published = 0;
        for (value, muted, offset) in [
            (0.4f32, false, 0u64),
            (0.6, false, 40),
            (0.8, false, 80),
            (0.9, true, 120),
            (0.95, false, 300),
        ] {
            if let Some(_activity) = detector.volume(value, muted) {
                if gate.allow(start + Duration::from_millis(offset)) {
                    published += 1;
                }
            }
        }
        assert_eq!(published, 2);
    }

    #[test]
    fn closed_receiver_stops_publication() {
        let (sender, receiver) = mpsc::channel();
        drop(receiver);
        let mut gate = Gate::default();
        let mut detector = Detector::new();
        detector.volume(0.1, false);
        let activity = detector.volume(0.6, false);
        assert!(publish(&sender, &|| {}, &mut gate, activity));
        // Idle polls report "keep going".
        assert!(!publish(&sender, &|| {}, &mut gate, None));
    }

    #[test]
    fn watcher_thread_survives_and_repaints_on_demand() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let hits = Arc::new(AtomicUsize::new(0));
        let counter = hits.clone();
        let watcher = Watcher::start(
            move || {
                counter.fetch_add(1, Ordering::Relaxed);
            },
            false,
        );
        // Nothing must arrive from the baseline polls; the poll period makes
        // this a cheap liveness check rather than an exact timing test.
        thread::sleep(Duration::from_millis(1300));
        let seeded: Vec<_> = watcher.events.try_iter().collect();
        assert!(seeded.len() <= 1, "startup burst: {}", seeded.len());
        assert!(hits.load(Ordering::Relaxed) >= seeded.len());
        drop(watcher);
    }
}
