//! Fixed-state FEL design-point sizing for the multistage compressor.

use property_packages::EquilibriumState;
use serde::{Deserialize, Serialize};
use thermo_types::{Phase, ValidityStatus};

/// One train at its solved composition, pressures, temperatures and efficiency.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompressorSizingBasis {
    /// Train design throughput in mol/s, before capacity allowance.
    pub design_molar_flow_mol_s: Option<f64>,
    /// Fraction added to the design actual inlet volumetric flow of every stage.
    pub capacity_margin_fraction: f64,
    /// Fraction added to the design train shaft load.
    pub driver_margin_fraction: f64,
    /// Fraction added to the design process duty of each intercooler.
    pub intercooler_margin_fraction: f64,
}

impl CompressorSizingBasis {
    /// Numeric inputs for project serialization validation.
    pub fn numbers(self) -> impl Iterator<Item = f64> {
        [
            self.capacity_margin_fraction,
            self.driver_margin_fraction,
            self.intercooler_margin_fraction,
        ]
        .into_iter()
        .chain(self.design_molar_flow_mol_s)
    }

    fn design_flow(self) -> Result<f64, CompressorSizingDiagnostic> {
        let flow = self.design_molar_flow_mol_s.ok_or_else(|| {
            CompressorSizingDiagnostic::MissingData("Enter a design molar flow.".into())
        })?;
        if !positive(flow) {
            return Err(CompressorSizingDiagnostic::InvalidBasis(
                "Design molar flow must be finite and positive.".into(),
            ));
        }
        for (name, value) in [
            ("Capacity", self.capacity_margin_fraction),
            ("Driver", self.driver_margin_fraction),
            ("Intercooler", self.intercooler_margin_fraction),
        ] {
            if !nonnegative(value) {
                return Err(CompressorSizingDiagnostic::InvalidBasis(format!(
                    "{name} margin must be finite and nonnegative."
                )));
            }
        }
        Ok(flow)
    }

    pub(super) fn evaluate(
        self,
        solved_flow_mol_s: f64,
        points: Vec<Result<StagePoint, CompressorSizingDiagnostic>>,
    ) -> CompressorSizingResult {
        match self.calculate(solved_flow_mol_s, points) {
            Ok(report) => CompressorSizingResult::Calculated(report),
            Err(diagnostic) => CompressorSizingResult::Unavailable(diagnostic),
        }
    }

    fn calculate(
        self,
        solved_flow_mol_s: f64,
        points: Vec<Result<StagePoint, CompressorSizingDiagnostic>>,
    ) -> Result<CompressorSizingReport, CompressorSizingDiagnostic> {
        let design_flow = self.design_flow()?;
        if points.is_empty() {
            return Err(CompressorSizingDiagnostic::MissingData(
                "A positive-flow solve is required to establish stage conditions.".into(),
            ));
        }
        let scale = design_flow / solved_flow_mol_s;
        if !positive(scale) {
            return Err(outside_range(None));
        }
        let mut report = CompressorSizingReport {
            basis: self,
            solved_molar_flow_mol_s: solved_flow_mol_s,
            stages: Vec::with_capacity(points.len()),
            controlling_capacity_stage: 1,
            design_shaft_load_w: 0.0,
            driver_shaft_basis_w: 0.0,
            train_intercooler_duty_basis_w: 0.0,
            property_domain_unassessed: false,
        };
        let mut max_volume = 0.0;
        for point in points {
            let point = point?;
            let actual_inlet_flow_m3_s = design_flow * point.inlet_molar_volume_m3_mol;
            let inlet_capacity_basis_m3_s =
                actual_inlet_flow_m3_s * (1.0 + self.capacity_margin_fraction);
            let shaft_load_w = point.shaft_power_w * scale;
            let intercooler_duty_basis_w = point
                .intercooler_duty_w
                .map(|w| w * scale * (1.0 + self.intercooler_margin_fraction));
            if ![
                actual_inlet_flow_m3_s,
                inlet_capacity_basis_m3_s,
                shaft_load_w,
            ]
            .into_iter()
            .all(positive)
                || intercooler_duty_basis_w.is_some_and(|w| !nonnegative(w))
            {
                return Err(outside_range(Some(point.stage)));
            }
            if inlet_capacity_basis_m3_s > max_volume {
                max_volume = inlet_capacity_basis_m3_s;
                report.controlling_capacity_stage = point.stage;
            }
            report.design_shaft_load_w += shaft_load_w;
            report.train_intercooler_duty_basis_w += intercooler_duty_basis_w.unwrap_or(0.0);
            report.property_domain_unassessed |= point.property_domain_unassessed;
            report.stages.push(CompressorStageSizing {
                stage: point.stage,
                inlet_temperature_k: point.inlet_temperature_k,
                inlet_pressure_pa: point.inlet_pressure_pa,
                actual_inlet_flow_m3_s,
                inlet_capacity_basis_m3_s,
                shaft_load_w,
                intercooler_duty_basis_w,
            });
        }
        report.driver_shaft_basis_w =
            report.design_shaft_load_w * (1.0 + self.driver_margin_fraction);
        if !report.numbers().all(f64::is_finite) {
            return Err(outside_range(None));
        }
        Ok(report)
    }
}

