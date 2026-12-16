//! Pre-solve checks for unit requirements exposed by the package descriptor.

use flowsheet_core::units::{
    columns::{ColumnSpec, packing::PackedCalculation},
    heat_transport::{AirCoolerThermal, HeatTransportSpec, PipeFlowModel},
    simple_logical::SimpleLogicalSpec,
};
use flowsheet_core::{BatchThermal, ExchangerSpec, PlugFlowThermal, SeparatorThermal, ThermalSpec};
use flowsheet_core::{PackageId, UnitId, UnitKind, UnitSpec};
use flowsheet_project::{InputIssue, PackageSelection, SubflowsheetTree, input_issues_for};
use property_packages::{PackageCapabilities, PackageDescriptor};
use std::collections::{BTreeMap, HashMap};

use crate::editor::Editor;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Requirement {
    Tp,
    Ph,
    Ps,
    Saturation,
    Vlle,
    Liquid,
    Transport,
}

impl Requirement {
    pub(crate) fn reason(self, package: &PackageDescriptor) -> String {
        let operation = match self {
            Self::Tp => "temperature–pressure (TP) flashes",
            Self::Ph => "pressure–enthalpy (PH) flashes",
            Self::Saturation => "bubble/dew temperatures",
            Self::Ps => "pressure–entropy (PS) flashes",
            Self::Vlle => "vapor–liquid–liquid equilibrium (VLLE) flashes",
            Self::Liquid => "liquid states",
            Self::Transport => "transport properties",
        };
        format!(
            "This unit needs {operation}, which {} does not provide.",
            package.display_name
        )
    }
}

pub(crate) fn requires_saturation(kind: UnitKind) -> bool {
    matches!(
        kind,
        UnitKind::ShortcutColumn | UnitKind::DistillationColumn | UnitKind::PetroleumFractionator
    )
}

/// Check the unit's normal calculation path. For a palette row, use the same
/// default specification as placement. The solver still validates individual
/// states, mixtures and requirements that the descriptor does not describe.
pub(crate) fn missing_capability(
    capabilities: PackageCapabilities,
    kind: UnitKind,
    spec: Option<&UnitSpec>,
) -> Option<Requirement> {
    use UnitKind::*;

    if !capabilities.saturation && requires_saturation(kind) {
        return Some(Requirement::Saturation);
    }
    match kind {
        Pump | Compressor | Expander | MultistageCompressor if !capabilities.ps => {
            return Some(Requirement::Ps);
        }
        ThreePhaseSeparator | Decanter | ThreePhaseColumn | LiquidExtractor
            if !capabilities.vlle =>
        {
            return Some(Requirement::Vlle);
        }
        Pump
        | ShortcutColumn
        | DistillationColumn
        | Absorber
        | PetroleumFractionator
        | Crystallizer
        | Hydrocyclone
        | RotaryFilter
        | Centrifuge
        | VenturiScrubber
            if capabilities.gas_branch_only =>
        {
            return Some(Requirement::Liquid);
        }
        _ => {}
    }
    if let Some(UnitSpec::Columns(ColumnSpec::Absorber(s))) = spec
        && matches!(s.calculation, PackedCalculation::RateBased(_))
        && !capabilities.transport
    {
        return Some(Requirement::Transport);
    }
    if capabilities.gas_branch_only
        && kind == PipeSegment
        && match spec {
            Some(UnitSpec::HeatTransport(HeatTransportSpec::PipeSegment(s))) => {
                matches!(s.flow_model, PipeFlowModel::IncompressibleLiquid { .. })
            }
            // The palette entry can be configured as a gas pipe after placement.
            _ => false,
        }
    {
        return Some(Requirement::Liquid);
    }
    if capabilities.tp && capabilities.ph {
        return None;
    }

    let default;
    let spec = match spec {
        Some(spec) => spec,
        None => {
            default = kind.default_spec();
            &default
        }
    };
    let (tp, ph) = flash_requirements(kind, spec);
    if tp && !capabilities.tp {
        Some(Requirement::Tp)
    } else if ph && !capabilities.ph {
        Some(Requirement::Ph)
    } else {
        None
    }
}

