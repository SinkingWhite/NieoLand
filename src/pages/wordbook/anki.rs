use super::{media, now, write_atomic, Card, Result};
use crate::settings::LearnSettings;
use base64::{engine::general_purpose::STANDARD, Engine};
use rusqlite::{params, Connection};
use serde_json::{json, Map, Value};
use sha1::{Digest, Sha1};
use std::{
    fs,
    io::{Seek, Write},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use zip::{write::SimpleFileOptions, ZipWriter};

const LEGACY_MODEL_ID: i64 = 1730000000417;
const MODEL_ID: i64 = 1730000000418;
const LEGACY_MODEL_NAME: &str = "译声·日语挖词";
const MODEL_NAME: &str = "NieoLand · 多语言词条";
const FIELDS: [&str; 9] = [
    "Word",
    "Reading",
    "Meaning",
    "Sentence",
    "SentenceMeaning",
    "SentenceAudio",
    "Picture",
    "Source",
    "Notes",
];
const CSS: &str = r#"
.card { font-family: "Hiragino Sans","Noto Sans CJK JP","Yu Gothic","Microsoft YaHei",sans-serif;
        font-size: 20px; text-align: center; color: #1f2430; background: #fbfbfd; }
.word { font-size: 46px; margin-top: 18px; }
.reading { font-size: 24px; color: #d95482; margin: 6px 0 12px; }
.sentence { font-size: 24px; margin: 14px 8px; line-height: 1.6; }
.sentence b { color: #d95482; }
.meaning { text-align: left; display: inline-block; max-width: 680px; font-size: 18px; line-height: 1.6; }
.trans { color: #667085; font-size: 17px; margin: 6px 8px 14px; }
.src { color: #9aa3b5; font-size: 13px; margin-top: 14px; }
img { max-width: 92%; max-height: 300px; border-radius: 8px; margin-top: 10px; }
.night_mode .card { color: #e9ecf4; background: #1d2230; }
"#;
const FRONT: &str = r#"<div class="word">{{Word}}</div>
<div class="sentence">{{Sentence}}</div>
{{SentenceAudio}}"#;
const BACK: &str = r#"{{FrontSide}}
<hr id=answer>
<div class="reading">{{Reading}}</div>
<div class="meaning">{{Meaning}}</div>
{{#SentenceMeaning}}<div class="trans">{{SentenceMeaning}}</div>{{/SentenceMeaning}}
{{#Picture}}<div>{{Picture}}</div>{{/Picture}}
{{#Notes}}<div class="trans">{{Notes}}</div>{{/Notes}}
<div class="src">{{Source}}</div>"#;

const COLLECTION: &str = "
CREATE TABLE col (
    id integer primary key, crt integer not null, mod integer not null, scm integer not null,
    ver integer not null, dty integer not null, usn integer not null, ls integer not null,
    conf text not null, models text not null, decks text not null, dconf text not null, tags text not null
);
CREATE TABLE notes (
    id integer primary key, guid text not null, mid integer not null, mod integer not null,
    usn integer not null, tags text not null, flds text not null, sfld integer not null,
    csum integer not null, flags integer not null, data text not null
);
CREATE TABLE cards (
    id integer primary key, nid integer not null, did integer not null, ord integer not null,
    mod integer not null, usn integer not null, type integer not null, queue integer not null,
    due integer not null, ivl integer not null, factor integer not null, reps integer not null,
    lapses integer not null, left integer not null, odue integer not null, odid integer not null,
    flags integer not null, data text not null
);
CREATE TABLE revlog (
    id integer primary key, cid integer not null, usn integer not null, ease integer not null,
    ivl integer not null, lastIvl integer not null, factor integer not null, time integer not null,
    type integer not null
);
CREATE TABLE graves (usn integer not null, oid integer not null, type integer not null);
CREATE INDEX ix_notes_usn ON notes (usn);
CREATE INDEX ix_cards_usn ON cards (usn);
CREATE INDEX ix_revlog_usn ON revlog (usn);
CREATE INDEX ix_cards_nid ON cards (nid);
CREATE INDEX ix_cards_sched ON cards (did, queue, due);
CREATE INDEX ix_revlog_cid ON revlog (cid);
CREATE INDEX ix_notes_csum ON notes (csum);
";

fn call(agent: &ureq::Agent, url: &str, action: &str, params: Value) -> Result<Value> {
    let response: Value = agent
        .post(url)
        .send_json(json!({"action": action, "version": 6, "params": params}))?
        .body_mut()
        .read_json()?;
    if let Some(error) = response.get("error").and_then(Value::as_str) {
        return Err(error.into());
    }
    if !response.is_object() || !response.get("error").is_some_and(Value::is_null) {
        return Err("返回的不是 AnkiConnect 数据".into());
    }
    Ok(response["result"].clone())
}

pub(super) fn url(input: &str) -> String {
    let input = input.trim().trim_end_matches('/');
    if input.is_empty() {
        return "http://127.0.0.1:8765".into();
    }
    let address = if input.contains("://") {
        input.into()
    } else {
        format!("http://{input}")
    };
    let Some((scheme, rest)) = address.split_once("://") else {
        return address;
    };
    if rest.contains('/')
        || rest
            .rsplit(']')
            .next()
            .is_some_and(|suffix| suffix.contains(':'))
    {
        address
    } else {
        format!("{scheme}://{rest}:8765")
    }
}

fn html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\n', "<br>")
}
fn fields(card: &Card) -> [String; 9] {
    [
        html(&card.word),
        html(&card.reading),
        html(&card.meaning),
        html(&card.sentence),
        html(&card.sentence_zh),
        media(&card.audio)
            .map(|_| format!("[sound:{}]", card.audio))
            .unwrap_or_default(),
        media(&card.image)
            .map(|_| format!("<img src=\"{}\">", html(&card.image)))
            .unwrap_or_default(),
        html(&card.source),
        html(&card.note),
    ]
}

pub(super) fn original_guid(word: &str, sentence: &str) -> String {
    STANDARD.encode(&Sha1::digest(format!("{word}\x1f{}", remove_tags(sentence)).as_bytes())[..10])
}
pub(super) fn key_guid(key: &str) -> String {
    STANDARD.encode(&Sha1::digest(format!("NieoLand:{key}").as_bytes())[..10])
}
fn stable_tag(card: &Card) -> String {
    format!("nieoland::word::{}", card.sync_key)
}
fn tags(card: &Card) -> Vec<String> {
    vec![
        "译声".into(),
        stable_tag(card),
        format!(
            "nieoland::language::{}",
            if card.language.is_empty() {
                "unknown"
            } else {
                &card.language
            }
        ),
    ]
}
pub fn pending(card: &Card, config: &LearnSettings) -> bool {
    card.exported < 2
        || card.modified
        || !card.sync_error.is_empty()
        || card.anki_endpoint != url(&config.ankiconnect_url)
}
pub fn file_exportable(card: &Card) -> bool {
    card.exported < 2 && card.anki_note_id.is_none() && card.anki_endpoint.is_empty()
}

pub fn push(
    config: &LearnSettings,
    cards: &[Card],
    silent: bool,
    cancelled: &AtomicBool,
) -> Result<Option<String>> {
    if !config.anki_enabled || cancelled.load(Ordering::Relaxed) {
        return Ok(None);
    }
    let db = super::open()?;
    push_to_cancellable(&db, config, cards, silent, cancelled)
}
#[cfg(test)]
fn push_to(
    db: &Connection,
    config: &LearnSettings,
    cards: &[Card],
    silent: bool,
) -> Result<Option<String>> {
    push_to_cancellable(db, config, cards, silent, &AtomicBool::new(false))
}
fn push_to_cancellable(
    db: &Connection,
    config: &LearnSettings,
    cards: &[Card],
    silent: bool,
    cancelled: &AtomicBool,
) -> Result<Option<String>> {
    if cancelled.load(Ordering::Relaxed) {
        return Ok(None);
    }
    let endpoint = url(&config.ankiconnect_url);
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(if silent { 3 } else { 8 })))
        .proxy(None)
        .build()
        .new_agent();
    let setup = (|| -> Result<()> {
        call(&agent, &endpoint, "version", json!({}))?;
        let models = call(&agent, &endpoint, "modelNames", json!({}))?;
        let models = models.as_array().ok_or("Anki 模型列表无效")?;
        if !models.iter().any(|name| name == MODEL_NAME) {
            call(
                &agent,
                &endpoint,
                "createModel",
                json!({"modelName":MODEL_NAME,"inOrderFields":FIELDS,"css":CSS,"cardTemplates":[{"Name":"识词","Front":FRONT,"Back":BACK}]}),
            )?;
        }
        call(
            &agent,
            &endpoint,
            "createDeck",
            json!({"deck":config.deck()}),
        )?;
        Ok(())
    })();
    if let Err(error) = setup {
        let error = format!("Anki 未就绪：{error}");
        for card in cards {
            super::sync_failed(db, card, &error)?;
        }
        return Err(error.into());
    }
    let (mut added, mut updated, mut checked, mut failures) = (0, 0, 0, 0);
    let mut first_error = String::new();
    for card in cards {
        if cancelled.load(Ordering::Relaxed) {
            return Ok(None);
        }
        match sync_card(&agent, &endpoint, config.deck(), card) {
            Ok((id, kind)) => {
                super::acknowledge(db, card, &endpoint, id)?;
                match kind {
                    0 => added += 1,
                    1 => updated += 1,
                    _ => checked += 1,
                }
            }
            Err(error) => {
                super::sync_failed(db, card, &error.to_string())?;
                failures += 1;
                if first_error.is_empty() {
                    first_error = format!("{}：{error}", card.word);
                }
            }
        }
    }
    let mut status = format!("Anki 新增 {added} · 更新 {updated} · 已核对 {checked}");
    if failures > 0 {
        status.push_str(&format!(" · 失败 {failures}：{first_error}"));
    }
    Ok(Some(status))
}

fn note_info(agent: &ureq::Agent, endpoint: &str, ids: &[i64]) -> Result<Vec<Value>> {
    let value = call(agent, endpoint, "notesInfo", json!({"notes":ids}))?;
    Ok(value.as_array().ok_or("Anki 笔记信息无效")?.clone())
}
fn ids(value: Value) -> Result<Vec<i64>> {
    value
        .as_array()
        .ok_or("Anki 查询结果无效")?
        .iter()
        .map(|v| {
            v.as_i64()
                .filter(|id| *id > 0)
                .ok_or_else(|| "Anki 笔记 ID 无效".into())
        })
        .collect()
}
fn is_owned(note: &Value, card: &Card) -> bool {
    note["tags"]
        .as_array()
        .is_some_and(|tags| tags.iter().any(|tag| tag == &stable_tag(card)))
}
fn legacy_matches(note: &Value, card: &Card) -> bool {
    if note["tags"].as_array().is_some_and(|tags| {
        tags.iter()
            .filter_map(Value::as_str)
            .any(|tag| tag.starts_with("nieoland::word::") && tag != stable_tag(card))
    }) {
        return false;
    }
    if note["modelName"] != LEGACY_MODEL_NAME && note["modelName"] != MODEL_NAME {
        return false;
    }
    let baseline: Value = serde_json::from_str(&card.export_baseline).unwrap_or(Value::Null);
    let word = baseline["word"].as_str().unwrap_or(&card.word);
    let sentence = baseline["sentence"].as_str().unwrap_or(&card.sentence);
    let matches = |name: &str, value: &str| {
        note["fields"][name]["value"]
            .as_str()
            .is_some_and(|stored| stored == value || stored == html(value))
    };
    matches("Word", word) && matches("Sentence", sentence)
}
fn find_existing(agent: &ureq::Agent, endpoint: &str, card: &Card) -> Result<Option<Value>> {
    let linked = ids(call(
        agent,
        endpoint,
        "findNotes",
        json!({"query":format!("tag:{}",stable_tag(card))}),
    )?)?;
    if linked.len() > 1 {
        return Err("Anki 中存在多个相同关联标记，未更新任何笔记".into());
    }
    if !linked.is_empty() {
        let mut notes = note_info(agent, endpoint, &linked)?;
        let note = notes
            .pop()
            .filter(|note| is_owned(note, card))
            .ok_or("Anki 关联笔记核对失败")?;
        return Ok(Some(note));
    }
    if card.anki_endpoint == endpoint {
        if let Some(id) = card.anki_note_id {
            if let Some(note) = note_info(agent, endpoint, &[id])?
                .into_iter()
                .find(|note| is_owned(note, card) || legacy_matches(note, card))
            {
                return Ok(Some(note));
            }
        }
    }
    if card.exported > 0 {
        let baseline: Value = serde_json::from_str(&card.export_baseline).unwrap_or(Value::Null);
        let word = baseline["word"]
            .as_str()
            .unwrap_or(&card.word)
            .replace('\\', "\\\\")
            .replace('"', "\\\"");
        let query =
            format!("(note:\"{LEGACY_MODEL_NAME}\" OR note:\"{MODEL_NAME}\") \"Word:{word}\"");
        let candidates = ids(call(agent, endpoint, "findNotes", json!({"query":query}))?)?;
        let mut matches = Vec::new();
        for batch in candidates.chunks(100) {
            matches.extend(
                note_info(agent, endpoint, batch)?
                    .into_iter()
                    .filter(|note| legacy_matches(note, card)),
            );
        }
        if matches.len() > 1 {
            return Err("旧卡片存在多个同词同语境候选，请先在 Anki 中整理".into());
        }
        return Ok(matches.pop());
    }
    Ok(None)
}
fn sync_card(agent: &ureq::Agent, endpoint: &str, deck: &str, card: &Card) -> Result<(i64, u8)> {
    if card.sync_key.len() != 32 || !card.sync_key.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("词条关联标记无效，请重新加载词库".into());
    }
    for name in [&card.audio, &card.image] {
        if let Some(path) = media(name).filter(|path| path.is_file()) {
            call(
                agent,
                endpoint,
                "storeMediaFile",
                json!({"filename":name,"data":STANDARD.encode(fs::read(path)?)}),
            )?;
        }
    }
    let existing = find_existing(agent, endpoint, card)?;
    let values: Map<String, Value> = FIELDS
        .into_iter()
        .zip(fields(card))
        .map(|(key, value)| (key.into(), Value::String(value)))
        .collect();
    let expected = Value::Object(values);
    let mut kind = 0;
    let id = if let Some(note) = existing {
        let id = note["noteId"]
            .as_i64()
            .filter(|id| *id > 0)
            .ok_or("Anki 笔记 ID 无效")?;
        if !FIELDS.iter().all(|name| note["fields"].get(name).is_some()) {
            return Err("Anki 卡片字段不兼容，未覆盖笔记".into());
        }
        let same = FIELDS
            .iter()
            .all(|name| note["fields"][name]["value"] == expected[name]);
        let required = tags(card);
        let tags_same = required.iter().all(|tag| {
            note["tags"]
                .as_array()
                .is_some_and(|tags| tags.iter().any(|stored| stored == tag))
        });
        kind = if same && tags_same { 2 } else { 1 };
        if !same {
            call(
                agent,
                endpoint,
                "updateNoteFields",
                json!({"note":{"id":id,"fields":expected}}),
            )?;
        }
        call(
            agent,
            endpoint,
            "addTags",
            json!({"notes":[id],"tags":tags(card).join(" ")}),
        )?;
        let stale: Vec<_> = note["tags"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|tag| {
                tag.starts_with("nieoland::language::")
                    && !required.iter().any(|expected| expected == tag)
            })
            .collect();
        if !stale.is_empty() {
            call(
                agent,
                endpoint,
                "removeTags",
                json!({"notes":[id],"tags":stale.join(" ")}),
            )?;
        }
        id
    } else {
        call(agent,endpoint,"addNote",json!({"note":{"deckName":deck,"modelName":MODEL_NAME,"fields":expected,"tags":tags(card),"options":{"allowDuplicate":true}}}))?.as_i64().filter(|id|*id>0).ok_or("Anki 未返回新增笔记 ID")?
    };
    let verified = note_info(agent, endpoint, &[id])?
        .into_iter()
        .find(|note| note["noteId"] == id)
        .ok_or("Anki 写入后未找到笔记")?;
    if !is_owned(&verified, card)
        || !tags(card).iter().all(|tag| {
            verified["tags"]
                .as_array()
                .is_some_and(|tags| tags.iter().any(|value| value == tag))
        })
        || !FIELDS
            .iter()
            .all(|name| verified["fields"][name]["value"] == expected[name])
    {
        return Err("Anki 写入回读不一致，请关闭该卡片编辑窗口后重试".into());
    }
    Ok((id, kind))
}

pub fn export(deck: &str, cards: &[Card], path: &Path) -> Result<usize> {
    if cards.iter().any(|card| !file_exportable(card)) {
        return Err("已关联 Anki 的词条请使用同步更新，不重复导出导入".into());
    }
    write_atomic(path, |file| write_package(file, deck, cards))?;
    super::mark_exported(&super::open()?, cards)?;
    Ok(cards.len())
}

fn write_package(file: impl Write + Seek, deck: &str, cards: &[Card]) -> Result<()> {
    let mut db = collection(deck, cards)?;
    let data = db.serialize("main")?;
    let mut archive = ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    archive.start_file("collection.anki2", options)?;
    archive.write_all(&data)?;
    let mut names = Map::new();
    for card in cards {
        for name in [&card.audio, &card.image] {
            if names.values().any(|old| old == name.as_str()) {
                continue;
            }
            if let Some(path) = media(name).filter(|path| path.is_file()) {
                let key = names.len().to_string();
                archive.start_file(&key, options)?;
                std::io::copy(&mut fs::File::open(path)?, &mut archive)?;
                names.insert(key, json!(name));
            }
        }
    }
    archive.start_file("media", options)?;
    serde_json::to_writer(&mut archive, &names)?;
    archive.finish()?;
    Ok(())
}

fn first_u32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

fn remove_tags(text: &str) -> String {
    let mut clean = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((prefix, tail)) = rest.split_once('<') {
        clean.push_str(prefix);
        let Some((_, after_tag)) = tail.split_once('>') else {
            clean.push_str(&rest[prefix.len()..]);
            return clean;
        };
        rest = after_tag;
    }
    clean.push_str(rest);
    clean
}

fn collection(deck: &str, cards: &[Card]) -> Result<Connection> {
    let mut db = Connection::open_in_memory()?;
    db.execute_batch(COLLECTION)?;
    let time = now();
    let seconds = time.as_secs();
    let millis = time.as_millis() as i64;
    let deck_id = first_u32(&Sha1::digest(deck.as_bytes()));
    let fields_json: Vec<_> = FIELDS
        .iter()
        .enumerate()
        .map(|(index, name)| {
            json!({
                "name": name, "ord": index, "font": "Liberation Sans", "media": [],
                "rtl": false, "size": 20, "sticky": false,
            })
        })
        .collect();
    let mut model = json!({ MODEL_ID.to_string(): {
        "css": CSS, "did": deck_id, "flds": fields_json, "id": MODEL_ID.to_string(),
        "mod": seconds, "name": MODEL_NAME, "req": [[0, "any", [0, 3, 5]]],
        "sortf": 0, "tags": [], "type": 0, "usn": -1, "vers": [],
        "latexPre": "", "latexPost": "", "latexsvg": false,
        "tmpls": [{
            "name": "识词", "qfmt": FRONT, "afmt": BACK, "ord": 0,
            "bafmt": "", "bqfmt": "", "bfont": "", "bsize": 0, "did": null,
        }],
    }});
    let mut legacy = model[MODEL_ID.to_string()].clone();
    legacy["id"] = json!(LEGACY_MODEL_ID.to_string());
    legacy["name"] = json!(LEGACY_MODEL_NAME);
    model[LEGACY_MODEL_ID.to_string()] = legacy;
    let deck_json = |id, name: &str| {
        json!({
            "id": id, "name": name, "mod": seconds, "desc": "", "dyn": 0, "collapsed": false,
            "browserCollapsed": false, "conf": 1, "extendNew": 0, "extendRev": 0, "usn": -1,
            "newToday": [0, 0], "revToday": [0, 0], "lrnToday": [0, 0], "timeToday": [0, 0],
        })
    };
    let decks =
        json!({"1": deck_json(1, "Default"), deck_id.to_string(): deck_json(deck_id, deck)});
    let conf = json!({
        "activeDecks": [1], "curDeck": 1, "curModel": MODEL_ID.to_string(), "nextPos": cards.len() + 1,
        "newSpread": 0, "sortType": "noteFld", "sortBackwards": false, "collapseTime": 1200,
        "timeLim": 0, "estTimes": true, "dueCounts": true, "addToCur": true,
    });
    let dconf = json!({ "1": {
        "id": 1, "name": "Default", "mod": 0, "usn": 0, "maxTaken": 60, "timer": 0,
        "autoplay": true, "replayq": true, "dyn": false,
        "new": {"delays": [1, 10], "ints": [1, 4, 7], "initialFactor": 2500, "order": 1,
            "perDay": 20, "bury": false, "separate": true},
        "rev": {"perDay": 200, "ease4": 1.3, "fuzz": 0.05, "minSpace": 1, "ivlFct": 1,
            "maxIvl": 36500, "bury": false},
        "lapse": {"delays": [10], "mult": 0, "minInt": 1, "leechFails": 8, "leechAction": 0},
    }});
    let tx = db.transaction()?;
    tx.execute(
        "INSERT INTO col VALUES (1, ?1, ?2, ?2, 11, 0, -1, 0, ?3, ?4, ?5, ?6, '{}')",
        params![
            seconds,
            millis,
            conf.to_string(),
            model.to_string(),
            decks.to_string(),
            dconf.to_string()
        ],
    )?;
    for (i, card) in cards.iter().enumerate() {
        let id = millis + 2 * i as i64;
        let guid = if card.export_guid.is_empty() {
            original_guid(&card.word, &card.sentence)
        } else {
            card.export_guid.clone()
        };
        let checksum = first_u32(&Sha1::digest(remove_tags(&card.word).as_bytes()));
        tx.execute(
            "INSERT INTO notes VALUES (?1, ?2, ?3, ?4, -1, ?8, ?5, ?6, ?7, 0, '')",
            params![
                id,
                guid,
                if card.legacy_model {
                    LEGACY_MODEL_ID
                } else {
                    MODEL_ID
                },
                seconds,
                fields(card).join("\x1f"),
                card.word,
                checksum,
                format!(" {} ", tags(card).join(" "))
            ],
        )?;
        tx.execute(
            "INSERT INTO cards VALUES (?1, ?2, ?3, 0, ?4, -1, 0, 0, ?5, 0, 0, 0, 0, 0, 0, 0, 0, '')",
            params![id + 1, id, deck_id, seconds, i + 1],
        )?;
    }
    tx.commit()?;
    Ok(db)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Read};

    #[test]
    fn exports_anki_collection_and_stable_original_guids() -> Result<()> {
        let card = Card {
            word: "猫".into(),
            reading: "ねこ".into(),
            sentence: "白い<b>猫</b>".into(),
            ..Default::default()
        };
        let db = collection("日语::生词", std::slice::from_ref(&card))?;
        let stored: (String, String) = db.query_row("SELECT guid, flds FROM notes", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
        assert_eq!(
            stored.0,
            STANDARD.encode(&Sha1::digest("猫\x1f白い猫".as_bytes())[..10])
        );
        assert_eq!(stored.1.split('\x1f').nth(1), Some("ねこ"));
        let mut sink = Cursor::new(Vec::new());
        write_package(&mut sink, "日语::生词", &[card])?;
        let mut zip = zip::ZipArchive::new(sink)?;
        let mut header = [0u8; 16];
        zip.by_name("collection.anki2")?.read_exact(&mut header)?;
        assert_eq!(&header, b"SQLite format 3\0");
        Ok(())
    }
}

#[cfg(test)]
mod protocol_tests;