/// Optional screen outcome, independent of the calculated process balances.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "status",
    content = "detail",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum CompressorSizingResult {
    Calculated(CompressorSizingReport),
    Unavailable(CompressorSizingDiagnostic),
}

/// Reason a requested sizing screen could not be calculated.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    content = "message",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum CompressorSizingDiagnostic {
    InvalidBasis(String),
    MissingData(String),
    OutsideDomain(String),
}

impl std::fmt::Display for CompressorSizingDiagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidBasis(message)
            | Self::MissingData(message)
            | Self::OutsideDomain(message) => f.write_str(message),
        }
    }
}

/// One design point for one train. Driver power is referred to the shaft.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompressorSizingReport {
    pub basis: CompressorSizingBasis,
    /// Simulated train throughput used to scale the solved duties, mol/s.
    pub solved_molar_flow_mol_s: f64,
    pub stages: Vec<CompressorStageSizing>,
    /// One-based stage with the largest actual inlet capacity basis. First on ties.
    pub controlling_capacity_stage: u16,
    /// Sum of design-point stage shaft loads before allowance, W.
    pub design_shaft_load_w: f64,
    /// Required delivered shaft power including allowance, W.
    pub driver_shaft_basis_w: f64,
    /// Sum of process cooling loads with allowance, W of heat removed.
    pub train_intercooler_duty_basis_w: f64,
    /// At least one solved phase has an unassessed property domain.
    pub property_domain_unassessed: bool,
}

impl CompressorSizingReport {
    /// Numeric results for project serialization validation.
    pub fn numbers(&self) -> impl Iterator<Item = f64> + '_ {
        self.basis
            .numbers()
            .chain([
                self.solved_molar_flow_mol_s,
                self.design_shaft_load_w,
                self.driver_shaft_basis_w,
                self.train_intercooler_duty_basis_w,
            ])
            .chain(self.stages.iter().flat_map(|stage| {
                [
                    stage.inlet_temperature_k,
                    stage.inlet_pressure_pa,
                    stage.actual_inlet_flow_m3_s,
                    stage.inlet_capacity_basis_m3_s,
                    stage.shaft_load_w,
                ]
                .into_iter()
                .chain(stage.intercooler_duty_basis_w)
            }))
    }
}

/// Stage inlet and loads at the train design point, in flow order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompressorStageSizing {
    pub stage: u16,
    pub inlet_temperature_k: f64,
    pub inlet_pressure_pa: f64,
    /// Actual volumetric flow at this stage's inlet before allowance, m³/s.
    pub actual_inlet_flow_m3_s: f64,
    /// Actual volumetric flow at this stage's inlet including allowance, m³/s.
    pub inlet_capacity_basis_m3_s: f64,
    /// Design-point stage shaft load before train driver allowance, W.
    pub shaft_load_w: f64,
    /// Process heat removed by the following intercooler including allowance, W.
    /// None for the last stage, which has no cooler in this model.
    pub intercooler_duty_basis_w: Option<f64>,
}

