use super::*;
use crate::credentials;
use rusqlite::{params, Connection};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
#[cfg(test)]
thread_local! { static TEST_ROOT: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) }; }
fn root() -> PathBuf {
    #[cfg(test)]
    if let Some(path) = TEST_ROOT.with(|slot| slot.borrow().clone()) {
        return path;
    }
    crate::settings::data_dir().join("mail")
}
fn error(_: impl std::fmt::Display) -> String {
    "无法读取或保存本地邮件数据。".into()
}
fn database() -> Result<Connection, String> {
    open(&root().join("mail.sqlite3"))
}
fn open(path: &Path) -> Result<Connection, String> {
    fs::create_dir_all(path.parent().ok_or("邮件目录无效。")?).map_err(error)?;
    let db = Connection::open(path).map_err(error)?;
    db.busy_timeout(std::time::Duration::from_secs(5))
        .map_err(error)?;
    db.execute_batch("PRAGMA journal_mode=WAL;
    CREATE TABLE IF NOT EXISTS mail_cursors(account TEXT PRIMARY KEY, validity INTEGER NOT NULL, highest INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS mail_events(id TEXT PRIMARY KEY, account TEXT NOT NULL, received INTEGER NOT NULL, data TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS folders(account TEXT PRIMARY KEY, data TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS snapshots(account TEXT, folder TEXT, data TEXT NOT NULL, updated INTEGER, error TEXT NOT NULL DEFAULT '', total INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(account,folder));
    CREATE TABLE IF NOT EXISTS bodies(account TEXT, folder TEXT, validity INTEGER, uid INTEGER, data BLOB NOT NULL, PRIMARY KEY(account,folder,validity,uid));
    CREATE TABLE IF NOT EXISTS drafts(account TEXT, id TEXT, data BLOB NOT NULL, PRIMARY KEY(account,id));").map_err(error)?;
    Ok(db)
}
fn read_accounts(path: &Path) -> Result<Vec<Account>, String> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let bytes = fs::read(path).map_err(error)?;
    if bytes.len() > 1024 * 1024 {
        return Err("邮箱凭据文件过大。".into());
    }
    let clear = credentials::unprotect(&bytes)
        .map_err(|_| "无法解密邮箱凭据，请使用保存它的 Windows 账户。")?;
    serde_json::from_slice(&clear).map_err(error)
}
pub fn accounts() -> Result<Vec<Account>, String> {
    read_accounts(&root().join("accounts.bin"))
}
fn write_accounts(path: &Path, rows: &[Account]) -> Result<(), String> {
    fs::create_dir_all(path.parent().ok_or("凭据目录无效。")?).map_err(error)?;
    let bytes = credentials::protect(&serde_json::to_vec(rows).map_err(error)?)
        .map_err(|_| "Windows 邮箱凭据加密失败。")?;
    let temp = path.with_extension(format!("{}.tmp", new_id()));
    let result = (|| -> std::io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result.map_err(error)
}
pub fn save_account(account: &Account) -> Result<(), String> {
    account.validate()?;
    let mut rows = accounts()?;
    if let Some(old) = rows.iter_mut().find(|row| row.id == account.id) {
        *old = account.clone();
    } else {
        rows.push(account.clone());
    }
    write_accounts(&root().join("accounts.bin"), &rows)
}
pub fn remove_account(id: &str) -> Result<(), String> {
    let rows: Vec<_> = accounts()?.into_iter().filter(|row| row.id != id).collect();
    write_accounts(&root().join("accounts.bin"), &rows)?;
    let mut db = database()?;
    let tx = db.transaction().map_err(error)?;
    for table in [
        "folders",
        "snapshots",
        "bodies",
        "drafts",
        "mail_cursors",
        "mail_events",
    ] {
        tx.execute(&format!("DELETE FROM {table} WHERE account=?1"), [id])
            .map_err(error)?;
    }
    tx.commit().map_err(error)
}
pub(super) fn put_folders(account: &str, folders: &[Folder]) -> Result<(), String> {
    database()?
        .execute(
            "INSERT OR REPLACE INTO folders VALUES(?1,?2)",
            params![account, serde_json::to_string(folders).map_err(error)?],
        )
        .map_err(error)?;
    Ok(())
}
pub fn folders(account: &str) -> Result<Vec<Folder>, String> {
    let db = database()?;
    let mut stmt = db
        .prepare("SELECT data FROM folders WHERE account=?1")
        .map_err(error)?;
    let data: Option<String> = stmt
        .query_map([account], |r| r.get(0))
        .map_err(error)?
        .next()
        .transpose()
        .map_err(error)?;
    data.map(|data| serde_json::from_str(&data).map_err(error))
        .unwrap_or_else(|| Ok(Vec::new()))
}
pub fn snapshot(account: &str, folder: &str) -> Result<Snapshot, String> {
    let db = database()?;
    let mut stmt = db
        .prepare("SELECT data,updated,error,total FROM snapshots WHERE account=?1 AND folder=?2")
        .map_err(error)?;
    let row = stmt
        .query_map(params![account, folder], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, u64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, usize>(3)?,
            ))
        })
        .map_err(error)?
        .next()
        .transpose()
        .map_err(error)?;
    match row {
        Some((data, updated, error, total)) => Ok(Snapshot {
            messages: serde_json::from_str(&data).map_err(self::error)?,
            updated,
            error,
            total,
        }),
        None => Ok(Snapshot::default()),
    }
}
pub(super) fn put_snapshot(
    account: &str,
    folder: &str,
    messages: &[Summary],
    total: usize,
    validity: u32,
) -> Result<(), String> {
    let mut db = database()?;
    let tx = db.transaction().map_err(error)?;
    tx.execute(
        "INSERT OR REPLACE INTO snapshots VALUES(?1,?2,?3,?4,'',?5)",
        params![
            account,
            folder,
            serde_json::to_string(messages).map_err(error)?,
            epoch(),
            total
        ],
    )
    .map_err(error)?;
    if folder.eq_ignore_ascii_case("INBOX") {
        use rusqlite::OptionalExtension;
        let cursor: Option<(u32, u32)> = tx
            .query_row(
                "SELECT validity,highest FROM mail_cursors WHERE account=?1",
                [account],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(error)?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        // First integration imports current unread mail. A rebuilt mailbox establishes a quiet baseline.
        let pending: Vec<_> = messages
            .iter()
            .filter(|row| {
                !row.seen
                    && cursor.is_none_or(|(old, highest)| old == validity && row.uid > highest)
            })
            .take(30)
            .collect();
        for row in pending.into_iter().rev() {
            let notice = crate::notices::Notice {
                group: 2,
                time: crate::services::time_text(),
                title: row.subject.clone(),
                body: row.from.clone(),
                received_ms: now,
                verification_code: row.verification_code.clone(),
                code_popup_until: popup_until(
                    row,
                    cursor.is_some_and(|(old, _)| old == validity),
                    epoch(),
                ),
                mail: Some(crate::notices::MailTarget {
                    account: account.into(),
                    folder: folder.into(),
                    uid: row.uid,
                    validity,
                }),
                ..Default::default()
            };
            tx.execute(
                "INSERT OR IGNORE INTO mail_events VALUES(?1,?2,?3,?4)",
                params![
                    format!("{account}/{validity}/{}", row.uid),
                    account,
                    now,
                    serde_json::to_string(&notice).map_err(error)?
                ],
            )
            .map_err(error)?;
        }
        for row in messages
            .iter()
            .filter(|row| row.verification_code.is_some())
        {
            attach_code(&tx, account, row)?;
        }
        let highest = messages.iter().map(|r| r.uid).max().unwrap_or(0).max(
            cursor
                .filter(|(old, _)| *old == validity)
                .map(|(_, uid)| uid)
                .unwrap_or(0),
        );
        tx.execute(
            "INSERT OR REPLACE INTO mail_cursors VALUES(?1,?2,?3)",
            params![account, validity, highest],
        )
        .map_err(error)?;
        tx.execute("DELETE FROM mail_events WHERE id NOT IN (SELECT id FROM mail_events ORDER BY received DESC,rowid DESC LIMIT 100)",[]).map_err(error)?;
    }
    tx.commit().map_err(error)
}
fn popup_until(row: &Summary, new_arrival: bool, now: u64) -> u64 {
    if !new_arrival {
        return 0;
    }
    if let Ok(date) = chrono::DateTime::parse_from_rfc3339(&row.date) {
        let issued = date.timestamp().max(0) as u64;
        if issued <= now + 120 && now.saturating_sub(issued) < 600 {
            return (issued + 600).min(now + 300);
        }
        0
    } else {
        now + 300
    }
}
fn attach_code(tx: &rusqlite::Transaction<'_>, account: &str, row: &Summary) -> Result<(), String> {
    use rusqlite::OptionalExtension;
    let id = format!("{account}/{}/{}", row.validity, row.uid);
    let data: Option<String> = tx
        .query_row("SELECT data FROM mail_events WHERE id=?1", [&id], |r| {
            r.get(0)
        })
        .optional()
        .map_err(error)?;
    if let Some(data) = data {
        let mut notice: crate::notices::Notice = serde_json::from_str(&data).map_err(error)?;
        notice.verification_code = row.verification_code.clone();
        tx.execute(
            "UPDATE mail_events SET data=?2 WHERE id=?1",
            params![id, serde_json::to_string(&notice).map_err(error)?],
        )
        .map_err(error)?;
    }
    Ok(())
}
pub(super) fn patch_code(account: &str, folder: &str, item: &Summary) -> Result<(), String> {
    use rusqlite::OptionalExtension;
    let mut db = database()?;
    let tx = db.transaction().map_err(error)?;
    let data: Option<String> = tx
        .query_row(
            "SELECT data FROM snapshots WHERE account=?1 AND folder=?2",
            params![account, folder],
            |r| r.get(0),
        )
        .optional()
        .map_err(error)?;
    if let Some(data) = data {
        let mut rows: Vec<Summary> = serde_json::from_str(&data).map_err(error)?;
        if let Some(row) = rows
            .iter_mut()
            .find(|r| r.uid == item.uid && r.validity == item.validity)
        {
            row.verification_code = item.verification_code.clone();
            row.code_checked = true;
        }
        tx.execute(
            "UPDATE snapshots SET data=?3 WHERE account=?1 AND folder=?2",
            params![
                account,
                folder,
                serde_json::to_string(&rows).map_err(error)?
            ],
        )
        .map_err(error)?;
    }
    if folder.eq_ignore_ascii_case("INBOX") {
        attach_code(&tx, account, item)?;
    }
    tx.commit().map_err(error)
}
pub(crate) fn notifications() -> Vec<crate::notices::Notice> {
    let path = root().join("mail.sqlite3");
    if !path.is_file() {
        return Vec::new();
    }
    let read = (|| -> Result<Vec<crate::notices::Notice>, rusqlite::Error> {
        let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.busy_timeout(std::time::Duration::from_millis(100))?;
        let mut stmt =
            db.prepare("SELECT data FROM mail_events ORDER BY received DESC,rowid DESC LIMIT 30")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows
            .filter_map(|r| serde_json::from_str(&r.ok()?).ok())
            .collect())
    })();
    read.unwrap_or_default()
}
pub(crate) fn clear_notifications() {
    if root().join("mail.sqlite3").is_file() {
        if let Ok(db) = database() {
            let _ = db.execute("DELETE FROM mail_events", []);
        }
    }
}
pub(super) fn sync_error(account: &str, folder: &str, message: &str) {
    if let Ok(db) = database() {
        let _= db.execute("INSERT INTO snapshots VALUES(?1,?2,'[]',0,?3,0) ON CONFLICT(account,folder) DO UPDATE SET error=excluded.error",params![account,folder,message]);
    }
}
pub(super) fn body(account: &str, folder: &str, item: &Summary) -> Result<Option<Vec<u8>>, String> {
    let db = database()?;
    let mut stmt = db
        .prepare(
            "SELECT data FROM bodies WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4",
        )
        .map_err(error)?;
    let result = stmt
        .query_map(params![account, folder, item.validity, item.uid], |r| {
            r.get(0)
        })
        .map_err(error)?
        .next()
        .transpose()
        .map_err(error);
    result
}
pub(super) fn put_body(
    account: &str,
    folder: &str,
    item: &Summary,
    raw: &[u8],
) -> Result<(), String> {
    database()?
        .execute(
            "INSERT OR REPLACE INTO bodies VALUES(?1,?2,?3,?4,?5)",
            params![account, folder, item.validity, item.uid, raw],
        )
        .map_err(error)?;
    Ok(())
}
pub fn save_draft(account: &str, draft: &Draft) -> Result<(), String> {
    database()?
        .execute(
            "INSERT OR REPLACE INTO drafts VALUES(?1,?2,?3)",
            params![account, draft.id, serde_json::to_vec(draft).map_err(error)?],
        )
        .map_err(error)?;
    Ok(())
}
pub fn drafts(account: &str) -> Result<Vec<Draft>, String> {
    let db = database()?;
    let mut stmt = db
        .prepare("SELECT data FROM drafts WHERE account=?1 ORDER BY rowid DESC")
        .map_err(error)?;
    let rows = stmt
        .query_map([account], |r| r.get::<_, Vec<u8>>(0))
        .map_err(error)?;
    rows.map(|row| serde_json::from_slice(&row.map_err(error)?).map_err(error))
        .collect()
}
pub fn delete_draft(account: &str, id: &str) -> Result<(), String> {
    database()?
        .execute(
            "DELETE FROM drafts WHERE account=?1 AND id=?2",
            params![account, id],
        )
        .map_err(error)?;
    Ok(())
}
#[cfg(test)]
// Fixtures are mutated step by step to exercise state transitions.
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;
    #[test]
    fn credentials_are_encrypted_and_replace_without_plaintext() {
        let dir = std::env::temp_dir().join(format!("nieoland-mail-{}", new_id()));
        let path = dir.join("accounts.bin");
        let mut a = Account::default();
        a.id = "one".into();
        a.address = "person@example.com".into();
        a.secret = "unique-test-secret".into();
        a.preset("QQ");
        write_accounts(&path, &[a.clone()]).unwrap();
        let bytes = fs::read(&path).unwrap();
        assert!(!bytes
            .windows(a.secret.len())
            .any(|v| v == a.secret.as_bytes()));
        assert!(read_accounts(&path).unwrap() == [a]);
        write_accounts(&path, &[]).unwrap();
        assert!(read_accounts(&path).unwrap().is_empty());
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}

pub(super) fn patch_flag(
    account: &str,
    folder: &str,
    item: &Summary,
    star: bool,
    value: bool,
) -> Result<(), String> {
    let mut db = database()?;
    let tx = db.transaction().map_err(error)?;
    let data: Result<String, _> = tx.query_row(
        "SELECT data FROM snapshots WHERE account=?1 AND folder=?2",
        params![account, folder],
        |r| r.get(0),
    );
    if let Ok(data) = data {
        let mut rows: Vec<Summary> = serde_json::from_str(&data).map_err(error)?;
        if let Some(row) = rows
            .iter_mut()
            .find(|r| r.uid == item.uid && r.validity == item.validity)
        {
            if star {
                row.starred = value;
            } else {
                row.seen = value;
            }
        }
        tx.execute(
            "UPDATE snapshots SET data=?3 WHERE account=?1 AND folder=?2",
            params![
                account,
                folder,
                serde_json::to_string(&rows).map_err(error)?
            ],
        )
        .map_err(error)?;
    }
    tx.commit().map_err(error)
}

#[cfg(test)]
mod cache_tests {
    use super::*;
    #[test]
    fn verification_popup_deadline_does_not_expose_initial_or_old_mail() {
        let now = epoch();
        let mut row = Summary {
            date: chrono::Utc::now().to_rfc3339(),
            verification_code: Some("123456".into()),
            ..Default::default()
        };
        assert_eq!(popup_until(&row, false, now), 0);
        assert!(popup_until(&row, true, now) > now);
        row.date = "2020-01-01T00:00:00Z".into();
        assert_eq!(popup_until(&row, true, now), 0);
    }
    #[test]
    fn cache_flags_uidvalidity_errors_drafts_and_account_removal_are_isolated() {
        let dir = std::env::temp_dir().join(format!("nieoland-mail-cache-{}", new_id()));
        TEST_ROOT.with(|slot| *slot.borrow_mut() = Some(dir.clone()));
        let mut first = Account {
            id: "first".into(),
            address: "first@example.com".into(),
            secret: "private".into(),
            ..Default::default()
        };
        first.preset("QQ");
        let mut second = first.clone();
        second.id = "second".into();
        second.address = "second@example.com".into();
        save_account(&first).unwrap();
        save_account(&second).unwrap();
        let row = Summary {
            uid: 5,
            validity: 77,
            subject: "test".into(),
            ..Default::default()
        };
        put_snapshot(&first.id, "INBOX", std::slice::from_ref(&row), 2, 77).unwrap();
        put_snapshot(&second.id, "INBOX", std::slice::from_ref(&row), 3, 77).unwrap();
        put_body(&first.id, "INBOX", &row, b"body").unwrap();
        assert_eq!(body(&first.id, "INBOX", &row).unwrap().unwrap(), b"body");
        assert!(body(&second.id, "INBOX", &row).unwrap().is_none());
        assert!(body(
            &first.id,
            "INBOX",
            &Summary {
                validity: 88,
                ..row.clone()
            }
        )
        .unwrap()
        .is_none());
        patch_flag(&first.id, "INBOX", &row, true, true).unwrap();
        assert!(snapshot(&first.id, "INBOX").unwrap().messages[0].starred);
        assert!(!snapshot(&second.id, "INBOX").unwrap().messages[0].starred);
        sync_error(&first.id, "INBOX", "offline");
        let saved = snapshot(&first.id, "INBOX").unwrap();
        assert_eq!(saved.messages.len(), 1);
        assert_eq!(saved.total, 2);
        assert_eq!(saved.error, "offline");
        let draft = Draft {
            id: "draft".into(),
            body: "unsent mail".into(),
            ..Default::default()
        };
        save_draft(&first.id, &draft).unwrap();
        assert_eq!(drafts(&first.id).unwrap()[0].body, "unsent mail");
        assert!(drafts(&second.id).unwrap().is_empty());
        assert_eq!(notifications().len(), 2);
        clear_notifications();
        assert!(notifications().is_empty());
        put_snapshot(&first.id, "INBOX", std::slice::from_ref(&row), 2, 77).unwrap();
        assert!(
            notifications().is_empty(),
            "acknowledged mail must not reappear"
        );
        let newer = Summary {
            uid: 6,
            subject: "New mail".into(),
            verification_code: Some("114514".into()),
            code_checked: true,
            ..row.clone()
        };
        put_snapshot(&first.id, "INBOX", &[newer.clone(), row.clone()], 3, 77).unwrap();
        put_snapshot(&first.id, "INBOX", &[newer.clone(), row.clone()], 3, 77).unwrap();
        let events = notifications();
        assert_eq!(events.len(), 1);
        let target = events[0].mail.as_ref().unwrap();
        assert_eq!(target.account, first.id);
        assert_eq!(target.uid, 6);
        assert_eq!(target.validity, 77);
        assert_eq!(events[0].title, "New mail");
        assert_eq!(events[0].popup_code(epoch()).as_deref(), Some("114514"));
        let upgraded = Summary {
            verification_code: Some("001234".into()),
            ..newer.clone()
        };
        patch_code(&first.id, "INBOX", &upgraded).unwrap();
        assert_eq!(notifications().len(), 1);
        assert_eq!(
            notifications()[0].verification_code.as_deref(),
            Some("001234")
        );
        assert_eq!(
            snapshot(&first.id, "INBOX").unwrap().messages[0]
                .verification_code
                .as_deref(),
            Some("001234")
        );
        clear_notifications();
        put_snapshot(
            &first.id,
            "Sent",
            &[Summary {
                uid: 7,
                ..row.clone()
            }],
            1,
            77,
        )
        .unwrap();
        assert!(
            notifications().is_empty(),
            "only incoming mail generates notices"
        );
        put_snapshot(
            &first.id,
            "INBOX",
            &[Summary {
                uid: 1,
                validity: 88,
                ..row.clone()
            }],
            1,
            88,
        )
        .unwrap();
        assert!(
            notifications().is_empty(),
            "UIDVALIDITY changes establish a quiet baseline"
        );
        put_snapshot(
            &first.id,
            "INBOX",
            &[Summary {
                uid: 2,
                validity: 88,
                ..row.clone()
            }],
            2,
            88,
        )
        .unwrap();
        assert_eq!(notifications().len(), 1);
        remove_account(&first.id).unwrap();
        assert!(
            notifications().is_empty(),
            "removed accounts must not leave mail notifications"
        );
        assert!(snapshot(&first.id, "INBOX").unwrap().messages.is_empty());
        assert!(drafts(&first.id).unwrap().is_empty());
        assert_eq!(snapshot(&second.id, "INBOX").unwrap().total, 3);
        assert_eq!(accounts().unwrap().len(), 1);
        put_snapshot("empty", "INBOX", &[], 0, 55).unwrap();
        put_snapshot(
            "empty",
            "INBOX",
            &[Summary {
                uid: 1,
                validity: 55,
                ..row.clone()
            }],
            1,
            55,
        )
        .unwrap();
        assert_eq!(
            notifications().len(),
            1,
            "first mail arriving into an empty inbox must notify"
        );
        clear_notifications();
        put_snapshot(
            "empty",
            "INBOX",
            &[
                Summary {
                    uid: 1,
                    validity: 55,
                    ..row.clone()
                },
                Summary {
                    uid: 2,
                    validity: 55,
                    seen: true,
                    ..row.clone()
                },
            ],
            2,
            55,
        )
        .unwrap();
        assert!(
            notifications().is_empty(),
            "mail already read elsewhere must not notify"
        );
        TEST_ROOT.with(|slot| *slot.borrow_mut() = None);
        for file in [
            "accounts.bin",
            "mail.sqlite3",
            "mail.sqlite3-wal",
            "mail.sqlite3-shm",
        ] {
            let _ = fs::remove_file(dir.join(file));
        }
        fs::remove_dir(dir).unwrap();
    }
}
