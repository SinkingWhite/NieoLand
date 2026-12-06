use super::model::*;
use sha1::{Digest, Sha1};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

pub const MAX_IMAGE: usize = 16 * 1024 * 1024;
const MAX_PACKAGE: usize = 20 * 1024 * 1024;
const MAX_TOTAL: usize = 64 * 1024 * 1024;
const MAX_JSON: usize = 256 * 1024;

#[derive(Clone)]
pub struct Prepared {
    pub document: Document,
    pub assets: BTreeMap<String, Vec<u8>>,
}

pub fn root() -> PathBuf {
    crate::settings::data_dir().join("themes")
}

fn safe_relative(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 240
        && name.split('/').all(|part| {
            let stem = part.split('.').next().unwrap_or("").to_ascii_uppercase();
            !part.is_empty()
                && part != "."
                && part != ".."
                && !part.ends_with(['.', ' '])
                && !part
                    .chars()
                    .any(|c| c.is_control() || "\\:<>\"|?*".contains(c))
                && !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CLOCK$")
                && !(stem.len() == 4
                    && (stem.starts_with("COM") || stem.starts_with("LPT"))
                    && stem.as_bytes()[3].is_ascii_digit())
        })
}

pub fn safe_asset_path(name: &str) -> bool {
    safe_relative(name) && (name.starts_with("assets/") || name.starts_with("user-assets/"))
}

pub fn asset_path(base: &Path, name: &str) -> Result<PathBuf> {
    if !safe_asset_path(name) {
        return Err("素材路径无效".into());
    }
    Ok(base.join(name))
}

fn ordinary_path(base: &Path, relative: &str) -> Result<PathBuf> {
    if !safe_relative(relative) {
        return Err("文件路径无效".into());
    }
    let mut path = base.to_path_buf();
    // Also reject a replaced theme root, not just symlinks inside it.
    if fs::symlink_metadata(&path).is_ok_and(|m| is_link(&m)) {
        return Err("主题目录不能是链接".into());
    }
    for part in relative.split('/') {
        path.push(part);
        if fs::symlink_metadata(&path).is_ok_and(|m| is_link(&m)) {
            return Err("主题文件不能是链接".into());
        }
    }
    Ok(path)
}

fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

fn limited_read(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let file = fs::File::open(path).map_err(|_| "无法读取主题文件")?;
    if file.metadata().map_err(|_| "无法读取主题文件大小")?.len() > limit as u64 {
        return Err("主题文件超过大小限制".into());
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "读取主题文件失败")?;
    if bytes.len() > limit {
        return Err("主题文件超过大小限制".into());
    }
    Ok(bytes)
}

pub fn read_asset(path: &Path) -> Result<Vec<u8>> {
    // Paths supplied by the renderer are always under themes/.
    let base = root();
    let relative = path
        .strip_prefix(&base)
        .map_err(|_| "素材不在主题目录内")?
        .to_str()
        .ok_or("素材路径无效")?
        .replace('\\', "/");
    let path = ordinary_path(&base, &relative)?;
    limited_read(&path, MAX_IMAGE)
}

pub fn prepare(path: &Path) -> Result<Prepared> {
    prepare_bytes(&limited_read(path, MAX_PACKAGE)?)
}

