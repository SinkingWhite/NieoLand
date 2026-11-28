use super::*;
impl Panel {
    pub(super) fn account_form(&mut self, ui: &mut Ui, p: Palette) {
        let mut account = self.account_form.take().unwrap_or_default();
        let existing = !account.id.is_empty();
        let mut back = false;
        let mut login = false;
        let mut remove = false;
        egui::ScrollArea::vertical().id_salt("mail-account-form").auto_shrink([false,false]).show(ui,|ui|{
            ui.horizontal(|ui|{ui.heading(if existing{"管理邮箱"}else{"添加邮箱"});if ui.add_enabled(self.job.is_none(),egui::Button::new("返回邮箱")).clicked(){back=true;}});
            ui.label(RichText::new("凭据由当前 Windows 用户加密保存，连接时始终验证 TLS 证书。").size(12.0).color(p.secondary));
            ui.add_enabled_ui(self.job.is_none(),|ui|{
                ui.horizontal_wrapped(|ui|{ui.label("快速填写");for name in ["QQ","163","126","Gmail","Outlook","iCloud"]{if ui.button(name).clicked(){account.preset(name);}}});
                field(ui,"邮箱地址",&mut account.address,false);
                ui.checkbox(&mut account.oauth,"使用 OAuth2 访问令牌（手动提供）");
                field(ui,if account.oauth{"OAuth2 访问令牌"}else{"密码／应用专用密码／邮箱授权码"},&mut account.secret,true);
                if account.oauth{ui.label(RichText::new("Outlook 通常要求 OAuth；此处填写已有的 IMAP／SMTP 访问令牌，不提供网页登录及令牌自动续期。令牌过期后需更新。").size(12.0).color(p.secondary));}
                else{ui.label(RichText::new("请在邮箱网站开启 IMAP／SMTP。QQ、163、126 使用授权码；Gmail、iCloud 使用应用专用密码。").size(12.0).color(p.secondary));}
                ui.separator();ui.label(RichText::new("收信 · IMAP TLS").strong());
                field(ui,"IMAP 服务器",&mut account.imap_host,false);
                ui.horizontal(|ui|{ui.label("端口");ui.add(egui::DragValue::new(&mut account.imap_port).range(1..=65535));});
                ui.label(RichText::new("仅支持直接 TLS（通常为 993），不使用明文 IMAP。").size(11.0).color(p.secondary));
                ui.label(RichText::new("发信 · SMTP").strong());field(ui,"SMTP 服务器",&mut account.smtp_host,false);
                ui.horizontal_wrapped(|ui|{ui.label("端口");ui.add(egui::DragValue::new(&mut account.smtp_port).range(1..=65535));ui.checkbox(&mut account.smtp_starttls,"强制 STARTTLS（通常为 587）");});
                ui.checkbox(&mut account.save_sent_copy,"发送后另存已发送副本（服务器不会自动保存时开启）");
                ui.separator();ui.checkbox(&mut account.auto_receive,"后台自动收取收件箱");
                ui.horizontal(|ui|{ui.label("收取间隔");ui.add(egui::DragValue::new(&mut account.interval).range(30..=1800).suffix(" 秒"));});
                ui.label(RichText::new("应用运行时，即使收起或切换页面也会继续收取。正文和草稿保存在本机，移除邮箱会清除此邮箱的本地缓存。").size(12.0).color(p.secondary));
                ui.horizontal_wrapped(|ui|{
                    if ui.button(if existing{"验证登录并保存"}else{"登录并收取"}).clicked(){login=true;}
                    if existing&&ui.button("移除邮箱").clicked(){self.remove_confirm=true;}
                });
                if self.remove_confirm{
                    ui.label("确认移除此邮箱和本机缓存？服务器上的邮件不会删除。");
                    ui.horizontal(|ui| {
                        if ui.button("确认移除").clicked() { remove = true; }
                        if ui.button("取消").clicked() { self.remove_confirm = false; }
                    });
                }
            });
            self.status(ui,p);
        });
        if remove {
            match mail::remove_account(&account.id) {
                Ok(()) => {
                    self.status = "邮箱已移除。".into();
                    self.remove_confirm = false;
                    self.message = None;
                    self.load();
                    return;
                }
                Err(e) => self.status = e,
            }
        }
        if !back {
            self.account_form = Some(account.clone());
        }
        if login {
            match account.validate() {
                Ok(()) => self.start(ui.ctx(), "登录邮箱", move || {
                    mail::login(account).map(Outcome::Login)
                }),
                Err(e) => self.status = e,
            }
        }
    }
    pub(super) fn composer(&mut self, ui: &mut Ui, p: Palette) {
        let Some(mut draft) = self.compose.take() else {
            return;
        };
        let mut close = false;
        let mut send = false;
        let mut changed = false;
        egui::ScrollArea::vertical()
            .id_salt("mail-compose")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_enabled_ui(self.job.is_none(), |ui| {
                    ui.horizontal(|ui| {
                        ui.heading("撰写邮件");
                        if ui.button("保存并返回").clicked() {
                            close = true;
                        }
                    });
                    changed |= field(ui, "收件人（多个地址用逗号分隔）", &mut draft.to, false);
                    changed |= field(ui, "抄送", &mut draft.cc, false);
                    changed |= field(ui, "主题", &mut draft.subject, false);
                    let response = ui.add(
                        egui::TextEdit::multiline(&mut draft.body)
                            .desired_width(ui.available_width())
                            .desired_rows(7)
                            .hint_text("邮件正文"),
                    );
                    changed |= response.changed();
                    ui.separator();
                    ui.label("附件");
                    ui.horizontal_wrapped(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.attachment_path)
                                .desired_width((ui.available_width() - 65.0).max(100.0))
                                .hint_text("填写附件的完整文件路径"),
                        );
                        if ui.button("添加").clicked() {
                            let path = self.attachment_path.trim().trim_matches('"');
                            if std::path::Path::new(path).is_file() {
                                draft.attachments.push(path.into());
                                self.attachment_path.clear();
                                changed = true;
                            } else {
                                self.status = "附件路径无效，请填写现有文件的完整路径。".into();
                            }
                        }
                    });
                    let mut remove = None;
                    for (index, path) in draft.attachments.iter().enumerate() {
                        ui.horizontal_wrapped(|ui| {
                            ui.add(egui::Label::new(path).wrap());
                            if ui.button("移除").clicked() {
                                remove = Some(index);
                            }
                        });
                    }
                    if let Some(index) = remove {
                        draft.attachments.remove(index);
                        changed = true;
                    }
                    ui.label(
                        RichText::new(
                            "草稿自动保存在本机；附件在发送时读取，正文与附件合计最多 20 MiB。",
                        )
                        .size(11.0)
                        .color(p.secondary),
                    );
                    if changed {
                        self.send_confirm = false;
                    }
                    if ui.button("准备发送").clicked() {
                        self.send_confirm = true;
                    }
                    if self.send_confirm {
                        ui.label(format!("确认发送至：{}", draft.to));
                        if !draft.cc.trim().is_empty() {
                            ui.label(format!("抄送：{}", draft.cc));
                        }
                        ui.horizontal(|ui| {
                            if ui.button("确认发送").clicked() {
                                send = true;
                            }
                            if ui.button("继续编辑").clicked() {
                                self.send_confirm = false;
                            }
                        });
                    }
                });
            });
        if changed || close || send {
            if let Err(e) = mail::save_draft(&self.account_id, &draft) {
                self.status = e;
                close = false;
                send = false;
            }
        }
        if send {
            if let Some(account) = self.current() {
                let outgoing = draft.clone();
                self.start(ui.ctx(), "发送邮件", move || {
                    mail::send(&account, &outgoing).map(Outcome::Sent)
                });
            }
        }
        if !close {
            self.compose = Some(draft);
        }
    }
}
fn field(ui: &mut Ui, label: &str, value: &mut String, password: bool) -> bool {
    let label = ui.label(label);
    ui.add(
        egui::TextEdit::singleline(value)
            .password(password)
            .desired_width(ui.available_width()),
    )
    .labelled_by(label.id)
    .changed()
}
