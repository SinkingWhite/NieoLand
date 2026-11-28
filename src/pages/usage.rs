use super::{
    label,
    provider_icons::{self, Brand},
    run,
};
#[path = "usage_overview.rs"]
mod overview;
use crate::{
    services::{
        self,
        usage::{
            self,
            platforms::{self, Provider},
            Balance, QuotaSnapshot,
        },
    },
    settings::{Settings, TranslateSettings},
    theme::Palette,
};
use egui::Ui;
use std::{
    sync::mpsc::Receiver,
    time::{Duration, Instant},
};

type ReadingResult<T> = (Result<T, String>, u64, Option<String>);

struct Reading<T> {
    value: Option<T>,
    job: Option<Receiver<ReadingResult<T>>>,
    error: Option<String>,
    fetched_at: Option<u64>,
    attempted: Option<Instant>,
    scope: Option<String>,
    simulated_loading: bool,
}
impl<T> Default for Reading<T> {
    fn default() -> Self {
        Self {
            value: None,
            job: None,
            error: None,
            fetched_at: None,
            attempted: None,
            scope: None,
            simulated_loading: false,
        }
    }
}
impl<T> Reading<T> {
    fn busy(&self) -> bool {
        self.job.is_some() || self.simulated_loading
    }
    fn poll(&mut self) {
        let Some(job) = &self.job else {
            return;
        };
        let result = match job.try_recv() {
            Ok(value) => value,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                (Err("查询进程已结束，请重试。".into()), usage::epoch(), None)
            }
        };
        self.job = None;
        if self.scope != result.2 {
            self.value = None;
            self.fetched_at = None;
            self.scope = result.2;
        }
        self.apply(result.0, result.1);
    }
    fn apply(&mut self, result: Result<T, String>, now: u64) {
        match result {
            Ok(value) => {
                self.value = Some(value);
                self.fetched_at = Some(now);
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }
    fn due(&self, automatic: bool, interval: Duration) -> bool {
        self.job.is_none()
            && self
                .attempted
                .is_none_or(|last| automatic && last.elapsed() >= interval)
    }
    fn start(&mut self, ui: &Ui, task: impl FnOnce() -> Result<T, String> + Send + 'static)
    where
        T: Send + 'static,
    {
        self.start_scoped(ui, move || (task(), None));
    }
    fn start_scoped(
        &mut self,
        ui: &Ui,
        task: impl FnOnce() -> (Result<T, String>, Option<String>) + Send + 'static,
    ) where
        T: Send + 'static,
    {
        if self.job.is_none() {
            self.attempted = Some(Instant::now());
            self.job = Some(run(ui, move || {
                let (result, scope) = task();
                (result, usage::epoch(), scope)
            }));
        }
    }
    fn status(&self, now: u64) -> String {
        let age = self.fetched_at.map(|at| {
            let elapsed = now.saturating_sub(at);
            if elapsed < 60 {
                "刚刚".into()
            } else if elapsed < 3600 {
                format!("{} 分钟前", elapsed / 60)
            } else {
                format!("{} 小时前", elapsed / 3600)
            }
        });
        match (self.busy(), self.error.is_some(), age) {
            (true, _, Some(age)) => format!("刷新中 · 上次成功 {age}"),
            (true, _, None) => "正在读取…".into(),
            (_, true, Some(age)) => format!("上次成功数据 · {age}"),
            (_, true, None) => "暂不可用".into(),
            (_, _, Some(age)) => format!("{age}更新"),
            _ => "尚未读取".into(),
        }
    }
}
struct LocalTokens {
    input: u64,
    output: u64,
    codex: Option<u64>,
}
#[derive(Default)]
pub(super) struct Panel {
    deepseek: Reading<Balance>,
    codex: Reading<QuotaSnapshot>,
    local: Reading<LocalTokens>,
    source: Option<(String, String)>,
    platforms: Vec<(Provider, Reading<QuotaSnapshot>)>,
    simulation_active: bool,
    plan_regions: Option<(String, String)>,
    navigation: Option<overview::Target>,
}
impl Panel {
    fn configure(&mut self, settings: &Settings) {
        let regions = (
            settings.usage.glm_region.clone(),
            settings.usage.minimax_region.clone(),
        );
        if let Some(previous) = &self.plan_regions {
            for (provider, state) in &mut self.platforms {
                if (*provider == Provider::Glm && previous.0 != regions.0)
                    || (*provider == Provider::MiniMax && previous.1 != regions.1)
                {
                    *state = Reading::default();
                }
            }
        }
        self.plan_regions = Some(regions);

        let source = (
            settings.translate.base_url.clone(),
            settings.translate.api_key.clone(),
        );
        if self.source.as_ref() != Some(&source) {
            // Drop the previous receiver so another credential's delayed response cannot appear here.
            self.deepseek = Reading::default();
            self.source = Some(source);
        }
    }

    pub fn show(&mut self, ui: &mut Ui, p: Palette, settings: &Settings) {
        let simulation = usage::simulation::read();
        self.show_with_simulation(ui, p, settings, simulation.as_ref());
    }
    fn show_with_simulation(
        &mut self,
        ui: &mut Ui,
        p: Palette,
        settings: &Settings,
        simulation: Option<&usage::simulation::Simulation>,
    ) {
        if self.simulation_active && simulation.is_none() {
            *self = Self::default();
        }
        self.simulation_active = simulation.is_some();
        self.configure(settings);
        let config = &settings.usage;
        if self.platforms.is_empty() {
            self.platforms = Provider::ALL
                .into_iter()
                .map(|provider| (provider, Reading::default()))
                .collect();
        }
        if let Some(mock) = &simulation {
            mock_reading(&mut self.deepseek, mock.balance(), mock);
            mock_reading(&mut self.codex, mock.quota("Codex", 0), mock);
            for (index, (provider, state)) in self.platforms.iter_mut().enumerate() {
                mock_reading(state, mock.quota(provider.name(), index + 1), mock);
            }
            mock_reading(
                &mut self.local,
                Some(LocalTokens {
                    input: 13469,
                    output: 35183,
                    codex: Some(406677899),
                }),
                mock,
            );
            ui.label(
                label(
                    format!("模拟额度 · {} · 不查询真实账户", mock.label()),
                    12.0,
                    p.accent,
                )
                .strong(),
            );
            ui.ctx().request_repaint_after(Duration::from_millis(500));
        }
        for (provider, state) in &mut self.platforms {
            if enabled(*provider, config) {
                state.poll();
            } else {
                *state = Reading::default();
            }
        }
        if config.deepseek_enabled {
            self.deepseek.poll();
        } else {
            self.deepseek = Reading::default();
        }
        if config.codex_enabled {
            self.codex.poll();
        } else {
            self.codex = Reading::default();
        }
        self.local.poll();
        let interval = Duration::from_secs(config.refresh_seconds.clamp(60, 1800));
        let mut refresh = false;
        ui.horizontal(|ui| {
            ui.label(label("账户额度", 15.0, p.text).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                refresh = refresh_icon(
                    ui,
                    p,
                    self.deepseek.busy()
                        || self.codex.busy()
                        || self.platforms.iter().any(|(_, state)| state.busy()),
                    "刷新全部已开启的平台",
                );
                ui.label(label(
                    if config.auto_refresh {
                        format!("每 {} 分钟更新", interval.as_secs() / 60)
                    } else {
                        "手动刷新".into()
                    },
                    11.5,
                    p.secondary,
                ));
            });
        });
        ui.add_space(6.0);
        if config.deepseek_enabled
            && !self.simulation_active
            && (refresh || self.deepseek.due(config.auto_refresh, interval))
        {
            self.refresh_deepseek(ui, &settings.translate);
        }
        if config.codex_enabled
            && !self.simulation_active
            && (refresh || self.codex.due(config.auto_refresh, interval))
        {
            self.refresh_codex(ui);
        }
        for (provider, state) in &mut self.platforms {
            if !self.simulation_active
                && enabled(*provider, config)
                && (refresh || state.due(config.auto_refresh, interval))
            {
                let provider = *provider;
                let config = config.clone();
                state.start_scoped(ui, move || platforms::fetch(provider, &config));
            }
        }
        if !self.simulation_active
            && config.show_local_tokens
            && (refresh || self.local.due(config.auto_refresh, interval))
        {
            self.local.start(ui, || {
                let app = services::Usage::read();
                Ok(LocalTokens {
                    input: app.input,
                    output: app.output,
                    codex: services::latest_codex_tokens(),
                })
            });
        }
        let now = usage::epoch();
        let entries = overview::entries(&self.deepseek, &self.codex, &self.platforms, config, now);
        if self
            .navigation
            .is_some_and(|target| !entries.iter().any(|entry| entry.target == target))
        {
            self.navigation = None;
        }
        let jump = overview::show(ui, p, &entries, self.navigation);
        if let Some(target) = jump {
            self.navigation = Some(target);
        }
        if !config.deepseek_enabled
            && !config.codex_enabled
            && self
                .platforms
                .iter()
                .all(|(provider, _)| !enabled(*provider, config))
        {
            ui.add_space(12.0);
            ui.label(label("尚未开启额度项", 15.0, p.text).strong());
            ui.label(label(
                "前往「设置 → 用量」选择要显示的平台。",
                12.0,
                p.secondary,
            ));
        }
        let mut retry_deepseek = false;
        let mut retry_codex = false;
        egui::ScrollArea::vertical()
            .id_salt("usage-providers")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if config.deepseek_enabled {
                    let response = card(
                        ui,
                        p,
                        self.navigation == Some(overview::Target::DeepSeek),
                        |ui| {
                            retry_deepseek =
                                heading(ui, "DeepSeek", Brand::DeepSeek, &self.deepseek, p, now);
                            if let Some(balance) = &self.deepseek.value {
                                ui.label(label(
                                    if balance.available {
                                        "账户可用余额"
                                    } else {
                                        "账户余额不可用于调用"
                                    },
                                    12.0,
                                    p.secondary,
                                ));
                                for row in &balance.rows {
                                    ui.label(
                                        label(
                                            format!("{} {}", row.currency, row.total),
                                            26.0,
                                            p.text,
                                        )
                                        .strong(),
                                    );
                                    ui.horizontal_wrapped(|ui| {
                                        if let Some(value) = &row.topped_up {
                                            ui.label(label(
                                                format!("充值余额 {value}"),
                                                12.0,
                                                p.secondary,
                                            ));
                                        }
                                        if let Some(value) = &row.granted {
                                            ui.label(label(
                                                format!("赠金余额 {value}"),
                                                12.0,
                                                p.secondary,
                                            ));
                                        }
                                    });
                                }
                            }
                            error(ui, &self.deepseek, p);
                            ui.add_space(3.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.label(label("来源：DeepSeek 官方余额接口", 11.0, p.subtle));
                                ui.hyperlink_to("账户明细", "https://platform.deepseek.com/usage");
                            });
                        },
                    );
                    if jump == Some(overview::Target::DeepSeek) {
                        ui.scroll_to_rect(response.rect, Some(egui::Align::Min));
                    }
                }
                if config.codex_enabled {
                    let response = card(
                        ui,
                        p,
                        self.navigation == Some(overview::Target::Codex),
                        |ui| {
                            retry_codex = heading(ui, "Codex", Brand::Codex, &self.codex, p, now);
                            quota_content(ui, self.codex.value.as_ref(), p, now, "额外点数 ");
                            error(ui, &self.codex, p);
                            ui.horizontal_wrapped(|ui| {
                                ui.label(label("来源：本机 Codex 登录账户", 11.0, p.subtle));
                                ui.hyperlink_to(
                                    "官方用量",
                                    "https://chatgpt.com/codex/settings/usage",
                                );
                            });
                        },
                    );
                    if jump == Some(overview::Target::Codex) {
                        ui.scroll_to_rect(response.rect, Some(egui::Align::Min));
                    }
                }
                for (provider, state) in &mut self.platforms {
                    if !enabled(*provider, config) {
                        continue;
                    }
                    let target = overview::Target::Platform(*provider);
                    let response = card(ui, p, self.navigation == Some(target), |ui| {
                        let retry =
                            heading(ui, provider.name(), Brand::from(*provider), state, p, now);
                        quota_content(ui, state.value.as_ref(), p, now, "");
                        error(ui, state, p);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(label(
                                format!("来源：{}", source_label(*provider, config)),
                                11.0,
                                p.subtle,
                            ));
                            ui.hyperlink_to("官方用量", dashboard(*provider, config));
                        });
                        if retry && !self.simulation_active {
                            let provider = *provider;
                            let config = config.clone();
                            state.start_scoped(ui, move || platforms::fetch(provider, &config));
                        }
                    });
                    if jump == Some(target) {
                        ui.scroll_to_rect(response.rect, Some(egui::Align::Min));
                    }
                }
                if config.show_local_tokens {
                    ui.collapsing("本机 Token 记录", |ui| {
                        ui.label(label(
                            "本机记录用于查看使用规模，不代表套餐额度或账单。",
                            11.5,
                            p.secondary,
                        ));
                        if let Some(tokens) = &self.local.value {
                            ui.label(format!(
                                "NieoLand 累计 {} tokens",
                                usage::count(tokens.input.saturating_add(tokens.output))
                            ));
                            ui.label(label(
                                format!(
                                    "输入 {} · 输出 {} · 包含所有翻译服务",
                                    usage::count(tokens.input),
                                    usage::count(tokens.output)
                                ),
                                11.5,
                                p.secondary,
                            ));
                            ui.label(tokens.codex.map_or_else(
                                || "Codex 最近会话暂无记录".into(),
                                |n| format!("Codex 最近会话 {} tokens", usage::count(n)),
                            ));
                        } else {
                            ui.label("正在读取本机记录…");
                        }
                    });
                }
            });
        if retry_deepseek {
            self.refresh_deepseek(ui, &settings.translate);
        }
        if retry_codex {
            self.refresh_codex(ui);
        }
        if config.auto_refresh {
            let next = [self.deepseek.attempted, self.codex.attempted]
                .into_iter()
                .chain(
                    self.platforms
                        .iter()
                        .filter(|(provider, _)| enabled(*provider, config))
                        .map(|(_, state)| state.attempted),
                )
                .flatten()
                .map(|at| interval.saturating_sub(at.elapsed()))
                .min()
                .unwrap_or(interval);
            ui.ctx()
                .request_repaint_after(next.max(Duration::from_secs(1)));
        }
        ui.ctx().request_repaint_after(Duration::from_secs(2));
    }
    fn refresh_deepseek(&mut self, ui: &Ui, config: &TranslateSettings) {
        if self.simulation_active {
            return;
        }
        let config = config.clone();
        self.deepseek.start(ui, move || usage::deepseek(&config));
    }
    fn refresh_codex(&mut self, ui: &Ui) {
        if self.simulation_active {
            return;
        }
        self.codex.start(ui, services::codex_limits);
    }
}
fn mock_reading<T>(
    reading: &mut Reading<T>,
    value: Option<T>,
    mock: &usage::simulation::Simulation,
) {
    *reading = Reading::default();
    if value.is_some() {
        reading.fetched_at = Some(mock.sampled_at());
    }
    reading.simulated_loading = mock.scenario == usage::simulation::Scenario::Loading;
    reading.value = value;
    reading.error = mock.error();
    reading.attempted = Some(Instant::now());
}
fn source_label(provider: Provider, config: &crate::settings::UsageSettings) -> String {
    let region = match provider {
        Provider::Glm => Some(&config.glm_region),
        Provider::MiniMax => Some(&config.minimax_region),
        _ => None,
    };
    region.map_or_else(
        || provider.source().into(),
        |region| {
            format!(
                "{} · {}",
                provider.source(),
                if region == "global" {
                    "国际区"
                } else {
                    "中国区"
                }
            )
        },
    )
}
fn dashboard(provider: Provider, config: &crate::settings::UsageSettings) -> &'static str {
    match provider {
        Provider::Glm if config.glm_region == "global" => "https://z.ai/manage-apikey/subscription",
        Provider::MiniMax if config.minimax_region == "global" => {
            "https://platform.minimax.io/user-center/payment/coding-plan"
        }
        _ => provider.dashboard(),
    }
}
fn enabled(provider: Provider, config: &crate::settings::UsageSettings) -> bool {
    match provider {
        Provider::Claude => config.claude_enabled,
        Provider::Gemini => config.gemini_enabled,
        Provider::Cursor => config.cursor_enabled,
        Provider::Kimi => config.kimi_enabled,
        Provider::Glm => config.glm_enabled,
        Provider::MiniMax => config.minimax_enabled,
    }
}
fn quota_content(
    ui: &mut Ui,
    quota: Option<&QuotaSnapshot>,
    p: Palette,
    now: u64,
    credits_prefix: &str,
) {
    if let Some(quota) = quota {
        if quota.restricted {
            ui.label(label("当前账户套餐用量受限", 12.0, p.accent));
        }
        for (index, group) in quota.groups.iter().enumerate() {
            if index > 0 {
                ui.separator();
            }
            let name = group.plan.as_ref().map_or_else(
                || group.name.clone(),
                |plan| format!("{} · {plan}", group.name),
            );
            ui.add(egui::Label::new(label(name, 12.0, p.secondary)).wrap());
            for window in &group.windows {
                ui.horizontal(|ui| {
                    let width = (ui.available_width() - 104.0).max(1.0);
                    ui.add_sized(
                        egui::vec2(width, 22.0),
                        egui::Label::new(label(&window.label, 13.0, p.text))
                            .truncate()
                            .halign(egui::Align::Min),
                    )
                    .on_hover_text(&window.label);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let value = if window.remaining > 0.0 && window.remaining < 1.0 {
                            "<1".into()
                        } else {
                            format!("{:.0}", window.remaining)
                        };
                        ui.label(label(format!("剩余 {value}%"), 14.0, p.text).strong());
                    });
                });
                let color = if window.remaining <= 10.0 {
                    egui::Color32::from_rgb(231, 139, 89)
                } else {
                    p.accent
                };
                ui.add(
                    egui::ProgressBar::new((window.remaining / 100.0) as f32)
                        .desired_height(5.0)
                        .fill(color),
                );
                ui.label(label(
                    usage::reset_text(window.resets_at, now),
                    11.5,
                    p.secondary,
                ));
                ui.add_space(3.0);
            }
            if let Some(credits) = &group.credits {
                ui.label(label(
                    format!("{credits_prefix}{credits}"),
                    12.0,
                    p.secondary,
                ));
            }
        }
    }
}
fn card(ui: &mut Ui, p: Palette, selected: bool, inner: impl FnOnce(&mut Ui)) -> egui::Response {
    egui::Frame::new()
        .fill(p.card)
        .corner_radius(16)
        .inner_margin(14)
        .stroke(egui::Stroke::new(
            1.0,
            if selected {
                p.accent.gamma_multiply(0.7)
            } else {
                p.rim.gamma_multiply(0.35)
            },
        ))
        .show(ui, inner)
        .response
}
fn refresh_icon(ui: &mut Ui, p: Palette, busy: bool, hint: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(30.0, 30.0),
        if busy {
            egui::Sense::hover()
        } else {
            egui::Sense::click()
        },
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, !busy, hint));
    if response.hovered() && !busy {
        ui.painter().rect_filled(rect, 10.0, p.hover);
    }
    super::glyph(
        ui,
        rect.center(),
        '\u{e72c}',
        14.0,
        if busy { p.subtle } else { p.text },
    );
    response
        .on_hover_text(if busy { "正在刷新…" } else { hint })
        .clicked()
        && !busy
}
fn heading<T>(
    ui: &mut Ui,
    name: &str,
    brand: Brand,
    state: &Reading<T>,
    p: Palette,
    now: u64,
) -> bool {
    let mut refresh = false;
    ui.horizontal(|ui| {
        provider_icons::show(ui, brand, p, 20.0);
        ui.label(label(name, 15.0, p.text).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            refresh = refresh_icon(
                ui,
                p,
                state.busy(),
                &format!(
                    "{} {name}",
                    if state.error.is_some() {
                        "重试"
                    } else {
                        "刷新"
                    }
                ),
            );
            ui.add(egui::Label::new(label(state.status(now), 11.0, p.secondary)).truncate());
        });
    });
    refresh
}
fn error<T>(ui: &mut Ui, state: &Reading<T>, p: Palette) {
    if let Some(message) = &state.error {
        ui.label(label(message, 12.0, p.secondary));
    }
}

