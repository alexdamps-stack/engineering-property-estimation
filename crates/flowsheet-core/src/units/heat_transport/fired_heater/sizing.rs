//! FEL-1/FEL-2 fired input and effective exposed process surface screen.

use serde::{Deserialize, Serialize};

use crate::unit::{Sign, check_optional};

/// Fuel energy basis used by the efficiency and (independently) the heating value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FuelHeatingValueBasis {
    /// Lower heating value.
    Lhv,
    /// Higher heating value.
    Hhv,
}

impl FuelHeatingValueBasis {
    /// Abbreviation used in engineering readouts.
    pub fn label(self) -> &'static str {
        match self {
            Self::Lhv => "LHV",
            Self::Hhv => "HHV",
        }
    }
}

/// Explicit preliminary design basis. Unset values allow an incomplete draft.
/// For equations and validity domain, see docs/fired-heater-fel-sizing.md.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FiredHeaterSizingSpec {
    /// Design absorbed duty divided by fuel heat input, in (0, 1].
    pub thermal_efficiency: Option<f64>,
    /// Heating-value basis of the fuel heat input used in the efficiency.
    pub efficiency_basis: Option<FuelHeatingValueBasis>,
    /// Allowable average absorbed flux on the effective exposed process surface, W/m².
    pub allowable_absorbed_flux_w_m2: Option<f64>,
    /// Fractional increase to solved absorbed duty, at least zero (0.20 adds 20%).
    pub absorbed_duty_margin: Option<f64>,
    /// Optional mass-specific heating value of the actual supplied fuel, J/kg.
    pub fuel_heating_value_j_kg: Option<f64>,
    /// Heating-value basis of the specified fuel datum.
    pub fuel_heating_value_basis: Option<FuelHeatingValueBasis>,
}

/// Steady-state FEL-1/FEL-2 screen at the margined process load.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FiredHeaterSizingEstimate {
    /// Solved process duty with the design margin applied, W.
    pub design_absorbed_duty_w: f64,
    /// Fuel heat input needed at the design absorbed duty, W.
    pub fired_input_w: f64,
    /// Basis of fired input and any calculated fuel mass flow.
    pub efficiency_basis: FuelHeatingValueBasis,
    /// Effective exposed surface for the entire design absorbed duty, m².
    pub exposed_surface_m2: f64,
    /// Design fuel mass flow, kg/s, when a valid matched heating value is supplied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fuel_mass_flow_kg_s: Option<f64>,
}

impl FiredHeaterSizingSpec {
    pub(super) fn estimate(
        &self,
        duty_w: f64,
        warnings: &mut Vec<String>,
    ) -> Option<FiredHeaterSizingEstimate> {
        let mut issues = Vec::new();
        for (field, value, range) in [
            (
                "thermal efficiency",
                self.thermal_efficiency,
                Sign::Efficiency,
            ),
            (
                "allowable average absorbed flux (W/m²)",
                self.allowable_absorbed_flux_w_m2,
                Sign::Positive,
            ),
            (
                "absorbed duty margin",
                self.absorbed_duty_margin,
                Sign::NonNegative,
            ),
        ] {
            check_optional(&mut issues, field, value, range);
        }
        warnings.extend(issues.iter().map(|issue| {
            format!(
                "For fired heater FEL sizing, {} {}.",
                issue.field, issue.problem
            )
        }));
        if self.efficiency_basis.is_none() {
            warnings.push(
                "For fired heater FEL sizing, the efficiency heating-value basis is missing."
                    .into(),
            );
        }
        if !duty_w.is_finite() || duty_w <= 0.0 {
            warnings.push(
                "Fired heater FEL sizing requires a finite, positive solved absorbed process duty."
                    .into(),
            );
            return None;
        }
        if !issues.is_empty() {
            return None;
        }
        let basis = self.efficiency_basis?;
        let design_absorbed_duty_w = duty_w * (1.0 + self.absorbed_duty_margin?);
        let fired_input_w = design_absorbed_duty_w / self.thermal_efficiency?;
        let exposed_surface_m2 = design_absorbed_duty_w / self.allowable_absorbed_flux_w_m2?;
        if [design_absorbed_duty_w, fired_input_w, exposed_surface_m2]
            .into_iter()
            .any(|value| !value.is_finite() || value <= 0.0)
        {
            warnings.push(
                "For fired heater FEL sizing, the computed duty, fired input or exposed surface is outside the positive finite numerical range."
                    .into(),
            );
            return None;
        }
        let fuel_mass_flow_kg_s = match self.fuel_mass_flow(fired_input_w, basis) {
            Ok(flow) => Some(flow),
            Err(reason) => {
                warnings.push(format!(
                    "Fired heater FEL fuel mass flow is unavailable. {reason}."
                ));
                None
            }
        };
        Some(FiredHeaterSizingEstimate {
            design_absorbed_duty_w,
            fired_input_w,
            efficiency_basis: basis,
            exposed_surface_m2,
            fuel_mass_flow_kg_s,
        })
    }

