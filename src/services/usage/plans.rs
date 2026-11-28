//! Coding Plan protocols checked against Daozai plan_quota.rs and quota.rs.
use super::{
    platforms::{self, Provider},
    QuotaSnapshot, QuotaWindow,
};
use crate::settings::UsageSettings;
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};

pub fn region(value: &str) -> Result<&str, String> {
    if matches!(value, "cn" | "global") {
        Ok(value)
    } else {
        Err("请选择中国区或国际区。".into())
    }
}
fn key_path(provider: Provider, area: &str) -> Result<PathBuf, String> {
    let name = match provider {
        Provider::Glm => "glm",
        Provider::MiniMax => "minimax",
        _ => return Err("此平台不使用手动密钥存储。".into()),
    };
    Ok(crate::settings::data_dir()
        .join("usage-credentials")
        .join(format!("{name}-{}.bin", region(area)?)))
}
fn valid_key(raw: &str) -> Result<&str, String> {
    let key = raw.trim();
    if key.is_empty() || key.len() > 8192 || !key.bytes().all(|c| c > 32 && c < 127) {
        return Err("请输入有效的套餐 API Key。".into());
    }
    Ok(key)
}
pub fn has_key(provider: Provider, area: &str) -> bool {
    key_path(provider, area).is_ok_and(|path| path.is_file())
}
pub fn save_key(provider: Provider, area: &str, raw: &str) -> Result<(), String> {
    let key = valid_key(raw)?;
    let path = key_path(provider, area)?;
    #[cfg(windows)]
    {
        let sealed = crate::credentials::protect(key.as_bytes())?;
        save_sealed(&path, &sealed)
    }
    #[cfg(not(windows))]
    {
        let _ = (key, path);
        Err("此系统暂不支持安全保存密钥，可使用对应平台的环境变量。".into())
    }
}
fn save_sealed(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let root = path.parent().ok_or("密钥路径无效。")?;
    fs::create_dir_all(root).map_err(|_| "无法创建密钥目录。")?;
    let temporary = path.with_extension(format!(
        "{}-{}.tmp",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let result = (|| {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result.map_err(|_| "无法保存加密密钥，旧密钥未主动删除。".into())
}
pub fn forget_key(provider: Provider, area: &str) -> Result<(), String> {
    let path = key_path(provider, area)?;
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err("无法移除该地区的已保存密钥。".into()),
    }
}
fn load_key(provider: Provider, area: &str) -> Result<String, String> {
    let path = key_path(provider, area)?;
    if path.is_file() {
        let bytes = fs::read(path).map_err(|_| "无法读取已保存密钥。")?;
        if bytes.len() > 32768 {
            return Err("加密密钥文件无效。".into());
        }
        #[cfg(windows)]
        {
            let raw = crate::credentials::unprotect(&bytes)?;
            let key = String::from_utf8(raw).map_err(|_| "已保存密钥格式无效。")?;
            return valid_key(&key).map(str::to_owned);
        }
        #[cfg(not(windows))]
        {
            return Err("此系统无法读取 Windows 加密密钥。".into());
        }
    }
    let variable = match provider {
        Provider::Glm => "GLM_CODING_API_KEY",
        Provider::MiniMax => "MINIMAX_API_KEY",
        _ => unreachable!(),
    };
    let key = std::env::var(variable).map_err(|_| {
        format!(
            "请在设置 → 用量保存该地区的 {} 套餐 Key，或设置 {variable}。",
            provider.name()
        )
    })?;
    valid_key(&key).map(str::to_owned)
}
fn endpoint(provider: Provider, area: &str) -> Result<&'static str, String> {
    region(area)?;
    match (provider, area) {
        (Provider::Glm, "cn") => Ok("https://open.bigmodel.cn/api/monitor/usage/quota/limit"),
        (Provider::Glm, "global") => Ok("https://api.z.ai/api/monitor/usage/quota/limit"),
        (Provider::MiniMax, "cn") => Ok("https://api.minimax.cn/v1/token_plan/remains"),
        (Provider::MiniMax, "global") => Ok("https://api.minimax.io/v1/token_plan/remains"),
        _ => Err("此平台不支持地区套餐查询。".into()),
    }
}
pub(super) fn fetch(
    provider: Provider,
    config: &UsageSettings,
    scope: &mut Option<String>,
) -> Result<QuotaSnapshot, String> {
    let (key, url, area) = if provider == Provider::Kimi {
        if [
            "KIMI_CODE_BASE_URL",
            "KIMI_CODE_OAUTH_HOST",
            "KIMI_OAUTH_HOST",
        ]
        .iter()
        .any(|name| std::env::var_os(name).is_some())
        {
            return Err("检测到 Kimi 自定义登录地址，未向官方接口发送其凭据。".into());
        }
        let key = if let Ok(key) = std::env::var("KIMI_CODE_API_KEY") {
            valid_key(&key)?.to_owned()
        } else {
            let primary = provider.path().ok_or_else(|| provider.missing())?;
            let fallback = primary
                .ancestors()
                .nth(3)
                .map(|home| home.join(".kimi-code/credentials/kimi-code.json"));
            let path = if primary.is_file() {
                primary
            } else {
                fallback
                    .filter(|p| std::env::var_os("KIMI_CODE_HOME").is_none() && p.is_file())
                    .ok_or_else(|| provider.missing())?
            };
            let value = platforms::read_json(&path, &provider.missing())?;
            if numeric(&value["expires_at"])
                .is_some_and(|at| at > 0.0 && at <= super::epoch() as f64 + 60.0)
            {
                return Err("Kimi Code 登录已过期，请在原工具更新登录后刷新。".into());
            }
            valid_key(value["access_token"].as_str().unwrap_or_default())?.to_owned()
        };
        (key, "https://api.kimi.com/coding/v1/usages", "cn")
    } else {
        let area = if provider == Provider::Glm {
            &config.glm_region
        } else {
            &config.minimax_region
        };
        (
            load_key(provider, area)?,
            endpoint(provider, area)?,
            area.as_str(),
        )
    };
    platforms::set_scope(scope, &format!("{}:{area}:{key}", provider.name()));
    query(provider, url, &key)
}
fn query(provider: Provider, url: &str, key: &str) -> Result<QuotaSnapshot, String> {
    let authorization = if provider == Provider::Glm {
        key.to_owned()
    } else {
        format!("Bearer {key}")
    };
    let mut response = platforms::agent()
        .get(url)
        .header("Authorization", authorization)
        .header("Accept", "application/json")
        .call()
        .map_err(|_| format!("{} 额度查询网络失败，请检查网络和地区。", provider.name()))?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        if provider == Provider::Glm && !(300..400).contains(&status) {
            if let Ok(value) = response.body_mut().read_json::<Value>() {
                if !value["error"].is_null()
                    || numeric(&value["code"]).is_some_and(|n| n != 0.0 && n != 200.0)
                {
                    parse_glm(&value)?;
                }
            }
        }
        return Err(match status {
            401 | 403 => format!(
                "{} 认证失败或无套餐权限，请检查登录、套餐 Key 和地区。",
                provider.name()
            ),
            429 => "额度查询过于频繁或套餐受限，请稍后重试。".into(),
            300..=399 => "额度接口发生重定向，请检查所选地区。".into(),
            _ => "额度服务暂不可用，请稍后重试。".into(),
        });
    }
    let value: Value = response
        .body_mut()
        .read_json()
        .map_err(|_| "套餐额度响应格式无效。")?;
    match provider {
        Provider::Kimi => parse_kimi(&value),
        Provider::Glm => parse_glm(&value),
        Provider::MiniMax => parse_minimax(&value),
        _ => Err("不支持的套餐平台。".into()),
    }
}
fn numeric(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|n| n.is_finite() && *n >= 0.0)
}
fn reset(value: &Value) -> Option<u64> {
    if let Some(n) = numeric(value).filter(|n| *n >= 1_000_000_000.0) {
        return Some(if n > 10_000_000_000.0 {
            n as u64 / 1000
        } else {
            n as u64
        });
    }
    chrono::DateTime::parse_from_rfc3339(value.as_str()?)
        .ok()?
        .timestamp()
        .try_into()
        .ok()
}
fn window(label: impl Into<String>, remaining: f64, at: &Value) -> QuotaWindow {
    QuotaWindow {
        label: label.into(),
        remaining: remaining.clamp(0.0, 100.0),
        resets_at: reset(at),
    }
}
fn cadence(seconds: Option<u64>) -> String {
    match seconds {
        Some(n) if n > 0 && n % 86400 == 0 => format!("{} 天", n / 86400),
        Some(n) if n > 0 && n % 3600 == 0 => format!("{} 小时", n / 3600),
        Some(n) if n > 0 => format!("{} 分钟", n.div_ceil(60)),
        _ => "套餐周期".into(),
    }
}
fn parse_kimi(value: &Value) -> Result<QuotaSnapshot, String> {
    let mut windows = Vec::new();
    for (key, label) in [
        ("limit_5h", "5 小时"),
        ("limit_7d", "7 天"),
        ("limit_month_total", "月总额度"),
        ("limit_month_code", "月编程额度"),
    ] {
        let row = &value["usages"][key];
        if let Some(used) = numeric(&row["used_ratio"]).filter(|n| *n <= 1.0) {
            windows.push(window(label, (1.0 - used) * 100.0, &row["reset_time"]));
        }
    }
    if windows.is_empty() {
        let section = |row: &Value, label: String| -> Option<QuotaWindow> {
            let limit = numeric(&row["limit"]).filter(|n| *n > 0.0)?;
            let remaining = numeric(&row["remaining"])
                .or_else(|| numeric(&row["used"]).map(|n| (limit - n).max(0.0)))?;
            Some(window(label, remaining / limit * 100.0, &row["resetTime"]))
        };
        if let Some(w) = section(&value["usage"], "7 天".into()) {
            windows.push(w);
        }
        for row in value["limits"].as_array().into_iter().flatten() {
            let seconds = row["window"]["duration"]
                .as_u64()
                .zip(match row["window"]["timeUnit"].as_str() {
                    Some("TIME_UNIT_MINUTE") => Some(60),
                    Some("TIME_UNIT_HOUR") => Some(3600),
                    Some("TIME_UNIT_DAY") => Some(86400),
                    Some("TIME_UNIT_SECOND") => Some(1),
                    _ => None,
                })
                .and_then(|(a, b)| a.checked_mul(b));
            if let Some(w) = section(&row["detail"], cadence(seconds)) {
                windows.push(w);
            }
        }
    }
    platforms::quota("Kimi Code", None, windows, None)
}
fn parse_glm(value: &Value) -> Result<QuotaSnapshot, String> {
    if value["success"] == false
        || !value["error"].is_null()
        || numeric(&value["code"]).is_some_and(|n| n != 0.0 && n != 200.0)
    {
        let code = numeric(&value["code"]).or_else(|| numeric(&value["error"]["code"]));
        return Err(match code.map(|n| n as u64) {
            Some(1003) => "GLM 套餐 Key 已过期。",
            Some(1309 | 1314) => "GLM 套餐已到期或失效。",
            Some(1315) => "请使用所选地区的 GLM Coding Plan 套餐 Key。",
            Some(1302 | 429) => "GLM 查询过于频繁，请稍后重试。",
            _ => "GLM 未返回有效套餐，请核对套餐 Key、地区和套餐状态。",
        }
        .into());
    }
    let data = if value["data"].is_object() {
        &value["data"]
    } else {
        value
    };
    let mut windows = Vec::new();
    let mut tools = Vec::new();
    for row in data["limits"].as_array().ok_or("GLM 未返回额度窗口。")? {
        let Some(used) = numeric(&row["percentage"]).filter(|n| *n <= 100.0) else {
            continue;
        };
        let seconds = row["number"]
            .as_u64()
            .zip(match row["unit"].as_u64() {
                Some(1) => Some(86400),
                Some(3) => Some(3600),
                Some(5) => Some(60),
                Some(6) => Some(604800),
                _ => None,
            })
            .and_then(|(a, b)| a.checked_mul(b));
        match row["type"].as_str() {
            Some("TOKENS_LIMIT" | "CREDIT_LIMIT") => windows.push(window(
                cadence(seconds),
                100.0 - used,
                &row["nextResetTime"],
            )),
            Some("TIME_LIMIT") => tools.push(format!("工具调用剩余 {:.0}%", 100.0 - used)),
            _ => {}
        }
    }
    if windows.is_empty() {
        return Err("GLM 未返回编程额度，工具额度不能代替编程套餐。".into());
    }
    platforms::quota(
        "GLM Coding Plan",
        data["level"].as_str(),
        windows,
        (!tools.is_empty()).then(|| tools.join(" · ")),
    )
}
fn parse_minimax(value: &Value) -> Result<QuotaSnapshot, String> {
    if numeric(&value["base_resp"]["status_code"]).is_some_and(|n| n != 0.0) {
        return Err("MiniMax 套餐查询失败，请检查地区和套餐 Key。".into());
    }
    let rows = value["model_remains"]
        .as_array()
        .ok_or("MiniMax 未返回模型额度。")?;
    let row = rows
        .iter()
        .find(|r| r["model_name"] == "general")
        .or_else(|| rows.iter().find(|r| r["model_name"] == "MiniMax-M*"))
        .ok_or("MiniMax 未返回可识别的编程套餐池。")?;
    let mut windows = Vec::new();
    let mut detail = None;
    for (prefix, end, label) in [
        ("current_interval", "end_time", "当前周期"),
        ("current_weekly", "weekly_end_time", "本周"),
    ] {
        let status = &row[format!("{prefix}_status")];
        if !status.is_null() && !matches!(status.as_u64(), Some(1 | 2)) {
            continue;
        }
        let explicit = &row[format!("{prefix}_remaining_percent")];
        let remaining = if !explicit.is_null() {
            numeric(explicit).filter(|n| *n <= 100.0)
        } else {
            numeric(&row[format!("{prefix}_total_count")])
                .filter(|n| *n > 0.0)
                .and_then(|total| {
                    numeric(&row[format!("{prefix}_usage_count")])
                        .filter(|n| *n <= total)
                        .map(|remaining| remaining / total * 100.0)
                })
        };
        if let Some(mut remaining) = remaining {
            if prefix == "current_weekly" {
                if let Some(boost) =
                    numeric(&row["weekly_boost_permille"]).filter(|n| *n > 0.0 && *n <= 10000.0)
                {
                    remaining *= boost / 1000.0;
                    if remaining > 100.0 {
                        detail = Some(format!(
                            "周额度含加成，实际剩余 {remaining:.0}%（进度条最多显示 100%）"
                        ));
                    }
                }
            }
            windows.push(window(label, remaining, &row[end]));
        }
    }
    platforms::quota("MiniMax Coding Plan", None, windows, detail)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn kimi_supports_ratio_and_legacy_count_windows_without_inventing_empty_quota() {
        let q=parse_kimi(&json!({"usages":{"limit_5h":{"used_ratio":"0.25","reset_time":"2030-01-01T00:00:00Z"},"limit_month_code":{"used_ratio":0}}})).unwrap();
        assert_eq!(q.groups[0].windows[0].remaining, 75.0);
        assert_eq!(q.groups[0].windows.len(), 2);
        assert!(q.groups[0].windows[0].resets_at.is_some());
        let q=parse_kimi(&json!({"usage":{"limit":"100","remaining":"70"},"limits":[{"window":{"duration":300,"timeUnit":"TIME_UNIT_MINUTE"},"detail":{"limit":20,"used":5}}]})).unwrap();
        assert_eq!(q.groups[0].windows[0].remaining, 70.0);
        assert_eq!(q.groups[0].windows[1].remaining, 75.0);
        assert!(parse_kimi(&json!({})).is_err());
    }
    #[test]
    fn glm_separates_tool_allowance_and_preserves_safe_business_errors() {
        let q=parse_glm(&json!({"success":true,"code":200,"data":{"level":"Pro","limits":[
            {"type":"TOKENS_LIMIT","unit":3,"number":5,"percentage":20,"nextResetTime":1900000000000u64},
            {"type":"CREDIT_LIMIT","unit":6,"number":1,"percentage":75},
            {"type":"TIME_LIMIT","percentage":50}]}})).unwrap();
        assert_eq!(q.groups[0].windows.len(), 2);
        assert_eq!(q.groups[0].windows[0].label, "5 小时");
        assert_eq!(q.groups[0].windows[0].remaining, 80.0);
        assert_eq!(q.groups[0].windows[0].resets_at, Some(1900000000));
        assert!(q.groups[0].credits.as_ref().unwrap().contains("工具"));
        assert!(
            parse_glm(&json!({"data":{"limits":[{"type":"TIME_LIMIT","percentage":0}]}})).is_err()
        );
        let error = parse_glm(&json!({"code":1315,"msg":"private-key"})).unwrap_err();
        assert!(error.contains("套餐 Key") && !error.contains("private-key"));
    }
    #[test]
    fn minimax_usage_count_means_remaining_and_shared_pool_wins() {
        let q=parse_minimax(&json!({"model_remains":[
            {"model_name":"MiniMax-M*","current_interval_remaining_percent":90},
            {"model_name":"general","current_interval_total_count":100,"current_interval_usage_count":75,"end_time":1900000000000u64,
                "current_weekly_remaining_percent":80,"weekly_boost_permille":1500}]})).unwrap();
        assert_eq!(q.groups[0].windows[0].remaining, 75.0);
        assert_eq!(q.groups[0].windows[1].remaining, 100.0);
        assert!(q.groups[0].credits.as_ref().unwrap().contains("120%"));
        for row in [
            json!({"model_name":"video","current_interval_remaining_percent":80}),
            json!({"model_name":"general","current_interval_status":3,"current_interval_remaining_percent":100}),
            json!({"model_name":"general","current_interval_total_count":0}),
            json!({"model_name":"general","current_interval_remaining_percent":101,"current_interval_total_count":100,"current_interval_usage_count":100}),
        ] {
            assert!(parse_minimax(&json!({"model_remains":[row]})).is_err());
        }
    }
    #[test]
    fn regions_are_fixed_and_encrypted_store_replaces_atomically() {
        assert_eq!(
            endpoint(Provider::Glm, "global").unwrap(),
            "https://api.z.ai/api/monitor/usage/quota/limit"
        );
        assert_eq!(
            endpoint(Provider::MiniMax, "cn").unwrap(),
            "https://api.minimax.cn/v1/token_plan/remains"
        );
        assert!(endpoint(Provider::Glm, "https://other.invalid").is_err());
        assert_ne!(
            key_path(Provider::Glm, "cn").unwrap(),
            key_path(Provider::Glm, "global").unwrap()
        );
        assert!(valid_key("key\r\nInjected: x").is_err());
        let root = std::env::temp_dir().join(format!(
            "nieoland-plan-vault-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = root.join("key.bin");
        #[cfg(windows)]
        {
            let key = b"synthetic-only-never-a-real-key";
            let encrypted = crate::credentials::protect(key).unwrap();
            save_sealed(&path, &encrypted).unwrap();
            save_sealed(&path, &encrypted).unwrap();
            let saved = fs::read(&path).unwrap();
            assert!(!saved.windows(key.len()).any(|w| w == key));
            assert_eq!(crate::credentials::unprotect(&saved).unwrap(), key);
            fs::remove_file(&path).unwrap();
        }
        assert_eq!(
            fs::canonicalize(&root).unwrap().parent().unwrap(),
            fs::canonicalize(std::env::temp_dir()).unwrap()
        );
        fs::remove_dir(root).unwrap();
    }
    #[test]
    fn plan_requests_use_provider_authorization_and_do_not_follow_region_redirects() {
        use std::{
            io::{BufRead, BufReader, Write},
            net::TcpListener,
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let worker = std::thread::spawn(move || {
            for expected in [
                "authorization: synthetic",
                "authorization: bearer synthetic",
                "authorization: bearer synthetic",
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                    .unwrap();
                let mut reader = BufReader::new(&mut stream);
                let mut headers = String::new();
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" {
                        break;
                    }
                    headers.push_str(&line);
                }
                assert!(headers.to_lowercase().contains(expected));
                stream.write_all(b"HTTP/1.1 302 Found\r\nLocation: https://wrong-region.invalid\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            }
        });
        for provider in [Provider::Glm, Provider::MiniMax, Provider::Kimi] {
            let error = query(provider, &url, "synthetic").unwrap_err();
            assert!(error.contains("地区") && !error.contains("synthetic"));
        }
        worker.join().unwrap();
    }
}
