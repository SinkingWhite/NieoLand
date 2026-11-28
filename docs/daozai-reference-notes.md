# Daozai 来源与本地模块

NieoLand 的部分 Windows 合成、透明显示、歌词和媒体处理改编自 [Daozai](https://github.com/Renly1994/xiaotang-daozai)，主要对照提交为 `0615f19786d3d5b6b4c2c74be987fbe855e9fe03`。保留原作者 小唐的Token 及贡献者署名，适用 [MIT 许可](../assets/daozai.LICENSE)。

本地源码按职责组织，第三方来源通过源码注释、许可文件和开源致谢记录；不再使用来源项目名作为实现模块的目录名。

| 本地模块 | 职责 |
| --- | --- |
| `src/presentation/mod.rs` | 协调毛玻璃底板、透明通道探测与显示兼容路径 |
| `src/presentation/composition.rs` | Windows.UI.Composition 毛玻璃合成及轮廓裁剪 |
| `src/presentation/layered.rs` | 缺少原生 alpha 时的逐像素分层显示、掩码与读回调度 |
| `src/music_lyrics.rs` | 在线歌词查询、候选匹配、时间轴与缓存 |
| `src/media_artwork.rs` | 媒体封面读取、解码与匹配回退 |
| `src/netease_playback.rs` | 网易云播放状态适配，具体改编范围见源文件声明 |

`presentation` 被当前常驻 OpenGL 入口实际调用，并非未使用的第三方仓库副本。原生交换链提供透明通道时保留直接渲染；需要兼容时才使用分层显示。它与 `src/native/layered.rs` 职责不同，后者是旧 Win32 入口的 GDI 绘制工具。

用量实现的参考与数据边界单独记录在 [用量来源说明](usage-reference-notes.md)。具体改编范围以各源文件的署名与许可声明为准。
