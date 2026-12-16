//! Prepare a package change and describe its effects before committing it.

use std::collections::HashSet;

use flowsheet_core::units::columns::packing::PackedCalculation;
use flowsheet_core::units::heat_transport::PipeFlowModel;
use flowsheet_core::units::simple_logical::CutterDestination;
use flowsheet_core::units::{ColumnSpec, HeatTransportSpec, SimpleLogicalSpec};
use flowsheet_core::{CalculationStatus, PackageId, UnitKind, UnitSpec};
use flowsheet_project::{
    FeedFractions, InventoryControlStudy, PackageChoice, PackageSelection, PreparedPackage,
    PreparedPackageLibrary, SubflowsheetTree,
};

use crate::editor::Editor;
use crate::units::UnitDisplay;

const MODEL_CHANGE_INTERACTIONS: &str =
    "Explicit zero-kij approximation selected in Change package.";

/// Inputs on which both the draft selection and its review depend. Results,
/// canvas layout and selection can change while a draft is open.
pub(crate) struct ModelEditBasis {
    generation: u64,
    revision: u64,
    package: PackageSelection,
    feeds: FeedFractions,
    inventory_control: Option<InventoryControlStudy>,
}

impl ModelEditBasis {
    pub(crate) fn new(ed: &Editor) -> Option<Self> {
        Some(Self {
            generation: ed.project_generation,
            revision: ed.fs.revision(),
            package: ed.package.clone()?,
            feeds: ed.feeds.clone(),
            inventory_control: ed.inventory_control,
        })
    }

    pub(crate) fn matches(&self, ed: &Editor) -> bool {
        ed.project_generation == self.generation
            && ed.fs.revision() == self.revision
            && ed.package.as_ref() == Some(&self.package)
            && ed.feeds == self.feeds
            && ed.inventory_control == self.inventory_control
    }

    pub(crate) fn package(&self) -> &PackageSelection {
        &self.package
    }
}

pub(crate) struct ModelChange {
    proposed: PackageSelection,
    pub(crate) blockers: Vec<String>,
    pub(crate) prerequisites: Vec<String>,
    pub(crate) effects: Vec<String>,
}

impl ModelChange {
    pub(crate) fn preview(ed: &Editor, choice: PackageChoice) -> Result<Self, String> {
        let current = ed
            .package
            .as_ref()
            .ok_or("Choose a property package first.")?;
        let proposed = current.with_model(choice, MODEL_CHANGE_INTERACTIONS);
        let mut effects = vec![
            format!(
                "Components retained in order · {}",
                proposed.components.join(", ")
            ),
            "Feed compositions, unit specifications and flowsheet connections will be kept.".into(),
        ];
        if !proposed.pseudo_components.is_empty() {
            effects.push("Pseudo-component characterisation inputs will be kept.".into());
        }
        effects.push(interaction_effect(current, &proposed));
        effects.push(ph_effect(current, &proposed, ed.display()));
        let mut change = Self {
            proposed,
            blockers: Vec::new(),
            prerequisites: Vec::new(),
            effects,
        };
        let prepared = current.model_change_refusal(choice).map_or_else(
            || change.proposed.prepare().map_err(|error| error.to_string()),
            Err,
        );
        match prepared {
            Ok(prepared) => change.check_flowsheet(ed, current, &prepared),
            Err(error) => change.blockers.push(error),
        }
        Ok(change)
    }

