//! Engineering and presentation changes between two editable projects.

use std::collections::{BTreeMap, BTreeSet};

use flowsheet_core::{PortMedium, PortRef, Stream, Unit};
use serde::Serialize;
use serde_json::Value;

use crate::Project;
use crate::project::module_assembly;
use crate::reactor_records::ReactionLibraryRecord;
use crate::records::SpecRecord;
use crate::review::ReviewObject;

/// One changed field on a project or a persistent object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevisionChange {
    pub object: String,
    pub field: String,
    pub before: String,
    pub after: String,
    pub identity: ReviewObject,
    /// JSON Pointer relative to the identified object, including diff-only
    /// fields such as `/presence` and `/canvas_position`.
    pub field_path: String,
    pub kind: RevisionChangeKind,
    /// Name and type for an object added to or removed from the project.
    present_object: Option<String>,
    structured_values: [Option<Value>; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevisionChangeKind {
    Added,
    Removed,
    Changed,
}

impl RevisionChangeKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Added => "Added",
            Self::Removed => "Removed",
            Self::Changed => "Changed",
        }
    }

    fn from_presence(before: bool, after: bool) -> Self {
        match (before, after) {
            (false, true) => Self::Added,
            (true, false) => Self::Removed,
            _ => Self::Changed,
        }
    }
}

impl RevisionChange {
    pub fn presence_label(&self) -> Option<String> {
        Some(format!(
            "{}: {}",
            self.kind.label(),
            self.present_object.as_ref()?
        ))
    }

    /// Numbers and compound records used to display quantities in local units.
    pub fn structured_values(&self) -> [Option<&Value>; 2] {
        self.structured_values.each_ref().map(Option::as_ref)
    }
}

#[derive(Clone, Copy)]
struct Target<'a>(ReviewObject, &'a str);

/// Compares editable inputs and presentation settings by persistent object ID.
///
/// Specification paths use the project records' field names and canonical
/// units, regardless of the selected display unit set.
pub fn compare_projects(before: &Project, after: &Project) -> Vec<RevisionChange> {
    let mut changes = Changes::default();
    let project = Target(ReviewObject::Project, "Project");
    changes.record(
        project,
        "Property package",
        "/package",
        &before.package,
        &after.package,
    );
    changes.record(
        project,
        "Display units",
        "/display_units",
        &before.display_units,
        &after.display_units,
    );
    changes.record(
        project,
        "Inventory control study",
        "/inventory_control",
        &before.inventory_control,
        &after.inventory_control,
    );

    let units = |project: &Project| {
        project
            .flowsheet
            .units()
            .map(|u| u.id)
            .collect::<BTreeSet<_>>()
    };
    for &id in units(before).union(&units(after)) {
        let left = before.flowsheet.unit(id);
        let right = after.flowsheet.unit(id);
        let object = format!("Unit {}", id.0);
        let identity = ReviewObject::Unit(id.0);
        match (left, right) {
            (Some(left), Some(right)) => changes.unit(
                Target(identity, &format!("{object} ({})", right.name)),
                left,
                right,
                before,
                after,
            ),
            _ => changes.presence(
                Target(identity, &object),
                left.map(|u| u.name.as_str()),
                right.map(|u| u.name.as_str()),
                left.or(right).map(|u| u.kind.label()).unwrap_or("Unit"),
            ),
        }
    }

    let streams = |project: &Project| {
        project
            .flowsheet
            .streams()
            .map(|s| s.id)
            .collect::<BTreeSet<_>>()
    };
    for &id in streams(before).union(&streams(after)) {
        let left = before.flowsheet.stream(id);
        let right = after.flowsheet.stream(id);
        let object = format!("Stream {}", id.0);
        let identity = ReviewObject::Stream(id.0);
        let stream_kind = || match after
            .flowsheet
            .stream_medium(id)
            .or_else(|| before.flowsheet.stream_medium(id))
        {
            Some(PortMedium::Material) => "Material stream",
            Some(PortMedium::Energy) => "Energy stream",
            None => "Stream",
        };
        match (left, right) {
            (Some(left), Some(right)) => changes.stream(
                Target(identity, &format!("{object} ({})", right.name)),
                left,
                right,
                before,
                after,
            ),
            _ => changes.presence(
                Target(identity, &object),
                left.map(|s| s.name.as_str()),
                right.map(|s| s.name.as_str()),
                stream_kind(),
            ),
        }
    }

    changes.reactions(before, after);
    let utilities = |project: &Project| {
        let mut catalog = project.utilities.clone();
        catalog.retain_existing_streams(&project.flowsheet);
        catalog
    };
    changes.record(
        project,
        "Utility catalog",
        "/utilities",
        &utilities(before),
        &utilities(after),
    );
    changes.0
}

