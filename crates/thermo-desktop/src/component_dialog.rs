use eframe::egui::{
    self, Context, Id, Key, Modal, Modifiers, ScrollArea, TextEdit, Ui, accesskit::Role,
};
use flowsheet_project::PackageSelection;

use crate::component_edit::ComponentEdit;
use crate::editor::Editor;
use crate::symbols::Theme;

pub(crate) struct ComponentDialog {
    package: PackageSelection,
    choices: Vec<ComponentChoice>,
    filter: String,
    error: Option<String>,
    preview: Option<ComponentEdit>,
    return_focus: Id,
    entering: bool,
    closing: bool,
}

struct ComponentChoice {
    id: String,
    selected: bool,
    compatible: bool,
}

impl ComponentDialog {
    pub(crate) fn new(package: &PackageSelection, return_focus: Id) -> Self {
        let variant = package.variant;
        let choices = (|| {
            let mut ids = PackageSelection::available_components()?;
            let mut compatible = PackageSelection::available_components_for(variant)?;
            for id in compatible.iter().chain(&package.components) {
                if !ids.contains(id) {
                    ids.push(id.clone());
                }
            }
            compatible.extend(package.pseudo_components.iter().map(|p| p.id.clone()));
            Ok::<_, flowsheet_project::ProjectError>(
                ids.into_iter()
                    .map(|id| ComponentChoice {
                        selected: package.components.contains(&id),
                        compatible: compatible.contains(&id),
                        id,
                    })
                    .collect(),
            )
        })();
        let (choices, error) = match choices {
            Ok(choices) => (choices, None),
            Err(error) => (Vec::new(), Some(error.to_string())),
        };
        Self {
            package: package.clone(),
            choices,
            filter: String::new(),
            error,
            preview: None,
            return_focus,
            entering: true,
            closing: false,
        }
    }

    pub(crate) fn is_open(&self) -> bool {
        !self.closing
    }

    /// Returns true on the first frame after dismissal, after restoring focus.
    pub(crate) fn show(&mut self, ctx: &Context, ed: &mut Editor) -> bool {
        if self.closing {
            ctx.memory_mut(|mem| mem.request_focus(self.return_focus));
            ctx.request_repaint();
            return true;
        }
        let title = if self.preview.is_some() {
            "Review component changes"
        } else {
            "Edit components"
        };
        let id = Id::unique("edit_project_components");
        let area = Modal::default_area(id)
            .role(Role::Dialog)
            .accessible_name(title);
        let response = Modal::new(id).area(area).show(ctx, |ui| {
            ui.set_width(480.0);
            ui.heading(title);
            let entering = !ui.is_sizing_pass() && std::mem::take(&mut self.entering);
            if let Some(preview) = &self.preview {
                let discards_values = preview.discards_values;
                let notes_height = ui.ctx().content_rect().height() * 0.53;
                ScrollArea::vertical()
                    .id_salt("component_change_review")
                    .max_height(notes_height)
                    .show(ui, |ui| {
                        let page = ui.input_mut(|input| {
                            i32::from(input.consume_key(Modifiers::NONE, Key::PageUp))
                                - i32::from(input.consume_key(Modifiers::NONE, Key::PageDown))
                        });
                        if page != 0 {
                            ui.scroll_with_delta(egui::vec2(0.0, page as f32 * notes_height));
                        }
                        for note in &preview.notes {
                            ui.label(note);
                        }
                        if ed.results.is_some() {
                            ui.label(
                                "Previous results will be marked stale and excluded from saves until recalculated.",
                            );
                        }
                        if ed.is_solving() {
                            ui.label("Applying cancels the running calculation.");
                        }
                    });
                ui.add_space(8.0);
                return ui.horizontal(|ui| {
                    let back = ui.button("Back");
                    if entering {
                        back.request_focus();
                        ui.request_repaint();
                    }
                    if back.clicked() {
                        self.preview = None;
                        self.entering = true;
                        ui.request_repaint();
                    }
                    let cancel = ui.button("Cancel").clicked();
                    let apply = if discards_values {
                        "Apply and discard listed values"
                    } else {
                        "Apply changes"
                    };
                    if ui.button(apply).clicked()
                        && let Some(preview) = self.preview.take()
                    {
                        preview.apply(ed);
                        return true;
                    }
                    cancel
                }).inner;
            }
            self.picker(ui, ed, entering)
        });
        ctx.accesskit_node_builder(id, |node| node.set_modal());
        if response.inner || response.should_close() {
            self.closing = true;
            ctx.request_repaint();
        }
        false
    }

