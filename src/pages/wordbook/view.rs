use super::{
    super::{glyph, label, ready, run},
    anki, cards, delete, export_dialog, lookup, save, Card, Lookup, Result,
};
use crate::{
    settings::{LearnSettings, Settings, TranslateSettings},
    theme::Palette,
};
use eframe::egui::{
    self, pos2, text::LayoutJob, vec2, Align2, Color32, FontId, Rect, Sense, Stroke, Ui,
};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::Receiver,
        Arc,
    },
    time::{Duration, Instant},
};

mod detail;
mod review;
mod tools;

#[derive(Default)]
pub struct View {
    cards: Option<Vec<Card>>,
    search: String,
    language_filter: String,
    state_filter: StateFilter,
    study_filter: StudyFilter,
    review: Option<review::Session>,
    tools: tools::Tools,
    status: String,
    lookup: Option<Find>,
    editor: Option<detail::Editor>,
    sync: Option<Receiver<Result<Option<String>>>>,
    export: Option<Receiver<Result<Option<usize>>>>,
    next_sync: Option<Instant>,
    anki_enabled: bool,
    sync_cancel: Option<Arc<AtomicBool>>,
}

struct Find {
    card: Card,
    input: String,
    result: Lookup,
    job: Option<Receiver<Lookup>>,
    status: String,
    added: Option<Instant>,
    service: TranslateSettings,
    cancelled: Arc<AtomicBool>,
}

impl Find {
    fn use_manual(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
        self.job = None;
        self.result = Lookup::default();
        self.status = "可手动填写释义，旧查询结果不会覆盖输入。".into();
    }
}

impl Drop for Find {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

impl View {
    pub fn keep_open(&mut self, outside_down: bool) -> bool {
        if outside_down {
            self.lookup = None;
            self.tools.cancel_preview();
            if let Some(review) = &mut self.review {
                review.close();
            }
            if let Some(editor) = &mut self.editor {
                editor.request_close();
            }
        }
        self.export.is_some()
            || self.tools.busy()
            || self.review.as_ref().is_some_and(|review| review.is_open())
            || self.lookup.is_some()
            || self.editor.as_ref().is_some_and(|editor| editor.is_open())
    }

    fn refresh(&mut self) {
        match cards() {
            Ok(cards) => self.cards = Some(cards),
            Err(error) => self.status = format!("读取失败：{error}"),
        }
    }

