use super::Action;
use crate::{
    geometry::Edge,
    native,
    page_registry::PAGES,
    settings::{self, Settings},
    theme::Palette,
};
use egui::{self, pos2, vec2, Align2, Color32, FontId, RichText, Sense, Ui};

mod licenses;
mod nav;
mod support;
mod themes;
use nav::Section;

pub struct PreferencesChange {
    pub weather: bool,
    pub stocks: bool,
    pub clash: bool,
    pub hotkeys: bool,
}

#[derive(Default)]
pub(super) struct Preferences {
    dirty: bool,
    section: Section,
    expanded_pages: std::collections::HashSet<Section>,
    license_bundle: Option<String>,
    logo: Option<egui::TextureHandle>,
    support_code: Option<egui::TextureHandle>,
    applied: Option<serde_json::Value>,
    position_draft: Option<f32>,
    hotkeys: Option<settings::Hotkeys>,
    pub(super) status: String,
    plan_keys: [String; 2],
    usage_key_status: String,
    theme_editor: themes::Editor,
    pending_section: Option<Section>,
}

impl Preferences {
    pub(super) fn theme_window(&mut self, ctx: &egui::Context, settings: &mut Settings) -> bool {
        self.theme_editor.window(ctx, settings)
    }

    pub(super) fn theme_live(&self) -> bool {
        self.theme_editor.live()
    }

    pub(super) fn stop_theme_preview(&mut self) {
        self.theme_editor.stop_preview();
    }

    pub(super) fn theme_preview(&self) -> Option<crate::theme::resolve::Resolved> {
        self.theme_editor.live_theme()
    }

    pub(super) fn theme_assets(
        &self,
    ) -> Option<(&std::collections::BTreeMap<String, Vec<u8>>, u64)> {
        self.theme_editor.live_assets()
    }

    pub(super) fn theme_pending(&self, settings: &Settings) -> bool {
        self.theme_editor.dirty(settings)
    }

    pub(super) fn confirm_theme_leave(
        &mut self,
        ctx: &egui::Context,
        settings: &mut Settings,
    ) -> Option<bool> {
        if !self.theme_editor.dirty(settings) {
            return Some(true);
        }
        let mut result = None;
        egui::Modal::new(egui::Id::new("theme-leave-settings")).show(ctx, |ui| {
            ui.heading("主题修改或文件操作尚未完成");
            ui.label("应用主题后离开，或放弃本次修改。");
            if !self.theme_editor.status.is_empty() {
                ui.label(&self.theme_editor.status);
            }
            ui.horizontal_wrapped(|ui| {
                if ui.button("应用并离开").clicked() && self.theme_editor.apply(settings) {
                    result = Some(true);
                }
                if ui.button("放弃并离开").clicked() {
                    self.theme_editor.discard();
                    result = Some(true);
                }
                if ui.button("继续编辑").clicked() {
                    result = Some(false);
                }
            });
        });
        result
    }

    pub(super) fn open_translation(&mut self) {
        self.section = Section::Translate;
        self.expanded_pages.insert(Section::Translate);
    }

