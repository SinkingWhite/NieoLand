use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(super) enum Section {
    #[default]
    General,
    Appearance,
    Themes,
    Startup,
    Home,
    Music,
    Launcher,
    Messages,
    Stocks,
    Weather,
    Controls,
    Clash,
    Clipboard,
    Shelf,
    Translate,
    Subtitles,
    Wordbook,
    Usage,
    Hotkeys,
    App,
    Licenses,
}

const COMMON: &[Section] = &[
    Section::General,
    Section::Themes,
    Section::Appearance,
    Section::App,
    Section::Startup,
];
const OTHER: &[Section] = &[Section::Hotkeys];
const PAGES_TREE: &[(Section, &[Section])] = &[
    (Section::Home, &[]),
    (Section::Music, &[]),
    (Section::Launcher, &[]),
    (Section::Messages, &[]),
    (Section::Stocks, &[]),
    (Section::Weather, &[]),
    (Section::Controls, &[Section::Clash]),
    (Section::Clipboard, &[Section::Shelf]),
    (Section::Translate, &[Section::Subtitles, Section::Wordbook]),
    (Section::Usage, &[]),
];

impl Section {
    pub fn title(self) -> &'static str {
        match self {
            Self::General => "NieoLand",
            Self::Appearance => "位置与显示器",
            Self::Themes => "主题与材质",
            Self::Startup => "开机自启",
            Self::Home => "主页",
            Self::Music => "音乐与歌词",
            Self::Launcher => "快捷启动",
            Self::Messages => "消息",
            Self::Stocks => "股票",
            Self::Weather => "天气",
            Self::Controls => "控制",
            Self::Clash => "Clash",
            Self::Clipboard => "剪贴板",
            Self::Shelf => "置物架",
            Self::Translate => "翻译",
            Self::Subtitles => "实时字幕",
            Self::Wordbook => "单词本",
            Self::Usage => "用量",
            Self::Hotkeys => "快捷键",
            Self::App => "关于 NieoLand",
            Self::Licenses => "开源致谢",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::General => "展开、收起与日常使用习惯",
            Self::Appearance => "显示器与贴边位置",
            Self::Themes => "配色、背景材质与本地主题包",
            Self::Startup => "登录 Windows 时自动启动 NieoLand",
            Self::Home => "音乐卡、操作按钮与主页布局",
            Self::Music => "主页和收起视图的音乐显示",
            Self::Launcher => "主页快捷启动的名称与路径",
            Self::Messages => "通知、邮箱与收起提醒",
            Self::Stocks => "自选股票与价格提醒",
            Self::Weather => "天气页入口与地点管理",
            Self::Controls => "显示与摆放控制组件",
            Self::Clash => "控制页的代理连接与显示组件",
            Self::Clipboard => "历史记录、分类与预览",
            Self::Shelf => "拖入岛上的文件、媒体与文本",
            Self::Translate => "文本翻译与共用服务设置",
            Self::Subtitles => "字幕显示与翻译服务",
            Self::Wordbook => "单词来源与学习设置",
            Self::Usage => "账户余额与用量",
            Self::Hotkeys => "全局快捷键",
            Self::App => "版本信息、配置与开源致谢",
            Self::Licenses => "许可、来源与开源致谢",
        }
    }

    fn glyph(self) -> char {
        match self {
            Self::General => '\u{e7f4}',
            Self::Appearance => '\u{e790}',
            Self::Themes => '\u{e790}',
            Self::Startup => '\u{e7e8}',
            Self::Home => '\u{e80f}',
            Self::Music => '\u{e8d6}',
            Self::Launcher => '\u{e8e5}',
            Self::Messages => '\u{e8bd}',
            Self::Stocks => '\u{eafc}',
            Self::Weather => '\u{e753}',
            Self::Controls => '\u{e9e9}',
            Self::Clash => '\u{e774}',
            Self::Clipboard => '\u{e77f}',
            Self::Shelf => '\u{e8b7}',
            Self::Translate | Self::Subtitles => '\u{e8c1}',
            Self::Wordbook => '\u{e82d}',
            Self::Usage => '\u{e9d9}',
            Self::Hotkeys => '\u{e765}',
            Self::App => '\u{e713}',
            Self::Licenses => '\u{e8a5}',
        }
    }

    pub fn page_key(self) -> Option<&'static str> {
        match self {
            Self::Home => Some("home"),
            Self::Messages => Some("msg"),
            Self::Stocks => Some("stock"),
            Self::Weather => Some("weather"),
            Self::Controls => Some("ctl"),
            Self::Clipboard => Some("clip"),
            Self::Translate => Some("trans"),
            Self::Usage => Some("usage"),
            _ => None,
        }
    }
}