    pub fn show(&mut self, ui: &mut Ui, p: Palette, settings: &mut Settings) {
        if self.cards.is_none() && self.status.is_empty() {
            self.refresh();
        }
        self.update(ui, &settings.learn);
        ui.add_space(4.0);
        ui.spacing_mut().item_spacing.x = 6.0;
        let search = edit(
            ui,
            &mut self.search,
            "搜索词语、释义、原句或笔记 · 回车查词 / 收藏",
            p,
        );
        if search.changed() {
            self.status.clear();
        }
        if submitted(ui, search) {
            let word = self.search.trim();
            let matches: Vec<_> = self
                .cards
                .as_deref()
                .unwrap_or_default()
                .iter()
                .filter(|card| {
                    card.same_entry(&Card {
                        word: word.into(),
                        language: card.language.clone(),
                        ..Card::default()
                    }) && (self.language_filter.is_empty()
                        || language_matches(card, &self.language_filter))
                })
                .cloned()
                .collect();
            if matches.len() == 1 {
                self.editor = Some(detail::Editor::new(matches[0].clone()));
            } else if matches.is_empty() && !word.is_empty() {
                let language = if self.language_filter.is_empty() {
                    super::inferred_language(word, "")
                } else {
                    super::language_code(&self.language_filter)
                }
                .to_owned();
                self.open_translation_lookup(
                    ui,
                    word.to_owned(),
                    "",
                    "",
                    &settings.translate,
                    &language,
                );
            } else if matches.len() > 1 {
                self.status = "有多个同名词条，请在列表中选择。".into();
            }
        }
        let previous_filter = (
            self.language_filter.clone(),
            self.state_filter,
            self.study_filter,
        );
        ui.horizontal(|ui| {
            super::super::menu::controls_style(ui, p);
            egui::ComboBox::from_id_salt("wordbook-language-filter")
                .width(100.0)
                .selected_text(language_title(&self.language_filter))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.language_filter, String::new(), "全部语言");
                    for (code, title) in super::LANGUAGES {
                        ui.selectable_value(&mut self.language_filter, (*code).into(), *title);
                    }
                    ui.selectable_value(&mut self.language_filter, "?".into(), "待确认");
                });
            if settings.learn.anki_enabled {
                egui::ComboBox::from_id_salt("wordbook-state-filter")
                    .width(112.0)
                    .selected_text(self.state_filter.title())
                    .show_ui(ui, |ui| {
                        for filter in StateFilter::ALL {
                            ui.selectable_value(&mut self.state_filter, filter, filter.title());
                        }
                    });
            }
            egui::ComboBox::from_id_salt("wordbook-study-filter")
                .width(108.0)
                .selected_text(self.study_filter.title())
                .show_ui(ui, |ui| {
                    for filter in [
                        StudyFilter::All,
                        StudyFilter::Unmastered,
                        StudyFilter::Mastered,
                    ] {
                        ui.selectable_value(&mut self.study_filter, filter, filter.title());
                    }
                });
            if ui.button("重置筛选").clicked() {
                self.language_filter.clear();
                self.state_filter = StateFilter::All;
                self.study_filter = StudyFilter::All;
                self.search.clear();
                self.status.clear();
            }
        });
        if previous_filter
            != (
                self.language_filter.clone(),
                self.state_filter,
                self.study_filter,
            )
        {
            self.status.clear();
        }
        let filtered = self.search.trim().to_lowercase();
        let cards = self.cards.as_deref().unwrap_or_default();
        let filtered: Vec<_> = cards
            .iter()
            .filter(|card| {
                card.matches(&filtered)
                    && language_matches(card, &self.language_filter)
                    && self.state_filter.matches(card)
                    && self.study_filter.matches(card)
            })
            .collect();
        let total = filtered.len();
        let pending = cards
            .iter()
            .filter(|card| anki::pending(card, &settings.learn))
            .count();
        let mut sync = false;
        let mut export = None;
        let can_mutate = self.sync.is_none() && self.export.is_none() && !self.tools.busy();
        let mut toggle = false;
        ui.horizontal_wrapped(|ui| {
            super::super::menu::controls_style(ui, p);
            if ui.button("新增词条").clicked() {
                self.editor = Some(detail::Editor::new(Card {
                    language: "en".into(),
                    source: settings.learn.source.clone(),
                    ..Card::default()
                }));
            }
            if settings.learn.anki_enabled {
                sync = pill(ui, '', "同步到 Anki", true, p);
                ui.add_enabled_ui(can_mutate, |ui| {
                    ui.menu_button("导出 .apkg", |ui| {
                        if ui.button("待导出的离线词条").clicked() {
                            export = Some(0);
                            ui.close_menu();
                        }
                        if ui.button("当前筛选中的离线词条").clicked() {
                            export = Some(1);
                            ui.close_menu();
                        }
                        if ui.button("全部离线词条").clicked() {
                            export = Some(2);
                            ui.close_menu();
                        }
                        ui.label("已关联 Anki 的词条请用同步更新。");
                    });
                });
            }
            if ui.button("回顾筛选结果").clicked() && !filtered.is_empty() {
                self.review = Some(review::Session::new(
                    filtered.iter().map(|card| (*card).clone()).collect(),
                ));
            }
            self.tools.menu(ui, can_mutate);
            if settings.learn.anki_enabled {
                let (mark, name) = if settings.learn.auto_sync {
                    ('', "自动同步：开")
                } else {
                    ('', "自动同步：关")
                };
                toggle = pill(ui, mark, name, false, p);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let summary = if self.status.is_empty() {
                    if settings.learn.anki_enabled {
                        format!("{total} / {} 个词 · 待同步 {pending}", cards.len())
                    } else {
                        format!("{total} / {} 个词", cards.len())
                    }
                } else {
                    self.status.clone()
                };
                ui.add(egui::Label::new(label(summary, 11.5, p.subtle)).truncate());
            });
        });
        let mut open = None;
        let mut remove = None;
        if total == 0 {
            ui.vertical_centered(|ui| {
                ui.add_space(18.0);
                ui.label(label(
                    if cards.is_empty() {
                        "还没有收藏词条"
                    } else {
                        "没有符合筛选条件的词条"
                    },
                    14.0,
                    p.secondary,
                ));
                ui.label(label(
                    "可在翻译或字幕中选词收藏，也可点「新增词条」手动填写。",
                    12.0,
                    p.subtle,
                ));
            });
        } else {
            egui::ScrollArea::vertical()
                .id_salt((
                    "wordbook-list",
                    &self.search,
                    &self.language_filter,
                    self.state_filter,
                    self.study_filter,
                ))
                .show_rows(ui, ROW_HEIGHT, total, |ui, range| {
                    for index in range {
                        let card = filtered[index];
                        match row(ui, card, p, settings.learn.anki_enabled) {
                            Some(RowClick::Remove) if can_mutate => remove = Some(card.clone()),
                            Some(RowClick::Lookup) => open = Some(card.clone()),
                            None | Some(RowClick::Remove) => {}
                        }
                    }
                });
        }
        let export_cards = export.map(|scope| {
            let selected: Vec<_> = if scope == 1 {
                filtered.into_iter().cloned().collect()
            } else {
                cards.to_vec()
            };
            selected
                .into_iter()
                .filter(|card| {
                    anki::file_exportable(card)
                        && (scope != 0 || card.exported < 1 || card.modified)
                })
                .collect::<Vec<_>>()
        });
        if let Some(card) = open {
            self.lookup = None;
            self.editor = Some(detail::Editor::new(card));
        }
        if let Some(card) = remove {
            match delete(&card) {
                Ok(()) => {
                    self.status.clear();
                    self.refresh();
                }
                Err(error) => self.status = format!("删除失败：{error}"),
            }
        }
        if toggle {
            settings.learn.auto_sync = !settings.learn.auto_sync;
            settings.save();
            self.next_sync = None;
            self.update(ui, &settings.learn);
        }
        if sync {
            self.start_sync(ui, &settings.learn, None, false);
        }
        if let Some(selected) = export_cards {
            if selected.is_empty() {
                self.status = "此范围没有待导出的离线词条；已关联 Anki 的词条请同步更新。".into();
            } else {
                let deck = settings.learn.deck().to_owned();
                self.export = Some(run(ui, move || {
                    let Some(path) = export_dialog()? else {
                        return Ok(None);
                    };
                    Ok(Some(anki::export(&deck, &selected, &path)?))
                }));
            }
        }
    }

    pub fn configure(&mut self, config: &LearnSettings) {
        if self.anki_enabled != config.anki_enabled {
            self.anki_enabled = config.anki_enabled;
            self.status.clear();
            self.state_filter = StateFilter::All;
            self.next_sync = None;
        }
        if !config.anki_enabled {
            if let Some(cancelled) = &self.sync_cancel {
                cancelled.store(true, Ordering::Relaxed);
            }
        }
    }

    fn update(&mut self, ui: &Ui, config: &LearnSettings) {
        self.configure(config);
        if let Some(result) = ready(&mut self.sync) {
            self.sync_cancel = None;
            if config.anki_enabled {
                match result {
                    Ok(Some(note)) => {
                        self.refresh();
                        self.status = note;
                    }
                    Ok(None) => {}
                    Err(error) => {
                        self.refresh();
                        self.status = format!("同步失败：{error}");
                    }
                }
            } else {
                self.refresh();
            }
        }
        if let Some(result) = ready(&mut self.export) {
            if config.anki_enabled {
                match result {
                    Ok(Some(total)) => {
                        self.refresh();
                        self.status = format!("已导出 {total} 张");
                    }
                    Ok(None) => {}
                    Err(error) => self.status = format!("导出失败：{error}"),
                }
            } else {
                self.refresh();
            }
        }
        let pending = self
            .cards
            .as_ref()
            .is_some_and(|cards| cards.iter().any(|card| anki::pending(card, config)));
        if config.anki_enabled
            && config.auto_sync
            && pending
            && !self.tools.busy()
            && self.export.is_none()
        {
            let now = Instant::now();
            if self.next_sync.is_none_or(|next| now >= next) {
                self.next_sync = Some(now + Duration::from_secs(20));
                self.start_sync(ui, config, None, true);
            }
            if let Some(next) = self.next_sync {
                ui.ctx()
                    .request_repaint_after(next.saturating_duration_since(now));
            }
        }
    }

    fn start_sync(&mut self, ui: &Ui, config: &LearnSettings, id: Option<i64>, silent: bool) {
        if !config.anki_enabled || self.sync.is_some() || self.export.is_some() || self.tools.busy()
        {
            return;
        }
        let cards: Vec<_> = self
            .cards
            .as_deref()
            .unwrap_or_default()
            .iter()
            .filter(|card| id.map_or(!silent || anki::pending(card, config), |id| card.id == id))
            .cloned()
            .collect();
        if cards.is_empty() {
            if !silent {
                self.status = "没有待同步的词".into();
            }
            return;
        }
        if !silent {
            self.status = format!("同步中（{}）…", cards.len());
        }
        let config = config.clone();
        let cancelled = Arc::new(AtomicBool::new(false));
        self.sync_cancel = Some(cancelled.clone());
        self.sync = Some(run(ui, move || {
            anki::push(&config, &cards, silent, &cancelled)
        }));
    }

    pub fn open_translation_lookup(
        &mut self,
        ui: &Ui,
        word: String,
        sentence: &str,
        translated: &str,
        config: &TranslateSettings,
        language: &str,
    ) {
        let word = word.trim().to_owned();
        if word.is_empty() || word.chars().count() > 120 {
            self.status = "查词限 1～120 字符，长内容仍可用于搜索。".into();
            return;
        }
        let language = if super::language_code(language).is_empty() {
            super::inferred_language(&word, "")
        } else {
            super::language_code(language)
        };
        self.open_find(ui, word, "", sentence, translated, config.clone(), language);
    }

    // Keep the immediate-mode drawing/context parameters explicit.
    #[allow(clippy::too_many_arguments)]
    fn open_find(
        &mut self,
        ui: &Ui,
        word: String,
        reading: &str,
        sentence: &str,
        zh: &str,
        service: TranslateSettings,
        language: &str,
    ) {
        if word.is_empty() {
            return;
        }
        if self.cards.is_none() {
            self.refresh();
        }
        let candidate = Card {
            word: word.clone(),
            language: language.into(),
            ..Card::default()
        };
        if let Some(existing) = self
            .cards
            .as_ref()
            .and_then(|cards| cards.iter().find(|card| card.same_entry(&candidate)))
            .cloned()
        {
            self.lookup = None;
            self.editor = Some(detail::Editor::new(existing));
            return;
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        let job = find_job(
            ui,
            &word,
            reading,
            &format!("原文：{sentence}\n译文：{zh}"),
            &service,
            language,
            cancelled.clone(),
        );
        self.lookup = Some(Find {
            card: Card {
                word: word.clone(),
                reading: reading.into(),
                sentence: sentence.into(),
                sentence_zh: zh.into(),
                language: language.into(),
                ..Card::default()
            },
            input: word.clone(),
            result: Lookup::default(),
            job: Some(job),
            status: String::new(),
            added: None,
            service,
            cancelled,
        });
    }

    pub fn show_lookup(&mut self, ui: &Ui, p: Palette, config: &LearnSettings) -> bool {
        let outcome = self
            .tools
            .show(ui, p, self.cards.as_deref().unwrap_or_default());
        if let Some(message) = outcome.message {
            self.status = message;
        }
        if outcome.restored {
            self.refresh();
            return true;
        }
        self.update(ui, config);
        if let Some(review) = &mut self.review {
            let changed = review.show(ui, p);
            if !review.is_open() {
                self.review = None;
            }
            if changed {
                self.refresh();
            }
            return false;
        }
        let can_save = self.sync.is_none() && self.export.is_none() && !self.tools.busy();
        if let Some(editor) = &mut self.editor {
            let saved = editor.show(ui, p, can_save, config.anki_enabled);
            if !editor.is_open() {
                self.editor = None;
            }
            if saved {
                self.refresh();
                self.status = "已保存到本地".into();
            }
            return false;
        }
        let Some(mut find) = self.lookup.take() else {
            return false;
        };
        if let Some(result) = ready(&mut find.job) {
            find.result = result;
            find.card.meaning = find
                .result
                .entries
                .first()
                .and_then(|entry| entry.glosses.first())
                .cloned()
                .unwrap_or_default();
            find.status.clear();
        }
        if let Some(added) = find.added {
            let delay = Duration::from_millis(700);
            if added.elapsed() >= delay {
                return false;
            }
            ui.ctx()
                .request_repaint_after(delay - added.elapsed().min(delay));
        }
        let head = find.result.entries.first();
        let word = head.map_or(&find.card.word, |entry| &entry.word);
        let reading = head.map_or(&find.card.reading, |entry| &entry.reading);
        let candidate = Card {
            word: word.clone(),
            language: find.card.language.clone(),
            ..Card::default()
        };
        let existing = self
            .cards
            .as_ref()
            .and_then(|cards| cards.iter().find(|card| card.same_entry(&candidate)))
            .cloned();
        let exists = existing.is_some();
        let mut open_existing = false;
        let mut close = false;
        let mut lookup = false;
        let mut add = false;
        let mut push = false;
        let mut manual = false;
        let extra_rows = usize::from(!find.status.is_empty())
            + usize::from(find.card.language.is_empty())
            + usize::from(find.input.trim() != find.card.word);
        let p = if p.tint == Palette::new("dark").tint {
            Palette::new("dark")
        } else {
            Palette::new("light")
        };
        let fill = if p.text.r() > 128 {
            Color32::from_rgb(20, 24, 28)
        } else {
            Color32::from_rgb(248, 249, 251)
        };
        let modal = egui::Modal::new(egui::Id::new("wordbook-lookup"))
            .frame(
                egui::Frame::new()
                    .fill(fill)
                    .stroke(Stroke::new(1.0, p.rim))
                    .corner_radius(18)
                    .inner_margin(20),
            )
            .show(ui.ctx(), |ui| {
                super::super::preferences::style(ui, p);
                ui.set_width((ui.ctx().screen_rect().width() - 88.0).clamp(280.0, 440.0));
                ui.horizontal(|ui| {
                    ui.label(label("查词与收藏", 18.0, p.text).strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        close = ui.button("关闭").clicked();
                    });
                });
                let field = edit(ui, &mut find.input, "输入单词或短语，回车重新查词", p);
                lookup = submitted(ui, field);
                ui.horizontal(|ui| {
                    ui.label("词语语言");
                    ui.add_enabled_ui(find.job.is_none(), |ui| {
                        egui::ComboBox::from_id_salt("collection-language")
                            .selected_text(if find.card.language.is_empty() {
                                "请选择"
                            } else {
                                language_title(&find.card.language)
                            })
                            .show_ui(ui, |ui| {
                                for (code, title) in super::LANGUAGES {
                                    ui.selectable_value(
                                        &mut find.card.language,
                                        (*code).into(),
                                        *title,
                                    );
                                }
                            });
                    });
                    lookup |= ui.button("重新查词").clicked();
                    if find.job.is_some() {
                        manual = ui.button("手动填写").clicked();
                    }
                    if !reading.is_empty() {
                        ui.label(label(reading, 12.0, p.secondary));
                    }
                });
                lookup &= !find.input.trim().is_empty() && find.input.trim().chars().count() <= 120;
                egui::ScrollArea::vertical()
                    .id_salt("collection-body")
                    .max_height(
                        (ui.ctx().screen_rect().height() - 250.0 - extra_rows as f32 * 24.0)
                            .max(80.0),
                    )
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if find.job.is_some() {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label("正在查询释义…");
                            });
                        } else {
                            if !find.result.error.is_empty() {
                                ui.label(label(
                                    format!(
                                        "未能自动查词：{}。可手动填写释义。",
                                        find.result.error
                                    ),
                                    12.0,
                                    p.secondary,
                                ));
                            }
                            ui.label("释义（可编辑）");
                            ui.add(
                                egui::TextEdit::multiline(&mut find.card.meaning)
                                    .desired_rows(4)
                                    .desired_width(ui.available_width())
                                    .font(egui::TextStyle::Body)
                                    .margin(egui::Margin::same(10))
                                    .hint_text("填写或修改此词在当前语境中的意思"),
                            );
                            if let Some(entry) = find.result.entries.first() {
                                ui.label(label(&entry.title, 11.0, p.subtle));
                            }
                        }
                        if !find.card.sentence.is_empty() {
                            ui.add_space(6.0);
                            ui.label(label("原句", 12.0, p.secondary));
                            ui.label(label(&find.card.sentence, 12.5, p.text));
                        }
                        if !find.card.sentence_zh.is_empty() {
                            ui.label(label(&find.card.sentence_zh, 12.0, p.secondary));
                        }
                    });
                if !find.status.is_empty() {
                    ui.add(egui::Label::new(label(&find.status, 12.0, p.accent)).truncate())
                        .on_hover_text(&find.status);
                }
                if find.card.language.is_empty() {
                    ui.label(label("请确认词语语言后收藏。", 12.0, p.secondary));
                }
                if find.input.trim() != find.card.word {
                    ui.label(label("词语已修改，请先重新查词。", 12.0, p.secondary));
                }
                ui.separator();
                if exists {
                    open_existing = ui.button("打开已有词条").clicked();
                } else {
                    let caption = if find.added.is_some() {
                        "已加入"
                    } else {
                        "加入单词本"
                    };
                    ui.add_enabled_ui(
                        can_save
                            && find.added.is_none()
                            && find.job.is_none()
                            && !find.card.meaning.trim().is_empty()
                            && !find.card.language.is_empty()
                            && find.input.trim() == find.card.word,
                        |ui| {
                            ui.horizontal_wrapped(|ui| {
                                add = pill(ui, '\u{e710}', caption, true, p);
                                if config.anki_enabled {
                                    push = pill(ui, '\u{e72c}', "加入并同步 Anki", false, p);
                                }
                            });
                        },
                    );
                }
            });
        if open_existing {
            self.editor = existing.map(detail::Editor::new);
            return false;
        }
        if close || modal.should_close() {
            return false;
        }
        if manual {
            find.use_manual();
        }
        if lookup {
            find.card.word = find.input.trim().to_owned();
            find.card.reading.clear();
            find.result = Lookup::default();
            find.card.meaning.clear();
            find.cancelled.store(true, Ordering::Relaxed);
            find.cancelled = Arc::new(AtomicBool::new(false));
            find.job = Some(find_job(
                ui,
                &find.card.word,
                "",
                &format!(
                    "原文：{}\n译文：{}",
                    find.card.sentence, find.card.sentence_zh
                ),
                &find.service,
                &find.card.language,
                find.cancelled.clone(),
            ));
        }
        if add || push {
            if let Some(head) = find.result.entries.first() {
                find.card.word.clone_from(&head.word);
                find.card.reading.clone_from(&head.reading);
                find.input.clone_from(&head.word);
            }
            find.card.source.clone_from(&config.source);
            match save(&find.card) {
                Ok(id) => {
                    self.refresh();
                    find.added = Some(Instant::now());
                    if push {
                        find.status = "同步中…".into();
                        self.start_sync(ui, config, Some(id), false);
                    } else if config.anki_enabled && config.auto_sync {
                        self.start_sync(ui, config, None, true);
                    }
                }
                Err(error) => find.status = format!("保存失败：{error}"),
            }
        }
        self.lookup = Some(find);
        false
    }
}

