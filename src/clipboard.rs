use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf};

#[derive(Clone, PartialEq, Deserialize, Serialize)]
pub enum Entry {
    Text(String),
    Files(Vec<PathBuf>),
    Image {
        file: String,
        width: usize,
        height: usize,
    },
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Category {
    #[default]
    All,
    Text,
    Media,
    Links,
    Files,
    Shelf,
}

impl Category {
    pub const ALL: [Self; 6] = [
        Self::All,
        Self::Text,
        Self::Media,
        Self::Links,
        Self::Files,
        Self::Shelf,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "全部",
            Self::Text => "文本",
            Self::Media => "媒体",
            Self::Links => "链接",
            Self::Files => "文件",
            Self::Shelf => "置物架",
        }
    }

    pub fn matches(self, entry: &Entry) -> bool {
        self == Self::All || self == entry.category()
    }

    pub fn matches_item(self, item: &Item) -> bool {
        if self == Self::Shelf {
            item.shelved
        } else {
            self.matches(&item.content)
        }
    }
}

impl Entry {
    pub fn category(&self) -> Category {
        match self {
            Self::Image { .. } => Category::Media,
            Self::Files(paths) if !paths.is_empty() && paths.iter().all(|path| is_media(path)) => {
                Category::Media
            }
            Self::Files(_) => Category::Files,
            Self::Text(text) => {
                let mut parts = text.split_whitespace().peekable();
                if parts.peek().is_some() && parts.all(|part| link_target(part).is_some()) {
                    Category::Links
                } else {
                    Category::Text
                }
            }
        }
    }
}

pub fn link_target(text: &str) -> Option<String> {
    let normalized = if text.to_ascii_lowercase().starts_with("www.") {
        format!("https://{text}")
    } else {
        text.to_owned()
    };
    let url = url::Url::parse(&normalized).ok()?;
    let supported = match url.scheme() {
        "http" | "https" | "ftp" | "ftps" => url.host_str().is_some(),
        "mailto" => url.path().contains('@'),
        _ => false,
    };
    supported.then(|| url.to_string())
}