#[derive(Default)]
struct Changes(Vec<RevisionChange>);

impl Changes {
    fn push(
        &mut self,
        target: Target<'_>,
        field: &str,
        path: &str,
        before: String,
        after: String,
    ) -> Option<&mut RevisionChange> {
        if before != after {
            self.0.push(RevisionChange {
                object: target.1.into(),
                field: field.into(),
                before,
                after,
                identity: target.0,
                field_path: path.into(),
                kind: RevisionChangeKind::Changed,
                present_object: None,
                structured_values: [None, None],
            });
            return self.0.last_mut();
        }
        None
    }

    fn presence(
        &mut self,
        target: Target<'_>,
        before: Option<&str>,
        after: Option<&str>,
        object_type: &str,
    ) {
        if let Some(change) = self.push(
            target,
            "Presence",
            "/presence",
            before.map_or_else(|| "Absent".into(), |name| format!("Present ({name})")),
            after.map_or_else(|| "Absent".into(), |name| format!("Present ({name})")),
        ) {
            change.kind = RevisionChangeKind::from_presence(before.is_some(), after.is_some());
            change.present_object = before
                .or(after)
                .map(|name| format!("{name} ({object_type})"));
        }
    }

    fn unit(
        &mut self,
        target: Target<'_>,
        left: &Unit,
        right: &Unit,
        before: &Project,
        after: &Project,
    ) {
        let id = left.id;
        let _ = self.push(
            target,
            "Name",
            "/name",
            left.name.clone(),
            right.name.clone(),
        );
        let _ = self.push(
            target,
            "Kind",
            "/kind",
            left.kind.label().into(),
            right.kind.label().into(),
        );
        self.record(
            target,
            "Specification",
            "/spec",
            &SpecRecord::from(&left.spec),
            &SpecRecord::from(&right.spec),
        );
        self.record(
            target,
            "Control valve sizing",
            "/control_valve_sizing",
            &before.control_valve_sizing.get(&id),
            &after.control_valve_sizing.get(&id),
        );
        self.record(
            target,
            "Feed mole fractions",
            "/feed_mole_fractions",
            &before.feeds.get(&id),
            &after.feeds.get(&id),
        );
        self.position(
            target,
            "Canvas position",
            "/canvas_position",
            before.layout.get(&id),
            after.layout.get(&id),
        );

        let module_positions = |project: &Project| {
            let mut positions = BTreeMap::new();
            if let Some(model) = module_assembly(&project.flowsheet, id)
                && let Some(layout) = project.module_layout.get(&id)
            {
                positions.extend(
                    model
                        .modules
                        .iter()
                        .filter_map(|module| layout.get(&module.id).map(|p| (module.id, *p))),
                );
            }
            positions
        };
        let left = module_positions(before);
        let right = module_positions(after);
        let modules: BTreeSet<_> = left.keys().chain(right.keys()).copied().collect();
        for module in modules {
            self.position(
                target,
                &format!("Module {module} canvas position"),
                &format!("/modules/{module}/canvas_position"),
                left.get(&module),
                right.get(&module),
            );
        }
    }