fn prepare_bytes(bytes: &[u8]) -> Result<Prepared> {
    if bytes.len() > MAX_PACKAGE {
        return Err("主题包超过 20 MiB".into());
    }
    let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(|_| "主题包不是有效 ZIP")?;
    if zip.len() > 32 {
        return Err("主题包条目超过 32 项".into());
    }
    let mut names = HashSet::new();
    let mut files = BTreeMap::new();
    let mut total = 0;
    for index in 0..zip.len() {
        let mut file = zip.by_index(index).map_err(|_| "主题包损坏或已加密")?;
        let name = file
            .name()
            .map_err(|_| "主题包文件名编码无效")?
            .into_owned();
        let checked = name.strip_suffix('/').unwrap_or(&name);
        if !safe_relative(checked)
            || !names.insert(checked.to_lowercase())
            || file.is_symlink()
            || file.encrypted()
            || !matches!(
                file.compression(),
                CompressionMethod::Stored | CompressionMethod::Deflated
            )
        {
            return Err("主题包包含不安全路径、重复文件或不支持的条目".into());
        }
        if file.is_dir() {
            continue;
        }
        if file
            .unix_mode()
            .is_some_and(|mode| mode & 0o170000 != 0 && mode & 0o170000 != 0o100000)
        {
            return Err("主题包只能包含普通文件".into());
        }
        let limit = if name == "theme.json" {
            MAX_JSON
        } else {
            MAX_IMAGE
        };
        if name != "theme.json" && name != "preview.png" && !name.starts_with("assets/") {
            return Err("主题包只能包含 theme.json、preview.png 与 assets/ 素材".into());
        }
        if file.size() > limit as u64 {
            return Err("主题包内文件超过大小限制".into());
        }
        let mut data = Vec::new();
        (&mut file)
            .take(limit as u64 + 1)
            .read_to_end(&mut data)
            .map_err(|_| "主题包读取或 CRC 校验失败")?;
        total += data.len();
        if data.len() > limit || total > MAX_TOTAL {
            return Err("主题包解压数据超过限制".into());
        }
        files.insert(name, data);
    }
    let json = files.remove("theme.json").ok_or("主题包缺少 theme.json")?;
    let document: Document =
        serde_json::from_slice(&json).map_err(|_| "主题配置 JSON 或颜色格式无效")?;
    document.validate()?;
    for (name, data) in &files {
        super::assets::decode(data).map_err(|error| format!("素材 {name}：{error}"))?;
    }
    for variant in [&document.variants.light, &document.variants.dark]
        .into_iter()
        .flatten()
    {
        if let Some(background) = &variant.background {
            if background.kind == BackgroundKind::Image && !files.contains_key(&background.asset) {
                return Err("主题包缺少引用的背景图片".into());
            }
        }
    }
    Ok(Prepared {
        document,
        assets: files,
    })
}

pub fn list() -> Vec<Installed> {
    list_at(&root())
}

fn list_at(base: &Path) -> Vec<Installed> {
    let mut themes: Vec<_> = fs::read_dir(base)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let key = entry.file_name().into_string().ok()?;
            if !safe_key(&key) {
                return None;
            }
            let path = ordinary_path(base, &format!("{key}/theme.json")).ok()?;
            let bytes = limited_read(&path, MAX_JSON).ok()?;
            let document: Document = serde_json::from_slice(&bytes).ok()?;
            document.validate().ok()?;
            Some(Installed { key, document })
        })
        .collect();
    themes.sort_by(|a, b| a.document.name.cmp(&b.document.name));
    themes
}

pub fn install(prepared: &Prepared) -> Result<Installed> {
    install_at(&root(), prepared)
}

pub fn identity(prepared: &Prepared) -> Result<Installed> {
    prepared.document.validate()?;
    let json = serde_json::to_vec_pretty(&prepared.document).map_err(|_| "主题序列化失败")?;
    let mut hash = Sha1::new();
    hash.update(&json);
    for (name, data) in &prepared.assets {
        if name != "preview.png" && (!safe_asset_path(name) || !name.starts_with("assets/")) {
            return Err("素材路径无效".into());
        }
        hash.update((name.len() as u64).to_le_bytes());
        hash.update(name.as_bytes());
        hash.update((data.len() as u64).to_le_bytes());
        hash.update(data);
    }
    Ok(Installed {
        key: format!("{:x}", hash.finalize()),
        document: prepared.document.clone(),
    })
}