impl Preferences {
    pub(super) fn sidebar(&mut self, ui: &mut Ui, sidebar: egui::Rect, p: Palette) -> bool {
        let inner = sidebar.shrink(8.);
        let mut changed = false;
        ui.scope_builder(
            egui::UiBuilder::new()
                .id_salt("settings-sidebar")
                .max_rect(inner),
            |ui| {
                ui.set_clip_rect(ui.clip_rect().intersect(inner));
                ui.spacing_mut().item_spacing.y = 4.;
                egui::ScrollArea::vertical()
                    .id_salt("settings-navigation")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        heading(ui, "常用功能", p);
                        for &section in COMMON {
                            if row(
                                ui,
                                section,
                                if self.section == Section::Licenses {
                                    Section::App
                                } else {
                                    self.section
                                },
                                false,
                                false,
                                false,
                                p,
                            )
                            .0
                            {
                                changed |= self.section != section;
                                self.section = section;
                            }
                        }
                        heading(ui, "页面设置", p);
                        for &(parent, children) in PAGES_TREE {
                            let mut open = self.expanded_pages.contains(&parent);
                            let (selected, toggled) = row(
                                ui,
                                parent,
                                self.section,
                                false,
                                !children.is_empty(),
                                open,
                                p,
                            );
                            if selected {
                                changed |= self.section != parent;
                                self.section = parent;
                                open = true;
                            }
                            if toggled {
                                open = !open;
                                if !open && children.contains(&self.section) {
                                    self.section = parent;
                                    changed = true;
                                }
                            }
                            if open {
                                self.expanded_pages.insert(parent);
                            } else {
                                self.expanded_pages.remove(&parent);
                            }
                            if !children.is_empty() {
                                let id = ui.id().with(("settings-children", parent));
                                let mut state =
                                egui::collapsing_header::CollapsingState::load_with_default_open(
                                    ui.ctx(),
                                    id,
                                    false,
                                );
                                state.set_open(open);
                                state.show_body_unindented(ui, |ui| {
                                    let top = ui.cursor().top();
                                    for &child in children {
                                        if row(ui, child, self.section, true, false, false, p).0 {
                                            changed |= self.section != child;
                                            self.section = child;
                                        }
                                    }
                                    ui.painter().line_segment(
                                        [
                                            pos2(ui.max_rect().left() + 14., top + 4.),
                                            pos2(
                                                ui.max_rect().left() + 14.,
                                                ui.cursor().top() - 4.,
                                            ),
                                        ],
                                        egui::Stroke::new(1., p.rim.gamma_multiply(0.65)),
                                    );
                                });
                            }
                        }
                        heading(ui, "其他功能", p);
                        for &section in OTHER {
                            if row(ui, section, self.section, false, false, false, p).0 {
                                changed |= self.section != section;
                                self.section = section;
                            }
                        }
                    });
            },
        );
        changed
    }
}

fn heading(ui: &mut Ui, title: &str, p: Palette) {
    ui.add_space(6.);
    ui.label(RichText::new(title).size(10.5).color(p.secondary));
    ui.add_space(2.);
}