    pub(super) fn show(&mut self, ui: &mut Ui, p: Palette, s: &mut Settings) -> Option<Action> {
        let mut commit = false;
        let mut apply_theme = false;
        let mut action = None;
        let before = serde_json::to_value(&*s).ok();
        if self.applied.is_none() {
            self.applied = before.clone();
        }
        style(ui, p);
        super::menu::style(ui, p);
        let bounds = ui.available_rect_before_wrap();
        let sidebar = egui::Rect::from_min_size(bounds.min, vec2(164.0, bounds.height()));
        let content = egui::Rect::from_min_max(sidebar.right_top() + vec2(14.0, 0.0), bounds.max);
        ui.painter().rect_filled(sidebar, 16.0, p.sidebar);
        let previous_section = self.section;
        let navigated = self.sidebar(ui, sidebar, p);
        if navigated
            && previous_section == Section::Themes
            && self.theme_editor.dirty(s)
            && !self.theme_editor.live()
        {
            self.pending_section = Some(self.section);
            self.section = previous_section;
        } else {
            commit |= navigated;
        }
        ui.scope_builder(egui::UiBuilder::new().max_rect(content), |ui| {
            ui.set_clip_rect(ui.clip_rect().intersect(content));
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    if self.section == Section::Licenses && ui.small_button("‹ 关于 NieoLand").clicked() {
                        self.section = Section::App;
                    }
                    ui.label(
                        RichText::new(self.section.title())
                            .size(16.0)
                            .color(p.text),
                    );
                    ui.label(
                        RichText::new(if self.dirty || self.theme_editor.dirty(s) {
                            "编辑完成后应用更改"
                        } else {
                            self.section.description()
                        })
                        .size(11.0)
                        .color(p.secondary),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let show_apply = match self.section {
                        Section::App | Section::Licenses | Section::Startup => false,
                        Section::Themes => !self.theme_editor.live(),
                        _ => true,
                    };
                    if show_apply {
                        let clicked = ui.add(egui::Button::new(RichText::new("应用更改").size(12.0))
                            .min_size(vec2(76.0, 30.0))).clicked();
                        if self.section == Section::Themes { apply_theme = clicked; } else { commit |= clicked; }
                    }
                });
            });
            ui.add_space(10.0);
            egui::ScrollArea::vertical()
                .id_salt(("preferences-scroll", self.section))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if self.section == Section::Themes {
                        commit |= self.theme_editor.show(ui, p, s, apply_theme);
                    }
                    if let Some(page) = self.section.page_key().filter(|key| *key != "home") {
                        card(ui, p, "页面显示", |ui| {
                            let mut visible = !s.island.hidden_pages.iter().any(|key| key == page);
                            if toggle(ui, p, "在导航中显示", "控制顶部导航入口的显示", &mut visible) {
                                s.island.hidden_pages.retain(|key| key != page);
                                if !visible {
                                    s.island.hidden_pages.push(page.into());
                                    if s.island.default_tab == page { s.island.default_tab = "home".into(); }
                                }
                                commit = true;
                            }
                        });
                    }
                    if self.section == Section::General {
                        card(ui, p, "NieoLand", |ui| {
                            let mut capture = !s.island.exclude_from_capture;
                            if toggle(ui, p, "参与截图", "关闭后，截图快捷键触发时临时隐藏约 3 秒", &mut capture)
                            {
                                s.island.exclude_from_capture = !capture;
                                commit = true;
                            }
                            if !capture {
                                ui.label(RichText::new("兼容模式支持 Win+Shift+S、PrintScreen 和控制页截图入口；不排除录屏或其他软件主动截图。")
                                    .size(12.).color(p.secondary));
                                commit |= toggle(ui, p, "强制排除录屏（高级）",
                                    "使用 Windows 显示保护，可能关闭 NVIDIA 即时回放；兼容模式请保持关闭",
                                    &mut s.island.capture_protection);
                            }
                            commit |=
                                choice(ui, p, "展开方式", &mut s.island.expand_mode, &settings::MODES);
                            commit |= toggle(
                                ui,
                                p,
                                "极简细边",
                                "收起后显示为贴边细条",
                                &mut s.island.edge_strip,
                            );
                            commit |= number(
                                ui,
                                "悬停展开延迟",
                                &mut s.island.hover_expand_ms,
                                0..=3000,
                                " ms",
                            );
                            commit |= number(
                                ui,
                                "移开收起延迟",
                                &mut s.island.collapse_delay_ms,
                                0..=5000,
                                " ms",
                            );
                            commit |= toggle(
                                ui,
                                p,
                                "可穿透",
                                "离开设置页后生效；可从托盘设置返回",
                                &mut s.island.passthrough,
                            );
                        });
                        card(ui, p, "收起视图与默认页面", |ui| {
                            commit |= choice(ui, p, "收起视图", &mut s.island.compact_view,
                                &[("clock", "时钟"), ("pet", "小表情"), ("music", "音乐")]);
                            commit |= number(ui, "时钟 / 表情轮换", &mut s.island.auto_cycle_s, 0..=3600, " 秒");
                            let available: Vec<_> = PAGES.iter().filter(|page| page.key != "settings"
                                && !s.island.hidden_pages.iter().any(|key| key == page.key))
                                .map(|page| (page.key, page.label)).collect();
                            commit |= choice(ui, p, "默认页面", &mut s.island.default_tab, &available);
                        });
                    }
                    if self.section == Section::Appearance {
                        card(ui, p, "位置与显示器", |ui| {
                            ui.horizontal(|ui| {
                                ui.label("贴边方向");
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        for (edge, name) in [
                                            (Edge::Right, "右"),
                                            (Edge::Left, "左"),
                                            (Edge::Bottom, "下"),
                                            (Edge::Top, "上"),
                                        ] {
                                            commit |= ui
                                                .selectable_value(&mut s.island.edge, edge, name)
                                                .changed();
                                        }
                                    },
                                );
                            });
                            // Window placement reads config every frame, so stage pointer edits.
                            let mut position = self.position_draft.unwrap_or(s.island.pos);
                            if ui
                                .add(
                                    egui::Slider::new(&mut position, 0.0..=1.0)
                                        .text("沿边位置"),
                                )
                                .changed()
                            {
                                self.position_draft = Some(position);
                            }
                            commit |= text(
                                ui,
                                "显示器名称",
                                "留空使用主显示器",
                                &mut s.island.screen_name,
                                false,
                            );
                            ui.label(
                                RichText::new("渲染器 · OpenGL")
                                    .size(12.0)
                                    .color(p.secondary),
                            );
                        });
                    }
                    if self.section == Section::Home {
                        card(ui, p, "主页布局", |ui| {
                            commit |= toggle(ui, p, "音乐卡", "封面、歌曲名与播放控制", &mut s.island.home_music);
                            commit |= toggle(ui, p, "操作按钮", "常驻、穿透、静音与字幕", &mut s.island.home_actions);
                            ui.label(RichText::new("关闭侧边组件后，歌词和小表情会使用空出的空间。").size(12.).color(p.secondary));
                        });
                    }
                    if self.section == Section::Music {
                        card(ui, p, "音乐与歌词", |ui| {
                            commit |= toggle(ui, p, "播放时自动显示音乐", "播放音乐时优先显示收起态音乐条", &mut s.media.auto_show);
                            commit |= toggle(ui, p, "同步歌词", "显示主页与收起态歌词，无歌词时显示动态音符", &mut s.media.lyrics);
                            ui.label(RichText::new("统一读取 Windows 媒体会话；歌词源提供逐字时间时自动高亮。").size(12.).color(p.secondary));
                            commit |= lyric_highlight_color(ui, p, &mut s.media);
                        });
                        card(ui, p, "原生歌词凭据（可选）", |ui| {
                            ui.label(RichText::new("Spotify 可填写登录 Cookie；不填写时使用公共歌词源。保存后可在主页重试。").size(12.).color(p.secondary));
                            commit |= text(ui, "Spotify Cookie", "Spotify 登录 Cookie", &mut s.media.spotify_cookie, true);
                            ui.label(RichText::new("当前 Lyrix Apple Music 接口内置的网页令牌已于 2026-07-19 过期，Apple Music 暂时使用公共歌词源回退。Spotify Cookie 使用当前 Windows 账户加密保存。").size(11.).color(p.secondary));
                        });
                    }
                    if self.section == Section::Messages {
                        card(ui, p, "消息提醒", |ui| {
                            ui.label(RichText::new("邮箱登录、服务器和自动收取设置位于「消息 → 邮箱 → 管理邮箱」。").size(12.0).color(p.secondary));
                            commit |= choice(ui, p, "收起消息显示", &mut s.island.compact_message_mode,
                                &[("body", "显示正文"), ("notice", "只显示有消息")]);
                            commit |= toggle(ui,p,"收起时外显验证码","新验证码在岛上显示，点击复制；关闭后仅在展开页面显示",&mut s.island.compact_verification_codes);
                        });
                    }
                    if self.section == Section::Controls {
                        card(ui, p, "控制页组件", |ui| {
                            ui.label(RichText::new("中键对齐摆放 · 右键隐藏 · 空白处右键添加").size(11.).color(p.secondary));
                            for (key, title) in settings::CONTROL_COMPONENTS {
                                if !["clash", "sysproxy", "tun"].contains(&key) {
                                    commit |= component_toggle(ui, p, &mut s.controls, key, title);
                                }
                            }
                        });
                    }
                    if self.section == Section::Clash {
                        card(ui, p, "显示组件", |ui| {
                            for (key, title) in settings::CONTROL_COMPONENTS {
                                if ["clash", "sysproxy", "tun"].contains(&key) {
                                    commit |= component_toggle(ui, p, &mut s.controls, key, title);
                                }
                            }
                        });
                    }
                    if self.section == Section::Clipboard {
                        card(ui, p, "剪贴板", |ui| {
                            ui.label(RichText::new("自动识别文本、媒体、链接与文件，按分类查看记录。").size(12.).color(p.text));
                            ui.add_space(6.);
                            ui.label(RichText::new("保留最近十条普通记录；置顶和置物记录会持续保留。文件支持系统图标和媒体预览，链接可直接打开。").size(12.).color(p.secondary));
                        });
                    }
                    if self.section == Section::Shelf {
                        card(ui, p, "拖入置物", |ui| {
                            ui.label(RichText::new("将文件、媒体或选中文本拖到岛上，即可放入置物架；置物同时出现在「全部」中。").size(12.).color(p.text));
                            ui.add_space(6.);
                            ui.label(RichText::new("置物重启后保留，不受十条普通历史限制。文件保留原路径；删除记录不会删除原文件。").size(12.).color(p.secondary));
                        });
                    }
                    if self.section == Section::Subtitles {
                        card(ui, p, "实时字幕", |ui| {
                            commit |= super::captions::languages(ui, p, &mut s.translate, true);
                            super::captions::model_license(ui, &s.translate);
                            ui.label(RichText::new("选择 Whisper base 或 SenseVoice Small，本地识别中／英／日语。模型在实时字幕页手动下载，支持取消和续传；仅启动时加载选中的模型。更改模型或语言后需重新开始聆听。").size(12.0).color(p.secondary));
                            ui.label(RichText::new("在翻译页切换到实时字幕，开始或停止字幕。主页操作按钮和收起视图也可显示字幕状态。").size(12.).color(p.text));
                            ui.add_space(6.);
                            ui.label(RichText::new("字幕与文本翻译共用服务地址、模型和 API Key，在父级「翻译」中设置。").size(12.).color(p.secondary));
                        });
                        card(ui, p, "字幕翻译提示词", |ui| {
                            ui.label(RichText::new("仅用于实时字幕翻译。支持 {源语言}、{目标语言}，留空使用默认提示词。编辑后点击「应用更改」，再重新开始聆听生效。").size(12.0).color(p.secondary));
                            ui.add_space(6.0);
                            let label = ui.label(RichText::new("提示词内容").size(12.0).color(p.text));
                            let edit = ui.add(egui::TextEdit::multiline(&mut s.translate.caption_prompt)
                                .id_source("caption_translation_prompt")
                                .desired_width(f32::INFINITY)
                                .desired_rows(9)
                                .font(egui::TextStyle::Body));
                            edit.labelled_by(label.id);
                            if ui.button("恢复默认提示词").clicked() {
                                s.translate.caption_prompt = settings::DEFAULT_CAPTION_PROMPT.into();
                                commit = true;
                            }
                        });
                    }
                    if self.section == Section::Usage {
                        card(ui, p, "账户用量", |ui| {
                            commit |= toggle(ui,p,"自动刷新","用量页打开时定期更新余额与套餐额度",&mut s.usage.auto_refresh);
                            if s.usage.auto_refresh {
                                ui.horizontal(|ui| {
                                    ui.label("刷新间隔");
                                    commit |= ui.add(egui::DragValue::new(&mut s.usage.refresh_seconds).range(60..=1800).suffix(" 秒")).changed();
                                });
                            }
                            ui.separator();
                            ui.label(RichText::new("显示的额度项").strong());
                            ui.label(RichText::new("勾选需要的平台；关闭后隐藏卡片和导览，并停止后续查询。").size(12.0).color(p.secondary));
                            egui::Grid::new("usage-provider-choices").num_columns(2).spacing(vec2(20.0,10.0)).show(ui,|ui| {
                                commit |= super::provider_icons::choice(ui,p,&mut s.usage.deepseek_enabled,super::provider_icons::Brand::DeepSeek,"DeepSeek");
                                commit |= super::provider_icons::choice(ui,p,&mut s.usage.codex_enabled,super::provider_icons::Brand::Codex,"Codex");ui.end_row();
                                commit |= super::provider_icons::choice(ui,p,&mut s.usage.claude_enabled,super::provider_icons::Brand::Claude,"Claude Code");
                                commit |= super::provider_icons::choice(ui,p,&mut s.usage.gemini_enabled,super::provider_icons::Brand::Gemini,"Gemini CLI / Code Assist");ui.end_row();
                                commit |= super::provider_icons::choice(ui,p,&mut s.usage.cursor_enabled,super::provider_icons::Brand::Cursor,"Cursor");
                                commit |= super::provider_icons::choice(ui,p,&mut s.usage.kimi_enabled,super::provider_icons::Brand::Kimi,"Kimi Code");ui.end_row();
                                commit |= super::provider_icons::choice(ui,p,&mut s.usage.glm_enabled,super::provider_icons::Brand::Glm,"GLM Coding Plan");
                                commit |= super::provider_icons::choice(ui,p,&mut s.usage.minimax_enabled,super::provider_icons::Brand::MiniMax,"MiniMax Coding Plan");ui.end_row();
                            });
                            if s.usage.glm_enabled {
                                ui.separator();ui.label(RichText::new("GLM 套餐连接").strong());
                                commit |= plan_key(ui,&mut self.plan_keys[0],&mut s.usage.glm_region,crate::services::usage::platforms::Provider::Glm,&mut self.usage_key_status);
                            }
                            if s.usage.minimax_enabled {
                                ui.separator();ui.label(RichText::new("MiniMax 套餐连接").strong());
                                commit |= plan_key(ui,&mut self.plan_keys[1],&mut s.usage.minimax_region,crate::services::usage::platforms::Provider::MiniMax,&mut self.usage_key_status);
                            }
                            if !self.usage_key_status.is_empty() {ui.label(RichText::new(&self.usage_key_status).size(12.0).color(p.secondary));}
                            commit |= toggle(ui,p,"本机 Token 记录","显示本应用累计和 Codex 最近会话记录，与账户额度分开",&mut s.usage.show_local_tokens);
                            ui.label(RichText::new("DeepSeek 使用翻译设置的 API Key；其他平台读取本机工具登录，不修改凭据。Gemini 显示 CLI / Code Assist 额度，与网页版不同。").size(12.).color(p.secondary));
                        });
                    }
                    if self.section == Section::Hotkeys {
                        card(ui, p, "快捷键", |ui| {
                            if !self.status.is_empty() {
                                ui.label(RichText::new(&self.status).size(12.0).color(p.secondary));
                            }
                            ui.label(
                        RichText::new(
                            "输入组合键，例如 Ctrl+Alt+I；留空可禁用。输入完成后保存并应用。",
                        )
                        .size(12.0)
                        .color(p.secondary),
                    );
                            let keys = self.hotkeys.get_or_insert_with(|| settings::Hotkeys {
                                toggle: s.hotkeys.toggle.clone(),
                                clipboard: s.hotkeys.clipboard.clone(),
                                translate: s.hotkeys.translate.clone(),
                            });
                            commit |=
                                text(ui, "展开 / 收起", "Ctrl+Alt+I", &mut keys.toggle, false);
                            commit |=
                                text(ui, "打开剪贴板", "Ctrl+Alt+V", &mut keys.clipboard, false);
                            commit |=
                                text(ui, "翻译剪贴板", "Ctrl+Alt+J", &mut keys.translate, false);
                        });
                    }
                    if self.section == Section::Weather {
                        card(ui, p, "天气", |ui| {
                            ui.label(
                                RichText::new(format!(
                                    "当前地点：{} / {} / {}",
                                    s.weather.province, s.weather.city, s.weather.district
                                ))
                                .size(13.0)
                                .color(p.text),
                            );
                            ui.label(
                                RichText::new("点击天气页左上角地点可切换已保存地点；菜单底部的「新增地点」可选择省、市和区县。")
                                    .size(12.0)
                                    .color(p.secondary),
                            );
                        });
                    }
                    if self.section == Section::Stocks {
                        card(ui, p, "股票", |ui| {
                            ui.horizontal(|ui| {
                                ui.label("涨跌幅提醒（原生入口）");
                                commit |= ui
                                    .add(
                                        egui::DragValue::new(&mut s.stocks.pct_alert)
                                            .range(0.0..=100.0)
                                            .suffix(" %"),
                                    )
                                    .changed();
                            });
                            let mut remove = None;
                            for (i, code) in s.stocks.watchlist.iter_mut().enumerate() {
                                ui.push_id(i, |ui| {
                                    ui.horizontal(|ui| {
                                        commit |= ui.text_edit_singleline(code).lost_focus();
                                        if ui.small_button("移除").clicked() {
                                            remove = Some(i);
                                        }
                                    });
                                });
                            }
                            if let Some(i) = remove {
                                s.stocks.watchlist.remove(i);
                                commit = true;
                            }
                            if ui.button("＋ 添加股票代码").clicked() {
                                s.stocks.watchlist.push(String::new());
                                commit = true;
                            }
                            ui.label(
                                RichText::new(
                                    "代码示例：sh600519。提醒条件供原生入口的股票提醒服务使用。",
                                )
                                .size(12.0)
                                .color(p.secondary),
                            );
                            for code in &s.stocks.watchlist {
                                if code.trim().is_empty() {
                                    continue;
                                }
                                ui.push_id(("price-alert", code), |ui| {
                                    let mut above =
                                        s.stocks.alerts.get(code).and_then(|alert| alert.above);
                                    let mut below =
                                        s.stocks.alerts.get(code).and_then(|alert| alert.below);
                                    ui.collapsing(format!("{code} · 价格提醒"), |ui| {
                                        let changed = optional_number(ui, "高于价格", &mut above)
                                            | optional_number(ui, "低于价格", &mut below);
                                        if changed {
                                            s.stocks.alerts.insert(
                                                code.clone(),
                                                settings::PriceAlert { above, below },
                                            );
                                            commit = true;
                                        }
                                    });
                                });
                            }
                        });
                    }
                    if self.section == Section::Translate {
                        card(ui, p, "翻译与实时字幕", |ui| {
                            commit |=
                                text(ui, "API Key", "输入密钥", &mut s.translate.api_key, true);
                            commit |= text(
                                ui,
                                "服务地址",
                                "https://api.deepseek.com",
                                &mut s.translate.base_url,
                                false,
                            );
                            commit |= text(ui, "模型", "模型名称", &mut s.translate.model, false);
                            ui.label(
                                RichText::new(
                                    "密钥保存在本机配置文件中；字幕的开始 / 停止仍在翻译页操作。",
                                )
                                .size(12.0)
                                .color(p.secondary),
                            );
                        });
                    }
                    if self.section == Section::Wordbook {
                        card(ui, p, "单词本", |ui| {
                            commit |= text(ui, "默认来源", "单词来源", &mut s.learn.source, false);
                            commit |= toggle(ui, p, "启用 Anki", "开启后显示同步、自动同步及卡组导出功能", &mut s.learn.anki_enabled);
                            if s.learn.anki_enabled {
                                commit |= text(ui, "牌组", "NieoLand::生词", &mut s.learn.deck, false);
                                commit |= text(ui, "AnkiConnect 地址", "例如 http://127.0.0.1:8765", &mut s.learn.ankiconnect_url, false);
                                commit |= toggle(ui, p, "自动同步", "自动同步待处理词条", &mut s.learn.auto_sync);
                            }
                        });
                    }

                    if self.section == Section::Clash {
                        card(ui, p, "Clash", |ui| {
                            commit |= text(
                                ui,
                                "配置目录",
                                "Clash Verge 配置目录",
                                &mut s.clash.config_dir,
                                false,
                            );
                            commit |= text(
                                ui,
                                "应用路径",
                                "可选的 Clash 应用路径",
                                &mut s.clash.app,
                                false,
                            );
                            ui.horizontal(|ui| {
                                ui.label("代理端口");
                                commit |= ui
                                    .add(
                                        egui::DragValue::new(&mut s.clash.proxy_port)
                                            .range(1..=65535),
                                    )
                                    .changed();
                            });
                        });
                    }
                    if self.section == Section::Launcher {
                        card(ui, p, "快捷启动", |ui| {
                            ui.label(
                                RichText::new("在这里添加和编辑条目；主页支持中键排序、右键移除。")
                                    .size(12.0)
                                    .color(p.secondary),
                            );
                            let mut remove = None;
                            for (i, entry) in s.launcher.iter_mut().enumerate() {
                                ui.push_id(i, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(format!("快捷启动 {:02}", i + 1))
                                                .size(12.0)
                                                .color(p.secondary),
                                        );
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if ui.small_button("移除").clicked() {
                                                    remove = Some(i);
                                                }
                                            },
                                        );
                                    });
                                    ui.add_space(3.0);
                                    commit |= text(ui, "名称", "显示名称", &mut entry.name, false);
                                    commit |= text(
                                        ui,
                                        "路径",
                                        "文件、文件夹或快捷方式",
                                        &mut entry.path,
                                        false,
                                    );
                                    ui.add_space(6.0);
                                    ui.separator();
                                    ui.add_space(8.0);
                                });
                            }
                            if let Some(i) = remove {
                                s.launcher.remove(i);
                                commit = true;
                            }
                            if ui.button("＋ 添加快捷启动").clicked() {
                                s.launcher.push(settings::Launcher {
                                    name: String::new(),
                                    path: String::new(),
                                });
                                commit = true;
                            }
                        });
                    }
                    if self.section == Section::Startup {
                        card(ui, p, "登录启动", |ui| {
                            let state = native::autostart_status();
                            let mut startup = state.as_ref().copied().unwrap_or(false);
                            if toggle(ui, p, "开机自启", "登录 Windows 后自动启动当前目录的 NieoLand", &mut startup)
                            {
                                self.status = match native::set_autostart(startup) {
                                    Ok(()) => if startup { "已开启开机自启" } else { "已关闭开机自启" }.into(),
                                    Err(error) => error,
                                };
                            }
                            if let Err(error) = state {
                                ui.label(RichText::new(error).size(12.).color(p.secondary));
                            }
                            if ui.button("系统启动应用设置").clicked() {
                                native::open("ms-settings:startupapps");
                            }
                        });
                    }
                    if self.section == Section::App {
                        card(ui, p, "关于 NieoLand", |ui| {
                            let texture = self.logo.get_or_insert_with(|| {
                                let image = crate::branding::rgba(256);
                                ui.ctx().load_texture("nieoland-about-logo",
                                    egui::ColorImage::from_rgba_unmultiplied([256, 256], image.as_raw()),
                                    egui::TextureOptions::LINEAR)
                            });
                            ui.horizontal(|ui| {
                                ui.add(egui::Image::new(&*texture).fit_to_exact_size(vec2(80., 80.))
                                    .alt_text("NieoLand 应用图标"));
                                ui.add_space(8.);
                                ui.vertical(|ui| {
                                    ui.add_space(10.);
                                    ui.label(RichText::new("NieoLand").size(22.).strong().color(p.text));
                                    ui.label(RichText::new(format!("版本 {} · OpenGL", env!("CARGO_PKG_VERSION")))
                                        .size(12.).color(p.secondary));
                                    ui.label(RichText::new("让桌面更轻盈").size(12.).color(p.secondary));
                                });
                            });
                            ui.add_space(12.);
                            if ui.button("开源致谢  ›").clicked() {
                                self.section = Section::Licenses;
                            }
                        });
                        card(ui, p, "配置与数据", |ui| {
                            ui.horizontal_wrapped(|ui| {
                                if ui.button("打开配置文件").clicked() {
                                    native::open(settings::config_path());
                                }
                                if ui.button("打开数据目录").clicked() {
                                    native::open(settings::data_dir());
                                }
                                if ui.button("重新加载配置").clicked() {
                                    action = Some(Action::Command("reload"));
                                }
                            });
                            ui.label(RichText::new("设置、缓存与模型统一保存在安装目录的 data 文件夹中。")
                                .size(12.).color(p.secondary));
                            if ui.button("退出 NieoLand").clicked() {
                                action = Some(Action::Command("exit"));
                            }
                        });
                        support::show(ui, p, &mut self.support_code);
                    } else if self.section == Section::Licenses {
                        licenses::show(ui, p, &mut self.license_bundle);
                    }
                    ui.add_space(4.0);
                });
        });
        if ui
            .data_mut(|data| data.remove_temp::<bool>(egui::Id::new("theme-open-music")))
            .unwrap_or(false)
        {
            if self.theme_editor.dirty(s) {
                self.pending_section = Some(Section::Music);
            } else {
                self.section = Section::Music;
            }
        }
        if let Some(target) = self.pending_section {
            let mut apply = false;
            let mut discard = false;
            let mut cancel = false;
            egui::Modal::new(egui::Id::new("theme-unsaved")).show(ui.ctx(), |ui| {
                ui.heading("主题有未应用的修改");
                ui.label("应用后切换，或放弃本次主题修改。");
                ui.horizontal_wrapped(|ui| {
                    apply = ui.button("应用并切换").clicked();
                    discard = ui.button("放弃并切换").clicked();
                    cancel = ui.button("继续编辑").clicked();
                });
            });
            if discard || (apply && self.theme_editor.apply(s)) {
                if discard {
                    self.theme_editor.discard();
                }
                self.pending_section = None;
                self.section = target;
                commit |= apply;
            } else if cancel {
                self.pending_section = None;
            }
        }
        if !ui.input(|input| input.pointer.primary_down()) {
            if let Some(position) = self.position_draft.take() {
                if s.island.pos != position {
                    s.island.pos = position;
                    commit = true;
                }
            }
        }
        self.dirty |= before != serde_json::to_value(&*s).ok();
        if commit && action.is_none() {
            if let Some(keys) = &self.hotkeys {
                let valid = [&keys.toggle, &keys.clipboard, &keys.translate]
                    .iter()
                    .all(|key| crate::hotkeys::valid(key));
                if valid {
                    s.hotkeys.toggle.clone_from(&keys.toggle);
                    s.hotkeys.clipboard.clone_from(&keys.clipboard);
                    s.hotkeys.translate.clone_from(&keys.translate);
                } else {
                    self.status =
                        "快捷键未应用：格式应为 Ctrl / Alt / Shift / Win + 字母、数字或 F1–F24"
                            .into();
                }
            }
            self.dirty = false;
            let after = serde_json::to_value(&*s).ok();
            let changed = |key: &str| {
                self.applied.as_ref().and_then(|v| v.get(key))
                    != after.as_ref().and_then(|v| v.get(key))
            };
            action = Some(Action::SettingsChanged(PreferencesChange {
                weather: changed("weather"),
                stocks: changed("stocks"),
                clash: changed("clash"),
                hotkeys: changed("hotkeys"),
            }));
            self.applied = after;
        }
        action
    }
}

