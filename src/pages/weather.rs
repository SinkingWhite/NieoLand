use super::{glyph, label, paint_text, ready, run};
use crate::{
    pet, services,
    settings::{City, Settings, WeatherSettings},
    theme::Palette,
    weather_locations,
};
use egui::{self, pos2, vec2, Align2, Color32, Rect, Sense, Stroke, Ui};
use services::Weather;
use std::{
    collections::HashMap,
    sync::mpsc::Receiver,
    time::{Duration, Instant},
};

#[derive(Default)]
pub(super) struct Panel {
    key: String,
    current: Option<Weather>,
    cache: HashMap<String, Weather>,
    pending: Option<Receiver<Option<Weather>>>,
    requested: bool,
    failed: bool,
    transition: Option<Roll>,
    has_displayed: bool,
    picker: bool,
    selection: (usize, usize, Option<usize>),
    pet: pet::Pet,
}

struct Roll {
    weather: Option<Weather>,
    loading: bool,
    failed: bool,
    started: Instant,
}

impl Panel {
    pub fn invalidate(&mut self) {
        self.key.clear();
        self.pending = None;
        self.picker = false;
    }

    pub fn show(&mut self, ui: &mut Ui, p: Palette, settings: &mut Settings) -> bool {
        let key = services::weather_cache_key(&settings.weather);
        if self.key != key {
            if remember_location(&mut settings.weather) {
                settings.save();
            }
            self.key = key.clone();
            self.pending = None;
            let weather = self
                .cache
                .get(&key)
                .cloned()
                .or_else(|| services::cached_forecast(&settings.weather));
            self.replace_current(weather, true);
            self.requested = false;
            self.failed = false;
        }
        if let Some(result) = ready(&mut self.pending) {
            self.failed = result.is_none();
            if let Some(weather) = result {
                self.requested = false;
                self.cache.insert(self.key.clone(), weather.clone());
                let reveal = self.current.is_none();
                self.replace_current(Some(weather), reveal);
            }
        }
        if self.pending.is_none()
            && !self.requested
            && !self.current.as_ref().is_some_and(Weather::is_fresh)
        {
            self.fetch(ui, settings);
        }

        let (header, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
        let refresh = Rect::from_min_max(header.right_top() - vec2(32.0, 0.0), header.max);
        let location_changed = self.location_menu(ui, header, p, settings);
        let response = ui.interact(refresh, ui.id().with("refresh-weather"), Sense::click());
        if response.hovered() {
            ui.painter().rect_filled(refresh, 9.0, p.hover);
        }
        glyph(ui, refresh.center(), '\u{e72c}', 15.0, p.secondary);
        if response.on_hover_text("刷新天气").clicked() && self.pending.is_none() {
            self.fetch(ui, settings);
        }
        if let Some(weather) = &self.current {
            let advice_rect = Rect::from_min_max(
                pos2(
                    (refresh.left() - 250.0).max(header.left() + 280.0),
                    header.top(),
                ),
                refresh.left_bottom() - vec2(8.0, 0.0),
            );
            ui.painter()
                .with_clip_rect(ui.clip_rect().intersect(advice_rect))
                .text(
                    advice_rect.right_center(),
                    Align2::RIGHT_CENTER,
                    format!("今日建议：{}", today_advice(weather)),
                    egui::FontId::proportional(12.0),
                    p.secondary,
                );
        }

        let body = ui.available_rect_before_wrap();
        if self.picker {
            return self.pick_location(ui, body, p, settings) || location_changed;
        }
        let progress = self.transition.as_ref().map_or(1.0, |roll| {
            (roll.started.elapsed().as_secs_f32() / 0.36).min(1.0)
        });
        let eased = progress * progress * (3.0 - 2.0 * progress);
        if progress < 1.0 {
            if let Some(roll) = &self.transition {
                ui.scope(|ui| {
                    ui.set_clip_rect(ui.clip_rect().intersect(body));
                    ui.set_opacity(1.0 - eased);
                    content(
                        ui,
                        body.translate(vec2(0.0, -52.0 * eased)),
                        roll.weather.as_ref(),
                        p,
                        roll.loading,
                        roll.failed,
                        &mut self.pet,
                    );
                });
            }
            ui.ctx().request_repaint();
        } else {
            self.transition = None;
        }
        ui.scope(|ui| {
            ui.set_clip_rect(ui.clip_rect().intersect(body));
            ui.set_opacity(eased);
            content(
                ui,
                body.translate(vec2(0.0, 52.0 * (1.0 - eased))),
                self.current.as_ref(),
                p,
                self.pending.is_some(),
                self.failed,
                &mut self.pet,
            );
        });
        self.has_displayed = true;
        ui.ctx().request_repaint_after(Duration::from_secs(60));
        location_changed
    }

    fn replace_current(&mut self, weather: Option<Weather>, scroll: bool) {
        if scroll {
            self.transition = if self.has_displayed && (self.current.is_some() || weather.is_some())
            {
                Some(Roll {
                    weather: self.current.take(),
                    loading: self.pending.is_some(),
                    failed: self.failed,
                    started: Instant::now(),
                })
            } else {
                None
            };
        }
        self.current = weather;
    }

    fn fetch(&mut self, ui: &Ui, settings: &Settings) {
        let location = settings.weather.clone();
        self.pending = Some(run(ui, move || services::refresh_forecast(location)));
        self.requested = true;
        self.failed = false;
    }

    fn location_menu(
        &mut self,
        ui: &mut Ui,
        header: Rect,
        p: Palette,
        settings: &mut Settings,
    ) -> bool {
        let title = location_text(&settings.weather.city, &settings.weather.district);
        let text_width = ui.fonts(|fonts| {
            fonts
                .layout_no_wrap(title.clone(), egui::FontId::proportional(13.0), p.text)
                .size()
                .x
        });
        let width = (text_width + 36.0).clamp(104.0, 270.0);
        let rect = Rect::from_min_size(header.min, vec2(width, 30.0));
        let response = ui.interact(rect, ui.id().with("weather-location-menu"), Sense::click());
        let popup = response.id.with("saved-locations");
        let open = ui.memory(|memory| memory.is_popup_open(popup));
        if response.hovered() || open {
            ui.painter().rect_filled(rect, 9.0, p.hover);
        }
        let text_rect = Rect::from_min_max(rect.min + vec2(10.0, 0.0), rect.max - vec2(26.0, 0.0));
        ui.painter()
            .with_clip_rect(ui.clip_rect().intersect(text_rect))
            .text(
                text_rect.left_center(),
                Align2::LEFT_CENTER,
                &title,
                egui::FontId::proportional(13.0),
                p.text,
            );
        glyph(
            ui,
            rect.right_center() - vec2(12.0, 0.0),
            '\u{e70d}',
            10.0,
            p.secondary,
        );
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), "已保存地点")
        });
        if response.clicked() {
            ui.memory_mut(|memory| memory.toggle_popup(popup));
        }
        let mut selected = None;
        let mut add = false;
        let current = normalize_location(current_location(&settings.weather));
        let mut anchor = response.clone();
        anchor.rect = Rect::from_min_size(rect.min, vec2(width.max(232.0), rect.height()));
        ui.scope(|ui| {
            super::menu::style(ui, p);
            egui::popup_below_widget(
                ui,
                popup,
                &anchor,
                egui::PopupCloseBehavior::CloseOnClickOutside,
                |ui| {
                    super::menu::animate(ui);
                    ui.set_width(220.0);
                    egui::ScrollArea::vertical()
                        .id_salt("saved-weather-locations")
                        .max_height(150.0)
                        .show(ui, |ui| {
                            for (index, city) in settings.weather.cities.iter().enumerate() {
                                let active = location_identity(city) == location_identity(&current);
                                if super::menu::item(
                                    ui,
                                    ("saved-location", index),
                                    &location_text(&city.name, &city.district),
                                    active,
                                    p,
                                ) {
                                    selected = Some(index);
                                }
                            }
                        });
                    ui.separator();
                    add = super::menu::item(ui, "add-weather-location", "新增地点", false, p);
                },
            );
        });
        if selected.is_some() || add {
            ui.memory_mut(|memory| memory.close_popup());
        }
        if let Some(index) = selected {
            let city = settings.weather.cities[index].clone();
            if location_identity(&city) == location_identity(&current) {
                self.picker = false;
                return false;
            }
            settings.weather.city = city.name;
            settings.weather.province = city.province;
            settings.weather.district = city.district;
            settings.weather.lat = city.lat;
            settings.weather.lon = city.lon;
            self.picker = false;
            return true;
        }
        if add {
            self.picker = true;
            self.selection =
                weather_locations::selection(&settings.weather).unwrap_or((0, 0, None));
        }
        false
    }

    fn pick_location(
        &mut self,
        ui: &mut Ui,
        body: Rect,
        p: Palette,
        settings: &mut Settings,
    ) -> bool {
        let provinces = weather_locations::provinces();
        ui.painter().rect_filled(body, 16.0, p.card);
        let lists = Rect::from_min_max(body.min + vec2(12.0, 10.0), body.max - vec2(12.0, 56.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(lists), |ui| {
            ui.columns(3, |columns| {
                for (index, title) in ["省份", "城市", "区县"].iter().enumerate() {
                    columns[index].label(label(*title, 11.5, p.secondary));
                }
                egui::ScrollArea::vertical()
                    .id_salt("weather-provinces")
                    .max_height(lists.height() - 24.0)
                    .auto_shrink([false, false])
                    .show(&mut columns[0], |ui| {
                        for (index, province) in provinces.iter().enumerate() {
                            if row(
                                ui,
                                ("province", index),
                                &province.name,
                                self.selection.0 == index,
                                p,
                            ) {
                                self.selection = (index, 0, None);
                            }
                        }
                    });
                let province = &provinces[self.selection.0];
                egui::ScrollArea::vertical()
                    .id_salt(("weather-cities", self.selection.0))
                    .max_height(lists.height() - 24.0)
                    .auto_shrink([false, false])
                    .show(&mut columns[1], |ui| {
                        for (index, city) in province.children.iter().enumerate() {
                            if row(
                                ui,
                                ("city", self.selection.0, index),
                                &city.name,
                                self.selection.1 == index,
                                p,
                            ) {
                                self.selection.1 = index;
                                self.selection.2 = None;
                            }
                        }
                    });
                let city = &province.children[self.selection.1];
                egui::ScrollArea::vertical()
                    .id_salt(("weather-districts", self.selection.0, self.selection.1))
                    .max_height(lists.height() - 24.0)
                    .auto_shrink([false, false])
                    .show(&mut columns[2], |ui| {
                        if row(
                            ui,
                            ("whole-city", self.selection.0, self.selection.1),
                            "全市",
                            self.selection.2.is_none(),
                            p,
                        ) {
                            self.selection.2 = None;
                        }
                        for (index, district) in city.children.iter().enumerate() {
                            if row(
                                ui,
                                ("district", self.selection.0, self.selection.1, index),
                                &district.name,
                                self.selection.2 == Some(index),
                                p,
                            ) {
                                self.selection.2 = Some(index);
                            }
                        }
                    });
            });
        });
        let province = &provinces[self.selection.0];
        let city = &province.children[self.selection.1];
        let district = self.selection.2.map(|index| &city.children[index]);
        let confirm =
            Rect::from_min_size(body.right_bottom() - vec2(104.0, 44.0), vec2(92.0, 32.0));
        let cancel = Rect::from_min_size(confirm.left_top() - vec2(72.0, 0.0), vec2(64.0, 32.0));
        let caption = format!(
            "{} / {} / {}",
            province.name,
            city.name,
            district.map_or("全市", |district| district.name.as_str())
        );
        ui.put(
            Rect::from_min_max(
                pos2(body.left() + 14.0, cancel.top()),
                cancel.left_bottom() - vec2(8.0, 0.0),
            ),
            egui::Label::new(label(caption, 11.5, p.secondary)).truncate(),
        );
        if button(ui, cancel, "取消", false, p)
            || ui.input(|input| input.key_pressed(egui::Key::Escape))
        {
            self.picker = false;
        }
        if button(ui, confirm, "保存并使用", true, p) {
            settings.weather.province.clone_from(&province.name);
            settings.weather.city.clone_from(&city.name);
            settings.weather.district =
                district.map_or_else(String::new, |district| district.name.clone());
            let center = district.map_or(city.center, |district| district.center);
            settings.weather.lat = center.map(|center| center[0]);
            settings.weather.lon = center.map(|center| center[1]);
            remember_location(&mut settings.weather);
            settings.save();
            self.picker = false;
            ui.ctx().request_repaint();
            return true;
        }
        false
    }
}

