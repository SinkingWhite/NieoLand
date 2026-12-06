use super::*;
use crate::theme::{
    assets::SurfaceCache,
    model::{Appearance, Background, BackgroundKind, Color, ImageFit, Installed, Mode, Result},
    package::{self, Prepared},
    resolve::{self, Resolved},
};
use std::{collections::BTreeMap, sync::mpsc::Receiver};

mod colors;

const GROUPS: &[(&str, &[(&str, &str)])] = &[
    ("基础配色", &[("primary", "主题色"), ("secondary", "辅色")]),
    (
        "文字与歌词",
        &[
            ("text_primary", "正文"),
            ("text_secondary", "次要文字"),
            ("text_hint", "提示文字"),
            ("lyric_text", "歌词未唱色"),
            ("lyric_highlight", "逐字高亮色"),
        ],
    ),
    (
        "按钮",
        &[
            ("button_background", "按钮背景"),
            ("button_text", "按钮文字"),
            ("button_hover", "悬停背景"),
            ("button_pressed", "按下背景"),
            ("button_selected", "选中背景"),
            ("button_disabled", "禁用背景"),
        ],
    ),
    (
        "内容与描边",
        &[
            ("card", "卡片背景"),
            ("sidebar", "侧栏背景"),
            ("input_background", "输入框背景"),
            ("track", "进度轨道"),
            ("border_outer", "岛外描边"),
            ("border_card", "卡片描边"),
            ("border_input", "输入框描边"),
        ],
    ),
];

struct Draft {
    appearance: Appearance,
    legacy: String,
    pending: BTreeMap<String, Vec<u8>>,
    staged: Vec<Prepared>,
    revision: u64,
}

impl Draft {
    fn document(&self) -> crate::theme::model::Document {
        self.appearance
            .selected
            .as_ref()
            .map(|theme| theme.document.clone())
            .unwrap_or_else(|| package::builtin_document(&self.legacy))
    }

    fn from_settings(settings: &Settings) -> Self {
        Self {
            appearance: settings.appearance.clone(),
            legacy: settings.island.theme.clone(),
            pending: BTreeMap::new(),
            staged: Vec::new(),
            revision: 0,
        }
    }

    fn edits(&mut self, dark: bool) -> &mut crate::theme::model::Overrides {
        let key = self.appearance.key(&self.legacy).to_owned();
        self.appearance
            .overrides
            .entry(key)
            .or_default()
            .variant_mut(dark)
    }

    fn resolve(&self, dark: bool) -> Resolved {
        // Preview either variant explicitly while preserving auto on apply.
        let mut appearance = self.appearance.clone();
        if let Some(theme) = &mut appearance.selected {
            if theme.document.mode == Mode::Auto {
                theme.document.mode = if dark { Mode::Dark } else { Mode::Light };
            }
        }
        resolve::resolve(
            &appearance,
            &self.legacy,
            if dark { Color32::BLACK } else { Color32::WHITE },
        )
    }

    fn background(&self, dark: bool, resolved: &Resolved) -> Option<Background> {
        self.appearance
            .overrides
            .get(self.appearance.key(&self.legacy))
            .and_then(|edits| edits.variant(dark).background.clone())
            .or_else(|| resolved.background.clone())
    }

    fn stage(&mut self, prepared: Prepared) -> Result<()> {
        let installed = package::identity(&prepared)?;
        let extra: usize = prepared.assets.values().map(Vec::len).sum();
        if self.pending.values().map(Vec::len).sum::<usize>() + extra > 64 * 1024 * 1024
            || self.staged.len() >= 8
        {
            return Err("本次待应用素材过多，请先应用或撤销".into());
        }
        self.pending.extend(
            prepared
                .assets
                .iter()
                .map(|(name, bytes)| (format!("{}/{name}", installed.key), bytes.clone())),
        );
        self.appearance.selected = Some(installed);
        self.staged.push(prepared);
        self.revision += 1;
        Ok(())
    }

    fn metadata_changed(&self, metadata: (&str, &str, &str)) -> bool {
        let document = self.document();
        metadata
            != (
                document.name.as_str(),
                document.author.as_str(),
                document.license.as_str(),
            )
    }

    fn modified_theme(&self, metadata: (&str, &str, &str)) -> bool {
        self.appearance
            .overrides
            .get(self.appearance.key(&self.legacy))
            .is_some_and(|edits| edits != &Default::default())
            || self.metadata_changed(metadata)
    }