fn flash_requirements(kind: UnitKind, spec: &UnitSpec) -> (bool, bool) {
    const TP: (bool, bool) = (true, false);
    const PH: (bool, bool) = (false, true);
    const BOTH: (bool, bool) = (true, true);
    const NEITHER: (bool, bool) = (false, false);
    let thermal_flash = |thermal| match thermal {
        ThermalSpec::OutletTemperature(_) => TP,
        ThermalSpec::Duty(_) | ThermalSpec::EnergyStream => PH,
    };
    let separator_flash = |thermal| match thermal {
        SeparatorThermal::OutletTemperature(_) => TP,
        SeparatorThermal::Adiabatic | SeparatorThermal::Duty(_) => PH,
    };
    match spec {
        UnitSpec::Feed { .. } | UnitSpec::ParticleFeed(_) => TP,
        UnitSpec::Mixer { .. } | UnitSpec::Valve { .. } => PH,
        UnitSpec::HeatExchange { thermal, .. } => thermal_flash(*thermal),
        UnitSpec::Separator {
            thermal: SeparatorThermal::Adiabatic,
            pressure_drop_pa,
            ..
        } if *pressure_drop_pa == 0.0 => NEITHER,
        UnitSpec::Separator { thermal, .. }
        | UnitSpec::ConversionReactor { thermal, .. }
        | UnitSpec::YieldReactor { thermal, .. } => separator_flash(*thermal),
        UnitSpec::EquilibriumReactor { thermal, .. }
        | UnitSpec::GibbsReactor { thermal, .. }
        | UnitSpec::Cstr { thermal, .. } => (true, separator_flash(*thermal).1),
        UnitSpec::PlugFlow { thermal, .. } => {
            (true, !matches!(thermal, PlugFlowThermal::Isothermal(_)))
        }
        UnitSpec::Batch { thermal, .. } => (true, matches!(thermal, BatchThermal::Adiabatic)),
        UnitSpec::HeatExchanger { thermal, .. } => {
            (!matches!(thermal, ExchangerSpec::Duty(_)), true)
        }
        UnitSpec::Pressurize { efficiency, .. } | UnitSpec::Expand { efficiency, .. } => {
            (false, *efficiency != 1.0)
        }
        UnitSpec::SimpleLogical(SimpleLogicalSpec::Tank(s)) => separator_flash(s.thermal),
        UnitSpec::HeatTransport(HeatTransportSpec::FiredHeater(s)) => thermal_flash(s.thermal),
        UnitSpec::HeatTransport(HeatTransportSpec::AirCooler(s)) => match s.thermal {
            AirCoolerThermal::OutletTemperature(_) | AirCoolerThermal::ColdEndApproach(_) => TP,
            AirCoolerThermal::Duty(_) | AirCoolerThermal::HotEndApproach(_) => PH,
            AirCoolerThermal::Ua(_) => BOTH,
        },
        _ => match kind {
            UnitKind::ComponentSplitter | UnitKind::ShortcutColumn | UnitKind::Crystallizer => TP,
            UnitKind::PipeSegment | UnitKind::StreamCutter => PH,
            UnitKind::Absorber
            | UnitKind::MultiStreamExchanger
            | UnitKind::MultistageCompressor
            | UnitKind::ReliefValve => BOTH,
            _ => NEITHER,
        },
    }
}

#[derive(Default)]
pub(crate) struct UnitChecks {
    pub assigned: BTreeMap<UnitId, PackageId>,
    pub issues: Vec<InputIssue>,
    pub warnings: HashMap<UnitId, String>,
}

