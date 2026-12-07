use eframe::egui::{
    Align, Align2, Button, Color32, Key, Layout, Margin, Response, RichText, ScrollArea, TextEdit,
    TextStyle, TextWrapMode, Ui, accesskit::Toggled, vec2,
};

use super::FlowsheetApp;
use super::commands::{Check, CommandId, active_zoom, set_canvas_zoom};
use crate::dropdown::{standalone_dropdown, trigger_width};
use crate::symbols::Theme as Palette;
use crate::units::{DecimalSeparator, DisplayUnitsExt};
use crate::workspace_layout::LayoutPreset;

const ZOOM_TEXT_WIDTH: f32 = 52.0;
const ZOOM_MARGIN: i8 = 4;

impl FlowsheetApp {
    pub(super) fn toolbar(&mut self, ui: &mut Ui) {
        use CommandId::*;

        if self.dialog_open() || self.editing_project_properties() {
            ui.disable();
        }
        let short = crate::ui_style::short_workspace(ui);
        let contents = |ui: &mut Ui| {
            let spacing = ui.spacing().item_spacing;
            ui.spacing_mut().item_spacing.x *= 2.0;
            let group = |ui: &mut Ui, width, contents: &mut dyn FnMut(&mut Ui)| {
                ui.allocate_ui_with_layout(
                    vec2(width, ui.spacing().interact_size.y),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing = spacing;
                        contents(ui);
                    },
                );
            };
            let width = |ui: &Ui, labels: &[&str]| {
                labels
                    .iter()
                    .map(|label| button_width(ui, label))
                    .sum::<f32>()
                    + spacing.x * labels.len().saturating_sub(1) as f32
            };

            group(ui, width(ui, &["New", "Open", "Save"]), &mut |ui| {
                self.toolbar_button(ui, New, "New");
                self.toolbar_button(ui, Open, "Open");
                self.toolbar_button(ui, Save, "Save");
            });
            group(ui, width(ui, &["Undo", "Redo"]), &mut |ui| {
                self.toolbar_button(ui, Undo, "Undo");
                self.toolbar_button(ui, Redo, "Redo");
            });

            let (action, label) = if let Some((done, total, _)) = self.editor.solve_progress() {
                (CancelSolve, format!("Cancel · Solving {done}/{total}"))
            } else {
                let command = Solve.command();
                let shortcut = command.shortcut_label(ui.ctx()).unwrap_or_default();
                (Solve, format!("{} ({shortcut})", command.label))
            };
            group(ui, width(ui, &[&label, "✔ Auto-solve"]), &mut |ui| {
                self.toolbar_button(ui, action, &label);
                self.toolbar_button(ui, AutoSolve, "Auto-solve");
            });

            let properties = short && self.workspace_tab == super::WorkspaceTab::Properties;
            let builder = self.workspace_tab == super::WorkspaceTab::ModelBuilder;
            if !properties {
                let view_width = width(ui, &["−", "+", "Fit"])
                    + spacing.x
                    + ZOOM_TEXT_WIDTH
                    + f32::from(ZOOM_MARGIN) * 2.0;
                group(ui, view_width, &mut |ui| {
                    self.toolbar_button(ui, ZoomOut, "−");
                    self.zoom_field(ui);
                    self.toolbar_button(ui, ZoomIn, "+");
                    self.toolbar_button(ui, Fit, "Fit");
                });
            }

            let units_width =
                crate::dropdown::inline_width(ui, "Units:", self.editor.units.label());
            group(ui, units_width, &mut |ui| {
                crate::panels::units_dropdown(ui, &mut self.editor.units);
            });

            if properties {
                return;
            }
            if builder {
                ui.label("Graph panels adapt to window width");
                return;
            }
            let layout_width = width(ui, &["✔ Inspector", "✔ Palette", "✔ Results"])
                + trigger_width(ui, LayoutPreset::CanvasOnly.label())
                + spacing.x;
            if !short && ui.available_size_before_wrap().x < layout_width {
                ui.end_row();
            }
            // Keep the entire layout group together and aligned to the trailing edge.
            let gap = ui.available_size_before_wrap().x - layout_width;
            if !short && gap > 0.0 {
                ui.add_space(gap);
            }
            group(ui, layout_width, &mut |ui| {
                if let Some(Some(preset)) = standalone_dropdown(
                    ui,
                    "layout_preset",
                    "Layout",
                    self.workspace_layout.preset(),
                    |preset| preset.map_or("Custom", |preset| ApplyLayout(preset).command().label),
                    LayoutPreset::ALL
                        .into_iter()
                        .map(|preset| (Some(preset), None)),
                ) {
                    ApplyLayout(preset).command().execute(self, ui.ctx(), None);
                }
                self.toolbar_button(ui, ToggleInspector, "Inspector");
                self.toolbar_button(ui, TogglePalette, "Palette");
                self.toolbar_button(ui, ToggleResults, "Results");
            });
        };
        if short {
            ScrollArea::horizontal()
                .id_salt("short_toolbar")
                .show(ui, |ui| ui.horizontal(contents));
        } else {
            ui.horizontal_wrapped(contents);
        }
    }

    fn toolbar_button(&mut self, ui: &mut Ui, id: CommandId, label: &str) {
        use CommandId::*;

        let command = id.command();
        let reason = command.disabled_reason(self);
        let mut button = Button::new(label);
        let pressed = match command.check(self) {
            Check::Checkbox(pressed) => {
                let marked = format!("✔ {label}");
                let width = button_width(ui, &marked);
                button = Button::new(if pressed { marked } else { label.to_owned() })
                    .selected(pressed)
                    .min_size(vec2(width, 0.0));
                Some(pressed)
            }
            _ => None,
        };
        if id == Solve && reason.is_none() && ui.is_enabled() {
            let theme = Palette::for_ui(ui);
            button = Button::new(RichText::new(label).color(theme.on_accent())).fill(theme.select);
        }
        let response = ui.add_enabled(reason.is_none(), button.wrap_mode(TextWrapMode::Extend));
        if crate::ui_style::short_workspace(ui) && response.gained_focus() {
            response.scroll_to_me(None);
        }
        ui.ctx().accesskit_node_builder(response.id, |node| {
            node.set_label(match id {
                Fit if self.workspace_tab == super::WorkspaceTab::ModelBuilder => {
                    "Fit module graph"
                }
                ZoomIn | ZoomOut | Fit | CancelSolve => command.label,
                _ => label,
            });
            if let Some(pressed) = pressed {
                node.clear_selected();
                node.set_toggled(Toggled::from(pressed));
            }
            if id == CancelSolve {
                node.set_description(label.trim_start_matches("Cancel · "));
            }
        });
        let response = if let Some(shortcut) = command.shortcut_label(ui.ctx()) {
            response.on_hover_text(format!("{} ({shortcut})", command.label))
        } else {
            response
        };
        let response = availability(ui, response, reason.as_deref());
        if response.clicked() {
            command.execute(self, ui.ctx(), Some(response.id));
            ui.ctx().request_repaint();
        }
    }

    fn zoom_field(&mut self, ui: &mut Ui) {
        let reason = CommandId::ZoomReset.command().disabled_reason(self);
        let value = self.zoom_draft.take();
        let was_edited = value.is_some();
        let mut text = value.unwrap_or_else(|| format!("{:.0} %", active_zoom(self) * 100.0));
        let field = ui.add_enabled(
            reason.is_none(),
            TextEdit::singleline(&mut text)
                .desired_width(ZOOM_TEXT_WIDTH)
                .margin(Margin::symmetric(ZOOM_MARGIN, 0))
                .align(Align2::CENTER_CENTER),
        );
        ui.ctx().accesskit_node_builder(field.id, |node| {
            node.set_label(if self.workspace_tab == super::WorkspaceTab::ModelBuilder {
                "Module graph zoom percentage"
            } else {
                "Zoom percentage"
            });
        });
        let field = availability(ui, field, reason.as_deref());
        if crate::ui_style::short_workspace(ui) && field.gained_focus() {
            field.scroll_to_me(None);
        }
        if field.enabled() && (field.changed() || was_edited) {
            if ui.input(|input| input.key_pressed(Key::Escape)) {
                field.surrender_focus();
            } else if field.has_focus() {
                self.zoom_draft = Some(text);
            } else {
                if let Some(zoom) = parse_zoom(&text, self.editor.display().decimal()) {
                    set_canvas_zoom(self, ui.ctx(), zoom);
                }
                ui.ctx().request_repaint();
            }
        }
    }
}

