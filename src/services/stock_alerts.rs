use super::{exchange_clock, stock_market_status_at, CivilTime, Quote};
use crate::settings::{self, StockSettings};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs};

#[derive(Default, Deserialize, Serialize)]
pub struct StockAlerts(BTreeMap<String, BTreeMap<String, Triggered>>);

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Triggered {
    up: u64,
    down: u64,
    above: bool,
    below: bool,
}

impl StockAlerts {
    pub fn read() -> Self {
        fs::read(settings::data_dir().join("stock_alerts.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn update(
        &mut self,
        config: &StockSettings,
        quotes: &[Quote],
    ) -> Vec<(String, String, bool)> {
        let (Some(beijing), Some(utc)) = (exchange_clock(8), exchange_clock(0)) else {
            return Vec::new();
        };
        let alerts = self.update_at(config, quotes, beijing, utc);
        if !alerts.is_empty() {
            while self.0.len() > 5 {
                self.0.pop_first();
            }
            let path = settings::data_dir().join("stock_alerts.json");
            let temporary = path.with_extension("tmp");
            if let Ok(data) = serde_json::to_vec(self) {
                if fs::write(&temporary, data).is_ok() {
                    let _ = fs::rename(temporary, path);
                }
            }
        }
        alerts
    }

    fn update_at(
        &mut self,
        config: &StockSettings,
        quotes: &[Quote],
        beijing: CivilTime,
        utc: CivilTime,
    ) -> Vec<(String, String, bool)> {
        let mut result = Vec::new();
        for quote in quotes {
            let code = quote.code.to_ascii_lowercase();
            let market = if code.starts_with("hk") {
                1
            } else if code.starts_with("us") {
                2
            } else {
                0
            };
            if stock_market_status_at(market, beijing) != "交易中"
                || !quote.price.is_finite()
                || quote.price <= 0.0
                || !quote.percent.is_finite()
            {
                continue;
            }
            // The US session continues past midnight in Beijing. The UTC date stays on its opening day.
            let day = if market == 2 { utc } else { beijing };
            let day = format!("{:04}-{:02}-{:02}", day.year, day.month, day.day);
            let triggered = self
                .0
                .entry(day)
                .or_default()
                .entry(code.clone())
                .or_default();
            let name = if quote.name.is_empty() {
                &quote.code
            } else {
                &quote.name
            };
            let positive = quote.percent > 0.0;
            let percent = if positive {
                format!("+{:.2}%", quote.percent)
            } else {
                format!("{:.2}%", quote.percent)
            };
            if config.pct_alert > 0.0 {
                let level = (quote.percent.abs() / config.pct_alert + 1e-9).floor() as u64;
                let recorded = if positive {
                    &mut triggered.up
                } else {
                    &mut triggered.down
                };
                if level > *recorded {
                    *recorded = level;
                    result.push((name.clone(), format!("{name} {percent}"), positive));
                }
            }
            let rule = config
                .alerts
                .iter()
                .find(|(symbol, _)| symbol.eq_ignore_ascii_case(&code));
            let Some((_, rule)) = rule else { continue };
            for (threshold, recorded, label, crossed) in [
                (
                    rule.above,
                    &mut triggered.above,
                    "突破",
                    quote.price >= rule.above.unwrap_or(f64::INFINITY),
                ),
                (
                    rule.below,
                    &mut triggered.below,
                    "跌破",
                    quote.price <= rule.below.unwrap_or(f64::NEG_INFINITY),
                ),
            ] {
                if let Some(threshold) = threshold.filter(|_| crossed && !*recorded) {
                    *recorded = true;
                    result.push((
                        name.clone(),
                        format!("{name} {label} {threshold}（{}，{percent}）", quote.price),
                        positive,
                    ));
                }
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notifications_keep_levels_across_midnight_and_serialization() {
        let open = CivilTime {
            year: 2026,
            month: 11,
            day: 24,
            weekday: 2,
            hour: 23,
            ..Default::default()
        };
        let after_midnight = CivilTime {
            day: 25,
            weekday: 3,
            hour: 1,
            ..open
        };
        let closed = CivilTime {
            hour: 9,
            ..after_midnight
        };
        let mut config = StockSettings::default();
        config.pct_alert = 2.0;
        let mut quote = Quote {
            code: "usAAPL".into(),
            name: "Apple".into(),
            price: 100.0,
            percent: 2.5,
        };
        let mut alerts = StockAlerts::default();
        assert!(alerts
            .update_at(&config, std::slice::from_ref(&quote), closed, open)
            .is_empty());
        assert_eq!(
            alerts
                .update_at(&config, std::slice::from_ref(&quote), open, open)
                .len(),
            1
        );
        let mut restored: StockAlerts =
            serde_json::from_slice(&serde_json::to_vec(&alerts).unwrap()).unwrap();
        assert!(restored
            .update_at(&config, std::slice::from_ref(&quote), after_midnight, open)
            .is_empty());
        quote.percent = 4.1;
        assert_eq!(
            restored
                .update_at(&config, &[quote], after_midnight, open)
                .len(),
            1
        );
    }
}
