use crate::settings;
use flate2::read::ZlibDecoder;
use rusqlite::{params, Connection, OpenFlags};
use serde_json::Value;
use std::{
    fs, io,
    io::Write,
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub mod anki;
pub mod backup;
mod view;
pub use view::View;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS cards (
    id INTEGER PRIMARY KEY AUTOINCREMENT, word TEXT, reading TEXT, meaning TEXT,
    sentence TEXT, sentence_zh TEXT, audio TEXT, image TEXT, source TEXT,
    created REAL, exported INTEGER DEFAULT 0, note TEXT DEFAULT '',
    language TEXT NOT NULL DEFAULT '', modified INTEGER NOT NULL DEFAULT 0,
    export_baseline TEXT NOT NULL DEFAULT '',
    sync_key TEXT NOT NULL DEFAULT '', export_guid TEXT NOT NULL DEFAULT '',
    legacy_model INTEGER NOT NULL DEFAULT 0, revision INTEGER NOT NULL DEFAULT 1,
    anki_note_id INTEGER, anki_endpoint TEXT NOT NULL DEFAULT '', sync_error TEXT NOT NULL DEFAULT '',
    mastered INTEGER NOT NULL DEFAULT 0, reviewed_at INTEGER NOT NULL DEFAULT 0
)";

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Card {
    pub id: i64,
    pub word: String,
    pub reading: String,
    pub meaning: String,
    pub sentence: String,
    pub sentence_zh: String,
    pub audio: String,
    pub image: String,
    pub source: String,
    pub note: String,
    pub exported: i32,
    pub language: String,
    pub modified: bool,
    pub sync_key: String,
    pub export_guid: String,
    pub legacy_model: bool,
    pub revision: i64,
    pub anki_note_id: Option<i64>,
    pub anki_endpoint: String,
    pub sync_error: String,
    pub mastered: bool,
    pub reviewed_at: i64,
    pub created_ms: i64,
    pub export_baseline: String,
}

pub const LANGUAGES: &[(&str, &str)] = &[("zh", "中文"), ("en", "英语"), ("ja", "日语")];

pub fn language_code(name: &str) -> &str {
    match name {
        "zh" | "简体中文" | "繁體中文" | "中文" => "zh",
        "en" | "英语" => "en",
        "ja" | "日语" => "ja",
        _ => "",
    }
}

pub fn inferred_language(word: &str, reading: &str) -> &'static str {
    if word
        .chars()
        .chain(reading.chars())
        .any(|c| ('\u{3040}'..='\u{30ff}').contains(&c))
    {
        "ja"
    } else if word.chars().any(|c| c.is_ascii_alphabetic()) && word.is_ascii() {
        "en"
    } else {
        ""
    }
}

impl Card {
    pub fn same_entry(&self, other: &Card) -> bool {
        fn key(text: &str) -> String {
            text.split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase()
        }
        self.language == other.language && key(&self.word) == key(&other.word)
    }

    pub fn matches(&self, search: &str) -> bool {
        [
            &self.word,
            &self.reading,
            &self.meaning,
            &self.sentence,
            &self.sentence_zh,
            &self.source,
            &self.note,
        ]
        .iter()
        .any(|field| field.to_lowercase().contains(search))
    }
}

fn folder() -> PathBuf {
    settings::data_dir().join("wordbook")
}

fn media(name: &str) -> Option<PathBuf> {
    let mut parts = Path::new(name).components();
    matches!(
        (parts.next(), parts.next()),
        (Some(Component::Normal(_)), None)
    )
    .then(|| folder().join("media").join(name))
}

fn open() -> Result<Connection> {
    open_at(&folder().join("wordbook.db"))
}

fn has_column(db: &Connection, name: &str) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('cards') WHERE name=?1)",
        [name],
        |row| row.get(0),
    )?)
}

fn open_at(path: &Path) -> Result<Connection> {
    fs::create_dir_all(path.parent().ok_or("词库路径无效")?)?;
    let mut db = Connection::open(path)?;
    db.busy_timeout(std::time::Duration::from_secs(3))?;
    if has_column(&db, "word")? && (!has_column(&db, "language")? || !has_column(&db, "sync_key")?)
    {
        let backup =
            path.with_file_name(format!("wordbook-before-language-{}.db", now().as_nanos()));
        let data = db.serialize("main")?;
        write_atomic(&backup, |file| {
            file.write_all(&data)?;
            Ok(())
        })?;
    }
    initialize(&mut db)?;
    Ok(db)
}