    fn check_flowsheet(
        &mut self,
        ed: &Editor,
        current: &PackageSelection,
        prepared: &PreparedPackage,
    ) {
        if let Err(error) = prepared.package().require_flowsheet_equilibrium() {
            self.prerequisites.push(error.to_string());
        }
        self.check_cutters(ed, current, prepared);
        self.prerequisites
            .extend(ed.fs.recycle_diagnostics().into_iter().map(|d| d.message));
        let checks = ed.unit_checks(Some(&self.proposed));
        let input_issues = checks.issues;
        let units_with_input_issues: HashSet<_> =
            input_issues.iter().map(|issue| issue.unit).collect();
        let package = prepared.package();
        for unit in ed.fs.units() {
            if let Some(reason) = checks.warnings.get(&unit.id) {
                self.prerequisites.push(format!("{}: {reason}", unit.name));
            }
            if checks.assigned[&unit.id] != PackageId::DEFAULT {
                continue;
            }
            if unit.kind == UnitKind::Feed
                && let Some(fractions) = ed.feeds.get(&unit.id)
                && !units_with_input_issues.contains(&unit.id)
                && let Err(error) = package.validate_composition(fractions)
            {
                self.prerequisites.push(format!("{}: {error}", unit.name));
            }
            if let CalculationStatus::DrawnOnly(reason) = unit.kind.calculation_status() {
                self.prerequisites
                    .push(format!("{}: {} {reason}", unit.name, unit.kind));
            }
            if let Err(error) = ed.fs.check_reactor_package(unit, package) {
                self.prerequisites.push(format!("{}: {error}", unit.name));
            }
            // A capable model can still lack bounds for this particular mixture.
            if crate::unit_availability::requires_saturation(unit.kind)
                && self.proposed.variant.descriptor().capabilities.saturation
                && let Err(error) = package.saturation_temperature_interval()
            {
                self.prerequisites.push(format!(
                    "{} requires bubble/dew temperatures. {error}",
                    unit.name
                ));
            }
            if !package.supports_engineering_liquid_density() {
                let action = match &unit.spec {
                    UnitSpec::HeatTransport(HeatTransportSpec::PipeSegment(spec))
                        if matches!(
                            spec.flow_model,
                            PipeFlowModel::IncompressibleLiquid {
                                reference_density_kg_m3: None
                            }
                        ) =>
                    {
                        Some("Enter Reference density in its specifications.")
                    }
                    UnitSpec::Columns(ColumnSpec::Absorber(spec))
                        if matches!(spec.calculation, PackedCalculation::RateBased(_)) =>
                    {
                        Some(
                            "Choose an equilibrium-stage specification or a package that provides this density.",
                        )
                    }
                    _ => None,
                };
                if let Some(action) = action {
                    self.prerequisites.push(format!(
                        "{} needs engineering liquid density in its current mode. {} does not provide it. {action}",
                        unit.name, self.proposed.variant.descriptor().display_name
                    ));
                }
            }
        }
        self.prerequisites
            .extend(input_issues.into_iter().map(|issue| issue.message));
    }

