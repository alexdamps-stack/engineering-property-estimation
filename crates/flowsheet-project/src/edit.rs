//! Editable project inputs shared by flowsheet commands and their inverses.

use std::collections::{BTreeMap, BTreeSet};

use flowsheet_core::{Flowsheet, RecycleSolver, UnitClipboard, UnitId};

use crate::project::free_window_tags;
use crate::{
    FeedFractions, InventoryControlStudy, PackageSelection, Subflowsheet, SubflowsheetTree,
    UtilityCatalog,
};

/// The input portion of a project edited on the flowsheet. Each history
/// snapshot is independent of the file, viewport, selection and solver.
#[derive(Clone, PartialEq)]
pub struct EditInputs {
    pub flowsheet: Flowsheet,
    pub package: Option<PackageSelection>,
    pub package_library: crate::ProjectPackageLibrary,
    pub recycle_solver: RecycleSolver,
    pub feeds: FeedFractions,
    pub control_valve_sizing: BTreeMap<UnitId, crate::ControlValveSizingBasis>,
    pub layout: BTreeMap<UnitId, [f32; 2]>,
    pub subflowsheets: Vec<crate::Subflowsheet>,
    pub module_layout: BTreeMap<UnitId, BTreeMap<u32, [f32; 2]>>,
    pub utilities: UtilityCatalog,
    pub inventory_control: Option<InventoryControlStudy>,
}

#[derive(Clone)]
pub struct ProjectClipboard {
    graph: UnitClipboard,
    control_valve_sizing: BTreeMap<UnitId, crate::ControlValveSizingBasis>,
    feeds: BTreeMap<UnitId, (Vec<String>, Vec<f64>)>,
    layout: BTreeMap<UnitId, [f32; 2]>,
    subflowsheets: Vec<crate::Subflowsheet>,
    module_layout: BTreeMap<UnitId, BTreeMap<u32, [f32; 2]>>,
}

impl EditInputs {
    pub fn copy(&self, units: &[UnitId]) -> Option<ProjectClipboard> {
        let tree = SubflowsheetTree::new(&self.subflowsheets);
        let selected: BTreeSet<_> = units.iter().copied().collect();
        let windows = (0..self.subflowsheets.len())
            .filter(|&i| tree.units(i).all(|id| selected.contains(&id)));
        self.copy_with_subflowsheets(units, windows)
    }

    /// Copies the chosen window subtrees along with the selected units.
    pub fn copy_with_subflowsheets(
        &self,
        units: &[UnitId],
        windows: impl IntoIterator<Item = usize>,
    ) -> Option<ProjectClipboard> {
        let graph = UnitClipboard::copy(&self.flowsheet, units.iter().copied())?;
        let selected: BTreeSet<_> = units.iter().copied().collect();
        let tree = SubflowsheetTree::new(&self.subflowsheets);
        let windows: BTreeSet<_> = windows
            .into_iter()
            .flat_map(|i| tree.subtree(i))
            .filter(|&i| tree.units(i).all(|id| selected.contains(&id)))
            .collect();
        let feeds = units
            .iter()
            .filter_map(|&id| {
                let fractions = self.feeds.get(&id)?;
                let components = self
                    .package
                    .as_ref()
                    .map(|default| {
                        &tree
                            .package_for_unit(id, default, &self.package_library)
                            .components
                    })
                    .cloned()
                    .unwrap_or_default();
                Some((id, (components, fractions.clone())))
            })
            .collect();
        let layout = units
            .iter()
            .map(|id| (*id, self.layout.get(id).copied().unwrap_or_default()))
            .collect();
        let module_layout = units
            .iter()
            .filter_map(|id| Some((*id, self.module_layout.get(id)?.clone())))
            .collect();
        Some(ProjectClipboard {
            graph,
            control_valve_sizing: units
                .iter()
                .filter_map(|id| Some((*id, self.control_valve_sizing.get(id)?.clone())))
                .collect(),
            feeds,
            layout,
            subflowsheets: windows
                .into_iter()
                .map(|i| self.subflowsheets[i].clone())
                .collect(),
            module_layout,
        })
    }

    pub fn paste(
        &mut self,
        clipboard: &ProjectClipboard,
        offset: [f32; 2],
    ) -> Result<BTreeMap<UnitId, UnitId>, String> {
        let units = clipboard.graph.paste(&mut self.flowsheet)?;
        for (&old, &new) in &units {
            let [x, y] = clipboard.layout[&old];
            self.layout.insert(new, [x + offset[0], y + offset[1]]);
            if let Some(basis) = clipboard.control_valve_sizing.get(&old) {
                self.control_valve_sizing.insert(new, basis.clone());
            }
            if let Some(module_layout) = clipboard.module_layout.get(&old) {
                self.module_layout.insert(new, module_layout.clone());
            }
        }
        let used: BTreeSet<_> = self
            .subflowsheets
            .iter()
            .chain(&clipboard.subflowsheets)
            .map(|w| w.tag)
            .collect();
        let mut free = free_window_tags(&used);
        let tags: BTreeMap<_, _> = clipboard
            .subflowsheets
            .iter()
            .map(|w| (w.tag, free.next().unwrap()))
            .collect();
        self.subflowsheets
            .extend(clipboard.subflowsheets.iter().map(|w| Subflowsheet {
                units: w.units.iter().map(|id| units[id]).collect(),
                minimized: w.minimized,
                tag: tags[&w.tag],
                name: w.name.clone(),
                parent: w.parent.and_then(|tag| tags.get(&tag).copied()),
                solve_as_block: w.solve_as_block,
                package: w.package,
            }));
        let tree = SubflowsheetTree::new(&self.subflowsheets);
        for (&old, &new) in &units {
            if let Some((source, fractions)) = clipboard.feeds.get(&old) {
                let target = self.package.as_ref().map(|default| {
                    &tree
                        .package_for_unit(new, default, &self.package_library)
                        .components
                });
                let mapped = target.filter(|_| !source.is_empty()).map_or_else(
                    || fractions.clone(),
                    |target| remap_feed_fractions(source, target, fractions),
                );
                self.feeds.insert(new, mapped);
            }
        }
        Ok(units)
    }