fn location_text(city: &str, district: &str) -> String {
    if district.is_empty() || district == city {
        city.to_owned()
    } else {
        format!("{city} · {district}")
    }
}

fn current_location(weather: &WeatherSettings) -> City {
    City {
        name: weather.city.clone(),
        province: weather.province.clone(),
        district: weather.district.clone(),
        lat: weather.lat,
        lon: weather.lon,
    }
}

fn normalize_location(mut city: City) -> City {
    let mut weather = WeatherSettings::default();
    weather.province.clone_from(&city.province);
    weather.city.clone_from(&city.name);
    weather.district.clone_from(&city.district);
    if let Some((province, selected, _)) = weather_locations::selection(&weather) {
        let province = &weather_locations::provinces()[province];
        city.province.clone_from(&province.name);
        city.name.clone_from(&province.children[selected].name);
        if city.lat.is_none() && city.lon.is_none() {
            let center = weather_locations::coordinates(&weather);
            city.lat = center.map(|center| center[0]);
            city.lon = center.map(|center| center[1]);
        }
    }
    city
}

fn location_identity(city: &City) -> (&str, &str, &str) {
    (
        &city.province,
        weather_locations::city_name(&city.name),
        if city.district == city.name {
            ""
        } else {
            &city.district
        },
    )
}

