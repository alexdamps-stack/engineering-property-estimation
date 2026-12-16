//! Adapter between desktop state and the GUI-independent edit history.

use std::path::Path;

use eframe::egui::{Id, Pos2, Rect, Vec2, pos2};
use flowsheet_core::{ReactionLibrary, RecycleSolver, UnitId};
use flowsheet_project::{
    EditInputs, InventoryControlStudy, ProjectClipboard, SubflowsheetTemplate, SubflowsheetTree,
};

use super::{Editor, FeedbackAction, Selection};
use crate::view::{snap, unit_block_rect};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Arrangement {
    Left,
    Centre,
    Right,
    Top,
    Middle,
    Bottom,
    Horizontal,
    Vertical,
}

impl Arrangement {
    pub(crate) const ALL: [Self; 8] = [
        Self::Left,
        Self::Centre,
        Self::Right,
        Self::Top,
        Self::Middle,
        Self::Bottom,
        Self::Horizontal,
        Self::Vertical,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Left => "Align left",
            Self::Centre => "Align centre",
            Self::Right => "Align right",
            Self::Top => "Align top",
            Self::Middle => "Align middle",
            Self::Bottom => "Align bottom",
            Self::Horizontal => "Distribute horizontally",
            Self::Vertical => "Distribute vertically",
        }
    }

    pub(crate) fn minimum_units(self) -> usize {
        if matches!(self, Self::Horizontal | Self::Vertical) {
            3
        } else {
            2
        }
    }

    fn horizontal(self) -> bool {
        matches!(
            self,
            Self::Left | Self::Centre | Self::Right | Self::Horizontal
        )
    }

    fn axis(self, point: Pos2) -> f32 {
        if self.horizontal() { point.x } else { point.y }
    }

    fn edge(self, rect: Rect) -> f32 {
        self.axis(match self {
            Self::Left | Self::Top => rect.min,
            Self::Right | Self::Bottom => rect.max,
            _ => rect.center(),
        })
    }

    fn place(self, center: Pos2, coordinate: f32) -> Pos2 {
        let aligned = snap(pos2(coordinate, 0.0)).x;
        if self.horizontal() {
            pos2(aligned, center.y)
        } else {
            pos2(center.x, aligned)
        }
    }
}

impl Editor {
    pub(crate) fn keep_edit_group(&mut self, field: Option<Id>) {
        self.history.keep_group(field);
    }