fn find_job(
    ui: &Ui,
    term: &str,
    reading: &str,
    context: &str,
    service: &TranslateSettings,
    language: &str,
    cancelled: Arc<AtomicBool>,
) -> Receiver<Lookup> {
    let term = term.to_owned();
    let reading = reading.to_owned();
    let context = format!(
        "词语语言：{}\n{context}",
        if language.is_empty() {
            "待确认"
        } else {
            language_title(language)
        }
    );
    let language = language.to_owned();
    let config = service.clone();
    run(ui, move || {
        if language == "ja" {
            let local = lookup(&term, &reading);
            if let Some(head) = local.entries.first() {
                return Lookup {
                    entries: vec![super::Entry {
                        title: "本地日语词典".into(),
                        word: head.word.clone(),
                        reading: head.reading.clone(),
                        glosses: vec![local.meaning()],
                    }],
                    error: String::new(),
                };
            }
        }
        match crate::services::translation::explain(&config, &term, &context, &cancelled) {
            Ok(raw) => {
                let definition = crate::services::translation::parse_definition(&raw);
                Lookup {
                    entries: vec![super::Entry {
                        title: "在线释义".into(),
                        word: term,
                        reading: definition.reading,
                        glosses: vec![definition.meaning],
                    }],
                    error: String::new(),
                }
            }
            Err(error) => Lookup {
                entries: Vec::new(),
                error,
            },
        }
    })
}