fn install_at(base: &Path, prepared: &Prepared) -> Result<Installed> {
    let installed = identity(prepared)?;
    let key = &installed.key;
    let json = serde_json::to_vec_pretty(&prepared.document).map_err(|_| "主题序列化失败")?;
    fs::create_dir_all(base).map_err(|_| "无法创建主题目录")?;
    let destination = ordinary_path(base, key)?;
    if destination.exists() {
        // Immutable content-addressed directories are safe to reuse only intact.
        if limited_read(
            &ordinary_path(base, &format!("{key}/theme.json"))?,
            MAX_JSON,
        )? != json
        {
            return Err("已安装主题损坏，请先移走该主题目录再重新导入".into());
        }
        for (name, bytes) in &prepared.assets {
            if limited_read(&ordinary_path(base, &format!("{key}/{name}"))?, MAX_IMAGE)? != *bytes {
                return Err("已安装主题素材损坏，未替换当前主题".into());
            }
        }
    } else {
        let temporary = base.join(format!(".install-{}", stamp()));
        fs::create_dir(&temporary).map_err(|_| "无法准备主题安装目录")?;
        let result = (|| -> Result<()> {
            fs::write(temporary.join("theme.json"), json).map_err(|_| "写入主题失败")?;
            for (name, bytes) in &prepared.assets {
                let path = temporary.join(name);
                fs::create_dir_all(path.parent().ok_or("素材目录无效")?)
                    .map_err(|_| "创建素材目录失败")?;
                fs::write(path, bytes).map_err(|_| "写入主题素材失败")?;
            }
            fs::rename(&temporary, &destination).map_err(|_| "安装主题失败")?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_dir_all(&temporary);
        }
        result?;
    }
    Ok(installed)
}

pub fn load_image(path: &Path) -> Result<(String, Vec<u8>)> {
    let bytes = limited_read(path, MAX_IMAGE)?;
    super::assets::decode(&bytes)?;
    let ext = match image::guess_format(&bytes).map_err(|_| "图片格式无效")? {
        image::ImageFormat::Png => "png",
        image::ImageFormat::Jpeg => "jpg",
        image::ImageFormat::WebP => "webp",
        _ => return Err("请选择 PNG、JPEG 或静态 WebP 图片".into()),
    };
    Ok((
        format!("user-assets/{:x}.{ext}", Sha1::digest(&bytes)),
        bytes,
    ))
}

pub fn export(path: &Path, prepared: &Prepared) -> Result<()> {
    let mut bytes = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut bytes);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        writer
            .start_file("theme.json", options)
            .map_err(|_| "创建主题包失败")?;
        writer
            .write_all(&serde_json::to_vec_pretty(&prepared.document).map_err(|_| "主题配置无效")?)
            .map_err(|_| "写入主题包失败")?;
        for (name, data) in &prepared.assets {
            writer
                .start_file(name, options)
                .map_err(|_| "创建素材条目失败")?;
            writer.write_all(data).map_err(|_| "写入主题素材失败")?;
        }
        writer.finish().map_err(|_| "完成主题包失败")?;
    }
    // Apply the same validation and limits to our own exports.
    prepare_bytes(bytes.get_ref())?;
    atomic_write(path, bytes.get_ref())
}

pub fn collect(
    appearance: &Appearance,
    legacy: &str,
    pending: &BTreeMap<String, Vec<u8>>,
) -> Result<Prepared> {
    let mut document = appearance
        .selected
        .as_ref()
        .map(|theme| theme.document.clone())
        .unwrap_or_else(|| builtin_document(legacy));
    let edits = appearance.overrides.get(appearance.key(legacy));
    let mut assets = BTreeMap::new();
    for dark in [false, true] {
        let variant = if dark {
            &mut document.variants.dark
        } else {
            &mut document.variants.light
        };
        let Some(variant) = variant else {
            continue;
        };
        if let Some(edits) = edits.map(|edits| edits.variant(dark)) {
            variant.colors.extend(edits.colors.clone());
            if let Some(background) = &edits.background {
                variant.background = Some(background.clone());
            }
        }
        if let Some(background) = &mut variant.background {
            if background.kind != BackgroundKind::Image {
                continue;
            }
            let pending_key = if background.asset.starts_with("user-assets/") {
                background.asset.clone()
            } else {
                format!(
                    "{}/{}",
                    appearance
                        .selected
                        .as_ref()
                        .ok_or("背景素材缺少来源主题")?
                        .key,
                    background.asset
                )
            };
            let bytes = if let Some(bytes) = pending.get(&pending_key) {
                bytes.clone()
            } else {
                let base = if background.asset.starts_with("user-assets/") {
                    root()
                } else {
                    root().join(
                        &appearance
                            .selected
                            .as_ref()
                            .ok_or("背景素材缺少来源主题")?
                            .key,
                    )
                };
                read_asset(&asset_path(&base, &background.asset)?)?
            };
            let ext = Path::new(&background.asset)
                .extension()
                .and_then(|s| s.to_str())
                .ok_or("素材扩展名无效")?;
            let name = format!("assets/{:x}.{ext}", Sha1::digest(&bytes));
            background.asset.clone_from(&name);
            assets.insert(name, bytes);
        }
    }
    document.validate()?;
    Ok(Prepared { document, assets })
}