    fn edit_inputs(&self) -> EditInputs {
        EditInputs {
            flowsheet: self.fs.clone(),
            package: self.package.clone(),
            package_library: self.package_library.clone(),
            recycle_solver: self.recycle_solver,
            feeds: self.feeds.clone(),
            layout: self
                .layout
                .iter()
                .map(|(&id, p)| (id, [p.x, p.y]))
                .collect(),
            subflowsheets: self.subflowsheets.clone(),
            module_layout: self.module_layout.clone(),
            control_valve_sizing: self.control_valve_sizing.clone(),
            utilities: self.utilities.clone(),
            inventory_control: self.inventory_control,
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
        let package_changed = self.package != inputs.package;
        self.package = inputs.package;
        let changed: std::collections::BTreeSet<_> = self
            .package_library
            .iter()
            .filter_map(|(id, old)| {
                inputs
                    .package_library
                    .get(id)
                    .is_none_or(|new| old.selection != new.selection)
                    .then_some(*id)
            })
            .collect();
        if !changed.is_empty() {
            self.cancel_solve();
            if let Some(results) = &mut self.results {
                results.retain_packages(|id| !changed.contains(&id));
            }
            self.clipboard = None;
        }
        self.package_library = inputs.package_library;
        if package_changed {
            self.set_auto_solve(self.auto_solve);
        }
        self.recycle_solver = inputs.recycle_solver;
        self.feeds = inputs.feeds;
        self.layout = inputs
            .layout
            .into_iter()
            .map(|(id, [x, y])| (id, pos2(x, y)))
            .collect();
        self.utilities = inputs.utilities;
        self.subflowsheets = inputs.subflowsheets;
        self.module_layout = inputs.module_layout;
        self.control_valve_sizing = inputs.control_valve_sizing;
        self.inventory_control = inputs.inventory_control;
        if from_history {
            self.inventory_control_session = Default::default();
        } else {
            self.inventory_control_session.pause();
        }
        self.fingerprint_cache = None;
        self.modified_cache.get_mut().take();
    }

    pub(crate) fn edit<T, E>(
        &mut self,
        field: Option<Id>,
        command: impl FnOnce(&mut EditInputs) -> Result<(T, String), E>,
    ) -> Result<T, E> {
        let before = self.edit_inputs();
        let (value, changed) = self.history.apply(before, field, |inputs| {
            let result = command(inputs)?;
            if self.subflowsheets != inputs.subflowsheets
                && (self.subflowsheets.iter().any(|w| w.package.is_some())
                    || inputs.subflowsheets.iter().any(|w| w.package.is_some()))
                && let Some(default) = &inputs.package
            {
                let old = SubflowsheetTree::new(&self.subflowsheets);
                let new = SubflowsheetTree::new(&inputs.subflowsheets);
                for (&id, fractions) in &mut inputs.feeds {
                    if self.feeds.get(&id) != Some(fractions) {
                        continue;
                    }
                    let source = &old
                        .package_for_unit(id, default, &self.package_library)
                        .components;
                    let target = &new
                        .package_for_unit(id, default, &inputs.package_library)
                        .components;
                    if source != target {
                        *fractions =
                            flowsheet_project::remap_feed_fractions(source, target, fractions);
                    }
                }
            }
            Ok(result)
        })?;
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

    pub(crate) fn set_inventory_control(
        &mut self,
        label: &str,
        group: Option<Id>,
        study: InventoryControlStudy,
    ) {
        self.edit_infallible(label.into(), group, |inputs| {
            inputs.inventory_control = Some(study);
        });
    }

    pub(crate) fn set_recycle_solver(&mut self, solver: RecycleSolver) {
        if self.recycle_solver != solver {
            self.edit_infallible("recycle method".into(), None, |inputs| {
                inputs.recycle_solver = solver;
            });
            self.cancel_solve();
            self.last_attempt = None;
            self.failure = None;
        }
    }

    pub(crate) fn replace_reactions(
        &mut self,
        reactions: ReactionLibrary,
        label: &str,
        field: Option<Id>,
    ) {
        self.edit_infallible(label.into(), field, |inputs| {
            inputs.flowsheet.set_reactions(reactions)
        });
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
        let old_fs = self.fs.clone();
        let old_fps = self.fingerprints();
        self.apply_edit_inputs(inputs, true);
        let fps = self.fingerprints();
        if old_fps != fps {
            self.cancel_solve();
            self.last_attempt = None;
            self.failure = None;
            if let Some(results) = &mut self.results {
                results.discard_revalidated(&old_fs, &old_fps, &self.fs, &fps);
                self.result_revision = self.result_revision.wrapping_add(1);
            }
        }
        self.status = None;
        self.retain_existing_selection();
    }

    pub(crate) fn move_selection(&mut self, offset: Vec2, group: Option<Id>) {
        if offset == Vec2::ZERO {
            return;
        }
        let units: Vec<_> = self
            .selected_units()
            .filter_map(|id| Some((id, *self.layout.get(&id)? + offset)))
            .collect();
        let label = match units.as_slice() {
            [] => return,
            [(id, _)] => format!("move {}", self.fs.unit(*id).expect("selected unit").name),
            _ => "move selection".into(),
        };
        self.set_unit_positions(units, label, group);
    }

    fn set_unit_positions(
        &mut self,
        positions: impl IntoIterator<Item = (UnitId, Pos2)>,
        label: String,
        group: Option<Id>,
    ) {
        self.edit_infallible(label, group, |inputs| {
            for (id, center) in positions {
                inputs.layout.insert(id, [center.x, center.y]);
            }
        });
    }

    pub(crate) fn arrange_selection(&mut self, arrangement: Arrangement) {
        let mut blocks: Vec<_> = self
            .selected_units()
            .filter_map(|id| {
                Some((
                    id,
                    unit_block_rect(self.fs.unit(id)?, *self.layout.get(&id)?),
                ))
            })
            .collect();
        if blocks.len() < arrangement.minimum_units() {
            return;
        }
        let label = arrangement.label().to_lowercase();
        let axis = |point| arrangement.axis(point);
        let span = |rect: Rect| axis(rect.max) - axis(rect.min);
        let positions = if matches!(arrangement, Arrangement::Horizontal | Arrangement::Vertical) {
            // Keep the outside blocks in place and space the intervening edges
            // evenly, allowing negative gaps when the selection is crowded.
            blocks.sort_by(|(a_id, a), (b_id, b)| {
                axis(a.center())
                    .total_cmp(&axis(b.center()))
                    .then(a_id.cmp(b_id))
            });
            let first = blocks.first().expect("enough blocks").1;
            let last = blocks.last().expect("enough blocks").1;
            let inside_span: f32 = blocks[1..blocks.len() - 1]
                .iter()
                .map(|(_, rect)| span(*rect))
                .sum();
            let gap = (axis(last.min) - axis(first.max) - inside_span) / (blocks.len() - 1) as f32;
            let mut edge = axis(first.min);
            blocks
                .into_iter()
                .map(|(id, rect)| {
                    let center = rect.center();
                    let position = arrangement.place(center, edge + axis(center) - axis(rect.min));
                    edge += span(rect) + gap;
                    (id, position)
                })
                .collect::<Vec<_>>()
        } else {
            let bounds = blocks
                .iter()
                .fold(Rect::NOTHING, |bounds, (_, rect)| bounds.union(*rect));
            let target = arrangement.edge(bounds);
            blocks
                .into_iter()
                .map(|(id, rect)| {
                    let center = rect.center();
                    let aligned = axis(center) + target - arrangement.edge(rect);
                    (id, arrangement.place(center, aligned))
                })
                .collect()
        };
        self.set_unit_positions(positions, label, None);
    }

    pub fn can_copy(&self) -> bool {
        self.selected_units().any(|id| self.fs.unit(id).is_some())
    }

    pub fn can_paste(&self) -> bool {
        self.clipboard.is_some()
    }

    /// Copies the selected canvas units. The returned tag is a text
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

    pub(crate) fn save_subflowsheet_template(
        &mut self,
        tag: u64,
        path: &Path,
    ) -> Result<(), String> {
        SubflowsheetTemplate::capture(&self.edit_inputs(), tag)?.save(path)?;
        self.report_action(
            FeedbackAction::SaveSubflowsheetTemplate,
            Ok(format!("Saved template to {}.", path.display())),
        );
        Ok(())
    }

    pub(crate) fn insert_subflowsheet_template(&mut self, path: &Path) -> Result<(), String> {
        let template = SubflowsheetTemplate::load(path)?;
        let (min, max) = template.layout_bounds();
        let center = pos2(min[0].midpoint(max[0]), min[1].midpoint(max[1]));
        let offset = self.content_bounds().map_or_else(
            || -center.to_vec2(),
            |bounds| pos2(bounds.right() + 120.0, bounds.center().y) - pos2(min[0], center.y),
        );
        let inserted = self.edit(None, |inputs| {
            let inserted = template.insert(inputs, [offset.x, offset.y])?;
            Ok::<_, String>((inserted, "insert sub-flowsheet template".into()))
        })?;
        let index = SubflowsheetTree::new(&self.subflowsheets)
            .by_tag(inserted.tag)
            .expect("inserted window");
        self.select_window(index);
        if self.canvas_rect.is_positive() {
            let placed = self.viewport.to_screen(self.canvas_rect, center + offset);
            self.viewport.pan += self.canvas_rect.center() - placed;
        }
        let title = self.subflowsheets[index].title();
        let mut message = format!("Inserted {title}.");
        for (kind, renamed) in [
            ("Reaction set", inserted.renamed_sets),
            ("Reaction", inserted.renamed_reactions),
        ] {
            for (old, new) in renamed {
                message.push_str(&format!("\n{kind} “{old}” imported as “{new}”."));
            }
        }
        self.report_action(FeedbackAction::InsertSubflowsheetTemplate, Ok(message));
        Ok(())
    }

    pub fn duplicate(&mut self) -> Option<UnitId> {
        let (tag, clipboard) = self.copy_selection()?;
        self.insert_copy(&clipboard, format!("duplicate {tag}"), None)
    }

    fn copy_selection(&self) -> Option<(String, ProjectClipboard)> {
        let units: Vec<_> = self.selected_units().collect();
        let tag = match units.as_slice() {
            [] => return None,
            [id] => {
                let unit = self.fs.unit(*id)?;
                if unit.name.trim().is_empty() {
                    unit.kind.label().to_owned()
                } else {
                    unit.name.replace("\r\n", "\n")
                }
            }
            _ => format!("{} units", units.len()),
        };
        let windows = self.window_selection().windows;
        Some((
            tag,
            self.edit_inputs()
                .copy_with_subflowsheets(&units, windows)?,
        ))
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
                    .ok_or("Could not place the copied equipment near its original position.")?
            };
            let units = inputs.paste(clipboard, [offset, offset])?;
            if let (Some(id), Some(center)) = (units.values().next(), center) {
                let [x, y] = inputs.layout[id];
                for id in units.values() {
                    let [x_new, y_new] = inputs.layout.get_mut(id).expect("pasted position");
                    *x_new += center.x - x;
                    *y_new += center.y - y;
                }
            }
            Ok::<_, String>((units, label))
        });
        match result {
            Ok(units) => {
                let id = units.values().next().copied();
                self.replace_selection(units.into_values().map(Selection::Unit));
                id
            }
            Err(error) => {
                self.status = Some(error);
                None
            }
        }
    }
}