fn submitted(ui: &Ui, response: egui::Response) -> bool {
    response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
}

fn edit(ui: &mut Ui, input: &mut String, hint: &str, p: Palette) -> egui::Response {
    ui.scope(|ui| {
        let visuals = ui.visuals_mut();
        let widgets = &mut visuals.widgets;
        for visual in [
            &mut widgets.inactive,
            &mut widgets.hovered,
            &mut widgets.active,
        ] {
            visual.corner_radius = 16.into();
            visual.bg_stroke = Stroke::NONE;
            visual.expansion = 0.0;
        }
        visuals.selection.stroke = Stroke::NONE;
        ui.add_sized(
            [ui.available_width(), 32.0],
            egui::TextEdit::singleline(input)
                .hint_text(label(hint, 13.0, p.subtle))
                .font(FontId::proportional(13.0))
                .text_color(p.text)
                .background_color(p.card)
                .margin(egui::Margin::symmetric(14, 7)),
        )
    })
    .inner
}

fn pill(ui: &mut Ui, symbol: char, text: &str, primary: bool, p: Palette) -> bool {
    let color = if primary {
        Color32::from_rgb(20, 20, 24)
    } else {
        p.text.gamma_multiply(0.92)
    };
    let layout = ui
        .painter()
        .layout_no_wrap(text.to_owned(), FontId::proportional(12.5), color);
    let (rect, response) =
        ui.allocate_exact_size(vec2(layout.size().x + 46.0, 30.0), Sense::click());
    let fill = if primary {
        p.fill
    } else if response.hovered() {
        p.card.gamma_multiply(1.6)
    } else {
        p.card
    };
    ui.painter().rect_filled(rect.shrink(1.0), 14, fill);
    glyph(
        ui,
        pos2(rect.left() + 22.0, rect.center().y),
        symbol,
        13.0,
        color,
    );
    ui.painter().galley(
        pos2(rect.left() + 34.0, rect.center().y - 0.5 * layout.size().y),
        layout,
        color,
    );
    response.clicked()
}

