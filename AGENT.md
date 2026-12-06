# NieoLand 项目协作约定

## 文档归属

- 所有开发环境说明、功能设计、实现计划、调试记录、测试流程与开发交接文档统一放在根目录 `Developdocs/`。
- `Developdocs/` 被 Git 忽略，仅在本机保存，不提交、不强制加入版本控制、不打包到发行产物。克隆仓库不会取得这些本机资料。
- `docs/` 保留公开用户功能说明与第三方来源记录。素材许可与致谢继续保留在既有位置。
- 本文件是可跟踪的项目约定。公开文件不要建立指向 `Developdocs/` 的 Markdown 链接，以免克隆后的文档出现失效链接。
- 用户要求先确定方案时，先更新设计与实施文档，明确待定项和验收条件；方案获得确认后才开始对应功能编码。
- 当前主题方案已获确认并实现；设计、实现与本机验收记录分别保存在 `Developdocs/theme-design.md`、`Developdocs/theme-implementation.md`、`Developdocs/theme-validation.md`。

## 项目入口

这是 Rust／egui 的 Windows 桌面应用。以当前源码、`Cargo.toml` 和 `rust-toolchain.toml` 为准，不另引一套 UI 运行时。

| 路径 | 职责 |
| --- | --- |
| `src/main.rs` | 常驻 OpenGL 入口、窗口与渲染调度 |
| `src/presentation/` | 毛玻璃合成、透明通道与兼容显示路径 |
| `src/pages/`、`src/pages/preferences/` | 页面与设置交互 |
| `src/theme.rs`、`src/theme/` | 主题调色板、覆盖解析、背景缓存与主题包 |
| `src/settings.rs`、`src/credentials.rs` | 设置、数据目录与 DPAPI 凭据 |
| `src/media_feed.rs`、`src/music_lyrics/` | 媒体会话与统一歌词服务 |
| `assets/` | 内置素材及第三方许可 |
| `scripts/` | 构建、仓库检查与开发辅助脚本 |

## 修改与验证

先检查工作区已有改动，保留与当前任务无关的修改。优先复用已有组件与依赖，不为每个平台或页面复制一套公共逻辑。既有配置与凭据迁移必须保留其他字段；无法解密的 DPAPI 密文不可直接清空。

按改动范围运行适当检查。仅文档调整通常运行仓库检查与 diff 检查；代码变更再运行相关测试及必要的完整检查：

```powershell
python scripts/check-repository.py
git diff --check
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

主题颜色统一从 `theme::Palette` 取得。普通操作使用 `Palette::action_button`，选项使用 `select_button`，手绘填充按钮使用 `button_fill`；标准 egui 控件由 `apply_widgets` 接入状态颜色。不要用正文色、卡片色或固定白色代替按钮背景。危险提示、品牌标识与无底色图标保留各自的语义。

用户修改主题后应用，应通过既有主题包格式保存独立快照并选中，保留内置及导入原件；只切换已有主题不复制。旧配置迁移必须保留配色和引用素材，并在保存失败时回滚外观。

正式构建使用 `.\scripts\build-release.ps1`，安装包使用 `.\scripts\build-installer.ps1`。默认发行构建不得启用 `dev-tools`。外部账号、模型或硬件依赖测试若未执行，应明确说明，不能将普通单元测试通过当作实机验收。

## 本机数据与运行实例

默认数据位于 EXE 旁的 `data/`。测试使用绝对路径环境变量 `NIEOLAND_DATA_DIR` 指向隔离目录，生成物放在已忽略目录，避免覆盖真实配置、词库与凭据。

不擅自结束用户正在运行的 NieoLand。遇到 EXE 占用时选择独立的验证输出路径。不要将运行数据、截图、日志、账号信息或私有素材加入 Git；打包应明确选择应用与必要许可，不能递归复制整个工作区。