pub(super) struct StagePoint {
    stage: u16,
    inlet_temperature_k: f64,
    inlet_pressure_pa: f64,
    inlet_molar_volume_m3_mol: f64,
    shaft_power_w: f64,
    intercooler_duty_w: Option<f64>,
    property_domain_unassessed: bool,
}

impl StagePoint {
    pub(super) fn from_solve(
        stage: u16,
        inlet: &EquilibriumState,
        discharge: &EquilibriumState,
        shaft_power_w: f64,
        intercooler_duty_w: Option<f64>,
    ) -> Result<Self, CompressorSizingDiagnostic> {
        let gas = |state: &EquilibriumState, location: &str| {
            let properties = match state.phases.as_slice() {
                [phase] if matches!(phase.phase, Phase::Vapor | Phase::Supercritical) => {
                    &phase.state
                }
                [] => {
                    return Err(CompressorSizingDiagnostic::MissingData(format!(
                        "Stage {stage} {location} has no solved phase properties."
                    )));
                }
                _ => {
                    return Err(CompressorSizingDiagnostic::OutsideDomain(format!(
                        "Stage {stage} {location} must be a single vapor or supercritical phase."
                    )));
                }
            };
            if properties.validity == ValidityStatus::Extrapolated {
                return Err(CompressorSizingDiagnostic::OutsideDomain(format!(
                    "Stage {stage} {location} properties are outside the package's declared domain."
                )));
            }
            Ok((properties.molar_volume, properties.validity))
        };
        let (volume, inlet_validity) = gas(inlet, "inlet")?;
        let (_, discharge_validity) = gas(discharge, "discharge")?;
        if !positive(inlet.temperature_k) || !positive(inlet.pressure_pa) || !positive(volume) {
            return Err(CompressorSizingDiagnostic::MissingData(format!(
                "Stage {stage} requires a finite, positive inlet temperature, pressure and package molar volume."
            )));
        }
        if !positive(discharge.pressure_pa - inlet.pressure_pa)
            || !positive(shaft_power_w)
            || intercooler_duty_w.is_some_and(|w| !nonnegative(w))
        {
            return Err(CompressorSizingDiagnostic::OutsideDomain(format!(
                "Stage {stage} requires a pressure rise, positive shaft load and nonnegative cooling duty."
            )));
        }
        Ok(Self {
            stage,
            inlet_temperature_k: inlet.temperature_k,
            inlet_pressure_pa: inlet.pressure_pa,
            inlet_molar_volume_m3_mol: volume,
            shaft_power_w,
            intercooler_duty_w,
            property_domain_unassessed: [inlet_validity, discharge_validity]
                .contains(&ValidityStatus::Unassessed),
        })
    }
}

fn positive(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

fn nonnegative(value: f64) -> bool {
    value.is_finite() && value >= 0.0
}

fn outside_range(stage: Option<u16>) -> CompressorSizingDiagnostic {
    let subject = stage.map_or_else(|| "Train".into(), |stage| format!("Stage {stage}"));
    CompressorSizingDiagnostic::OutsideDomain(format!(
        "{subject} sizing quantities are outside the representable range."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capacity_control_can_be_downstream_and_uses_first_stage_on_a_tie() {
        let basis = CompressorSizingBasis {
            design_molar_flow_mol_s: Some(40.0),
            capacity_margin_fraction: 0.25,
            driver_margin_fraction: 0.5,
            intercooler_margin_fraction: 0.75,
        };
        let points = [(1, 0.01, Some(12.0)), (2, 0.02, Some(8.0)), (3, 0.02, None)]
            .into_iter()
            .map(|(stage, volume, duty)| {
                Ok(StagePoint {
                    stage,
                    inlet_temperature_k: 300.0,
                    inlet_pressure_pa: 1e5,
                    inlet_molar_volume_m3_mol: volume,
                    shaft_power_w: 10.0,
                    intercooler_duty_w: duty,
                    property_domain_unassessed: false,
                })
            })
            .collect();
        let report = basis.calculate(20.0, points).unwrap();
        assert_eq!(report.controlling_capacity_stage, 2);
        assert_eq!(report.stages[1].inlet_capacity_basis_m3_s, 1.0);
        assert_eq!(report.driver_shaft_basis_w, 90.0);
        assert_eq!(report.train_intercooler_duty_basis_w, 70.0);
    }
}