fn lyric_highlight_color(ui: &mut Ui, p: Palette, media: &mut settings::MediaSettings) -> bool {
    let mut changed = false;
    let mut color = media.lyric_highlight_color(p.lyric_highlight);
    let label = ui.label(RichText::new("逐字高亮颜色").size(13.0).color(p.text));
    ui.horizontal_wrapped(|ui| {
        if egui::color_picker::color_edit_button_srgba(
            ui,
            &mut color,
            egui::color_picker::Alpha::Opaque,
        )
        .labelled_by(label.id)
        .on_hover_text("选择主页和收起态的逐字高亮颜色")
        .changed()
        {
            media.lyric_highlight_rgb = Some([color.r(), color.g(), color.b()]);
            changed = true;
        }
        ui.label(format!(
            "#{:02X}{:02X}{:02X}",
            color.r(),
            color.g(),
            color.b()
        ));
        if ui
            .add_enabled(
                media.lyric_highlight_rgb.is_some(),
                egui::Button::new("跟随主题"),
            )
            .clicked()
        {
            media.lyric_highlight_rgb = None;
            changed = true;
        }
    });
    ui.label(
        RichText::new(if media.lyric_highlight_rgb.is_some() {
            "主页与收起态共用此颜色。"
        } else {
            "当前跟随主题强调色。"
        })
        .size(11.0)
        .color(p.secondary),
    );
    changed
}