enum RowClick {
    Lookup,
    Remove,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
enum StudyFilter {
    #[default]
    All,
    Unmastered,
    Mastered,
}
impl StudyFilter {
    fn title(self) -> &'static str {
        match self {
            Self::All => "全部掌握状态",
            Self::Unmastered => "未掌握",
            Self::Mastered => "已掌握",
        }
    }
    fn matches(self, card: &Card) -> bool {
        match self {
            Self::All => true,
            Self::Unmastered => !card.mastered,
            Self::Mastered => card.mastered,
        }
    }
}

const ROW_HEIGHT: f32 = 82.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
enum StateFilter {
    #[default]
    All,
    Pending,
    Exported,
    Synced,
    Modified,
    Failed,
}
impl StateFilter {
    const ALL: [Self; 6] = [
        Self::All,
        Self::Pending,
        Self::Exported,
        Self::Synced,
        Self::Modified,
        Self::Failed,
    ];
    fn title(self) -> &'static str {
        match self {
            Self::All => "全部状态",
            Self::Pending => "待同步",
            Self::Exported => "已导出",
            Self::Synced => "已同步 Anki",
            Self::Modified => "本地有修改",
            Self::Failed => "同步失败",
        }
    }
    fn matches(self, card: &Card) -> bool {
        match self {
            Self::All => true,
            Self::Modified => card.modified && card.sync_error.is_empty(),
            Self::Failed => !card.sync_error.is_empty(),
            Self::Pending => !card.modified && card.sync_error.is_empty() && card.exported == 0,
            Self::Exported => !card.modified && card.sync_error.is_empty() && card.exported == 1,
            Self::Synced => !card.modified && card.sync_error.is_empty() && card.exported >= 2,
        }
    }
}
fn language_matches(card: &Card, language: &str) -> bool {
    language.is_empty()
        || if language == "?" {
            card.language.is_empty()
        } else {
            card.language == language
        }
}
fn language_title(language: &str) -> &'static str {
    if language.is_empty() {
        "全部语言"
    } else {
        super::LANGUAGES
            .iter()
            .find(|(code, _)| *code == language)
            .map_or("待确认", |(_, title)| *title)
    }
}

