//! Structured quota and wallet data. Provider responses remain separate from local token counters.
pub mod plans;
pub mod platforms;
pub mod simulation;
use crate::settings::TranslateSettings;
use serde_json::Value;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, PartialEq)]
pub struct Balance {
    pub available: bool,
    pub rows: Vec<CurrencyBalance>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct CurrencyBalance {
    pub currency: String,
    pub total: String,
    pub granted: Option<String>,
    pub topped_up: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct QuotaWindow {
    pub label: String,
    pub remaining: f64,
    pub resets_at: Option<u64>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct QuotaGroup {
    pub name: String,
    pub plan: Option<String>,
    pub windows: Vec<QuotaWindow>,
    pub credits: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct QuotaSnapshot {
    pub restricted: bool,
    pub groups: Vec<QuotaGroup>,
}

pub fn epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn deepseek(config: &TranslateSettings) -> Result<Balance, String> {
    let base = config.base_url.trim().trim_end_matches('/');
    if !["https://api.deepseek.com", "https://api.deepseek.com/v1"].contains(&base) {
        return Err("当前翻译服务不是 DeepSeek 官方接口，请在翻译设置中配置 DeepSeek。".into());
    }
    if config.api_key.trim().is_empty() {
        return Err("请先在翻译设置中填写 DeepSeek API Key。".into());
    }
    query_balance("https://api.deepseek.com/user/balance", &config.api_key)
}

fn query_balance(endpoint: &str, key: &str) -> Result<Balance, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(8)))
        .http_status_as_error(false)
        .max_redirects(0)
        .build()
        .into();
    let mut response = agent
        .get(endpoint)
        .header("Authorization", format!("Bearer {}", key.trim()))
        .call()
        .map_err(|_| "余额查询连接失败，请检查网络后重试。".to_owned())?;
    match response.status().as_u16() {
        200 => {}
        401 | 403 => return Err("DeepSeek 密钥无效或无权限，请检查翻译设置。".into()),
        429 => return Err("DeepSeek 查询过于频繁，请稍后重试。".into()),
        500..=599 => return Err("DeepSeek 服务暂不可用，请稍后重试。".into()),
        _ => return Err("余额接口未返回有效结果，请检查服务配置。".into()),
    }
    let value = response
        .body_mut()
        .read_json::<Value>()
        .map_err(|_| "余额响应格式无效，请稍后重试。".to_owned())?;
    parse_balance(&value)
}
fn amount(value: &Value) -> Option<String> {
    let text = value
        .as_str()
        .map(str::to_owned)
        .or_else(|| value.as_f64().map(|n| n.to_string()))?;
    text.parse::<f64>().ok().filter(|n| n.is_finite())?;
    Some(text)
}
fn parse_balance(value: &Value) -> Result<Balance, String> {
    let available = value["is_available"]
        .as_bool()
        .ok_or("余额响应缺少账户状态。")?;
    let rows = value["balance_infos"]
        .as_array()
        .ok_or("余额响应缺少币种明细。")?
        .iter()
        .map(|row| {
            Ok(CurrencyBalance {
                currency: row["currency"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or("余额币种无效。")?
                    .into(),
                total: amount(&row["total_balance"]).ok_or("余额金额无效。")?,
                granted: amount(&row["granted_balance"]),
                topped_up: amount(&row["topped_up_balance"]),
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    if rows.is_empty() {
        return Err("账户未返回余额明细。".into());
    }
    Ok(Balance { available, rows })
}

pub fn parse_codex(result: &Value) -> Result<QuotaSnapshot, String> {
    let entries: Vec<_> = result["rateLimitsByLimitId"]
        .as_object()
        .filter(|map| !map.is_empty())
        .map(|map| {
            map.iter()
                .map(|(key, value)| (key.as_str(), value))
                .collect()
        })
        .unwrap_or_else(|| vec![("Codex", &result["rateLimits"])]);
    let groups: Vec<_> = entries
        .into_iter()
        .filter_map(|(key, limit)| {
            if !limit.is_object() {
                return None;
            }
            let mut windows = Vec::new();
            for (field, fallback) in [("primary", "主窗口"), ("secondary", "次窗口")] {
                let window = &limit[field];
                let Some(used) = window["usedPercent"].as_f64().filter(|n| n.is_finite()) else {
                    continue;
                };
                let label = match window["windowDurationMins"].as_u64() {
                    Some(n) if n > 0 && n % 1440 == 0 => format!("{} 天", n / 1440),
                    Some(n) if n > 0 && n % 60 == 0 => format!("{} 小时", n / 60),
                    Some(n) if n > 0 => format!("{n} 分钟"),
                    _ => fallback.into(),
                };
                windows.push(QuotaWindow {
                    label,
                    remaining: (100.0 - used).clamp(0.0, 100.0),
                    resets_at: window["resetsAt"].as_u64(),
                });
            }
            let individual = &limit["individualLimit"];
            if let Some(remaining) = individual["remainingPercent"]
                .as_f64()
                .filter(|n| n.is_finite())
            {
                windows.push(QuotaWindow {
                    label: "个人额度".into(),
                    remaining: remaining.clamp(0.0, 100.0),
                    resets_at: individual["resetsAt"].as_u64(),
                });
            }
            let credits = if limit["credits"]["unlimited"] == true {
                Some("不限".into())
            } else {
                amount(&limit["credits"]["balance"])
            };
            if windows.is_empty() && credits.is_none() {
                return None;
            }
            Some(QuotaGroup {
                name: limit["limitName"].as_str().unwrap_or(key).into(),
                plan: limit["planType"].as_str().map(str::to_owned),
                windows,
                credits,
            })
        })
        .collect();
    if groups.is_empty() {
        return Err("账户未返回可用额度；API Key 登录可能不提供套餐额度。".into());
    }
    Ok(QuotaSnapshot {
        restricted: result["ordinaryUsageAllowed"] == false,
        groups,
    })
}

pub fn reset_text(reset: Option<u64>, now: u64) -> String {
    let Some(reset) = reset else {
        return "未提供重置时间".into();
    };
    if reset <= now {
        return "已到重置时间，等待刷新确认".into();
    }
    let minutes = (reset - now).div_ceil(60);
    if minutes >= 1440 {
        format!("{} 天 {} 小时后重置", minutes / 1440, (minutes % 1440) / 60)
    } else if minutes >= 60 {
        format!("{} 小时 {} 分钟后重置", minutes / 60, minutes % 60)
    } else {
        format!("{minutes} 分钟后重置")
    }
}

pub fn count(value: u64) -> String {
    let digits = value.to_string();
    let mut text = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            text.push(',');
        }
        text.push(ch);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn balances_preserve_currency_precision_and_account_availability() {
        let value = json!({"is_available":false,"balance_infos":[
            {"currency":"CNY","total_balance":"0.00001","granted_balance":"0.00001","topped_up_balance":"0.00"},
            {"currency":"USD","total_balance":"4.73"}
        ]});
        let balance = parse_balance(&value).unwrap();
        assert!(!balance.available);
        assert_eq!(balance.rows.len(), 2);
        assert_eq!(balance.rows[0].total, "0.00001");
        assert_eq!(balance.rows[1].currency, "USD");
        assert!(balance.rows[1].granted.is_none());
        for bad in [
            json!({}),
            json!({"is_available":true,"balance_infos":[]}),
            json!({"is_available":true,"balance_infos":[{"currency":"CNY","total_balance":"NaN"}]}),
        ] {
            assert!(parse_balance(&bad).is_err());
        }
    }

    #[test]
    fn codex_parses_actual_windows_named_buckets_and_optional_credits() {
        let result = json!({"ordinaryUsageAllowed":false,"rateLimitsByLimitId":{
            "codex":{"planType":"plus","primary":{"usedPercent":36,"windowDurationMins":300,"resetsAt":2000},
                "secondary":{"usedPercent":15,"windowDurationMins":10080,"resetsAt":9000},"credits":{"balance":"0"}},
            "spark":{"limitName":"Codex Spark","primary":{"usedPercent":150,"windowDurationMins":60},
                "credits":{"unlimited":true}}
        }});
        let quota = parse_codex(&result).unwrap();
        assert!(quota.restricted);
        assert_eq!(quota.groups.len(), 2);
        let main = quota.groups.iter().find(|g| g.name == "codex").unwrap();
        assert_eq!(main.windows[0].remaining, 64.0);
        assert_eq!(main.windows[0].label, "5 小时");
        assert_eq!(main.windows[1].label, "7 天");
        assert_eq!(main.credits.as_deref(), Some("0"));
        let spark = quota
            .groups
            .iter()
            .find(|g| g.name == "Codex Spark")
            .unwrap();
        assert_eq!(spark.windows[0].remaining, 0.0);
        assert_eq!(spark.credits.as_deref(), Some("不限"));
    }

    #[test]
    fn missing_codex_windows_are_not_invented_as_zero_or_full() {
        assert!(parse_codex(&json!({})).is_err());
        assert!(parse_codex(&json!({"rateLimits":{"primary":{"resetsAt":1000}}})).is_err());
        let quota = parse_codex(&json!({"rateLimitsByLimitId":{},"rateLimits":{
            "secondary":{"usedPercent":0,"windowDurationMins":43200},
            "individualLimit":{"remainingPercent":28,"resetsAt":1800}
        }}))
        .unwrap();
        assert_eq!(quota.groups[0].windows.len(), 2);
        assert_eq!(quota.groups[0].windows[0].label, "30 天");
        assert_eq!(quota.groups[0].windows[1].remaining, 28.0);
        assert!(quota.groups[0].credits.is_none());
    }

    #[test]
    fn countdown_handles_days_missing_and_elapsed_without_claiming_quota_reset() {
        assert_eq!(
            reset_text(Some(1000 + 159 * 3600 + 39 * 60), 1000),
            "6 天 15 小时后重置"
        );
        assert_eq!(reset_text(Some(1001), 1000), "1 分钟后重置");
        assert!(reset_text(Some(999), 1000).contains("等待刷新确认"));
        assert!(reset_text(None, 1000).contains("未提供"));
        assert_eq!(count(406677899), "406,677,899");
    }

    #[test]
    fn deepseek_http_reads_real_response_fields_and_returns_safe_errors() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let worker = std::thread::spawn(move || {
            for status in [200, 401, 429, 503] {
                let (mut socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                    .unwrap();
                let mut reader = BufReader::new(&mut socket);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert!(line.starts_with("GET /user/balance "));
                let mut auth = false;
                loop {
                    line.clear();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" {
                        break;
                    }
                    auth |= line
                        .to_lowercase()
                        .contains("authorization: bearer test-only");
                }
                assert!(auth);
                let body = if status == 200 {
                    r#"{"is_available":true,"balance_infos":[{"currency":"CNY","total_balance":"4.73","granted_balance":"0.00","topped_up_balance":"4.73"}]}"#
                } else {
                    "secret response must not appear"
                };
                write!(socket,"HTTP/1.1 {status} Status\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
            }
        });
        let endpoint = format!("http://{address}/user/balance");
        assert_eq!(
            query_balance(&endpoint, "test-only").unwrap().rows[0].total,
            "4.73"
        );
        for expected in ["密钥", "频繁", "暂不可用"] {
            let error = query_balance(&endpoint, "test-only").unwrap_err();
            assert!(error.contains(expected));
            assert!(!error.contains("test-only") && !error.contains("secret response"));
        }
        worker.join().unwrap();
        let mut config = TranslateSettings::default();
        config.base_url = "https://api.deepseek.com.unrelated.example".into();
        assert!(deepseek(&config).unwrap_err().contains("不是 DeepSeek"));
    }
}
