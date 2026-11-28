use super::super::provider_icons::{self, Brand};
use super::{enabled, Reading};
use crate::{
    services::usage::{platforms::Provider, reset_text, Balance, QuotaSnapshot, QuotaWindow},
    settings::UsageSettings,
    theme::Palette,
};
use egui::{vec2, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, Ui};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Target {
    DeepSeek,
    Codex,
    Platform(Provider),
}
pub(super) enum Metric {
    Balance(String),
    Windows(Vec<QuotaWindow>),
    Detail,
}
pub(super) struct Entry {
    pub target: Target,
    pub name: String,
    pub metric: Metric,
    pub hint: String,
}
fn successful<T>(state: &Reading<T>) -> bool {
    state.value.is_some() && state.fetched_at.is_some() && state.error.is_none()
}
fn quota_entry(
    target: Target,
    name: &str,
    state: &Reading<QuotaSnapshot>,
    now: u64,
) -> Option<Entry> {
    if !successful(state) {
        return None;
    }
    let value = state.value.as_ref()?;
    // Preserve provider ordering and actual labels. Model-specific lanes are not relabelled as time windows.
    let windows: Vec<_> = value
        .groups
        .iter()
        .flat_map(|group| group.windows.iter())
        .take(2)
        .cloned()
        .collect();
    let detail = windows
        .iter()
        .enumerate()
        .map(|(index, window)| {
            format!(
                "{} · {}：剩余 {:.1}% · {}",
                if index == 0 { "外环" } else { "内环" },
                window.label,
                window.remaining,
                reset_text(window.resets_at, now)
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    Some(Entry {
        target,
        name: name.into(),
        metric: if windows.is_empty() {
            Metric::Detail
        } else {
            Metric::Windows(windows)
        },
        hint: format!(
            "{name}\n{detail}\n中心数值为所示窗口中较低的剩余百分比\n{}\n点击查看详情",
            state.status(now)
        ),
    })
}
pub(super) fn entries(
    deepseek: &Reading<Balance>,
    codex: &Reading<QuotaSnapshot>,
    platforms: &[(Provider, Reading<QuotaSnapshot>)],
    config: &UsageSettings,
    now: u64,
) -> Vec<Entry> {
    let mut rows = Vec::new();
    if config.deepseek_enabled && successful(deepseek) {
        if let Some(value) = &deepseek.value {
            if let Some(first) = value.rows.first() {
                let all = value
                    .rows
                    .iter()
                    .map(|row| format!("{} {}", row.currency, row.total))
                    .collect::<Vec<_>>()
                    .join(" · ");
                rows.push(Entry {
                    target: Target::DeepSeek,
                    name: "DeepSeek".into(),
                    metric: Metric::Balance(format!("{} {}", first.currency, first.total)),
                    hint: format!(
                        "{all}\n{}\n{}\n点击查看详情",
                        if value.available {
                            "账户可用于调用"
                        } else {
                            "账户不可用于调用"
                        },
                        deepseek.status(now)
                    ),
                });
            }
        }
    }
    if config.codex_enabled {
        if let Some(entry) = quota_entry(Target::Codex, "Codex", codex, now) {
            rows.push(entry);
        }
    }
    for (provider, state) in platforms {
        if enabled(*provider, config) {
            if let Some(entry) =
                quota_entry(Target::Platform(*provider), provider.name(), state, now)
            {
                rows.push(entry);
            }
        }
    }
    rows
}
pub(super) fn show(
    ui: &mut Ui,
    p: Palette,
    entries: &[Entry],
    selected: Option<Target>,
) -> Option<Target> {
    if entries.is_empty() {
        return None;
    }
    let mut clicked = None;
    egui::ScrollArea::horizontal()
        .id_salt("usage-overview")
        .auto_shrink([false, true])
        .max_height(78.0)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                for entry in entries {
                    let (rect, response) =
                        ui.allocate_exact_size(vec2(158.0, 68.0), Sense::click());
                    response.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &entry.name)
                    });
                    let active = selected == Some(entry.target);
                    ui.painter().rect_filled(
                        rect,
                        14.0,
                        if active || response.hovered() {
                            p.hover
                        } else {
                            p.card
                        },
                    );
                    ui.painter().rect_stroke(
                        rect,
                        14.0,
                        Stroke::new(
                            1.0,
                            if active {
                                p.accent
                            } else {
                                p.rim.gamma_multiply(0.5)
                            },
                        ),
                        egui::StrokeKind::Inside,
                    );
                    let brand = match entry.target {
                        Target::DeepSeek => Brand::DeepSeek,
                        Target::Codex => Brand::Codex,
                        Target::Platform(provider) => Brand::from(provider),
                    };
                    let center = rect.left_center() + vec2(29.0, 0.0);
                    match &entry.metric {
                        Metric::Windows(windows) => {
                            for (index, window) in windows.iter().enumerate() {
                                ring(
                                    ui,
                                    center,
                                    if index == 0 { 21.0 } else { 14.0 },
                                    window.remaining,
                                    if window.remaining <= 10.0 {
                                        Color32::from_rgb(231, 139, 89)
                                    } else if index == 0 {
                                        p.accent
                                    } else {
                                        p.text.gamma_multiply(0.8)
                                    },
                                    p,
                                );
                            }
                            let value = windows
                                .iter()
                                .map(|w| w.remaining)
                                .reduce(f64::min)
                                .unwrap_or(0.0);
                            ui.painter().text(
                                center,
                                Align2::CENTER_CENTER,
                                if value > 0.0 && value < 1.0 {
                                    "<1".into()
                                } else {
                                    format!("{value:.0}")
                                },
                                FontId::proportional(11.0),
                                p.text,
                            );
                            provider_icons::paint(
                                ui,
                                Rect::from_min_size(
                                    rect.left_top() + vec2(59.0, 14.0),
                                    vec2(14.0, 14.0),
                                ),
                                brand,
                                p,
                            );
                            text(
                                ui,
                                &entry.name,
                                rect.left_top() + vec2(78.0, 14.0),
                                70.0,
                                12.5,
                                p.text,
                            );
                            let caption = windows
                                .iter()
                                .map(|window| window.label.as_str())
                                .collect::<Vec<_>>()
                                .join(" · ");
                            text(
                                ui,
                                &caption,
                                rect.left_top() + vec2(59.0, 37.0),
                                89.0,
                                10.5,
                                p.secondary,
                            );
                        }
                        Metric::Balance(amount) => {
                            provider_icons::paint(
                                ui,
                                Rect::from_min_size(
                                    rect.left_top() + vec2(12.0, 11.0),
                                    vec2(14.0, 14.0),
                                ),
                                brand,
                                p,
                            );
                            text(
                                ui,
                                &entry.name,
                                rect.left_top() + vec2(31.0, 11.0),
                                115.0,
                                12.0,
                                p.secondary,
                            );
                            text(
                                ui,
                                amount,
                                rect.left_top() + vec2(12.0, 33.0),
                                134.0,
                                17.0,
                                p.text,
                            );
                        }
                        Metric::Detail => {
                            provider_icons::paint(
                                ui,
                                Rect::from_min_size(
                                    rect.left_top() + vec2(12.0, 14.0),
                                    vec2(14.0, 14.0),
                                ),
                                brand,
                                p,
                            );
                            text(
                                ui,
                                &entry.name,
                                rect.left_top() + vec2(31.0, 14.0),
                                115.0,
                                12.5,
                                p.text,
                            );
                            text(
                                ui,
                                "额度详情",
                                rect.left_top() + vec2(12.0, 37.0),
                                134.0,
                                11.0,
                                p.secondary,
                            );
                        }
                    }
                    if response.on_hover_text(&entry.hint).clicked() {
                        clicked = Some(entry.target);
                    }
                }
            });
        });
    ui.add_space(6.0);
    clicked
}
fn text(ui: &Ui, value: &str, position: Pos2, width: f32, size: f32, color: Color32) {
    let mut job =
        egui::text::LayoutJob::simple(value.into(), FontId::proportional(size), color, width);
    job.wrap.max_rows = 1;
    let galley = ui.painter().layout_job(job);
    ui.painter().galley(position, galley, color);
}
fn ring(ui: &Ui, center: Pos2, radius: f32, percent: f64, color: Color32, p: Palette) {
    ui.painter()
        .circle_stroke(center, radius, Stroke::new(3.0, p.rim.gamma_multiply(0.6)));
    let fraction = (percent / 100.0).clamp(0.0, 1.0) as f32;
    if fraction <= 0.0 {
        return;
    }
    let steps = (64.0 * fraction).ceil().max(2.0) as usize;
    let points = (0..=steps)
        .map(|i| {
            let angle = -std::f32::consts::FRAC_PI_2
                + std::f32::consts::TAU * fraction * i as f32 / steps as f32;
            center + vec2(angle.cos() * radius, angle.sin() * radius)
        })
        .collect();
    ui.painter()
        .add(egui::Shape::line(points, Stroke::new(3.0, color)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::usage::{CurrencyBalance, QuotaGroup};
    fn reading(labels: &[&str]) -> Reading<QuotaSnapshot> {
        let mut state = Reading::default();
        state.apply(
            Ok(QuotaSnapshot {
                restricted: false,
                groups: vec![QuotaGroup {
                    name: "quota".into(),
                    plan: None,
                    credits: None,
                    windows: labels
                        .iter()
                        .enumerate()
                        .map(|(index, label)| QuotaWindow {
                            label: (*label).into(),
                            remaining: if index == 0 { 64.0 } else { 85.0 },
                            resets_at: None,
                        })
                        .collect(),
                }],
            }),
            1000,
        );
        state
    }
    #[test]
    fn overview_contains_only_enabled_successes_and_keeps_balance_and_window_meaning() {
        let mut balance = Reading::default();
        balance.apply(
            Ok(Balance {
                available: true,
                rows: vec![CurrencyBalance {
                    currency: "CNY".into(),
                    total: "4.73".into(),
                    granted: None,
                    topped_up: None,
                }],
            }),
            1000,
        );
        let codex = reading(&["5 小时", "7 天"]);
        let mut failed = reading(&["账期"]);
        failed.error = Some("offline".into());
        let platforms = vec![
            (Provider::Gemini, reading(&["gemini-pro"])),
            (Provider::Cursor, failed),
        ];
        let mut config = UsageSettings::default();
        let rows = entries(&balance, &codex, &platforms, &config, 1001);
        assert_eq!(rows.len(), 3);
        assert!(matches!(&rows[0].metric,Metric::Balance(value) if value=="CNY 4.73"));
        assert!(
            matches!(&rows[1].metric,Metric::Windows(windows) if windows.len()==2 && windows[0].remaining==64.0 && windows[1].remaining==85.0)
        );
        assert!(
            matches!(&rows[2].metric,Metric::Windows(windows) if windows.len()==1 && windows[0].label=="gemini-pro")
        );
        assert!(rows[1].hint.contains("外环") && rows[1].hint.contains("内环"));
        config.deepseek_enabled = false;
        config.codex_enabled = false;
        config.gemini_enabled = false;
        assert!(entries(&balance, &codex, &platforms, &config, 1001).is_empty());
    }
    #[test]
    fn overview_click_returns_a_detail_target_and_horizontal_tiles_fit_small_viewports() {
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx);
        let state = reading(&["5 小时", "7 天"]);
        let mut rows = Vec::new();
        for provider in Provider::ALL {
            rows.push(
                quota_entry(Target::Platform(provider), provider.name(), &state, 1000).unwrap(),
            );
        }
        let screen = egui::Rect::from_min_size(Pos2::ZERO, vec2(640.0, 420.0));
        let mut target = None;
        for pressed in [None, Some(true), Some(false)] {
            let mut events = vec![egui::Event::PointerMoved(Pos2::new(40.0, 30.0))];
            if let Some(pressed) = pressed {
                events.push(egui::Event::PointerButton {
                    pos: Pos2::new(40.0, 30.0),
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        target = show(ui, Palette::new("dark"), &rows, None).or(target);
                        assert!(screen.contains_rect(ui.min_rect()));
                    });
                },
            );
        }
        assert_eq!(target, Some(Target::Platform(Provider::Claude)));
    }
}
