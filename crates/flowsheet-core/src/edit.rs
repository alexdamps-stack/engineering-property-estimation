//! Session history and a clipboard for GUI-independent flowsheet edits.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::units::SimpleLogicalSpec;
use crate::units::simple_logical::{
    AuditReference, AuditSource, BalanceSpec, SetSource, SetTarget, SpreadsheetCell,
    SpreadsheetSpec, UserUnitSpec,
};
use crate::{Flowsheet, PortRef, Stream, StreamId, Unit, UnitId, UnitSpec};

const HISTORY_LIMIT: usize = 100;

struct Step<T> {
    label: String,
    inputs: T,
}

/// Reversible commands represented by a bounded stack of input snapshots.
/// Only the inverse is stored. Traversing the history swaps it for the
/// current inputs, forming the inverse command for the opposite direction.
pub struct EditHistory<T, G> {
    undo: VecDeque<Step<T>>,
    redo: Vec<Step<T>>,
    group: Option<G>,
}

impl<T, G> Default for EditHistory<T, G> {
    fn default() -> Self {
        Self {
            undo: VecDeque::new(),
            redo: Vec::new(),
            group: None,
        }
    }
}

impl<T, G: Eq> EditHistory<T, G> {
    /// Runs a command transactionally, recording an inverse only when inputs
    /// actually change. The caller installs the returned inputs on success.
    pub fn apply<R, E>(
        &mut self,
        before: T,
        group: Option<G>,
        command: impl FnOnce(&mut T) -> Result<(R, String), E>,
    ) -> Result<(R, Option<T>), E>
    where
        T: Clone + PartialEq,
    {
        let mut after = before.clone();
        let (value, label) = command(&mut after)?;
        let changed = (after != before).then(|| {
            self.record(label, before, group);
            after
        });
        Ok((value, changed))
    }

    /// Records a successful edit. Consecutive changes in the same active
    /// field keep only the snapshot from before its first change.
    fn record(&mut self, label: String, before: T, group: Option<G>) {
        self.redo.clear();
        if group.is_none() || group != self.group {
            if self.undo.len() == HISTORY_LIMIT {
                self.undo.pop_front();
            }
            self.undo.push_back(Step {
                label,
                inputs: before,
            });
        }
        self.group = group;
    }

    /// Ends coalescing when the active interaction changes or ends.
    pub fn keep_group(&mut self, active: Option<G>) {
        if self.group != active {
            self.group = None;
        }
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.undo.back().map(|step| step.label.as_str())
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(|step| step.label.as_str())
    }

    pub fn undo(&mut self, current: T) -> Option<T> {
        self.group = None;
        let Step { label, inputs } = self.undo.pop_back()?;
        self.redo.push(Step {
            label,
            inputs: current,
        });
        Some(inputs)
    }

    pub fn redo(&mut self, current: T) -> Option<T> {
        self.group = None;
        let Step { label, inputs } = self.redo.pop()?;
        self.undo.push_back(Step {
            label,
            inputs: current,
        });
        Some(inputs)
    }
}

/// A detached copy of selected units and the streams internal to the selection.
#[derive(Clone)]
pub struct UnitClipboard {
    units: Vec<Unit>,
    streams: Vec<Stream>,
}

impl UnitClipboard {
    pub fn copy(fs: &Flowsheet, selection: impl IntoIterator<Item = UnitId>) -> Option<Self> {
        let selection: BTreeSet<_> = selection.into_iter().collect();
        let units: Vec<_> = selection
            .iter()
            .filter_map(|&id| fs.unit(id).cloned())
            .collect();
        if units.is_empty() {
            return None;
        }
        let streams = fs
            .streams()
            .filter(|s| selection.contains(&s.from.unit) && selection.contains(&s.to.unit))
            .cloned()
            .collect();
        Some(Self { units, streams })
    }