#[cfg(test)]
fn sized_valve_line() -> (flowsheet_project::Project, UnitId) {
    use flowsheet_core::{PortRef, PressureSpec, UnitKind, UnitSpec};
    use flowsheet_project::{ControlValveSizingBasis, PackageChoice, PackageSelection, Project};
    let mut project = Project::new(PackageSelection::zero_interactions(
        PackageChoice::PengRobinson,
        vec!["propane".into()],
        "Pure component test",
    ));
    let fs = &mut project.flowsheet;
    let feed = fs.add_unit(UnitKind::Feed);
    let valve = fs.add_unit(UnitKind::Valve);
    let product = fs.add_unit(UnitKind::Product);
    fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(280.0),
            pressure_pa: Some(1e6),
            molar_flow_mol_s: Some(50.0),
        },
    );
    fs.set_spec(
        valve,
        UnitSpec::Valve {
            pressure: PressureSpec::OutletPressure(Some(9e5)),
        },
    );
    fs.connect(PortRef::new(feed, 0), PortRef::new(valve, 0))
        .unwrap();
    fs.connect(PortRef::new(valve, 1), PortRef::new(product, 0))
        .unwrap();
    project.feeds.insert(feed, vec![1.0]);
    let basis = ControlValveSizingBasis {
        reference: "Synthetic factors".into(),
        liquid_pressure_recovery_factor: 0.8,
        incipient_cavitation_ratio: 0.5,
        flow_margin_fraction: 0.2,
        pressure_margin_pa: 1e4,
    };
    project.control_valve_sizing.insert(valve, basis);
    (project, valve)
}

