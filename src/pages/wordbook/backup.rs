use super::{Card, Result};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::{Read, Write},
    path::{Component, Path, PathBuf},
};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

#[derive(Serialize, Deserialize)]
struct Manifest {
    format: String,
    version: u32,
    cards: Vec<Card>,
}

pub struct Prepared {
    pub path: PathBuf,
    cards: Vec<Card>,
    media: BTreeMap<String, Vec<u8>>,
}
impl Prepared {
    fn missing(&self, current: &[Card]) -> Vec<Card> {
        let mut keys: HashSet<_> = current.iter().map(|c| c.sync_key.clone()).collect();
        let mut entries: HashSet<_> = current.iter().map(entry_key).collect();
        self.cards
            .iter()
            .filter(|c| {
                if keys.contains(&c.sync_key) || entries.contains(&entry_key(c)) {
                    false
                } else {
                    keys.insert(c.sync_key.clone());
                    entries.insert(entry_key(c));
                    true
                }
            })
            .cloned()
            .collect()
    }
    pub fn counts(&self, current: &[Card]) -> (usize, usize) {
        let added = self.missing(current).len();
        (added, self.cards.len() - added)
    }
    pub fn missing_media(&self, current: &[Card]) -> usize {
        self.missing(current)
            .iter()
            .flat_map(|card| [&card.audio, &card.image])
            .filter(|name| !name.is_empty() && !self.media.contains_key(*name))
            .count()
    }
}
fn entry_key(card: &Card) -> (String, String) {
    (
        card.language.clone(),
        card.word
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase(),
    )
}
fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && !name.contains(['/', '\\', ':', '\0'])
        && matches!(
            (
                Path::new(name).components().next(),
                Path::new(name).components().nth(1)
            ),
            (Some(Component::Normal(_)), None)
        )
}

pub fn write(path: &Path) -> Result<usize> {
    write_from(&super::folder(), path)
}
fn write_from(root: &Path, path: &Path) -> Result<usize> {
    let db = super::open_at(&root.join("wordbook.db"))?;
    let cards = super::load_cards(&db)?;
    let total = cards.len();
    if path.exists() {
        let target = fs::canonicalize(path)?;
        let database = fs::canonicalize(root.join("wordbook.db"))?;
        if target == database
            || fs::canonicalize(root.join("media")).is_ok_and(|media| target.starts_with(media))
        {
            return Err("备份不能覆盖正在使用的词库或媒体文件".into());
        }
    }
    let mut media = BTreeMap::new();
    for card in &cards {
        for name in [&card.audio, &card.image] {
            if name.is_empty() {
                continue;
            }
            if !safe_name(name) {
                return Err("词条媒体文件名无效，未生成备份".into());
            }
            let file = root.join("media").join(name);
            if file.is_file() {
                media.insert(name.clone(), file);
            }
        }
    }
    super::write_atomic(path, |file| {
        let mut zip = ZipWriter::new(file);
        let options =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        zip.start_file("wordbook.json", options)?;
        serde_json::to_writer(
            &mut zip,
            &Manifest {
                format: "NieoLandWordbook".into(),
                version: 1,
                cards,
            },
        )?;
        for (name, file) in media {
            zip.start_file(format!("media/{name}"), options)?;
            std::io::copy(&mut fs::File::open(file)?, &mut zip)?;
        }
        zip.finish()?;
        Ok(())
    })?;
    Ok(total)
}

