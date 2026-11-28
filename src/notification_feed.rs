//! Merge system toasts with taskbar flashes without recording the same arrival twice.
use crate::{notices, services};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

pub(crate) struct SystemNotice {
    pub id: u32,
    pub group: usize,
    pub title: String,
    pub body: String,
}

#[derive(Default)]
pub(crate) struct Capture {
    seen: Option<HashMap<u32, (usize, String, String)>>,
    pending: [Option<Instant>; 3],
    last_toast: [Option<Instant>; 3],
    last_flash: [Option<Instant>; 3],
}

const FLASH_DELAY: Duration = Duration::from_millis(1500);
const DEDUP: Duration = Duration::from_millis(2500);

impl Capture {
    pub fn flash(&mut self, group: usize, now: Instant) {
        if group >= self.pending.len() {
            return;
        }
        if self.last_toast[group].is_some_and(|at| now.duration_since(at) < DEDUP)
            || self.last_flash[group].is_some_and(|at| now.duration_since(at) < DEDUP)
        {
            return;
        }
        self.pending[group].get_or_insert(now + FLASH_DELAY);
    }

    pub fn toasts(&mut self, snapshot: Vec<SystemNotice>, now: Instant) -> Vec<notices::Notice> {
        let current = snapshot
            .iter()
            .map(|notice| {
                (
                    notice.id,
                    (notice.group, notice.title.clone(), notice.body.clone()),
                )
            })
            .collect();
        let Some(previous) = self.seen.replace(current) else {
            return Vec::new();
        };
        let mut records = Vec::new();
        for notice in snapshot {
            if notice.group >= self.pending.len()
                || previous.get(&notice.id).is_some_and(|old| {
                    old.0 == notice.group && old.1 == notice.title && old.2 == notice.body
                })
            {
                continue;
            }
            self.pending[notice.group] = None;
            self.last_toast[notice.group] = Some(now);
            // A delayed toast enriches a recent flash-only record instead of duplicating it.
            let recent_flash = self.last_flash[notice.group]
                .take()
                .is_some_and(|at| now.duration_since(at) < DEDUP);
            records.push(notices::Notice {
                group: notice.group,
                time: services::time_text(),
                title: notice.title,
                body: notice.body,
                replace_flash: recent_flash,
                ..Default::default()
            });
        }
        records
    }

    pub fn flush(&mut self, now: Instant) -> Vec<notices::Notice> {
        let mut records = Vec::new();
        for group in 0..self.pending.len() {
            if self.pending[group].is_some_and(|due| now >= due) {
                self.pending[group] = None;
                self.last_flash[group] = Some(now);
                records.push(notices::Notice {
                    group,
                    time: services::time_text(),
                    ..Default::default()
                });
            }
        }
        records
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn toast(id: u32) -> SystemNotice {
        SystemNotice {
            id,
            group: 0,
            title: "test".into(),
            body: "body".into(),
        }
    }

    #[test]
    fn startup_seeds_history_then_new_toast_is_recorded_once() {
        let mut c = Capture::default();
        let now = Instant::now();
        assert!(c.toasts(vec![toast(1)], now).is_empty());
        let records = c.toasts(vec![toast(1), toast(2)], now);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].body, "body");
        assert!(c.toasts(vec![toast(1), toast(2)], now).is_empty());
    }

    #[test]
    fn toast_cancels_pending_flash_but_flash_only_still_works() {
        let mut c = Capture::default();
        let now = Instant::now();
        c.toasts(vec![], now);
        c.flash(0, now);
        assert_eq!(
            c.toasts(vec![toast(1)], now + Duration::from_secs(1)).len(),
            1
        );
        assert!(c.flush(now + Duration::from_secs(2)).is_empty());
        c.flash(1, now);
        c.flash(1, now + Duration::from_secs(1));
        let records = c.flush(now + Duration::from_secs(2));
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].group, 1);
        c.flash(1, now + Duration::from_secs(3));
        assert!(c.flush(now + Duration::from_secs(5)).is_empty());
    }

    #[test]
    fn updating_an_existing_toast_id_records_the_new_content() {
        let mut c = Capture::default();
        let now = Instant::now();
        c.toasts(vec![toast(1)], now);
        let mut updated = toast(1);
        updated.body = "second message".into();
        let records = c.toasts(vec![updated], now);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].body, "second message");
    }

    #[test]
    fn late_toast_upgrades_recent_flash() {
        let mut c = Capture::default();
        let now = Instant::now();
        c.toasts(vec![], now);
        c.flash(0, now);
        assert_eq!(c.flush(now + Duration::from_millis(1600)).len(), 1);
        let records = c.toasts(vec![toast(1)], now + Duration::from_secs(2));
        assert_eq!(records.len(), 1);
        assert!(records[0].replace_flash);
    }
}
