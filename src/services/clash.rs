use crate::settings::ClashSettings;
use serde_json::{json, Value};
use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
    os::windows::io::AsRawHandle,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};
use ureq::http::Request;
use windows::{
    core::{s, w, BOOL, PCWSTR},
    Win32::{
        Foundation::{FreeLibrary, HANDLE},
        System::{
            LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32},
            Pipes::PeekNamedPipe,
            Registry::{
                RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_DWORD, REG_SZ,
                RRF_RT_REG_DWORD,
            },
        },
    },
};

pub const MODES: [(&str, &str); 3] = [("rule", "规则"), ("global", "全局"), ("direct", "直连")];
const PIPE_DIR: &str = r"\\.\pipe\";
const MAX_RESPONSE: usize = 16 * 1024 * 1024;
const INTERNET_SETTINGS: PCWSTR =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings");

#[derive(Default)]
pub struct Snapshot {
    pub mode: String,
    pub tun: bool,
    pub sysproxy: bool,
    pub up: f64,
    pub down: f64,
    pub nodes: Nodes,
}

#[derive(Clone, Default)]
pub struct Nodes {
    pub group: String,
    pub current: String,
    pub choices: Vec<String>,
    pub delay: Option<u64>,
    pub timed_out: bool,
}

pub enum Action {
    Mode(&'static str),
    Tun(bool),
    Sysproxy(bool),
    Select(String, String),
    Delay(String),
}

enum Endpoint {
    Http(String),
    Pipe(PathBuf),
}

#[derive(Default)]
struct ControllerConfig {
    host: String,
    pipe: String,
    secret: String,
}

pub struct Client {
    settings: ClashSettings,
    http: ureq::Agent,
    endpoint: Option<Endpoint>,
    secret: String,
    totals: Option<(Instant, u64, u64)>,
    proxies: Option<(Instant, String, Nodes)>,
}

impl Client {
    pub fn new(settings: ClashSettings) -> Self {
        Self {
            settings,
            http: ureq::Agent::config_builder()
                .proxy(None)
                .max_redirects(0)
                .http_status_as_error(false)
                .timeout_connect(Some(Duration::from_millis(600)))
                .timeout_global(Some(Duration::from_secs(5)))
                .build()
                .into(),
            endpoint: None,
            secret: String::new(),
            totals: None,
            proxies: None,
        }
    }

    pub fn update(mut self, action: Option<Action>) -> (Self, Option<Snapshot>) {
        let mut tested = None;
        if let Some(action) = action {
            self.proxies = None;
            match action {
                Action::Mode(mode) => {
                    self.request("PATCH", "/configs", Some(json!({"mode": mode})));
                }
                Action::Tun(enabled) => {
                    self.request(
                        "PATCH",
                        "/configs",
                        Some(json!({"tun": {"enable": enabled}})),
                    );
                }
                Action::Sysproxy(enabled) => {
                    write_sysproxy(enabled, self.settings.proxy_port);
                }
                Action::Select(group, name) => {
                    let path = format!("/proxies/{}", escape(&group));
                    self.request("PUT", &path, Some(json!({"name": name})));
                }
                Action::Delay(name) => {
                    let path = format!(
                        "/proxies/{}/delay?timeout=3000&url=http%3A%2F%2Fwww.gstatic.com%2Fgenerate_204",
                        escape(&name)
                    );
                    let delay = self
                        .request("GET", &path, None)
                        .and_then(|data| data["delay"].as_u64())
                        .filter(|&delay| delay > 0);
                    tested = Some((name, delay));
                }
            }
        }
        let mut snapshot = self.poll();
        if snapshot.is_none() {
            self.totals = None;
            self.proxies = None;
        }
        if let (Some(snapshot), Some((name, delay))) = (&mut snapshot, tested) {
            if snapshot.nodes.current == name {
                snapshot.nodes.delay = delay;
                snapshot.nodes.timed_out = delay.is_none();
            }
        }
        (self, snapshot)
    }

    fn detect(&mut self) -> Option<Endpoint> {
        let directory = PathBuf::from(expand(&self.settings.config_dir));
        let config = ["config.yaml", "clash-verge.yaml"]
            .iter()
            .find_map(|file| fs::read_to_string(directory.join(file)).ok())
            .map(|text| controller_config(&text))
            .unwrap_or_default();
        self.secret = config.secret;
        if !config.host.is_empty() {
            let host = if config.host.starts_with(':') {
                format!("127.0.0.1{}", config.host)
            } else if let Some(port) = config.host.strip_prefix("0.0.0.0:") {
                format!("127.0.0.1:{port}")
            } else {
                config.host
            };
            let endpoint = Endpoint::Http(host);
            if self
                .send(&endpoint, "GET", "/version", None)
                .is_some_and(|(status, _)| status < 500)
            {
                return Some(endpoint);
            }
        }
        find_pipe(&config.pipe).map(Endpoint::Pipe)
    }