#[test]
fn valve_basis_history_invalidates_only_the_estimate() {
    let (project, valve) = sized_valve_line();
    let original = project.fingerprints();
    let mut ed = Editor::default();
    ed.load_project(project);
    ed.edit_infallible("change valve margin".into(), None, |inputs| {
        inputs
            .control_valve_sizing
            .get_mut(&valve)
            .unwrap()
            .flow_margin_fraction = 0.3;
    });
    let revised = ed.fingerprints();
    assert_ne!(original.combined(), revised.combined());
    assert_eq!(original.units, revised.units);
    for (restore, expected) in [
        (Editor::undo as fn(&mut Editor) -> bool, original),
        (Editor::redo, revised),
    ] {
        ed.start_solve(None);
        ed.wait_for_solve();
        let report = &ed.results.as_ref().unwrap().units[&valve].control_valve_sizing;
        assert!(report.as_ref().unwrap().outcome.is_ok());
        assert!(restore(&mut ed));
        assert_eq!(ed.fingerprints(), expected);
        assert_eq!(ed.to_project().unwrap().fingerprints(), expected);
        assert!(
            ed.results.as_ref().unwrap().units[&valve]
                .control_valve_sizing
                .is_none()
        );
        assert!(ed.last_attempt.is_none());
    }
}