    fn position(
        &mut self,
        target: Target<'_>,
        field: &str,
        path: &str,
        before: Option<&[f32; 2]>,
        after: Option<&[f32; 2]>,
    ) {
        let text = |p: Option<&[f32; 2]>| match p {
            Some([x, y]) => format!("({x}, {y})"),
            None => "Unset".into(),
        };
        if let Some(change) = self.push(target, field, path, text(before), text(after)) {
            change.kind = RevisionChangeKind::from_presence(before.is_some(), after.is_some());
        }
    }

    fn stream(
        &mut self,
        target: Target<'_>,
        left: &Stream,
        right: &Stream,
        before: &Project,
        after: &Project,
    ) {
        let _ = self.push(
            target,
            "Name",
            "/name",
            left.name.clone(),
            right.name.clone(),
        );
        for (field, path, left, right) in [
            ("From", "/from", left.from, right.from),
            ("To", "/to", left.to, right.to),
        ] {
            if left != right {
                let _ = self.push(
                    target,
                    field,
                    path,
                    endpoint(before, left),
                    endpoint(after, right),
                );
            }
        }
        self.record(
            target,
            "Utility service",
            "/utility",
            &left.utility.map(|s| s.key()),
            &right.utility.map(|s| s.key()),
        );
    }

    fn reactions(&mut self, before: &Project, after: &Project) {
        let left = before.flowsheet.reactions();
        let right = after.flowsheet.reactions();
        if left.reactions() == right.reactions() && left.sets() == right.sets() {
            return;
        }
        let left_record = canonical_value(&ReactionLibraryRecord::from(left));
        let right_record = canonical_value(&ReactionLibraryRecord::from(right));
        let reactions: BTreeSet<_> = left
            .reactions()
            .keys()
            .chain(right.reactions().keys())
            .collect();
        for id in reactions {
            self.reaction_record(
                Target(ReviewObject::Reaction(id.0), &format!("Reaction {}", id.0)),
                id.0,
                "reactions",
                &left_record,
                &right_record,
            );
        }
        let sets: BTreeSet<_> = left.sets().keys().chain(right.sets().keys()).collect();
        for id in sets {
            self.reaction_record(
                Target(
                    ReviewObject::ReactionSet(id.0),
                    &format!("Reaction set {}", id.0),
                ),
                id.0,
                "sets",
                &left_record,
                &right_record,
            );
        }
    }

    fn reaction_record(
        &mut self,
        target: Target<'_>,
        id: u64,
        group: &str,
        left: &Value,
        right: &Value,
    ) {
        let key = id.to_string();
        let left = left[group].get(&key);
        let right = right[group].get(&key);
        if let (Some(left), Some(right)) = (left, right) {
            let name = right["name"].as_str().unwrap_or_default();
            let label = format!("{} ({name})", target.1);
            self.fields(Target(target.0, &label), "", "", Some(left), Some(right));
        } else {
            self.presence(
                target,
                left.and_then(|r| r["name"].as_str()),
                right.and_then(|r| r["name"].as_str()),
                if group == "sets" {
                    "Reaction set"
                } else {
                    "Reaction"
                },
            );
        }
    }

    fn record<T: Serialize + PartialEq>(
        &mut self,
        target: Target<'_>,
        field: &str,
        path: &str,
        before: &T,
        after: &T,
    ) {
        if before == after {
            return;
        }
        self.fields(
            target,
            field,
            path,
            Some(&canonical_value(before)),
            Some(&canonical_value(after)),
        );
    }

