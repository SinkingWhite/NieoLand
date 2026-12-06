use crate::{native, settings, theme::Palette};
use egui::{RichText, Ui};

struct Project {
    name: &'static str,
    license: &'static str,
    purpose: &'static str,
    url: Option<&'static str>,
    notice: Option<&'static str>,
}

struct Group {
    title: &'static str,
    projects: &'static [Project],
}

const GROUPS: &[Group] = &[
    Group {
        title: "应用与实现参考",
        projects: &[
            Project {
                name: "NieoLand / Wisland", license: "MIT",
                purpose: "本应用基于 AsamiAkito 与贡献者的 Wisland 开发。",
                url: Some("https://github.com/AsamiAkito/wisland"),
                notice: Some(include_str!("../../../LICENSE")),
            },
            Project {
                name: "Daozai", license: "MIT",
                purpose: "部分胶囊形状、毛玻璃、歌词与封面实现参考。",
                url: Some("https://github.com/Renly1994/xiaotang-daozai"),
                notice: Some(include_str!("../../../assets/daozai.LICENSE")),
            },
            Project {
                name: "Lyrix", license: "Apache-2.0",
                purpose: "统一匹配多平台歌曲、获取歌词并解析逐字时间。",
                url: Some("https://github.com/cXp1r/Lyrix"),
                notice: Some(include_str!("../../../assets/lyrix.LICENSE")),
            },
        ],
    },
    Group {
        title: "界面与字体",
        projects: &[
            Project {
                name: "egui / eframe", license: "MIT / Apache-2.0",
                purpose: "桌面界面、交互与 OpenGL 渲染。",
                url: Some("https://github.com/emilk/egui"), notice: None,
            },
            Project {
                name: "Noto Sans CJK SC", license: "SIL OFL 1.1",
                purpose: "Adobe 与贡献者提供的中日韩字体。",
                url: Some("https://github.com/notofonts/noto-cjk"),
                notice: Some(include_str!("../../../assets/OFL.txt")),
            },
        ],
    },
    Group {
        title: "实时字幕与语音识别",
        projects: &[
            Project {
                name: "Sherpa ONNX", license: "Apache-2.0",
                purpose: "本地语音识别推理引擎。",
                url: Some("https://github.com/k2-fsa/sherpa-onnx"),
                notice: Some(include_str!("../../../assets/sherpa-onnx.LICENSE")),
            },
            Project {
                name: "Whisper", license: "MIT",
                purpose: "OpenAI 提供的语音识别模型与实现。",
                url: Some("https://github.com/openai/whisper"),
                notice: Some(include_str!("../../../assets/whisper.LICENSE")),
            },
            Project {
                name: "SenseVoice", license: "代码 MIT；模型另附许可",
                purpose: "FunAudioLLM / FunASR 的多语言语音识别。代码与模型权重适用不同许可，详见下方原文。",
                url: Some("https://github.com/FunAudioLLM/SenseVoice"),
                notice: Some(concat!("SenseVoice code\n\n", include_str!("../../../assets/sensevoice-code.LICENSE"), "\n\nFunASR model license\n\n", include_str!("../../../assets/sensevoice-model.LICENSE"))),
            },
            Project {
                name: "WhisperLive", license: "MIT",
                purpose: "Collabora / Vineet Suryan 的实时字幕流程参考。",
                url: Some("https://github.com/collabora/WhisperLive"),
                notice: Some(include_str!("../../../assets/whisperlive.LICENSE")),
            },
            Project {
                name: "Whisper-Streaming", license: "MIT",
                purpose: "UFAL 的稳定前缀方案调研参考。",
                url: Some("https://github.com/ufal/whisper_streaming"),
                notice: Some(include_str!("../../../assets/whisper-streaming.LICENSE")),
            },
        ],
    },
    Group {
        title: "邮箱收发与邮件解析",
        projects: &[
            Project {
                name: "rust-imap", license: "MIT / Apache-2.0",
                purpose: "IMAP 登录、文件夹、邮件收取与状态更新，内附所选 MIT 许可。",
                url: Some("https://github.com/jonhoo/rust-imap"),
                notice: Some(include_str!("../../../assets/mail-imap.LICENSE")),
            },
            Project {
                name: "imap-proto", license: "MIT / Apache-2.0",
                purpose: "解析 IMAP 服务器响应，包含 ID 客户端标识扩展；内附所选 MIT 许可。",
                url: Some("https://github.com/djc/tokio-imap"),
                notice: Some(include_str!("../../../assets/mail-imap-proto.LICENSE")),
            },
            Project {
                name: "mail-parser", license: "MIT / Apache-2.0",
                purpose: "Stalwart 的 MIME 邮件解析，处理中文编码、HTML 转文本和附件；内附所选 MIT 许可。",
                url: Some("https://github.com/stalwartlabs/mail-parser"),
                notice: Some(include_str!("../../../assets/mail-parser.LICENSE")),
            },
            Project {
                name: "Lettre", license: "MIT",
                purpose: "构建邮件并通过 SMTP TLS／STARTTLS 发送。",
                url: Some("https://github.com/lettre/lettre"),
                notice: Some(include_str!("../../../assets/mail-lettre.LICENSE")),
            },
            Project {
                name: "native-tls", license: "MIT / Apache-2.0",
                purpose: "邮件连接的系统 TLS 与证书校验，Windows 使用 Schannel；内附所选 MIT 许可。",
                url: Some("https://github.com/sfackler/rust-native-tls"),
                notice: Some(include_str!("../../../assets/mail-native-tls.LICENSE")),
            },
        ],
    },
    Group {
        title: "天气与地理数据",
        projects: &[
            Project {
                name: "AreaCity", license: "MIT",
                purpose: "省、市、区名称及中心坐标数据。",
                url: Some("https://github.com/xiangyuecn/AreaCity-JsSpider-StatsGov"),
                notice: Some(include_str!("../../../assets/area-city.LICENSE")),
            },
        ],
    },
    Group {
        title: "平台图标与矢量渲染",
        projects: &[
            Project {
                name: "resvg / usvg", license: "MIT / Apache-2.0",
                purpose: "解析 SVG 并按屏幕 DPI 渲染平台图标。内附所选 MIT 许可原文。",
                url: Some("https://github.com/linebender/resvg"),
                notice: Some(include_str!("../../../assets/svg-rendering.LICENSE")),
            },
            Project {
                name: "tiny-skia / tiny-skia-path", license: "BSD-3-Clause",
                purpose: "SVG 路径与抗锯齿栅格化。许可原文与 resvg 一并收录。",
                url: Some("https://github.com/linebender/tiny-skia"),
                notice: Some(include_str!("../../../assets/svg-rendering.LICENSE")),
            },
            Project {
                name: "官方平台图标", license: "各品牌权利人保留权利",
                purpose: "DeepSeek、OpenAI（Codex）、Claude、Gemini、Cursor、Kimi、智谱与 MiniMax 的官方标识，用于识别对应平台。品牌素材不适用本应用的 MIT 许可。",
                url: None,
                notice: Some(include_str!("../../../assets/provider-icons/NOTICE.md")),
            },
        ],
    },
];