pub fn prepare(path: &Path) -> Result<Prepared> {
    let mut zip = ZipArchive::new(fs::File::open(path)?)?;
    let mut data = Vec::new();
    zip.by_name("wordbook.json")?
        .take(64 * 1024 * 1024 + 1)
        .read_to_end(&mut data)?;
    if data.len() > 64 * 1024 * 1024 {
        return Err("备份词条数据超过读取上限".into());
    }
    let manifest: Manifest = serde_json::from_slice(&data)?;
    if manifest.format != "NieoLandWordbook"
        || manifest.version != 1
        || manifest.cards.len() > 100000
    {
        return Err("不支持的词库备份格式".into());
    }
    let mut keys = HashSet::new();
    let mut names = HashSet::new();
    for card in &manifest.cards {
        if card.word.trim().is_empty()
            || card.sync_key.len() != 32
            || !card.sync_key.chars().all(|c| c.is_ascii_hexdigit())
            || !keys.insert(card.sync_key.clone())
        {
            return Err("备份包含无效或重复的词条标记".into());
        }
        if !card.language.is_empty()
            && !super::LANGUAGES
                .iter()
                .any(|(code, _)| *code == card.language)
        {
            return Err("备份包含不支持的词条语言".into());
        }
        for name in [&card.audio, &card.image] {
            if !name.is_empty() {
                if !safe_name(name) {
                    return Err("备份媒体路径无效".into());
                }
                names.insert(name.clone());
            }
        }
    }
    let mut media = BTreeMap::new();
    let mut total = 0;
    for name in names {
        match zip.by_name(&format!("media/{name}")) {
            Ok(file) => {
                if file.size() > 128 * 1024 * 1024 {
                    return Err("单个媒体超过读取上限".into());
                }
                let mut bytes = Vec::new();
                file.take(128 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
                total += bytes.len();
                if bytes.len() > 128 * 1024 * 1024 || total > 1024 * 1024 * 1024 {
                    return Err("备份媒体超过读取上限".into());
                }
                media.insert(name, bytes);
            }
            Err(zip::result::ZipError::FileNotFound) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(Prepared {
        path: path.into(),
        cards: manifest.cards,
        media,
    })
}

pub fn restore(prepared: Prepared) -> Result<String> {
    restore_into(&super::folder(), prepared)
}
fn restore_into(root: &Path, prepared: Prepared) -> Result<String> {
    let mut db = super::open_at(&root.join("wordbook.db"))?;
    fs::create_dir_all(root.join("backups"))?;
    let rollback = root
        .join("backups")
        .join(format!("before-restore-{}.nwbook", super::now().as_nanos()));
    write_from(root, &rollback)?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let current = super::load_cards(&tx)?;
    let mut cards = prepared.missing(&current);
    let added = cards.len();
    let skipped = prepared.cards.len() - added;
    let mut media_names: BTreeMap<String, String> = BTreeMap::new();
    fs::create_dir_all(root.join("media"))?;
    let mut created_files = Vec::new();
    let result = (|| -> Result<()> {
        for card in &mut cards {
            for name in [&mut card.audio, &mut card.image] {
                if name.is_empty() {
                    continue;
                }
                if let Some(mapped) = media_names.get(name) {
                    *name = mapped.clone();
                    continue;
                }
                let Some(bytes) = prepared.media.get(name) else {
                    name.clear();
                    continue;
                };
                let original = name.clone();
                let mut target = root.join("media").join(&original);
                if target.is_file() && fs::read(&target)? != *bytes {
                    let extension = Path::new(&original)
                        .extension()
                        .and_then(|s| s.to_str())
                        .filter(|s| s.len() <= 12)
                        .unwrap_or("bin");
                    *name = format!("restored-{:x}.{extension}", Sha1::digest(bytes));
                    target = root.join("media").join(&*name);
                }
                if !target.exists() {
                    let mut file = fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&target)?;
                    created_files.push(target.clone());
                    file.write_all(bytes)?;
                    file.sync_all()?;
                } else if fs::read(&target)? != *bytes {
                    return Err("媒体文件名冲突，词库未合并".into());
                }
                media_names.insert(original, name.clone());
            }
            tx.execute("INSERT INTO cards(word,reading,meaning,sentence,sentence_zh,audio,image,source,created,note,exported,language,modified,export_baseline,sync_key,export_guid,legacy_model,revision,anki_note_id,anki_endpoint,sync_error,mastered,reviewed_at)
            VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23)",rusqlite::params![card.word,card.reading,card.meaning,card.sentence,card.sentence_zh,card.audio,card.image,card.source,card.created_ms as f64/1000.0,card.note,card.exported,card.language,card.modified,card.export_baseline,card.sync_key,card.export_guid,card.legacy_model,card.revision.max(1),card.anki_note_id,card.anki_endpoint,card.sync_error,card.mastered,card.reviewed_at])?;
        }
        tx.commit()?;
        Ok(())
    })();
    if result.is_err() {
        let media_root = fs::canonicalize(root.join("media"))?;
        for file in created_files {
            if fs::canonicalize(&file)
                .is_ok_and(|resolved| resolved.parent() == Some(media_root.as_path()))
            {
                let _ = fs::remove_file(file);
            }
        }
    }
    result?;
    Ok(format!(
        "已恢复 {added} 条，保留并跳过 {skipped} 条；原词库备份：{}",
        rollback.display()
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "nieoland-backup-test-{}-{}",
                std::process::id(),
                super::super::now().as_nanos()
            ));
            fs::create_dir_all(&root).unwrap();
            Self(root)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let resolved = fs::canonicalize(&self.0).unwrap();
            assert_eq!(
                resolved.parent().unwrap(),
                fs::canonicalize(std::env::temp_dir()).unwrap()
            );
            assert!(resolved
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("nieoland-backup-test-"));
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
    fn add(root: &Path, word: &str) -> Card {
        let mut db = super::super::open_at(&root.join("wordbook.db")).unwrap();
        let card = Card {
            word: word.into(),
            language: "en".into(),
            meaning: "meaning\nall lines".into(),
            sentence: "context".into(),
            sentence_zh: "语境".into(),
            note: "notes".into(),
            source: "source".into(),
            audio: "clip.wav".into(),
            ..Default::default()
        };
        let id = super::super::save_to(&mut db, &card).unwrap();
        super::super::load_cards(&db)
            .unwrap()
            .into_iter()
            .find(|c| c.id == id)
            .unwrap()
    }
    #[test]
    fn backup_restores_new_records_and_media_without_overwriting_local_conflicts() {
        let temp = Temp::new();
        let source = temp.0.join("source");
        let target = temp.0.join("target");
        let first = add(&source, "conflict");
        let second = add(&source, "new word");
        fs::create_dir_all(source.join("media")).unwrap();
        fs::write(source.join("media/clip.wav"), b"backup media").unwrap();
        {
            let db = super::super::open_at(&source.join("wordbook.db")).unwrap();
            super::super::review_in(&db, second.id, true).unwrap();
            super::super::acknowledge(&db, &second, "http://example.invalid", 123).unwrap();
        }
        let archive = temp.0.join("full.nwbook");
        assert_eq!(write_from(&source, &archive).unwrap(), 2);
        let mut local = add(&target, "conflict");
        local.meaning = "local must win".into();
        let mut db = super::super::open_at(&target.join("wordbook.db")).unwrap();
        super::super::save_to(&mut db, &local).unwrap();
        drop(db);
        fs::create_dir_all(target.join("media")).unwrap();
        fs::write(target.join("media/clip.wav"), b"local media").unwrap();
        let prepared = prepare(&archive).unwrap();
        let db = super::super::open_at(&target.join("wordbook.db")).unwrap();
        assert_eq!(
            prepared.counts(&super::super::load_cards(&db).unwrap()),
            (1, 1)
        );
        drop(db);
        let result = restore_into(&target, prepared).unwrap();
        assert!(result.contains("已恢复 1 条"));
        let db = super::super::open_at(&target.join("wordbook.db")).unwrap();
        let cards = super::super::load_cards(&db).unwrap();
        assert_eq!(cards.len(), 2);
        assert_eq!(
            cards.iter().find(|c| c.word == first.word).unwrap().meaning,
            "local must win"
        );
        let restored = cards.iter().find(|c| c.word == second.word).unwrap();
        assert!(restored.mastered);
        assert_eq!(restored.anki_note_id, Some(123));
        assert_eq!(restored.export_guid, second.export_guid);
        assert_eq!(restored.sync_key, second.sync_key);
        assert_eq!(restored.note, second.note);
        assert_ne!(restored.audio, "clip.wav");
        assert_eq!(
            fs::read(target.join("media").join(&restored.audio)).unwrap(),
            b"backup media"
        );
        assert_eq!(
            fs::read(target.join("media/clip.wav")).unwrap(),
            b"local media"
        );
        assert_eq!(prepare(&archive).unwrap().counts(&cards), (0, 2));
        drop(db);
        let rollback = fs::read_dir(target.join("backups"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let old = prepare(&rollback).unwrap();
        assert_eq!(old.cards.len(), 1);
        assert_eq!(old.cards[0].meaning, "local must win");
    }
    #[test]
    fn backup_paths_and_corrupt_or_unsupported_archives_do_not_modify_the_wordbook() {
        let temp = Temp::new();
        let root = temp.0.join("wordbook");
        let card = add(&root, "memory");
        assert!(write_from(&root, &root.join("wordbook.db")).is_err());
        let path = temp.0.join("bad.nwbook");
        let make = |version, cards: Vec<Card>| {
            let mut zip = ZipWriter::new(fs::File::create(&path).unwrap());
            zip.start_file("wordbook.json", SimpleFileOptions::default())
                .unwrap();
            serde_json::to_writer(
                &mut zip,
                &Manifest {
                    format: "NieoLandWordbook".into(),
                    version,
                    cards,
                },
            )
            .unwrap();
            zip.finish().unwrap();
        };
        make(2, vec![card.clone()]);
        assert!(prepare(&path).is_err());
        let mut unsafe_card = card.clone();
        unsafe_card.audio = "../outside.wav".into();
        make(1, vec![unsafe_card]);
        assert!(prepare(&path).is_err());
        fs::write(&path, b"not a zip").unwrap();
        assert!(prepare(&path).is_err());
        let db = super::super::open_at(&root.join("wordbook.db")).unwrap();
        assert_eq!(super::super::load_cards(&db).unwrap(), vec![card]);
        assert!(!temp.0.join("outside.wav").exists());
    }

    #[test]
    fn failed_restore_rolls_back_rows_and_removes_only_new_media() {
        let temp = Temp::new();
        let source = temp.0.join("source");
        let target = temp.0.join("target");
        add(&source, "reject");
        add(&source, "import first");
        fs::create_dir_all(source.join("media")).unwrap();
        fs::write(source.join("media/clip.wav"), b"incoming").unwrap();
        let archive = temp.0.join("full.nwbook");
        write_from(&source, &archive).unwrap();
        let local = add(&target, "keep local");
        fs::create_dir_all(target.join("media")).unwrap();
        fs::write(target.join("media/clip.wav"), b"local").unwrap();
        let db = super::super::open_at(&target.join("wordbook.db")).unwrap();
        db.execute_batch("CREATE TRIGGER reject_import BEFORE INSERT ON cards WHEN NEW.word='reject' BEGIN SELECT RAISE(ABORT,'test rejection'); END;").unwrap();
        drop(db);
        assert!(restore_into(&target, prepare(&archive).unwrap()).is_err());
        let db = super::super::open_at(&target.join("wordbook.db")).unwrap();
        assert_eq!(super::super::load_cards(&db).unwrap(), vec![local]);
        assert_eq!(fs::read(target.join("media/clip.wav")).unwrap(), b"local");
        assert_eq!(fs::read_dir(target.join("media")).unwrap().count(), 1);
    }

    #[test]
    fn missing_media_is_reported_and_cannot_link_to_unrelated_local_media() {
        let temp = Temp::new();
        let source = temp.0.join("source");
        let target = temp.0.join("target");
        add(&source, "missing media");
        let archive = temp.0.join("full.nwbook");
        write_from(&source, &archive).unwrap();
        let plan = prepare(&archive).unwrap();
        assert_eq!(plan.missing_media(&[]), 1);
        fs::create_dir_all(target.join("media")).unwrap();
        fs::write(target.join("media/clip.wav"), b"unrelated").unwrap();
        restore_into(&target, plan).unwrap();
        let db = super::super::open_at(&target.join("wordbook.db")).unwrap();
        assert!(super::super::load_cards(&db).unwrap()[0].audio.is_empty());
        assert_eq!(
            fs::read(target.join("media/clip.wav")).unwrap(),
            b"unrelated"
        );
    }
}