fn row(ui: &mut Ui, card: &Card, p: Palette, anki_enabled: bool) -> Option<RowClick> {
    let (area, _) =
        ui.allocate_exact_size(vec2(ui.available_width() - 4.0, ROW_HEIGHT), Sense::hover());
    let r = area.shrink(1.0);
    let del = Rect::from_center_size(pos2(r.right() - 18.0, r.top() + 19.0), vec2(26.0, 26.0));
    let hit = ui.interact(
        Rect::from_min_max(r.min, pos2(del.left(), r.bottom())),
        ui.id().with(("word", card.id)),
        Sense::click(),
    );
    let delete = ui
        .interact(del, ui.id().with(("delete", card.id)), Sense::click())
        .on_hover_text("删除词条");
    ui.painter().rect_filled(
        r,
        14,
        p.card.gamma_multiply(if hit.hovered() || delete.hovered() {
            1.5
        } else {
            0.7
        }),
    );
    let status = if !anki_enabled {
        ""
    } else if !card.sync_error.is_empty() {
        "同步失败"
    } else if card.modified {
        "本地有修改"
    } else {
        match card.exported {
            value if value >= 2 => "Anki ✓",
            1 => "已导出",
            _ => "待同步",
        }
    };
    let status_rect = ui.painter().text(
        pos2(del.left() - 8.0, r.top() + 19.0),
        Align2::RIGHT_CENTER,
        status,
        FontId::proportional(11.0),
        p.subtle,
    );
    let language = if card.language.is_empty() {
        "待确认"
    } else {
        language_title(&card.language)
    };
    let language_rect = ui.painter().text(
        pos2(status_rect.left() - 10.0, r.top() + 19.0),
        Align2::RIGHT_CENTER,
        language,
        FontId::proportional(11.0),
        p.accent,
    );
    let word = if card.reading.is_empty() {
        format!("{}{}", if card.mastered { "✓ " } else { "" }, card.word)
    } else {
        format!(
            "{}{}  {}",
            if card.mastered { "✓ " } else { "" },
            card.word,
            card.reading
        )
    };
    line(
        ui,
        &word,
        pos2(r.left() + 14.0, r.top() + 9.0),
        language_rect.left() - r.left() - 25.0,
        15.0,
        p.text,
    );
    line(
        ui,
        card.meaning
            .lines()
            .find(|line| !line.trim().is_empty())
            .unwrap_or_default(),
        pos2(r.left() + 14.0, r.top() + 33.0),
        r.width() - 28.0,
        12.5,
        p.secondary,
    );
    let context = if !card.sentence.is_empty() {
        &card.sentence
    } else if !card.source.is_empty() {
        &card.source
    } else {
        "暂无原句"
    };
    line(
        ui,
        context,
        pos2(r.left() + 14.0, r.top() + 57.0),
        r.width() - 28.0,
        11.5,
        p.subtle,
    );
    if hit.hovered() || delete.hovered() {
        glyph(ui, del.center(), '\u{e711}', 11.0, p.subtle);
    }
    hit.clone().on_hover_text(format!(
        "{}\n{}\n{}",
        card.sentence,
        card.sentence_zh,
        if anki_enabled { &card.sync_error } else { "" }
    ));
    if delete.clicked() {
        Some(RowClick::Remove)
    } else if hit.clicked() {
        Some(RowClick::Lookup)
    } else {
        None
    }
}
fn line(ui: &Ui, text: &str, position: egui::Pos2, width: f32, size: f32, color: Color32) {
    let mut job = LayoutJob::simple(
        text.replace(['\r', '\n'], " "),
        FontId::proportional(size),
        color,
        width.max(1.0),
    );
    job.wrap.max_rows = 1;
    let galley = ui.painter().layout_job(job);
    ui.painter().galley(position, galley, color);
}