fn initialize(db: &mut Connection) -> Result<()> {
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    tx.execute_batch(SCHEMA)?;
    if !has_column(&tx, "language")? {
        tx.execute_batch("ALTER TABLE cards ADD COLUMN language TEXT NOT NULL DEFAULT ''")?;
        let old = {
            let mut query = tx.prepare("SELECT id, word, reading FROM cards")?;
            let rows = query.query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        for (id, word, reading) in old {
            tx.execute(
                "UPDATE cards SET language=?1 WHERE id=?2",
                params![inferred_language(&word, &reading), id],
            )?;
        }
    }
    if !has_column(&tx, "modified")? {
        tx.execute_batch("ALTER TABLE cards ADD COLUMN modified INTEGER NOT NULL DEFAULT 0")?;
    }
    if !has_column(&tx, "export_baseline")? {
        tx.execute_batch("ALTER TABLE cards ADD COLUMN export_baseline TEXT NOT NULL DEFAULT ''")?;
    }
    for (name, definition) in [
        ("sync_key", "TEXT NOT NULL DEFAULT ''"),
        ("export_guid", "TEXT NOT NULL DEFAULT ''"),
        ("legacy_model", "INTEGER NOT NULL DEFAULT 0"),
        ("revision", "INTEGER NOT NULL DEFAULT 1"),
        ("anki_note_id", "INTEGER"),
        ("anki_endpoint", "TEXT NOT NULL DEFAULT ''"),
        ("sync_error", "TEXT NOT NULL DEFAULT ''"),
        ("mastered", "INTEGER NOT NULL DEFAULT 0"),
        ("reviewed_at", "INTEGER NOT NULL DEFAULT 0"),
    ] {
        if !has_column(&tx, name)? {
            tx.execute_batch(&format!("ALTER TABLE cards ADD COLUMN {name} {definition}"))?;
        }
    }
    {
        let old = {
            let mut query = tx.prepare(
                "SELECT id,word,sentence,exported,export_baseline FROM cards WHERE sync_key=''",
            )?;
            let rows = query.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i32>(3)?,
                    r.get::<_, String>(4)?,
                ))
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        for (id, word, sentence, exported, baseline) in old {
            let key: String =
                tx.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
            let baseline: Value = serde_json::from_str(&baseline).unwrap_or(Value::Null);
            let guid = if exported > 0 {
                anki::original_guid(
                    baseline["word"].as_str().unwrap_or(&word),
                    baseline["sentence"].as_str().unwrap_or(&sentence),
                )
            } else {
                anki::key_guid(&key)
            };
            tx.execute(
                "UPDATE cards SET sync_key=?1,export_guid=?2,legacy_model=?3 WHERE id=?4",
                params![key, guid, exported > 0, id],
            )?;
        }
    }
    tx.execute_batch(
        "CREATE UNIQUE INDEX IF NOT EXISTS cards_sync_key ON cards(sync_key) WHERE sync_key<>''",
    )?;
    tx.commit()?;
    Ok(())
}

pub fn cards() -> Result<Vec<Card>> {
    load_cards(&open()?)
}

