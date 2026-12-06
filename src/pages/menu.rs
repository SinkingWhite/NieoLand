use crate::theme::{rgba, Palette};
use egui::{vec2, Color32, FontId, Sense, Stroke, Ui};

pub(super) const WIDTH: f32 = 224.0;
const OPEN_SECONDS: f32 = 0.16;

pub(super) fn animate(ui: &Ui) {
    let ctx = ui.ctx();
    let layer = ui.layer_id();
    let now = ui.input(|i| i.time);
    let visible = ctx.memory(|m| m.areas().visible_last_frame(&layer));
    let start = if visible {
        egui::containers::AreaState::load(ctx, layer.id)
            .and_then(|state| state.last_became_visible_at)
            .unwrap_or(now)
    } else {
        now
    };
    let t = ((now - start) as f32 / OPEN_SECONDS).clamp(0., 1.);
    let remaining = (1. - t).powi(3);
    ctx.set_transform_layer(
        layer,
        egui::emath::TSTransform::from_translation(vec2(0., -6. * remaining)),
    );
    if t < 1. {
        ctx.request_repaint();
    }
}

pub(super) struct Colors {
    background: Color32,
    text: Color32,
    pub secondary: Color32,
    hover: Color32,
    selected: Color32,
    border: Color32,
}

pub(super) fn colors(p: Palette) -> Colors {
    if p.custom {
        Colors {
            background: if p.dark {
                rgba(16, 20, 26, 246)
            } else {
                rgba(248, 249, 252, 246)
            },
            text: p.text,
            secondary: p.secondary,
            hover: p.button_hover,
            selected: p.pill,
            border: p.rim,
        }
    } else if p.dark {
        Colors {
            background: rgba(0, 0, 0, 196),
            text: Color32::WHITE,
            secondary: Color32::from_gray(184),
            hover: rgba(255, 255, 255, 22),
            selected: rgba(255, 255, 255, 42),
            border: rgba(255, 255, 255, 48),
        }
    } else {
        Colors {
            background: rgba(255, 255, 255, 214),
            text: Color32::from_gray(24),
            secondary: Color32::from_gray(85),
            hover: rgba(0, 0, 0, 12),
            selected: rgba(0, 0, 0, 24),
            border: rgba(255, 255, 255, 192),
        }
    }
}

pub(super) fn style(ui: &mut Ui, p: Palette) {
    apply_style(ui.style_mut(), p);
}

pub(super) fn sync_context(ctx: &egui::Context, p: Palette) {
    ctx.style_mut(|style| {
        style.visuals = if p.dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        apply_style(style, p);
        style.visuals.override_text_color = Some(p.text);
        style.visuals.dark_mode = p.dark;
        style.visuals.extreme_bg_color = p.input;
        style.visuals.faint_bg_color = p.card;
        if p.custom {
            p.apply_widgets(&mut style.visuals);
            for widget in [
                &mut style.visuals.widgets.inactive,
                &mut style.visuals.widgets.hovered,
                &mut style.visuals.widgets.active,
                &mut style.visuals.widgets.open,
                &mut style.visuals.widgets.noninteractive,
            ] {
                widget.bg_stroke = Stroke::new(0.7, p.input_border);
            }
        }
    });
}

fn apply_style(style: &mut egui::Style, p: Palette) {
    // Area fades its entire frame and contents using this same duration.
    style.animation_time = OPEN_SECONDS;
    let colors = colors(p);
    let visuals = &mut style.visuals;
    visuals.window_fill = colors.background;
    visuals.window_stroke = Stroke::new(1.0, colors.border);
    visuals.menu_corner_radius = egui::CornerRadius::same(16);
    visuals.popup_shadow = egui::epaint::Shadow {
        offset: [0, 5],
        blur: 16,
        spread: 0,
        color: Color32::from_black_alpha(48),
    };
    visuals.selection.bg_fill = colors.selected;
    visuals.selection.stroke = Stroke::new(1.0, colors.text);
    style.spacing.menu_margin = egui::Margin::same(8);
    style.spacing.menu_width = WIDTH;
}

pub(super) fn item(
    ui: &mut Ui,
    id: impl std::hash::Hash,
    title: &str,
    selected: bool,
    p: Palette,
) -> bool {
    let colors = colors(p);
    ui.spacing_mut().item_spacing.y = 4.0;
    let (rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width().max(160.0), 32.0), Sense::hover());
    let response = ui.interact(rect, ui.id().with(id), Sense::click());
    if selected || response.hovered() || response.has_focus() {
        ui.painter().rect_filled(
            rect,
            10,
            if selected {
                colors.selected
            } else {
                colors.hover
            },
        );
    }
    let mut job = egui::text::LayoutJob::simple_singleline(
        title.into(),
        FontId::proportional(12.),
        colors.text,
    );
    job.wrap.max_width = (rect.width() - 24.).max(1.);
    job.wrap.max_rows = 1;
    let galley = ui.fonts(|f| f.layout_job(job));
    let pos = egui::pos2(rect.left() + 12., rect.center().y - galley.size().y / 2.);
    ui.painter().galley(pos, galley, colors.text);
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            ui.is_enabled(),
            selected,
            title,
        )
    });
    response
        .on_hover_text(title)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

pub(super) fn controls_style(ui: &mut Ui, p: Palette) {
    ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
    ui.spacing_mut().button_padding = egui::vec2(12.0, 6.0);
    ui.spacing_mut().interact_size.y = 30.0;
    let visuals = ui.visuals_mut();
    visuals.override_text_color = Some(p.text);
    p.apply_widgets(visuals);
    for widget in [
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
    ] {
        widget.bg_stroke = egui::Stroke::NONE;
        widget.corner_radius = 12.into();
        widget.expansion = 0.0;
    }
}