fn component_toggle(
    ui: &mut Ui,
    p: Palette,
    config: &mut settings::ControlSettings,
    key: &str,
    title: &str,
) -> bool {
    let mut enabled = config.enabled(key);
    if !toggle(ui, p, title, "在控制页显示，保留已保存的位置", &mut enabled) {
        return false;
    }
    config.hidden.retain(|hidden| hidden != key);
    if !enabled {
        config.hidden.push(key.into());
    }
    true
}

fn card(ui: &mut Ui, p: Palette, title: &str, body: impl FnOnce(&mut Ui)) {
    egui::Frame::NONE
        .fill(p.card)
        .corner_radius(18.0)
        .inner_margin(14.0)
        .stroke(egui::Stroke::new(0.5, p.card_border))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.push_id(title, |ui| {
                body(ui);
            });
        });
    ui.add_space(6.0);
}

fn toggle(ui: &mut Ui, p: Palette, title: &str, description: &str, value: &mut bool) -> bool {
    let (rect, mut response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 50.0), Sense::click());
    if response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *value, title)
    });
    let t = ui.ctx().animate_bool_with_time(response.id, *value, 0.16);
    let track =
        egui::Rect::from_center_size(pos2(rect.right() - 25.0, rect.center().y), vec2(44.0, 25.0));
    let fill = egui::lerp(egui::Rgba::from(p.track)..=egui::Rgba::from(p.accent), t);
    ui.painter().rect_filled(track, 13.0, Color32::from(fill));
    ui.painter().circle_filled(
        pos2(track.left() + 12.5 + 19.0 * t, track.center().y),
        9.5,
        Color32::WHITE,
    );
    if response.has_focus() {
        ui.painter().rect_stroke(
            track.expand(3.0),
            16.0,
            egui::Stroke::new(1.0, p.accent),
            egui::StrokeKind::Outside,
        );
    }
    let painter = ui.painter().with_clip_rect(
        egui::Rect::from_min_max(rect.min, pos2(track.left() - 14.0, rect.bottom()))
            .intersect(ui.clip_rect()),
    );
    painter.text(
        rect.left_top() + vec2(0.0, 8.0),
        Align2::LEFT_TOP,
        title,
        FontId::proportional(14.0),
        p.text,
    );
    painter.text(
        rect.left_top() + vec2(0.0, 28.0),
        Align2::LEFT_TOP,
        description,
        FontId::proportional(11.0),
        p.secondary,
    );
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .changed()
}