pub fn builtin_document(preset: &str) -> Document {
    let variant = |name: &str| Variant {
        base_preset: name.into(),
        colors: Colors::new(),
        background: None,
    };
    let (mode, variants) = match preset {
        "light" | "sky" => (
            Mode::Light,
            Variants {
                light: Some(variant(preset)),
                dark: None,
            },
        ),
        "dark" | "rouge" => (
            Mode::Dark,
            Variants {
                dark: Some(variant(preset)),
                light: None,
            },
        ),
        _ => (
            Mode::Auto,
            Variants {
                light: Some(variant("light")),
                dark: Some(variant("dark")),
            },
        ),
    };
    Document {
        format: "nieoland-theme".into(),
        schema_version: 1,
        id: format!("local.{preset}"),
        name: "我的主题".into(),
        author: String::new(),
        version: "1.0.0".into(),
        description: String::new(),
        license: String::new(),
        asset_licenses: BTreeMap::new(),
        mode,
        variants,
    }
}

/// Personal edits use the same self-contained, immutable format as imports.
pub fn personal(
    appearance: &Appearance,
    legacy: &str,
    pending: &BTreeMap<String, Vec<u8>>,
    metadata: (&str, &str, &str),
    library: &[Installed],
) -> Result<Prepared> {
    let mut prepared = collect(appearance, legacy, pending)?;
    let name = metadata.0.trim();
    if name.is_empty() {
        return Err("请填写主题名称".into());
    }
    let base = if appearance
        .selected
        .as_ref()
        .is_some_and(|theme| theme.document.name == name)
    {
        format!("{name}（副本）")
    } else {
        name.to_owned()
    };
    let mut name = base.clone();
    let mut number = 2;
    while library.iter().any(|theme| theme.document.name == name) {
        name = format!("{base}（{number}）");
        number += 1;
    }
    prepared.document.name = name;
    prepared.document.author = metadata.1.to_owned();
    prepared.document.license = metadata.2.to_owned();
    // Derive an ID from the source and edited content. It also makes migration
    // idempotent if another process loads the legacy config at the same time.
    prepared.document.id = format!("personal.{}", identity(&prepared)?.key);
    prepared.document.validate()?;
    Ok(prepared)
}

pub fn migrate_builtin_overrides(appearance: &mut Appearance, legacy: &str) -> Result<bool> {
    save_builtin_edits(appearance, legacy, &BTreeMap::new())
}

pub fn save_builtin_edits(
    appearance: &mut Appearance,
    legacy: &str,
    pending: &BTreeMap<String, Vec<u8>>,
) -> Result<bool> {
    migrate_builtin_overrides_with(appearance, legacy, pending, install)
}

fn migrate_builtin_overrides_with(
    appearance: &mut Appearance,
    legacy: &str,
    pending: &BTreeMap<String, Vec<u8>>,
    mut install_theme: impl FnMut(&Prepared) -> Result<Installed>,
) -> Result<bool> {
    let mut migrated = appearance.clone();
    let mut changed = false;
    for (preset, title) in crate::settings::THEMES {
        let Some(edits) = migrated.overrides.get(preset) else {
            continue;
        };
        if edits == &Edits::default() {
            migrated.overrides.remove(preset);
            changed = true;
            continue;
        }
        let source = Appearance {
            overrides: BTreeMap::from([(preset.to_owned(), edits.clone())]),
            ..Default::default()
        };
        let prepared = personal(
            &source,
            preset,
            pending,
            (&format!("我的主题 · {title}"), "", ""),
            &[],
        )?;
        let installed = install_theme(&prepared)?;
        if migrated.selected.is_none() && legacy == preset {
            migrated.selected = Some(installed);
        }
        migrated.overrides.remove(preset);
        changed = true;
    }
    if changed {
        *appearance = migrated;
    }
    Ok(changed)
}

