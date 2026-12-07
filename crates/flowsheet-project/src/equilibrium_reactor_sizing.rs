//! Post-solve working-volume estimate for the equilibrium reactor.

use std::fmt;

use flowsheet_core::{Flowsheet, PortDirection, PortMedium, PortRef, StreamId, UnitId, UnitKind};
use thermo_types::COMPOSITION_SUM_TOLERANCE;

use crate::{Currency, Fingerprints, Provenance, ResultSet};

/// Actual volumetric flow at the equilibrium reactor outlet temperature and pressure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EquilibriumReactorVolumeBasis {
    /// Single vapor phase on the solved package's vapor density.
    OutletVapor,
    /// Single liquid phase on the package's engineering liquid density.
    OutletEngineeringLiquid,
}

/// Explicit preliminary design inputs. There are no defaults.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EquilibriumReactorSizingInputs {
    pub basis: EquilibriumReactorVolumeBasis,
    /// Nominal residence time at the chosen basis, seconds. Must be positive.
    pub residence_time_s: f64,
    /// Additional working volume as a fraction of nominal volume. Use 0.20 for 20%.
    pub volume_margin_fraction: f64,
}

/// FEL-1/FEL-2 fluid working volume for steady, single-phase service.
#[derive(Debug, Clone, PartialEq)]
pub struct EquilibriumReactorSizing {
    pub inputs: EquilibriumReactorSizingInputs,
    pub outlet_stream: StreamId,
    pub outlet_temperature_k: f64,
    pub outlet_pressure_pa: f64,
    pub outlet_volume_flow_m3_s: f64,
    pub density_kg_m3: f64,
    pub density_basis: String,
    pub density_validity: String,
    pub provenance: Provenance,
    pub nominal_working_volume_m3: f64,
    pub working_volume_with_margin_m3: f64,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EquilibriumReactorSizingError {
    InvalidInput(&'static str),
    WrongUnit,
    MissingData(String),
    DensityUnavailable(String),
    StaleResults,
    OutsideDomain(String),
}

impl fmt::Display for EquilibriumReactorSizingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput(message) => f.write_str(message),
            Self::WrongUnit => f.write_str("Select an equilibrium reactor."),
            Self::MissingData(message) => write!(f, "Sizing data unavailable. {message}"),
            Self::DensityUnavailable(message) => write!(f, "Engineering liquid density {message}"),
            Self::StaleResults => {
                f.write_str("Solve the project again to refresh the sizing basis.")
            }
            Self::OutsideDomain(message) => write!(f, "Outside the sizing domain. {message}"),
        }
    }
}

impl std::error::Error for EquilibriumReactorSizingError {}