    fn check_cutters(
        &mut self,
        ed: &Editor,
        current: &PackageSelection,
        prepared: &PreparedPackage,
    ) {
        let cutters: Vec<_> = ed
            .fs
            .units()
            .filter_map(|unit| {
                if let UnitSpec::SimpleLogical(SimpleLogicalSpec::StreamCutter(spec)) = &unit.spec {
                    Some((unit.name.as_str(), spec.destination))
                } else {
                    None
                }
            })
            .collect();
        let scoped = ed.subflowsheets.iter().any(|w| w.package.is_some());
        if cutters.is_empty() && !scoped {
            return;
        }
        let mut assignments = SubflowsheetTree::new(&ed.subflowsheets)
            .package_assignments(prepared.selection(), &ed.package_library);
        if scoped
            || cutters
                .iter()
                .any(|(_, destination)| matches!(destination, Some(CutterDestination::Package(_))))
        {
            match PreparedPackageLibrary::prepare(prepared, &ed.package_library, &ed.fs) {
                Ok(library) => {
                    if let Err(error) = ed.fs.package_transitions(
                        prepared.package(),
                        &library.models(),
                        &assignments,
                    ) {
                        self.prerequisites.push(error.message);
                    }
                }
                Err(error) => self.blockers.push(error.to_string()),
            }
            return;
        }
        let current_alternate = current
            .prepare()
            .ok()
            .and_then(|p| p.cutter_alternate().ok().map(|a| a.selection().variant));
        let proposed_alternate = prepared.cutter_alternate();
        let targets = |model, alternate| match alternate {
            Some(alternate) => cutter_targets(model, alternate).join(" / "),
            None => "Unavailable".into(),
        };
        self.effects.push(format!(
            "Stream cutter choices · {} to {}",
            targets(current.variant, current_alternate),
            targets(
                self.proposed.variant,
                proposed_alternate
                    .as_ref()
                    .ok()
                    .map(|a| a.selection().variant)
            ),
        ));
        match proposed_alternate {
            Ok(alternate) => {
                for (tag, destination) in cutters {
                    let before = cutter_target(current.variant, current_alternate, destination);
                    let after = cutter_target(
                        self.proposed.variant,
                        Some(alternate.selection().variant),
                        destination,
                    );
                    self.effects.push(format!("{tag} · {before} to {after}"));
                }
                assignments.names.insert(
                    PackageId::LEGACY_ALTERNATE,
                    alternate
                        .selection()
                        .variant
                        .descriptor()
                        .display_name
                        .into(),
                );
                if let Err(error) = ed.fs.package_transitions(
                    prepared.package(),
                    &flowsheet_core::PackageLibrary::from([(
                        flowsheet_core::PackageId::LEGACY_ALTERNATE,
                        alternate.package(),
                    )]),
                    &assignments,
                ) && error.diagnostics.is_empty()
                {
                    let text = if let Some(unit) = error.unit.and_then(|id| ed.fs.unit(id))
                        && !error.message.starts_with(&unit.name)
                    {
                        format!("{}: {}", unit.name, error.message)
                    } else {
                        error.message
                    };
                    self.prerequisites.push(text);
                }
            }
            Err(error) => {
                let tags = cutters
                    .iter()
                    .map(|(tag, _)| *tag)
                    .collect::<Vec<_>>()
                    .join(", ");
                for (tag, destination) in cutters {
                    let before = cutter_target(current.variant, current_alternate, destination);
                    self.effects
                        .push(format!("{tag} · {before} to unavailable"));
                }
                self.blockers.push(format!(
                    "{tags}: {error}. Choose a compatible package or remove these units from the flowsheet.",
                ));
            }
        }
    }

    /// Commit only after all blocking checks have passed.
    pub(crate) fn apply(self, ed: &mut Editor) -> Result<(), String> {
        if !self.blockers.is_empty() {
            return Err(self.blockers.join("\n"));
        }
        let current = ed
            .package
            .as_ref()
            .ok_or("Choose a property package first.")?;
        let mut status = format!(
            "Property package changed from {} to {}.",
            current.variant.descriptor().display_name,
            self.proposed.variant.descriptor().display_name
        );
        let kept = self.proposed.pseudo_components.len();
        if kept > 0 {
            status.push_str(&format!(" {kept} pseudo-component(s) kept."));
        }
        ed.cancel_solve();
        ed.edit_infallible("change property package".into(), None, |inputs| {
            inputs.package = Some(self.proposed);
        });
        ed.failure = None;
        ed.status = Some(status);
        Ok(())
    }
}

fn interaction_effect(current: &PackageSelection, proposed: &PackageSelection) -> String {
    let descriptor = proposed.variant.descriptor();
    if descriptor.interactions == property_packages::InteractionData::None {
        return format!("Embedded data · {}.", descriptor.embedded_data);
    }
    if !proposed.variant.uses_kij() {
        let action = if current.variant.uses_kij() {
            "The cubic kij matrix and its source will be discarded."
        } else {
            "The current package's embedded interactions will be replaced."
        };
        format!(
            "Binary interactions · {}. {action}",
            descriptor.embedded_data
        )
    } else if current.kij == proposed.kij
        && current.interaction_source == proposed.interaction_source
    {
        format!(
            "Binary interactions · Keep the kij matrix and its source. {}",
            proposed.interaction_source
        )
    } else {
        format!(
            "Binary interactions · Replace the current data with an explicit zero-kij matrix. {}",
            proposed.interaction_source
        )
    }
}

