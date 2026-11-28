use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf, sync::Mutex};

static WRITE: Mutex<()> = Mutex::new(());

#[derive(Clone, Default, Deserialize, Serialize)]
pub struct Notice {
    pub group: usize,
    pub time: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub received_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mail: Option<MailTarget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification_code: Option<String>,
    #[serde(default)]
    pub code_popup_until: u64,
    #[serde(skip)]
    pub(crate) replace_flash: bool,
}

#[derive(Clone, Default, Deserialize, Serialize)]
pub struct MailTarget {
    pub account: String,
    pub folder: String,
    pub uid: u32,
    pub validity: u32,
}

impl Notice {
    pub fn detected_code(&self) -> Option<String> {
        self.verification_code
            .clone()
            .or_else(|| crate::verification_code::extract(&self.title, &self.body))
    }
    pub fn popup_code(&self, now: u64) -> Option<String> {
        let fresh = if self.mail.is_some() {
            self.code_popup_until > now
        } else {
            self.received_ms > 0 && now.saturating_sub(self.received_ms / 1000) < 300
        };
        fresh.then(|| self.detected_code()).flatten()
    }
}

pub const GROUPS: [(&str, &str, char, [u8; 3]); 3] = [
    ("QQ", "qq.exe", '\u{e8f2}', [18, 183, 245]),
    ("微信", "weixin.exe", '\u{e8bd}', [7, 193, 96]),
    ("邮件", "thunderbird.exe", '\u{e715}', [255, 159, 10]),
];

fn path() -> PathBuf {
    crate::settings::data_dir().join("notices.json")
}

fn read_system() -> Vec<Notice> {
    fs::read(path())
        .ok()
        .and_then(|data| serde_json::from_slice(&data).ok())
        .unwrap_or_default()
}

pub fn read() -> Vec<Notice> {
    let mut rows = read_system();
    #[cfg(windows)]
    rows.extend(crate::services::mail::notifications());
    rows.sort_by_key(|row| std::cmp::Reverse(row.received_ms));
    rows.truncate(30);
    rows
}

pub fn clear() {
    let _guard = WRITE.lock().unwrap_or_else(|poison| poison.into_inner());
    save(&[]);
    #[cfg(windows)]
    crate::services::mail::clear_notifications();
}

pub fn add(group: usize) {
    add_records(vec![Notice {
        group,
        time: crate::services::time_text(),
        ..Default::default()
    }]);
}

pub(crate) fn add_records(records: Vec<Notice>) {
    if records.is_empty() {
        return;
    }
    let _guard = WRITE.lock().unwrap_or_else(|poison| poison.into_inner());
    let mut events = read_system();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    merge_records(&mut events, records, now);
    save(&events);
}

fn merge_records(events: &mut Vec<Notice>, records: Vec<Notice>, now: u64) {
    for mut record in records {
        if record.received_ms == 0 {
            record.received_ms = now;
        }
        if record.replace_flash {
            if let Some(old) = events.iter_mut().find(|old| {
                old.group == record.group && old.title.is_empty() && old.body.is_empty()
            }) {
                old.title = record.title;
                old.body = record.body;
                continue;
            }
        }
        record.replace_flash = false;
        events.insert(0, record);
    }
    events.truncate(30);
}

fn save(events: &[Notice]) {
    if let Ok(data) = serde_json::to_vec(events) {
        let _ = fs::create_dir_all(crate::settings::data_dir());
        let tmp = path().with_extension("tmp");
        if fs::write(&tmp, data).is_ok() {
            let _ = fs::rename(tmp, path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_in_messages_require_context_and_only_recent_notifications_pop() {
        let notice = Notice {
            title: "验证码".into(),
            body: "你的验证码是 001234".into(),
            received_ms: 1000000,
            ..Default::default()
        };
        assert_eq!(notice.detected_code().as_deref(), Some("001234"));
        assert_eq!(notice.popup_code(1001).as_deref(), Some("001234"));
        assert!(notice.popup_code(1400).is_none());
        let historical = Notice {
            mail: Some(MailTarget::default()),
            verification_code: Some("123456".into()),
            ..notice
        };
        assert!(historical.popup_code(1001).is_none());
    }
    #[test]
    fn flash_records_are_replaced_by_toast_content() {
        let placeholder = Notice {
            group: 1,
            ..Default::default()
        };
        let toast = Notice {
            group: 1,
            title: "新消息".into(),
            body: "通知正文".into(),
            replace_flash: true,
            ..Default::default()
        };
        let mut records = Vec::new();
        merge_records(&mut records, vec![placeholder.clone()], 1000);
        merge_records(&mut records, vec![toast], 2000);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].body, "通知正文");
    }

    #[test]
    fn records_from_older_versions_remain_readable() {
        let old: Vec<Notice> = serde_json::from_str(r#"[{"group":1,"time":"12:34"}]"#).unwrap();
        assert_eq!(old.len(), 1);
        assert!(old[0].title.is_empty());
        assert!(old[0].body.is_empty());
        let enriched = Notice {
            title: "title".into(),
            body: "body".into(),
            ..old[0].clone()
        };
        let roundtrip: Notice =
            serde_json::from_str(&serde_json::to_string(&enriched).unwrap()).unwrap();
        assert_eq!(roundtrip.body, "body");
    }
}
