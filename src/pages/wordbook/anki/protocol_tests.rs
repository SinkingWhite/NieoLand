use super::super::{initialize, load_cards, save_to};
use super::*;
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read},
    net::TcpListener,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
};

#[derive(Default)]
struct State {
    notes: BTreeMap<i64, Value>,
    adds: usize,
    updates: usize,
    fail_add: bool,
    drop_update: bool,
    fail_update: Option<i64>,
}
struct Mock {
    endpoint: String,
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Mock {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let state = Arc::new(Mutex::new(State::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let shared = state.clone();
        let stopped = stop.clone();
        let worker = thread::spawn(move || {
            while !stopped.load(Ordering::Relaxed) {
                let Ok((socket, _)) = listener.accept() else {
                    thread::sleep(Duration::from_millis(2));
                    continue;
                };
                socket.set_nonblocking(false).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut reader = BufReader::new(socket);
                let mut line = String::new();
                let mut length = 0;
                reader.read_line(&mut line).unwrap();
                loop {
                    line.clear();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut bytes = vec![0; length];
                reader.read_exact(&mut bytes).unwrap();
                let request: Value = serde_json::from_slice(&bytes).unwrap();
                let mut state = shared.lock().unwrap();
                let params = &request["params"];
                let outcome: std::result::Result<Value, String> = (|| {
                    Ok(match request["action"].as_str().unwrap() {
                        "version" => json!(6),
                        "modelNames" => json!([MODEL_NAME, LEGACY_MODEL_NAME]),
                        "createDeck" => json!(1),
                        "findNotes" => {
                            let query = params["query"].as_str().unwrap();
                            json!(state
                                .notes
                                .iter()
                                .filter(|(_, note)| !query.starts_with("tag:")
                                    || note["tags"]
                                        .as_array()
                                        .unwrap()
                                        .iter()
                                        .any(|t| t.as_str() == Some(&query[4..])))
                                .map(|(id, _)| *id)
                                .collect::<Vec<_>>())
                        }
                        "notesInfo" => json!(params["notes"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .filter_map(|id| state.notes.get(&id.as_i64().unwrap()).cloned())
                            .collect::<Vec<_>>()),
                        "addNote" => {
                            if state.fail_add {
                                return Err("cannot create note because it is a duplicate".into());
                            }
                            assert_eq!(params["note"]["options"]["allowDuplicate"], true);
                            let id = state.notes.keys().next_back().copied().unwrap_or(1000) + 1;
                            let note = &params["note"];
                            let fields: Map<String, Value> = note["fields"]
                                .as_object()
                                .unwrap()
                                .iter()
                                .map(|(k, v)| (k.clone(), json!({"value":v})))
                                .collect();
                            state.notes.insert(id,json!({"noteId":id,"modelName":note["modelName"],"fields":fields,"tags":note["tags"]}));
                            state.adds += 1;
                            json!(id)
                        }
                        "updateNoteFields" => {
                            let id = params["note"]["id"].as_i64().unwrap();
                            if state.fail_update == Some(id) {
                                return Err("editor locked".into());
                            }
                            if !state.drop_update {
                                for (name, value) in params["note"]["fields"].as_object().unwrap() {
                                    state.notes.get_mut(&id).unwrap()["fields"][name] =
                                        json!({"value":value});
                                }
                            }
                            state.updates += 1;
                            Value::Null
                        }
                        "addTags" => {
                            for id in params["notes"].as_array().unwrap() {
                                let tags = state.notes.get_mut(&id.as_i64().unwrap()).unwrap()
                                    ["tags"]
                                    .as_array_mut()
                                    .unwrap();
                                for tag in params["tags"].as_str().unwrap().split_whitespace() {
                                    if !tags.iter().any(|v| v == tag) {
                                        tags.push(json!(tag));
                                    }
                                }
                            }
                            Value::Null
                        }
                        "removeTags" => {
                            let stale: Vec<_> = params["tags"]
                                .as_str()
                                .unwrap()
                                .split_whitespace()
                                .collect();
                            for id in params["notes"].as_array().unwrap() {
                                state.notes.get_mut(&id.as_i64().unwrap()).unwrap()["tags"]
                                    .as_array_mut()
                                    .unwrap()
                                    .retain(|tag| !stale.iter().any(|old| tag == old));
                            }
                            Value::Null
                        }
                        "storeMediaFile" => params["filename"].clone(),
                        action => panic!("unexpected action {action}"),
                    })
                })();
                drop(state);
                let body = match outcome {
                    Ok(result) => json!({"result":result,"error":null}),
                    Err(error) => json!({"result":null,"error":error}),
                }
                .to_string();
                let socket = reader.get_mut();
                write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",body.len(),body).unwrap();
                socket.flush().unwrap();
            }
        });
        Self {
            endpoint,
            state,
            stop,
            worker: Some(worker),
        }
    }
    fn config(&self) -> LearnSettings {
        let mut c = LearnSettings::default();
        c.ankiconnect_url = self.endpoint.clone();
        c
    }
}
impl Drop for Mock {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let result = self.worker.take().unwrap().join();
        if !thread::panicking() {
            result.unwrap();
        }
    }
}
fn database() -> Connection {
    let mut db = Connection::open_in_memory().unwrap();
    initialize(&mut db).unwrap();
    db
}

#[test]
fn disabled_or_cancelled_sync_does_not_contact_anki_and_setting_roundtrips() {
    let config: LearnSettings = serde_json::from_str("{\"auto_sync\":true}").unwrap();
    assert!(!config.anki_enabled);
    assert!(push(&config, &[], false, &AtomicBool::new(false))
        .unwrap()
        .is_none());
    let mut enabled = config;
    enabled.anki_enabled = true;
    let restored: LearnSettings =
        serde_json::from_str(&serde_json::to_string(&enabled).unwrap()).unwrap();
    assert!(restored.anki_enabled && restored.auto_sync);
    let db = database();
    assert!(
        push_to_cancellable(&db, &restored, &[], false, &AtomicBool::new(true))
            .unwrap()
            .is_none()
    );
}
fn add(db: &mut Connection, word: &str, language: &str) -> Card {
    let card = Card {
        word: word.into(),
        language: language.into(),
        meaning: "meaning".into(),
        sentence: "context".into(),
        ..Default::default()
    };
    let id = save_to(db, &card).unwrap();
    load_cards(db)
        .unwrap()
        .into_iter()
        .find(|c| c.id == id)
        .unwrap()
}
fn legacy_note(id: i64, word: &str, sentence: &str) -> Value {
    json!({"noteId":id,"modelName":LEGACY_MODEL_NAME,"fields":FIELDS.into_iter().map(|key|(key.to_owned(),json!({"value":match key {"Word"=>word,"Sentence"=>sentence,_=>"old"}}))).collect::<Map<String,Value>>(),"tags":["译声"]})
}

#[test]
fn new_update_and_repeat_sync_use_one_note_and_keep_languages_separate() {
    let mut db = database();
    let first = add(&mut db, "memory", "en");
    let zh = add(&mut db, "猫", "zh");
    let ja = add(&mut db, "猫", "ja");
    let server = Mock::new();
    push_to(&db, &server.config(), &[first, zh, ja], false).unwrap();
    assert_eq!(server.state.lock().unwrap().adds, 3);
    let mut first = load_cards(&db)
        .unwrap()
        .into_iter()
        .find(|c| c.word == "memory")
        .unwrap();
    let id = first.anki_note_id.unwrap();
    first.meaning = "<script>literal & text</script>".into();
    first.word = "memories".into();
    first.language = "ja".into();
    first.sentence = "new context".into();
    save_to(&mut db, &first).unwrap();
    let current = load_cards(&db).unwrap();
    push_to(&db, &server.config(), &current, false).unwrap();
    push_to(&db, &server.config(), &load_cards(&db).unwrap(), false).unwrap();
    let state = server.state.lock().unwrap();
    assert_eq!(state.adds, 3);
    assert_eq!(state.updates, 1);
    assert_eq!(state.notes[&id]["fields"]["Word"]["value"], "memories");
    let tags = state.notes[&id]["tags"].as_array().unwrap();
    assert!(tags.contains(&json!("nieoland::language::ja")));
    assert!(!tags.contains(&json!("nieoland::language::en")));
    assert_eq!(
        state.notes[&id]["fields"]["Meaning"]["value"],
        "&lt;script&gt;literal &amp; text&lt;/script&gt;"
    );
    drop(state);
    assert!(load_cards(&db)
        .unwrap()
        .iter()
        .all(|c| c.exported == 2 && !c.modified && c.sync_error.is_empty()));
}

#[test]
fn legacy_updates_use_the_original_context_and_ambiguous_notes_are_not_overwritten() {
    let mut db = database();
    let original = add(&mut db, "memory", "en");
    db.execute(
        "UPDATE cards SET exported=2,legacy_model=1 WHERE id=?1",
        [original.id],
    )
    .unwrap();
    let mut edited = load_cards(&db).unwrap().remove(0);
    edited.word = "memories".into();
    save_to(&mut db, &edited).unwrap();
    let current = load_cards(&db).unwrap();
    let server = Mock::new();
    server
        .state
        .lock()
        .unwrap()
        .notes
        .insert(42, legacy_note(42, "memory", "context"));
    server
        .state
        .lock()
        .unwrap()
        .notes
        .insert(43, legacy_note(43, "memory", "context"));
    let result = push_to(&db, &server.config(), &current, false)
        .unwrap()
        .unwrap();
    assert!(result.contains("失败 1"));
    assert_eq!(server.state.lock().unwrap().updates, 0);
    assert!(load_cards(&db).unwrap()[0].modified);
    server.state.lock().unwrap().notes.remove(&43);
    push_to(&db, &server.config(), &load_cards(&db).unwrap(), false).unwrap();
    let current = load_cards(&db).unwrap().remove(0);
    assert_eq!(current.anki_note_id, Some(42));
    assert!(!current.modified);
    assert!(current.export_baseline.is_empty());
    assert_eq!(server.state.lock().unwrap().adds, 0);
}

#[test]
fn duplicate_errors_and_readback_mismatches_remain_retryable_failures() {
    let mut db = database();
    let first = add(&mut db, "memory", "en");
    let server = Mock::new();
    server.state.lock().unwrap().fail_add = true;
    push_to(&db, &server.config(), &[first], false).unwrap();
    let current = load_cards(&db).unwrap().remove(0);
    assert_eq!(current.exported, 0);
    assert!(current.sync_error.contains("duplicate"));
    server.state.lock().unwrap().fail_add = false;
    push_to(&db, &server.config(), &[current], false).unwrap();
    let mut current = load_cards(&db).unwrap().remove(0);
    current.meaning = "changed".into();
    save_to(&mut db, &current).unwrap();
    server.state.lock().unwrap().drop_update = true;
    push_to(&db, &server.config(), &load_cards(&db).unwrap(), false).unwrap();
    let failed = load_cards(&db).unwrap().remove(0);
    assert!(failed.modified && !failed.sync_error.is_empty());
    server.state.lock().unwrap().drop_update = false;
    push_to(&db, &server.config(), &[failed], false).unwrap();
    assert!(load_cards(&db).unwrap()[0].sync_error.is_empty());
    assert_eq!(server.state.lock().unwrap().adds, 1);
}

#[test]
fn a_stale_sync_or_export_cannot_acknowledge_a_new_revision_and_review_is_local() {
    let mut db = database();
    let snapshot = add(&mut db, "memory", "en");
    let mut edit = snapshot.clone();
    edit.meaning = "new".into();
    save_to(&mut db, &edit).unwrap();
    super::super::acknowledge(&db, &snapshot, "http://local", 42).unwrap();
    let current = load_cards(&db).unwrap().remove(0);
    assert!(current.modified);
    assert_eq!(current.meaning, "new");
    super::super::mark_exported(&db, &[snapshot]).unwrap();
    assert!(load_cards(&db).unwrap()[0].modified);
    super::super::review_in(&db, current.id, true).unwrap();
    let reviewed = load_cards(&db).unwrap().remove(0);
    assert!(reviewed.mastered && reviewed.reviewed_at > 0);
    assert_eq!(reviewed.revision, current.revision);
    assert_eq!(reviewed.modified, current.modified);
}

#[test]
fn offline_guids_survive_word_changes_and_keep_legacy_model_identity() {
    let mut db = database();
    let old = add(&mut db, "猫", "ja");
    let guid = old.export_guid.clone();
    let mut changed = old.clone();
    changed.word = "ねこ".into();
    save_to(&mut db, &changed).unwrap();
    let changed = load_cards(&db).unwrap().remove(0);
    let archive = collection("多语言", &[changed]).unwrap();
    let exported: String = archive
        .query_row("SELECT guid FROM notes", [], |r| r.get(0))
        .unwrap();
    assert_eq!(exported, guid);
    let legacy = Card {
        export_guid: original_guid("old", "context"),
        legacy_model: true,
        ..old
    };
    let archive = collection("多语言", &[legacy]).unwrap();
    let model: i64 = archive
        .query_row("SELECT mid FROM notes", [], |r| r.get(0))
        .unwrap();
    assert_eq!(model, LEGACY_MODEL_ID);
}
#[test]
fn partial_sync_keeps_the_failed_note_pending_and_can_retry_without_duplicates() {
    let mut db = database();
    add(&mut db, "first", "en");
    add(&mut db, "second", "en");
    let server = Mock::new();
    push_to(&db, &server.config(), &load_cards(&db).unwrap(), false).unwrap();
    let mut cards = load_cards(&db).unwrap();
    let blocked = cards[0].anki_note_id.unwrap();
    for card in &mut cards {
        card.meaning = "edited".into();
        save_to(&mut db, card).unwrap();
    }
    server.state.lock().unwrap().fail_update = Some(blocked);
    let result = push_to(&db, &server.config(), &load_cards(&db).unwrap(), false)
        .unwrap()
        .unwrap();
    assert!(result.contains("失败 1"));
    let cards = load_cards(&db).unwrap();
    assert_eq!(cards.iter().filter(|c| !c.sync_error.is_empty()).count(), 1);
    assert_eq!(cards.iter().filter(|c| c.modified).count(), 1);
    server.state.lock().unwrap().fail_update = None;
    push_to(&db, &server.config(), &cards, false).unwrap();
    assert_eq!(server.state.lock().unwrap().adds, 2);
    assert!(load_cards(&db)
        .unwrap()
        .iter()
        .all(|c| !c.modified && c.sync_error.is_empty()));
}

#[test]
fn reused_note_ids_cannot_overwrite_unrelated_profile_notes() {
    let mut db = database();
    let card = add(&mut db, "memory", "en");
    let server = Mock::new();
    db.execute(
        "UPDATE cards SET exported=2,anki_note_id=42,anki_endpoint=?1 WHERE id=?2",
        params![server.endpoint, card.id],
    )
    .unwrap();
    server
        .state
        .lock()
        .unwrap()
        .notes
        .insert(42, legacy_note(42, "unrelated", "other context"));
    push_to(&db, &server.config(), &load_cards(&db).unwrap(), false).unwrap();
    let state = server.state.lock().unwrap();
    assert_eq!(state.notes[&42]["fields"]["Word"]["value"], "unrelated");
    assert_eq!(state.updates, 0);
    assert_eq!(state.adds, 1);
    drop(state);
    assert_ne!(load_cards(&db).unwrap()[0].anki_note_id, Some(42));
}

#[test]
fn mastery_edits_do_not_dirty_anki_or_change_the_payload_revision() {
    let mut db = database();
    let card = add(&mut db, "memory", "en");
    super::super::acknowledge(&db, &card, "local", 1).unwrap();
    let mut current = load_cards(&db).unwrap().remove(0);
    let revision = current.revision;
    current.mastered = true;
    save_to(&mut db, &current).unwrap();
    let current = load_cards(&db).unwrap().remove(0);
    assert!(current.mastered);
    assert!(!current.modified);
    assert_eq!(current.revision, revision);
    assert!(current.export_baseline.is_empty());
    let initial = Card {
        word: "new".into(),
        meaning: "new meaning".into(),
        language: "en".into(),
        mastered: true,
        ..Default::default()
    };
    let id = save_to(&mut db, &initial).unwrap();
    assert!(
        load_cards(&db)
            .unwrap()
            .iter()
            .find(|c| c.id == id)
            .unwrap()
            .mastered
    );
}