fn ph_effect(
    current: &PackageSelection,
    proposed: &PackageSelection,
    units: UnitDisplay,
) -> String {
    let descriptor = proposed.variant.descriptor();
    if !descriptor.capabilities.ph {
        return format!(
            "PH search unavailable. {}.",
            crate::package_display::operating_range(descriptor.envelope, units)
        );
    }
    let bounds = |package: &PackageSelection| {
        format!(
            "{}–{} K",
            package.ph_minimum_temperature_k, package.ph_maximum_temperature_k
        )
    };
    if current.ph_minimum_temperature_k == proposed.ph_minimum_temperature_k
        && current.ph_maximum_temperature_k == proposed.ph_maximum_temperature_k
    {
        format!("PH search interval · Keep {}", bounds(proposed))
    } else {
        format!(
            "PH search interval · {} to {}",
            bounds(current),
            bounds(proposed)
        )
    }
}

fn cutter_targets(project: PackageChoice, alternate: PackageChoice) -> [String; 2] {
    [
        format!("Project ({})", project.label()),
        format!("Alternate ({})", alternate.label()),
    ]
}

fn cutter_target(
    project: PackageChoice,
    alternate: Option<PackageChoice>,
    destination: Option<CutterDestination>,
) -> String {
    match (alternate, destination) {
        (_, None) => "Choose a destination".into(),
        (None, Some(_)) => "Unavailable".into(),
        (Some(alternate), Some(destination)) => {
            let [project, alternate] = cutter_targets(project, alternate);
            match destination {
                CutterDestination::Project => project,
                CutterDestination::Alternate => alternate,
                CutterDestination::Package(id) => format!("Package {}", id.0),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knockout_review_checks_ps_and_saturation() {
        let mut ed = Editor::default();
        ed.new_project(PackageSelection::default_for(
            PackageChoice::PengRobinson,
            vec!["carbon-dioxide".into(), "water".into()],
            "Test",
        ));
        let compressor = ed.add_unit_at(UnitKind::Compressor, eframe::egui::Pos2::ZERO);
        let column = ed.add_unit_at(UnitKind::ShortcutColumn, eframe::egui::Pos2::ZERO);
        let review = ModelChange::preview(&ed, PackageChoice::EosCg2021Water).unwrap();
        for (id, need) in [(compressor, "(PS)"), (column, "bubble/dew")] {
            assert!(
                review
                    .prerequisites
                    .iter()
                    .any(|issue| issue.contains(&ed.fs.unit(id).unwrap().name)
                        && issue.contains(need)),
                "{:?}",
                review.prerequisites
            );
        }
    }

    #[test]
    fn embedded_model_review_reports_the_actual_unit_requirements() {
        let mut ed = Editor::default();
        ed.new_project(PackageSelection::default_for(
            PackageChoice::PengRobinson,
            vec!["carbon-dioxide".into(), "hydrogen".into()],
            "Test zero-kij approximation",
        ));
        let unit_at_origin = |ed: &mut Editor, kind, tag| {
            let id = ed.add_unit_at(kind, eframe::egui::Pos2::ZERO);
            ed.fs.rename_unit(id, tag);
        };
        unit_at_origin(&mut ed, UnitKind::ShortcutColumn, "SHORTCUT");
        unit_at_origin(&mut ed, UnitKind::ThreePhaseSeparator, "VESSEL");
        unit_at_origin(&mut ed, UnitKind::GibbsReactor, "REACTOR");
        unit_at_origin(&mut ed, UnitKind::PipeSegment, "PIPE");

        let review = ModelChange::preview(&ed, PackageChoice::EosCg2021).unwrap();
        assert!(review.blockers.is_empty(), "{:?}", review.blockers);
        for requirement in [
            "SHORTCUT: This unit needs bubble/dew temperatures",
            "VESSEL: This unit needs vapor–liquid–liquid equilibrium",
            "REACTOR: unsupported: reactors need the ideal-gas formation basis",
            "PIPE needs engineering liquid density in its current mode",
        ] {
            assert!(
                review
                    .prerequisites
                    .iter()
                    .any(|issue| issue.contains(requirement)),
                "{requirement}: {:?}",
                review.prerequisites
            );
        }
        assert!(
            review
                .effects
                .iter()
                .any(|effect| effect.contains("cubic kij matrix and its source will be discarded"))
        );
    }
}