fn text(ui: &mut Ui, label: &str, hint: &str, value: &mut String, secret: bool) -> bool {
    ui.label(
        RichText::new(label)
            .size(11.0)
            .color(ui.visuals().weak_text_color()),
    );
    let response = ui.add(
        egui::TextEdit::singleline(value)
            .font(FontId::proportional(13.0))
            .password(secret)
            .hint_text(hint)
            .margin(egui::Margin::symmetric(10, 8))
            .desired_width(ui.available_width()),
    );
    ui.add_space(3.0);
    response.lost_focus()
}

fn choice(
    ui: &mut Ui,
    p: Palette,
    label: &str,
    value: &mut String,
    options: &[(&str, &str)],
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.add_sized([118.0, 28.0], egui::Label::new(label));
        let selected = options
            .iter()
            .find(|(key, _)| *key == value)
            .map_or(value.as_str(), |(_, name)| *name);
        egui::ComboBox::from_id_salt(label)
            .selected_text(selected)
            .width(ui.available_width().max(80.0))
            .show_ui(ui, |ui| {
                super::menu::animate(ui);
                for &(key, name) in options {
                    if super::menu::item(ui, key, name, *value == key, p) {
                        changed |= value != key;
                        *value = key.into();
                        ui.close_menu();
                    }
                }
            });
    });
    changed
}