/// Size a connected equilibrium reactor from a normal project solve or current
/// stored results. Obtain `current` from the project that owns the flowsheet.
/// This calculation does not modify the project, results, balances or reaction solve.
pub fn size_equilibrium_reactor(
    flowsheet: &Flowsheet,
    results: Option<&ResultSet>,
    current: &Fingerprints,
    reactor: UnitId,
    inputs: EquilibriumReactorSizingInputs,
) -> Result<EquilibriumReactorSizing, EquilibriumReactorSizingError> {
    use EquilibriumReactorSizingError as Error;
    use EquilibriumReactorVolumeBasis::{OutletEngineeringLiquid, OutletVapor};

    fn positive(value: f64) -> bool {
        value.is_finite() && value > 0.0
    }

    if !positive(inputs.residence_time_s) {
        return Err(Error::InvalidInput(
            "Enter a finite residence time greater than 0 s.",
        ));
    }
    if !inputs.volume_margin_fraction.is_finite() || inputs.volume_margin_fraction < 0.0 {
        return Err(Error::InvalidInput(
            "Enter a finite, nonnegative working-volume margin.",
        ));
    }

    let unit = flowsheet
        .unit(reactor)
        .filter(|unit| unit.kind == UnitKind::EquilibriumReactor)
        .ok_or(Error::WrongUnit)?;
    let outlet = unit
        .ports()
        .iter()
        .position(|p| p.direction == PortDirection::Outlet && p.medium == PortMedium::Material)
        .and_then(|port| flowsheet.stream_at(PortRef::new(reactor, port)))
        .ok_or_else(|| {
            Error::MissingData("Connect the material outlet and solve the project.".into())
        })?;
    let results = results.ok_or_else(|| Error::MissingData("Solve the project first.".into()))?;
    match (
        results.unit_currency(reactor, current),
        results.stream_currency(flowsheet, outlet.id, current),
    ) {
        (Currency::Stale, _) | (_, Currency::Stale) => return Err(Error::StaleResults),
        (Currency::Current, Currency::Current) => {}
        _ => {
            return Err(Error::MissingData(
                "Solve the project for reactor and outlet results.".into(),
            ));
        }
    }
    let stream = results
        .streams
        .get(&outlet.id)
        .ok_or_else(|| Error::MissingData("No material outlet result is available.".into()))?;
    let state = stream
        .state
        .as_ref()
        .ok_or_else(|| Error::MissingData("The outlet has no thermodynamic state.".into()))?;
    if !positive(stream.molar_flow_mol_s)
        || !positive(stream.mass_flow_kg_s)
        || !positive(state.temperature_k)
        || !positive(state.pressure_pa)
    {
        return Err(Error::OutsideDomain(
            "The outlet needs positive finite flow, temperature and absolute pressure.".into(),
        ));
    }

    let [phase] = state.phases.as_slice() else {
        return Err(Error::OutsideDomain(
            "The outlet must contain exactly one flowing phase.".into(),
        ));
    };
    if !phase.fraction.is_finite() || (phase.fraction - 1.0).abs() > COMPOSITION_SUM_TOLERANCE {
        return Err(Error::OutsideDomain(
            "The outlet phase must account for the entire outlet flow.".into(),
        ));
    }
    if phase.validity == "extrapolated" {
        return Err(Error::OutsideDomain(
            "The outlet phase is extrapolated by the property package.".into(),
        ));
    }
    let provenance = stream.provenance.as_ref().unwrap_or(&results.provenance);
    let (flow, density, basis, validity) = match (inputs.basis, phase.label.as_str()) {
        (OutletVapor, "vapor") => (
            stream.mass_flow_kg_s / phase.density_kg_m3,
            phase.density_kg_m3,
            format!(
                "{} v{} vapor density",
                provenance.model, provenance.model_version
            ),
            phase.validity.as_str(),
        ),
        (OutletEngineeringLiquid, "liquid") => {
            let density = phase.engineering_liquid_density.as_ref().ok_or_else(|| {
                Error::MissingData("The solved outlet has no package engineering liquid density. Solve again if this is a stored result.".into())
            })?;
            if density.validity.as_deref() == Some("extrapolated") {
                return Err(Error::OutsideDomain(density.basis.clone()));
            }
            let mass_density = density
                .density_kg_m3
                .ok_or_else(|| Error::DensityUnavailable(density.basis.clone()))?;
            let flow = stream.engineering_liquid_volume_flow_m3_s.ok_or_else(|| {
                Error::MissingData(
                    "The solved outlet has no engineering liquid volumetric flow.".into(),
                )
            })?;
            (
                flow,
                mass_density,
                density.basis.clone(),
                density.validity.as_deref().unwrap_or("unassessed"),
            )
        }
        _ => {
            return Err(Error::OutsideDomain(format!(
                "The selected basis cannot use a {} outlet.",
                phase.label
            )));
        }
    };
    if !positive(flow) || !positive(density) {
        return Err(Error::OutsideDomain(
            "The outlet volumetric flow and its density must be finite and positive.".into(),
        ));
    }
    let nominal_working_volume_m3 = flow * inputs.residence_time_s;
    let working_volume_with_margin_m3 =
        nominal_working_volume_m3 * (1.0 + inputs.volume_margin_fraction);
    if !positive(nominal_working_volume_m3) || !positive(working_volume_with_margin_m3) {
        return Err(Error::OutsideDomain(
            "The working volume is outside the representable positive range.".into(),
        ));
    }
    let mut warnings = stream.warnings.clone();
    if phase.validity != "within declared domain" || validity != "within declared domain" {
        warnings.push("The package did not establish the model domain for the outlet phase or its sizing density.".into());
    }

    Ok(EquilibriumReactorSizing {
        inputs,
        outlet_stream: outlet.id,
        outlet_temperature_k: state.temperature_k,
        outlet_pressure_pa: state.pressure_pa,
        outlet_volume_flow_m3_s: flow,
        density_kg_m3: density,
        density_basis: basis,
        density_validity: validity.into(),
        provenance: provenance.clone(),
        nominal_working_volume_m3,
        working_volume_with_margin_m3,
        warnings,
    })
}