fn stamp() -> String {
    format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    )
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().ok_or("保存目录无效")?;
    fs::create_dir_all(parent).map_err(|_| "创建保存目录失败")?;
    let temporary = parent.join(format!(".theme-{}.tmp", stamp()));
    let result = (|| -> std::io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result.map_err(|_| "保存主题失败，原文件已保留".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Color32;

    #[test]
    fn personal_theme_bakes_both_variants_and_pending_image_into_a_portable_snapshot() {
        let mut png = Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(4, 3)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let pending = BTreeMap::from([("user-assets/example.png".into(), png.into_inner())]);
        let mut appearance = Appearance::default();
        let edits = appearance.overrides.entry("auto".into()).or_default();
        edits
            .light
            .colors
            .insert("primary".into(), Color([20, 80, 160, 255]));
        edits
            .dark
            .colors
            .insert("button_background".into(), Color([170, 35, 80, 255]));
        edits.dark.background = Some(Background {
            kind: BackgroundKind::Image,
            asset: "user-assets/example.png".into(),
            opacity: 0.45,
            ..Default::default()
        });
        let before = appearance.clone();
        let prepared = personal(
            &appearance,
            "auto",
            &pending,
            ("夜航", "测试作者", "CC0"),
            &[],
        )
        .unwrap();
        assert_eq!(appearance, before);
        assert_eq!(prepared.document.name, "夜航");
        assert_eq!(prepared.document.author, "测试作者");
        assert!(prepared.document.id.starts_with("personal."));
        assert_eq!(prepared.assets.len(), 1);
        let baked = Appearance {
            selected: Some(identity(&prepared).unwrap()),
            ..Default::default()
        };
        for behind in [Color32::BLACK, Color32::WHITE] {
            assert_eq!(
                super::super::resolve::resolve(&appearance, "auto", behind).palette,
                super::super::resolve::resolve(&baked, "auto", behind).palette,
            );
        }
        assert!(prepared
            .document
            .variants
            .dark
            .as_ref()
            .unwrap()
            .background
            .as_ref()
            .unwrap()
            .asset
            .starts_with("assets/"));
        let temp = std::env::temp_dir().join(format!("nieoland-personal-{}.nieotheme", stamp()));
        export(&temp, &prepared).unwrap();
        let imported = prepare(&temp).unwrap();
        fs::remove_file(temp).unwrap();
        assert_eq!(identity(&prepared).unwrap(), identity(&imported).unwrap());
    }

    #[test]
    fn editing_an_import_keeps_the_original_and_uses_a_distinct_name_and_identity() {
        let mut document = builtin_document("dark");
        document.name = "海蓝".into();
        document.id = "example.ocean".into();
        let original = Prepared {
            document,
            assets: BTreeMap::new(),
        };
        let installed = identity(&original).unwrap();
        let mut appearance = Appearance {
            selected: Some(installed.clone()),
            ..Default::default()
        };
        appearance
            .overrides
            .entry(installed.key.clone())
            .or_default()
            .dark
            .colors
            .insert("primary".into(), Color([30, 180, 160, 255]));
        let copy = personal(
            &appearance,
            "dark",
            &BTreeMap::new(),
            ("海蓝", "", ""),
            std::slice::from_ref(&installed),
        )
        .unwrap();
        assert_eq!(copy.document.name, "海蓝（副本）");
        assert_ne!(copy.document.id, original.document.id);
        assert_eq!(appearance.selected, Some(installed.clone()));
        assert!(original
            .document
            .variants
            .dark
            .as_ref()
            .unwrap()
            .colors
            .is_empty());
        let library = vec![installed, identity(&copy).unwrap()];
        let next = personal(
            &appearance,
            "dark",
            &BTreeMap::new(),
            ("海蓝", "", ""),
            &library,
        )
        .unwrap();
        assert_eq!(next.document.name, "海蓝（副本）（2）");
        assert!(personal(&appearance, "dark", &BTreeMap::new(), (" ", "", ""), &[]).is_err());
    }

    #[test]
    fn migration_preserves_active_and_inactive_customizations_and_is_idempotent() {
        let mut appearance = Appearance::default();
        for preset in ["dark", "sky"] {
            let edits = appearance.overrides.entry(preset.into()).or_default();
            edits
                .variant_mut(preset == "dark")
                .colors
                .insert("primary".into(), Color([90, 120, 180, 255]));
        }
        let expected = super::super::resolve::resolve(&appearance, "dark", Color32::BLACK);
        let temp = std::env::temp_dir().join(format!("nieoland-theme-migration-{}", stamp()));
        let migrate = |appearance: &mut Appearance| {
            migrate_builtin_overrides_with(appearance, "dark", &BTreeMap::new(), |prepared| {
                install_at(&temp, prepared)
            })
        };
        assert!(migrate(&mut appearance).unwrap());
        assert!(appearance.overrides.is_empty());
        assert_eq!(list_at(&temp).len(), 2);
        assert_eq!(
            expected.palette,
            super::super::resolve::resolve(&appearance, "dark", Color32::BLACK).palette
        );
        assert!(!migrate(&mut appearance).unwrap());
        let current = appearance.selected.take().unwrap();
        assert!(current.document.name.contains("深色毛玻璃"));
        assert_eq!(
            super::super::resolve::resolve(&appearance, "dark", Color32::BLACK).palette,
            super::super::Palette::new("dark")
        );
        fs::remove_dir_all(temp).unwrap();
    }

    #[test]
    fn migration_failure_keeps_every_legacy_override_and_the_original_selection() {
        let mut appearance = Appearance::default();
        for preset in ["dark", "sky"] {
            appearance
                .overrides
                .entry(preset.into())
                .or_default()
                .dark
                .colors
                .insert("primary".into(), Color([30, 80, 160, 255]));
        }
        let original = appearance.clone();
        let mut installs = 0;
        assert!(migrate_builtin_overrides_with(
            &mut appearance,
            "dark",
            &BTreeMap::new(),
            |prepared| {
                installs += 1;
                if installs == 2 {
                    Err("synthetic disk failure".into())
                } else {
                    identity(prepared)
                }
            }
        )
        .is_err());
        assert_eq!(installs, 2);
        assert_eq!(appearance, original);
    }

    fn archive(entries: &[(&str, &[u8])], method: CompressionMethod) -> Vec<u8> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in entries {
            writer
                .start_file(
                    *name,
                    SimpleFileOptions::default().compression_method(method),
                )
                .unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn package_roundtrip_accepts_stored_and_deflated_and_installs_immutably() {
        let document = builtin_document("auto");
        let json = serde_json::to_vec(&document).unwrap();
        for method in [CompressionMethod::Stored, CompressionMethod::Deflated] {
            let bytes = archive(&[("theme.json", &json)], method);
            let prepared = prepare_bytes(&bytes).unwrap();
            assert_eq!(prepared.document, document);
            let temp = std::env::temp_dir().join(format!("nieoland-theme-{}", stamp()));
            let first = install_at(&temp, &prepared).unwrap();
            assert_eq!(install_at(&temp, &prepared).unwrap(), first);
            assert_eq!(list_at(&temp), vec![first]);
            fs::remove_dir_all(temp).unwrap();
        }
    }

    #[test]
    fn paths_duplicates_oversized_entries_and_future_versions_are_rejected() {
        for name in [
            "../a",
            "/a",
            "C:/a",
            "assets/../a",
            "assets\\a",
            "assets/CON.png",
            "assets/a:stream",
            "assets/a. ",
            "assets//a",
        ] {
            assert!(!safe_relative(name), "{name}");
        }
        let json = serde_json::to_vec(&builtin_document("dark")).unwrap();
        for entries in [
            vec![
                ("theme.json", json.as_slice()),
                ("THEME.JSON", json.as_slice()),
            ],
            vec![("theme.json", json.as_slice()), ("../escape.png", b"bad")],
            vec![("theme.json", b"{}")],
        ] {
            assert!(prepare_bytes(&archive(&entries, CompressionMethod::Stored)).is_err());
        }
        let mut future = builtin_document("dark");
        future.schema_version = 2;
        assert!(future.validate().is_err());
        let over = vec![b' '; MAX_JSON + 1];
        assert!(prepare_bytes(&archive(
            &[("theme.json", &over)],
            CompressionMethod::Deflated
        ))
        .is_err());
        assert!(!root().join("escape.png").exists());
    }

    #[test]
    fn bad_color_and_missing_variant_fail_without_touching_settings() {
        assert!(serde_json::from_str::<Color>("\"#hello!\"").is_err());
        assert_eq!(
            serde_json::from_str::<Color>("\"#123456\"").unwrap(),
            Color([18, 52, 86, 255])
        );
        let mut document = builtin_document("auto");
        document.variants.light = None;
        assert!(document.validate().is_err());
    }

    #[test]
    fn exported_pending_package_keeps_its_own_image_and_never_exports_credentials() {
        let mut png = Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(4, 3)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let mut document = builtin_document("dark");
        document.variants.dark.as_mut().unwrap().background = Some(Background {
            kind: BackgroundKind::Image,
            asset: "assets/background.png".into(),
            ..Default::default()
        });
        let prepared = Prepared {
            document,
            assets: BTreeMap::from([("assets/background.png".into(), png.into_inner())]),
        };
        let installed = identity(&prepared).unwrap();
        let pending = BTreeMap::from([(
            format!("{}/assets/background.png", installed.key),
            prepared.assets["assets/background.png"].clone(),
        )]);
        let appearance = Appearance {
            selected: Some(installed),
            ..Default::default()
        };
        let exported = collect(&appearance, "dark", &pending).unwrap();
        assert_eq!(exported.assets.len(), 1);
        let temp = std::env::temp_dir().join(format!("nieoland-theme-{}.nieotheme", stamp()));
        export(&temp, &exported).unwrap();
        let read_back = prepare(&temp).unwrap();
        fs::remove_file(temp).unwrap();
        assert_eq!(read_back.document, exported.document);
        assert_eq!(read_back.assets, exported.assets);
        let json = serde_json::to_string(&read_back.document).unwrap();
        for name in ["spotify_cookie", "api_key", "island", "mail", "hotkeys"] {
            assert!(!json.contains(name), "{name}");
        }
    }

    #[test]
    fn corrupted_crc_missing_images_and_symlinks_are_rejected() {
        let json = serde_json::to_vec(&builtin_document("dark")).unwrap();
        let mut crc = archive(&[("theme.json", &json)], CompressionMethod::Stored);
        let start = crc
            .windows(json.len())
            .position(|data| data == json)
            .unwrap();
        crc[start + 1] ^= 1;
        assert!(prepare_bytes(&crc).is_err());
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        writer
            .start_file("theme.json", SimpleFileOptions::default())
            .unwrap();
        writer.write_all(&json).unwrap();
        writer
            .add_symlink(
                "assets/link.png",
                "../../outside",
                SimpleFileOptions::default(),
            )
            .unwrap();
        assert!(prepare_bytes(&writer.finish().unwrap().into_inner()).is_err());
        let mut missing = builtin_document("dark");
        missing.variants.dark.as_mut().unwrap().background = Some(Background {
            kind: BackgroundKind::Image,
            asset: "assets/missing.png".into(),
            ..Default::default()
        });
        let missing = serde_json::to_vec(&missing).unwrap();
        assert!(prepare_bytes(&archive(
            &[("theme.json", &missing)],
            CompressionMethod::Stored
        ))
        .is_err());
    }
}
