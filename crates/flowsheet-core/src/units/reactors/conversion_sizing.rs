//! Preliminary continuous vessel volume for an algebraic conversion reactor.

use property_packages::FlowsheetPackage;
use serde::{Deserialize, Serialize};
use thermo_types::{Phase, ValidityStatus};

use crate::MaterialStream;

/// Scope of the volume estimate, shared by project reports and the inspector.
pub const SCOPE: &str = "FEL-1/FEL-2 single-phase hydraulic volume. Kinetics, mixing, heat transfer and mechanical design require separate checks.";

/// Actual reference flow at the selected solved port conditions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VolumeReference {
    InletActual,
    OutletActual,
}

impl VolumeReference {
    pub fn label(self) -> &'static str {
        match self {
            Self::InletActual => "Actual inlet",
            Self::OutletActual => "Actual outlet",
        }
    }

    pub fn port(self) -> usize {
        match self {
            Self::InletActual => 0,
            Self::OutletActual => 1,
        }
    }
}

/// Sizing inputs in SI. An incomplete sizing specification can be saved and solved.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConversionReactorSizing {
    pub reference: VolumeReference,
    /// Nominal residence time, in seconds, on the selected reference basis.
    pub residence_time_s: Option<f64>,
    /// Working volume divided by gross internal vessel volume, in (0, 1].
    pub fill_fraction: Option<f64>,
}

/// Preliminary volumes and the operating point used to calculate them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConversionReactorEstimate {
    pub scope: String,
    pub reference: VolumeReference,
    pub residence_time_s: f64,
    pub fill_fraction: Option<f64>,
    pub reference_temperature_k: f64,
    pub reference_pressure_pa: f64,
    pub reference_phase: String,
    /// Property operation and its model and data identity.
    pub volume_basis: String,
    pub volume_validity: String,
    pub reference_volume_flow_m3_s: f64,
    pub working_volume_m3: f64,
    pub gross_volume_m3: Option<f64>,
}

impl ConversionReactorSizing {
    /// Applies V = Q τ to an actual single-phase stream. The outlet basis is
    /// a nominal inventory estimate at the effluent conditions.
    pub fn estimate(
        self,
        stream: Option<&MaterialStream>,
        package: &dyn FlowsheetPackage,
    ) -> Result<ConversionReactorEstimate, String> {
        let time = self
            .residence_time_s
            .ok_or("Enter a residence time on the selected volumetric basis.")?;
        if !positive(time) {
            return Err("Residence time must be finite and greater than zero.".into());
        }
        if self.fill_fraction.is_some_and(|f| !positive(f) || f > 1.0) {
            return Err("Fill fraction must be finite and in (0, 1].".into());
        }

        let stream = stream.ok_or("The selected reference port needs a solved stream.")?;
        if !positive(stream.molar_flow_mol_s) {
            return Err("The reference stream needs finite, positive molar flow.".into());
        }
        let state = stream
            .state
            .as_ref()
            .ok_or("The reference stream has no solved thermodynamic state.")?;
        let mut phases = state
            .phases
            .iter()
            .filter(|phase| phase.phase_fraction > 0.0);
        let phase = phases
            .next()
            .ok_or("The reference stream has no flowing phase.")?;
        if phases.next().is_some() {
            return Err("Multiphase holdup is outside this screen's single-phase scope.".into());
        }
        if !positive(state.temperature_k) || !positive(state.pressure_pa) {
            return Err(
                "The reference stream needs a positive, finite temperature and absolute pressure."
                    .into(),
            );
        }
        if phase.state.validity == ValidityStatus::Extrapolated {
            return Err(
                "The reference thermodynamic state is outside the package validity domain.".into(),
            );
        }

        let (phase_label, molar_volume, operation, model, data, validity) = match phase.phase {
            Phase::Liquid => {
                let density = package
                    .engineering_liquid_density(
                        &phase.composition,
                        state.temperature_k,
                        state.pressure_pa,
                    )
                    .map_err(|error| format!("Engineering liquid volume unavailable: {error}"))?;
                (
                    "liquid",
                    density.molar_volume,
                    "Engineering liquid density",
                    density.model,
                    density.data,
                    density.validity,
                )
            }
            Phase::Vapor | Phase::Supercritical => (
                if phase.phase == Phase::Vapor {
                    "vapor"
                } else {
                    "supercritical"
                },
                phase.state.molar_volume,
                "Package phase molar volume",
                phase.state.model.clone(),
                phase.state.data.clone(),
                phase.state.validity,
            ),
        };
        let volume_validity = match validity {
            ValidityStatus::WithinDeclaredDomain => "within declared domain",
            ValidityStatus::Unassessed => "unassessed",
            ValidityStatus::Extrapolated => {
                return Err(
                    "The reference molar volume is outside the property validity domain.".into(),
                );
            }
        };
        let flow = stream.molar_flow_mol_s * molar_volume;
        if !positive(flow) {
            return Err(
                "The reference volumetric flow must be finite and greater than zero.".into(),
            );
        }
        let working = time * flow;
        let gross = self.fill_fraction.map(|f| working / f);
        if !positive(working) || gross.is_some_and(|v| !positive(v)) {
            return Err("The calculated vessel volume is outside the representable range.".into());
        }
        Ok(ConversionReactorEstimate {
            scope: SCOPE.into(),
            reference: self.reference,
            residence_time_s: time,
            fill_fraction: self.fill_fraction,
            reference_temperature_k: state.temperature_k,
            reference_pressure_pa: state.pressure_pa,
            reference_phase: phase_label.into(),
            volume_basis: format!(
                "{operation}, {} v{} ({} {})",
                model.identifier, model.implementation_version, data.identifier, data.version
            ),
            volume_validity: volume_validity.into(),
            reference_volume_flow_m3_s: flow,
            working_volume_m3: working,
            gross_volume_m3: gross,
        })
    }
}

fn positive(value: f64) -> bool {
    value.is_finite() && value > 0.0
}
