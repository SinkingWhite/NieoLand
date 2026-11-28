use super::*;
use crate::clipboard::{Category, Entry};

impl Pages {
    pub(super) fn clipboard(&mut self, ui: &mut Ui, p: Palette) {
        let clips = self.clips.get_or_insert_with(clipboard::read);
        self.clip_file_previews.poll(ui, clips);
        self.clip_images.retain(|file, _| {
            clips.iter().any(|item|
            matches!(&item.content, Entry::Image { file: current, .. } if current == file))
        });
        let mut counts = [0; 6];
        counts[0] = clips.len();
        for clip in clips.iter() {
            counts[clip.content.category() as usize] += 1;
            if clip.shelved {
                counts[Category::Shelf as usize] += 1;
            }
        }
        let (toolbar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.), Sense::hover());
        let mut x = toolbar.left();
        for category in Category::ALL {
            let title = format!("{} {}", category.label(), counts[category as usize]);
            let width = ui
                .painter()
                .layout_no_wrap(title.clone(), FontId::proportional(12.), p.text)
                .size()
                .x
                + 22.;
            let rect = Rect::from_min_size(pos2(x, toolbar.top() + 2.), vec2(width, 30.));
            let response = ui.interact(
                rect,
                ui.id().with(("clipboard-category", category)),
                Sense::click(),
            );
            let active = self.clip_category == category;
            let highlight =
                ui.ctx()
                    .animate_bool_with_time(response.id.with("active"), active, 0.12);
            if highlight > 0. {
                ui.painter()
                    .rect_filled(rect, 15, p.pill.gamma_multiply(highlight));
            } else if response.hovered() {
                ui.painter().rect_filled(rect, 15, p.hover);
            }
            paint_text(
                ui,
                rect.center(),
                Align2::CENTER_CENTER,
                title,
                12.,
                if active { p.text } else { p.secondary },
            );
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::SelectableLabel,
                    ui.is_enabled(),
                    active,
                    category.label(),
                )
            });
            if response.clicked() {
                self.clip_category = category;
            }
            x += width + 4.;
        }
        let clear_rect =
            Rect::from_center_size(toolbar.right_center() - vec2(26., 0.), vec2(52., 30.));
        let clear = ui
            .interact(clear_rect, ui.id().with("clipboard-clear"), Sense::click())
            .on_hover_text(if self.clip_category == Category::Shelf {
                "清空置物架的未置顶记录，保留原文件"
            } else {
                "清空未置顶的剪贴板历史，保留置物和置顶项"
            });
        if clear.hovered() {
            ui.painter().rect_filled(clear_rect, 15, p.hover);
        }
        paint_text(
            ui,
            clear_rect.center(),
            Align2::CENTER_CENTER,
            "清空",
            12.,
            p.secondary,
        );
        if clear.clicked() {
            if self.clip_category == Category::Shelf {
                clipboard::clear_shelf();
            } else {
                clipboard::clear();
            }
            *clips = clipboard::read();
            self.copied_clip = None;
            self.clip_images.clear();
        }
        ui.add_space(8.);
        let filtered: Vec<_> = clips
            .iter()
            .filter(|clip| self.clip_category.matches_item(clip))
            .collect();
        if filtered.is_empty() {
            let area = ui.available_rect_before_wrap();
            let center = area.center();
            glyph(ui, center - vec2(0., 17.), '\u{e77f}', 24., p.subtle);
            paint_text(
                ui,
                center + vec2(0., 20.),
                Align2::CENTER_CENTER,
                if self.clip_category == Category::Shelf {
                    "拖入文件、媒体或文本，放到岛上"
                } else if clips.is_empty() {
                    "复制内容后会显示在这里"
                } else {
                    "这个分类暂无记录"
                },
                12.,
                p.secondary,
            );
            return;
        }
        if self
            .copied_clip
            .is_some_and(|(_, until)| Instant::now() >= until)
        {
            self.copied_clip = None;
        }
        let mut edit = None;
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt(("clipboard-items", self.clip_category))
            .auto_shrink([false, false]);
        if self.clip_scroll_top {
            scroll = scroll.vertical_scroll_offset(0.);
            self.clip_scroll_top = false;
        }
        scroll.show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(12., 12.);
            let width = ((ui.available_width() - 12.) / 2.).max(1.);
            for entries in filtered.chunks(2) {
                ui.horizontal(|ui| {
                    for clip in entries {
                        let (rect, response) =
                            ui.allocate_exact_size(vec2(width, 196.), Sense::click());
                        let copied = self.copied_clip.is_some_and(|(id, _)| id == clip.id);
                        ui.painter().rect_filled(
                            rect.shrink(1.),
                            18,
                            if copied {
                                p.pill
                            } else if response.hovered() {
                                p.hover
                            } else {
                                p.card
                            },
                        );
                        let body = Rect::from_min_max(
                            rect.min + vec2(14., 14.),
                            rect.max - vec2(14., 35.),
                        );
                        let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(body));
                        if copied {
                            paint_text(
                                ui,
                                body.center(),
                                Align2::CENTER_CENTER,
                                "已复制",
                                14.,
                                p.text,
                            );
                        } else {
                            match &clip.content {
                                Entry::Text(text) => {
                                    let preview: String = text.chars().take(800).collect();
                                    let start = if clip.content.category() == Category::Links {
                                        glyph(
                                            ui,
                                            body.min + vec2(9., 10.),
                                            '\u{e71b}',
                                            16.,
                                            p.secondary,
                                        );
                                        paint_text(
                                            ui,
                                            body.min + vec2(25., 10.),
                                            Align2::LEFT_CENTER,
                                            "链接",
                                            11.,
                                            p.secondary,
                                        );
                                        body.min + vec2(0., 32.)
                                    } else {
                                        body.min
                                    };
                                    let galley = painter.layout(
                                        preview,
                                        FontId::proportional(12.5),
                                        p.text,
                                        body.width(),
                                    );
                                    painter.galley(start, galley, p.text);
                                }
                                Entry::Image {
                                    file,
                                    width,
                                    height,
                                } => {
                                    let texture =
                                        self.clip_images.entry(file.clone()).or_insert_with(|| {
                                            let image = image::open(clipboard::image_path(file)?)
                                                .ok()?
                                                .thumbnail(480, 480)
                                                .to_rgba8();
                                            let (w, h) = image.dimensions();
                                            let image = egui::ColorImage::from_rgba_unmultiplied(
                                                [w as usize, h as usize],
                                                image.as_raw(),
                                            );
                                            Some(ui.ctx().load_texture(
                                                file,
                                                image,
                                                egui::TextureOptions::LINEAR,
                                            ))
                                        });
                                    if let Some(texture) = texture {
                                        let size =
                                            vec2((*width).max(1) as f32, (*height).max(1) as f32);
                                        let scale = (body.width() / size.x)
                                            .min(body.height() / size.y)
                                            .min(1.);
                                        painter.image(
                                            texture.id(),
                                            Rect::from_center_size(body.center(), size * scale),
                                            Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                                            Color32::WHITE,
                                        );
                                    } else {
                                        paint_text(
                                            ui,
                                            body.center(),
                                            Align2::CENTER_CENTER,
                                            "图片暂不可用",
                                            12.,
                                            p.secondary,
                                        );
                                    }
                                }
                                Entry::Files(paths) => {
                                    self.clip_file_previews.paint(
                                        ui,
                                        body,
                                        paths,
                                        clip.content.category() == Category::Media,
                                        p,
                                    );
                                }
                            }
                        }
                        let footer = rect.bottom() - 17.;
                        paint_text(
                            ui,
                            pos2(rect.left() + 14., footer),
                            Align2::LEFT_CENTER,
                            format!(
                                "{}  ·  {}{}",
                                clip.time,
                                if clip.shelved { "置物 · " } else { "" },
                                clip.content.category().label()
                            ),
                            10.5,
                            p.subtle,
                        );
                        let mut control = false;
                        let is_link = clip.content.category() == Category::Links;
                        if is_link || clip.pinned || ui.rect_contains_pointer(rect) {
                            ui.push_id(clip.id, |ui| {
                                if let Entry::Text(text) = &clip.content {
                                    if is_link {
                                        let mut links = text.split_whitespace();
                                        let target = links.next().and_then(clipboard::link_target);
                                        let hint = if links.next().is_some() {
                                            "打开第一个链接"
                                        } else {
                                            "打开链接"
                                        };
                                        let open = icon(
                                            ui,
                                            pos2(rect.right() - 89., footer),
                                            '\u{e8a7}',
                                            12.,
                                            hint,
                                            p,
                                        );
                                        control |= open.hovered();
                                        if open.clicked() {
                                            if let Some(target) = target {
                                                native::open(target);
                                            }
                                        }
                                    }
                                }
                                let pin = icon(
                                    ui,
                                    pos2(rect.right() - 55., footer),
                                    if clip.pinned { '\u{e77a}' } else { '\u{e718}' },
                                    12.,
                                    if clip.pinned {
                                        "取消置顶"
                                    } else {
                                        "置顶"
                                    },
                                    p,
                                );
                                let delete = icon(
                                    ui,
                                    pos2(rect.right() - 21., footer),
                                    '\u{e74d}',
                                    12.,
                                    "删除记录（保留原文件）",
                                    p,
                                );
                                control |= pin.hovered() || delete.hovered();
                                if pin.clicked() {
                                    edit = Some((clip.id, Some(!clip.pinned)));
                                }
                                if delete.clicked() {
                                    edit = Some((clip.id, None));
                                }
                            });
                        }
                        if response.clicked() && !control && clipboard::copy(&clip.content) {
                            let duration = Duration::from_millis(900);
                            self.copied_clip = Some((clip.id, Instant::now() + duration));
                            ui.ctx().request_repaint_after(duration);
                        }
                        if let Entry::Files(paths) = &clip.content {
                            response.on_hover_text(
                                paths
                                    .iter()
                                    .take(8)
                                    .map(|path| path.display().to_string())
                                    .collect::<Vec<_>>()
                                    .join("\n"),
                            );
                        }
                    }
                });
            }
        });
        if let Some((id, pinned)) = edit {
            if let Some(pinned) = pinned {
                clipboard::pin(id, pinned);
            } else {
                clipboard::remove(id);
            }
            *clips = clipboard::read();
            self.clip_images.clear();
        }
    }
}