#[cfg(test)]
// Fixtures are mutated step by step to exercise state transitions.
#[allow(clippy::field_reassign_with_default)]
mod translation_tests {
    use super::*;

    #[test]
    fn anki_switch_hides_controls_and_states_and_blocks_background_sync() {
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx);
        let mut settings = Settings::default();
        settings.learn.auto_sync = true;
        let mut view = View::default();
        view.cards = Some(vec![Card {
            id: 1,
            word: "test".into(),
            language: "en".into(),
            meaning: "meaning".into(),
            exported: 2,
            sync_error: "Anki connection failed".into(),
            ..Default::default()
        }]);
        for enabled in [false, true, false] {
            settings.learn.anki_enabled = enabled;
            // Avoid making network requests while checking the enabled layout.
            settings.learn.auto_sync = !enabled;
            let mut shapes = Vec::new();
            for _ in 0..3 {
                shapes = ctx
                    .run(
                        egui::RawInput {
                            screen_rect: Some(Rect::from_min_size(
                                egui::Pos2::ZERO,
                                vec2(900.0, 600.0),
                            )),
                            ..Default::default()
                        },
                        |ctx| {
                            egui::CentralPanel::default().show(ctx, |ui| {
                                view.show(ui, Palette::new("dark"), &mut settings);
                            });
                        },
                    )
                    .shapes;
            }
            let text = shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) => Some(text.galley.text()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n");
            for control in [
                "同步到 Anki",
                "自动同步",
                "导出 .apkg",
                "同步失败",
                "全部状态",
            ] {
                assert_eq!(text.contains(control), enabled, "{control}: {text}");
            }
            assert!(text.contains("回顾筛选结果") && text.contains("备份 / 恢复"));
            assert!(view.sync.is_none());
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        view.sync_cancel = Some(cancelled.clone());
        view.anki_enabled = true;
        view.state_filter = StateFilter::Failed;
        view.status = "同步失败".into();
        view.configure(&LearnSettings::default());
        assert!(cancelled.load(Ordering::Relaxed));
        assert!(view.status.is_empty());
        assert!(matches!(view.state_filter, StateFilter::All));
    }

    #[test]
    fn switching_to_manual_detaches_late_dictionary_results_without_losing_context() {
        let (send, receive) = std::sync::mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let mut find = Find {
            card: Card {
                word: "memory".into(),
                meaning: "手填释义".into(),
                sentence: "source".into(),
                sentence_zh: "语境".into(),
                language: "en".into(),
                ..Default::default()
            },
            input: "memory".into(),
            result: Lookup::default(),
            job: Some(receive),
            status: String::new(),
            added: None,
            service: TranslateSettings::default(),
            cancelled: cancelled.clone(),
        };
        find.use_manual();
        assert!(cancelled.load(Ordering::Relaxed));
        assert!(find.job.is_none());
        assert!(
            send.send(Lookup::default()).is_err(),
            "late results must have no receiver"
        );
        assert_eq!(find.card.meaning, "手填释义");
        assert_eq!(find.card.sentence, "source");
        assert_eq!(find.card.sentence_zh, "语境");
    }

    #[test]
    fn language_status_and_context_search_filters_keep_modified_entries_distinct() {
        let english = Card {
            word: "memory".into(),
            language: "en".into(),
            note: "important note".into(),
            sentence_zh: "记忆的语境".into(),
            source: "video".into(),
            ..Default::default()
        };
        assert!(english.matches("important"));
        assert!(english.matches("记忆"));
        assert!(english.matches("video"));
        assert!(language_matches(&english, "en"));
        assert!(!language_matches(&english, "ja"));
        let mut item = english;
        assert!(StateFilter::Pending.matches(&item));
        item.exported = 2;
        assert!(StateFilter::Synced.matches(&item));
        item.modified = true;
        assert!(StateFilter::Modified.matches(&item));
        assert!(!StateFilter::Synced.matches(&item));
        item.language.clear();
        assert!(language_matches(&item, "?"));
        assert!(!language_matches(&item, "zh"));
    }