fn number(
    ui: &mut Ui,
    label: &str,
    value: &mut u64,
    range: std::ops::RangeInclusive<u64>,
    suffix: &str,
) -> bool {
    ui.horizontal(|ui| {
        ui.add_sized([118.0, 28.0], egui::Label::new(label));
        ui.add(egui::DragValue::new(value).range(range).suffix(suffix))
            .changed()
    })
    .inner
}

fn optional_number(ui: &mut Ui, label: &str, value: &mut Option<f64>) -> bool {
    ui.horizontal(|ui| {
        let mut enabled = value.is_some();
        let mut changed = ui.checkbox(&mut enabled, label).changed();
        if changed {
            *value = enabled.then_some(0.0);
        }
        if let Some(number) = value {
            changed |= ui
                .add(egui::DragValue::new(number).range(0.0..=1e9).speed(0.1))
                .changed();
        }
        changed
    })
    .inner
}

pub(super) fn style(ui: &mut Ui, p: Palette) {
    let dark = p.dark;
    let mut visuals = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    let field = p.input;
    visuals.override_text_color = Some(p.text);
    visuals.extreme_bg_color = field;
    visuals.faint_bg_color = p.card;
    visuals.window_stroke = egui::Stroke::new(1.0, p.rim);
    visuals.selection.bg_fill = p.accent;
    visuals.selection.stroke = egui::Stroke::new(1.0, p.button_text);
    for widget in [
        &mut visuals.widgets.noninteractive,
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
        &mut visuals.widgets.open,
    ] {
        widget.bg_fill = field;
        widget.weak_bg_fill = p.card;
        widget.bg_stroke = egui::Stroke::new(0.7, p.input_border);
        widget.fg_stroke = egui::Stroke::new(1.0, p.text);
        widget.corner_radius = egui::CornerRadius::same(8);
        widget.expansion = 0.0;
    }
    visuals.widgets.hovered.weak_bg_fill = p.hover;
    visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, p.accent.gamma_multiply(0.65));
    visuals.widgets.active.bg_stroke = egui::Stroke::new(1.0, p.accent);
    visuals.widgets.active.weak_bg_fill = p.accent.gamma_multiply(0.20);
    if p.custom {
        p.apply_widgets(&mut visuals);
    }
    *ui.visuals_mut() = visuals;
    ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
    ui.spacing_mut().button_padding = vec2(10.0, 6.0);
    ui.spacing_mut().interact_size.y = 28.0;
}