    /// Pastes atomically and returns old-to-new ids so callers can attach
    /// project inputs such as feed fractions and layout. Logical links to
    /// copied objects are remapped; links out of the selection are cleared.
    pub fn paste(&self, fs: &mut Flowsheet) -> Result<BTreeMap<UnitId, UnitId>, String> {
        let mut candidate = fs.clone();
        let mut units = BTreeMap::new();
        let mut tags: BTreeSet<String> = fs
            .units()
            .chain(&self.units)
            .map(|unit| unit.name.clone())
            .collect();
        for unit in &self.units {
            let id = candidate
                .try_add_unit(unit.kind)
                .map_err(|e| e.to_string())?;
            let generated = &candidate.unit(id).expect("new unit").name;
            if !tags.insert(generated.clone()) {
                // A custom tag can occupy a generated name.
                let tag = (1..)
                    .map(|n| format!("{generated} ({n})"))
                    .find(|tag| tags.insert(tag.clone()))
                    .expect("available tag");
                candidate.rename_unit(id, tag);
            }
            candidate
                .try_set_spec(id, unit.spec.clone())
                .map_err(|e| e.to_string())?;
            units.insert(unit.id, id);
        }
        let mut streams = BTreeMap::new();
        for stream in &self.streams {
            let from = PortRef::new(units[&stream.from.unit], stream.from.port);
            let to = PortRef::new(units[&stream.to.unit], stream.to.port);
            let id = candidate.connect(from, to).map_err(|e| e.to_string())?;
            candidate.set_stream_utility(id, stream.utility);
            streams.insert(stream.id, id);
        }
        let links = Links {
            units: &units,
            streams: &streams,
        };
        for unit in &self.units {
            let mut spec = unit.spec.clone();
            links.remap(&mut spec);
            candidate
                .try_set_spec(units[&unit.id], spec)
                .map_err(|e| e.to_string())?;
        }
        *fs = candidate;
        Ok(units)
    }
}

struct Links<'a> {
    units: &'a BTreeMap<UnitId, UnitId>,
    streams: &'a BTreeMap<StreamId, StreamId>,
}

