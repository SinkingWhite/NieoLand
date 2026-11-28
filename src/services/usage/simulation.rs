//! Opt-in, expiring UI fixtures. The file contains scenarios only, never credentials.
use super::{Balance, CurrencyBalance, QuotaGroup, QuotaSnapshot, QuotaWindow};
use serde::Deserialize;
#[cfg(any(debug_assertions, feature = "dev-tools"))]
use std::{fs, io::Read};
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Scenario {
    Loading,
    Normal,
    Low,
    Exhausted,
    Error,
    Stale,
    Missing,
    ResetSoon,
    LongText,
}
#[derive(Clone, Debug, Deserialize)]
pub struct Simulation {
    pub scenario: Scenario,
    pub percent: f64,
    pub captured_at: u64,
}
#[cfg(any(test, debug_assertions, feature = "dev-tools"))]
#[derive(Deserialize)]
struct Fixture {
    version: u32,
    session: String,
    expires_at: u64,
    #[serde(flatten)]
    simulation: Simulation,
}
impl Simulation {
    pub fn label(&self) -> &'static str {
        match self.scenario {
            Scenario::Loading => "加载中",
            Scenario::Normal => "正常",
            Scenario::Low => "低额度",
            Scenario::Exhausted => "额度耗尽",
            Scenario::Error => "查询失败",
            Scenario::Stale => "过期缓存 / 查询失败",
            Scenario::Missing => "字段缺失",
            Scenario::ResetSoon => "即将重置",
            Scenario::LongText => "长文本 / 多窗口",
        }
    }
    pub fn error(&self) -> Option<String> {
        match self.scenario {
            Scenario::Error => Some("模拟：查询失败，请重试。".into()),
            Scenario::Stale => Some("模拟：网络不可用，保留上次成功数据。".into()),
            _ => None,
        }
    }
    pub fn sampled_at(&self) -> u64 {
        if self.scenario == Scenario::Stale {
            self.captured_at.saturating_sub(7200)
        } else {
            self.captured_at
        }
    }
    pub fn balance(&self) -> Option<Balance> {
        if matches!(self.scenario, Scenario::Error | Scenario::Loading) {
            return None;
        }
        let total = match self.scenario {
            Scenario::Low => "0.03",
            Scenario::Exhausted => "0.00",
            Scenario::LongText => "1234567890.123456",
            _ => "4.73",
        };
        Some(Balance {
            available: self.scenario != Scenario::Exhausted,
            rows: vec![
                CurrencyBalance {
                    currency: "CNY".into(),
                    total: total.into(),
                    granted: Some("0.00".into()),
                    topped_up: Some(total.into()),
                },
                CurrencyBalance {
                    currency: "USD".into(),
                    total: "0.123456".into(),
                    granted: None,
                    topped_up: None,
                },
            ],
        })
    }
    pub fn quota(&self, name: &str, index: usize) -> Option<QuotaSnapshot> {
        if matches!(self.scenario, Scenario::Error | Scenario::Loading) {
            return None;
        }
        let remaining = match self.scenario {
            Scenario::Low => self.percent.min(8.0),
            Scenario::Exhausted => 0.0,
            _ => (self.percent - index as f64 * 3.0).max(0.0),
        };
        let reset = if self.scenario == Scenario::Missing {
            None
        } else {
            Some(
                self.captured_at
                    + if self.scenario == Scenario::ResetSoon {
                        15
                    } else {
                        4800
                    },
            )
        };
        let mut windows = vec![QuotaWindow {
            label: if self.scenario == Scenario::LongText {
                "gemini-pro-long-model-name-preview-enterprise-model-quota-window".repeat(2)
            } else {
                "5 小时 / 当前周期".into()
            },
            remaining,
            resets_at: reset,
        }];
        if self.scenario != Scenario::Missing {
            windows.push(QuotaWindow {
                label: "7 天 / 周期额度".into(),
                remaining: if self.scenario == Scenario::Exhausted {
                    0.0
                } else {
                    85.0
                },
                resets_at: Some(self.captured_at + 6 * 86400 + 15 * 3600),
            });
        }
        if self.scenario == Scenario::LongText {
            for i in 0..4 {
                windows.push(QuotaWindow {
                    label: format!("模型分项 {i}"),
                    remaining: 17.0 * i as f64,
                    resets_at: None,
                });
            }
        }
        Some(QuotaSnapshot {
            restricted: self.scenario == Scenario::Exhausted,
            groups: vec![QuotaGroup {
                name: if self.scenario == Scenario::LongText {
                    format!("{name} · {}", "模拟组织与套餐名称".repeat(6))
                } else {
                    name.into()
                },
                plan: Some("模拟套餐".into()),
                windows,
                credits: if self.scenario == Scenario::Missing {
                    None
                } else {
                    Some("测试数据，不是真实账户点数".into())
                },
            }],
        })
    }
}
#[cfg(any(test, debug_assertions, feature = "dev-tools"))]
pub fn parse(bytes: &[u8], now: u64) -> Option<Simulation> {
    if bytes.len() > 8192 {
        return None;
    }
    let mock: Fixture = serde_json::from_slice(bytes).ok()?;
    (mock.version == 1
        && !mock.session.is_empty()
        && mock.session.len() <= 128
        && mock.simulation.percent.is_finite()
        && (0.0..=100.0).contains(&mock.simulation.percent)
        && mock.simulation.captured_at <= now.saturating_add(60)
        && mock.expires_at > mock.simulation.captured_at
        && mock.expires_at > now
        && mock.expires_at.saturating_sub(now) <= 7200)
        .then_some(mock.simulation)
}
pub fn read() -> Option<Simulation> {
    #[cfg(any(debug_assertions, feature = "dev-tools"))]
    {
        let file =
            fs::File::open(crate::settings::data_dir().join("usage-simulation.json")).ok()?;
        let mut bytes = Vec::new();
        file.take(8193).read_to_end(&mut bytes).ok()?;
        parse(&bytes, super::epoch())
    }
    #[cfg(not(any(debug_assertions, feature = "dev-tools")))]
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mock_expiry_and_schema_cannot_accidentally_enable_invalid_fixtures() {
        let sample = serde_json::json!({"version":1,"session":"test","scenario":"normal","percent":64,"captured_at":1000,"expires_at":2000});
        assert!(parse(sample.to_string().as_bytes(), 1000).is_some());
        assert!(parse(sample.to_string().as_bytes(), 2000).is_none());
        for (field, value) in [
            ("version", serde_json::json!(2)),
            ("percent", serde_json::json!(101)),
            ("session", serde_json::json!("")),
            ("scenario", serde_json::json!("unknown")),
            ("expires_at", serde_json::json!(20000)),
        ] {
            let mut bad = sample.clone();
            bad[field] = value;
            assert!(parse(bad.to_string().as_bytes(), 1000).is_none());
        }
        assert!(parse(&vec![0; 8193], 1000).is_none());
    }
    #[test]
    fn scenes_cover_empty_failed_cached_and_fixed_reset_time_data() {
        for name in [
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
            let sample = serde_json::json!({"version":1,"session":"test","scenario":name,"percent":64,"captured_at":10000,"expires_at":11000});
            let mock = parse(sample.to_string().as_bytes(), 10000).unwrap();
            if matches!(mock.scenario, Scenario::Error | Scenario::Loading) {
                assert!(mock.balance().is_none() && mock.quota("Codex", 0).is_none());
            } else {
                let quota = mock.quota("Codex", 0).unwrap();
                assert!(quota.groups[0]
                    .windows
                    .iter()
                    .all(|w| (0.0..=100.0).contains(&w.remaining)));
                if mock.scenario == Scenario::ResetSoon {
                    assert_eq!(quota.groups[0].windows[0].resets_at, Some(10015));
                }
                if mock.scenario == Scenario::Stale {
                    assert_eq!(mock.sampled_at(), 2800);
                    assert!(mock.error().is_some());
                }
            }
        }
    }
}
