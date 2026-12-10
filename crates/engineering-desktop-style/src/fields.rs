//! Semantic styling for editable controls while retaining their interaction.

use egui::{
    Button, Pos2, Response, RichText, Shape, Stroke, StrokeKind, TextEdit, Ui, Visuals, vec2,
};

use crate::theme::{FieldOutline, Theme, ValueRole};

/// Apply a role to one widget. The widget keeps its ID, input handling and focus ring.
pub fn field(ui: &mut Ui, role: ValueRole, widget: impl FnOnce(&mut Ui) -> Response) -> Response {
    let colors = Theme::for_ui(ui).value_colors(role);
    let original = ui.style().clone();
    let style = ui.style_mut();
    style.drag_value_text_style = crate::number_style(role);
    let visuals = &mut style.visuals;
    visuals.override_text_color = Some(colors.ink);
    visuals.text_edit_bg_color = Some(colors.fill);
    if role == ValueRole::Required {
        visuals.weak_text_color = Some(colors.ink);
    }
    style_field_widgets(visuals, colors.fill);
    let response = widget(ui);
    ui.set_style(original);

    if response.enabled() {
        let width = if role == ValueRole::Required {
            1.5
        } else {
            1.0
        } + if response.hovered() { 0.5 } else { 0.0 };
        let stroke = Stroke::new(width, colors.border);
        let rect = response.rect.shrink(0.5 * width);
        let painter = ui.painter();
        match role.outline() {
            FieldOutline::None => {}
            FieldOutline::Solid => {
                painter.rect_stroke(rect, 3, stroke, StrokeKind::Middle);
            }
            outline => {
                let points = [
                    rect.left_top(),
                    rect.right_top(),
                    rect.right_bottom(),
                    rect.left_bottom(),
                    rect.left_top(),
                ];
                paint_pattern(ui, &points, stroke, outline);
            }
        }
    }
    describe(ui, &response, role, None);
    response
}

fn style_field_widgets(visuals: &mut Visuals, fill: egui::Color32) {
    let widgets = &mut visuals.widgets;
    for widget in [
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
        &mut widgets.open,
    ] {
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
        widget.corner_radius = 3.into();
    }
    widgets.inactive.bg_stroke = Stroke::NONE;
    widgets.hovered.bg_stroke = Stroke::NONE;
    widgets.hovered.expansion = 0.0;
}

fn paint_pattern(ui: &Ui, points: &[Pos2; 5], stroke: Stroke, outline: FieldOutline) {
    let (dash, gap) = if outline == FieldOutline::Dotted {
        (1.0, 2.0)
    } else {
        (4.0, 3.0)
    };
    ui.painter()
        .extend(Shape::dashed_line(points, stroke, dash, gap));
}

/// Style a numeric text editor while preserving its draft and keyboard behavior.
pub fn number_edit(ui: &mut Ui, role: ValueRole, mut edit: TextEdit<'_>) -> Response {
    if role == ValueRole::Required {
        let hint = crate::value_text(ui, "Required", role).italics();
        edit = edit.hint_text(hint);
    }
    field(ui, role, |ui| {
        ui.add(edit.font(ui.style().drag_value_text_style.clone()))
    })
}

/// Activate the existing draft editor with an empty required or optional field.
pub fn empty_field(ui: &mut Ui, role: ValueRole, width: f32, optional_label: &str) -> Response {
    let height = ui.spacing().interact_size.y;
    let available = ui.clip_rect().right() - ui.cursor().left() - 2.0;
    let narrow = available < width;
    let caption = role.cue().unwrap_or(optional_label);
    let mut text = if role.semibold() {
        crate::semibold(ui, caption)
    } else {
        caption.into()
    };
    if narrow {
        text = text.size(egui::TextStyle::Small.resolve(ui.style()).size);
    }
    field(ui, role, |ui| {
        if narrow {
            ui.spacing_mut().button_padding.x = 2.0;
        }
        ui.add(
            Button::new(if role.italic() { text.italics() } else { text })
                .min_size(vec2(width.min(available.max(0.0)), height)),
        )
    })
}

/// Visible provenance cue for a built-in value.
pub fn default_tag(ui: &mut Ui) -> Response {
    let role = ValueRole::Default;
    ui.label(
        RichText::new(role.cue().unwrap_or_default())
            .small()
            .italics()
            .color(Theme::for_ui(ui).value_colors(role).ink),
    )
}

/// Include the role alongside the control's existing value or error description.
pub fn describe(ui: &Ui, response: &Response, role: ValueRole, detail: Option<&str>) {
    ui.ctx().accesskit_node_builder(response.id, |node| {
        let role = role.description();
        node.set_description(
            detail.map_or_else(|| role.to_owned(), |detail| format!("{role}. {detail}")),
        );
    });
}