fn remember_location(weather: &mut WeatherSettings) -> bool {
    let current = normalize_location(current_location(weather));
    let mut cities: Vec<City> = Vec::new();
    for city in weather
        .cities
        .iter()
        .cloned()
        .map(normalize_location)
        .chain(std::iter::once(current))
    {
        if let Some(existing) = cities
            .iter_mut()
            .find(|existing| location_identity(existing) == location_identity(&city))
        {
            *existing = city;
        } else if !city.name.trim().is_empty() {
            cities.push(city);
        }
    }
    if cities == weather.cities {
        return false;
    }
    weather.cities = cities;
    true
}

fn row(ui: &mut Ui, id: impl std::hash::Hash, text: &str, selected: bool, p: Palette) -> bool {
    ui.push_id(id, |ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 29.0), Sense::hover());
        button(ui, rect, text, selected, p)
    })
    .inner
}

fn button(ui: &mut Ui, rect: Rect, text: &str, selected: bool, p: Palette) -> bool {
    let response = ui.interact(rect, ui.id().with(text), Sense::click());
    if selected || response.hovered() {
        ui.painter()
            .rect_filled(rect, 9.0, if selected { p.pill } else { p.hover });
    }
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.shrink(0.5),
            9.0,
            Stroke::new(1.0, p.accent),
            egui::StrokeKind::Inside,
        );
    }
    let text_rect = rect.shrink2(vec2(8.0, 0.0));
    ui.painter()
        .with_clip_rect(ui.clip_rect().intersect(text_rect))
        .text(
            text_rect.left_center(),
            Align2::LEFT_CENTER,
            text,
            egui::FontId::proportional(12.0),
            if selected { p.selected } else { p.text },
        );
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            ui.is_enabled(),
            selected,
            text,
        )
    });
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(text)
        .clicked()
}