fn availability(ui: &Ui, response: Response, reason: Option<&str>) -> Response {
    if let Some(reason) = reason {
        ui.ctx()
            .accesskit_node_builder(response.id, |node| node.set_description(reason));
        response.on_disabled_hover_text(reason)
    } else {
        response
    }
}

fn button_width(ui: &Ui, label: &str) -> f32 {
    let font = TextStyle::Button.resolve(ui.style());
    ui.painter()
        .layout_no_wrap(label.to_owned(), font, Color32::PLACEHOLDER)
        .size()
        .x
        .ceil()
        + 2.0 * ui.spacing().button_padding.x
}

fn parse_zoom(text: &str, decimal: DecimalSeparator) -> Option<f32> {
    let text = text.trim();
    let percentage = decimal.parse(text.strip_suffix('%').unwrap_or(text))?;
    let (min, max) = crate::view::ZOOM_RANGE;
    Some((percentage / 100.0).clamp(f64::from(min), f64::from(max)) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_percentages_accept_optional_unit_and_clamp() {
        let parse_zoom = |text| super::parse_zoom(text, DecimalSeparator::default());
        assert_eq!(parse_zoom(" 125.5 % "), Some(1.255));
        assert_eq!(parse_zoom("100"), Some(1.0));
        assert_eq!(parse_zoom("-10"), Some(0.25));
        assert_eq!(parse_zoom("1e50"), Some(4.0));
        for invalid in ["", "%", "120 px", "NaN", "inf", "50%%"] {
            assert_eq!(parse_zoom(invalid), None);
        }
    }
}