    fn request(&mut self, method: &str, path: &str, body: Option<Value>) -> Option<Value> {
        if self.endpoint.is_none() {
            self.endpoint = self.detect();
        }
        let result = self.send(self.endpoint.as_ref()?, method, path, body);
        match result {
            Some((status, payload)) if (200..300).contains(&status) => {
                if payload.is_empty() {
                    Some(Value::Null)
                } else {
                    serde_json::from_slice(&payload).ok()
                }
            }
            Some((status, _)) if status != 401 && status < 500 => None,
            _ => {
                self.endpoint = None;
                None
            }
        }
    }

    fn send(
        &self,
        endpoint: &Endpoint,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> Option<(u16, Vec<u8>)> {
        let payload = body.map(|value| value.to_string());
        match endpoint {
            Endpoint::Http(host) => {
                let mut builder = Request::builder()
                    .method(method)
                    .uri(format!("http://{host}{path}"));
                if !self.secret.is_empty() {
                    builder = builder.header("Authorization", format!("Bearer {}", self.secret));
                }
                if payload.is_some() {
                    builder = builder.header("Content-Type", "application/json");
                }
                let request = builder
                    .body(payload.as_deref().unwrap_or_default().as_bytes())
                    .ok()?;
                let mut response = self.http.run(request).ok()?;
                let status = response.status().as_u16();
                let payload = response
                    .body_mut()
                    .with_config()
                    .limit(MAX_RESPONSE as u64)
                    .read_to_vec()
                    .ok()?;
                Some((status, payload))
            }
            Endpoint::Pipe(pipe) => {
                pipe_request(pipe, method, path, &self.secret, payload.as_deref())
            }
        }
    }

    fn poll(&mut self) -> Option<Snapshot> {
        let config = self.request("GET", "/configs", None)?;
        let mode = config["mode"]
            .as_str()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let tun = config["tun"]["enable"].as_bool().unwrap_or(false);
        let connections = self.request("GET", "/connections", None)?;
        let upload = connections["uploadTotal"].as_u64().unwrap_or_default();
        let download = connections["downloadTotal"].as_u64().unwrap_or_default();
        let now = Instant::now();
        let (mut up, mut down) = (0., 0.);
        if let Some((time, old_up, old_down)) = self.totals.replace((now, upload, download)) {
            if upload >= old_up && download >= old_down {
                let seconds = (now - time).as_secs_f64().max(0.2);
                up = (upload - old_up) as f64 / seconds;
                down = (download - old_down) as f64 / seconds;
            }
        }
        let cached = self
            .proxies
            .as_ref()
            .is_some_and(|(time, key, _)| key == &mode && now - *time < Duration::from_secs(5));
        if !cached {
            if let Some(data) = self.request("GET", "/proxies", None) {
                self.proxies = Some((now, mode.clone(), read_nodes(&data["proxies"], &mode)));
            }
        }
        Some(Snapshot {
            mode,
            tun,
            up,
            down,
            sysproxy: read_sysproxy(),
            nodes: self
                .proxies
                .as_ref()
                .map(|(_, _, nodes)| nodes.clone())
                .unwrap_or_default(),
        })
    }
}

fn strings(values: &Value) -> Vec<&str> {
    values
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

fn read_nodes(proxies: &Value, mode: &str) -> Nodes {
    let global = &proxies["GLOBAL"];
    let group = if mode == "global" && !global.is_null() {
        Some("GLOBAL")
    } else {
        let mut order = strings(&global["all"]);
        if order.is_empty() {
            if let Some(proxies) = proxies.as_object() {
                order.extend(proxies.keys().map(String::as_str));
            }
        }
        order.into_iter().find(|&name| {
            ![
                "GLOBAL",
                "DIRECT",
                "REJECT",
                "REJECT-DROP",
                "PASS",
                "COMPATIBLE",
            ]
            .contains(&name)
                && proxies[name]["type"] == "Selector"
        })
    };
    let Some(group) = group else {
        return Nodes::default();
    };
    let proxy = &proxies[group];
    let current = proxy["now"].as_str().unwrap_or_default();
    let mut name = current;
    let mut delay = None;
    for _ in 0..=4 {
        let node = &proxies[name];
        delay = node["history"]
            .as_array()
            .and_then(|history| history.last())
            .and_then(|last| last["delay"].as_u64())
            .filter(|&delay| delay > 0);
        if delay.is_some() {
            break;
        }
        let Some(next) = node["now"].as_str() else {
            break;
        };
        name = next;
    }
    Nodes {
        group: group.into(),
        current: current.into(),
        choices: strings(&proxy["all"])
            .into_iter()
            .map(str::to_owned)
            .collect(),
        delay,
        timed_out: false,
    }
}

pub fn expand(path: &str) -> String {
    let mut expanded = String::new();
    let mut segments = path.split('%');
    expanded.push_str(segments.next().unwrap_or_default());
    while let Some(var) = segments.next() {
        if let Some(tail) = segments.next() {
            expanded.push_str(&std::env::var(var).unwrap_or_else(|_| format!("%{var}%")));
            expanded.push_str(tail);
        } else {
            expanded.push('%');
            expanded.push_str(var);
        }
    }
    if expanded == "~" || expanded.starts_with("~/") || expanded.starts_with("~\\") {
        if let Ok(profile) = std::env::var("USERPROFILE") {
            return format!("{profile}{}", &expanded[1..]);
        }
    }
    expanded
}

fn controller_config(yaml: &str) -> ControllerConfig {
    let mut config = ControllerConfig::default();
    for line in yaml.trim_start_matches('\u{feff}').lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let field = match key.trim_end() {
            "external-controller" => &mut config.host,
            "external-controller-pipe" => &mut config.pipe,
            "secret" => &mut config.secret,
            _ => continue,
        };
        let value = value.trim();
        *field = if value.starts_with('"') {
            serde_json::Deserializer::from_str(value)
                .into_iter::<String>()
                .next()
                .and_then(Result::ok)
                .unwrap_or_default()
        } else if let Some(literal) = value.strip_prefix('\'') {
            let mut chars = literal.chars().peekable();
            let mut result = String::new();
            while let Some(c) = chars.next() {
                if c == '\'' && chars.next_if_eq(&'\'').is_none() {
                    break;
                }
                result.push(c);
            }
            result
        } else {
            let plain = value.split(" #").next().unwrap_or_default().trim_end();
            if ["~", "null", "Null", "NULL"].contains(&plain) || plain.starts_with('#') {
                String::new()
            } else {
                plain.to_owned()
            }
        };
    }
    config
}

fn find_pipe(configured: &str) -> Option<PathBuf> {
    let preferred = configured.rsplit(['\\', '/']).next().unwrap_or_default();
    let mut fallback = None;
    for entry in fs::read_dir(PIPE_DIR).ok()?.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.eq_ignore_ascii_case(preferred) {
            return Some(entry.path());
        }
        if fallback.is_none() && name.to_ascii_lowercase().starts_with("verge-mihomo") {
            fallback = Some(entry.path());
        }
    }
    fallback
}

fn pipe_request(
    pipe: &Path,
    method: &str,
    path: &str,
    secret: &str,
    payload: Option<&str>,
) -> Option<(u16, Vec<u8>)> {
    let mut request = format!("{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nAccept: application/json\r\n");
    if !secret.is_empty() {
        if secret.contains(['\r', '\n']) {
            return None;
        }
        request.push_str(&format!("Authorization: Bearer {secret}\r\n"));
    }
    if let Some(payload) = payload {
        request.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            payload.len()
        ));
    }
    request.push_str("\r\n");
    request.push_str(payload.unwrap_or_default());
    let mut file =
        (0..6).find_map(
            |attempt| match OpenOptions::new().read(true).write(true).open(pipe) {
                Ok(file) => Some(file),
                Err(error) => {
                    if error.raw_os_error() == Some(231) {
                        thread::sleep(Duration::from_millis(50 * (attempt + 1)));
                    }
                    None
                }
            },
        )?;
    file.write_all(request.as_bytes()).ok()?;
    let mut response = Vec::new();
    let mut buffer = [0; 8192];
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        let mut available = 0;
        let peek = unsafe {
            PeekNamedPipe(
                HANDLE(file.as_raw_handle()),
                None,
                0,
                None,
                Some(&mut available),
                None,
            )
        };
        if peek.is_err() {
            return pipe_response(&response, true);
        }
        if available == 0 {
            thread::sleep(Duration::from_millis(10));
            continue;
        }
        let cap = (available as usize).min(buffer.len());
        let count = file.read(&mut buffer[..cap]).ok()?;
        if count == 0 {
            return pipe_response(&response, true);
        }
        if response.len() + count > MAX_RESPONSE {
            return None;
        }
        response.extend_from_slice(&buffer[..count]);
        if let Some(result) = pipe_response(&response, false) {
            return Some(result);
        }
    }
    None
}

