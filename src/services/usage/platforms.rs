//! Read-only integrations for existing tool logins. No refresh tokens or credentials are written.
use super::{epoch, QuotaGroup, QuotaSnapshot, QuotaWindow};
use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    Engine,
};
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
#[cfg(windows)]
#[path = "cursor_crypto.rs"]
pub(in crate::services) mod cursor_crypto;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    Claude,
    Gemini,
    Cursor,
    Kimi,
    Glm,
    MiniMax,
}
impl Provider {
    pub const ALL: [Self; 6] = [
        Self::Claude,
        Self::Gemini,
        Self::Cursor,
        Self::Kimi,
        Self::Glm,
        Self::MiniMax,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Gemini => "Gemini CLI",
            Self::Cursor => "Cursor",
            Self::Kimi => "Kimi Code",
            Self::Glm => "GLM Coding Plan",
            Self::MiniMax => "MiniMax Coding Plan",
        }
    }
    pub fn source(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code 本机 OAuth",
            Self::Gemini => "Gemini CLI / Code Assist",
            Self::Cursor => "Cursor 本机登录",
            Self::Kimi => "Kimi Code 登录 / 套餐 Key",
            Self::Glm => "GLM Coding Plan 套餐 Key",
            Self::MiniMax => "MiniMax Coding Plan 套餐 Key",
        }
    }
    pub fn dashboard(self) -> &'static str {
        match self {
            Self::Claude => "https://claude.ai/settings/usage",
            Self::Gemini => "https://cloud.google.com/gemini/docs/quotas",
            Self::Cursor => "https://cursor.com/dashboard?tab=usage",
            Self::Kimi => "https://www.kimi.com/code/console",
            Self::Glm => "https://bigmodel.cn/console/overview",
            Self::MiniMax => "https://platform.minimaxi.com/user-center/payment/coding-plan",
        }
    }
    pub fn path(self) -> Option<PathBuf> {
        match self {
            Self::Claude => std::env::var_os("CLAUDE_CONFIG_DIR")
                .map(PathBuf::from)
                .or_else(|| home().map(|p| p.join(".claude")))
                .map(|p| p.join(".credentials.json")),
            Self::Gemini => home().map(|p| p.join(".gemini/oauth_creds.json")),
            Self::Cursor => cursor_root().map(|p| p.join("User/globalStorage/state.vscdb")),
            Self::Kimi => std::env::var_os("KIMI_CODE_HOME")
                .map(PathBuf::from)
                .or_else(|| home().map(|h| h.join(".kimi")))
                .map(|h| h.join("credentials/kimi-code.json")),
            Self::Glm | Self::MiniMax => None,
        }
    }
    pub fn missing(self) -> String {
        let message = match self {
            Self::Claude => "未检测到 Claude Code 登录；请在 Claude Code 中执行 /login 后刷新。",
            Self::Gemini => "未检测到 Gemini CLI OAuth 登录；请在 Gemini CLI 中使用 Google 账号登录后刷新。API Key 登录不提供此套餐额度。",
            Self::Cursor => "未检测到 Cursor 登录；请打开 Cursor 并登录后刷新。",
            Self::Kimi=>"未检测到 Kimi Code 登录，请在 CLI 登录后刷新，或设置 KIMI_CODE_API_KEY。",
            Self::Glm|Self::MiniMax=>"请在设置 → 用量中保存对应地区的 Coding Plan 套餐 Key。",
        };
        message.into()
    }
}
fn home() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}
fn cursor_root() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("APPDATA").map(|p| PathBuf::from(p).join("Cursor"))
    }
    #[cfg(not(windows))]
    {
        home().map(|p| p.join(".config/Cursor"))
    }
}
pub(super) fn read_json(path: &Path, missing: &str) -> Result<Value, String> {
    use std::io::Read;
    let file = fs::File::open(path).map_err(|_| missing.to_owned())?;
    let mut bytes = Vec::new();
    file.take(2 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "无法读取本机登录信息。".to_owned())?;
    if bytes.len() > 2 * 1024 * 1024 {
        return Err("本机登录文件过大，未读取。".into());
    }
    serde_json::from_slice(&bytes)
        .map_err(|_| "本机登录信息暂不可读，请打开对应工具后重试。".into())
}
fn token(value: &Value, key: &str, expires: &str) -> Result<String, String> {
    if value[expires]
        .as_u64()
        .is_some_and(|at| at <= epoch().saturating_add(60) * 1000)
    {
        return Err("本机登录已过期，请打开对应工具更新登录后刷新。".into());
    }
    value[key]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() < 65536 && s.bytes().all(|c| c > 32 && c < 127))
        .map(str::to_owned)
        .ok_or_else(|| "没有可用的本机 OAuth 登录，请在对应工具重新登录。".into())
}
pub(super) fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .max_redirects(0)
        .http_status_as_error(false)
        .build()
        .into()
}
fn response(
    mut response: ureq::http::Response<ureq::Body>,
    provider: Provider,
) -> Result<Value, String> {
    match response.status().as_u16() {
        200 => {}
        401 | 403 => {
            return Err(format!(
                "{} 登录失效、权限不足或套餐不支持；请在原工具检查后刷新。",
                provider.name()
            ))
        }
        429 => return Err(format!("{} 查询过于频繁，请稍后重试。", provider.name())),
        _ => {
            return Err(format!(
                "{} 额度服务暂不可用，请稍后重试。",
                provider.name()
            ))
        }
    }
    response
        .body_mut()
        .read_json()
        .map_err(|_| format!("{} 额度响应格式已变化，暂时无法读取。", provider.name()))
}
fn get(url: &str, auth: &str, provider: Provider) -> Result<Value, String> {
    let mut request = agent().get(url);
    request = if provider == Provider::Cursor {
        request.header("Cookie", auth)
    } else {
        request
            .header("Authorization", format!("Bearer {auth}"))
            .header("anthropic-beta", "oauth-2025-04-20")
    };
    response(
        request
            .call()
            .map_err(|_| format!("无法连接 {}，请检查网络或代理。", provider.name()))?,
        provider,
    )
}
fn post(url: &str, auth: &str, body: Value) -> Result<Value, String> {
    response(
        agent()
            .post(url)
            .header("Authorization", format!("Bearer {auth}"))
            .send_json(body)
            .map_err(|_| "无法连接 Gemini CLI 额度接口，请检查网络或代理。".to_owned())?,
        Provider::Gemini,
    )
}
pub fn fetch(
    provider: Provider,
    config: &crate::settings::UsageSettings,
) -> (Result<QuotaSnapshot, String>, Option<String>) {
    let mut scope = None;
    let result = fetch_scoped(provider, config, &mut scope);
    (result, scope)
}
pub(super) fn set_scope(scope: &mut Option<String>, auth: &str) {
    use sha1::{Digest, Sha1};
    *scope = Some(format!("{:x}", Sha1::digest(auth.as_bytes())));
}
fn fetch_scoped(
    provider: Provider,
    config: &crate::settings::UsageSettings,
    scope: &mut Option<String>,
) -> Result<QuotaSnapshot, String> {
    if matches!(provider, Provider::Kimi | Provider::Glm | Provider::MiniMax) {
        return super::plans::fetch(provider, config, scope);
    }
    let path = provider.path().ok_or_else(|| provider.missing())?;
    match provider {
        Provider::Claude => {
            let credentials = read_json(&path, &provider.missing())?;
            let auth = token(&credentials["claudeAiOauth"], "accessToken", "expiresAt")?;
            set_scope(scope, &auth);
            let result = get("https://api.anthropic.com/api/oauth/usage", &auth, provider)?;
            parse_claude(
                &result,
                credentials["claudeAiOauth"]["subscriptionType"].as_str(),
            )
        }
        Provider::Gemini => {
            let credentials = read_json(&path, &provider.missing())?;
            let auth = token(&credentials, "access_token", "expiry_date")?;
            set_scope(scope, &auth);
            let assist = post(
                "https://cloudcode-pa.googleapis.com/v1internal:loadCodeAssist",
                &auth,
                json!({"metadata":{"ideType":"GEMINI_CLI","pluginType":"GEMINI"}}),
            )?;
            if assist["paidTier"]["name"].as_str().is_none()
                && assist["currentTier"].is_null()
                && assist["ineligibleTiers"].as_array().is_some_and(|rows| {
                    rows.iter().any(|r| r["reasonCode"] == "UNSUPPORTED_CLIENT")
                })
            {
                return Err("此账号不再提供 Gemini CLI 消费者套餐额度，请在 Google 对应服务中确认账号资格。".into());
            }
            let project = assist["cloudaicompanionProject"]
                .as_str()
                .or_else(|| assist["cloudaicompanionProject"]["id"].as_str());
            let result = post(
                "https://cloudcode-pa.googleapis.com/v1internal:retrieveUserQuota",
                &auth,
                project.map_or(json!({}), |id| json!({"project":id})),
            )?;
            parse_gemini(
                &result,
                assist["paidTier"]["name"]
                    .as_str()
                    .or_else(|| assist["currentTier"]["name"].as_str()),
            )
        }
        Provider::Kimi | Provider::Glm | Provider::MiniMax => unreachable!(),
        Provider::Cursor => {
            let raw = read_cursor_token(&path)?;
            let auth = cursor_cookie(&raw)?;
            set_scope(scope, &auth);
            parse_cursor(&get(
                "https://cursor.com/api/usage-summary",
                &auth,
                provider,
            )?)
        }
    }
}
fn reset(value: &Value) -> Option<u64> {
    let text = value.as_str()?;
    chrono::DateTime::parse_from_rfc3339(text)
        .ok()
        .and_then(|d| d.timestamp().try_into().ok())
}
fn number(value: &Value) -> Option<f64> {
    value.as_f64().filter(|n| n.is_finite() && *n >= 0.0)
}
pub(super) fn quota(
    name: &str,
    plan: Option<&str>,
    windows: Vec<QuotaWindow>,
    credits: Option<String>,
) -> Result<QuotaSnapshot, String> {
    if windows.is_empty() && credits.is_none() {
        return Err("当前账号没有返回可用额度，可能不支持此套餐或接口已变化。".into());
    }
    Ok(QuotaSnapshot {
        restricted: false,
        groups: vec![QuotaGroup {
            name: name.into(),
            plan: plan.map(str::to_owned),
            windows,
            credits,
        }],
    })
}
fn parse_claude(value: &Value, plan: Option<&str>) -> Result<QuotaSnapshot, String> {
    let mut windows = Vec::new();
    for (field, label) in [
        ("five_hour", "5 小时"),
        ("seven_day", "7 天"),
        ("seven_day_sonnet", "Sonnet · 7 天"),
        ("seven_day_opus", "Opus · 7 天"),
    ] {
        let row = if field == "seven_day" && value[field].is_null() {
            &value["seven_day_oauth_apps"]
        } else {
            &value[field]
        };
        if let Some(used) = number(&row["utilization"]) {
            windows.push(QuotaWindow {
                label: label.into(),
                remaining: (100.0 - used).clamp(0.0, 100.0),
                resets_at: reset(&row["resets_at"]),
            });
        }
    }
    quota("Claude Code", plan, windows, None)
}
fn parse_gemini(value: &Value, plan: Option<&str>) -> Result<QuotaSnapshot, String> {
    let rows = value["buckets"]
        .as_array()
        .ok_or("Gemini CLI 未返回模型额度。")?;
    let mut windows = BTreeMap::<String, QuotaWindow>::new();
    for row in rows {
        let Some(fraction) = number(&row["remainingFraction"]).filter(|n| *n <= 1.0) else {
            continue;
        };
        let Some(model) = row["modelId"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        let window = QuotaWindow {
            label: model.into(),
            remaining: (fraction * 100.0).clamp(0.0, 100.0),
            resets_at: reset(&row["resetTime"]),
        };
        if windows
            .get(model)
            .is_none_or(|old| window.remaining < old.remaining)
        {
            windows.insert(model.into(), window);
        }
    }
    quota(
        "Gemini CLI / Code Assist",
        plan,
        windows.into_values().collect(),
        None,
    )
}
fn used_percent(row: &Value) -> Option<f64> {
    let limit = number(&row["limit"]).or_else(|| number(&row["breakdown"]["total"]))?;
    if limit <= 0.0 {
        return None;
    }
    let used = number(&row["used"]).or_else(|| {
        number(&row["remaining"])
            .filter(|r| *r <= limit)
            .map(|r| limit - r)
    })?;
    Some(used / limit * 100.0)
}
fn parse_cursor(value: &Value) -> Result<QuotaSnapshot, String> {
    let mut windows = Vec::new();
    let end = reset(&value["billingCycleEnd"]);
    let plan = &value["individualUsage"]["plan"];
    if plan["enabled"] != false {
        let used = number(&plan["totalPercentUsed"]).or_else(|| used_percent(plan));
        if let Some(used) = used {
            windows.push(QuotaWindow {
                label: "账期套餐额度".into(),
                remaining: (100.0 - used).clamp(0.0, 100.0),
                resets_at: end,
            });
        }
        for (field, label) in [
            ("autoPercentUsed", "Auto · 当前账期"),
            ("apiPercentUsed", "API · 当前账期"),
        ] {
            if let Some(used) = number(&plan[field]) {
                windows.push(QuotaWindow {
                    label: label.into(),
                    remaining: (100.0 - used).clamp(0.0, 100.0),
                    resets_at: end,
                });
            }
        }
    }
    for (row, label) in [
        (&value["individualUsage"]["overall"], "个人账期上限"),
        (&value["teamUsage"]["pooled"], "团队共享账期"),
    ] {
        if row["enabled"] != false {
            if let Some(used) = used_percent(row) {
                windows.push(QuotaWindow {
                    label: label.into(),
                    remaining: (100.0 - used).clamp(0.0, 100.0),
                    resets_at: end,
                });
            }
        }
    }
    let demand = &value["individualUsage"]["onDemand"];
    let credits = if demand["enabled"] == true {
        number(&demand["used"]).map(|used| format!("按量已用 USD {:.2}（当前账期）", used / 100.0))
    } else if value["isUnlimited"] == true {
        Some("接口标记套餐不限量".into())
    } else {
        None
    };
    quota("Cursor", value["membershipType"].as_str(), windows, credits)
}
fn read_cursor_token(path: &Path) -> Result<String, String> {
    let mut uri = url::Url::from_file_path(path).map_err(|_| "Cursor 登录路径无效。")?;
    let wal = PathBuf::from(format!("{}-wal", path.display()));
    if !wal.exists() {
        uri.set_query(Some("immutable=1"));
    }
    let db = Connection::open_with_flags(
        uri.as_str(),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|_| Provider::Cursor.missing())?;
    db.busy_timeout(Duration::from_millis(300))
        .map_err(|_| "Cursor 登录存储忙，请稍后重试。")?;
    let raw = db
        .query_row(
            "SELECT value FROM ItemTable WHERE key='cursorAuth/accessToken'",
            [],
            |row| {
                let bytes = row.get_ref(0)?.as_bytes()?;
                let text = String::from_utf8(bytes.to_vec())
                    .ok()
                    .filter(|s| !s.contains('\0'))
                    .or_else(|| {
                        if bytes.len() % 2 != 0 {
                            return None;
                        }
                        String::from_utf16(
                            &bytes
                                .chunks_exact(2)
                                .map(|b| u16::from_le_bytes([b[0], b[1]]))
                                .collect::<Vec<_>>(),
                        )
                        .ok()
                    });
                Ok(text)
            },
        )
        .map_err(|_| Provider::Cursor.missing())?
        .ok_or_else(|| Provider::Cursor.missing())?;
    if let Some(encoded) = raw.strip_prefix("cursor-safe-storage:v1:") {
        #[cfg(windows)]
        {
            let state = path
                .ancestors()
                .nth(3)
                .ok_or("Cursor 登录路径无效。")?
                .join("Local State");
            let local = read_json(&state, "无法读取 Cursor 加密登录，请打开 Cursor 后重试。")?;
            let key = local["os_crypt"]["encrypted_key"]
                .as_str()
                .ok_or("Cursor 登录加密格式不支持。")?;
            let key = STANDARD
                .decode(key)
                .map_err(|_| "Cursor 登录加密格式无效。")?;
            let key = crate::credentials::unprotect(
                key.strip_prefix(b"DPAPI")
                    .ok_or("Cursor 登录加密格式不支持。")?,
            )?;
            let bytes = STANDARD
                .decode(encoded)
                .map_err(|_| "Cursor 登录加密格式无效。")?;
            return String::from_utf8(cursor_crypto::decrypt(&key, &bytes)?)
                .map_err(|_| "Cursor 登录解码失败。".into());
        }
        #[cfg(not(windows))]
        {
            let _ = encoded;
            return Err("当前系统不支持读取 Cursor 加密登录。".into());
        }
    }
    Ok(raw)
}
fn cursor_cookie(raw: &str) -> Result<String, String> {
    let token = raw.trim();
    let payload = token
        .split('.')
        .nth(1)
        .and_then(|s| URL_SAFE_NO_PAD.decode(s).ok())
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .ok_or("Cursor 登录格式无效，请重新登录 Cursor。")?;
    let subject = payload["sub"]
        .as_str()
        .filter(|s| {
            !s.is_empty()
                && s.len() < 1024
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'|'))
        })
        .ok_or("Cursor 登录缺少账号标记。")?;
    if payload["exp"].as_u64().is_none_or(|at| at <= epoch() + 60) {
        return Err("Cursor 登录已过期，请打开 Cursor 更新登录。".into());
    }
    if token.len() > 65536
        || !token
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
    {
        return Err("Cursor 登录格式无效。".into());
    }
    Ok(format!(
        "WorkosCursorSessionToken={}%3A%3A{token}",
        url::form_urlencoded::byte_serialize(subject.as_bytes()).collect::<String>()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn claude_uses_only_reported_windows_and_iso_resets() {
        let quota=parse_claude(&json!({"five_hour":null,"seven_day_oauth_apps":{"utilization":43,"resets_at":"2030-01-01T12:00:00Z"},"seven_day_sonnet":{"utilization":100},"seven_day_opus":{"utilization":"0"}}),Some("max")).unwrap();
        let group = &quota.groups[0];
        assert_eq!(group.plan.as_deref(), Some("max"));
        assert_eq!(group.windows.len(), 2);
        assert_eq!(group.windows[0].remaining, 57.0);
        assert_eq!(group.windows[0].resets_at, Some(1893499200));
        assert_eq!(group.windows[1].remaining, 0.0);
        assert!(parse_claude(&json!({}), None).is_err());
    }
    #[test]
    fn gemini_selects_lowest_real_model_bucket_and_ignores_invalid_values() {
        let quota = parse_gemini(
            &json!({"buckets":[
                {"modelId":"gemini-pro","remainingFraction":0.7,"resetTime":"2030-01-01T00:00:00Z"},
                {"modelId":"gemini-pro","remainingFraction":0.2},
                {"modelId":"gemini-flash","remainingFraction":0},
                {"modelId":"invalid","remainingFraction":1.5},
                {"modelId":"missing"},
                {"modelId":"string","remainingFraction":"1"}
            ]}),
            Some("Standard"),
        )
        .unwrap();
        let windows = &quota.groups[0].windows;
        assert_eq!(windows.len(), 2);
        assert_eq!(
            windows
                .iter()
                .find(|w| w.label == "gemini-pro")
                .unwrap()
                .remaining,
            20.0
        );
        assert_eq!(
            windows
                .iter()
                .find(|w| w.label == "gemini-flash")
                .unwrap()
                .remaining,
            0.0
        );
        assert!(parse_gemini(&json!({"buckets":[]}), None).is_err());
    }
    #[test]
    fn cursor_uses_cents_billing_cycle_and_actual_personal_or_team_limits() {
        let quota=parse_cursor(&json!({"membershipType":"pro","billingCycleEnd":"2030-02-01T00:00:00Z","individualUsage":{
            "plan":{"enabled":true,"used":800,"limit":2000,"autoPercentUsed":12,"apiPercentUsed":28},
            "onDemand":{"enabled":true,"used":1234},"overall":{"limit":10000,"remaining":7500}},
            "teamUsage":{"pooled":{"limit":20000,"used":4000}}})).unwrap();
        let group = &quota.groups[0];
        assert_eq!(group.windows.len(), 5);
        assert_eq!(group.windows[0].remaining, 60.0);
        assert_eq!(group.windows[3].remaining, 75.0);
        assert_eq!(group.windows[4].remaining, 80.0);
        assert!(group.credits.as_ref().unwrap().contains("12.34"));
        assert!(group.windows[0].resets_at.is_some());
        assert!(parse_cursor(&json!({"individualUsage":{"plan":{"limit":0}}})).is_err());
        assert!(parse_cursor(&json!({})).is_err());
    }
    #[test]
    fn credential_expiry_and_cursor_identity_do_not_leak_or_accept_header_injection() {
        assert!(token(
            &json!({"access_token":"secret","expiry_date":1}),
            "access_token",
            "expiry_date"
        )
        .unwrap_err()
        .contains("过期"));
        assert!(token(
            &json!({"access_token":"secret\r\nX: bad"}),
            "access_token",
            "expiry_date"
        )
        .is_err());
        let claims = json!({"sub":"user_123","exp":epoch()+3600});
        let jwt = format!(
            "header.{}.signature",
            URL_SAFE_NO_PAD.encode(claims.to_string())
        );
        assert_eq!(
            cursor_cookie(&jwt).unwrap(),
            format!("WorkosCursorSessionToken=user_123%3A%3A{jwt}")
        );
        for claims in [
            json!({"sub":"user_123","exp":1}),
            json!({"sub":"user_123"}),
            json!({"sub":"user;Injected=1","exp":epoch()+1000}),
        ] {
            let jwt = format!(
                "header.{}.signature",
                URL_SAFE_NO_PAD.encode(claims.to_string())
            );
            let error = cursor_cookie(&jwt).unwrap_err();
            assert!(!error.contains(&jwt));
        }
    }
    #[test]
    fn platform_http_uses_scoped_headers_and_never_echoes_errors() {
        use std::{
            io::{BufRead, BufReader, Write},
            net::TcpListener,
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let worker = std::thread::spawn(move || {
            for (i, expected) in [
                "authorization: bearer synthetic",
                "cookie: workoscursorsessiontoken=synthetic",
                "authorization: bearer synthetic",
            ]
            .into_iter()
            .enumerate()
            {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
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
                if i == 0 {
                    assert!(headers.contains("oauth-2025-04-20"));
                }
                if i == 2 {
                    assert!(headers.starts_with("POST "));
                }
                let body = "private-secret-response";
                write!(stream,"HTTP/1.1 403 Forbidden\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
            }
        });
        for error in [
            get(&endpoint, "synthetic", Provider::Claude).unwrap_err(),
            get(
                &endpoint,
                "WorkosCursorSessionToken=synthetic",
                Provider::Cursor,
            )
            .unwrap_err(),
            post(&endpoint, "synthetic", json!({})).unwrap_err(),
        ] {
            assert!(!error.contains("synthetic") && !error.contains("private-secret"));
        }
        worker.join().unwrap();
    }
    #[test]
    fn cursor_database_is_read_only_and_supports_utf16_tokens_without_sidecars() {
        let root = std::env::temp_dir().join(format!(
            "nieoland-cursor-test-{}-{}",
            std::process::id(),
            epoch()
        ));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("state.vscdb");
        let db = Connection::open(&path).unwrap();
        db.execute_batch("CREATE TABLE ItemTable(key TEXT,value BLOB)")
            .unwrap();
        let jwt = format!(
            "header.{}.signature",
            URL_SAFE_NO_PAD.encode(json!({"sub":"test","exp":epoch()+3600}).to_string())
        );
        let bytes: Vec<u8> = jwt.encode_utf16().flat_map(u16::to_le_bytes).collect();
        db.execute(
            "INSERT INTO ItemTable VALUES('cursorAuth/accessToken',?1)",
            [bytes],
        )
        .unwrap();
        drop(db);
        let before = fs::read(&path).unwrap();
        assert_eq!(read_cursor_token(&path).unwrap(), jwt);
        assert_eq!(fs::read(&path).unwrap(), before);
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        let resolved = fs::canonicalize(&root).unwrap();
        assert_eq!(
            resolved.parent().unwrap(),
            fs::canonicalize(std::env::temp_dir()).unwrap()
        );
        fs::remove_file(path).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