    fn fields(
        &mut self,
        target: Target<'_>,
        field: &str,
        path: &str,
        before: Option<&Value>,
        after: Option<&Value>,
    ) {
        if before == after {
            return;
        }
        match (before, after) {
            (Some(Value::Object(left)), Some(Value::Object(right))) => {
                let keys: BTreeSet<_> = left.keys().chain(right.keys()).collect();
                for key in keys {
                    let label = if field.is_empty() {
                        key.clone()
                    } else {
                        format!("{field}.{key}")
                    };
                    let key_path = key.replace('~', "~0").replace('/', "~1");
                    self.fields(
                        target,
                        &label,
                        &format!("{path}/{key_path}"),
                        left.get(key),
                        right.get(key),
                    );
                }
            }
            _ => {
                let before_text = text(before);
                let after_text = text(after);
                let change = if before_text == after_text {
                    // A stored string can read the same as an unset value or number.
                    self.push(target, field, path, quoted_text(before), quoted_text(after))
                } else {
                    self.push(target, field, path, before_text, after_text)
                };
                if let Some(change) = change {
                    let present = |value: Option<&Value>| value.is_some_and(|v| !v.is_null());
                    change.kind =
                        RevisionChangeKind::from_presence(present(before), present(after));
                    change.structured_values = [before, after].map(|value| {
                        value
                            .filter(|v| v.is_number() || v.is_object() || v.is_array())
                            .cloned()
                    });
                }
            }
        }
    }
}

fn endpoint(project: &Project, port: PortRef) -> String {
    let fs = &project.flowsheet;
    let label = fs
        .port_spec(port)
        .map_or_else(|| format!("port {}", port.port), |spec| spec.label());
    let name = fs.unit(port.unit).map_or("", |unit| unit.name.as_str());
    format!("{name} (unit {}, {label}, port {})", port.unit.0, port.port)
}

fn canonical_value(record: &impl Serialize) -> Value {
    serde_json::to_value(record)
        .unwrap_or_else(|error| Value::String(format!("Unavailable ({error})")))
}

fn text(value: Option<&Value>) -> String {
    match value {
        None => "Absent".into(),
        Some(Value::Null) => "Unset".into(),
        Some(Value::String(value)) => value.clone(),
        Some(value) => value.to_string(),
    }
}

fn quoted_text(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(value)) => format!("{value:?}"),
        _ => text(value),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PackageChoice, demonstration};

    #[test]
    fn object_presence_has_one_directional_label_without_changing_the_anchor() {
        let before = demonstration(PackageChoice::PengRobinson);
        let mut after = before.clone();
        let id = after.flowsheet.add_unit(flowsheet_core::UnitKind::Product);
        after.flowsheet.rename_unit(id, "Product 3");
        for (from, to, label) in [
            (&before, &after, "Added: Product 3 (Product)"),
            (&after, &before, "Removed: Product 3 (Product)"),
        ] {
            let changes = compare_projects(from, to);
            assert_eq!(changes.len(), 1);
            assert_eq!(changes[0].identity, ReviewObject::Unit(id.0));
            assert_eq!(changes[0].field_path, "/presence");
            assert_eq!(changes[0].presence_label().as_deref(), Some(label));
        }
    }

    #[test]
    fn change_anchors_retain_unit_identity_across_rename_and_removal() {
        let before = demonstration(PackageChoice::PengRobinson);
        let id = before.flowsheet.units().next().unwrap().id;
        let mut after = before.clone();
        after.flowsheet.rename_unit(id, "Reviewer-facing name");
        let changes = compare_projects(&before, &after);
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].identity, ReviewObject::Unit(id.0));
        assert_eq!(changes[0].field_path, "/name");
        assert!(changes[0].object.contains("Reviewer-facing name"));

        assert!(after.flowsheet.remove_unit(id).is_some());
        assert!(compare_projects(&before, &after).iter().any(|change| {
            change.identity == ReviewObject::Unit(id.0) && change.field_path == "/presence"
        }));
    }

    #[test]
    fn record_paths_escape_keys_unambiguously() {
        let before = serde_json::json!({"a/b": {"~0": 1}});
        let after = serde_json::json!({"a/b": {"~0": 2}});
        let mut changes = Changes::default();
        changes.record(
            Target(ReviewObject::Project, "Project"),
            "Record",
            "/record",
            &before,
            &after,
        );
        assert_eq!(changes.0[0].field_path, "/record/a~1b/~00");
    }
}