fn pipe_response(response: &[u8], closed: bool) -> Option<(u16, Vec<u8>)> {
    let end = response
        .windows(4)
        .position(|window| window == b"\r\n\r\n")?;
    let body = &response[end + 4..];
    let mut lines = std::str::from_utf8(&response[..end]).ok()?.split("\r\n");
    let mut first = lines.next()?.split_ascii_whitespace();
    if !first.next()?.starts_with("HTTP/") {
        return None;
    }
    let status = first.next()?.parse::<u16>().ok()?;
    if matches!(status, 204 | 304) {
        return Some((status, Vec::new()));
    }
    let mut length = None;
    for (key, value) in lines.filter_map(|line| line.split_once(':')) {
        if key.eq_ignore_ascii_case("transfer-encoding")
            && value
                .split(',')
                .any(|encoding| encoding.trim().eq_ignore_ascii_case("chunked"))
        {
            return dechunk(body).map(|bytes| (status, bytes));
        }
        if key.eq_ignore_ascii_case("content-length") {
            length = value.trim().parse::<usize>().ok();
        }
    }
    match length {
        Some(length) => Some((status, body.get(..length)?.to_vec())),
        None if closed => Some((status, body.to_vec())),
        None => None,
    }
}

fn dechunk(mut wire: &[u8]) -> Option<Vec<u8>> {
    let mut result = Vec::new();
    loop {
        let line = wire.windows(2).position(|window| window == b"\r\n")?;
        let size = std::str::from_utf8(&wire[..line])
            .ok()?
            .split(';')
            .next()?
            .trim();
        let size = usize::from_str_radix(size, 16).ok()?;
        wire = &wire[line + 2..];
        if size == 0 {
            return Some(result);
        }
        result.extend_from_slice(wire.get(..size)?);
        wire = wire.get(size..)?.strip_prefix(b"\r\n")?;
    }
}