    #[test]
    fn virtual_list_reaches_entries_after_two_hundred_without_rendering_every_row() {
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx);
        let mut view = View::default();
        view.cards = Some(
            (0..500)
                .map(|id| Card {
                    id,
                    word: format!("word{id:04}"),
                    language: "en".into(),
                    meaning: "definition".into(),
                    sentence: "original context".into(),
                    ..Default::default()
                })
                .collect(),
        );
        let mut settings = Settings::default();
        let mut last = Vec::new();
        for frame in 0..6 {
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(640.0, 460.0))),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        if frame == 3 {
                            let id = ui.make_persistent_id(egui::Id::new((
                                "wordbook-list",
                                &view.search,
                                &view.language_filter,
                                view.state_filter,
                                view.study_filter,
                            )));
                            let mut state = egui::scroll_area::State::load(ctx, id).unwrap();
                            state.offset.y = 100000.0;
                            state.store(ctx, id);
                        }
                        view.show(ui, Palette::new("dark"), &mut settings);
                    });
                },
            );
            last = output.shapes;
        }
        let texts: Vec<_> = last
            .iter()
            .filter_map(|shape| {
                if let egui::Shape::Text(text) = &shape.shape {
                    Some(text.galley.text())
                } else {
                    None
                }
            })
            .collect();
        assert!(
            texts.iter().any(|text| text.contains("word0499")),
            "last entry must remain reachable: {texts:?}"
        );
        assert!(
            texts.iter().filter(|text| text.starts_with("word")).count() < 20,
            "only visible rows should be drawn"
        );
    }

    #[test]
    fn lookup_with_manual_meaning_and_context_fits_a_small_viewport() {
        for language in ["en", ""] {
            let ctx = egui::Context::default();
            crate::theme::install_fonts(&ctx);
            let mut view = View::default();
            view.cards = Some(Vec::new());
            view.lookup = Some(Find {
                card: Card {
                    word: "memory".into(),
                    language: language.into(),
                    meaning: "释义\n".repeat(50),
                    sentence: "context ".repeat(100),
                    sentence_zh: "语境译文".into(),
                    ..Default::default()
                },
                input: "new term".into(),
                result: Lookup {
                    entries: Vec::new(),
                    error: "请先配置翻译服务的 API Key".into(),
                },
                job: None,
                status: "保存失败：同语言下已有此词，请打开已有词条编辑".into(),
                added: None,
                service: TranslateSettings::default(),
                cancelled: Arc::new(AtomicBool::new(false)),
            });
            let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(640.0, 420.0));
            for _ in 0..3 {
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            view.show_lookup(ui, Palette::new("dark"), &LearnSettings::default());
                        });
                    },
                );
            }
            let rect = egui::containers::AreaState::load(&ctx, egui::Id::new("wordbook-lookup"))
                .unwrap()
                .rect();
            assert!(screen.contains_rect(rect), "lookup must fit: {rect:?}");
            assert_eq!(
                view.lookup.as_ref().unwrap().card.meaning,
                "释义\n".repeat(50)
            );
        }
    }

    #[test]
    fn collecting_an_existing_word_opens_saved_details_without_starting_a_lookup() {
        for (word, language) in [("memory", "en"), ("猫", "ja"), ("语境", "zh")] {
            let ctx = egui::Context::default();
            let mut view = View::default();
            view.cards = Some(vec![Card {
                id: 42,
                word: word.into(),
                language: language.into(),
                meaning: "已保存的语境释义".into(),
                note: "已有笔记".into(),
                ..Default::default()
            }]);
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    view.open_translation_lookup(
                        ui,
                        word.into(),
                        "new sentence",
                        "新的译文",
                        &TranslateSettings::default(),
                        language,
                    );
                });
            });
            assert!(
                view.lookup.is_none(),
                "duplicate collection must not launch dictionary or API work"
            );
            assert!(view.editor.as_ref().is_some_and(|editor| editor.is_open()));
        }
    }

    #[test]
    fn online_definition_keeps_all_lines_and_context_and_cancels_on_close() {
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx);
        let (send, receive) = std::sync::mpsc::channel();
        let meaning = "一\n二\n三\n四\n五\n六\n七\n八";
        send.send(Lookup {
            entries: vec![super::super::Entry {
                title: "在线释义".into(),
                word: "memory".into(),
                reading: String::new(),
                glosses: vec![meaning.into()],
            }],
            error: String::new(),
        })
        .unwrap();
        let cancelled = Arc::new(AtomicBool::new(false));
        let mut view = View::default();
        view.cards = Some(Vec::new());
        view.lookup = Some(Find {
            card: Card {
                word: "memory".into(),
                sentence: "原文例句".into(),
                sentence_zh: "译文例句".into(),
                ..Default::default()
            },
            input: "memory".into(),
            result: Lookup::default(),
            job: Some(receive),
            status: String::new(),
            added: None,
            service: TranslateSettings::default(),
            cancelled: cancelled.clone(),
        });
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                view.show_lookup(ui, Palette::new("dark"), &LearnSettings::default());
            });
        });
        let find = view.lookup.as_ref().unwrap();
        assert_eq!(find.card.meaning, meaning);
        assert_eq!(find.card.sentence, "原文例句");
        assert_eq!(find.card.sentence_zh, "译文例句");
        view.keep_open(true);
        assert!(cancelled.load(Ordering::Relaxed));
    }
}