    fn fuel_mass_flow(
        &self,
        fired_input_w: f64,
        basis: FuelHeatingValueBasis,
    ) -> Result<f64, &'static str> {
        let heating_value = self
            .fuel_heating_value_j_kg
            .ok_or("Supply a fuel heating value (J/kg)")?;
        if !heating_value.is_finite() || heating_value <= 0.0 {
            return Err("Fuel heating value (J/kg) must be finite and positive");
        }
        let fuel_basis = self
            .fuel_heating_value_basis
            .ok_or("Specify the fuel heating-value basis")?;
        if fuel_basis != basis {
            return Err("Fuel heating-value basis must match the efficiency basis");
        }
        let fuel_flow = fired_input_w / heating_value;
        if !fuel_flow.is_finite() || fuel_flow <= 0.0 {
            return Err("Computed fuel mass flow is outside the positive finite numerical range");
        }
        Ok(fuel_flow)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn design() -> FiredHeaterSizingSpec {
        FiredHeaterSizingSpec {
            thermal_efficiency: Some(0.8),
            efficiency_basis: Some(FuelHeatingValueBasis::Lhv),
            allowable_absorbed_flux_w_m2: Some(30_000.0),
            absorbed_duty_margin: Some(0.20),
            fuel_heating_value_j_kg: Some(50_000_000.0),
            fuel_heating_value_basis: Some(FuelHeatingValueBasis::Lhv),
        }
    }

    #[test]
    fn sizing_applies_margin_to_absorbed_load_then_calculates_input_area_and_fuel() {
        let mut warnings = Vec::new();
        let result = design().estimate(1_000_000.0, &mut warnings).unwrap();
        assert!(warnings.is_empty());
        assert_eq!(result.efficiency_basis, FuelHeatingValueBasis::Lhv);
        assert!((result.design_absorbed_duty_w - 1_200_000.0).abs() < 1e-8);
        assert!((result.fired_input_w - 1_500_000.0).abs() < 1e-8);
        assert!((result.exposed_surface_m2 - 40.0).abs() < 1e-12);
        assert!((result.fuel_mass_flow_kg_s.unwrap() - 0.03).abs() < 1e-14);
    }

    #[test]
    fn invalid_or_missing_design_inputs_are_reported() {
        let design = design();
        let mut warnings = Vec::new();
        assert!(
            FiredHeaterSizingSpec::default()
                .estimate(100.0, &mut warnings)
                .is_none()
        );
        assert_eq!(warnings.len(), 4);
        assert!(warnings.iter().all(|w| w.contains("missing")));
        for (spec, duty, message) in [
            (
                FiredHeaterSizingSpec {
                    thermal_efficiency: Some(1.1),
                    ..design
                },
                100.0,
                "thermal efficiency",
            ),
            (
                FiredHeaterSizingSpec {
                    thermal_efficiency: Some(0.0),
                    ..design
                },
                100.0,
                "thermal efficiency",
            ),
            (
                FiredHeaterSizingSpec {
                    allowable_absorbed_flux_w_m2: Some(0.0),
                    ..design
                },
                100.0,
                "absorbed flux",
            ),
            (
                FiredHeaterSizingSpec {
                    allowable_absorbed_flux_w_m2: Some(f64::NAN),
                    ..design
                },
                100.0,
                "finite",
            ),
            (
                FiredHeaterSizingSpec {
                    absorbed_duty_margin: Some(-0.2),
                    ..design
                },
                100.0,
                "duty margin",
            ),
            (design, 0.0, "positive solved absorbed process duty"),
            (design, f64::MAX, "positive finite numerical range"),
        ] {
            let mut warnings = Vec::new();
            assert!(spec.estimate(duty, &mut warnings).is_none());
            assert!(warnings[0].contains(message), "{warnings:?}");
        }
    }

    #[test]
    fn fuel_requires_a_positive_heating_value_and_matching_basis() {
        let design = design();
        for (value, basis, message) in [
            (None, None, "Supply a fuel heating value"),
            (
                Some(0.0),
                design.fuel_heating_value_basis,
                "finite and positive",
            ),
            (
                Some(f64::INFINITY),
                design.fuel_heating_value_basis,
                "finite and positive",
            ),
            (
                design.fuel_heating_value_j_kg,
                None,
                "Specify the fuel heating-value basis",
            ),
            (
                design.fuel_heating_value_j_kg,
                Some(FuelHeatingValueBasis::Hhv),
                "must match",
            ),
        ] {
            let spec = FiredHeaterSizingSpec {
                fuel_heating_value_j_kg: value,
                fuel_heating_value_basis: basis,
                ..design
            };
            let mut warnings = Vec::new();
            let result = spec.estimate(1_000_000.0, &mut warnings).unwrap();
            assert!((result.fired_input_w - 1_500_000.0).abs() < 1e-8);
            assert!((result.exposed_surface_m2 - 40.0).abs() < 1e-12);
            assert_eq!(result.fuel_mass_flow_kg_s, None);
            assert!(warnings[0].contains(message), "{warnings:?}");
        }
    }
}