fn escape(text: &str) -> String {
    use std::fmt::Write;
    let mut encoded = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

fn read_sysproxy() -> bool {
    let mut value = 0u32;
    let mut size = std::mem::size_of_val(&value) as u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            INTERNET_SETTINGS,
            w!("ProxyEnable"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut size),
        )
        .is_ok()
            && value != 0
    }
}

fn write_sysproxy(enabled: bool, port: u16) {
    unsafe {
        if enabled {
            let server: Vec<_> = format!("127.0.0.1:{port}\0").encode_utf16().collect();
            if !RegSetKeyValueW(
                HKEY_CURRENT_USER,
                INTERNET_SETTINGS,
                w!("ProxyServer"),
                REG_SZ.0,
                Some(server.as_ptr().cast()),
                (server.len() * 2) as u32,
            )
            .is_ok()
            {
                return;
            }
        }
        let value = u32::from(enabled);
        if RegSetKeyValueW(
            HKEY_CURRENT_USER,
            INTERNET_SETTINGS,
            w!("ProxyEnable"),
            REG_DWORD.0,
            Some((&value as *const u32).cast()),
            std::mem::size_of_val(&value) as u32,
        )
        .is_ok()
        {
            notify_proxy_settings_changed();
        }
    }
}

unsafe fn notify_proxy_settings_changed() {
    type SetOption =
        unsafe extern "system" fn(*const std::ffi::c_void, u32, *mut std::ffi::c_void, u32) -> BOOL;
    const SETTINGS_CHANGED: u32 = 39;
    const REFRESH: u32 = 37;
    // Load WinINet only when needed so the resident process does not import it at startup.
    if let Ok(wininet) = LoadLibraryExW(w!("wininet.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) {
        if let Some(symbol) = GetProcAddress(wininet, s!("InternetSetOptionW")) {
            let set_option: SetOption = std::mem::transmute(symbol);
            let _ = set_option(std::ptr::null(), SETTINGS_CHANGED, std::ptr::null_mut(), 0);
            let _ = set_option(std::ptr::null(), REFRESH, std::ptr::null_mut(), 0);
        }
        let _ = FreeLibrary(wininet);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controller_scalars_keep_quoted_secrets_and_ignore_nested_values() {
        let config = controller_config(
            "\u{feff}external-controller: ':7890' # local\n\
             secret: 'two''s #literal'\n\
             external-controller-pipe: \"\\\\\\\\.\\\\pipe\\\\verge-mihomo\"\n\
             nested:\n  secret: wrong\n",
        );
        assert_eq!(config.host, ":7890");
        assert_eq!(config.secret, "two's #literal");
        assert_eq!(config.pipe, r"\\.\pipe\verge-mihomo");
    }

    #[test]
    fn pipe_waits_for_split_content_length_and_chunked_responses() {
        let counted = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}";
        let chunked = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{}\r\n0\r\n\r\n";
        assert!(pipe_response(&counted[..counted.len() - 1], false).is_none());
        assert!(pipe_response(&chunked[..chunked.len() - 7], false).is_none());
        for response in [counted.as_slice(), chunked.as_slice()] {
            assert_eq!(pipe_response(response, false), Some((200, b"{}".to_vec())));
        }
        assert_eq!(
            pipe_response(b"HTTP/1.1 204 No Content\r\n\r\n", false),
            Some((204, Vec::new()))
        );
    }
}
