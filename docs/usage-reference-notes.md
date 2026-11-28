# 用量页实现参考（2026-11-28）

本轮范围为 DeepSeek + Codex。参考的是数据含义、刷新方式和信息层级，保留 NieoLand 的 egui／毛玻璃风格，没有引入外部运行时或直接移植整套项目。

| 来源 | 已核对内容 | 本项目采用 |
| --- | --- | --- |
| [Daozai quota.rs](https://github.com/Renly1994/xiaotang-daozai/blob/main/src/quota.rs)、[quota_ui.rs](https://github.com/Renly1994/xiaotang-daozai/blob/main/src/quota_ui.rs) | 独立账户快照、窗口剩余比例、余额分项、busy/stale/成功时间分开 | DeepSeek 充值／赠金、Codex 窗口、分服务刷新和上次成功数据 |
| [CodexBar Codex provider](https://github.com/steipete/CodexBar/blob/main/docs/codex.md) | CLI RPC 可读取套餐额度，本地 token/cost 与服务端额度分开 | 继续使用本机 codex app-server 的 account/rateLimits/read；本机 Token 单独折叠显示 |
| [Win-CodexBar README](https://github.com/nesszer/Win-CodexBar/blob/main/README.md) | 每个服务独立卡片、每个窗口的进度／重置时间、单独配置刷新 | 独立余额／额度卡片、剩余进度、倒计时、手动／定时刷新 |
| [DeepSeek 官方余额接口](https://api-docs.deepseek.com/zh-cn/api/get-user-balance/) | is_available、balance_infos、币种和 total/granted/topped_up 字符串金额 | 保留原始金额精度，多币种分别显示；缺失数据或错误不显示成零余额 |

Daozai 另有本地既有源码参考（0615f197），本轮也读取 main 的 quota.rs／quota_ui.rs。以上在线参考于本轮读取，不把移动的 main 链接当作固定版本。GitHub API 限流时改用 jsDelivr／GitHub raw 的公开源码或文档，临时参考文件保留在工作区之外。Daozai 已有 MIT 致谢与 assets/daozai.LICENSE 保留。

## 数据与刷新边界

- DeepSeek 复用翻译设置的官方 API 地址与 API Key。支持官方根地址或 /v1 配置，实际查询官方 /user/balance；其他兼容接口会显示配置提示，不把它们当成 DeepSeek 余额。
- Codex 通过 PATH 中的 codex.exe 启动隐藏的 app-server，初始化后读取 account/rateLimits/read，20 秒超时，完成后清理本次辅助进程。没有新增浏览器 Cookie、直接读取 auth.json 或改写登录信息的流程。
- Codex 支持 rateLimits 与 rateLimitsByLimitId、primary／secondary、individualLimit 和可选 credits。只显示返回的真实窗口；例如 30 天窗口不会被硬编码为 7 天。重置时间已到只提示等待刷新确认，不擅自恢复到 100%。
- 余额、额度、本机统计分别执行任务；失败保留本次运行中上次成功值和原时间。采集时间在后台完成时写入，切页后迟到轮询不会把旧结果标为刚采集。切换翻译密钥／地址会丢弃旧余额和旧接收器。
- 设置 → 用量：自动刷新默认 300 秒，可设 60～1800 秒或关闭；仅用量页打开时调度刷新。卡片可单独刷新／重试，另有刷新全部。本机 Token 记录可隐藏，默认折叠。
- NieoLand 累计 Token 包含所有翻译服务；Codex 本机记录仅为最近会话累计。二者均不用于推算账户剩余额度、费用或账单，没有伪造每日消费图表。
- 缓存仅存在于当前应用运行中，不增加持久化额度历史或多账户切换。

## 验证

- cargo test --offline --locked：143 通过，4 个音频模型专项 ignored。
- 覆盖余额多币种／精度／缺字段／不可用账户、HTTP 成功与认证／限流／服务错误、错误不泄露服务端原文或密钥、Codex 多桶／缺窗口／可选点数／个人额度、日期倒计时与数字分组、独立刷新／失败保留采集时间／恢复成功清错、凭据变化隔离旧结果、旧配置默认值，以及深浅主题 640×420 无界面滚动布局。
- 只读真实 Codex RPC 确认本机 Plus 登录返回 300／10080 分钟两窗口及 resetsAt。该探测不发送推理请求、不读取或打印登录凭据。
- DeepSeek HTTP 验证使用本地模拟；实际余额和服务可达性由用户验收。没有桌面鼠标操作或截图自审。

## 2026-11-28：增加 Claude Code、Gemini CLI / Code Assist、Cursor

用户明确选择这三项，并确认 Gemini 使用 CLI / Code Assist 额度。本轮继续参考 [CodexBar Claude](https://github.com/steipete/CodexBar/blob/main/docs/claude.md)、[Gemini](https://github.com/steipete/CodexBar/blob/main/docs/gemini.md)、[Cursor](https://github.com/steipete/CodexBar/blob/main/docs/cursor.md) 的数据源文档，以及 [Win-CodexBar Cursor app_auth](https://github.com/nesszer/Win-CodexBar/blob/main/rust/src/providers/cursor/app_auth.rs)／[api](https://github.com/nesszer/Win-CodexBar/blob/main/rust/src/providers/cursor/api.rs) 的字段、Cookie 形式和 Windows 加密布局。

- Claude Code：读取 `CLAUDE_CONFIG_DIR/.credentials.json` 或 `~/.claude/.credentials.json` 中的 Claude OAuth，GET `/api/oauth/usage`，显示实际返回的会话、周及 Sonnet／Opus 周窗口。周额度不填充缺失的会话窗口。
- Gemini CLI：读取 `~/.gemini/oauth_creds.json`，调用 `loadCodeAssist` 查询项目／套餐，再调用 `retrieveUserQuota`。按模型保留最受限的有效 bucket；与 Gemini 网页版／API Key 额度不混用。不符合服务资格时按响应提示，缺字段不假装满额。
- Cursor：只读打开 `%APPDATA%/Cursor/User/globalStorage/state.vscdb` 的 `cursorAuth/accessToken`，支持文本／UTF-16LE BLOB。明文 JWT 校验账号标记与到期；`cursor-safe-storage:v1:` 使用当前 Windows 用户 DPAPI 解开 Local State 的主密钥，再由 Windows CNG 验证并解开 Chromium v10 AES-256-GCM。只查询 `/api/usage-summary`，显示套餐、Auto/API 分项、实际存在的个人／团队上限，以及官方返回的按量消费（美分转 USD）。旧式请求计数套餐或不支持的加密布局无有效字段时会报不可用，不编造额度。
- 设置 → 用量提供三个独立显示开关，默认开启。关闭后隐藏卡片、停止后续调度并丢弃迟到结果。所有服务复用窗口展示和独立读取状态，失败保留同一凭据的上次结果；下次读取发现凭据标记变化时清除旧值。凭据标记仅为内存散列，不记录／显示原始令牌。
- 过期 OAuth／JWT 要在原工具更新登录后刷新，本版本不代为刷新或写入原工具的凭据；没有新增浏览器 Cookie 导入或应用内登录流程。Windows 仅增加已有 windows 依赖的 Cryptography 功能开关，没有增加依赖包。
- 本机标准位置未检测到三项登录，因此没有真实账号联调。测试使用隔离 SQLite、合成 JWT、本机 HTTP 和 NIST AES-256-GCM 向量／DPAPI 合成数据；全量 152 通过、4 个模型专项 ignored。真实套餐权限、网络与平台字段变化仍需登录后验收。

## 2026-11-28：对照 Daozai 后的下一批

用户核对 Daozai 后明确选择 Kimi Code、GLM Coding Plan、MiniMax Coding Plan。依据本轮读取的 Daozai `quota.rs` 和 [plan_quota.rs](https://github.com/Renly1994/xiaotang-daozai/blob/main/src/plan_quota.rs)，补齐这三项；其余 Kiro、Antigravity、WorkBuddy、豆包、Grok Bot、OpenCode Go、网页版 Gemini 和中转站等尚未接入，不把本批完成等同于所有 Daozai 平台都已支持。

- Kimi Code：读取 `.kimi/credentials/kimi-code.json`（支持 KIMI_CODE_HOME）或标准 `.kimi-code` 后备位置，也支持 KIMI_CODE_API_KEY。固定查询 `https://api.kimi.com/coding/v1/usages`，解析 used_ratio 新窗口与旧的 limit/remaining/used 协议；不修改原工具登录。
- GLM Coding Plan：中国区 open.bigmodel.cn、国际区 api.z.ai；Authorization 使用套餐 Key 原值。解析 TOKENS_LIMIT／CREDIT_LIMIT 的已用百分比；TIME_LIMIT 工具额度仅作为补充信息。缺少编程额度不显示成可用编程套餐，业务错误按安全的本地说明呈现。
- MiniMax Coding Plan：中国区 api.minimax.cn、国际区 api.minimax.io；使用 Bearer 套餐 Key。优先 general 共享池，再识别旧 MiniMax-M*。旧 usage_count 表示剩余量而不是已用量；未知／无限状态和零总量不当作有限额度。周倍率超过 100% 时保留实际文字说明，进度条限制为 100%。
- 两项套餐分别选择地区，固定地区端点，不跟随重定向、不跨区重试。设置可输入掩码密钥并由 Windows DPAPI 加密保存，普通设置文件仅保存开关／地区；保存目录 `usage-credentials/`。可以独立移除各地区密钥，也可使用 GLM_CODING_API_KEY／MINIMAX_API_KEY 环境变量。地区变化清除原地区缓存。
- 完成覆盖全部已接 8 平台的 UI 场景脚本，使用同一卡片渲染；说明见 [usage-ui-testing.md](usage-ui-testing.md)。模拟不需要真实登录，有效期间不发起新真实额度查询，不写入用户配置或真实统计。
- 本轮发现并修复超长模型名撑宽卡片的问题：为数值留出固定空间，名称截断并提供悬停完整内容。场景测试覆盖实际渲染边界。
