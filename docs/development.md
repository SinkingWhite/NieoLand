# 开发与验证

## 从源码构建

需要 Windows x64、rustup、MSVC C++ Build Tools、Windows SDK，以及 LLVM／libclang。仓库通过 `rust-toolchain.toml` 将本地和 CI 的 Rust、rustfmt、Clippy 固定到已验证的 1.96.0，rustup 会按此配置安装工具链。升级工具链时应一起验证格式、Clippy、测试与发布构建。找不到 libclang 时，将 `LIBCLANG_PATH` 指向 LLVM 的 `bin` 目录。

```powershell
cargo build --release --locked
.\target\release\nieoland.exe
```

首次构建需要联网取得依赖和 sherpa-rs 静态库，缓存完整后可以加 `--offline`。源码构建的运行数据在 EXE 旁的 `data` 中；桌面截图验收另需 Python 和 Pillow。

本机交接、历史截图、构建日志和验收工作记录不随源码发布。提交前检查 `git diff --cached`，确保没有将 `verification/`、`data/`、`dist/` 或凭据文件加入版本控制。

## 目录职责

| 路径 | 内容 |
| --- | --- |
| `src/main.rs` | 常驻 OpenGL 入口、工作进程分派与窗口状态 |
| `src/resident.rs`、`src/native/` | 旧入口生命周期与 Win32 原生窗口工具 |
| `src/presentation/` | 当前界面的毛玻璃合成、透明通道探测及分层显示兼容 |
| `src/pages/` | 页面与交互；`wordbook/` 集中词库、Anki、备份和界面子模块 |
| `src/services/` | 系统、翻译、邮件、行情与平台额度服务 |
| `src/credentials.rs`、`src/settings.rs` | 当前用户 DPAPI 与设置存取 |
| `src/live/` | 实时字幕、识别流程与模型定义 |
| `assets/` | 内置字体、图标、地理数据及许可原文 |
| `scripts/` | 桌面验收、模拟工具与源码检查；不参与应用启动 |
| `scripts/smtc-fixture/` | 独立的 Windows 媒体会话测试程序 |
| `docs/` | 用户说明、开发指南、测试方法与第三方来源 |
| `target/`、`verification/`、`experiments/` | 本机生成物与已退役原型残留，Git 忽略 |

单元测试继续靠近模块，使用 `#[cfg(test)]`；测试专用辅助函数也应受此条件限制。有效回归测试予以保留。SMTC 测试程序有独立 Cargo.lock。

## 日常检查

```powershell
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
python scripts/check-repository.py --history
```

有完整缓存时可加 `--offline`。源码检查使用 Python 标准库，不扫描被忽略的运行数据；`--history` 额外检查所有本地 Git 引用可达的文本内容中的常见密钥格式。它不改写历史，不输出命中的秘密内容，同时验证当前 SVG 的来源 SHA-256。

```powershell
cargo install cargo-audit --locked
cargo audit
```

依赖审计需要最新 RustSec 数据库；告警需结合 `cargo tree -i <crate>`、平台和实际调用判断，不应仅为通过检查而忽略安全通告。`Cargo.lock` 应与依赖升级一起提交。

## 模拟与人工验收

无参数启动默认进入常驻 OpenGL；`--eframe-resident` 保持兼容。旧 Win32 收起不渲染入口只在 Debug 或 `dev-tools` 构建中通过 `--legacy-resident` 显式调用，不作为发布入口。

正式分发使用 `.\scripts\build-release.ps1`，该脚本保留 Windows 链接选项并清除二进制中的本机源码路径。额度、电池模拟、活动演示和 `--system-widgets-probe` 只对 Debug 或显式 `--features dev-tools` 构建开放。默认 Release 忽略遗留的模拟文件。

```powershell
cargo build --locked
python -m pip install Pillow
python scripts/capture-ui.py --output verification/new
.\scripts\simulate-power.ps1 -Demo
.\scripts\simulate-usage.ps1 -Demo
```

模拟脚本默认写本机数据目录；`-DataDirectory` 可指定隔离目录。额度模拟用 `-Scenario Native` 停止，电池模拟用 `-State Native` 停止。模拟有有效期，不改 Windows 电池设置或账户余额。

桌面截图脚本会实际移动鼠标、打开窗口，运行前请保存工作。`capture-ui.py` 和 `measure.ps1` 通过 `NIEOLAND_DATA_DIR` 为被测进程建立隔离数据目录；其他脚本先阅读参数和用途。

- [邮箱验收](mail-testing.md)：合成协议／缓存测试和真实账号人工步骤。
- [用量界面验收](usage-ui-testing.md)：场景和凭据边界。
- 6 项忽略测试包括 4 项模型／音频识别集成测试、1 项真实音频输出设备测试和 1 项公共 IMAP TLS 人工诊断，需准备外部条件；普通 `cargo test` 不代表这些检查已通过。真实音频设备测试可用 `cargo test controls_only_the_created_silent_test_session -- --ignored` 手动执行。

## 发布检查

1. 在干净检出中运行格式、Clippy、单元测试、源码和依赖审计。
2. 构建默认 Release，确认未添加 `dev-tools`，直接无参数启动，人工核对展开、收起、热键、媒体与关键页面。旧 `--eframe-resident` 参数仅用于兼容已有快捷方式。
3. 仅选取应用和所需许可说明，不复制完整 `target/`、本机数据、模型、凭据、截图或诊断日志。
4. 检查第三方模型许可与图标条款；项目 MIT 不覆盖这些素材的独立许可。
5. 审查待发布 diff，确认无个人信息；若秘密曾进入 Git 历史，先轮换，再另行规划历史清理。

CI 执行自动检查与默认 Release 构建。真实邮箱投递、第三方额度和完整桌面验收仍需人工执行。


## Windows 安装包

安装 Inno Setup 6.6.1 或更新版本后，在仓库根目录执行：

```powershell
.\scripts\build-installer.ps1
# 编译器未加入 PATH 时：
.\scripts\build-installer.ps1 -IsccPath 'C:\Program Files (x86)\Inno Setup 6\ISCC.exe'
```

脚本调用 `build-release.ps1` 构建并检查默认 Release，再从 Cargo.toml 读取版本，在 `dist/` 生成安装包。`-SkipBuild` 仅用于已经验证过的 Release。不要用带 `dev-tools` 的二进制打包。

安装默认使用当前用户的可写程序目录，不要求提权。应用所有内容默认保存在 EXE 旁的 `data`；源码运行则为 `target/debug/data` 或 `target/release/data`。QA 可用绝对路径环境变量 `NIEOLAND_DATA_DIR` 指定隔离目录，子进程继承该变量；仅修改 `LOCALAPPDATA` 不再改变应用的数据位置。

交互卸载会询问是否清除设置、缓存、词库和模型。静默卸载默认保留数据，显式 `/PURGEDATA=1` 才清除。卸载只关闭本安装路径的进程和删除指向该 EXE 的自启项；数据清理不跟随 junction／符号链接，不删除用户拖入置物架的原文件。

安装向导中文翻译来自 Inno Setup 上游，保留来源与许可于 `packaging/windows/`。应用 ICO 和 PNG 为项目维护者提供的 NieoLand 标识。