    /// Dissolves windows left with fewer than two units after removal or reparenting.
    pub fn prune_subflowsheets(&mut self) {
        let tree = SubflowsheetTree::new(&self.subflowsheets);
        let keep: Vec<_> = (0..self.subflowsheets.len())
            .map(|i| tree.units(i).take(2).count() >= 2)
            .collect();
        let parents: Vec<_> = (0..self.subflowsheets.len())
            .map(|i| tree.ancestors(i).find(|&parent| keep[parent]))
            .collect();
        let mut old = std::mem::take(&mut self.subflowsheets);
        for (i, parent) in parents.into_iter().enumerate() {
            old[i].parent = parent.map(|p| old[p].tag);
            if !keep[i]
                && let Some(parent) = parent
            {
                let units = std::mem::take(&mut old[i].units);
                old[parent].units.extend(units);
            }
        }
        self.subflowsheets = old
            .into_iter()
            .zip(keep)
            .filter_map(|(window, keep)| keep.then_some(window))
            .collect();
    }
}

impl ProjectClipboard {
    pub(crate) fn map_scope_packages(
        &mut self,
        map: impl Fn(u64, Option<crate::PackageId>) -> Option<crate::PackageId>,
    ) {
        for scope in &mut self.subflowsheets {
            scope.package = map(scope.tag, scope.package);
        }
    }

    pub fn overlaps(&self, layout: &BTreeMap<UnitId, [f32; 2]>, offset: [f32; 2]) -> bool {
        self.layout.values().any(|[x, y]| {
            layout.values().any(|[other_x, other_y]| {
                (x + offset[0] - other_x).hypot(y + offset[1] - other_y) < 30.0
            })
        })
    }
}

/// Retains fractions by component identity when a feed moves to another roster.
/// New components start at zero, with normalization left to the feed editor.
pub fn remap_feed_fractions(source: &[String], target: &[String], fractions: &[f64]) -> Vec<f64> {
    if source == target {
        return fractions.to_vec();
    }
    target
        .iter()
        .map(|component| {
            source
                .iter()
                .position(|other| other == component)
                .and_then(|index| fractions.get(index).copied())
                .unwrap_or(0.0)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use flowsheet_core::{EditHistory, UnitKind};

    use super::*;

    #[test]
    fn move_and_feed_composition_restore_each_input() {
        let mut inputs = EditInputs {
            flowsheet: Flowsheet::new(),
            package: None,
            package_library: BTreeMap::new(),
            recycle_solver: RecycleSolver::default(),
            feeds: BTreeMap::new(),
            layout: BTreeMap::new(),
            subflowsheets: Vec::new(),
            module_layout: BTreeMap::new(),
            control_valve_sizing: BTreeMap::new(),
            utilities: UtilityCatalog::default(),
            inventory_control: None,
        };
        let feed = inputs.flowsheet.add_unit(UnitKind::Feed);
        inputs.layout.insert(feed, [0.0, 0.0]);
        let mut history = EditHistory::<_, u8>::default();
        let initial = inputs.clone();
        inputs = history
            .apply(inputs, None, |inputs| {
                inputs.layout.insert(feed, [30.0, 40.0]);
                Ok::<_, ()>(((), "move feed".into()))
            })
            .unwrap()
            .1
            .unwrap();
        for fraction in [0.2, 0.4] {
            inputs = history
                .apply(inputs, Some(1), |inputs| {
                    inputs.feeds.insert(feed, vec![fraction, 1.0 - fraction]);
                    Ok::<_, ()>(((), "edit feed composition".into()))
                })
                .unwrap()
                .1
                .unwrap();
        }
        let final_inputs = inputs.clone();
        let moved = history.undo(inputs).unwrap();
        assert!(moved.feeds.is_empty());
        assert_eq!(moved.layout[&feed], [30.0, 40.0]);
        let restored = history.undo(moved).unwrap();
        assert!(restored == initial);
        let moved = history.redo(restored).unwrap();
        inputs = history.redo(moved).unwrap();
        assert!(inputs == final_inputs);

        let clipboard = inputs.copy(&[feed]).unwrap();
        let copied = inputs.paste(&clipboard, [100.0, 50.0]).unwrap()[&feed];
        assert_eq!(inputs.feeds[&copied], vec![0.4, 0.6]);
        assert_eq!(inputs.layout[&copied], [130.0, 90.0]);
    }
}