    fn apply(&self, settings: &mut Settings, metadata: (&str, &str, &str)) -> Result<()> {
        for edits in self.appearance.overrides.values() {
            for variant in [&edits.light, &edits.dark] {
                if let Some(background) = &variant.background {
                    background.validate()?;
                }
            }
        }
        // New packages are immutable snapshots, so a failed config save leaves
        // the previous package and active selection intact.
        for prepared in &self.staged {
            package::install(prepared)?;
        }
        let mut appearance = self.appearance.clone();
        if self.modified_theme(metadata) {
            let prepared = package::personal(
                &appearance,
                &self.legacy,
                &self.pending,
                metadata,
                &package::list(),
            )?;
            let source = appearance.key(&self.legacy).to_owned();
            appearance.selected = Some(package::install(&prepared)?);
            appearance.overrides.remove(&source);
        }
        package::save_builtin_edits(&mut appearance, &self.legacy, &self.pending)?;
        self.commit(settings, appearance, |settings| {
            settings.try_save().map_err(|error| error.to_string())
        })
    }

    fn commit(
        &self,
        settings: &mut Settings,
        appearance: Appearance,
        save: impl FnOnce(&Settings) -> Result<()>,
    ) -> Result<()> {
        let previous = std::mem::replace(&mut settings.appearance, appearance);
        let legacy = std::mem::replace(&mut settings.island.theme, self.legacy.clone());
        if let Err(error) = save(settings) {
            settings.appearance = previous;
            settings.island.theme = legacy;
            return Err(format!("主题未应用，保存配置失败：{error}"));
        }
        Ok(())
    }
}

enum Job {
    Import(Result<Box<Prepared>>),
    Image(Result<(String, Vec<u8>)>),
    Export(Result<()>),
}

struct PlaybackPreview {
    seconds: f32,
    playing: bool,
}

impl Default for PlaybackPreview {
    fn default() -> Self {
        Self {
            seconds: 2.0,
            playing: false,
        }
    }
}

#[derive(Default)]
pub(super) struct Editor {
    draft: Option<Draft>,
    library: Option<Vec<Installed>>,
    preview: SurfaceCache,
    playback: PlaybackPreview,
    dark: bool,
    pub(super) status: String,
    job: Option<Receiver<Option<Job>>>,
    incoming: Option<Prepared>,
    name: String,
    author: String,
    license: String,
    picker: colors::Picker,
    live: bool,
    studio_position: Option<egui::Pos2>,
}

impl Editor {
    pub fn live(&self) -> bool {
        self.live
    }

    pub fn live_theme(&self) -> Option<Resolved> {
        if !self.live {
            return None;
        }
        self.draft.as_ref().map(|draft| draft.resolve(self.dark))
    }

    pub fn live_assets(&self) -> Option<(&BTreeMap<String, Vec<u8>>, u64)> {
        if !self.live {
            return None;
        }
        self.draft
            .as_ref()
            .map(|draft| (&draft.pending, draft.revision))
    }

    pub fn stop_preview(&mut self) {
        self.live = false;
    }