#[test]
fn valve_basis_follows_clipboard_history_and_template_ids() {
    use flowsheet_core::UnitKind;
    use flowsheet_project::{Project, solve_project};
    let (project, valve) = sized_valve_line();
    let basis = project.control_valve_sizing[&valve].clone();
    let estimate = |p: &Project, id| {
        solve_project(
            p,
            &p.package.prepare().unwrap(),
            |_| std::ops::ControlFlow::Continue(()),
            0,
        )
        .unwrap()
        .units[&id]
            .control_valve_sizing
            .clone()
            .unwrap()
            .outcome
            .unwrap()
    };
    let expected = estimate(&project, valve);
    let mut ed = Editor::default();
    ed.load_project(project);
    ed.selection = Some(Selection::Unit(valve));
    let duplicate = ed.duplicate().unwrap();
    assert_ne!(duplicate, valve);
    assert_eq!(ed.control_valve_sizing[&duplicate], basis);
    ed.delete_selection();
    assert!(!ed.control_valve_sizing.contains_key(&duplicate));
    assert!(ed.undo());
    assert_eq!(ed.control_valve_sizing[&duplicate], basis);
    assert!(ed.undo());
    ed.select_all();
    ed.create_window();
    let template =
        SubflowsheetTemplate::capture(&ed.edit_inputs(), ed.subflowsheets[0].tag).unwrap();
    let template = SubflowsheetTemplate::from_json(&template.to_json().unwrap()).unwrap();
    let mut inputs = ed.edit_inputs();
    template.insert(&mut inputs, [200.0, 0.0]).unwrap();
    assert_eq!(inputs.control_valve_sizing.len(), 2);
    for u in inputs
        .flowsheet
        .units()
        .filter(|u| u.kind == UnitKind::Valve)
    {
        assert_eq!(inputs.control_valve_sizing[&u.id], basis);
    }
    ed.cut().unwrap();
    assert!(ed.control_valve_sizing.is_empty());
    ed.paste().unwrap();
    let reopened = Project::from_json(&ed.to_project().unwrap().to_json().unwrap()).unwrap();
    let pasted = reopened
        .flowsheet
        .units()
        .find(|u| u.kind == UnitKind::Valve)
        .unwrap()
        .id;
    assert_ne!(pasted, valve);
    assert_eq!(reopened.control_valve_sizing[&pasted], basis);
    assert_eq!(estimate(&reopened, pasted), expected);
}