impl Editor {
    /// Resolve scope inheritance and cutter propagation once for this view.
    pub(crate) fn unit_checks(&self, default: Option<&PackageSelection>) -> UnitChecks {
        let Some(default) = default else {
            return UnitChecks::default();
        };
        let assignments = SubflowsheetTree::new(&self.subflowsheets)
            .package_assignments(default, &self.package_library);
        let assigned = self.fs.preview_unit_packages(&assignments);
        let selection = |id| {
            self.package_library
                .get(&assigned[&id])
                .map_or(default, |p| &p.selection)
        };

        let issues = input_issues_for(&self.fs, &self.feeds, selection);
        let mut warnings = HashMap::new();
        for unit in self.fs.units().filter(|u| u.kind.calculation_planned()) {
            let id = assigned[&unit.id];
            let choice = if id == PackageId::LEGACY_ALTERNATE {
                default.cutter_alternate_choice()
            } else if id == PackageId::DEFAULT {
                Some(default.variant)
            } else {
                self.package_library.get(&id).map(|p| p.selection.variant)
            };
            let Some(descriptor) = choice.map(|c| c.descriptor()) else {
                continue;
            };
            let reason = if !descriptor.capabilities.flowsheet_solve {
                // A screening default already has a project-wide notice.
                if id == PackageId::DEFAULT {
                    continue;
                }
                descriptor.limitations.to_owned()
            } else if let Some(need) =
                missing_capability(descriptor.capabilities, unit.kind, Some(&unit.spec))
            {
                need.reason(descriptor)
            } else {
                continue;
            };
            let reason = match self
                .package_library
                .get(&id)
                .and_then(|entry| entry.name.as_ref())
            {
                Some(name) => format!("{name} · {reason}"),
                None => reason,
            };
            warnings.insert(unit.id, reason);
        }
        UnitChecks {
            assigned,
            issues,
            warnings,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use property_packages::PackageChoice;

    #[test]
    fn scoped_column_and_compressor_warnings_track_reassignment_and_undo() {
        use crate::editor::ItemStatus;
        use flowsheet_project::{LibraryPackage, Subflowsheet};
        let mut ed = Editor::default();
        let package = |choice| {
            PackageSelection::default_for(
                choice,
                vec!["carbon-dioxide".into(), "water".into()],
                "Test",
            )
        };
        let pr = package(PackageChoice::PengRobinson);
        let knockout = package(PackageChoice::EosCg2021Water);
        ed.new_project(pr.clone());
        let compressor = ed.add_unit_at(UnitKind::Compressor, eframe::egui::Pos2::ZERO);
        let column = ed.add_unit_at(UnitKind::ShortcutColumn, eframe::egui::Pos2::ZERO);
        ed.package_library.insert(
            PackageId(2),
            LibraryPackage {
                name: Some("Wet gas".into()),
                selection: knockout.clone(),
            },
        );
        ed.subflowsheets.push(Subflowsheet {
            units: vec![compressor, column],
            minimized: false,
            tag: 1,
            name: None,
            parent: None,
            solve_as_block: None,
            package: Some(PackageId(2)),
        });
        let check = |ed: &mut Editor, expected| {
            let messages = crate::panels::messages_of(ed);
            let checks = ed.unit_checks(ed.package.as_ref());
            let fps = ed.fingerprints();
            for (id, status) in ed.unit_statuses(&fps, &checks) {
                assert_eq!(status == ItemStatus::Warning, expected);
                let operation = if id == column { "bubble/dew" } else { "(PS)" };
                assert_eq!(
                    messages
                        .iter()
                        .any(|m| m.unit == Some(id) && m.text.contains(operation)),
                    expected
                );
                if expected {
                    let warning = &checks.warnings[&id];
                    assert!(warning.contains("Wet gas") && warning.contains(operation));
                }
            }
        };
        check(&mut ed, true);
        ed.edit_infallible("Inherit".into(), None, |inputs| {
            inputs.subflowsheets[0].package = None
        });
        check(&mut ed, false);
        assert!(ed.undo());
        check(&mut ed, true);
        ed.package_library.get_mut(&PackageId(2)).unwrap().selection = pr;
        ed.package = Some(knockout);
        check(&mut ed, false);
    }

    #[test]
    fn maps_rotating_and_multiphase_units_to_their_flash_requirements() {
        let brine = PackageChoice::KclBrine.descriptor().capabilities;
        let cubic = PackageChoice::PengRobinson.descriptor().capabilities;
        for kind in [
            UnitKind::Pump,
            UnitKind::Compressor,
            UnitKind::Expander,
            UnitKind::MultistageCompressor,
        ] {
            assert_eq!(missing_capability(brine, kind, None), Some(Requirement::Ps));
            assert_eq!(missing_capability(cubic, kind, None), None);
        }
        for kind in [
            UnitKind::ThreePhaseSeparator,
            UnitKind::Decanter,
            UnitKind::ThreePhaseColumn,
            UnitKind::LiquidExtractor,
        ] {
            assert_eq!(
                missing_capability(brine, kind, None),
                Some(Requirement::Vlle)
            );
            assert_eq!(missing_capability(cubic, kind, None), None);
        }
        for kind in [
            UnitKind::Feed,
            UnitKind::Tank,
            UnitKind::Separator,
            UnitKind::Splitter,
        ] {
            assert_eq!(missing_capability(brine, kind, None), None);
        }
    }

    #[test]
    fn ph_requirement_follows_the_placed_thermal_specification() {
        let capabilities = PackageCapabilities {
            ph: false,
            ..PackageChoice::PengRobinson.descriptor().capabilities
        };
        assert_eq!(
            missing_capability(capabilities, UnitKind::Mixer, None),
            Some(Requirement::Ph)
        );
        assert_eq!(
            missing_capability(capabilities, UnitKind::Valve, None),
            Some(Requirement::Ph)
        );
        assert_eq!(
            missing_capability(capabilities, UnitKind::Heater, None),
            None
        );
        let duty = UnitSpec::HeatExchange {
            thermal: ThermalSpec::Duty(Some(100.0)),
            pressure_drop_pa: 0.0,
        };
        assert_eq!(
            missing_capability(capabilities, UnitKind::Heater, Some(&duty)),
            Some(Requirement::Ph)
        );
        let adiabatic = |pressure_drop_pa| UnitSpec::Separator {
            thermal: SeparatorThermal::Adiabatic,
            pressure_drop_pa,
            sizing: None,
        };
        assert_eq!(
            missing_capability(capabilities, UnitKind::Separator, Some(&adiabatic(0.0))),
            None
        );
        assert_eq!(
            missing_capability(capabilities, UnitKind::Separator, Some(&adiabatic(100.0))),
            Some(Requirement::Ph)
        );
    }

    #[test]
    fn checks_liquid_and_transport_requirements_without_assuming_a_package_family() {
        let gas = PackageChoice::EosCg2021.descriptor().capabilities;
        assert_eq!(
            missing_capability(gas, UnitKind::Pump, None),
            Some(Requirement::Liquid)
        );
        assert_eq!(missing_capability(gas, UnitKind::Compressor, None), None);
        assert_eq!(missing_capability(gas, UnitKind::PipeSegment, None), None);
        let mut pipe = UnitKind::PipeSegment.default_spec();
        let UnitSpec::HeatTransport(HeatTransportSpec::PipeSegment(spec)) = &mut pipe else {
            unreachable!();
        };
        assert!(matches!(
            spec.flow_model,
            PipeFlowModel::IncompressibleLiquid { .. }
        ));
        assert_eq!(
            missing_capability(gas, UnitKind::PipeSegment, Some(&pipe)),
            Some(Requirement::Liquid)
        );
        let gas_pipe = UnitSpec::HeatTransport(HeatTransportSpec::PipeSegment(
            flowsheet_core::units::heat_transport::PipeSegmentSpec {
                flow_model: PipeFlowModel::LowMachGas,
                ..Default::default()
            },
        ));
        assert_eq!(
            missing_capability(gas, UnitKind::PipeSegment, Some(&gas_pipe)),
            None
        );

        let brine = PackageChoice::KclBrine.descriptor().capabilities;
        let absorber = UnitSpec::Columns(ColumnSpec::Absorber(
            flowsheet_core::units::columns::AbsorberSpec {
                calculation: PackedCalculation::RateBased(Default::default()),
                ..Default::default()
            },
        ));
        assert_eq!(missing_capability(brine, UnitKind::Absorber, None), None);
        assert_eq!(
            missing_capability(brine, UnitKind::Absorber, Some(&absorber)),
            Some(Requirement::Transport)
        );
    }
}
