use serde_json::{json, Value};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::{
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

pub fn codex_limits() -> Result<super::usage::QuotaSnapshot, String> {
    query().map_err(str::to_owned)
}

fn query() -> Result<super::usage::QuotaSnapshot, &'static str> {
    let paths = std::env::var_os("PATH").unwrap_or_default();
    #[cfg(windows)]
    let exe_name = "codex.exe";
    #[cfg(not(windows))]
    let exe_name = "codex";
    let exe = std::env::split_paths(&paths)
        .map(|path| path.join(exe_name))
        .find(|path| path.is_file())
        .ok_or("找不到 Codex CLI，请安装并登录后刷新")?;
    let mut cmd = Command::new(exe);
    cmd.arg("app-server")
        .current_dir(crate::settings::data_dir());
    // CREATE_NO_WINDOW: keep the helper console hidden on Windows.
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "无法启动 Codex CLI")?;
    let result = (|| {
        let mut input = child.stdin.take().ok_or("无法连接 Codex CLI")?;
        let output = child.stdout.take().ok_or("无法连接 Codex CLI")?;
        let (send, recv) = mpsc::sync_channel(8);
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                if let Ok(message) = serde_json::from_str::<Value>(&line) {
                    if message["id"].as_i64().is_some_and(|id| matches!(id, 1 | 2))
                        && send.send(message).is_err()
                    {
                        break;
                    }
                }
            }
        });
        let mut send = |message: Value| {
            writeln!(input, "{message}")
                .and_then(|()| input.flush())
                .map_err(|_| "无法连接 Codex CLI")
        };
        send(
            json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"nieoland","version":"1"}}}),
        )?;
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let message = recv
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .map_err(|_| "Codex 查询超时或进程已退出")?;
            if !message["error"].is_null() {
                return Err("额度查询失败，请检查 Codex 登录状态和网络");
            }
            if message["id"] == 2 {
                return super::usage::parse_codex(&message["result"])
                    .map_err(|_| "账户未返回有效套餐额度；请检查 Codex 登录方式。");
            }
            send(json!({"method":"initialized"}))?;
            send(json!({"id":2,"method":"account/rateLimits/read","params":{}}))?;
        }
    })();
    let _ = child.kill();
    let _ = child.wait();
    result
}