fn today_advice(weather: &Weather) -> &'static str {
    let current = &weather.current;
    let codes = [
        current.weather_code,
        weather
            .daily
            .weather_code
            .first()
            .copied()
            .flatten()
            .unwrap_or(current.weather_code),
    ];
    if codes.iter().any(|code| matches!(code, 95..=99)) {
        "雷雨天气，尽量留在室内"
    } else if codes.iter().any(|code| matches!(code, 56 | 57 | 66 | 67)) {
        "冻雨路滑，注意保暖防滑"
    } else if codes.iter().any(|code| matches!(code, 71..=77 | 85 | 86)) {
        "雨雪路滑，出行注意保暖"
    } else if codes.iter().any(|code| matches!(code, 51..=67 | 80..=82)) {
        "出门带伞，留意湿滑路面"
    } else if current.wind_speed_10m >= 39.0 {
        "风力较强，外出注意安全"
    } else if codes.iter().any(|code| matches!(code, 45 | 48)) {
        "雾天能见度低，出行慢行"
    } else if current.apparent_temperature >= 33.0
        || weather
            .daily
            .temperature_2m_max
            .first()
            .copied()
            .flatten()
            .is_some_and(|high| high >= 35.0)
    {
        "天气炎热，注意补水防晒"
    } else if current.apparent_temperature <= 5.0 {
        "天气寒冷，外出注意保暖"
    } else if weather
        .daily
        .temperature_2m_min
        .first()
        .copied()
        .flatten()
        .zip(weather.daily.temperature_2m_max.first().copied().flatten())
        .is_some_and(|(low, high)| high - low >= 10.0)
    {
        "早晚温差大，建议备件外套"
    } else if current.apparent_temperature < 18.0 {
        "体感偏凉，外出加件薄衣"
    } else if codes.contains(&0) {
        "晴朗适宜出门，记得防晒"
    } else {
        "天气舒适，适合外出走走"
    }
}