fn load_cards(db: &Connection) -> Result<Vec<Card>> {
    let mut select = db.prepare(
        "SELECT id, word, reading, meaning, sentence, sentence_zh, audio, image, source,
                COALESCE(note, ''), exported, language, modified, sync_key,export_guid,legacy_model,revision,anki_note_id,anki_endpoint,sync_error,mastered,reviewed_at,CAST(created*1000 AS INTEGER),export_baseline FROM cards ORDER BY created DESC, id DESC",
    )?;
    let rows = select.query_map([], |row| {
        Ok(Card {
            id: row.get(0)?,
            word: row.get(1)?,
            reading: row.get(2)?,
            meaning: row.get(3)?,
            sentence: row.get(4)?,
            sentence_zh: row.get(5)?,
            audio: row.get(6)?,
            image: row.get(7)?,
            source: row.get(8)?,
            note: row.get(9)?,
            exported: row.get(10)?,
            language: row.get(11)?,
            modified: row.get(12)?,
            sync_key: row.get(13)?,
            export_guid: row.get(14)?,
            legacy_model: row.get(15)?,
            revision: row.get(16)?,
            anki_note_id: row.get(17)?,
            anki_endpoint: row.get(18)?,
            sync_error: row.get(19)?,
            mastered: row.get(20)?,
            reviewed_at: row.get(21)?,
            created_ms: row.get(22)?,
            export_baseline: row.get(23)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn save(card: &Card) -> Result<i64> {
    save_to(&mut open()?, card)
}

fn save_to(db: &mut Connection, card: &Card) -> Result<i64> {
    if card.word.trim().is_empty() || card.meaning.trim().is_empty() {
        return Err("词语和释义不能为空".into());
    }
    if !card.language.is_empty() && !LANGUAGES.iter().any(|(code, _)| *code == card.language) {
        return Err("请选择中文、英语或日语".into());
    }
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let existing = load_cards(&tx)?;
    let original = existing.iter().find(|old| old.id == card.id);
    if original == Some(card) {
        tx.commit()?;
        return Ok(card.id);
    }
    if card.id != 0 && original.is_none() {
        return Err("词条已被删除，请关闭后刷新".into());
    }
    if original.is_none_or(|old| !old.same_entry(card))
        && existing
            .iter()
            .any(|old| old.id != card.id && old.same_entry(card))
    {
        return Err("同语言下已有此词，请打开已有词条编辑".into());
    }
    let id = if card.id == 0 {
        tx.execute(
            "INSERT INTO cards(word,reading,meaning,sentence,sentence_zh,audio,image,source,created,note,language)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
            params![card.word.trim(), card.reading, card.meaning, card.sentence, card.sentence_zh,
                card.audio, card.image, card.source, now().as_secs_f64(), card.note, card.language],
        )?;
        let id = tx.last_insert_rowid();
        let key: String = tx.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
        tx.execute(
            "UPDATE cards SET sync_key=?1,export_guid=?2,mastered=?4,reviewed_at=?5 WHERE id=?3",
            params![
                key,
                anki::key_guid(&key),
                id,
                card.mastered,
                if card.mastered {
                    now().as_secs() as i64
                } else {
                    0
                }
            ],
        )?;
        id
    } else {
        let original = original.unwrap();
        let payload_changed = (
            &original.word,
            &original.reading,
            &original.meaning,
            &original.sentence,
            &original.sentence_zh,
            &original.source,
            &original.note,
            &original.language,
        ) != (
            &card.word,
            &card.reading,
            &card.meaning,
            &card.sentence,
            &card.sentence_zh,
            &card.source,
            &card.note,
            &card.language,
        );
        let reviewed = if original.mastered != card.mastered {
            now().as_secs() as i64
        } else {
            original.reviewed_at
        };
        let baseline =
            serde_json::json!({"word":original.word,"sentence":original.sentence}).to_string();
        tx.execute(
            "UPDATE cards SET word=?1,reading=?2,meaning=?3,sentence=?4,sentence_zh=?5,source=?6,note=?7,language=?8,
                export_baseline=CASE WHEN ?11 AND exported>0 AND export_baseline='' THEN ?10 ELSE export_baseline END,
                modified=CASE WHEN ?11 AND exported>0 THEN 1 ELSE modified END,revision=revision+?11,sync_error=CASE WHEN ?11 THEN '' ELSE sync_error END,mastered=?12,reviewed_at=?13 WHERE id=?9",
            params![card.word.trim(), card.reading, card.meaning, card.sentence, card.sentence_zh,
                card.source, card.note, card.language, card.id, baseline,payload_changed,card.mastered,reviewed],
        )?;
        card.id
    };
    tx.commit()?;
    Ok(id)
}

pub fn delete(card: &Card) -> Result<()> {
    let db = open()?;
    db.execute("DELETE FROM cards WHERE id = ?1", [card.id])?;
    for name in [&card.audio, &card.image] {
        if let Some(path) = media(name) {
            let _ = fs::remove_file(path);
        }
    }
    Ok(())
}

fn acknowledge(db: &Connection, card: &Card, endpoint: &str, note_id: i64) -> Result<()> {
    let baseline = serde_json::json!({"word":card.word,"sentence":card.sentence}).to_string();
    db.execute("UPDATE cards SET exported=2,anki_note_id=?1,anki_endpoint=?2,
        modified=CASE WHEN revision=?3 THEN 0 ELSE 1 END,
        export_baseline=CASE WHEN revision=?3 THEN '' WHEN export_baseline='' THEN ?4 ELSE export_baseline END,
        sync_error=CASE WHEN revision=?3 THEN '' ELSE sync_error END WHERE id=?5 AND sync_key=?6",
        params![note_id,endpoint,card.revision,baseline,card.id,card.sync_key])?;
    Ok(())
}

fn sync_failed(db: &Connection, card: &Card, error: &str) -> Result<()> {
    db.execute(
        "UPDATE cards SET sync_error=?1 WHERE id=?2 AND sync_key=?3 AND revision=?4",
        params![
            error.chars().take(240).collect::<String>(),
            card.id,
            card.sync_key,
            card.revision
        ],
    )?;
    Ok(())
}

fn mark_exported(db: &Connection, cards: &[Card]) -> Result<()> {
    for card in cards {
        db.execute("UPDATE cards SET exported=MAX(exported,1),modified=CASE WHEN revision=?1 THEN 0 ELSE 1 END WHERE id=?2 AND sync_key=?3",params![card.revision,card.id,card.sync_key])?;
    }
    Ok(())
}

pub fn review(id: i64, mastered: bool) -> Result<()> {
    review_in(&open()?, id, mastered)
}
fn review_in(db: &Connection, id: i64, mastered: bool) -> Result<()> {
    if db.execute(
        "UPDATE cards SET mastered=?1,reviewed_at=?2 WHERE id=?3",
        params![mastered, now().as_secs() as i64, id],
    )? != 1
    {
        return Err("词条已被删除，请重新打开回顾".into());
    }
    Ok(())
}

fn now() -> std::time::Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

#[derive(Default)]
pub struct Lookup {
    pub entries: Vec<Entry>,
    pub error: String,
}

pub struct Entry {
    pub title: String,
    pub word: String,
    pub reading: String,
    pub glosses: Vec<String>,
}

impl Lookup {
    pub fn meaning(&self) -> String {
        let Some(first) = self.entries.first() else {
            return String::new();
        };
        let mut definitions = Vec::new();
        for entry in &self.entries {
            if entry.word != first.word || entry.reading != first.reading {
                continue;
            }
            let summary =
                if entry.glosses.len() > 1 && entry.glosses.iter().all(|s| !s.contains('\n')) {
                    entry
                        .glosses
                        .iter()
                        .take(8)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join("；")
                } else {
                    let senses: Vec<_> = entry
                        .glosses
                        .iter()
                        .flat_map(|s| s.lines().map(str::trim))
                        .filter(|s| !s.is_empty())
                        .take(6)
                        .collect();
                    if senses.len() > 1 {
                        "①②③④⑤⑥"
                            .chars()
                            .zip(senses)
                            .map(|(n, sense)| format!("{n} {sense}"))
                            .collect::<Vec<_>>()
                            .join("\n")
                    } else {
                        senses.join("\n")
                    }
                };
            if !summary.is_empty() && !definitions.contains(&summary) {
                definitions.push(summary);
            }
            if definitions.len() == 2 {
                break;
            }
        }
        definitions
            .iter()
            .flat_map(|s| s.lines())
            .take(6)
            .collect::<Vec<_>>()
            .join("\n")
    }
}

pub fn lookup(word: &str, reading: &str) -> Lookup {
    let path = settings::data_dir().join("models/dict/dictionary.db");
    let error = if path.is_file() {
        match query_dictionary(&path, word, reading) {
            Ok(Some(entries)) => {
                return Lookup {
                    entries,
                    error: String::new(),
                }
            }
            Ok(None) => String::new(),
            Err(error) => format!("词典读取失败：{error}"),
        }
    } else {
        String::new()
    };
    Lookup {
        entries: Vec::new(),
        error: if error.is_empty() {
            "未安装词典（scripts/download_models.py --dict）".into()
        } else {
            error
        },
    }
}

fn query_dictionary(path: &Path, word: &str, reading: &str) -> Result<Option<Vec<Entry>>> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let enabled: i64 = db.query_row("SELECT COUNT(*) FROM dicts WHERE enabled=1", [], |row| {
        row.get(0)
    })?;
    if enabled == 0 {
        return Ok(None);
    }
    let mut select = db.prepare(
        "SELECT t.term,t.reading,t.glossary,d.title FROM terms t
         JOIN dicts d ON d.id=t.dict_id
         WHERE d.enabled=1 AND (t.term=?1 OR (t.reading=?1 AND t.reading<>'' ))
         ORDER BY (t.term=?1) DESC, (t.reading=?2 AND ?2<>'') DESC, d.priority DESC, t.score DESC
         LIMIT 36",
    )?;
    let mut rows = select.query(params![word, reading])?;
    let mut entries: Vec<Entry> = Vec::new();
    while let Some(row) = rows.next()? {
        let term: String = row.get(0)?;
        let reading: String = row.get(1)?;
        let title: String = row.get(3)?;
        let raw = row.get_ref(2)?;
        let value: Value = match raw {
            rusqlite::types::ValueRef::Blob(bytes) => {
                serde_json::from_reader(ZlibDecoder::new(bytes))?
            }
            _ => serde_json::from_slice(raw.as_bytes()?)?,
        };
        let glosses = value
            .as_array()
            .or_else(|| value["t"].as_array())
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned);
        if let Some(entry) = entries
            .iter_mut()
            .find(|e| e.word == term && e.reading == reading && e.title == title)
        {
            for gloss in glosses {
                if !entry.glosses.contains(&gloss) {
                    entry.glosses.push(gloss);
                }
            }
        } else if entries.len() < 12 {
            entries.push(Entry {
                title,
                word: term,
                reading,
                glosses: glosses.collect(),
            });
        }
    }
    Ok(Some(entries))
}

pub fn export_dialog() -> windows::core::Result<Option<PathBuf>> {
    file_dialog(false, "导出 Anki 卡组", "apkg")
}
pub fn backup_dialog() -> windows::core::Result<Option<PathBuf>> {
    file_dialog(false, "备份单词本", "nwbook")
}
pub fn restore_dialog() -> windows::core::Result<Option<PathBuf>> {
    file_dialog(true, "恢复单词本备份", "nwbook")
}
pub(super) fn file_dialog(
    is_open: bool,
    title: &str,
    extension: &str,
) -> windows::core::Result<Option<PathBuf>> {
    use windows::{
        core::{Interface, HSTRING, PCWSTR},
        Win32::{
            Foundation::ERROR_CANCELLED,
            System::{
                Com::{
                    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
                    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
                },
                SystemInformation::GetLocalTime,
            },
            UI::Shell::{
                FileOpenDialog, FileSaveDialog, IFileDialog, IFileOpenDialog, IFileSaveDialog,
                FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, SIGDN_FILESYSPATH,
            },
        },
    };
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let result = (|| {
            let dialog: IFileDialog = if is_open {
                let d: IFileOpenDialog =
                    CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
                d.cast()?
            } else {
                let d: IFileSaveDialog =
                    CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?;
                d.cast()?
            };
            let title = HSTRING::from(title);
            let ext = HSTRING::from(extension);
            dialog.SetTitle(&title)?;
            dialog.SetDefaultExtension(&ext)?;
            dialog.SetOptions(dialog.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR)?;
            if !is_open {
                let date = GetLocalTime();
                let prefix = if extension == "nieotheme" {
                    "NieoLand-theme"
                } else {
                    "NieoLand-wordbook"
                };
                let name = HSTRING::from(format!(
                    "{prefix}-{:04}{:02}{:02}-{:02}{:02}.{}",
                    date.wYear, date.wMonth, date.wDay, date.wHour, date.wMinute, extension
                ));
                dialog.SetFileName(&name)?;
            }
            if let Err(error) = dialog.Show(None) {
                return if error.code() == windows::core::HRESULT::from_win32(ERROR_CANCELLED.0) {
                    Ok(None)
                } else {
                    Err(error)
                };
            }
            let path = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let value = PCWSTR(path.0).to_hstring();
            CoTaskMemFree(Some(path.0.cast()));
            Ok(Some(PathBuf::from(value.to_os_string())))
        })();
        CoUninitialize();
        result
    }
}

fn write_atomic(path: &Path, write: impl FnOnce(&mut fs::File) -> Result<()>) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    let tmp = parent.join(format!(
        ".nieoland-{}-{}.tmp",
        std::process::id(),
        now().as_nanos()
    ));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)?;
    let result = (|| {
        write(&mut file)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}
#[cfg(test)]
mod storage_tests {
    use super::*;

    fn memory() -> Connection {
        let mut db = Connection::open_in_memory().unwrap();
        initialize(&mut db).unwrap();
        db
    }

    fn card(word: &str, language: &str) -> Card {
        Card {
            word: word.into(),
            language: language.into(),
            meaning: "完整释义\n第二行".into(),
            sentence: "source sentence".into(),
            sentence_zh: "原句译文".into(),
            reading: "reading".into(),
            source: "source".into(),
            note: "note".into(),
            audio: "a.wav".into(),
            image: "a.png".into(),
            ..Default::default()
        }
    }

    #[test]
    fn editing_preserves_identity_media_creation_and_export_status() {
        let mut db = memory();
        let mut item = card("memory", "en");
        item.id = save_to(&mut db, &item).unwrap();
        db.execute(
            "UPDATE cards SET exported=2,created=123 WHERE id=?1",
            [item.id],
        )
        .unwrap();
        item = load_cards(&db).unwrap().remove(0);
        assert_eq!(save_to(&mut db, &item).unwrap(), item.id);
        assert!(
            !load_cards(&db).unwrap()[0].modified,
            "a no-op save is not a local edit"
        );
        item.meaning = "新释义\n全文保留".into();
        item.sentence = "new sentence".into();
        item.sentence_zh = "新的译文".into();
        item.note = "新的笔记".into();
        item.reading = "new reading".into();
        item.source = "new source".into();
        assert_eq!(save_to(&mut db, &item).unwrap(), item.id);
        let restored = load_cards(&db).unwrap();
        assert_eq!(restored.len(), 1);
        item.modified = true;
        item.revision += 1;
        item.export_baseline =
            serde_json::json!({"word":"memory","sentence":"source sentence"}).to_string();
        assert_eq!(restored[0], item);
        let created: f64 = db
            .query_row("SELECT created FROM cards WHERE id=?1", [item.id], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(created, 123.0);
        let baseline: String = db
            .query_row(
                "SELECT export_baseline FROM cards WHERE id=?1",
                [item.id],
                |row| row.get(0),
            )
            .unwrap();
        let baseline: Value = serde_json::from_str(&baseline).unwrap();
        assert_eq!(baseline["word"], "memory");
        assert_eq!(baseline["sentence"], "source sentence");
        item.word = "memories".into();
        save_to(&mut db, &item).unwrap();
        let retained: String = db
            .query_row(
                "SELECT export_baseline FROM cards WHERE id=?1",
                [item.id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(serde_json::from_str::<Value>(&retained).unwrap(), baseline);
    }

    #[test]
    fn duplicate_policy_is_language_scoped_and_cannot_overwrite_a_saved_entry() {
        let mut db = memory();
        let original = card(" Good   morning ", "en");
        let first = save_to(&mut db, &original).unwrap();
        let mut duplicate = card("good morning", "en");
        duplicate.meaning = "must not replace".into();
        assert!(save_to(&mut db, &duplicate).is_err());
        duplicate.language = "ja".into();
        duplicate.id = save_to(&mut db, &duplicate).unwrap();
        duplicate.language = "en".into();
        assert!(save_to(&mut db, &duplicate).is_err());
        assert_eq!(
            load_cards(&db)
                .unwrap()
                .iter()
                .find(|item| item.id == first)
                .unwrap()
                .meaning,
            original.meaning
        );
        let mut blank = card("  ", "en");
        assert!(save_to(&mut db, &blank).is_err());
        blank.word = "valid".into();
        blank.meaning.clear();
        assert!(save_to(&mut db, &blank).is_err());
        blank.meaning = "meaning".into();
        blank.id = 999;
        assert!(save_to(&mut db, &blank).is_err());
    }

    #[test]
    fn phase_two_migration_retains_original_anki_identity_and_dirty_state() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE cards(id INTEGER PRIMARY KEY AUTOINCREMENT,word TEXT,reading TEXT,meaning TEXT,sentence TEXT,sentence_zh TEXT,audio TEXT,image TEXT,source TEXT,created REAL,exported INTEGER DEFAULT 0,note TEXT DEFAULT '',language TEXT NOT NULL DEFAULT '',modified INTEGER NOT NULL DEFAULT 0,export_baseline TEXT NOT NULL DEFAULT '');
        INSERT INTO cards VALUES(1,'renamed','','meaning','new context','','','','source',123,2,'note','en',1,'{\"word\":\"original\",\"sentence\":\"old context\"}');").unwrap();
        initialize(&mut db).unwrap();
        let card = load_cards(&db).unwrap().remove(0);
        assert_eq!(card.word, "renamed");
        assert_eq!(card.language, "en");
        assert_eq!(card.exported, 2);
        assert!(card.modified && card.legacy_model);
        assert_eq!(
            card.export_guid,
            anki::original_guid("original", "old context")
        );
        assert_eq!(card.sync_key.len(), 32);
        initialize(&mut db).unwrap();
        assert_eq!(load_cards(&db).unwrap(), vec![card]);
    }

    #[test]
    fn legacy_migration_backs_up_without_losing_or_guessing_ambiguous_entries() {
        let root = std::env::temp_dir().join(format!(
            "nieoland-wordbook-migration-{}-{}",
            std::process::id(),
            now().as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("wordbook.db");
        {
            let db = Connection::open(&path).unwrap();
            db.execute_batch("CREATE TABLE cards(id INTEGER PRIMARY KEY AUTOINCREMENT,word TEXT,reading TEXT,meaning TEXT,sentence TEXT,sentence_zh TEXT,audio TEXT,image TEXT,source TEXT,created REAL,exported INTEGER DEFAULT 0,note TEXT DEFAULT '');
            INSERT INTO cards VALUES(1,'memory','','meaning','context','语境','a.wav','a.png','source',123,2,'note');
            INSERT INTO cards VALUES(2,'学校','','释义','','','','','',124,1,'');
            INSERT INTO cards VALUES(3,'猫','ねこ','猫','','','','','',125,0,'');
            INSERT INTO cards VALUES(4,'memory','','legacy duplicate','','','','','',126,0,'');").unwrap();
        }
        let mut db = open_at(&path).unwrap();
        let items = load_cards(&db).unwrap();
        assert_eq!(items.len(), 4);
        assert_eq!(items.iter().find(|c| c.id == 1).unwrap().language, "en");
        assert_eq!(items.iter().find(|c| c.id == 2).unwrap().language, "");
        assert_eq!(items.iter().find(|c| c.id == 3).unwrap().language, "ja");
        let mut item = items.iter().find(|c| c.id == 1).unwrap().clone();
        assert_eq!(item.exported, 2);
        assert_eq!(item.note, "note");
        item.meaning = "editable despite an existing legacy duplicate".into();
        save_to(&mut db, &item).unwrap();
        initialize(&mut db).unwrap();
        drop(db);
        drop(open_at(&path).unwrap());
        let backups: Vec<_> = fs::read_dir(&root)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| {
                p.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("wordbook-before-language-")
            })
            .collect();
        assert_eq!(backups.len(), 1, "migration backup is created only once");
        let backup =
            Connection::open_with_flags(&backups[0], OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        assert!(!has_column(&backup, "language").unwrap());
        let stored: String = backup
            .query_row("SELECT meaning FROM cards WHERE id=1", [], |row| row.get(0))
            .unwrap();
        assert_eq!(stored, "meaning");
        drop(backup);
        let resolved = fs::canonicalize(&root).unwrap();
        assert_eq!(
            resolved.parent().unwrap(),
            fs::canonicalize(std::env::temp_dir()).unwrap()
        );
        assert!(resolved
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("nieoland-wordbook-migration-"));
        fs::remove_dir_all(root).unwrap();
    }
}
