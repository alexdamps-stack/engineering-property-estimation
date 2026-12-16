//! Membership queries over presentation scopes in the single calculation graph.

use std::collections::{BTreeMap, BTreeSet};

use flowsheet_core::{Flowsheet, PackageAssignments, PackageScope, SolveBlock, Stream, UnitId};

use crate::{PackageId, PackageSelection, ProjectError, ProjectPackageLibrary, Subflowsheet};

pub const MAX_SUBFLOWSHEET_DEPTH: usize = 8;

/// Index for a project's windows. Query results use positions in the source slice,
/// while persistent references use the windows' tags.
pub struct SubflowsheetTree<'a> {
    windows: &'a [Subflowsheet],
    by_tag: BTreeMap<u64, usize>,
    owners: BTreeMap<UnitId, usize>,
    children: Vec<Vec<usize>>,
}

impl<'a> SubflowsheetTree<'a> {
    pub fn new(windows: &'a [Subflowsheet]) -> Self {
        let by_tag: BTreeMap<_, _> = windows
            .iter()
            .enumerate()
            .map(|(i, w)| (w.tag, i))
            .collect();
        let owners = windows
            .iter()
            .enumerate()
            .flat_map(|(i, w)| w.units.iter().map(move |&id| (id, i)))
            .collect();
        let mut children = vec![Vec::new(); windows.len()];
        for (i, w) in windows.iter().enumerate() {
            if let Some(parent) = w.parent.and_then(|tag| by_tag.get(&tag)) {
                children[*parent].push(i);
            }
        }
        Self {
            windows,
            by_tag,
            owners,
            children,
        }
    }

    pub fn by_tag(&self, tag: u64) -> Option<usize> {
        self.by_tag.get(&tag).copied()
    }

    pub fn innermost(&self, unit: UnitId) -> Option<usize> {
        self.owners.get(&unit).copied()
    }

    pub fn parent(&self, index: usize) -> Option<usize> {
        self.windows[index].parent.and_then(|tag| self.by_tag(tag))
    }

    /// Immediate parent first, ending at the root.
    pub fn ancestors(&self, index: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(self.parent(index), |&i| self.parent(i)).take(MAX_SUBFLOWSHEET_DEPTH)
    }

    pub fn depth(&self, index: usize) -> usize {
        self.ancestors(index).count() + 1
    }

    /// The innermost scope containing both windows, including either window itself.
    pub fn common_scope(&self, first: usize, second: usize) -> Option<usize> {
        let scopes: BTreeSet<_> = std::iter::once(second)
            .chain(self.ancestors(second))
            .collect();
        std::iter::once(first)
            .chain(self.ancestors(first))
            .find(|i| scopes.contains(i))
    }

    pub fn children(&self, index: usize) -> &[usize] {
        &self.children[index]
    }