fn is_media(path: &std::path::Path) -> bool {
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    matches!(
        extension.as_str(),
        "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "webp"
            | "bmp"
            | "tif"
            | "tiff"
            | "svg"
            | "ico"
            | "avif"
            | "heic"
            | "mp4"
            | "mkv"
            | "mov"
            | "avi"
            | "webm"
            | "m4v"
            | "mpeg"
            | "mpg"
            | "mp3"
            | "wav"
            | "flac"
            | "ogg"
            | "m4a"
            | "aac"
            | "wma"
            | "opus"
            | "mid"
            | "midi"
    )
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Item {
    pub id: u64,
    pub pinned: bool,
    pub time: String,
    pub content: Entry,
    #[serde(default)]
    pub shelved: bool,
}

fn directory() -> PathBuf {
    crate::settings::data_dir().join("clipboard")
}

pub fn read() -> Vec<Item> {
    let mut items = read_history();
    items.sort_by_key(|item| !item.pinned);
    items
}

fn read_history() -> Vec<Item> {
    let Ok(data) = fs::read(directory().join("history.json")) else {
        return Vec::new();
    };
    serde_json::from_slice(&data).unwrap_or_else(|_| {
        serde_json::from_slice::<Vec<Entry>>(&data)
            .unwrap_or_default()
            .into_iter()
            .enumerate()
            .map(|(i, content)| Item {
                id: i as u64,
                pinned: false,
                time: String::new(),
                content,
                shelved: false,
            })
            .collect()
    })
}

fn edit(f: impl FnOnce(&mut Vec<Item>) -> Option<Vec<Item>>) -> bool {
    let folder = directory();
    if fs::create_dir_all(&folder).is_err() {
        return false;
    }
    let Ok(lock) = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(folder.join("history.lock"))
    else {
        return false;
    };
    if lock.lock().is_err() {
        return false;
    }
    let mut items = read_history();
    let Some(deleted) = f(&mut items) else {
        return false;
    };
    let Ok(data) = serde_json::to_vec(&items) else {
        return false;
    };
    let tmp = folder.join("history.tmp");
    if fs::write(&tmp, data).is_ok() && fs::rename(&tmp, folder.join("history.json")).is_ok() {
        delete(deleted);
        true
    } else {
        false
    }
}

fn delete(items: Vec<Item>) {
    for item in items {
        if let Entry::Image { file, .. } = item.content {
            if let Some(path) = image_path(&file) {
                let _ = fs::remove_file(path);
            }
        }
    }
}

pub fn clear() {
    edit(|items| {
        Some(
            items
                .extract_if(.., |item| !item.pinned && !item.shelved)
                .collect(),
        )
    });
}

pub fn clear_shelf() {
    edit(|items| {
        Some(
            items
                .extract_if(.., |item| !item.pinned && item.shelved)
                .collect(),
        )
    });
}

pub fn pin(id: u64, pinned: bool) {
    edit(|items| {
        if let Some(item) = items.iter_mut().find(|item| item.id == id) {
            item.pinned = pinned;
        }
        Some(trim(items))
    });
}

pub fn remove(id: u64) {
    edit(|items| Some(items.extract_if(.., |item| item.id == id).collect()));
}

fn trim(items: &mut Vec<Item>) -> Vec<Item> {
    let mut recent = 0;
    items
        .extract_if(.., |item| {
            if item.pinned || item.shelved {
                return false;
            }
            recent += 1;
            recent > 10
        })
        .collect()
}

pub fn image_path(file: &str) -> Option<PathBuf> {
    if !file.is_empty() && file.bytes().all(|c| c.is_ascii_digit() || c == b'-') {
        Some(directory().join(format!("{file}.png")))
    } else {
        None
    }
}

fn read_current() -> Option<Entry> {
    let mut clip = arboard::Clipboard::new().ok()?;
    if let Ok(paths) = clip.get().file_list() {
        if !paths.is_empty() {
            // Keep file references, never copy or delete the original file contents.
            if paths.len() > 256
                || paths
                    .iter()
                    .map(|path| path.as_os_str().len())
                    .sum::<usize>()
                    > 262_144
            {
                return None;
            }
            return Some(Entry::Files(paths));
        }
    }
    if let Ok(mut text) = clip.get_text() {
        if text.trim().is_empty() {
            return None;
        }
        if text.len() > 262_144 {
            let n = text.floor_char_boundary(262_144);
            text.truncate(n);
        }
        return Some(Entry::Text(text));
    }
    let data = clip.get_image().ok()?;
    if data.width.saturating_mul(data.height) > 4_194_304 {
        return None;
    }
    store_image(data.width, data.height, &data.bytes)
}

fn store_image(width: usize, height: usize, bytes: &[u8]) -> Option<Entry> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hash = DefaultHasher::new();
    (width, height, bytes).hash(&mut hash);
    let file = hash.finish().to_string();
    let path = image_path(&file)?;
    fs::create_dir_all(directory()).ok()?;
    if !path.is_file() {
        image::save_buffer(
            path,
            bytes,
            width as u32,
            height as u32,
            image::ColorType::Rgba8,
        )
        .ok()?;
    }
    Some(Entry::Image {
        file,
        width,
        height,
    })
}

pub fn image_entry(bytes: &[u8]) -> Option<Entry> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().ok()?.into_rgba8();
    if image.width() as usize * image.height() as usize > 16_777_216 {
        return None;
    }
    store_image(
        image.width() as usize,
        image.height() as usize,
        image.as_raw(),
    )
}

fn upsert(items: &mut Vec<Item>, entry: Entry, shelved: bool) {
    let duplicate = items.iter().position(|item| item.content == entry);
    let mut item = if let Some(index) = duplicate {
        items.remove(index)
    } else {
        use std::time::{SystemTime, UNIX_EPOCH};
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_micros() as u64;
        let id = now.max(
            items
                .iter()
                .map(|item| item.id)
                .max()
                .unwrap_or_default()
                .saturating_add(1),
        );
        Item {
            id,
            pinned: false,
            time: String::new(),
            content: entry,
            shelved: false,
        }
    };
    item.time = crate::services::time_text();
    item.shelved |= shelved;
    items.insert(0, item);
}

pub fn remember() {
    edit(|items| {
        upsert(items, read_current()?, false);
        Some(trim(items))
    });
}

pub fn shelve(entries: Vec<Entry>) -> usize {
    let count = entries.len();
    if count == 0 {
        return 0;
    }
    if edit(|items| {
        for entry in entries {
            upsert(items, entry, true);
        }
        Some(trim(items))
    }) {
        count
    } else {
        0
    }
}