#[cfg(test)]
// Fixtures are mutated step by step to exercise state transitions.
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn all_provider_choices_off_hide_cards_and_do_not_start_queries() {
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx);
        let mut settings = Settings::default();
        let config = &mut settings.usage;
        config.deepseek_enabled = false;
        config.codex_enabled = false;
        config.claude_enabled = false;
        config.gemini_enabled = false;
        config.cursor_enabled = false;
        config.kimi_enabled = false;
        config.glm_enabled = false;
        config.minimax_enabled = false;
        config.show_local_tokens = false;
        let mut panel = Panel::default();
        let mut text = String::new();
        for _ in 0..3 {
            let frame = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(640.0, 420.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        panel.show_with_simulation(ui, Palette::new("dark"), &settings, None)
                    });
                },
            );
            text = frame
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => Some(t.galley.text()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n");
        }
        assert!(text.contains("尚未开启额度项"));
        assert!(
            !text.contains("DeepSeek") && !text.contains("Codex") && !text.contains("刷新全部")
        );
        assert!(
            panel.deepseek.job.is_none() && panel.codex.job.is_none() && panel.local.job.is_none()
        );
        assert!(panel.platforms.iter().all(|(_, state)| state.job.is_none()));
        let old: crate::settings::UsageSettings = serde_json::from_str("{}").unwrap();
        assert!(old.deepseek_enabled && old.codex_enabled);
    }

    #[test]
    fn all_simulated_scenes_render_without_real_jobs_or_viewport_overflow() {
        for scenario in [
            "normal",
            "loading",
            "low",
            "exhausted",
            "error",
            "stale",
            "missing",
            "reset_soon",
            "long_text",
        ] {
            let ctx = egui::Context::default();
            crate::theme::install_fonts(&ctx);
            let now = usage::epoch();
            let data = json!({"version":1,"session":"headless-only","scenario":scenario,"percent":64,"captured_at":now,"expires_at":now+600});
            let mock = usage::simulation::parse(data.to_string().as_bytes(), now).unwrap();
            let settings = Settings::default();
            let mut panel = Panel::default();
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 420.0));
            for _ in 0..3 {
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            panel.show_with_simulation(
                                ui,
                                Palette::new("dark"),
                                &settings,
                                Some(&mock),
                            );
                            panel.refresh_codex(ui);
                            panel.refresh_deepseek(ui, &settings.translate);
                            assert!(
                                screen.contains_rect(ui.min_rect()),
                                "{scenario}: {:?}",
                                ui.min_rect()
                            );
                        });
                    },
                );
            }
            assert!(panel.simulation_active);
            assert!(
                panel.deepseek.job.is_none()
                    && panel.codex.job.is_none()
                    && panel.local.job.is_none()
            );
            assert_eq!(panel.platforms.len(), 6);
            assert!(panel.platforms.iter().all(|(_, state)| state.job.is_none()));
            assert_eq!(panel.codex.simulated_loading, scenario == "loading");
        }
    }

    #[test]
    fn changing_plan_region_discards_the_previous_region_snapshot() {
        let mut panel = Panel::default();
        let mut settings = Settings::default();
        panel.configure(&settings);
        let mut state = Reading::default();
        state.error = Some("old region".into());
        panel.platforms.push((Provider::Glm, state));
        settings.usage.glm_region = "global".into();
        panel.configure(&settings);
        assert!(panel.platforms[0].1.error.is_none());
        assert!(dashboard(Provider::Glm, &settings.usage).contains("z.ai"));
    }

    #[test]
    fn changed_login_cannot_reuse_another_accounts_cached_quota() {
        let mut reading = Reading::<u32>::default();
        reading.scope = Some("account-a".into());
        reading.apply(Ok(64), 1000);
        for scope in ["account-a", "account-b"] {
            let (send, recv) = std::sync::mpsc::channel();
            reading.job = Some(recv);
            send.send((Err("offline".into()), 2000, Some(scope.into())))
                .unwrap();
            reading.poll();
            if scope == "account-a" {
                assert_eq!(reading.value, Some(64));
                assert_eq!(reading.fetched_at, Some(1000));
            } else {
                assert!(reading.value.is_none() && reading.fetched_at.is_none());
            }
        }
    }

    #[test]
    fn additional_provider_switches_hide_cards_and_drop_pending_receivers() {
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx);
        let mut settings = Settings::default();
        settings.usage.auto_refresh = false;
        settings.usage.show_local_tokens = false;
        let mut panel = Panel::default();
        panel.configure(&settings);
        panel.deepseek.attempted = Some(Instant::now());
        panel.codex.attempted = Some(Instant::now());
        let mut senders = Vec::new();
        panel.platforms = Provider::ALL
            .into_iter()
            .map(|provider| {
                let mut reading = Reading::default();
                reading.attempted = Some(Instant::now());
                let (send, recv) = std::sync::mpsc::channel();
                reading.job = Some(recv);
                senders.push(send);
                (provider, reading)
            })
            .collect();
        for show in [true, false] {
            settings.usage.claude_enabled = show;
            settings.usage.gemini_enabled = show;
            settings.usage.cursor_enabled = show;
            settings.usage.kimi_enabled = show;
            settings.usage.glm_enabled = show;
            settings.usage.minimax_enabled = show;
            let mut text = String::new();
            for _ in 0..3 {
                let frame = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(640.0, 900.0),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default()
                            .show(ctx, |ui| panel.show(ui, Palette::new("dark"), &settings));
                    },
                );
                text = frame
                    .shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        egui::Shape::Text(t) => Some(t.galley.text()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
            }
            for name in ["Claude Code", "Gemini CLI", "Cursor"] {
                assert_eq!(text.contains(name), show, "{name}: {text}");
            }
            assert!(text.contains("DeepSeek") && text.contains("Codex"));
        }
        for sender in senders {
            assert!(sender.send((Err("late".into()), 1000, None)).is_err());
        }
    }

    #[test]
    fn provider_refreshes_are_independent_and_failures_preserve_success_age() {
        let mut deepseek = Reading::<u32>::default();
        let mut codex = Reading::<u32>::default();
        let (send, recv) = std::sync::mpsc::channel();
        deepseek.job = Some(recv);
        let (_hold, recv) = std::sync::mpsc::channel();
        codex.job = Some(recv);
        send.send((Ok(473), 1000, None)).unwrap();
        deepseek.poll();
        codex.poll();
        assert_eq!(deepseek.value, Some(473));
        assert_eq!(deepseek.fetched_at, Some(1000));
        assert!(codex.job.is_some() && codex.value.is_none());
        deepseek.apply(Err("network unavailable".into()), 2000);
        assert_eq!(deepseek.value, Some(473));
        assert_eq!(deepseek.fetched_at, Some(1000));
        assert!(deepseek.status(2000).contains("上次成功数据"));
        deepseek.apply(Ok(500), 2100);
        assert!(deepseek.error.is_none());
        assert_eq!(deepseek.fetched_at, Some(2100));
        deepseek.attempted = Some(Instant::now() - Duration::from_secs(301));
        assert!(!deepseek.due(false, Duration::from_secs(300)));
        assert!(deepseek.due(true, Duration::from_secs(300)));
    }

    #[test]
    fn credential_change_discards_old_balance_and_delayed_results() {
        let mut settings = Settings::default();
        let mut panel = Panel::default();
        panel.configure(&settings);
        let (send, recv) = std::sync::mpsc::channel();
        panel.deepseek.job = Some(recv);
        panel.codex.error = Some("codex remains independent".into());
        settings.translate.api_key = "different-key".into();
        panel.configure(&settings);
        assert!(panel.deepseek.job.is_none() && panel.deepseek.value.is_none());
        assert!(send.send((Err("old account".into()), 1000, None)).is_err());
        assert_eq!(
            panel.codex.error.as_deref(),
            Some("codex remains independent")
        );
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert!(old.usage.auto_refresh && old.usage.show_local_tokens);
        assert_eq!(old.usage.refresh_seconds, 300);
    }

    #[test]
    fn usage_panel_fits_small_viewport_with_scroll_and_does_not_conflate_tokens() {
        for theme in ["light", "dark"] {
            let ctx = egui::Context::default();
            crate::theme::install_fonts(&ctx);
            let mut settings = Settings::default();
            settings.usage.auto_refresh = false;
            settings.usage.claude_enabled = false;
            settings.usage.gemini_enabled = false;
            settings.usage.cursor_enabled = false;
            settings.usage.kimi_enabled = false;
            settings.usage.glm_enabled = false;
            settings.usage.minimax_enabled = false;
            settings.usage.show_local_tokens = false;
            let mut panel = Panel::default();
            panel.configure(&settings);
            panel.deepseek.value = Some(Balance {
                available: true,
                rows: vec![services::usage::CurrencyBalance {
                    currency: "CNY".into(),
                    total: "4.73".into(),
                    granted: Some("0.00".into()),
                    topped_up: Some("4.73".into()),
                }],
            });
            panel.deepseek.fetched_at = Some(usage::epoch());
            panel.deepseek.attempted = Some(Instant::now());
            panel.codex.value=Some(usage::parse_codex(&json!({"rateLimits":{"planType":"plus",
                "primary":{"usedPercent":36,"windowDurationMins":300,"resetsAt":usage::epoch()+600},
                "secondary":{"usedPercent":15,"windowDurationMins":10080,"resetsAt":usage::epoch()+574740}}})).unwrap());
            panel.codex.fetched_at = Some(usage::epoch());
            panel.codex.attempted = Some(Instant::now());
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 420.0));
            let mut text = String::new();
            for _ in 0..3 {
                let frame = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            panel.show(ui, Palette::new(theme), &settings);
                            assert!(screen.contains_rect(ui.min_rect()), "{:?}", ui.min_rect());
                        });
                    },
                );
                text = frame
                    .shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        egui::Shape::Text(t) => Some(t.galley.text()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
            }
            assert!(text.contains("CNY 4.73") && text.contains("充值余额"));
            assert!(text.contains("剩余 64%"));
            assert!(!text.contains("406677899") && !text.contains("tokens"));
        }
    }
}