    fn picker(&mut self, ui: &mut Ui, ed: &Editor, entering: bool) -> bool {
        let variant = self.package.variant.label();
        if self.choices.iter().any(|c| !c.compatible) {
            ui.label(format!(
                "Property package {variant}. Unavailable components lack data for this package."
            ));
        } else {
            ui.label(format!("Property package {variant}"));
        }
        let filter = ui
            .horizontal(|ui| {
                let label = ui.label("Filter components");
                ui.add(TextEdit::singleline(&mut self.filter).desired_width(200.0))
                    .labelled_by(label.id)
            })
            .inner;
        if entering {
            filter.request_focus();
            ui.request_repaint();
        }
        let query = self.filter.trim().to_ascii_lowercase();
        let list_height = ui.ctx().content_rect().height() * 0.43;
        let changed = ScrollArea::vertical()
            .id_salt("project_component_choices")
            .max_height(list_height)
            .show(ui, |ui| {
                component_checkboxes(
                    ui,
                    self.choices
                        .iter_mut()
                        .filter(|choice| choice.id.to_ascii_lowercase().contains(&query))
                        .map(|choice| {
                            (choice.id.as_str(), &mut choice.selected, choice.compatible)
                        }),
                )
            })
            .inner;
        if changed {
            self.error = None;
        }
        let selected = self.selected();
        ui.label(format!("{} selected", selected.len()));
        if let Some(error) = &self.error {
            ui.colored_label(Theme::from_visuals(ui.visuals()).error, error);
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    !selected.is_empty() && selected != self.package.components,
                    egui::Button::new("Review changes"),
                )
                .on_disabled_hover_text(
                    "Select at least one component and change the component list.",
                )
                .clicked()
            {
                match ComponentEdit::preview(ed, selected) {
                    Ok(preview) => {
                        self.preview = Some(preview);
                        self.entering = true;
                        ui.request_repaint();
                    }
                    Err(error) => self.error = Some(error),
                }
            }
            ui.button("Cancel").clicked()
        })
        .inner
    }

    fn selected(&self) -> Vec<String> {
        // Keep the relative order of existing components. New entries follow
        // the picker order, even when selected through different filters.
        self.package
            .components
            .iter()
            .filter(|id| self.choices.iter().any(|c| c.selected && c.id == **id))
            .cloned()
            .chain(
                self.choices
                    .iter()
                    .filter(|c| c.selected && !self.package.components.contains(&c.id))
                    .map(|c| c.id.clone()),
            )
            .collect()
    }
}

pub(crate) fn component_checkboxes<'a>(
    ui: &mut Ui,
    choices: impl Iterator<Item = (&'a str, &'a mut bool, bool)>,
) -> bool {
    let mut choices = choices.peekable();
    if choices.peek().is_none() {
        ui.label("No matching components.");
        return false;
    }
    egui::Grid::new("components")
        .num_columns(2)
        .show(ui, |ui| {
            let mut changed = false;
            for (i, (id, selected, compatible)) in choices.enumerate() {
                let row = ui
                    .push_id(id, |ui| {
                        if compatible {
                            ui.checkbox(selected, id)
                        } else {
                            ui.add_enabled(
                                false,
                                egui::Checkbox::new(selected, format!("{id} (unavailable)")),
                            )
                        }
                    })
                    .inner;
                changed |= row.changed();
                if row.gained_focus() {
                    row.scroll_to_me(None);
                }
                if i % 2 == 1 {
                    ui.end_row();
                }
            }
            changed
        })
        .inner
}