fn content(
    ui: &mut Ui,
    body: Rect,
    weather: Option<&Weather>,
    p: Palette,
    loading: bool,
    failed: bool,
    pet: &mut pet::Pet,
) {
    if let Some(weather) = weather {
        forecast(ui, body, weather, p, loading, failed);
    } else {
        pet.paint(
            ui,
            body.center() - vec2(0.0, 18.0),
            2.8,
            p.text,
            p.accent,
            p.text == Color32::WHITE,
            0.0,
        );
        paint_text(
            ui,
            body.center() + vec2(0.0, 66.0),
            Align2::CENTER_CENTER,
            if failed {
                "暂时无法获取天气，点击右上角重试"
            } else {
                "正在获取天气…"
            },
            12.0,
            p.secondary,
        );
    }
}

fn forecast(ui: &Ui, body: Rect, w: &Weather, p: Palette, loading: bool, failed: bool) {
    let upper = Rect::from_min_size(body.min, vec2(body.width(), 142.0));
    let (description, symbol) = services::weather_label(w.current.weather_code);
    glyph(ui, upper.min + vec2(28.0, 32.0), symbol, 42.0, p.text);
    paint_text(
        ui,
        upper.min + vec2(62.0, 32.0),
        Align2::LEFT_CENTER,
        format!("{:.0}°", w.current.temperature_2m),
        44.0,
        p.text,
    );
    paint_text(
        ui,
        upper.min + vec2(4.0, 78.0),
        Align2::LEFT_CENTER,
        description,
        15.0,
        p.text,
    );
    let range = w
        .daily
        .temperature_2m_min
        .first()
        .copied()
        .flatten()
        .zip(w.daily.temperature_2m_max.first().copied().flatten());
    paint_text(
        ui,
        upper.min + vec2(4.0, 102.0),
        Align2::LEFT_CENTER,
        range.map_or("温度暂无".into(), |(lo, hi)| {
            format!("最低 {lo:.0}°   最高 {hi:.0}°")
        }),
        12.0,
        p.secondary,
    );
    let status = if failed {
        "更新失败 · 显示上次天气"
    } else if loading {
        "更新中 · 显示上次天气"
    } else if !w.is_fresh() {
        "显示上次天气"
    } else {
        ""
    };
    if !status.is_empty() {
        paint_text(
            ui,
            upper.min + vec2(4.0, 127.0),
            Align2::LEFT_CENTER,
            status,
            10.5,
            p.secondary,
        );
    }
    let lows = &w.daily.temperature_2m_min;
    let highs = &w.daily.temperature_2m_max;
    let min = lows
        .iter()
        .flatten()
        .copied()
        .reduce(f32::min)
        .unwrap_or(0.0);
    let max = highs
        .iter()
        .flatten()
        .copied()
        .reduce(f32::max)
        .unwrap_or(0.0);
    let span = (max - min).max(1.0);
    for (index, day) in w.daily.time.iter().take(5).enumerate() {
        let origin = pos2(
            upper.right() - 252.0,
            upper.top() + 16.0 + 25.0 * index as f32,
        );
        paint_text(
            ui,
            origin,
            Align2::LEFT_CENTER,
            if index == 0 {
                "今天"
            } else {
                day.get(5..).unwrap_or(day)
            },
            12.0,
            p.text,
        );
        if let Some(code) = w.daily.weather_code.get(index).copied().flatten() {
            glyph(
                ui,
                origin + vec2(58.0, 0.0),
                services::weather_label(code).1,
                16.0,
                p.text,
            );
        }
        let lo = lows.get(index).copied().flatten();
        let hi = highs.get(index).copied().flatten();
        let temperature =
            |value: Option<f32>| value.map_or("--°".into(), |value| format!("{value:.0}°"));
        paint_text(
            ui,
            origin + vec2(106.0, 0.0),
            Align2::RIGHT_CENTER,
            temperature(lo),
            11.5,
            p.secondary,
        );
        paint_text(
            ui,
            origin + vec2(248.0, 0.0),
            Align2::RIGHT_CENTER,
            temperature(hi),
            11.5,
            p.text,
        );
        let track = Rect::from_center_size(origin + vec2(166.0, 0.0), vec2(96.0, 5.0));
        ui.painter().rect_filled(track, 3.0, p.track);
        if let Some((lo, hi)) = lo.zip(hi) {
            let x =
                |value: f32| track.left() + track.width() * ((value - min) / span).clamp(0.0, 1.0);
            let start = x(lo);
            let end = x(hi).max(start + 3.0).min(track.right());
            let range = Rect::from_min_max(pos2(start, track.top()), pos2(end, track.bottom()));
            let mut mesh = egui::Mesh::default();
            let cold = Color32::from_rgb(110, 190, 225);
            let warm = Color32::from_rgb(245, 188, 92);
            mesh.colored_vertex(range.left_top(), cold);
            mesh.colored_vertex(range.right_top(), warm);
            mesh.colored_vertex(range.right_bottom(), warm);
            mesh.colored_vertex(range.left_bottom(), cold);
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(0, 2, 3);
            ui.painter().add(egui::Shape::mesh(mesh));
        }
    }
    let facts_y = body.top() + 164.0;
    for (index, (name, value)) in [
        ("体感", format!("{:.0}°", w.current.apparent_temperature)),
        ("湿度", format!("{:.0}%", w.current.relative_humidity_2m)),
        ("风速", format!("{:.1} m/s", w.current.wind_speed_10m / 3.6)),
    ]
    .into_iter()
    .enumerate()
    {
        let column = body.width() / 3.0;
        let origin = pos2(body.left() + column * index as f32 + 6.0, facts_y);
        paint_text(ui, origin, Align2::LEFT_CENTER, name, 11.5, p.secondary);
        paint_text(
            ui,
            origin + vec2(48.0, 0.0),
            Align2::LEFT_CENTER,
            value,
            12.5,
            p.text,
        );
    }
    let hour_y = (body.bottom() - 62.0).max(facts_y + 38.0);
    let current_hour = w.current.time.get(..13).unwrap_or("");
    for (column, (index, hour)) in w
        .hourly
        .time
        .iter()
        .enumerate()
        .skip_while(|(_, time)| time.get(..13).unwrap_or("") < current_hour)
        .take(8)
        .enumerate()
    {
        let origin = pos2(
            body.left() + (column as f32 + 0.5) * body.width() / 8.0,
            hour_y,
        );
        paint_text(
            ui,
            origin,
            Align2::CENTER_CENTER,
            hour.get(11..13)
                .map_or("--".into(), |hour| format!("{hour}时")),
            11.0,
            p.secondary,
        );
        if let Some(code) = w.hourly.weather_code.get(index).copied().flatten() {
            glyph(
                ui,
                origin + vec2(0.0, 24.0),
                services::weather_label(code).1,
                20.0,
                p.text,
            );
        }
        paint_text(
            ui,
            origin + vec2(0.0, 48.0),
            Align2::CENTER_CENTER,
            w.hourly
                .temperature_2m
                .get(index)
                .copied()
                .flatten()
                .map_or("--°".into(), |value| format!("{value:.0}°")),
            12.5,
            p.text,
        );
    }
}