fn plan_key(
    ui: &mut Ui,
    draft: &mut String,
    region: &mut String,
    provider: crate::services::usage::platforms::Provider,
    status: &mut String,
) -> bool {
    use crate::services::usage::plans;
    let mut changed = false;
    ui.push_id(provider.name(), |ui| {
        ui.horizontal(|ui| {
            ui.label("地区");
            egui::ComboBox::from_id_salt("region")
                .selected_text(if region == "global" {
                    "国际区"
                } else {
                    "中国区"
                })
                .show_ui(ui, |ui| {
                    changed |= ui.selectable_value(region, "cn".into(), "中国区").changed();
                    changed |= ui
                        .selectable_value(region, "global".into(), "国际区")
                        .changed();
                });
            ui.label(if plans::has_key(provider, region) {
                "已保存此地区密钥"
            } else {
                "此地区未保存密钥"
            });
        });
        if changed {
            draft.clear();
        }
        let label = ui.label("套餐 API Key");
        ui.add(
            egui::TextEdit::singleline(draft)
                .password(true)
                .hint_text("填写所选地区的套餐 Key")
                .desired_width(ui.available_width()),
        )
        .labelled_by(label.id);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!draft.trim().is_empty(), egui::Button::new("加密保存密钥"))
                .clicked()
            {
                match plans::save_key(provider, region, draft) {
                    Ok(()) => {
                        draft.clear();
                        *status = "套餐密钥已由 Windows 加密保存，返回用量页后刷新。".into();
                    }
                    Err(error) => *status = error,
                }
            }
            if ui
                .add_enabled(
                    plans::has_key(provider, region),
                    egui::Button::new("移除此地区密钥"),
                )
                .clicked()
            {
                *status = match plans::forget_key(provider, region) {
                    Ok(()) => "已移除此地区保存的密钥；对应环境变量仍可能提供密钥。".into(),
                    Err(error) => error,
                };
            }
        });
        ui.label("仅向所选地区查询，不会跨区重试。密钥不写入普通设置文件。");
    });
    changed
}