pub(super) fn show(ui: &mut Ui, p: Palette, bundle: &mut Option<String>) {
    ui.label(
        RichText::new(format!("NieoLand {} · 开源致谢", env!("CARGO_PKG_VERSION")))
            .size(13.0)
            .color(p.text),
    );
    ui.label(
        RichText::new("按功能查看所用项目，展开项目可阅读用途、来源与许可。")
            .size(12.0)
            .color(p.secondary),
    );
    ui.add_space(10.0);
    for group in GROUPS {
        super::card(ui, p, group.title, |ui| {
            ui.label(RichText::new(group.title).size(14.0).strong().color(p.text));
            ui.add_space(6.0);
            for (index, project) in group.projects.iter().enumerate() {
                if index > 0 {
                    ui.add_space(4.0);
                }
                egui::CollapsingHeader::new(RichText::new(project.name).size(13.0).color(p.text))
                    .id_salt(project.name)
                    .show(ui, |ui| {
                        ui.label(RichText::new(project.purpose).size(12.0).color(p.secondary));
                        if let Some(url) = project.url {
                            ui.hyperlink_to("项目主页", url);
                        }
                        if let Some(notice) = project.notice {
                            egui::CollapsingHeader::new("许可与来源原文")
                                .id_salt((project.name, "notice"))
                                .show(ui, |ui| {
                                    notice_text(ui, p, notice);
                                });
                        }
                    });
                ui.label(RichText::new(project.license).size(11.0).color(p.secondary));
            }
        });
    }
    super::card(ui, p, "完整许可文件", |ui| {
        ui.label(
            RichText::new("完整许可文件")
                .size(14.0)
                .strong()
                .color(p.text),
        );
        ui.add_space(6.0);
        ui.label(
            RichText::new("保留本应用内附的许可原文与品牌素材说明。")
                .size(12.0)
                .color(p.secondary),
        );
        if ui.button("打开完整许可文件").clicked() {
            let path = settings::data_dir().join("LICENSES.txt");
            let text = bundle.get_or_insert_with(crate::licenses_text);
            if std::fs::write(&path, text.as_bytes()).is_ok() {
                native::open(path);
            }
        }
        ui.collapsing("在此阅读完整许可", |ui| {
            notice_text(ui, p, bundle.get_or_insert_with(crate::licenses_text));
        });
    });
}