impl Links<'_> {
    fn target(&self, mut target: SetTarget) -> Option<SetTarget> {
        target.unit = *self.units.get(&target.unit)?;
        Some(target)
    }

    fn source(&self, mut source: SetSource) -> Option<SetSource> {
        match &mut source {
            SetSource::UnitDuty(unit) | SetSource::SpreadsheetCell { sheet: unit, .. } => {
                *unit = *self.units.get(unit)?;
            }
            SetSource::MaterialStream { stream, .. } => *stream = *self.streams.get(stream)?,
        }
        Some(source)
    }

    fn audit(&self, references: &mut Vec<AuditReference>) {
        references.retain_mut(|reference| {
            let mapped = match reference.source {
                AuditSource::UnitTerms(unit) => {
                    self.units.get(&unit).copied().map(AuditSource::UnitTerms)
                }
                AuditSource::Material(stream) => self
                    .streams
                    .get(&stream)
                    .copied()
                    .map(AuditSource::Material),
                AuditSource::Energy(stream) => {
                    self.streams.get(&stream).copied().map(AuditSource::Energy)
                }
            };
            if let Some(source) = mapped {
                reference.source = source;
                true
            } else {
                false
            }
        });
    }

    fn sheet(&self, sheet: &mut SpreadsheetSpec) {
        for cell in sheet.cells.values_mut() {
            match cell {
                SpreadsheetCell::Specification(target) => {
                    *target = target.and_then(|target| self.target(target));
                }
                SpreadsheetCell::Material { stream, .. } | SpreadsheetCell::Energy { stream } => {
                    *stream = stream.and_then(|id| self.streams.get(&id).copied());
                }
                _ => {}
            }
        }
    }

    fn remap(&self, spec: &mut UnitSpec) {
        let UnitSpec::SimpleLogical(spec) = spec else {
            return;
        };
        match spec {
            SimpleLogicalSpec::Set(spec) => {
                spec.source = spec.source.and_then(|source| self.source(source));
                spec.target = spec.target.and_then(|target| self.target(target));
            }
            SimpleLogicalSpec::Adjust(spec) => {
                spec.measurement = spec.measurement.and_then(|source| self.source(source));
                spec.adjustable = spec.adjustable.and_then(|target| self.target(target));
            }
            SimpleLogicalSpec::Balance(BalanceSpec::Audit { references }) => {
                self.audit(references);
            }
            SimpleLogicalSpec::Balance(BalanceSpec::SolveTotalMolarFlow(spec)) => {
                self.audit(&mut spec.references);
                spec.adjustable = spec.adjustable.and_then(|target| self.target(target));
            }
            SimpleLogicalSpec::Spreadsheet(spec) => self.sheet(spec),
            SimpleLogicalSpec::UserUnit(UserUnitSpec::Calculator(spec)) => {
                self.sheet(&mut spec.sheet);
                spec.outputs.retain(|_, target| {
                    if let Some(mapped) = self.target(*target) {
                        *target = mapped;
                        true
                    } else {
                        false
                    }
                });
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MAX_IDENTIFIER, PressureSpec, UnitKind};

    fn step<T>(
        fs: &mut Flowsheet,
        history: &mut EditHistory<Flowsheet, ()>,
        label: &str,
        command: impl FnOnce(&mut Flowsheet) -> T,
    ) -> T {
        let before = fs.clone();
        let (value, after) = history
            .apply(before.clone(), None, |candidate| {
                Ok::<_, std::convert::Infallible>((command(candidate), label.into()))
            })
            .unwrap();
        *fs = after.unwrap();
        let after = fs.clone();
        assert_eq!(history.undo_label(), Some(label));
        assert_eq!(history.undo(after.clone()).unwrap(), before);
        assert_eq!(history.redo_label(), Some(label));
        assert_eq!(history.redo(before).unwrap(), after);
        value
    }

    #[test]
    fn graph_commands_round_trip_with_their_inverses() {
        let mut fs = Flowsheet::new();
        let feed = fs.add_unit(UnitKind::Feed);
        let mut history = EditHistory::default();
        let valve = step(&mut fs, &mut history, "place valve", |fs| {
            fs.add_unit(UnitKind::Valve)
        });
        let stream = step(&mut fs, &mut history, "connect", |fs| {
            fs.connect(PortRef::new(feed, 0), PortRef::new(valve, 0))
                .unwrap()
        });
        step(&mut fs, &mut history, "rename stream", |fs| {
            fs.rename_stream(stream, "Fuel")
        });
        step(&mut fs, &mut history, "rename unit", |fs| {
            fs.rename_unit(valve, "PCV-1")
        });
        step(&mut fs, &mut history, "edit specification", |fs| {
            fs.try_set_spec(
                valve,
                UnitSpec::Valve {
                    pressure: PressureSpec::OutletPressure(Some(200_000.0)),
                },
            )
            .unwrap()
        });
        step(&mut fs, &mut history, "disconnect", |fs| {
            fs.disconnect(stream).unwrap()
        });
        step(&mut fs, &mut history, "reconnect", |fs| {
            fs.connect(PortRef::new(feed, 0), PortRef::new(valve, 0))
                .unwrap()
        });
        step(&mut fs, &mut history, "delete valve", |fs| {
            fs.remove_unit(valve).unwrap()
        });
    }

    #[test]
    fn undo_branches_keep_ids_monotonic_and_empty_edits_preserve_redo() {
        let mut fs = Flowsheet::new();
        let mut history = EditHistory::<_, ()>::default();
        let original = step(&mut fs, &mut history, "place feed", |fs| {
            fs.add_unit(UnitKind::Feed)
        });
        let revision = fs.revision();
        fs.restore_edit(history.undo(fs.clone()).unwrap());
        assert!(fs.revision() > revision);
        let no_change = history.apply(fs.clone(), None, |_| Ok::<_, ()>(((), "no change".into())));
        assert!(no_change.unwrap().1.is_none());
        let rejected = history.apply(fs.clone(), None, |candidate| {
            candidate.add_unit(UnitKind::Feed);
            Err::<((), String), _>("rejected")
        });
        assert_eq!(rejected.unwrap_err(), "rejected");
        assert_eq!(history.redo_label(), Some("place feed"));
        let replacement = step(&mut fs, &mut history, "place valve", |fs| {
            fs.add_unit(UnitKind::Valve)
        });
        assert!(replacement > original);
        assert!(history.redo_label().is_none());
    }

    #[test]
    fn paste_keeps_specs_and_internal_connections_and_is_reversible() {
        use crate::units::simple_logical::{SetSpec, SetTargetField};
        let mut fs = Flowsheet::new();
        let feed = fs.add_unit(UnitKind::Feed);
        let valve = fs.add_unit(UnitKind::Valve);
        let product = fs.add_unit(UnitKind::Product);
        let set = fs.add_unit(UnitKind::Set);
        let internal = fs
            .connect(PortRef::new(feed, 0), PortRef::new(valve, 0))
            .unwrap();
        fs.connect(PortRef::new(valve, 1), PortRef::new(product, 0))
            .unwrap();
        fs.try_set_spec(
            set,
            UnitSpec::SimpleLogical(SimpleLogicalSpec::Set(SetSpec {
                source: Some(SetSource::MaterialStream {
                    stream: internal,
                    property: crate::units::simple_logical::SetStreamProperty::Pressure,
                }),
                target: Some(SetTarget {
                    unit: valve,
                    field: SetTargetField::OutletPressure,
                }),
            })),
        )
        .unwrap();

        let clipboard = UnitClipboard::copy(&fs, [feed, valve, set]).unwrap();
        let mut history = EditHistory::default();
        let ids = step(&mut fs, &mut history, "paste units", |fs| {
            clipboard.paste(fs).unwrap()
        });
        let new_stream = fs.stream_at(PortRef::new(ids[&feed], 0)).unwrap();
        assert_eq!(new_stream.to, PortRef::new(ids[&valve], 0));
        assert_eq!(fs.streams().count(), 3);
        assert_ne!(
            fs.unit(ids[&feed]).unwrap().name,
            fs.unit(feed).unwrap().name
        );
        assert_eq!(
            fs.unit(ids[&valve]).unwrap().spec,
            fs.unit(valve).unwrap().spec
        );
        let copied_set = SetSpec::of(&fs.unit(ids[&set]).unwrap().spec).unwrap();
        assert!(
            matches!(copied_set.source, Some(SetSource::MaterialStream { stream, .. }) if stream == new_stream.id)
        );
        assert_eq!(copied_set.target.unwrap().unit, ids[&valve]);

        let single = UnitClipboard::copy(&fs, [set]).unwrap();
        let ids = step(&mut fs, &mut history, "duplicate set", |fs| {
            single.paste(fs).unwrap()
        });
        let copied_set = SetSpec::of(&fs.unit(ids[&set]).unwrap().spec).unwrap();
        assert_eq!((copied_set.source, copied_set.target), (None, None));
    }

    #[test]
    fn paste_does_not_reuse_the_copied_tag_after_deletion() {
        let mut fs = Flowsheet::new();
        let feed = fs.add_unit(UnitKind::Feed);
        fs.rename_unit(feed, "F-101");
        let clipboard = UnitClipboard::copy(&fs, [feed]).unwrap();
        fs.remove_unit(feed);
        let copied = clipboard.paste(&mut fs).unwrap()[&feed];
        assert_ne!(fs.unit(copied).unwrap().name, "F-101");
    }

    #[test]
    fn paste_at_identifier_limit_is_atomic() {
        let mut fs = Flowsheet::new();
        let a = fs.add_unit(UnitKind::Feed);
        let b = fs.add_unit(UnitKind::Product);
        let clipboard = UnitClipboard::copy(&fs, [a, b]).unwrap();
        let mut unit = fs.unit(a).unwrap().clone();
        unit.id = UnitId(MAX_IDENTIFIER - 1);
        let mut fs = Flowsheet::restore([unit], []).unwrap();
        let before = fs.clone();
        assert!(clipboard.paste(&mut fs).is_err());
        assert_eq!(fs, before);
    }
}
