//! Preliminary continuous yield reactor sizing on an inlet space-time basis.

use property_packages::{EquilibriumPhase, FlowsheetPackage};
use serde::{Deserialize, Serialize};
use thermo_types::{Phase, ValidityStatus};

use crate::MaterialStream;

/// Independent design inputs for a preliminary yield reactor volume.
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct YieldReactorSizing {
    /// Design residence time expressed as space time at the actual inlet conditions, s.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub residence_time_s: Option<f64>,
    /// Liquid working volume divided by gross internal vessel volume, in (0, 1].
    /// When absent, only the working volume is estimated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill_fraction: Option<f64>,
}

/// Property basis for the actual inlet volumetric flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum YieldReactorVolumeBasis {
    LiquidEngineeringDensity,
    VaporPackageVolume,
    SupercriticalPackageVolume,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct YieldReactorVolumeEstimate {
    pub basis: YieldReactorVolumeBasis,
    pub inlet_temperature_k: f64,
    pub inlet_pressure_pa: f64,
    pub inlet_volume_flow_m3_s: f64,
    pub residence_time_s: f64,
    pub working_volume_m3: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill_fraction: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gross_volume_m3: Option<f64>,
    /// The package supplied the volume but has not assessed its validity.
    pub inlet_volume_domain_unassessed: bool,
}

impl YieldReactorVolumeEstimate {
    pub fn numbers(&self) -> impl Iterator<Item = f64> {
        [
            self.inlet_temperature_k,
            self.inlet_pressure_pa,
            self.inlet_volume_flow_m3_s,
            self.residence_time_s,
            self.working_volume_m3,
        ]
        .into_iter()
        .chain(self.fill_fraction)
        .chain(self.gross_volume_m3)
    }
}

/// Post-solve sizing status, independent of the unit's balances.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum YieldReactorSizingResult {
    Estimated(YieldReactorVolumeEstimate),
    Unavailable { diagnostic: String },
}

fn positive_finite(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

fn single_phase<'a>(
    stream: Option<&'a MaterialStream>,
    port: &str,
) -> Result<(&'a MaterialStream, &'a EquilibriumPhase), String> {
    let stream = stream.ok_or_else(|| format!("Missing solved {port} stream."))?;
    if !positive_finite(stream.molar_flow_mol_s) {
        return Err(format!(
            "Sizing requires finite, positive {port} molar flow."
        ));
    }
    let state = stream
        .state
        .as_ref()
        .ok_or_else(|| format!("Missing solved {port} state."))?;
    let mut phases = state.phases.iter().filter(|p| p.phase_fraction > 0.0);
    let phase = phases
        .next()
        .ok_or_else(|| format!("Missing flowing {port} phase."))?;
    if phases.next().is_some() {
        return Err(format!(
            "Multiphase {port} flow is outside the sizing domain."
        ));
    }
    Ok((stream, phase))
}

impl YieldReactorSizing {
    pub fn evaluate(
        self,
        inlet: Option<&MaterialStream>,
        outlet: Option<&MaterialStream>,
        package: &dyn FlowsheetPackage,
    ) -> YieldReactorSizingResult {
        match self.estimate(inlet, outlet, package) {
            Ok(estimate) => YieldReactorSizingResult::Estimated(estimate),
            Err(diagnostic) => YieldReactorSizingResult::Unavailable { diagnostic },
        }
    }

    fn estimate(
        self,
        inlet: Option<&MaterialStream>,
        outlet: Option<&MaterialStream>,
        package: &dyn FlowsheetPackage,
    ) -> Result<YieldReactorVolumeEstimate, String> {
        let time = self
            .residence_time_s
            .ok_or("Enter an independent residence time in seconds.")?;
        if !positive_finite(time) {
            return Err("Residence time must be finite and greater than zero.".into());
        }
        if self
            .fill_fraction
            .is_some_and(|f| !positive_finite(f) || f > 1.0)
        {
            return Err("Liquid fill fraction must be finite and in (0, 1].".into());
        }

        let (inlet, phase) = single_phase(inlet, "inlet")?;
        let (_, product) = single_phase(outlet, "outlet")?;
        if phase.phase != product.phase {
            return Err(
                "Different inlet and outlet phase labels are outside the sizing domain.".into(),
            );
        }
        if self.fill_fraction.is_some() && phase.phase != Phase::Liquid {
            return Err("Liquid fill allowance requires a liquid inlet and outlet.".into());
        }

        let state = &phase.state;
        if !positive_finite(state.temperature_k) || !positive_finite(state.pressure_pa) {
            return Err(
                "Inlet volume requires a finite, positive temperature and absolute pressure."
                    .into(),
            );
        }
        let (basis, molar_volume, validity) = match phase.phase {
            Phase::Liquid => {
                let density = package
                    .engineering_liquid_density(
                        &phase.composition,
                        state.temperature_k,
                        state.pressure_pa,
                    )
                    .map_err(|error| {
                        format!("Inlet engineering liquid volume unavailable ({error}).")
                    })?;
                (
                    YieldReactorVolumeBasis::LiquidEngineeringDensity,
                    density.molar_volume,
                    density.validity,
                )
            }
            Phase::Vapor => (
                YieldReactorVolumeBasis::VaporPackageVolume,
                state.molar_volume,
                state.validity,
            ),
            Phase::Supercritical => (
                YieldReactorVolumeBasis::SupercriticalPackageVolume,
                state.molar_volume,
                state.validity,
            ),
        };
        if validity == ValidityStatus::Extrapolated {
            return Err(
                "Inlet phase volume is outside the property's declared validity domain.".into(),
            );
        }
        let flow = inlet.molar_flow_mol_s * molar_volume;
        let working = flow * time;
        let gross = self.fill_fraction.map(|f| working / f);
        if !positive_finite(flow)
            || !positive_finite(working)
            || gross.is_some_and(|v| !positive_finite(v))
        {
            return Err(
                "Inlet flow or vessel volume is outside the positive finite numerical range."
                    .into(),
            );
        }
        Ok(YieldReactorVolumeEstimate {
            basis,
            inlet_temperature_k: state.temperature_k,
            inlet_pressure_pa: state.pressure_pa,
            inlet_volume_flow_m3_s: flow,
            residence_time_s: time,
            working_volume_m3: working,
            fill_fraction: self.fill_fraction,
            gross_volume_m3: gross,
            inlet_volume_domain_unassessed: validity == ValidityStatus::Unassessed,
        })
    }
}
