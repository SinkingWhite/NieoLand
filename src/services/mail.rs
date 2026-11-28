//! IMAP / MIME / SMTP mailbox support. Credentials never enter ordinary settings.
mod background;
mod diagnostics;
pub use diagnostics::guarded;
pub(crate) use store::{clear_notifications, notifications};
mod protocol;
mod store;
pub use background::{start_background, Background};
pub use protocol::{login, move_message, read_message, save_attachment, send, set_flag, sync};
use serde::{Deserialize, Serialize};
pub use store::{accounts, delete_draft, drafts, folders, remove_account, save_draft, snapshot};

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Account {
    pub id: String,
    pub address: String,
    pub imap_host: String,
    pub imap_port: u16,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub smtp_starttls: bool,
    pub oauth: bool,
    pub secret: String,
    pub save_sent_copy: bool,
    pub auto_receive: bool,
    pub interval: u64,
}
impl Default for Account {
    fn default() -> Self {
        Self {
            id: String::new(),
            address: String::new(),
            imap_host: String::new(),
            imap_port: 993,
            smtp_host: String::new(),
            smtp_port: 465,
            smtp_starttls: false,
            oauth: false,
            secret: String::new(),
            save_sent_copy: false,
            auto_receive: true,
            interval: 60,
        }
    }
}
impl Account {
    pub fn validate(&self) -> Result<(), String> {
        if self.address.parse::<lettre::Address>().is_err() || self.address.contains(['\r', '\n']) {
            return Err("请输入有效的完整邮箱地址。".into());
        }
        for host in [&self.imap_host, &self.smtp_host] {
            if host.is_empty()
                || host.len() > 253
                || !host
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'.' || c == b'-')
            {
                return Err("请填写邮件服务器域名，不包含协议、端口或路径。".into());
            }
        }
        if self.imap_port == 0
            || self.smtp_port == 0
            || self.secret.is_empty()
            || self.secret.len() > 16384
            || self.secret.contains(['\r', '\n', '\0'])
        {
            return Err("请检查端口和登录凭据。".into());
        }
        Ok(())
    }
    pub fn preset(&mut self, name: &str) {
        let (imap, smtp, port, starttls) = match name {
            "QQ" => ("imap.qq.com", "smtp.qq.com", 465, false),
            "163" => ("imap.163.com", "smtp.163.com", 465, false),
            "126" => ("imap.126.com", "smtp.126.com", 465, false),
            "Gmail" => ("imap.gmail.com", "smtp.gmail.com", 465, false),
            "Outlook" => ("outlook.office365.com", "smtp.office365.com", 587, true),
            "iCloud" => ("imap.mail.me.com", "smtp.mail.me.com", 587, true),
            _ => return,
        };
        self.imap_host = imap.into();
        self.smtp_host = smtp.into();
        self.imap_port = 993;
        self.smtp_port = port;
        self.smtp_starttls = starttls;
        self.oauth = name == "Outlook";
    }
}
#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Folder {
    pub name: String,
    pub label: String,
    pub role: String,
}
#[derive(Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default)]
pub struct Summary {
    pub uid: u32,
    pub validity: u32,
    pub subject: String,
    pub from: String,
    pub date: String,
    pub seen: bool,
    pub starred: bool,
    pub size: u32,
    pub verification_code: Option<String>,
    pub code_checked: bool,
}
#[derive(Clone, Default)]
pub struct Snapshot {
    pub messages: Vec<Summary>,
    pub updated: u64,
    pub error: String,
    pub total: usize,
}
#[derive(Clone, Default)]
pub struct Attachment {
    pub name: String,
    pub size: usize,
}
#[derive(Clone, Default)]
pub struct Message {
    pub summary: Summary,
    pub to: String,
    pub reply_to: String,
    pub message_id: String,
    pub body: String,
    pub attachments: Vec<Attachment>,
    pub raw: Vec<u8>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Draft {
    pub id: String,
    pub to: String,
    pub cc: String,
    pub subject: String,
    pub body: String,
    pub reply_id: String,
    pub attachments: Vec<String>,
}
pub fn epoch() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
pub fn new_id() -> String {
    format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn account_validation_rejects_header_injection_and_non_host_endpoints() {
        let mut a = Account {
            address: "you@example.com".into(),
            secret: "app password".into(),
            ..Default::default()
        };
        a.preset("QQ");
        assert!(a.validate().is_ok());
        a.address = "you@example.com\r\nother@example.com".into();
        assert!(a.validate().is_err());
        a.address = "you@example.com".into();
        a.imap_host = "https://imap.qq.com/path".into();
        assert!(a.validate().is_err());
        a.preset("QQ");
        a.secret = "password\r\nINJECT".into();
        assert!(a.validate().is_err());
    }
}