    pub fn window(&mut self, ctx: &egui::Context, settings: &mut Settings) -> bool {
        if !self.live {
            return false;
        }
        let mut applied = false;
        let position = *self.studio_position.get_or_insert_with(|| {
            ctx.input(|input| {
                let viewport = input.viewport();
                let island = viewport.outer_rect.unwrap_or_else(|| {
                    egui::Rect::from_min_size(pos2(40.0, 40.0), vec2(640.0, 360.0))
                });
                let screen = viewport.monitor_size.unwrap_or(vec2(1920.0, 1080.0));
                let x = if island.right() + 552.0 < screen.x {
                    island.right() + 24.0
                } else {
                    (island.left() - 552.0).max(16.0)
                };
                pos2(
                    x,
                    (island.top() + 48.0).clamp(16.0, (screen.y - 780.0).max(16.0)),
                )
            })
        });
        let builder = egui::ViewportBuilder::default()
            .with_title("NieoLand · 实时主题编辑")
            .with_position(position)
            .with_inner_size([520.0, 720.0])
            .with_min_inner_size([380.0, 440.0])
            .with_always_on_top();
        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of("theme-studio"),
            builder,
            |ctx, class| {
                let p = Palette::new("dark");
                if class != egui::ViewportClass::Embedded
                    && ctx.input(|input| input.viewport().close_requested())
                {
                    self.live = false;
                }
                let mut body = |ui: &mut Ui| {
                    super::style(ui, p);
                    super::super::menu::style(ui, p);
                    ui.heading("实时主题编辑");
                    ui.label(
                        RichText::new("岛已保持展开，调整会即时显示在岛上。")
                            .size(12.0)
                            .color(p.secondary),
                    );
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(
                                self.dirty(settings)
                                    && self.job.is_none()
                                    && self.incoming.is_none(),
                                egui::Button::new("应用主题"),
                            )
                            .clicked()
                        {
                            applied |= self.apply(settings);
                        }
                        if ui.button("退出预览").clicked() {
                            self.live = false;
                        }
                        ui.label(
                            RichText::new("应用前不会保存")
                                .size(11.0)
                                .color(p.secondary),
                        );
                    });
                    if !self.status.is_empty() {
                        ui.label(RichText::new(&self.status).size(11.0).color(p.secondary));
                    }
                    ui.separator();
                    egui::ScrollArea::vertical()
                        .id_salt("studio-scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            applied |= self.controls(ui, p, settings, false);
                        });
                };
                if class == egui::ViewportClass::Embedded {
                    egui::Window::new("实时主题编辑")
                        .default_width(500.0)
                        .show(ctx, &mut body);
                } else {
                    egui::CentralPanel::default()
                        .frame(
                            egui::Frame::new()
                                .fill(Color32::from_rgb(25, 28, 34))
                                .inner_margin(20),
                        )
                        .show(ctx, &mut body);
                }
            },
        );
        if !self.live {
            ctx.request_repaint();
        }
        applied
    }

    pub fn dirty(&self, settings: &Settings) -> bool {
        self.job.is_some()
            || self.incoming.is_some()
            || self.draft.as_ref().is_some_and(|draft| {
                draft.appearance != settings.appearance
                    || draft.legacy != settings.island.theme
                    || !draft.staged.is_empty()
                    || draft.metadata_changed((&self.name, &self.author, &self.license))
            })
    }

    pub fn discard(&mut self) {
        self.live = false;
        self.draft = None;
        self.library = None;
        self.job = None;
        self.preview = SurfaceCache::default();
        self.incoming = None;
        self.status.clear();
        self.picker = colors::Picker::default();
    }

    pub fn apply(&mut self, settings: &mut Settings) -> bool {
        if self.job.is_some() || self.incoming.is_some() {
            self.status = "请先完成文件选择和导入预览，再应用主题".into();
            return false;
        }
        let Some(draft) = &self.draft else {
            return false;
        };
        match draft.apply(settings, (&self.name, &self.author, &self.license)) {
            Ok(()) => {
                self.draft = Some(Draft::from_settings(settings));
                self.library = None;
                self.metadata();
                self.status = settings.appearance.selected.as_ref().map_or_else(
                    || "主题已应用".into(),
                    |theme| format!("已应用：{}", theme.document.name),
                );
                true
            }
            Err(error) => {
                self.status = error;
                false
            }
        }
    }

    pub fn show(&mut self, ui: &mut Ui, p: Palette, settings: &mut Settings, apply: bool) -> bool {
        if self.live {
            ui.label("正在独立窗口中编辑，岛上的效果为未保存预览。");
            ui.horizontal_wrapped(|ui| {
                if ui.button("定位编辑窗口").clicked() {
                    ui.ctx().send_viewport_cmd_to(
                        egui::ViewportId::from_hash_of("theme-studio"),
                        egui::ViewportCommand::Focus,
                    );
                }
                if ui.button("退出实时预览").clicked() {
                    self.live = false;
                }
            });
            return false;
        }
        card(ui, p, "实时预览", |ui| {
            ui.label(RichText::new("在岛上查看真实效果").size(14.0).color(p.text));
            ui.label(
                RichText::new("独立窗口调色，岛保持展开。可切换岛上的页面查看效果。")
                    .size(11.0)
                    .color(p.secondary),
            );
            if ui.button("开启实时预览").clicked() {
                self.live = true;
                ui.ctx().request_repaint();
            }
        });

        self.controls(ui, p, settings, apply)
    }

    fn controls(&mut self, ui: &mut Ui, p: Palette, settings: &mut Settings, apply: bool) -> bool {
        self.poll();
        if self.draft.is_none() {
            self.draft = Some(Draft::from_settings(settings));
            self.dark = p.dark;
            self.metadata();
        }
        let busy = self.job.is_some();
        let mut import = false;
        let mut export = false;
        let mut image = false;
        let mut reset = false;
        let mut discard = false;
        let mut go_music = false;
        ui.horizontal_wrapped(|ui| {
            import = ui
                .add_enabled(!busy, egui::Button::new("导入主题包"))
                .clicked();
            export = ui
                .add_enabled(!busy, egui::Button::new("导出主题包"))
                .clicked();
            discard = ui
                .add_enabled(
                    self.dirty(settings) && !busy,
                    egui::Button::new("撤销本次修改"),
                )
                .clicked();
        });
        if busy {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("正在处理文件…");
            });
            ui.disable();
        }
        if !self.status.is_empty() {
            ui.label(RichText::new(&self.status).size(11.0).color(p.secondary));
        }
        let library = self.library.get_or_insert_with(package::list);
        let draft = self.draft.as_mut().unwrap();
        let mut selection = draft.appearance.key(&draft.legacy).to_owned();
        let old_selection = selection.clone();
        let title = draft
            .appearance
            .selected
            .as_ref()
            .map(|theme| theme.document.name.as_str())
            .unwrap_or_else(|| {
                settings::THEMES
                    .iter()
                    .find(|(key, _)| *key == draft.legacy)
                    .map_or("默认主题", |(_, title)| title)
            });
        egui::ComboBox::from_id_salt("theme-source")
            .selected_text(title)
            .width(ui.available_width())
            .show_ui(ui, |ui| {
                for (key, title) in settings::THEMES {
                    ui.selectable_value(&mut selection, key.to_owned(), title);
                }
                if !library.is_empty() {
                    ui.separator();
                }
                for theme in library.iter() {
                    ui.selectable_value(
                        &mut selection,
                        theme.key.clone(),
                        format!("{} · {}", theme.document.name, theme.document.version),
                    );
                }
            });
        if selection != old_selection {
            if let Some(theme) = library.iter().find(|theme| theme.key == selection) {
                draft.appearance.selected = Some(theme.clone());
            } else {
                draft.appearance.selected = None;
                draft.legacy.clone_from(&selection);
            }
        }
        // Metadata belongs to the selected source, including a source chosen
        // this frame; changing it only affects the next saved personal theme.
        if selection != old_selection {
            let document = draft.document();
            self.name = document.name;
            self.author = document.author;
            self.license = document.license;
        }
        ui.horizontal(|ui| {
            let name = ui.label("主题名称");
            ui.add(
                egui::TextEdit::singleline(&mut self.name)
                    .char_limit(80)
                    .desired_width(ui.available_width()),
            )
            .labelled_by(name.id);
        });
        ui.label(
            RichText::new("修改后应用会保存为独立主题，原主题保留。")
                .size(11.0)
                .color(p.secondary),
        );
        let automatic = draft
            .appearance
            .selected
            .as_ref()
            .map_or(draft.legacy == "auto", |t| t.document.mode == Mode::Auto);
        ui.horizontal(|ui| {
            ui.label(if automatic {
                "编辑自动主题的变体"
            } else {
                "预览模式"
            });
            let current = draft.resolve(self.dark).palette.dark;
            if automatic {
                ui.selectable_value(&mut self.dark, false, "浅色");
                ui.selectable_value(&mut self.dark, true, "深色");
            } else {
                self.dark = current;
                ui.label(if current { "深色" } else { "浅色" });
            }
            reset = ui.small_button("恢复主题默认").clicked();
        });
        if reset {
            let key = draft.appearance.key(&draft.legacy).to_owned();
            draft.appearance.overrides.remove(&key);
        }
        let resolved = draft.resolve(self.dark);
        let preview_texture = self.preview.texture(
            ui.ctx(),
            &resolved,
            vec2(ui.available_width(), 144.0),
            &draft.pending,
            draft.revision,
        );
        preview(
            ui,
            resolved.palette,
            preview_texture,
            settings
                .media
                .lyric_highlight_color(resolved.palette.lyric_highlight),
            &mut self.playback,
        );
        let sample_rect = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(100.0, 100.0));
        let sample =
            crate::theme::assets::surface(&resolved, sample_rect.center(), sample_rect, None);
        if contrast(
            resolved.palette.text,
            crate::theme::composite(sample, Color32::from_gray(92)),
        ) < 4.5
        {
            ui.label(
                RichText::new("部分背景上文字对比度偏低，可调整文字色或背景不透明度。")
                    .size(11.0)
                    .color(p.secondary),
            );
        }
        if let Some(error) = &self.preview.error {
            ui.label(
                RichText::new(format!("{error}；已回退纯色背景"))
                    .size(11.0)
                    .color(p.secondary),
            );
        }
        if settings.media.lyric_highlight_rgb.is_some() {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("歌词当前使用音乐设置的独立高亮色")
                        .size(11.0)
                        .color(p.secondary),
                );
                go_music = ui.small_button("前往音乐设置").clicked();
            });
        }
        let mut changed = false;
        let key = draft.appearance.key(&draft.legacy).to_owned();
        let mut colors = draft
            .appearance
            .overrides
            .get(&key)
            .map(|edits| edits.variant(self.dark).colors.clone())
            .unwrap_or_default();
        let original_colors = colors.clone();
        for (index, (title, tokens)) in GROUPS.iter().enumerate() {
            let mut body = |ui: &mut Ui| {
                for &(name, label) in *tokens {
                    let mut color = colors.get(name).copied().unwrap_or_else(|| {
                        Color::from_egui(resolve::token(resolved.palette, name))
                    });
                    let (edited, reset) = self.picker.row(
                        ui,
                        name,
                        label,
                        &mut color,
                        Some(colors.contains_key(name)),
                    );
                    if reset {
                        colors.remove(name);
                    } else if edited {
                        colors.insert(name.into(), color);
                    }
                    changed |= edited || reset;
                }
            };
            if index == 0 {
                card(ui, p, title, |ui| {
                    ui.label(RichText::new(*title).color(p.text).size(13.0));
                    body(ui);
                });
            } else {
                egui::CollapsingHeader::new(*title)
                    .id_salt(("theme-colors", index))
                    .show(ui, &mut body);
            }
        }
        if colors != original_colors {
            draft.edits(self.dark).colors = colors;
        }
        card(ui, p, "背景与材质", |ui| {
            ui.label(RichText::new("背景与材质").size(13.0).color(p.text));
            let mut background = draft.background(self.dark, &resolved).unwrap_or_else(|| {
                let [r, g, b, a] = resolved.palette.tint;
                Background {
                    color: Color([r, g, b, 255]),
                    color2: Color(resolved.palette.tint2.unwrap_or([r, g, b, 255])),
                    opacity: a as f32 / 255.0,
                    kind: if resolved.palette.tint2.is_some() {
                        BackgroundKind::Gradient
                    } else {
                        BackgroundKind::Solid
                    },
                    ..Default::default()
                }
            });
            let before = background.clone();
            ui.horizontal_wrapped(|ui| {
                for (kind, label) in [
                    (BackgroundKind::Solid, "纯色"),
                    (BackgroundKind::Gradient, "渐变"),
                    (BackgroundKind::Image, "图片"),
                ] {
                    ui.selectable_value(&mut background.kind, kind, label);
                }
            });
            self.picker.row(
                ui,
                "background-color",
                if background.kind == BackgroundKind::Image {
                    "底色"
                } else {
                    "背景颜色"
                },
                &mut background.color,
                None,
            );
            if background.kind == BackgroundKind::Gradient {
                self.picker.row(
                    ui,
                    "background-color2",
                    "渐变终点",
                    &mut background.color2,
                    None,
                );
            }
            if background.kind == BackgroundKind::Image {
                if background.asset.is_empty() {
                    ui.label(
                        RichText::new("请先选择图片，完成后即可应用。")
                            .size(11.0)
                            .color(p.secondary),
                    );
                }
                image = ui
                    .add_enabled(!busy, egui::Button::new("选择背景图片"))
                    .clicked();
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut background.fit, ImageFit::Cover, "裁切填充");
                    ui.selectable_value(&mut background.fit, ImageFit::Contain, "完整显示");
                });
                self.picker.row(
                    ui,
                    "background-overlay",
                    "图片遮罩",
                    &mut background.overlay,
                    None,
                );
            }
            ui.add(
                egui::Slider::new(&mut background.opacity, 0.0..=1.0)
                    .text("背景不透明度")
                    .custom_formatter(|value, _| format!("{:.0}%", value * 100.0)),
            );
            ui.checkbox(&mut background.blur, "启用毛玻璃");
            ui.label(
                RichText::new("仅调整背景，文字和按钮保持独立。")
                    .size(11.0)
                    .color(p.secondary),
            );
            if background != before {
                // A newly selected image mode needs a file before it can apply.
                draft.edits(self.dark).background = Some(background);
                changed = true;
            }
        });
        egui::CollapsingHeader::new("主题包信息").show(ui, |ui| {
            ui.label(
                RichText::new("随主题保存和导出，不包含个人设置。")
                    .size(11.0)
                    .color(p.secondary),
            );
            for (label, value) in [("作者", &mut self.author), ("许可", &mut self.license)] {
                ui.horizontal(|ui| {
                    ui.label(label);
                    ui.add(
                        egui::TextEdit::singleline(value)
                            .char_limit(128)
                            .desired_width(ui.available_width()),
                    );
                });
            }
        });
        if changed {
            draft.appearance.overrides.retain(|_, edits| {
                !edits.light.colors.is_empty()
                    || edits.light.background.is_some()
                    || !edits.dark.colors.is_empty()
                    || edits.dark.background.is_some()
            });
            ui.ctx().request_repaint();
        }
        if discard {
            let live = self.live;
            self.discard();
            self.live = live;
            return false;
        }
        if import {
            self.start_import(ui.ctx());
        }
        if image {
            self.start_image(ui.ctx());
        }
        if export {
            self.start_export(ui.ctx());
        }
        self.import_prompt(ui);
        if go_music {
            // The outer preferences navigation asks before leaving an edited draft.
            ui.data_mut(|data| data.insert_temp(egui::Id::new("theme-open-music"), true));
        }
        if apply && !busy {
            return self.apply(settings);
        }
        false
    }

    fn metadata(&mut self) {
        if let Some(draft) = &self.draft {
            let document = draft.document();
            self.name = document.name;
            self.author = document.author;
            self.license = document.license;
        }
    }

    fn poll(&mut self) {
        let Some(job) = &self.job else {
            return;
        };
        match job.try_recv() {
            Ok(result) => {
                self.job = None;
                match result {
                    Some(Job::Import(Ok(prepared))) => {
                        self.incoming = Some(*prepared);
                    }
                    Some(Job::Image(Ok((name, bytes)))) => {
                        if let Some(draft) = &mut self.draft {
                            if draft.pending.values().map(Vec::len).sum::<usize>() + bytes.len()
                                > 64 * 1024 * 1024
                            {
                                self.status = "待应用素材超过 64 MiB，请先应用或撤销".into();
                                return;
                            }
                            let resolved = draft.resolve(self.dark);
                            let mut background =
                                draft.background(self.dark, &resolved).unwrap_or_default();
                            background.kind = BackgroundKind::Image;
                            background.asset = name.clone();
                            draft.pending.insert(name, bytes);
                            draft.edits(self.dark).background = Some(background);
                            draft.revision += 1;
                        }
                    }
                    Some(Job::Export(Ok(()))) => self.status = "主题包已导出".into(),
                    Some(
                        Job::Import(Err(error)) | Job::Image(Err(error)) | Job::Export(Err(error)),
                    ) => self.status = error,
                    None => {}
                }
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.job = None;
                self.status = "文件处理未完成，请重试".into();
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
    }

    fn start_import(&mut self, ctx: &egui::Context) {
        self.start(ctx, || {
            let path =
                super::super::wordbook::file_dialog(true, "导入 NieoLand 主题包", "nieotheme")
                    .map_err(|_| "无法打开文件选择器".to_owned());
            match path {
                Ok(Some(path)) => Some(Job::Import(package::prepare(&path).map(Box::new))),
                Ok(None) => None,
                Err(error) => Some(Job::Import(Err(error))),
            }
        });
    }

    fn start_image(&mut self, ctx: &egui::Context) {
        self.start(ctx, || {
            let path = super::super::wordbook::file_dialog(true, "选择静态背景图片", "png")
                .map_err(|_| "无法打开文件选择器".to_owned());
            match path {
                Ok(Some(path)) => Some(Job::Image(package::load_image(&path))),
                Ok(None) => None,
                Err(error) => Some(Job::Image(Err(error))),
            }
        });
    }

    fn start_export(&mut self, ctx: &egui::Context) {
        let Some(draft) = &self.draft else {
            return;
        };
        let appearance = draft.appearance.clone();
        let legacy = draft.legacy.clone();
        let pending = draft.pending.clone();
        let metadata = (self.name.clone(), self.author.clone(), self.license.clone());
        self.start(ctx, move || {
            let path =
                super::super::wordbook::file_dialog(false, "导出 NieoLand 主题包", "nieotheme")
                    .map_err(|_| "无法打开文件选择器".to_owned());
            match path {
                Ok(Some(path)) => Some(Job::Export((|| {
                    let mut prepared = package::collect(&appearance, &legacy, &pending)?;
                    prepared.document.name = metadata.0;
                    prepared.document.author = metadata.1;
                    prepared.document.license = metadata.2;
                    package::export(&path, &prepared)
                })())),
                Ok(None) => None,
                Err(error) => Some(Job::Export(Err(error))),
            }
        });
    }

    fn start(&mut self, ctx: &egui::Context, work: impl FnOnce() -> Option<Job> + Send + 'static) {
        self.status.clear();
        let ctx = ctx.clone();
        self.job = Some(crate::services::task(move || ctx.request_repaint(), work));
    }

    fn import_prompt(&mut self, ui: &mut Ui) {
        let Some(prepared) = &self.incoming else {
            return;
        };
        let duplicate = self.library.as_ref().is_some_and(|library| {
            library
                .iter()
                .any(|theme| theme.document.id == prepared.document.id)
        });
        let mut install = false;
        let mut copy = false;
        let mut cancel = false;
        egui::Modal::new(egui::Id::new("theme-import-preview")).show(ui.ctx(), |ui| {
            ui.set_max_width(340.0);
            ui.heading(&prepared.document.name);
            ui.label(format!(
                "作者：{}　版本：{}",
                prepared.document.author, prepared.document.version
            ));
            ui.label(&prepared.document.description);
            ui.label(if duplicate {
                "已存在相同标识的主题。新版会保留旧文件以便回退。"
            } else {
                "加入编辑草稿后可预览，点击应用才安装。"
            });
            ui.horizontal_wrapped(|ui| {
                install = ui
                    .button(if duplicate {
                        "预览新版"
                    } else {
                        "加入并预览"
                    })
                    .clicked();
                if duplicate {
                    copy = ui.button("保留为副本").clicked();
                }
                cancel = ui.button("取消").clicked();
            });
        });
        if install || copy {
            let mut prepared = self.incoming.take().unwrap();
            if copy {
                prepared.document.id = format!(
                    "copy.{}",
                    chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
                );
                prepared.document.name.push_str("（副本）");
            }
            let result = self.draft.as_mut().unwrap().stage(prepared);
            match result {
                Ok(()) => {
                    let installed = self
                        .draft
                        .as_ref()
                        .unwrap()
                        .appearance
                        .selected
                        .as_ref()
                        .unwrap()
                        .clone();
                    self.dark = installed.document.mode != Mode::Light;
                    self.library.get_or_insert_with(Vec::new).push(installed);
                    self.metadata();
                    self.status = "已载入草稿，请预览后应用".into();
                }
                Err(error) => self.status = error,
            }
        } else if cancel {
            self.incoming = None;
        }
    }
}

fn preview(
    ui: &mut Ui,
    p: Palette,
    texture: egui::TextureId,
    highlight: Color32,
    playback: &mut PlaybackPreview,
) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 144.0), Sense::hover());
    ui.painter().rect_filled(rect, 14.0, Color32::from_gray(92));
    let inner = rect.shrink(8.0);
    let mut mesh = crate::geometry::feathered_mesh(
        &crate::geometry::detached(inner, 17.0, egui::Vec2::ZERO),
        ui.ctx().pixels_per_point(),
    );
    mesh.texture_id = texture;
    for vertex in &mut mesh.vertices {
        vertex.uv = pos2(
            (vertex.pos.x - inner.left()) / inner.width(),
            (vertex.pos.y - inner.top()) / inner.height(),
        );
    }
    ui.painter().add(egui::Shape::mesh(mesh));
    ui.painter().rect_stroke(
        inner,
        17.0,
        egui::Stroke::new(1.0, p.rim),
        egui::StrokeKind::Inside,
    );
    let content = inner.shrink(12.0);
    ui.scope_builder(egui::UiBuilder::new().max_rect(content), |ui| {
        ui.set_clip_rect(ui.clip_rect().intersect(content));
        super::style(ui, p);
        ui.label(
            RichText::new("音乐与日常，留在眼前")
                .color(p.text)
                .size(15.0),
        );
        static LINE: std::sync::OnceLock<crate::music_lyrics::LyricsLine> =
            std::sync::OnceLock::new();
        let line = LINE.get_or_init(|| {
            let text = "让每一个字都有自己的颜色";
            crate::music_lyrics::LyricsLine {
                t: 0.0,
                text: text.into(),
                words: text
                    .chars()
                    .enumerate()
                    .map(|(i, ch)| crate::music_lyrics::LyricsWord {
                        t: i as f32 * 0.4,
                        duration: 0.4,
                        text: ch.to_string(),
                    })
                    .collect(),
            }
        });
        if playback.playing {
            playback.seconds =
                (playback.seconds + ui.input(|input| input.stable_dt).min(0.1)) % 7.0;
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(33));
        }
        let (lyrics, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
        let galley = ui.painter().layout_no_wrap(
            line.text.clone(),
            FontId::proportional(14.0),
            Color32::WHITE,
        );
        crate::lyric_paint::paint(
            ui.painter(),
            lyrics.left_center() - vec2(0.0, galley.size().y * 0.5),
            galley,
            Some((line, playback.seconds)),
            p.lyric_text,
            highlight,
        );
        ui.horizontal(|ui| {
            if ui
                .button(if playback.playing {
                    "暂停预览"
                } else {
                    "播放预览"
                })
                .clicked()
            {
                playback.playing = !playback.playing;
            }
            ui.add_enabled(false, egui::Button::new("已暂停"));
            ui.label(RichText::new("NieoLand").color(p.secondary_accent));
        });
    });
    ui.advance_cursor_after_rect(rect);
}

