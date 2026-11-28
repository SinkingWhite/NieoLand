use super::{label, ready, run, Card, Result};
use crate::theme::Palette;
use egui::Ui;
use std::sync::mpsc::Receiver;

enum Event {
    Backup(Option<(usize, std::path::PathBuf)>),
    Prepared(Option<super::super::backup::Prepared>),
    Restored(String),
}
#[derive(Default)]
pub(super) struct Tools {
    job: Option<Receiver<Result<Event>>>,
    prepared: Option<super::super::backup::Prepared>,
}
#[derive(Default)]
pub(super) struct Update {
    pub message: Option<String>,
    pub restored: bool,
}
impl Tools {
    pub fn busy(&self) -> bool {
        self.job.is_some() || self.prepared.is_some()
    }
    pub fn cancel_preview(&mut self) {
        self.prepared = None;
    }
    pub fn menu(&mut self, ui: &mut Ui, enabled: bool) {
        ui.add_enabled_ui(enabled && !self.busy(), |ui| {
            ui.menu_button("备份 / 恢复", |ui| {
                if ui.button("备份完整词库").clicked() {
                    ui.close_menu();
                    self.job = Some(run(ui, || {
                        let Some(path) = super::super::backup_dialog()? else {
                            return Ok(Event::Backup(None));
                        };
                        let count = super::super::backup::write(&path)?;
                        Ok(Event::Backup(Some((count, path))))
                    }));
                }
                if ui.button("从备份合并恢复").clicked() {
                    ui.close_menu();
                    self.job = Some(run(ui, || {
                        let Some(path) = super::super::restore_dialog()? else {
                            return Ok(Event::Prepared(None));
                        };
                        Ok(Event::Prepared(Some(super::super::backup::prepare(&path)?)))
                    }));
                }
            });
        });
    }
    pub fn show(&mut self, parent: &Ui, p: Palette, current: &[Card]) -> Update {
        let mut update = Update::default();
        if let Some(result) = ready(&mut self.job) {
            match result {
                Ok(Event::Backup(Some((count, path)))) => {
                    update.message = Some(format!("已备份 {count} 条：{}", path.display()))
                }
                Ok(Event::Prepared(plan)) => self.prepared = plan,
                Ok(Event::Restored(message)) => {
                    update.message = Some(format!("{message}。"));
                    update.restored = true;
                }
                Ok(Event::Backup(None)) => {}
                Err(error) => update.message = Some(format!("备份／恢复失败：{error}")),
            }
        }
        if let Some(plan) = &self.prepared {
            let (added, skipped) = plan.counts(current);
            let mut confirm = false;
            let mut cancel = false;
            let p = if p.tint == Palette::new("dark").tint {
                Palette::new("dark")
            } else {
                Palette::new("light")
            };
            let color = if p.text.r() > 128 {
                egui::Color32::from_rgb(20, 24, 28)
            } else {
                egui::Color32::from_rgb(248, 249, 251)
            };
            let modal = egui::Modal::new(egui::Id::new("wordbook-restore-preview"))
                .frame(
                    egui::Frame::new()
                        .fill(color)
                        .corner_radius(18)
                        .inner_margin(20),
                )
                .show(parent.ctx(), |ui| {
                    super::super::super::preferences::style(ui, p);
                    ui.set_width((ui.ctx().screen_rect().width() - 88.0).clamp(280.0, 440.0));
                    ui.label(label("合并恢复词库", 18.0, p.text).strong());
                    ui.add(egui::Label::new(label(
                        plan.path.file_name().unwrap_or_default().to_string_lossy(),
                        12.0,
                        p.secondary,
                    )).truncate());
                    ui.add_space(8.0);
                    egui::ScrollArea::vertical()
                        .id_salt("wordbook-restore-summary")
                        .max_height((ui.ctx().screen_rect().height() - 220.0).max(90.0))
                        .show(ui, |ui| {
                            ui.label(format!("新增 {added} 条 · 保留并跳过 {skipped} 条"));
                            let missing_media = plan.missing_media(current);
                            if missing_media > 0 {
                                ui.label(format!("备份缺少 {missing_media} 个媒体引用，恢复时将清除这些引用，文字仍保留。"));
                            }
                            ui.label("同名同语言或相同关联标记的词条保留本地版本，不覆盖现有内容。恢复前会自动保存一份完整备份。");
                            ui.label("恢复后请先检查合并的词条内容。");
                        });
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        confirm = ui.add_enabled(
                            added > 0,
                            egui::Button::new("确认恢复").min_size(egui::vec2(100.0, 34.0)),
                        ).clicked();
                        cancel = ui.button("取消").clicked();
                    });
                });
            if confirm {
                let plan = self.prepared.take().unwrap();
                self.job = Some(run(parent, move || {
                    Ok(Event::Restored(super::super::backup::restore(plan)?))
                }));
            } else if cancel || modal.should_close() {
                self.prepared = None;
            }
        }
        update
    }
}