fn row(
    ui: &mut Ui,
    section: Section,
    selected: Section,
    child: bool,
    expandable: bool,
    open: bool,
    p: Palette,
) -> (bool, bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.), Sense::hover());
    let response = ui.interact(
        rect,
        ui.id().with(("settings-section", section)),
        Sense::click(),
    );
    let active = section == selected;
    let t = ui
        .ctx()
        .animate_bool_with_time(response.id.with("selected"), active, 0.14);
    if t > 0. {
        ui.painter()
            .rect_filled(rect, 10., p.accent.gamma_multiply(0.20 * t));
    }
    if response.hovered() {
        ui.painter().rect_filled(rect, 10., p.hover);
    }
    if active {
        let mark =
            egui::Rect::from_center_size(pos2(rect.left() + 2., rect.center().y), vec2(3., 14.));
        ui.painter().rect_filled(mark, 2., p.accent);
    }
    let inset = if child { 12. } else { 0. };
    let color = if active { p.text } else { p.secondary };
    ui.painter().text(
        pos2(rect.left() + 18. + inset, rect.center().y),
        Align2::CENTER_CENTER,
        section.glyph(),
        crate::theme::icon_font(if child { 11. } else { 13. }),
        color,
    );
    ui.painter()
        .with_clip_rect(ui.clip_rect().intersect(rect))
        .text(
            pos2(rect.left() + 34. + inset, rect.center().y),
            Align2::LEFT_CENTER,
            section.title(),
            FontId::proportional(if child { 11.5 } else { 12. }),
            color,
        );
    let mut toggled = false;
    if expandable {
        let arrow =
            egui::Rect::from_center_size(rect.right_center() - vec2(12., 0.), vec2(24., 28.));
        let toggle = ui.interact(arrow, response.id.with("expand"), Sense::click());
        toggled = toggle.clicked();
        let angle = ui
            .ctx()
            .animate_bool_with_time(response.id.with("expanded"), open, 0.16)
            * std::f32::consts::FRAC_PI_2;
        let rotation = egui::emath::Rot2::from_angle(angle);
        let points = [vec2(-2., -4.), vec2(2., 0.), vec2(-2., 4.)]
            .map(|point| arrow.center() + rotation * point);
        ui.painter().add(egui::Shape::line(
            points.to_vec(),
            egui::Stroke::new(1.2, color),
        ));
        toggle.on_hover_text(if open {
            "收起子功能"
        } else {
            "展开子功能"
        });
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            ui.is_enabled(),
            active,
            section.title(),
        )
    });
    (
        response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
            && !toggled,
        toggled,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_product_pages_and_nested_features_have_one_settings_destination() {
        let mut sections = std::collections::HashSet::new();
        for &section in COMMON
            .iter()
            .chain(OTHER)
            .chain(std::iter::once(&Section::Licenses))
        {
            assert!(sections.insert(section));
        }
        for &(parent, children) in PAGES_TREE {
            assert!(sections.insert(parent));
            for &child in children {
                assert!(child.page_key().is_none());
                assert!(sections.insert(child));
            }
        }
        for page in PAGES.iter().filter(|page| page.key != "settings") {
            assert_eq!(
                PAGES_TREE
                    .iter()
                    .filter(|(section, _)| section.page_key() == Some(page.key))
                    .count(),
                1
            );
        }
        assert_eq!(sections.len(), 21);
        assert_eq!(
            &COMMON[..4],
            &[
                Section::General,
                Section::Themes,
                Section::Appearance,
                Section::App
            ]
        );
        assert!(COMMON.contains(&Section::Startup));
        assert!(!COMMON.contains(&Section::Licenses) && !OTHER.contains(&Section::Licenses));
        for section in [Section::Home, Section::Music, Section::Launcher] {
            assert!(PAGES_TREE
                .iter()
                .any(|(parent, children)| *parent == section && children.is_empty()));
        }
        assert!(PAGES_TREE
            .iter()
            .any(|(parent, children)| *parent == Section::Controls
                && children.contains(&Section::Clash)));
    }
}
