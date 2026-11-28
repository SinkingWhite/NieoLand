# 官方平台图标来源

这些图标仅用于标识 NieoLand 展示的第三方平台，商标与素材权利归各自权利人；本项目 MIT 许可证不改变其权利归属。

当前使用官方 SVG，获取日期 2026-11-28。具体下载地址、SHA-256 与处理记录见 vector-sources.json。

| 平台 | 官方来源与处理 |
| --- | --- |
| DeepSeek | api-docs.deepseek.com/img/logo-mark-light.svg 与 logo-mark-dark.svg，原始 SVG |
| Codex | openai.com/favicon.svg，官方 OpenAI 标识；明暗版本仅解析官方 CSS 定义的颜色，几何不变 |
| Claude | claude.com/icon.svg，原始 SVG |
| Gemini | Gemini 官网引用的 Google gstatic gemini_sparkle_aurora SVG，原样保留；轮廓与裁切为矢量，内部渐变包含官方嵌入 JPEG |
| Cursor | cursor.com/marketing-static/favicon-light.svg 与 favicon.svg，原始 SVG |
| Kimi | kimi.com/resources/kimi-brand 官方品牌包，Logomark/SVG 下的 Light／Dark 版本 |
| GLM / 智谱 | cdn.bigmodel.cn/static/logo/dark.svg，仅调整 viewport 提取图形标识，路径和渐变不变 |
| MiniMax | 官方文档 mintcdn.com/minimax-cac98058 的 logo/light.svg，仅调整 viewport 提取图形标识，路径不变 |

所有资源通过 include_bytes! 编译内置，构建和运行均不依赖第三方客户端、安装包或联网取图。使用 resvg 按实际物理像素尺寸渲染、保持比例并居中，按品牌／主题／尺寸缓存，绘制位置对齐物理像素。渲染器许可见 ../svg-rendering.LICENSE。

已退役的 PNG 及其来源记录不随源码发布，当前渲染仅使用此目录的 SVG。
