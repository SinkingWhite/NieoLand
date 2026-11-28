use super::*;
use super::{diagnostics::phase, store};
use imap::types::Flag;
use imap_proto::NameAttribute;
use lettre::{
    message::{Attachment as OutAttachment, MultiPart, SinglePart},
    transport::smtp::authentication::{Credentials, Mechanism},
    Message as Outgoing, SmtpTransport, Transport,
};
use mail_parser::{MessageParser, MimeHeaders};
use std::{
    fs,
    io::{Read, Write},
    net::{TcpStream, ToSocketAddrs},
    path::{Path, PathBuf},
    time::Duration,
};
const MAX_MESSAGE: usize = 20 * 1024 * 1024;
struct BoundedTls {
    stream: native_tls::TlsStream<TcpStream>,
    remaining: usize,
}
impl Read for BoundedTls {
    fn read(&mut self, data: &mut [u8]) -> std::io::Result<usize> {
        if self.remaining == 0 {
            return Err(std::io::Error::other("mail response limit"));
        }
        let count = data.len().min(self.remaining);
        let size = self.stream.read(&mut data[..count])?;
        self.remaining -= size;
        Ok(size)
    }
}
impl Write for BoundedTls {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.stream.write(b)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.stream.flush()
    }
}
type Session = imap::Session<BoundedTls>;
struct OAuth<'a>(&'a Account);
impl imap::Authenticator for OAuth<'_> {
    type Response = String;
    fn process(&self, challenge: &[u8]) -> String {
        if challenge.is_empty() {
            format!(
                "user={}\x01auth=Bearer {}\x01\x01",
                self.0.address, self.0.secret
            )
        } else {
            String::new()
        }
    }
}
fn connect(account: &Account) -> Result<Session, String> {
    account.validate()?;
    phase("解析 IMAP 服务器");
    let addrs = (account.imap_host.as_str(), account.imap_port)
        .to_socket_addrs()
        .map_err(|_| "无法解析 IMAP 服务器。")?;
    phase("连接 IMAP 服务器");
    let stream = addrs
        .take(4)
        .find_map(|addr| TcpStream::connect_timeout(&addr, Duration::from_secs(10)).ok())
        .ok_or("无法连接 IMAP 服务器，请检查网络和端口。")?;
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .map_err(|_| "无法设置邮件连接超时。")?;
    stream
        .set_write_timeout(Some(Duration::from_secs(20)))
        .map_err(|_| "无法设置邮件连接超时。")?;
    phase("IMAP TLS 握手");
    let tls = native_tls::TlsConnector::new()
        .map_err(|_| "无法初始化 TLS。")?
        .connect(&account.imap_host, stream)
        .map_err(|_| "IMAP TLS 验证失败，请核对服务器域名及证书。")?;
    let mut client = imap::Client::new(BoundedTls {
        stream: tls,
        remaining: 64 * 1024 * 1024,
    });
    phase("读取 IMAP 欢迎响应");
    client
        .read_greeting()
        .map_err(|_| "IMAP 服务器响应无效。")?;
    phase("验证邮箱登录");
    let authenticated = if account.oauth {
        client
            .authenticate("XOAUTH2", &OAuth(account))
            .map_err(|_| String::from("OAuth 登录失败，访问令牌可能已过期，请更新令牌。"))
    } else {
        client
            .login(&account.address, &account.secret)
            .map_err(|_| String::from("邮箱登录失败，请先开启 IMAP 并填写应用专用密码／授权码。"))
    };
    let mut session = authenticated?;
    identify(&mut session)?;
    Ok(session)
}
fn identify<T: Read + Write>(session: &mut imap::Session<T>) -> Result<(), String> {
    phase("读取 IMAP 功能列表");
    let supports_id = session
        .capabilities()
        .map_err(|_| "无法读取 IMAP 功能列表，已关闭此连接，请重试。")?
        .has_str("ID");
    if supports_id {
        phase("提交 IMAP 客户端标识");
        session
            .run_command_and_check_ok("ID (\"name\" \"NieoLand\" \"version\" \"0.1\")")
            .map_err(|_| "IMAP 客户端标识交换失败，已关闭此连接，请重试。")?;
    }
    Ok(())
}
fn list(session: &mut Session) -> Result<Vec<Folder>, String> {
    phase("读取邮箱文件夹");
    let names = session
        .list(Some(""), Some("*"))
        .map_err(|_| "无法读取邮箱文件夹。")?;
    let mut folders: Vec<_> = names
        .iter()
        .filter(|n| !n.attributes().contains(&NameAttribute::NoSelect))
        .map(|n| Folder {
            name: n.name().into(),
            label: folder_label(n.name()),
            role: n
                .attributes()
                .iter()
                .find_map(|attribute| match attribute {
                    NameAttribute::Trash => Some("trash"),
                    NameAttribute::Sent => Some("sent"),
                    NameAttribute::Drafts => Some("drafts"),
                    NameAttribute::Archive => Some("archive"),
                    NameAttribute::Junk => Some("junk"),
                    _ => None,
                })
                .unwrap_or_default()
                .into(),
        })
        .collect();
    folders.sort_by_key(|f| (!f.name.eq_ignore_ascii_case("INBOX"), f.label.clone()));
    Ok(folders)
}
pub fn login(mut account: Account) -> Result<Account, String> {
    if account.id.is_empty() {
        account.id = new_id();
    }
    let mut session = connect(&account)?;
    let folders = list(&mut session)?;
    phase("验证收件箱读取权限");
    session
        .examine("INBOX")
        .map_err(|_| "登录成功但无法读取收件箱，请检查 IMAP 权限。")?;
    phase("关闭 IMAP 会话");
    let _ = session.logout();
    phase("加密保存邮箱凭据");
    store::save_account(&account)?;
    store::put_folders(&account.id, &folders)?;
    Ok(account)
}
pub fn sync(account: &Account, folder: &str, limit: usize) -> Result<(), String> {
    let result = (|| {
        let mut session = connect(account)?;
        let folders = list(&mut session)?;
        let (mut rows, total, validity) = collect_messages(&mut session, folder, limit)?;
        enrich_codes(&mut session, account, folder, &mut rows);
        phase("关闭 IMAP 会话");
        let _ = session.logout();
        // Account removal or credential replacement must not resurrect a stale worker result.
        if !store::accounts()?.iter().any(|a| a == account) {
            return Ok(());
        }
        store::put_folders(&account.id, &folders)?;
        store::put_snapshot(&account.id, folder, &rows, total, validity)
    })();
    if let Err(message) = &result {
        if store::accounts().is_ok_and(|rows| rows.iter().any(|a| a == account)) {
            store::sync_error(&account.id, folder, message);
        }
    }
    result
}
fn collect_messages<T: Read + Write>(
    session: &mut imap::Session<T>,
    folder: &str,
    limit: usize,
) -> Result<(Vec<Summary>, usize, u32), String> {
    phase("打开邮件文件夹");
    let mailbox = session
        .examine(folder)
        .map_err(|_| "无法打开该邮件文件夹。")?;
    let validity = mailbox
        .uid_validity
        .ok_or("服务器未返回 UIDVALIDITY，无法安全识别邮件。")?;
    phase("查询邮件 UID");
    let mut uids: Vec<_> = session
        .uid_search("NOT DELETED")
        .map_err(|_| "无法查询邮件列表。")?
        .into_iter()
        .collect();
    uids.sort_unstable_by(|a, b| b.cmp(a));
    let total = uids.len();
    uids.truncate(limit.clamp(1, 1000));
    let mut rows = Vec::new();
    for chunk in uids.chunks(50) {
        let ids = chunk
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(",");
        phase("读取邮件头");
        let fetched = session
            .uid_fetch(ids, "(UID FLAGS RFC822.SIZE BODY.PEEK[HEADER])")
            .map_err(|_| "邮件列表读取失败，请重试。")?;
        for item in fetched.iter() {
            if let (Some(uid), Some(header)) = (item.uid, item.header()) {
                let mut row = parse_summary(header)?;
                row.uid = uid;
                row.validity = validity;
                row.size = item.size.unwrap_or(0);
                row.seen = item.flags().contains(&Flag::Seen);
                row.starred = item.flags().contains(&Flag::Flagged);
                rows.push(row);
            }
        }
    }
    rows.sort_by_key(|r| std::cmp::Reverse(r.uid));
    Ok((rows, total, validity))
}
fn enrich_codes(session: &mut Session, account: &Account, folder: &str, rows: &mut [Summary]) {
    let old = store::snapshot(&account.id, folder).unwrap_or_default();
    let mut fetch = Vec::new();
    for row in rows.iter_mut() {
        if let Some(previous) = old
            .messages
            .iter()
            .find(|m| m.uid == row.uid && m.validity == row.validity && m.code_checked)
        {
            row.verification_code = previous.verification_code.clone();
            row.code_checked = true;
            continue;
        }
        if let Ok(Some(raw)) = store::body(&account.id, folder, row) {
            if let Ok(message) = parse_message(raw, row.clone()) {
                row.verification_code = message.summary.verification_code;
                row.code_checked = true;
            }
        }
        if !row.code_checked
            && (!row.seen || crate::verification_code::has_context(&row.subject))
            && fetch.len() < 10
        {
            fetch.push(row.uid);
        }
    }
    if fetch.is_empty() {
        return;
    }
    phase("识别新邮件验证码");
    let ids = fetch
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",");
    if let Ok(parts) = session.uid_fetch(ids, "(UID BODY.PEEK[]<0.131072>)") {
        for part in parts.iter() {
            if let (Some(uid), Some(raw)) = (part.uid, part.body()) {
                if let Some(row) = rows.iter_mut().find(|m| m.uid == uid) {
                    if let Ok(message) = parse_message(raw.to_vec(), row.clone()) {
                        row.verification_code = message.summary.verification_code;
                        row.code_checked = true;
                    }
                }
            }
        }
    }
}
fn parse_summary(raw: &[u8]) -> Result<Summary, String> {
    let mail = MessageParser::default()
        .parse(raw)
        .ok_or("邮件头格式无法解析。")?;
    Ok(Summary {
        verification_code: crate::verification_code::extract(
            mail.subject().unwrap_or_default(),
            "",
        ),
        subject: mail.subject().unwrap_or("（无主题）").into(),
        from: address_text(mail.from()),
        date: mail.date().map(|d| d.to_rfc3339()).unwrap_or_default(),
        ..Default::default()
    })
}
fn address_text(address: Option<&mail_parser::Address<'_>>) -> String {
    address
        .map(|a| {
            a.iter()
                .map(|a| match (a.name(), a.address()) {
                    (Some(n), Some(v)) => format!("{n} <{v}>"),
                    (_, Some(v)) => v.into(),
                    (Some(n), _) => n.into(),
                    _ => String::new(),
                })
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default()
}
fn parse_message(raw: Vec<u8>, mut summary: Summary) -> Result<Message, String> {
    let mail = MessageParser::default()
        .parse(&raw)
        .ok_or("邮件正文格式无法解析。")?;
    let mut body = mail
        .body_text(0)
        .map(|s| s.into_owned())
        .unwrap_or_else(|| "此邮件没有可显示的文本正文。".into());
    summary.verification_code =
        crate::verification_code::extract(&summary.subject, &body).or(summary.verification_code);
    summary.code_checked = true;
    if body.chars().count() > 200_000 {
        body =
            body.chars().take(200_000).collect::<String>() + "\n\n（正文较长，已显示前 20 万字。）";
    }
    let message = Message {
        summary,
        to: address_text(mail.to()),
        reply_to: address_text(mail.reply_to().or(mail.from())),
        message_id: mail.message_id().unwrap_or_default().into(),
        body,
        attachments: mail
            .attachments()
            .map(|a| Attachment {
                name: a.attachment_name().unwrap_or("attachment.bin").into(),
                size: a.contents().len(),
            })
            .collect(),
        raw: Vec::new(),
    };
    Ok(Message { raw, ..message })
}
fn selected<T: Read + Write>(
    session: &mut imap::Session<T>,
    folder: &str,
    summary: &Summary,
) -> Result<(), String> {
    phase("选择邮件文件夹");
    let mailbox = session
        .select(folder)
        .map_err(|_| "无法打开该邮件文件夹。")?;
    if mailbox.uid_validity != Some(summary.validity) {
        return Err("邮件文件夹已重建，请刷新列表后重试。".into());
    }
    Ok(())
}
pub fn read_message(account: &Account, folder: &str, summary: &Summary) -> Result<Message, String> {
    if let Some(raw) = store::body(&account.id, folder, summary)? {
        let message = parse_message(raw, summary.clone())?;
        store::patch_code(&account.id, folder, &message.summary)?;
        return Ok(message);
    }
    let mut session = connect(account)?;
    selected(&mut session, folder, summary)?;
    let info = session
        .uid_fetch(summary.uid.to_string(), "(UID RFC822.SIZE)")
        .map_err(|_| "无法获取邮件大小。")?;
    let size = info
        .iter()
        .next()
        .and_then(|f| f.size)
        .ok_or("邮件已移走或删除，请刷新。")? as usize;
    if size > MAX_MESSAGE {
        return Err("这封邮件超过 20 MiB，请使用原邮箱查看。".into());
    }
    phase("读取邮件正文");
    let fetched = session
        .uid_fetch(
            summary.uid.to_string(),
            format!("(UID BODY.PEEK[]<0.{}>)", MAX_MESSAGE + 1),
        )
        .map_err(|_| "邮件正文读取失败，请重试。")?;
    let raw = fetched
        .iter()
        .next()
        .and_then(|m| m.body())
        .ok_or("邮件正文为空或已被移走。")?
        .to_vec();
    if raw.len() > MAX_MESSAGE {
        return Err("邮件超过读取大小限制。".into());
    }
    phase("关闭 IMAP 会话");
    let _ = session.logout();
    store::put_body(&account.id, folder, summary, &raw)?;
    let message = parse_message(raw, summary.clone())?;
    store::patch_code(&account.id, folder, &message.summary)?;
    Ok(message)
}
pub fn set_flag(
    account: &Account,
    folder: &str,
    summary: &Summary,
    star: bool,
    value: bool,
) -> Result<(), String> {
    let mut session = connect(account)?;
    selected(&mut session, folder, summary)?;
    let flag = if star { "\\Flagged" } else { "\\Seen" };
    let query = format!("{}FLAGS.SILENT ({flag})", if value { "+" } else { "-" });
    session
        .uid_store(summary.uid.to_string(), query)
        .map_err(|_| "邮件标记更新失败。")?;
    phase("关闭 IMAP 会话");
    let _ = session.logout();
    store::patch_flag(&account.id, folder, summary, star, value)
}
pub fn move_message(
    account: &Account,
    folder: &str,
    summary: &Summary,
    target: &str,
) -> Result<(), String> {
    if target == folder {
        return Err("目标文件夹与当前文件夹相同。".into());
    }
    let mut session = connect(account)?;
    selected(&mut session, folder, summary)?;
    // MOVE affects only the selected UID. Never issue a global EXPUNGE.
    session
        .uid_mv(summary.uid.to_string(), target)
        .map_err(|_| "移动失败，服务器可能不支持 IMAP MOVE；原邮件不会由本应用永久删除。")?;
    phase("关闭 IMAP 会话");
    let _ = session.logout();
    Ok(())
}
fn build(account: &Account, draft: &Draft) -> Result<Outgoing, String> {
    if draft.subject.contains(['\r', '\n']) {
        return Err("邮件主题不能包含换行。".into());
    }
    let mut builder = Outgoing::builder()
        .from(account.address.parse().map_err(|_| "发件邮箱地址无效。")?)
        .subject(&draft.subject);
    let to = draft
        .to
        .parse::<lettre::message::Mailboxes>()
        .map_err(|_| "收件人格式有误，多个地址请用逗号分隔。")?;
    if to.iter().next().is_none() {
        return Err("请填写收件人。".into());
    }
    for address in to {
        builder = builder.to(address);
    }
    if !draft.cc.trim().is_empty() {
        for address in draft
            .cc
            .parse::<lettre::message::Mailboxes>()
            .map_err(|_| "抄送地址格式有误。")?
        {
            builder = builder.cc(address);
        }
    }
    if !draft.reply_id.is_empty() {
        builder = builder.in_reply_to(format!("<{}>", draft.reply_id.trim_matches(['<', '>'])));
    }
    if draft.body.len() > MAX_MESSAGE {
        return Err("邮件正文不能超过 20 MiB。".into());
    }
    let mut multipart = MultiPart::mixed().singlepart(SinglePart::plain(draft.body.clone()));
    let mut total = draft.body.len();
    for path in &draft.attachments {
        let path = Path::new(path);
        let size = fs::metadata(path)
            .map_err(|_| "附件不存在或无法读取。")?
            .len();
        if size > MAX_MESSAGE as u64 {
            return Err("单个附件不能超过 20 MiB。".into());
        }
        let mut data = Vec::new();
        fs::File::open(path)
            .map_err(|_| "附件读取失败。")?
            .take((MAX_MESSAGE - total + 1) as u64)
            .read_to_end(&mut data)
            .map_err(|_| "附件读取失败。")?;
        total = total.saturating_add(data.len());
        if total > MAX_MESSAGE {
            return Err("正文和附件总计不能超过 20 MiB。".into());
        }
        let name = path
            .file_name()
            .ok_or("附件文件名无效。")?
            .to_string_lossy()
            .into_owned();
        multipart = multipart.singlepart(
            OutAttachment::new(name).body(data, "application/octet-stream".parse().unwrap()),
        );
    }
    builder
        .multipart(multipart)
        .map_err(|_| "邮件格式无法构建。".into())
}
pub fn send(account: &Account, draft: &Draft) -> Result<String, String> {
    account.validate()?;
    phase("构建邮件 MIME");
    let message = build(account, draft)?;
    let builder = if account.smtp_starttls {
        SmtpTransport::starttls_relay(&account.smtp_host)
    } else {
        SmtpTransport::relay(&account.smtp_host)
    }
    .map_err(|_| "SMTP TLS 配置无效。")?;
    let mut builder = builder
        .port(account.smtp_port)
        .timeout(Some(Duration::from_secs(30)))
        .credentials(Credentials::new(
            account.address.clone(),
            account.secret.clone(),
        ));
    if account.oauth {
        builder = builder.authentication(vec![Mechanism::Xoauth2]);
    }
    phase("提交 SMTP 发送");
    builder.build().send(&message).map_err(|_| {
        "发送未确认成功，请先检查已发送文件夹，避免重复发送；同时核对 SMTP 设置和凭据。"
    })?;
    // SMTP success is final even if saving a copy fails: never encourage a duplicate send.
    let copy = super::guarded("保存已发送副本", || -> Result<(), String> {
        if !account.save_sent_copy {
            return Ok(());
        }
        let mut session = connect(account)?;
        let folders = list(&mut session)?;
        let sent = folders
            .iter()
            .find(|f| {
                let n = f.label.to_lowercase();
                f.role == "sent" || n.contains("sent") || n.contains("已发送") || n.contains("已发")
            })
            .ok_or("未发现已发送文件夹。")?;
        let raw = message.formatted();
        session
            .append(&sent.name, &raw)
            .flag(Flag::Seen)
            .finish()
            .map_err(|_| "无法保存已发送副本。")?;
        phase("关闭 IMAP 会话");
        let _ = session.logout();
        Ok(())
    });
    let _ = store::delete_draft(&account.id, &draft.id);
    Ok(if copy.is_ok() {
        "邮件已发送。".into()
    } else {
        "邮件已发送，但未能保存已发送副本；请勿重复发送。".into()
    })
}
pub fn save_attachment(message: &Message, index: usize) -> Result<PathBuf, String> {
    let mail = MessageParser::default()
        .parse(&message.raw)
        .ok_or("邮件附件解析失败。")?;
    let part = mail.attachments().nth(index).ok_or("附件不存在。")?;
    let name = safe_filename(part.attachment_name().unwrap_or("attachment.bin"));
    let root = crate::settings::data_dir().join("mail-attachments");
    fs::create_dir_all(&root).map_err(|_| "无法创建附件目录。")?;
    let path = root.join(format!("{}-{name}", new_id()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|_| "附件保存失败。")?;
    file.write_all(part.contents())
        .map_err(|_| "附件写入失败。")?;
    Ok(path)
}
fn safe_filename(name: &str) -> String {
    let name: String = name
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .take(100)
        .collect();
    let name = name.trim_matches([' ', '.']);
    if name.is_empty() {
        "attachment.bin".into()
    } else {
        name.into()
    }
}
fn folder_label(raw: &str) -> String {
    if raw.eq_ignore_ascii_case("INBOX") {
        return "收件箱".into();
    }
    use base64::Engine;
    let mut out = String::new();
    let mut rest = raw;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        rest = &rest[start + 1..];
        let Some(end) = rest.find('-') else {
            out.push('&');
            out.push_str(rest);
            return out;
        };
        if end == 0 {
            out.push('&');
        } else {
            let encoded = rest[..end].replace(',', "/");
            if let Ok(bytes) = base64::engine::general_purpose::STANDARD_NO_PAD.decode(encoded) {
                let units: Vec<_> = bytes
                    .chunks_exact(2)
                    .map(|b| u16::from_be_bytes([b[0], b[1]]))
                    .collect();
                out.push_str(&String::from_utf16_lossy(&units));
            } else {
                out.push('&');
                out.push_str(&rest[..=end]);
            }
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}
#[cfg(test)]
// Fixtures are mutated step by step to exercise state transitions.
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "manual public-server TLS diagnostic; no credentials or login"]
    fn qq_tls_greeting_probe() {
        let worker = std::thread::spawn(|| {
            eprintln!("mail probe: resolve/connect");
            let addresses = ("imap.qq.com", 993).to_socket_addrs().unwrap();
            let stream = addresses
                .take(4)
                .find_map(|a| TcpStream::connect_timeout(&a, Duration::from_secs(10)).ok())
                .expect("TCP connection");
            stream
                .set_read_timeout(Some(Duration::from_secs(15)))
                .unwrap();
            stream
                .set_write_timeout(Some(Duration::from_secs(15)))
                .unwrap();
            eprintln!("mail probe: TLS");
            let stream = native_tls::TlsConnector::new()
                .unwrap()
                .connect("imap.qq.com", stream)
                .expect("TLS connection");
            eprintln!("mail probe: greeting");
            let mut client = imap::Client::new(BoundedTls {
                stream,
                remaining: 1024 * 1024,
            });
            client.read_greeting().expect("IMAP greeting");
            eprintln!("mail probe: greeting parsed, no authentication attempted");
        });
        worker.join().expect("mail worker must not panic");
    }
    struct Fixture {
        input: std::io::Cursor<Vec<u8>>,
        sent: std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
    }
    impl Read for Fixture {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            self.input.read(b)
        }
    }
    impl Write for Fixture {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.sent.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    fn fixture(
        responses: String,
    ) -> (
        imap::Session<Fixture>,
        std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
    ) {
        let sent = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut client = imap::Client::new(Fixture {
            input: std::io::Cursor::new(responses.into_bytes()),
            sent: sent.clone(),
        });
        client.read_greeting().unwrap();
        let session = client
            .login("person@example.com", "test-password")
            .map_err(|_| ())
            .unwrap();
        (session, sent)
    }
    #[test]
    fn imap_collect_uses_uids_peek_and_mailbox_validity_with_newest_first() {
        let header = "From: person@example.com\r\nSubject: =?UTF-8?B?5rWL6K+V?=\r\n\r\n";
        let response=format!("* OK ready\r\na1 OK logged in\r\n* 3 EXISTS\r\n* OK [UIDVALIDITY 77] valid\r\na2 OK [READ-ONLY] examined\r\n* SEARCH 5 11 9\r\na3 OK searched\r\n* 1 FETCH (UID 11 FLAGS (\\Seen \\Flagged) RFC822.SIZE 123 BODY[HEADER] {{{}}}\r\n{})\r\n* 2 FETCH (UID 9 FLAGS () RFC822.SIZE 125 BODY[HEADER] {{{}}}\r\n{})\r\na4 OK fetched\r\n",header.len(),header,header.len(),header);
        let (session, sent) = fixture(response);
        let mut session = session;
        let (rows, total, validity) = collect_messages(&mut session, "INBOX", 2).unwrap();
        assert_eq!(validity, 77);
        assert_eq!(total, 3);
        assert_eq!(rows.iter().map(|r| r.uid).collect::<Vec<_>>(), vec![11, 9]);
        assert_eq!(rows[0].validity, 77);
        assert_eq!(rows[0].subject, "测试");
        assert!(rows[0].seen && rows[0].starred);
        assert!(!rows[1].seen);
        let wire = String::from_utf8(sent.lock().unwrap().clone()).unwrap();
        assert!(wire.contains("UID FETCH 11,9 (UID FLAGS RFC822.SIZE BODY.PEEK[HEADER])"));
        assert!(!wire.contains("EXPUNGE"));
    }
    #[test]
    fn unexpected_untagged_mailbox_status_does_not_disconnect_mail_task() {
        let(mut session,_sent)=fixture("* OK ready\r\na1 OK logged in\r\n* NO [ALERT] mailbox temporarily unavailable\r\na2 OK examined\r\n".into());
        let result = super::super::guarded("登录邮箱", || {
            collect_messages(&mut session, "INBOX", 100).map(|_| ())
        });
        let error = result.unwrap_err();
        assert!(error.contains("打开邮件文件夹"));
        assert!(error.contains("parse.rs"));
        assert!(!error.contains("mailbox temporarily"));
    }
    #[test]
    fn id_rejection_stops_initialization_and_non_id_servers_skip_exchange() {
        let(mut session,sent)=fixture("* OK ready\r\na1 OK logged in\r\n* CAPABILITY IMAP4rev1 ID\r\na2 OK capability\r\na3 NO ID disabled\r\n".into());
        assert!(identify(&mut session).is_err());
        let wire = String::from_utf8(sent.lock().unwrap().clone()).unwrap();
        assert!(!wire.contains("LIST"));
        let (mut session, sent) = fixture(
            "* OK ready\r\na1 OK logged in\r\n* CAPABILITY IMAP4rev1\r\na2 OK capability\r\n"
                .into(),
        );
        identify(&mut session).unwrap();
        let wire = String::from_utf8(sent.lock().unwrap().clone()).unwrap();
        assert!(!wire.contains(" ID ("));
    }
    #[test]
    fn qq_id_response_is_consumed_before_listing_folders() {
        let(mut session,_sent)=fixture("* OK ready\r\na1 OK logged in\r\n* CAPABILITY IMAP4rev1 ID\r\na2 OK capability\r\n* ID (\"name\" \"QQMail\")\r\na3 OK ID completed\r\n* LIST (\\HasNoChildren) \"/\" \"INBOX\"\r\na4 OK list completed\r\n".into());
        identify(&mut session).unwrap();
        let folders = session.list(Some(""), Some("*")).unwrap();
        assert_eq!(folders.iter().next().unwrap().name(), "INBOX");
    }
    #[test]
    fn rebuilt_folder_rejects_stale_message_before_mutation() {
        let(session,sent)=fixture("* OK ready\r\na1 OK logged in\r\n* 1 EXISTS\r\n* OK [UIDVALIDITY 88] changed\r\na2 OK selected\r\n".into());
        let mut session = session;
        assert!(selected(
            &mut session,
            "INBOX",
            &Summary {
                validity: 77,
                uid: 11,
                ..Default::default()
            }
        )
        .is_err());
        let wire = String::from_utf8(sent.lock().unwrap().clone()).unwrap();
        assert!(!wire.contains("UID STORE"));
        assert!(!wire.contains("MOVE"));
    }
    #[test]
    fn verification_code_is_detected_from_body_when_subject_has_no_digits() {
        let raw="From: sender@example.com\r\nSubject: =?UTF-8?B?6aqM6K+B56CB5rWL6K+V?=\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n你的验证码是 114514\r\nSent from my iPhone".as_bytes().to_vec();
        let summary = parse_summary(&raw).unwrap();
        assert!(summary.verification_code.is_none());
        let message = parse_message(raw, summary).unwrap();
        assert_eq!(message.summary.verification_code.as_deref(), Some("114514"));
        assert!(message.summary.code_checked);
    }
    #[test]
    fn mime_decodes_chinese_html_and_attachment_without_loading_remote_content() {
        let raw=b"From: Sender <sender@example.com>\r\nTo: you@example.com\r\nSubject: =?UTF-8?B?5rWL6K+V?=\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=x\r\n\r\n--x\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p>Hello <b>World</b></p><img src=\"https://example.com/tracker\">\r\n--x\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=\"../sample.txt\"\r\nContent-Transfer-Encoding: base64\r\n\r\naGVsbG8=\r\n--x--\r\n".to_vec();
        let summary = parse_summary(&raw).unwrap();
        assert_eq!(summary.subject, "测试");
        let message = parse_message(raw, summary).unwrap();
        assert!(message.body.contains("Hello"));
        assert!(!message.body.contains("<img"));
        assert_eq!(message.attachments[0].size, 5);
        assert!(!safe_filename(&message.attachments[0].name).contains('/'));
    }
    #[test]
    fn folder_names_decode_modified_utf7() {
        assert_eq!(folder_label("&ZeVnLIqe-"), "日本語");
        assert_eq!(folder_label("A&-B"), "A&B");
        assert_eq!(folder_label("INBOX"), "收件箱");
    }
    #[test]
    fn outgoing_mime_contains_attachment_and_rejects_oversized_or_missing_files() {
        let path = std::env::temp_dir().join(format!("nieoland-mail-{}.txt", new_id()));
        fs::write(&path, b"attachment-data").unwrap();
        let account = Account {
            address: "sender@example.com".into(),
            ..Default::default()
        };
        let mut draft = Draft {
            to: "target@example.com".into(),
            subject: "中文主题".into(),
            body: "正文".into(),
            attachments: vec![path.to_string_lossy().into_owned()],
            ..Default::default()
        };
        let raw = build(&account, &draft).unwrap().formatted();
        let mail = MessageParser::default().parse(&raw).unwrap();
        assert_eq!(mail.subject(), Some("中文主题"));
        assert_eq!(mail.attachment_count(), 1);
        assert_eq!(mail.attachment(0).unwrap().contents(), b"attachment-data");
        fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len((MAX_MESSAGE + 1) as u64)
            .unwrap();
        assert!(build(&account, &draft).is_err());
        fs::remove_file(&path).unwrap();
        assert!(build(&account, &draft).is_err());
        draft.attachments.clear();
        assert!(build(&account, &draft).is_ok());
    }
    #[test]
    fn outgoing_headers_and_attachments_are_validated() {
        let mut a = Account::default();
        a.address = "me@example.com".into();
        let mut d = Draft {
            to: "you@example.com".into(),
            subject: "Subject".into(),
            body: "Test".into(),
            ..Default::default()
        };
        assert!(build(&a, &d).is_ok());
        d.subject = "Test\r\nBcc: victim@example.com".into();
        assert!(build(&a, &d).is_err());
        d.subject = "Test".into();
        d.to = "invalid".into();
        assert!(build(&a, &d).is_err());
    }
}
