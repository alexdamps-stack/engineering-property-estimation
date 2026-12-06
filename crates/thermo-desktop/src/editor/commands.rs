//! Adapter between desktop state and the GUI-independent edit history.

use eframe::egui::{Id, Pos2, pos2};
use flowsheet_core::UnitId;
use flowsheet_project::{EditInputs, ProjectClipboard};

use super::{Editor, Selection};

impl Editor {
    pub(crate) fn keep_edit_group(&mut self, field: Option<Id>) {
        self.history.keep_group(field);
    }

    fn edit_inputs(&self) -> EditInputs {
        EditInputs {
            flowsheet: self.fs.clone(),
            package: self.package.clone(),
            feeds: self.feeds.clone(),
            layout: self
                .layout
                .iter()
                .map(|(&id, p)| (id, [p.x, p.y]))
                .collect(),
            utilities: self.utilities.clone(),
        }
    }

    fn apply_edit_inputs(&mut self, inputs: EditInputs, from_history: bool) {
        if self.package.as_ref().map(|p| &p.components)
            != inputs.package.as_ref().map(|p| &p.components)
        {
            self.retain_results_for_previous_components();
            self.clipboard = None;
        }
        if from_history {
            self.fs.restore_edit(inputs.flowsheet);
        } else {
            self.fs = inputs.flowsheet;
        }
        self.package = inputs.package;
        self.feeds = inputs.feeds;
        self.layout = inputs
            .layout
            .into_iter()
            .map(|(id, [x, y])| (id, pos2(x, y)))
            .collect();
        self.utilities = inputs.utilities;
        self.fingerprint_cache = None;
        self.modified_cache.get_mut().take();
    }

    pub(crate) fn edit<T, E>(
        &mut self,
        field: Option<Id>,
        command: impl FnOnce(&mut EditInputs) -> Result<(T, String), E>,
    ) -> Result<T, E> {
        let (value, changed) = self.history.apply(self.edit_inputs(), field, command)?;
        if let Some(inputs) = changed {
            self.apply_edit_inputs(inputs, false);
        }
        Ok(value)
    }

    pub(crate) fn edit_infallible(
        &mut self,
        label: String,
        field: Option<Id>,
        command: impl FnOnce(&mut EditInputs),
    ) {
        self.edit::<_, std::convert::Infallible>(field, |inputs| {
            command(inputs);
            Ok(((), label))
        })
        .expect("infallible edit");
    }

    pub fn can_undo(&self) -> bool {
        self.history.undo_label().is_some()
    }

    pub fn can_redo(&self) -> bool {
        self.history.redo_label().is_some()
    }

    pub fn undo_label(&self) -> String {
        self.history
            .undo_label()
            .map_or_else(|| "Undo".into(), |label| format!("Undo {label}"))
    }

    pub fn redo_label(&self) -> String {
        self.history
            .redo_label()
            .map_or_else(|| "Redo".into(), |label| format!("Redo {label}"))
    }

    pub fn undo(&mut self) -> bool {
        if !self.can_undo() {
            return false;
        }
        let current = self.edit_inputs();
        let inputs = self.history.undo(current).expect("undo command");
        self.restore_history(inputs);
        true
    }

    pub fn redo(&mut self) -> bool {
        if !self.can_redo() {
            return false;
        }
        let current = self.edit_inputs();
        let inputs = self.history.redo(current).expect("redo command");
        self.restore_history(inputs);
        true
    }

    fn restore_history(&mut self, inputs: EditInputs) {
        let calculation_changed = !self.fs.same_calculation_inputs(&inputs.flowsheet)
            || self.feeds != inputs.feeds
            || self.package != inputs.package;
        let before = calculation_changed.then(|| {
            let fps = self.fingerprints();
            (self.fs.clone(), fps)
        });
        self.apply_edit_inputs(inputs, true);
        if let Some((old_fs, old_fps)) = before {
            self.cancel_solve();
            self.last_attempt = None;
            self.failure = None;
            let fps = self.fingerprints();
            if let Some(results) = &mut self.results {
                results.discard_revalidated(&old_fs, &old_fps, &self.fs, &fps);
                self.result_revision = self.result_revision.wrapping_add(1);
            }
        }
        self.status = None;
        self.selection = self.selection.filter(|selected| match selected {
            Selection::Unit(id) => self.fs.unit(*id).is_some(),
            Selection::Stream(id) => self.fs.stream(*id).is_some(),
        });
    }

    pub fn can_copy(&self) -> bool {
        matches!(self.selection, Some(Selection::Unit(id)) if self.fs.unit(id).is_some())
    }

    pub fn can_paste(&self) -> bool {
        self.clipboard.is_some()
    }

    /// Copies the selected canvas unit. The returned tag is a text
    /// representation for the platform clipboard.
    pub fn copy(&mut self) -> Option<String> {
        let (tag, clipboard) = self.copy_selection()?;
        self.clipboard = Some((tag.clone(), clipboard));
        Some(tag)
    }

    pub fn cut(&mut self) -> Option<String> {
        let tag = self.copy()?;
        self.remove_selection("cut");
        Some(tag)
    }

    pub(crate) fn clipboard_matches(&self, text: &str) -> bool {
        self.clipboard.as_ref().is_some_and(|(tag, _)| tag == text)
    }

    pub fn paste(&mut self) -> Option<UnitId> {
        self.paste_at(None)
    }

    pub(crate) fn paste_at(&mut self, center: Option<Pos2>) -> Option<UnitId> {
        let (tag, clipboard) = self.clipboard.as_ref()?.clone();
        self.insert_copy(&clipboard, format!("paste {tag}"), center)
    }

    pub fn duplicate(&mut self) -> Option<UnitId> {
        let (tag, clipboard) = self.copy_selection()?;
        self.insert_copy(&clipboard, format!("duplicate {tag}"), None)
    }

    fn copy_selection(&self) -> Option<(String, ProjectClipboard)> {
        let Some(Selection::Unit(id)) = self.selection else {
            return None;
        };
        let unit = self.fs.unit(id)?;
        let tag = if unit.name.trim().is_empty() {
            unit.kind.label().to_owned()
        } else {
            unit.name.replace("\r\n", "\n")
        };
        Some((tag, self.edit_inputs().copy(&[id])?))
    }

    fn insert_copy(
        &mut self,
        clipboard: &ProjectClipboard,
        label: String,
        center: Option<Pos2>,
    ) -> Option<UnitId> {
        let result = self.edit(None, |inputs| {
            let offset = if center.is_some() {
                0.0
            } else {
                (1..=inputs.layout.len().saturating_mul(2) + 1)
                    .map(|step| 30.0 * step as f32)
                    .find(|&offset| !clipboard.overlaps(&inputs.layout, [offset, offset]))
                    .ok_or("Could not place the copied unit near its original position.")?
            };
            let units = inputs.paste(clipboard, [offset, offset])?;
            let id = units.into_values().next();
            if let (Some(id), Some(center)) = (id, center) {
                inputs.layout.insert(id, [center.x, center.y]);
            }
            Ok::<_, String>((id, label))
        });
        match result {
            Ok(id) => {
                self.selection = id.map(Selection::Unit);
                id
            }
            Err(error) => {
                self.status = Some(error);
                None
            }
        }
    }
}