fn contrast(foreground: Color32, background: Color32) -> f32 {
    let luma = |color: Color32| {
        let channel = |v: u8| {
            let v = v as f32 / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(color.r()) + 0.7152 * channel(color.g()) + 0.0722 * channel(color.b())
    };
    let front = luma(crate::theme::composite(foreground, background));
    let back = luma(background);
    (front.max(back) + 0.05) / (front.min(back) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selecting_an_existing_theme_does_not_create_a_copy_but_edits_and_metadata_do() {
        let settings = Settings::default();
        let mut draft = Draft::from_settings(&settings);
        draft.legacy = "sky".into();
        assert!(!draft.modified_theme(("我的主题", "", "")));
        assert!(draft.modified_theme(("晴空自定义", "", "")));
        draft
            .edits(false)
            .colors
            .insert("primary".into(), Color([100, 180, 240, 255]));
        assert!(draft.modified_theme(("我的主题", "", "")));

        let mut editor = Editor {
            draft: Some(Draft::from_settings(&settings)),
            ..Default::default()
        };
        editor.metadata();
        assert!(!editor.dirty(&settings));
        editor.name = "新主题".into();
        assert!(editor.dirty(&settings));
        editor.name = "我的主题".into();
        assert!(!editor.dirty(&settings));
    }

    #[test]
    fn live_preview_never_writes_settings_and_exit_retains_draft() {
        let settings = Settings::default();
        let before = serde_json::to_value(&settings).unwrap();
        let mut editor = Editor {
            draft: Some(Draft::from_settings(&settings)),
            live: true,
            dark: true,
            ..Default::default()
        };
        editor
            .draft
            .as_mut()
            .unwrap()
            .edits(true)
            .colors
            .insert("primary".into(), Color([190, 90, 120, 255]));
        assert_eq!(
            editor.live_theme().unwrap().palette.accent,
            Color32::from_rgb(190, 90, 120)
        );
        assert_eq!(serde_json::to_value(&settings).unwrap(), before);
        editor.stop_preview();
        assert!(editor.live_theme().is_none());
        assert!(editor.live_assets().is_none());
        assert!(editor.dirty(&settings));
        editor.discard();
        assert!(!editor.live());
        assert!(!editor.dirty(&settings));
        assert_eq!(serde_json::to_value(&settings).unwrap(), before);
    }

    #[test]
    fn editor_fits_narrow_content_without_modifying_settings() {
        for theme in ["dark", "light", "rouge", "sky"] {
            let context = egui::Context::default();
            crate::theme::install_fonts(&context);
            let mut editor = Editor::default();
            let mut settings = Settings::default();
            settings.island.theme = theme.into();
            let _ = context.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(340.0, 850.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let right = ui.max_rect().right();
                        editor.show(ui, Palette::new(theme), &mut settings, false);
                        assert!(ui.min_rect().right() <= right + 0.5, "{theme}");
                    });
                },
            );
            assert!(!editor.dirty(&settings));
        }
    }

    #[test]
    fn opening_editor_does_not_create_unsaved_overrides() {
        let context = egui::Context::default();
        crate::theme::install_fonts(&context);
        let mut settings = Settings::default();
        let before = settings.appearance.clone();
        let mut editor = Editor::default();
        let _ = context.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                editor.show(ui, Palette::new("dark"), &mut settings, false);
            });
        });
        assert_eq!(settings.appearance, before);
        assert!(!editor.dirty(&settings));
    }

    #[test]
    fn failed_config_save_restores_active_theme_and_retains_draft() {
        let mut settings = Settings::default();
        settings.island.pos = 0.24;
        settings.media.spotify_cookie = "synthetic-theme-test-cookie".into();
        let before = serde_json::to_value(&settings).unwrap();
        let mut draft = Draft::from_settings(&settings);
        draft.legacy = "sky".into();
        draft
            .edits(false)
            .colors
            .insert("primary".into(), Color([25, 120, 200, 255]));
        let prepared = package::personal(
            &draft.appearance,
            &draft.legacy,
            &draft.pending,
            ("保存测试", "", ""),
            &[],
        )
        .unwrap();
        let saved = Appearance {
            selected: Some(package::identity(&prepared).unwrap()),
            ..Default::default()
        };
        assert!(draft
            .commit(&mut settings, saved.clone(), |_| Err(
                "synthetic write failure".into()
            ))
            .is_err());
        assert_eq!(serde_json::to_value(&settings).unwrap(), before);
        assert_eq!(draft.legacy, "sky");
        draft
            .commit(&mut settings, saved.clone(), |_| Ok(()))
            .unwrap();
        assert_eq!(settings.appearance, saved);
        assert_eq!(settings.island.theme, "sky");
        assert_eq!(settings.island.pos, 0.24);
        assert_eq!(settings.media.spotify_cookie, "synthetic-theme-test-cookie");
    }

    #[test]
    fn draft_isolation_reset_and_function_lyric_override() {
        let settings = Settings::default();
        let mut draft = Draft::from_settings(&settings);
        draft
            .edits(true)
            .colors
            .insert("lyric_highlight".into(), Color([30, 180, 90, 255]));
        assert!(settings.appearance.overrides.is_empty());
        assert_eq!(
            draft.resolve(true).palette.lyric_highlight,
            Color32::from_rgb(30, 180, 90)
        );
        let mut media = settings::MediaSettings::default();
        media.lyric_highlight_rgb = Some([240, 90, 50]);
        assert_eq!(
            media.lyric_highlight_color(draft.resolve(true).palette.lyric_highlight),
            Color32::from_rgb(240, 90, 50)
        );
        let key = draft.appearance.key(&draft.legacy).to_owned();
        draft.appearance.overrides.remove(&key);
        assert_eq!(draft.resolve(true).palette, Palette::new("dark"));
    }
}
#[test]
fn unfinished_image_selection_stays_visible_while_renderer_uses_fallback() {
    let settings = Settings::default();
    let mut draft = Draft::from_settings(&settings);
    draft.edits(true).background = Some(Background {
        kind: BackgroundKind::Image,
        opacity: 0.4,
        ..Default::default()
    });
    let resolved = draft.resolve(true);
    assert!(resolved.background.is_none());
    let editing = draft.background(true, &resolved).unwrap();
    assert_eq!(editing.kind, BackgroundKind::Image);
    assert_eq!(editing.opacity, 0.4);
    assert!(editing.validate().is_err());
    draft.edits(true).background.as_mut().unwrap().kind = BackgroundKind::Solid;
    assert!(draft
        .background(true, &draft.resolve(true))
        .unwrap()
        .validate()
        .is_ok());
}
