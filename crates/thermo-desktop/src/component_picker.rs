use eframe::egui::{self, PointerButton, ScrollArea, TextEdit, Ui};
use flowsheet_project::{PackageChoice, PackageSelection, ProjectError};

/// Include entries from each model's component data in the shared catalog.
pub(crate) fn component_database() -> Result<Vec<String>, ProjectError> {
    let mut ids = PackageSelection::available_components()?;
    for model in PackageChoice::ALL
        .into_iter()
        .filter(|model| !model.uses_kij())
    {
        for id in PackageSelection::available_components_for(model)? {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    Ok(ids)
}

#[derive(Debug, Default)]
pub(crate) struct ComponentPicker {
    pub(crate) database: Vec<String>,
    pub(crate) selected: Vec<String>,
    filter: String,
}

impl ComponentPicker {
    pub(crate) fn new(database: Vec<String>, selected: Vec<String>) -> Self {
        Self {
            database,
            selected,
            filter: String::new(),
        }
    }

    pub(crate) fn show(
        &mut self,
        ui: &mut Ui,
        supported: Option<&[String]>,
        focus_filter: bool,
    ) -> bool {
        let filter = ui
            .horizontal_wrapped(|ui| {
                let label = ui.label("Filter components");
                ui.add(TextEdit::singleline(&mut self.filter).desired_width(200.0))
                    .labelled_by(label.id)
            })
            .inner;
        if focus_filter {
            filter.request_focus();
        }
        let query = self.filter.trim().to_ascii_lowercase();
        let height = (ui.ctx().content_rect().height() * 0.43).min(300.0);
        let mut add = None;
        let mut remove = None;
        ui.columns(2, |columns| {
            columns[0].strong("Component database");
            ScrollArea::vertical()
                .id_salt("component_database")
                .max_height(height)
                .show(&mut columns[0], |ui| {
                    let mut matches = self
                        .database
                        .iter()
                        .filter(|id| {
                            id.to_ascii_lowercase().contains(&query) && !self.selected.contains(id)
                        })
                        .peekable();
                    if matches.peek().is_none() {
                        ui.label("No matching components.");
                    }
                    for id in matches {
                        let available = supported.is_none_or(|ids| ids.contains(id));
                        let label = if available {
                            format!("Add {id}")
                        } else {
                            format!("Add {id} (unavailable)")
                        };
                        let row = ui
                            .add_enabled(available, egui::Button::new(label).wrap())
                            .on_disabled_hover_text(
                                "The current model has no data for this component.",
                            );
                        if row.gained_focus() {
                            row.scroll_to_me(None);
                        }
                        if row.clicked() {
                            add = Some((id.clone(), row.clicked_by(PointerButton::Primary)));
                        }
                    }
                });
            columns[1].strong(format!("Mixture · {} selected", self.selected.len()));
            ScrollArea::vertical()
                .id_salt("component_mixture")
                .max_height(height)
                .show(&mut columns[1], |ui| {
                    if self.selected.is_empty() {
                        ui.label("Add components from the database.");
                    }
                    for id in &self.selected {
                        let row = ui.add(egui::Button::new(format!("Remove {id}")).wrap());
                        if row.gained_focus() {
                            row.scroll_to_me(None);
                        }
                        if row.clicked() {
                            remove = Some((id.clone(), row.clicked_by(PointerButton::Primary)));
                        }
                    }
                });
        });
        if let Some((id, pointer)) = add {
            self.selected.push(id);
            if !pointer {
                filter.request_focus();
            }
            true
        } else if let Some((id, pointer)) = remove {
            self.selected.retain(|component| component != &id);
            if !pointer {
                filter.request_focus();
            }
            true
        } else {
            false
        }
    }
}