#[cfg(test)]
mod navigation_tests {
    use super::*;

    fn draw(
        ctx: &egui::Context,
        preferences: &mut Preferences,
        settings: &mut Settings,
        width: f32,
        events: Vec<egui::Event>,
        theme: &str,
    ) -> egui::FullOutput {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(width, 340.),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let right = ui.max_rect().right();
                    preferences.show(ui, Palette::new(theme), settings);
                    assert!(ui.min_rect().right() <= right + 0.5);
                });
            },
        )
    }

    fn text_center(shapes: &[egui::epaint::ClippedShape], label: &str) -> egui::Pos2 {
        fn find(shape: &egui::Shape, label: &str) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, label)),
                _ => None,
            }
        }
        shapes
            .iter()
            .find_map(|shape| find(&shape.shape, label))
            .expect(label)
    }

    #[test]
    fn edge_position_stays_fixed_during_drag_and_updates_on_release() {
        for theme in ["dark", "light"] {
            let ctx = egui::Context::default();
            crate::theme::install_fonts(&ctx);
            let mut preferences = Preferences {
                section: Section::Appearance,
                ..Default::default()
            };
            let mut settings = Settings::default();
            let original = settings.island.pos;
            let _ = draw(
                &ctx,
                &mut preferences,
                &mut settings,
                640.,
                Vec::new(),
                theme,
            );
            let output = draw(
                &ctx,
                &mut preferences,
                &mut settings,
                640.,
                Vec::new(),
                theme,
            );
            let label = text_center(&output.shapes, "沿边位置");
            let rail = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect)
                        if (rect.rect.center().y - label.y).abs() < 1.
                            && rect.rect.height() < 12.
                            && rect.rect.width() > 50. =>
                    {
                        Some(rect.rect)
                    }
                    _ => None,
                })
                .expect("position slider rail");
            let pointer = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            let _ = draw(
                &ctx,
                &mut preferences,
                &mut settings,
                640.,
                vec![
                    egui::Event::PointerMoved(rail.center()),
                    pointer(rail.center(), true),
                ],
                theme,
            );
            assert_eq!(
                settings.island.pos, original,
                "mouse press moved the window"
            );
            let destination = rail.left_center() + vec2(rail.width() * 0.8, 0.);
            let _ = draw(
                &ctx,
                &mut preferences,
                &mut settings,
                640.,
                vec![egui::Event::PointerMoved(destination)],
                theme,
            );
            assert_eq!(settings.island.pos, original, "drag moved the window");
            let _ = draw(
                &ctx,
                &mut preferences,
                &mut settings,
                640.,
                Vec::new(),
                theme,
            );
            assert_eq!(
                settings.island.pos, original,
                "holding still committed the drag"
            );
            let _ = draw(
                &ctx,
                &mut preferences,
                &mut settings,
                640.,
                vec![pointer(destination, false)],
                theme,
            );
            let committed = settings.island.pos;
            assert!(committed > 0.7, "release did not apply the destination");
            let _ = draw(
                &ctx,
                &mut preferences,
                &mut settings,
                640.,
                Vec::new(),
                theme,
            );
            assert_eq!(settings.island.pos, committed);
        }
    }

    #[test]
    fn about_logo_and_licenses_child_fit_and_return_to_about() {
        for width in [520., 640.] {
            for theme in ["dark", "light"] {
                let ctx = egui::Context::default();
                crate::theme::install_fonts(&ctx);
                let mut preferences = Preferences {
                    section: Section::App,
                    ..Default::default()
                };
                let mut settings = Settings::default();
                let _ = draw(
                    &ctx,
                    &mut preferences,
                    &mut settings,
                    width,
                    Vec::new(),
                    theme,
                );
                let output = draw(
                    &ctx,
                    &mut preferences,
                    &mut settings,
                    width,
                    Vec::new(),
                    theme,
                );
                assert!(preferences.logo.is_some());
                let point = text_center(&output.shapes, "开源致谢  ›");
                let click = |pos| {
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed: true,
                            modifiers: Default::default(),
                        },
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed: false,
                            modifiers: Default::default(),
                        },
                    ]
                };
                let _ = draw(
                    &ctx,
                    &mut preferences,
                    &mut settings,
                    width,
                    click(point),
                    theme,
                );
                assert_eq!(preferences.section, Section::Licenses);
                let output = draw(
                    &ctx,
                    &mut preferences,
                    &mut settings,
                    width,
                    Vec::new(),
                    theme,
                );
                let back = text_center(&output.shapes, "‹ 关于 NieoLand");
                let _ = draw(
                    &ctx,
                    &mut preferences,
                    &mut settings,
                    width,
                    click(back),
                    theme,
                );
                assert_eq!(preferences.section, Section::App);
                preferences.section = Section::Startup;
                let _ = draw(
                    &ctx,
                    &mut preferences,
                    &mut settings,
                    width,
                    Vec::new(),
                    theme,
                );
            }
        }
    }
}
