use std::collections::BTreeMap;

use flowsheet_core::{PortMedium, UnitId};

use super::{Editor, Selection};

impl Editor {
    /// Selects one item and discards any previous group.
    pub fn select(&mut self, item: Option<Selection>) {
        self.selection = item;
        self.other_selected.clear();
        self.selected_window_tags.clear();
    }

    pub(crate) fn selected(&self, item: Selection) -> bool {
        self.selection == Some(item) || self.other_selected.contains(&item)
    }

    pub(crate) fn selected_items(&self) -> impl Iterator<Item = Selection> + '_ {
        self.selection
            .into_iter()
            .chain(self.other_selected.iter().copied())
    }

    pub(crate) fn selection_count(&self) -> usize {
        usize::from(self.selection.is_some()) + self.other_selected.len()
    }

    pub(crate) fn selected_units(&self) -> impl Iterator<Item = UnitId> + '_ {
        self.selected_items().filter_map(|item| match item {
            Selection::Unit(id) => Some(id),
            Selection::Stream(_) => None,
        })
    }

    /// Makes an existing member primary, or selects the item on its own.
    pub(crate) fn focus_selection(&mut self, item: Selection) {
        if self.other_selected.remove(&item) {
            self.other_selected.extend(self.selection.replace(item));
        } else if self.selection != Some(item) {
            self.select(Some(item));
        }
    }

    pub(crate) fn replace_selection(&mut self, items: impl IntoIterator<Item = Selection>) {
        self.selected_window_tags.clear();
        self.other_selected = items.into_iter().collect();
        let primary = self
            .selection
            .filter(|item| self.other_selected.remove(item));
        self.selection = primary.or_else(|| self.other_selected.pop_first());
    }

    pub(crate) fn toggle_selection(&mut self, item: Selection) {
        if self.selection == Some(item) {
            self.selection = self.other_selected.pop_first();
        } else if !self.other_selected.remove(&item) {
            self.other_selected.extend(self.selection.replace(item));
        }
    }

    pub(crate) fn select_all(&mut self) {
        let items: Vec<_> = self
            .fs
            .units()
            .map(|unit| Selection::Unit(unit.id))
            .chain(self.fs.streams().map(|stream| Selection::Stream(stream.id)))
            .collect();
        self.replace_selection(items);
    }

    pub(super) fn retain_existing_selection(&mut self) {
        let tags = std::mem::take(&mut self.selected_window_tags);
        let items: Vec<_> = self
            .selected_items()
            .filter(|item| match *item {
                Selection::Unit(id) => self.fs.unit(id).is_some(),
                Selection::Stream(id) => self.fs.stream(id).is_some(),
            })
            .collect();
        self.replace_selection(items);
        self.selected_window_tags = tags
            .into_iter()
            .filter(|tag| self.subflowsheets.iter().any(|w| w.tag == *tag))
            .collect();
    }

    pub(crate) fn selection_kinds(&self) -> BTreeMap<&'static str, usize> {
        let mut counts = BTreeMap::new();
        for item in self.selected_items() {
            let kind = match item {
                Selection::Unit(id) => self.fs.unit(id).map(|unit| unit.kind.label()),
                Selection::Stream(id) => self.fs.stream_medium(id).map(|medium| match medium {
                    PortMedium::Material => "Material stream",
                    PortMedium::Energy => "Energy stream",
                }),
            };
            if let Some(kind) = kind {
                *counts.entry(kind).or_default() += 1;
            }
        }
        counts
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui::pos2;
    use flowsheet_core::UnitKind;

    use super::*;

    #[test]
    fn undo_prunes_removed_members_and_promotes_a_survivor() {
        let mut ed = Editor::default();
        let first = Selection::Unit(ed.add_unit_at(UnitKind::Feed, pos2(100.0, 100.0)));
        let second = Selection::Unit(ed.add_unit_at(UnitKind::Product, pos2(300.0, 100.0)));
        ed.toggle_selection(first);
        assert_eq!(ed.selection, Some(first));
        ed.focus_selection(second);
        assert_eq!(ed.selection, Some(second));
        assert_eq!(ed.selection_count(), 2);

        assert!(ed.undo());
        assert_eq!(ed.selection, Some(first));
        assert_eq!(ed.selected_items().collect::<Vec<_>>(), vec![first]);
        assert!(ed.redo());
        assert!(!ed.selected(second));
    }
}