    /// The given window followed by its descendants in depth-first order.
    pub fn subtree(&self, index: usize) -> impl Iterator<Item = usize> + '_ {
        let mut pending = vec![(index, 1)];
        std::iter::from_fn(move || {
            let (index, depth) = pending.pop()?;
            if depth < MAX_SUBFLOWSHEET_DEPTH {
                pending.extend(self.children(index).iter().rev().map(|&i| (i, depth + 1)));
            }
            Some(index)
        })
    }

    pub fn units(&self, index: usize) -> impl Iterator<Item = UnitId> + '_ {
        self.subtree(index)
            .flat_map(|i| self.windows[i].units.iter().copied())
    }

    /// The enabled scopes only. A window with block solving off passes its
    /// descendant blocks through to the nearest enabled ancestor.
    pub fn solve_blocks(&self) -> Vec<SolveBlock> {
        fn append(tree: &SubflowsheetTree<'_>, index: usize, blocks: &mut Vec<SolveBlock>) {
            let window = &tree.windows[index];
            if let Some(settings) = window.solve_as_block {
                let mut children = Vec::new();
                for &child in tree.children(index) {
                    append(tree, child, &mut children);
                }
                blocks.push(SolveBlock {
                    tag: window.tag,
                    name: tree.path(index),
                    units: tree.units(index).collect(),
                    options: settings.options(),
                    children,
                });
            } else {
                for &child in tree.children(index) {
                    append(tree, child, blocks);
                }
            }
        }
        let mut blocks = Vec::new();
        for (i, w) in self.windows.iter().enumerate() {
            if w.parent.is_none() {
                append(self, i, &mut blocks);
            }
        }
        blocks
    }

    pub fn boundary_streams<'b>(
        &self,
        index: usize,
        flowsheet: &'b Flowsheet,
    ) -> impl Iterator<Item = &'b Stream> + use<'b> {
        let units: BTreeSet<_> = self.units(index).collect();
        flowsheet
            .streams()
            .filter(move |s| units.contains(&s.from.unit) != units.contains(&s.to.unit))
    }

    pub fn package_scope(&self, index: usize) -> Option<&'a Subflowsheet> {
        std::iter::once(index)
            .chain(self.ancestors(index))
            .map(|index| &self.windows[index])
            .find(|window| window.package.is_some())
    }

    pub fn package_id_for_unit(&self, id: UnitId) -> PackageId {
        self.innermost(id)
            .and_then(|index| self.package_scope(index))
            .and_then(|window| window.package)
            .unwrap_or(PackageId::DEFAULT)
    }

    pub fn package_for_unit(
        &self,
        id: UnitId,
        default: &'a PackageSelection,
        library: &'a ProjectPackageLibrary,
    ) -> &'a PackageSelection {
        library
            .get(&self.package_id_for_unit(id))
            .map_or(default, |entry| &entry.selection)
    }

    pub fn package_assignments(
        &self,
        default: &PackageSelection,
        library: &ProjectPackageLibrary,
    ) -> PackageAssignments {
        let scopes: Vec<_> = (0..self.windows.len())
            .map(|index| {
                self.package_scope(index).map(|window| PackageScope {
                    tag: window.tag,
                    name: window.title(),
                    package: window.package.expect("configured scope"),
                })
            })
            .collect();
        PackageAssignments {
            scopes: self
                .owners
                .iter()
                .filter_map(|(&unit, &index)| Some((unit, scopes[index].clone()?)))
                .collect(),
            names: std::iter::once((
                PackageId::DEFAULT,
                default.variant.descriptor().display_name.into(),
            ))
            .chain(
                library
                    .iter()
                    .map(|(&id, entry)| (id, entry.display_name().into())),
            )
            .collect(),
        }
    }

    pub fn path(&self, index: usize) -> String {
        let mut path: Vec<_> = std::iter::once(index)
            .chain(self.ancestors(index))
            .map(|i| self.windows[i].title())
            .collect();
        path.reverse();
        path.join(" › ")
    }
}

pub(crate) fn validate_windows(
    windows: &[Subflowsheet],
    fs: &Flowsheet,
    library: &ProjectPackageLibrary,
) -> Result<(), ProjectError> {
    let tree = SubflowsheetTree::new(windows);
    if tree.by_tag.len() != windows.len() || tree.by_tag.contains_key(&0) {
        return Err(ProjectError::Invalid(
            "Each sub-flowsheet needs a unique positive tag.".into(),
        ));
    }
    let mut assigned = BTreeSet::new();
    for (i, window) in windows.iter().enumerate() {
        if let Some(settings) = window.solve_as_block {
            settings
                .options()
                .validate()
                .map_err(|e| ProjectError::Invalid(format!("{}: {}", window.title(), e.message)))?;
        }
        if let Some(id) = window.package
            && id != PackageId::DEFAULT
            && !library.contains_key(&id)
        {
            return Err(ProjectError::Invalid(format!(
                "{} refers to a missing property package.",
                window.title()
            )));
        }
        if window.parent.is_some() && tree.parent(i).is_none() {
            return Err(ProjectError::Invalid(
                "A sub-flowsheet refers to a missing parent.".into(),
            ));
        }
        if tree.depth(i) > MAX_SUBFLOWSHEET_DEPTH {
            return Err(ProjectError::Invalid(format!(
                "Sub-flowsheets must form a tree up to {MAX_SUBFLOWSHEET_DEPTH} levels deep."
            )));
        }
        if window
            .units
            .iter()
            .any(|&id| fs.unit(id).is_none() || !assigned.insert(id))
        {
            return Err(ProjectError::Invalid(
                "Each unit in a sub-flowsheet must exist and belong to only one window.".into(),
            ));
        }
    }
    if (0..windows.len()).any(|i| tree.units(i).take(2).count() < 2) {
        return Err(ProjectError::Invalid(
            "Each sub-flowsheet needs at least two units in its subtree.".into(),
        ));
    }
    Ok(())
}
