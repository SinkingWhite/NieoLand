use crate::{
    services::mail::{self, Account, Draft, Folder, Message, Snapshot},
    theme::Palette,
};
use egui::{RichText, Ui};
use std::{
    sync::mpsc::Receiver,
    time::{Duration, Instant},
};
mod forms;
mod reader;
enum Outcome {
    Login(Account),
    Read(Box<Message>),
    Updated(String),
    Sent(String),
}
#[derive(Default)]
pub(super) struct Panel {
    accounts: Vec<Account>,
    account_id: String,
    folder: String,
    folders: Vec<Folder>,
    snapshot: Snapshot,
    message: Option<std::sync::Arc<Message>>,
    reading: Option<mail::Summary>,
    read_error: Option<String>,
    reader_revision: u64,
    reader_display: reader::Content,
    reader_fade: super::transition::Swap,
    job_operation: &'static str,
    job: Option<Receiver<Result<Outcome, String>>>,
    status: String,
    checked: Option<Instant>,
    initialized: bool,
    query: String,
    unread: bool,
    starred: bool,
    limit: usize,
    account_form: Option<Account>,
    compose: Option<Draft>,
    attachment_path: String,
    send_confirm: bool,
    remove_confirm: bool,
    move_target: String,
    show_drafts: bool,
}
impl Panel {
    fn current(&self) -> Option<Account> {
        self.accounts
            .iter()
            .find(|a| a.id == self.account_id)
            .cloned()
    }
    fn start(
        &mut self,
        ctx: &egui::Context,
        operation: &'static str,
        job: impl FnOnce() -> Result<Outcome, String> + Send + 'static,
    ) {
        if self.job.is_some() {
            return;
        }
        self.job_operation = operation;
        self.status = "正在处理…".into();
        let wake = ctx.clone();
        self.job = Some(crate::services::task(
            move || wake.request_repaint(),
            move || mail::guarded(operation, job),
        ));
    }
    fn load(&mut self) {
        match mail::accounts() {
            Ok(rows) => self.accounts = rows,
            Err(e) => {
                self.status = e;
                return;
            }
        }
        if !self.accounts.iter().any(|a| a.id == self.account_id) {
            self.account_id = self
                .accounts
                .first()
                .map(|a| a.id.clone())
                .unwrap_or_default();
            self.message = None;
            self.reading = None;
            self.read_error = None;
            self.reader_revision += 1;
            self.folder = "INBOX".into();
            self.limit = 100;
            self.show_drafts = false;
        }
        if self.folder.is_empty() {
            self.folder = "INBOX".into();
        }
        if self.limit == 0 {
            self.limit = 100;
        }
        if !self.account_id.is_empty() {
            match mail::folders(&self.account_id) {
                Ok(rows) => self.folders = rows,
                Err(e) => self.status = e,
            }
            match mail::snapshot(&self.account_id, &self.folder) {
                Ok(row) => {
                    if let Some(message) = &mut self.message {
                        if let Some(summary) = row.messages.iter().find(|m| {
                            m.uid == message.summary.uid && m.validity == message.summary.validity
                        }) {
                            if message.summary != *summary {
                                std::sync::Arc::make_mut(message).summary = summary.clone();
                            }
                        }
                    }
                    self.snapshot = row;
                }
                Err(e) => self.status = e,
            }
        } else {
            self.folders.clear();
            self.snapshot = Snapshot::default();
        }
    }
    fn refresh(&mut self, ctx: &egui::Context) {
        if let Some(account) = self.current() {
            let folder = self.folder.clone();
            let limit = self.limit;
            self.start(ctx, "刷新邮件", move || {
                mail::sync(&account, &folder, limit)?;
                Ok(Outcome::Updated("邮件已更新。".into()))
            });
        }
    }
    pub(super) fn busy(&self) -> bool {
        self.job.is_some()
    }
    pub(super) fn poll(&mut self, ctx: &egui::Context) {
        let result = self.job.as_ref().and_then(|job| match job.try_recv() {
            Ok(result) => Some(result),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                Some(Err("邮件任务已结束，请重试。".into()))
            }
        });
        if let Some(result) = result {
            self.job = None;
            match result {
                Ok(Outcome::Login(account)) => {
                    self.account_id = account.id;
                    self.folder = "INBOX".into();
                    self.limit = 100;
                    self.message = None;
                    self.reading = None;
                    self.read_error = None;
                    self.reader_revision += 1;
                    self.show_drafts = false;
                    self.account_form = None;
                    self.status = "登录成功，正在收取收件箱…".into();
                    self.load();
                    self.refresh(ctx);
                }
                Ok(Outcome::Read(message)) => {
                    self.reading = None;
                    self.read_error = None;
                    self.reader_revision += 1;
                    self.status.clear();
                    if !message.summary.seen {
                        self.flag(ctx, &message, false, true);
                    }
                    self.message = Some(std::sync::Arc::new(*message));
                }
                Ok(Outcome::Updated(text)) => {
                    self.status = text;
                    self.load();
                }
                Ok(Outcome::Sent(text)) => {
                    self.status = text;
                    self.compose = None;
                    self.send_confirm = false;
                    self.load();
                }
                Err(e) => {
                    if self.job_operation == "阅读邮件" {
                        self.read_error = Some(e.clone());
                        self.reader_revision += 1;
                    }
                    self.status = e;
                }
            }
        }
    }
    pub(super) fn show(&mut self, ui: &mut Ui, p: Palette) {
        super::preferences::style(ui, p);
        super::menu::style(ui, p);
        if !self.initialized {
            self.load();
            self.initialized = true;
        }
        self.poll(ui.ctx());
        if self
            .checked
            .is_none_or(|at| at.elapsed() >= Duration::from_secs(1))
        {
            self.load();
            self.checked = Some(Instant::now());
        }
        ui.ctx().request_repaint_after(Duration::from_secs(1));
        if self.account_form.is_some() {
            self.account_form(ui, p);
            return;
        }
        if self.accounts.is_empty() {
            ui.add_space(18.0);
            ui.heading("连接你的邮箱");
            ui.label("登录后可阅读、回复、撰写邮件，并在灵动岛收起时自动收取新邮件。");
            ui.label(RichText::new("支持已开启 IMAP 的邮箱；QQ、163 等请使用邮箱提供的授权码，Gmail／iCloud 使用应用专用密码。").size(12.0).color(p.secondary));
            if ui.button("添加邮箱").clicked() {
                self.account_form = Some(Account::default());
            }
            self.status(ui, p);
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(self.job.is_none() && self.compose.is_none(), |ui| {
                let before = self.account_id.clone();
                egui::ComboBox::from_id_salt("mail-account")
                    .selected_text(self.current().map(|a| a.address).unwrap_or_default())
                    .width(190.0)
                    .show_ui(ui, |ui| {
                        for a in &self.accounts {
                            ui.selectable_value(&mut self.account_id, a.id.clone(), &a.address);
                        }
                    });
                if before != self.account_id {
                    self.folder = "INBOX".into();
                    self.message = None;
                    self.reading = None;
                    self.read_error = None;
                    self.reader_revision += 1;
                    self.limit = 100;
                    self.query.clear();
                    self.load();
                }
                if ui.button("管理邮箱").clicked() {
                    self.account_form = self.current();
                    self.remove_confirm = false;
                }
                if ui.button("＋ 添加").clicked() {
                    self.account_form = Some(Account::default());
                }
            });
            if ui
                .add_enabled(
                    self.job.is_none(),
                    egui::Button::new(
                        RichText::new("\u{e72c}").font(crate::theme::icon_font(15.0)),
                    ),
                )
                .on_hover_text("刷新当前文件夹")
                .clicked()
            {
                self.refresh(ui.ctx());
            }
            if ui
                .add_enabled(
                    self.job.is_none() && self.compose.is_none(),
                    egui::Button::new("写邮件"),
                )
                .clicked()
            {
                self.compose = Some(Draft {
                    id: mail::new_id(),
                    ..Default::default()
                });
                self.send_confirm = false;
            }
        });
        self.status(ui, p);
        if self.compose.is_some() {
            self.composer(ui, p);
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(self.job.is_none(), |ui| {
                let before = self.folder.clone();
                egui::ComboBox::from_id_salt("mail-folder")
                    .selected_text(
                        self.folders
                            .iter()
                            .find(|f| f.name == self.folder)
                            .map(|f| f.label.as_str())
                            .unwrap_or("收件箱"),
                    )
                    .width(130.0)
                    .show_ui(ui, |ui| {
                        for f in &self.folders {
                            ui.selectable_value(&mut self.folder, f.name.clone(), &f.label);
                        }
                    });
                if before != self.folder {
                    self.message = None;
                    self.reading = None;
                    self.read_error = None;
                    self.reader_revision += 1;
                    self.limit = 100;
                    self.show_drafts = false;
                    self.load();
                    self.refresh(ui.ctx());
                }
                ui.toggle_value(&mut self.show_drafts, "本地草稿");
            });
            ui.checkbox(&mut self.unread, "未读");
            ui.checkbox(&mut self.starred, "星标");
            ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text("搜索已收取的主题／发件人")
                    .desired_width(190.0),
            );
        });
        if self.show_drafts {
            self.draft_list(ui);
            return;
        }
        let updated = if self.snapshot.updated > 0 {
            chrono::DateTime::from_timestamp(self.snapshot.updated as i64, 0)
                .map(|d| {
                    d.with_timezone(&chrono::Local)
                        .format("%H:%M:%S")
                        .to_string()
                })
                .unwrap_or_default()
        } else {
            "尚未收取".into()
        };
        let mode = self
            .current()
            .map(|a| {
                if a.auto_receive {
                    format!("自动收取 {} 秒", a.interval.clamp(30, 1800))
                } else {
                    "自动收取已关闭".into()
                }
            })
            .unwrap_or_default();
        ui.label(
            RichText::new(format!(
                "{mode} · 更新 {updated} · 已加载 {} / {} 封",
                self.snapshot.messages.len(),
                self.snapshot.total
            ))
            .size(11.0)
            .color(p.secondary),
        );
        if !self.snapshot.error.is_empty() {
            ui.label(
                RichText::new(&self.snapshot.error)
                    .size(12.0)
                    .color(p.secondary),
            );
        }
        ui.separator();
        if ui.available_width() < 500.0 {
            if self.message.is_some() || self.reading.is_some() {
                if ui.button("返回列表").clicked() {
                    self.message = None;
                    self.reading = None;
                    self.read_error = None;
                    self.reader_revision += 1;
                }
                self.reader(ui, p);
            } else {
                self.list(ui, p);
            }
        } else {
            let width = (ui.available_width() * 0.38).min(235.0);
            let height = ui.available_height();
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(width, height),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        self.list(ui, p);
                    },
                );
                ui.separator();
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), height),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        self.reader(ui, p);
                    },
                );
            });
        }
    }
    fn status(&self, ui: &mut Ui, p: Palette) {
        if !self.status.is_empty() {
            ui.label(RichText::new(&self.status).size(12.0).color(p.secondary));
            if self.status.contains("异常中断") && ui.small_button("复制错误信息").clicked()
            {
                ui.ctx().copy_text(self.status.clone());
            }
        }
    }
    fn list(&mut self, ui: &mut Ui, p: Palette) {
        egui::ScrollArea::vertical()
            .id_salt("mail-list")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let query = self.query.to_lowercase();
                let rows: Vec<_> = self
                    .snapshot
                    .messages
                    .iter()
                    .filter(|m| {
                        (!self.unread || !m.seen)
                            && (!self.starred || m.starred)
                            && (query.is_empty()
                                || m.subject.to_lowercase().contains(&query)
                                || m.from.to_lowercase().contains(&query))
                    })
                    .cloned()
                    .collect();
                if rows.is_empty() {
                    ui.label("暂无符合条件的邮件");
                    if self.snapshot.updated == 0 {
                        ui.label("点击刷新收取，或等待自动收取。");
                    }
                }
                for row in rows {
                    let selected = self
                        .reading
                        .as_ref()
                        .or_else(|| self.message.as_ref().map(|m| &m.summary))
                        .is_some_and(|m| m.uid == row.uid && m.validity == row.validity);
                    let title = format!(
                        "{}{}{}",
                        if row.seen { "" } else { "● " },
                        if row.starred { "★ " } else { "" },
                        row.subject
                    );
                    let response = ui
                        .horizontal(|ui| {
                            let badge_width = row
                                .verification_code
                                .as_ref()
                                .map(|code| code.len() as f32 * 10.0 + 24.0)
                                .unwrap_or(0.0);
                            let width = (ui.available_width()
                                - badge_width
                                - if badge_width > 0.0 { 8.0 } else { 0.0 })
                            .max(40.0);
                            let response = ui
                                .add_enabled_ui(self.job.is_none(), |ui| {
                                    ui.add_sized(
                                        egui::vec2(width, 30.0),
                                        egui::Button::new(
                                            RichText::new(title).size(13.0).color(p.text),
                                        )
                                        .selected(selected)
                                        .wrap(),
                                    )
                                })
                                .inner;
                            if let Some(code) = &row.verification_code {
                                super::code_badge::show(ui, p, code, 16.0);
                            }
                            response
                        })
                        .inner;
                    ui.add(
                        egui::Label::new(RichText::new(&row.from).size(11.0).color(p.secondary))
                            .truncate(),
                    )
                    .on_hover_text(&row.from);
                    ui.label(RichText::new(&row.date).size(10.5).color(p.secondary));
                    ui.add_space(7.0);
                    if response.clicked() {
                        self.begin_read(ui.ctx(), row);
                    }
                }
                if self.snapshot.messages.len() < self.snapshot.total
                    && self.limit < 1000
                    && ui
                        .add_enabled(self.job.is_none(), egui::Button::new("加载更多（100 封）"))
                        .clicked()
                {
                    self.limit = (self.limit + 100).min(1000);
                    self.refresh(ui.ctx());
                }
            });
    }
    fn begin_read(&mut self, ctx: &egui::Context, summary: mail::Summary) {
        if self.busy() {
            return;
        }
        if let Some(account) = self.current() {
            self.reading = Some(summary.clone());
            self.read_error = None;
            self.reader_revision += 1;
            let folder = self.folder.clone();
            self.start(ctx, "阅读邮件", move || {
                mail::read_message(&account, &folder, &summary).map(|m| Outcome::Read(Box::new(m)))
            });
        }
    }
    pub(super) fn open_notice(&mut self, ctx: &egui::Context, notice: &crate::notices::Notice) {
        let Some(target) = notice.mail.as_ref() else {
            return;
        };
        if self.busy() {
            return;
        }
        self.account_id = target.account.clone();
        self.folder = target.folder.clone();
        self.message = None;
        self.reading = None;
        self.read_error = None;
        self.compose = None;
        self.account_form = None;
        self.show_drafts = false;
        self.query.clear();
        self.unread = false;
        self.starred = false;
        self.load();
        self.initialized = true;
        if self.account_id != target.account {
            self.status = "此通知对应的邮箱已移除。".into();
            return;
        }
        let summary = self
            .snapshot
            .messages
            .iter()
            .find(|m| m.uid == target.uid && m.validity == target.validity)
            .cloned()
            .unwrap_or(mail::Summary {
                uid: target.uid,
                validity: target.validity,
                subject: notice.title.clone(),
                from: notice.body.clone(),
                ..Default::default()
            });
        self.begin_read(ctx, summary);
    }
    fn flag(&mut self, ctx: &egui::Context, message: &Message, star: bool, value: bool) {
        if let Some(account) = self.current() {
            let folder = self.folder.clone();
            let summary = message.summary.clone();
            self.start(ctx, "更新邮件标记", move || {
                mail::set_flag(&account, &folder, &summary, star, value)?;
                Ok(Outcome::Updated("邮件标记已更新。".into()))
            });
        }
    }
    fn draft_list(&mut self, ui: &mut Ui) {
        egui::ScrollArea::vertical()
            .id_salt("mail-drafts")
            .show(ui, |ui| match mail::drafts(&self.account_id) {
                Ok(rows) => {
                    if rows.is_empty() {
                        ui.label("暂无本地草稿");
                    }
                    for draft in rows {
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .button(if draft.subject.is_empty() {
                                    "（无主题草稿）"
                                } else {
                                    &draft.subject
                                })
                                .clicked()
                            {
                                self.compose = Some(draft.clone());
                                self.send_confirm = false;
                            }
                            if ui.button("删除草稿").clicked() {
                                if let Err(e) = mail::delete_draft(&self.account_id, &draft.id) {
                                    self.status = e;
                                }
                            }
                        });
                    }
                }
                Err(e) => self.status = e,
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn completion_is_drained_without_opening_mail_page_and_disconnects_release_busy_state() {
        let ctx = egui::Context::default();
        let mut panel = Panel::default();
        let (sender, receiver) = std::sync::mpsc::channel();
        panel.job = Some(receiver);
        assert!(panel.busy());
        sender.send(Err("offline".into())).unwrap();
        panel.poll(&ctx);
        assert!(!panel.busy());
        assert_eq!(panel.status, "offline");
        let (sender, receiver) = std::sync::mpsc::channel();
        panel.job = Some(receiver);
        drop(sender);
        panel.poll(&ctx);
        assert!(!panel.busy());
        assert!(panel.status.contains("重试"));
    }
    #[test]
    fn reading_errors_keep_the_requested_mail_and_success_advances_transition() {
        let ctx = egui::Context::default();
        let mut panel = Panel {
            job_operation: "阅读邮件",
            reading: Some(mail::Summary {
                uid: 12,
                validity: 77,
                ..Default::default()
            }),
            ..Default::default()
        };
        let (sender, receiver) = std::sync::mpsc::channel();
        panel.job = Some(receiver);
        sender.send(Err("offline".into())).unwrap();
        panel.poll(&ctx);
        assert_eq!(panel.reading.as_ref().unwrap().uid, 12);
        assert_eq!(panel.read_error.as_deref(), Some("offline"));
        let revision = panel.reader_revision;
        let (sender, receiver) = std::sync::mpsc::channel();
        panel.job = Some(receiver);
        sender
            .send(Ok(Outcome::Read(Box::new(Message {
                summary: mail::Summary {
                    uid: 12,
                    seen: true,
                    ..Default::default()
                },
                ..Default::default()
            }))))
            .unwrap();
        panel.poll(&ctx);
        assert!(panel.reading.is_none());
        assert!(panel.read_error.is_none());
        assert!(panel.reader_revision > revision);
        assert_eq!(panel.message.as_ref().unwrap().summary.uid, 12);
    }
    #[test]
    fn mailbox_states_fit_small_windows_without_network_or_real_accounts() {
        for theme in ["dark", "light"] {
            for width in [420.0, 640.0, 800.0] {
                for state in [
                    "empty", "list", "reader", "account", "compose", "loading", "failed",
                ] {
                    let ctx = egui::Context::default();
                    crate::theme::install_fonts(&ctx);
                    let mut panel = Panel {
                        initialized: true,
                        limit: 100,
                        ..Default::default()
                    };
                    let mut account = Account {
                        address: "person.with.long.name@example.com".into(),
                        id: "test-only".into(),
                        secret: "fixture".into(),
                        ..Default::default()
                    };
                    account.preset("QQ");
                    if state != "empty" {
                        panel.accounts = vec![account.clone()];
                        panel.account_id = account.id.clone();
                        panel.folder = "INBOX".into();
                        panel.folders = vec![Folder {
                            name: "INBOX".into(),
                            label: "收件箱".into(),
                            ..Default::default()
                        }];
                    }
                    let summary = mail::Summary {
                        subject: "一封用于测试窄窗口布局的较长中文邮件主题，包含项目更新和附件"
                            .into(),
                        from: "Sender with a long display name <sender@example.com>".into(),
                        uid: 11,
                        validity: 77,
                        verification_code: Some("A1B2C3D4".into()),
                        code_checked: true,
                        date: "2026-11-28T12:00:00+08:00".into(),
                        ..Default::default()
                    };
                    if state == "list" || state == "reader" {
                        panel.snapshot = Snapshot {
                            messages: vec![summary.clone(); 8],
                            updated: 1,
                            total: 8,
                            error: "网络不可用，显示已缓存的邮件内容。".into(),
                        };
                    }
                    if state == "loading" || state == "failed" {
                        panel.reading = Some(summary.clone());
                        if state == "failed" {
                            panel.read_error = Some("暂时无法读取正文，请重试。".into());
                        }
                    }
                    if state == "reader" {
                        panel.message = Some(std::sync::Arc::new(Message {
                            summary,
                            to: account.address.clone(),
                            body: "邮件正文\n".repeat(200),
                            attachments: vec![mail::Attachment {
                                name: "example.txt".into(),
                                size: 12,
                            }],
                            ..Default::default()
                        }));
                    }
                    if state == "account" {
                        panel.account_form = Some(account);
                    }
                    if state == "compose" {
                        panel.compose = Some(Draft {
                            id: "test-draft".into(),
                            subject: "Test".into(),
                            body: "Test body".into(),
                            ..Default::default()
                        });
                    }
                    for _ in 0..2 {
                        panel.checked = Some(Instant::now());
                        let _ = ctx.run(
                            egui::RawInput {
                                screen_rect: Some(egui::Rect::from_min_size(
                                    egui::Pos2::ZERO,
                                    egui::vec2(width, 400.0),
                                )),
                                ..Default::default()
                            },
                            |ctx| {
                                egui::CentralPanel::default().show(ctx, |ui| {
                                    let bounds = ui.max_rect();
                                    panel.show(ui, Palette::new(theme));
                                    assert_eq!(
                                        ui.visuals().override_text_color,
                                        Some(Palette::new(theme).text)
                                    );
                                    assert!(
                                        ui.visuals().extreme_bg_color.a() < 255,
                                        "input backgrounds must use glass theme"
                                    );
                                    assert!(
                                        ui.visuals().widgets.inactive.bg_fill.a() < 255,
                                        "buttons and checkboxes must not inherit opaque defaults"
                                    );
                                    assert!(
                                        ui.min_rect().right() <= bounds.right() + 1.0,
                                        "{theme} {width} {state}: {:?}",
                                        ui.min_rect()
                                    );
                                    assert!(
                                        ui.min_rect().bottom() <= bounds.bottom() + 1.0,
                                        "height {theme} {width} {state}: {:?}",
                                        ui.min_rect()
                                    );
                                });
                            },
                        );
                        assert!(panel.job.is_none());
                    }
                }
            }
        }
    }
}