#[cfg(test)]
// Fixtures are mutated step by step to exercise state transitions.
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;

    fn id_clash(shape: &egui::Shape) -> bool {
        match shape {
            egui::Shape::Text(text) => text.galley.text().contains("use of widget ID"),
            egui::Shape::Vec(shapes) => shapes.iter().any(id_clash),
            _ => false,
        }
    }

    #[test]
    fn municipality_picker_has_no_duplicate_widget_ids() {
        for name in ["上海市", "北京市", "天津市", "重庆市"] {
            let context = egui::Context::default();
            context.options_mut(|options| options.warn_on_id_clash = true);
            let mut settings = Settings::default();
            settings.weather.province = name.into();
            settings.weather.city = weather_locations::provinces()
                .iter()
                .find(|province| province.name == name)
                .unwrap()
                .children[0]
                .name
                .clone();
            let mut panel = Panel::default();
            panel.selection = weather_locations::selection(&settings.weather).unwrap();
            let output = context.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(640.0, 320.0))),
                    ..Default::default()
                },
                |context| {
                    egui::CentralPanel::default().show(context, |ui| {
                        let body = ui.available_rect_before_wrap();
                        panel.pick_location(ui, body, Palette::new("dark"), &mut settings);
                    });
                },
            );
            assert!(
                !output.shapes.iter().any(|shape| id_clash(&shape.shape)),
                "duplicate widget ID for {name}"
            );
        }
    }

    #[test]
    fn legacy_saved_cities_survive_adding_current_location() {
        let mut weather = WeatherSettings::default();
        weather.province = "海南省".into();
        weather.city = "琼海市".into();
        weather.district = "琼海市".into();
        weather.lat = Some(19.26);
        weather.lon = Some(110.47);
        weather.cities = serde_json::from_str(
            r#"[
            {"name":"琼海","lat":null,"lon":null},
            {"name":"海口","lat":null,"lon":null}
        ]"#,
        )
        .unwrap();
        assert!(remember_location(&mut weather));
        assert_eq!(weather.cities.len(), 2);
        assert_eq!(weather.cities[0].name, "琼海市");
        assert_eq!(weather.cities[0].district, "琼海市");
        assert_eq!(weather.cities[0].lat, Some(19.26));
        assert_eq!(weather.cities[1].name, "海口市");
        assert!(!remember_location(&mut weather));
        assert_eq!(location_text(&weather.city, &weather.district), "琼海市");
    }

    #[test]
    fn saved_districts_in_the_same_city_remain_distinct_after_reload() {
        let mut weather = WeatherSettings::default();
        weather.province = "浙江省".into();
        weather.city = "杭州市".into();
        weather.district = "西湖区".into();
        remember_location(&mut weather);
        weather.district = "滨江区".into();
        remember_location(&mut weather);
        let restored: WeatherSettings =
            serde_json::from_slice(&serde_json::to_vec(&weather).unwrap()).unwrap();
        assert_eq!(restored.cities.len(), 2);
        assert_eq!(restored.cities[0].district, "西湖区");
        assert_eq!(restored.cities[1].district, "滨江区");
        assert_ne!(restored.cities[0].lat, restored.cities[1].lat);
    }
}
