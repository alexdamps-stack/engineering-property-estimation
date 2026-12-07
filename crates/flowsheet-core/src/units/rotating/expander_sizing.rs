//! Single-point FEL capacity and power estimates from a solved expander.

use property_packages::{EquilibriumPhase, EquilibriumState};
use thermo_types::{Phase, ValidityStatus};

/// Optional inputs for a preliminary expander/generator estimate.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ExpanderSizingSpec {
    /// Design inlet flow before margin, at the solved conditions, mol/s.
    pub design_molar_flow_mol_s: Option<f64>,
    /// Capacity flow / design flow, at least 1.
    pub flow_margin_factor: Option<f64>,
    /// Shaft rating / shaft power at capacity flow, at least 1.
    pub shaft_margin_factor: Option<f64>,
    /// Electrical power out / mechanical power in, on a directly coupled shaft.
    pub generator_efficiency: Option<f64>,
}

/// Result of a requested sizing run. A diagnostic leaves the process solve intact.
#[derive(Debug, Clone, PartialEq)]
pub enum ExpanderSizing {
    Calculated(ExpanderSizingValues),
    Unavailable(String),
}

/// Positive design estimates at the solved inlet state and pressure ratio.
#[derive(Debug, Clone, PartialEq)]
pub struct ExpanderSizingValues {
    pub inlet_temperature_k: f64,
    pub inlet_pressure_pa: f64,
    /// Inlet volumetric capacity at actual T and p, including flow margin.
    pub inlet_capacity_m3_s: f64,
    /// Mechanical rating at capacity flow, including shaft margin.
    pub shaft_rating_w: f64,
    /// Corresponding real electrical output rating, W.
    pub generator_rating_w: f64,
    /// Endpoint properties carry an unassessed domain or inferred interval.
    pub property_domain_unassessed: bool,
}

impl ExpanderSizingSpec {
    pub(super) fn estimate(
        self,
        inlet: &EquilibriumState,
        outlet: &EquilibriumState,
        solved_flow_mol_s: f64,
        solved_power_w: f64,
    ) -> ExpanderSizing {
        match self.values(inlet, outlet, solved_flow_mol_s, solved_power_w) {
            Ok(values) => ExpanderSizing::Calculated(values),
            Err(reason) => ExpanderSizing::Unavailable(reason),
        }
    }

    fn values(
        self,
        inlet: &EquilibriumState,
        outlet: &EquilibriumState,
        solved_flow_mol_s: f64,
        solved_power_w: f64,
    ) -> Result<ExpanderSizingValues, String> {
        let design_flow = self
            .design_molar_flow_mol_s
            .ok_or("Enter the design inlet molar flow.")?;
        if !positive(design_flow) || design_flow < solved_flow_mol_s {
            return Err(
                "Design inlet molar flow must be finite, positive and at least the solved flow."
                    .into(),
            );
        }
        let flow_factor = margin_factor(self.flow_margin_factor, "flow margin factor")?;
        let shaft_factor = margin_factor(self.shaft_margin_factor, "shaft rating margin factor")?;
        let efficiency = self
            .generator_efficiency
            .ok_or("Enter the generator efficiency.")?;
        if !positive(efficiency) || efficiency > 1.0 {
            return Err("Generator efficiency must be in (0, 1].".into());
        }
        let inlet_phase = gas_phase(inlet, "inlet")?;
        let outlet_phase = gas_phase(outlet, "outlet")?;
        let recovered_power_w = -solved_power_w;
        if outlet.pressure_pa >= inlet.pressure_pa || !positive(recovered_power_w) {
            return Err(
                "Sizing requires a pressure drop and positive recovered shaft power.".into(),
            );
        }
        if !positive(inlet_phase.state.molar_volume) {
            return Err("Inlet phase molar volume is unavailable or invalid.".into());
        }
        let capacity_flow = design_flow * flow_factor;
        let inlet_capacity_m3_s = capacity_flow * inlet_phase.state.molar_volume;
        let shaft_rating_w = (recovered_power_w / solved_flow_mol_s) * capacity_flow * shaft_factor;
        let generator_rating_w = efficiency * shaft_rating_w;
        if ![inlet_capacity_m3_s, shaft_rating_w, generator_rating_w]
            .into_iter()
            .all(positive)
        {
            return Err("Sizing estimates exceed the positive finite numerical range.".into());
        }
        Ok(ExpanderSizingValues {
            inlet_temperature_k: inlet.temperature_k,
            inlet_pressure_pa: inlet.pressure_pa,
            inlet_capacity_m3_s,
            shaft_rating_w,
            generator_rating_w,
            property_domain_unassessed: [inlet_phase, outlet_phase].iter().any(|phase| {
                phase.state.validity == ValidityStatus::Unassessed
                    || phase.state.inferred_regression_interval
            }),
        })
    }
}

fn positive(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

fn margin_factor(value: Option<f64>, name: &str) -> Result<f64, String> {
    let value = value.ok_or_else(|| format!("Enter the {name}."))?;
    if !value.is_finite() || value < 1.0 {
        return Err(format!("The {name} must be finite and at least 1."));
    }
    Ok(value)
}

fn gas_phase<'a>(
    state: &'a EquilibriumState,
    endpoint: &str,
) -> Result<&'a EquilibriumPhase, String> {
    let phase = match state.phases.as_slice() {
        [phase] => phase,
        [] => return Err(format!("Expander {endpoint} phase data are missing.")),
        _ => return Err(format!("Expander {endpoint} is multiphase.")),
    };
    if !matches!(phase.phase, Phase::Vapor | Phase::Supercritical) {
        return Err(format!(
            "Expander {endpoint} must be vapor or supercritical."
        ));
    }
    if phase.state.validity == ValidityStatus::Extrapolated {
        return Err(format!(
            "Expander {endpoint} properties are outside their declared domain."
        ));
    }
    Ok(phase)
}
