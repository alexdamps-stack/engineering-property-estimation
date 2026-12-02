use eframe::egui::{self, Id, Key, Modifiers, ScrollArea, Ui};
use flowsheet_project::PackageSelection;

use crate::component_edit::ComponentEdit;
use crate::component_picker::{ComponentPicker, component_database};
use crate::editor::Editor;
use crate::symbols::Theme;

pub(crate) struct ComponentEditor {
    package: PackageSelection,
    picker: ComponentPicker,
    supported: Vec<String>,
    error: Option<String>,
    preview: Option<ComponentEdit>,
    pub(crate) return_focus: Id,
    entering: bool,
}

impl ComponentEditor {
    pub(crate) fn new(package: &PackageSelection, return_focus: Id) -> Self {
        let database_and_support = (|| {
            let mut ids = component_database()?;
            let mut supported = PackageSelection::available_components_for(package.variant)?;
            for id in &package.components {
                if !ids.contains(id) {
                    ids.push(id.clone());
                }
            }
            supported.extend(package.pseudo_components.iter().map(|p| p.id.clone()));
            Ok::<_, flowsheet_project::ProjectError>((ids, supported))
        })();
        let (picker, supported, error) = match database_and_support {
            Ok((ids, supported)) => (
                ComponentPicker::new(ids, package.components.clone()),
                supported,
                None,
            ),
            Err(error) => (
                ComponentPicker::default(),
                Vec::new(),
                Some(error.to_string()),
            ),
        };
        Self {
            package: package.clone(),
            picker,
            supported,
            error,
            preview: None,
            return_focus,
            entering: true,
        }
    }

    pub(crate) fn matches_package(&self, ed: &Editor) -> bool {
        ed.package.as_ref() == Some(&self.package)
    }

    /// Ask for a fresh review after the user returns from editing the flowsheet.
    pub(crate) fn reset_review(&mut self) {
        self.preview = None;
        self.entering = true;
    }

    pub(crate) fn show(&mut self, ui: &mut Ui, ed: &mut Editor) -> bool {
        let title = if self.preview.is_some() {
            "Review component changes"
        } else {
            "Edit components"
        };
        ui.heading(title);
        let close = ui.push_id("edit_project_components", |ui| {
            let entering = ui.is_enabled() && !ui.is_sizing_pass() && std::mem::take(&mut self.entering);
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
        }).inner;
        close
            || ui.is_enabled()
                && ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape))
    }

    fn picker(&mut self, ui: &mut Ui, ed: &Editor, entering: bool) -> bool {
        ui.label(format!("Property model {}", self.package.variant.label()));
        if self.picker.show(ui, Some(&self.supported), entering) {
            self.error = None;
        }
        let selected = self.selected();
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
        // the database order, even when selected through different filters.
        self.package
            .components
            .iter()
            .filter(|id| self.picker.selected.contains(id))
            .cloned()
            .chain(
                self.picker
                    .database
                    .iter()
                    .filter(|id| {
                        self.picker.selected.contains(id) && !self.package.components.contains(id)
                    })
                    .cloned(),
            )
            .collect()
    }
}
