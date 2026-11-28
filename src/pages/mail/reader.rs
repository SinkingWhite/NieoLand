use super::*;
#[derive(Clone, Default)]
pub(super) enum Content {
    #[default]
    Empty,
    Loading(mail::Summary),
    Failed(mail::Summary, String),
    Ready(std::sync::Arc<Message>),
}
impl Panel {
    pub(super) fn reader(&mut self, ui: &mut Ui, p: Palette) {
        let (alpha, moving) = self
            .reader_fade
            .frame(self.reader_revision, ui.input(|i| i.time));
        if self.reader_fade.visible == self.reader_revision {
            self.reader_display = if let Some(summary) = &self.reading {
                if let Some(error) = &self.read_error {
                    Content::Failed(summary.clone(), error.clone())
                } else {
                    Content::Loading(summary.clone())
                }
            } else {
                self.message.clone().map(Content::Ready).unwrap_or_default()
            };
        }
        if moving {
            ui.ctx().request_repaint();
        }
        let display = self.reader_display.clone();
        ui.scope(|ui| {
            ui.multiply_opacity(alpha);
            if moving {
                ui.disable();
            }
            match display {
                Content::Empty => {
                    ui.label(RichText::new("选择一封邮件开始阅读").color(p.secondary));
                }
                Content::Loading(summary) => {
                    egui::ScrollArea::vertical()
                        .id_salt("mail-reader-loading")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(&summary.subject)
                                    .size(15.0)
                                    .strong()
                                    .color(p.text),
                            );
                            ui.label(RichText::new(&summary.from).size(12.0).color(p.secondary));
                            ui.add_space(12.0);
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label("正在加载邮件正文…");
                            });
                            let width = ui.available_width();
                            for fraction in [1.0, 0.86, 0.94, 0.62] {
                                let (rect, _) = ui.allocate_exact_size(
                                    egui::vec2(width * fraction, 9.0),
                                    egui::Sense::hover(),
                                );
                                ui.painter().rect_filled(rect, 4.5, p.track);
                                ui.add_space(7.0);
                            }
                        });
                }
                Content::Failed(summary, error) => {
                    egui::ScrollArea::vertical()
                        .id_salt("mail-reader-error")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(&summary.subject)
                                    .size(15.0)
                                    .strong()
                                    .color(p.text),
                            );
                            ui.label(error);
                            if ui
                                .add_enabled(!self.busy(), egui::Button::new("重试加载正文"))
                                .clicked()
                            {
                                self.begin_read(ui.ctx(), summary);
                            }
                        });
                }
                Content::Ready(message) => self.message_reader(ui, p, message),
            }
        });
    }
    fn message_reader(&mut self, ui: &mut Ui, p: Palette, message: std::sync::Arc<Message>) {
        egui::ScrollArea::vertical()
            .id_salt("mail-reader")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(&message.summary.subject)
                            .size(15.0)
                            .strong()
                            .color(p.text),
                    );
                    if let Some(code) = &message.summary.verification_code {
                        super::super::code_badge::show(ui, p, code, 22.0);
                    }
                });
                ui.label(format!("发件人：{}", message.summary.from));
                ui.label(format!("收件人：{}", message.to));
                ui.label(
                    RichText::new(&message.summary.date)
                        .size(11.0)
                        .color(p.secondary),
                );
                ui.add_enabled_ui(self.job.is_none(), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if let Some(trash) = self
                            .folders
                            .iter()
                            .find(|f| {
                                f.role == "trash" || {
                                    let label = f.label.to_lowercase();
                                    label.contains("trash")
                                        || label.contains("deleted")
                                        || label.contains("垃圾")
                                        || label.contains("已删除")
                                }
                            })
                            .filter(|f| f.name != self.folder)
                            .cloned()
                        {
                            if ui.button("移到垃圾箱").clicked() {
                                if let Some(account) = self.current() {
                                    let source = self.folder.clone();
                                    let row = message.summary.clone();
                                    self.start(ui.ctx(), "移动邮件", move || {
                                        mail::move_message(&account, &source, &row, &trash.name)?;
                                        mail::sync(&account, &source, 100)?;
                                        Ok(Outcome::Updated("邮件已移到垃圾箱。".into()))
                                    });
                                    self.message = None;
                                }
                            }
                        }
                        if ui.button("回复").clicked() {
                            self.compose = Some(Draft {
                                id: mail::new_id(),
                                to: message.reply_to.clone(),
                                subject: if message
                                    .summary
                                    .subject
                                    .to_lowercase()
                                    .starts_with("re:")
                                {
                                    message.summary.subject.clone()
                                } else {
                                    format!("Re: {}", message.summary.subject)
                                },
                                body: format!(
                                    "\n\n—— 原邮件 ——\n{}\n{}",
                                    message.summary.from, message.body
                                ),
                                reply_id: message.message_id.clone(),
                                ..Default::default()
                            });
                            self.send_confirm = false;
                        }
                        if ui
                            .button(if message.summary.starred {
                                "取消星标"
                            } else {
                                "星标"
                            })
                            .clicked()
                        {
                            self.flag(ui.ctx(), &message, true, !message.summary.starred);
                        }
                        if ui
                            .button(if message.summary.seen {
                                "标为未读"
                            } else {
                                "标为已读"
                            })
                            .clicked()
                        {
                            self.flag(ui.ctx(), &message, false, !message.summary.seen);
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        egui::ComboBox::from_id_salt("mail-move")
                            .selected_text(
                                self.folders
                                    .iter()
                                    .find(|f| f.name == self.move_target)
                                    .map(|f| f.label.as_str())
                                    .unwrap_or("移至文件夹…"),
                            )
                            .width(135.0)
                            .show_ui(ui, |ui| {
                                for folder in &self.folders {
                                    if folder.name != self.folder {
                                        ui.selectable_value(
                                            &mut self.move_target,
                                            folder.name.clone(),
                                            &folder.label,
                                        );
                                    }
                                }
                            });
                        if ui
                            .add_enabled(!self.move_target.is_empty(), egui::Button::new("移动"))
                            .clicked()
                        {
                            if let Some(account) = self.current() {
                                let source = self.folder.clone();
                                let target = self.move_target.clone();
                                let row = message.summary.clone();
                                self.start(ui.ctx(), "移动邮件", move || {
                                    mail::move_message(&account, &source, &row, &target)?;
                                    mail::sync(&account, &source, 100)?;
                                    Ok(Outcome::Updated("邮件已移动。".into()))
                                });
                                self.message = None;
                            }
                        }
                    });
                });
                ui.separator();
                ui.add(
                    egui::Label::new(super::super::code_badge::highlighted(
                        &message.body,
                        message.summary.verification_code.as_deref(),
                        p,
                    ))
                    .wrap()
                    .selectable(true),
                );
                if !message.attachments.is_empty() {
                    ui.separator();
                    ui.label("附件");
                }
                for (index, attachment) in message.attachments.iter().enumerate() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(format!(
                            "{} · {:.1} KiB",
                            attachment.name,
                            attachment.size as f64 / 1024.0
                        ));
                        if ui
                            .add_enabled(self.job.is_none(), egui::Button::new("保存附件"))
                            .clicked()
                        {
                            let message = message.clone();
                            self.start(ui.ctx(), "保存附件", move || {
                                let path = mail::save_attachment(&message, index)?;
                                Ok(Outcome::Updated(format!("附件已保存：{}", path.display())))
                            });
                        }
                    });
                }
                if !message.attachments.is_empty() && ui.button("打开附件目录").clicked() {
                    crate::native::open(crate::settings::data_dir().join("mail-attachments"));
                }
            });
    }
}