fn notice_text(ui: &mut Ui, p: Palette, text: &str) {
    // Glyph bounds may extend slightly past the wrap width with Segoe UI.
    let width = ui.available_width();
    let job = egui::text::LayoutJob::simple(
        text.to_owned(),
        egui::FontId::proportional(11.0),
        p.secondary,
        (width - 2.0).max(0.0),
    );
    let galley = ui.fonts(|fonts| fonts.layout_job(job));
    ui.add(egui::Label::new(galley));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn install_test_fonts(ctx: &egui::Context, server_fonts: bool) {
        if !server_fonts {
            crate::theme::install_fonts(ctx);
            return;
        }
        let mut fonts = egui::FontDefinitions::default();
        let segoe =
            std::path::PathBuf::from(std::env::var_os("WINDIR").unwrap()).join("Fonts/segoeui.ttf");
        fonts.font_data.insert(
            "segoe".into(),
            egui::FontData::from_owned(std::fs::read(segoe).unwrap()).into(),
        );
        fonts.font_data.insert(
            "cjk".into(),
            egui::FontData::from_static(include_bytes!(
                "../../../assets/NotoSansCJKsc-Regular.otf"
            ))
            .into(),
        );
        let proportional = fonts
            .families
            .get_mut(&egui::FontFamily::Proportional)
            .unwrap();
        proportional.insert(0, "segoe".into());
        proportional.push("cjk".into());
        ctx.set_fonts(fonts);
    }

    #[test]
    fn grouped_licenses_fit_narrow_content_with_notices_open_or_closed() {
        for server_fonts in [false, true] {
            for theme in ["dark", "light"] {
                for width in [300.0, 420.0] {
                    for expanded in [false, true] {
                        let ctx = egui::Context::default();
                        install_test_fonts(&ctx, server_fonts);
                        ctx.style_mut(|style| style.animation_time = 0.0);
                        ctx.memory_mut(|memory| memory.set_everything_is_visible(expanded));
                        let mut bundle = None;
                        for _ in 0..2 {
                            let _ = ctx.run(
                                egui::RawInput {
                                    screen_rect: Some(egui::Rect::from_min_size(
                                        egui::Pos2::ZERO,
                                        egui::vec2(width, 420.0),
                                    )),
                                    ..Default::default()
                                },
                                |ctx| {
                                    egui::CentralPanel::default().show(ctx, |ui| {
                                        let right = ui.max_rect().right();
                                        egui::ScrollArea::vertical()
                                            .auto_shrink([false, false])
                                            .show(ui, |ui| {
                                                show(ui, Palette::new(theme), &mut bundle);
                                                assert!(
                                                    ui.min_rect().right() <= right + 0.5,
                                                    "{theme} {width} expanded={expanded}: {:?}",
                                                    ui.min_rect()
                                                );
                                            });
                                    });
                                },
                            );
                        }
                        assert_eq!(
                            bundle.is_some(),
                            expanded,
                            "full bundle is only loaded when opened"
                        );
                    }
                }
            }
        }
    }
}