pub fn copy(entry: &Entry) -> bool {
    let Ok(mut clip) = arboard::Clipboard::new() else {
        return false;
    };
    match entry {
        Entry::Text(text) => clip.set_text(text).is_ok(),
        Entry::Files(paths) => clip.set().file_list(paths).is_ok(),
        Entry::Image { file, .. } => {
            let Some(image) = image_path(file)
                .and_then(|path| image::open(path).ok())
                .map(|image| image.into_rgba8())
            else {
                return false;
            };
            let (width, height) = image.dimensions();
            clip.set_image(arboard::ImageData {
                width: width as usize,
                height: height as usize,
                bytes: image.into_raw().into(),
            })
            .is_ok()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shelf_survives_history_trimming_and_copying_again_without_duplicate_records() {
        let mut items = Vec::new();
        upsert(&mut items, Entry::Text("置物".into()), true);
        let id = items[0].id;
        for i in 0..20 {
            upsert(&mut items, Entry::Text(format!("记录{i}")), false);
        }
        let removed = trim(&mut items);
        assert_eq!(removed.len(), 10);
        assert_eq!(items.len(), 11);
        upsert(&mut items, Entry::Text("置物".into()), false);
        assert_eq!(items[0].id, id);
        assert!(items[0].shelved);
        assert!(Category::Shelf.matches_item(&items[0]));
        assert!(Category::All.matches_item(&items[0]));
        let restored: Vec<Item> =
            serde_json::from_str(&serde_json::to_string(&items).unwrap()).unwrap();
        assert!(restored[0].shelved);
    }

    #[test]
    fn urls_are_links_but_prose_and_windows_paths_stay_text() {
        for text in [
            "https://example.com/a?q=中文",
            "WWW.example.com",
            "https://a.example\nhttp://b.example",
            "mailto:name@example.com",
        ] {
            assert!(
                Entry::Text(text.into()).category() == Category::Links,
                "{text}"
            );
        }
        for text in [
            "hello",
            "read https://example.com",
            r"C:\Users\user\report.txt",
            "name@example.com",
            "   ",
        ] {
            assert!(
                Entry::Text(text.into()).category() == Category::Text,
                "{text}"
            );
        }
    }

    #[test]
    fn media_file_extensions_and_mixed_file_batches_are_classified_without_reading_files() {
        let media = Entry::Files(vec![
            PathBuf::from("/not-present/PHOTO.PNG"),
            PathBuf::from("/not-present/song.FLAC"),
            PathBuf::from("/not-present/video.mp4"),
        ]);
        assert!(Category::Media.matches(&media));
        assert!(!Category::Files.matches(&media));
        assert!(Category::All.matches(&media));
        for paths in [
            vec!["document.pdf"],
            vec!["video.mp4.zip"],
            vec!["photo.jpg", "notes.txt"],
            vec!["folder"],
        ] {
            assert!(
                Entry::Files(paths.into_iter().map(PathBuf::from).collect()).category()
                    == Category::Files
            );
        }
        assert!(
            Entry::Image {
                file: "123".into(),
                width: 10,
                height: 20
            }
            .category()
                == Category::Media
        );
    }

    #[test]
    fn old_records_remain_readable_and_file_lists_round_trip_without_losing_metadata() {
        let old: Vec<Item> = serde_json::from_str(r#"[{"id":7,"pinned":true,"time":"12:00","content":{"Text":"https://example.com"}},{"id":8,"pinned":false,"time":"12:01","content":{"Image":{"file":"123","width":10,"height":20}}}]"#).unwrap();
        assert!(old[0].content.category() == Category::Links);
        assert!(old[0].pinned);
        assert!(old[1].content.category() == Category::Media);
        let item = Item {
            id: 99,
            pinned: true,
            time: "13:00".into(),
            content: Entry::Files(vec![PathBuf::from(r"C:\测试\文档.txt")]),
            shelved: false,
        };
        let restored: Item = serde_json::from_str(&serde_json::to_string(&item).unwrap()).unwrap();
        assert!(restored.content == item.content);
        assert_eq!(restored.id, item.id);
        assert_eq!(restored.time, item.time);
        assert!(restored.pinned);
    }
}
