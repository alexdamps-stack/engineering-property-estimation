//! Preliminary sizing at a solved liquid-pump operating point.

use flowsheet_core::{Flowsheet, PortRef, UnitId, UnitKind};
use thermo_types::ValidityStatus;

use crate::results::validity_label;
use crate::{Currency, Fingerprints, PumpHydraulicsResult, ResultSet};

/// User-supplied basis at the solved flow and head. See `docs/pump-fel-sizing.md`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PumpSizingBasis {
    /// Hydraulic power divided by mechanical pump shaft power, in (0, 1].
    pub pump_efficiency: f64,
    /// Fraction added to the shaft power for a directly coupled driver, >= 0.
    pub driver_service_margin: f64,
    /// Vendor NPSH required, m of pumped liquid, at this same point and suction datum.
    pub vendor_npsh_required_m: Option<f64>,
}

impl PumpSizingBasis {
    /// Rejects missing or nonphysical assumptions before any rating is calculated.
    pub fn validate(self) -> Result<(), &'static str> {
        if !self.pump_efficiency.is_finite()
            || self.pump_efficiency <= 0.0
            || self.pump_efficiency > 1.0
        {
            return Err("Pump efficiency must be finite, greater than 0 and at most 1.");
        }
        if !self.driver_service_margin.is_finite() || self.driver_service_margin < 0.0 {
            return Err("Driver service margin must be finite and at least 0.");
        }
        if self.vendor_npsh_required_m.is_some_and(|v| !positive(v)) {
            return Err("Vendor NPSH required must be finite and greater than 0 m.");
        }
        Ok(())
    }

    fn estimate(self, h: &PumpHydraulicsResult) -> Result<PumpSizingEstimate, String> {
        let density = &h.inlet_density;
        if density.density_kg_m3.filter(|&v| positive(v)).is_none() {
            return Err(format!(
                "Engineering inlet density is missing or invalid ({}).",
                density.basis
            ));
        }
        if density.validity.as_deref() != Some(validity_label(ValidityStatus::WithinDeclaredDomain))
        {
            return Err(format!(
                "Engineering inlet density must be within its declared domain ({}).",
                density.validity.as_deref().unwrap_or("validity missing")
            ));
        }
        let flow_m3_s = h
            .inlet_volumetric_flow_m3_s
            .filter(|&v| positive(v))
            .ok_or("Sizing requires a finite, positive liquid flow.")?;
        let head_m = h
            .differential_head_m
            .filter(|&v| positive(v))
            .ok_or("Sizing requires a finite, positive pump differential head.")?;
        let hydraulic_power_w = h
            .hydraulic_power_w
            .filter(|&v| positive(v))
            .ok_or("Sizing requires a finite, positive hydraulic power.")?;
        let shaft_power_w = hydraulic_power_w / self.pump_efficiency;
        let driver_rating_w = shaft_power_w * (1.0 + self.driver_service_margin);
        if !positive(driver_rating_w) {
            return Err("Estimated driver rating exceeds the finite numerical range.".into());
        }
        let npsh_available_m = h.npsh_available_m.filter(|v| v.is_finite()).ok_or_else(|| {
            h.npsh_note
                .clone()
                .unwrap_or_else(|| "No finite inlet NPSH estimate is available.".into())
        });
        let npsh_margin_m = npsh_available_m
            .as_ref()
            .ok()
            .zip(self.vendor_npsh_required_m)
            .map(|(available, required)| available - required)
            .filter(|v| v.is_finite());
        let npsh_margin_note = if self.vendor_npsh_required_m.is_none() {
            Some("Vendor NPSH required was not supplied.")
        } else if npsh_margin_m.is_some_and(|v| v <= 0.0) {
            Some("The inlet NPSH estimate does not exceed the vendor requirement.")
        } else if npsh_available_m.is_ok() && npsh_margin_m.is_none() {
            Some("The NPSH difference exceeds the finite numerical range.")
        } else {
            None
        };
        Ok(PumpSizingEstimate {
            basis: self,
            flow_m3_s,
            head_m,
            hydraulic_power_w,
            shaft_power_w,
            driver_rating_w,
            inlet_density_basis: density.basis.clone(),
            npsh_available_m,
            npsh_margin_note,
            npsh_margin_m,
        })
    }
}

fn positive(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

/// FEL-1/FEL-2 sizing at a single simulated operating point.
#[derive(Debug, Clone, PartialEq)]
pub struct PumpSizingEstimate {
    pub basis: PumpSizingBasis,
    /// Inlet liquid volumetric flow, m³/s.
    pub flow_m3_s: f64,
    /// Pressure rise converted using inlet liquid density, m.
    pub head_m: f64,
    /// Hydraulic power transferred to the liquid, W.
    pub hydraulic_power_w: f64,
    /// Estimated pump mechanical input power at this point, W.
    pub shaft_power_w: f64,
    /// Minimum preliminary driver mechanical output rating, W.
    pub driver_rating_w: f64,
    /// Engineering density model and data identity.
    pub inlet_density_basis: String,
    /// Inlet pressure-only NPSH available, m, or the property diagnostic.
    pub npsh_available_m: Result<f64, String>,
    /// Signed available minus vendor required, m, when both are available.
    pub npsh_margin_m: Option<f64>,
    /// Missing vendor data, an NPSH shortfall, or a numerical limitation.
    pub npsh_margin_note: Option<&'static str>,
}

impl ResultSet {
    /// Sizes a pump using current results. The screen does not modify the solution or balance.
    pub fn size_pump(
        &self,
        flowsheet: &Flowsheet,
        fingerprints: &Fingerprints,
        pump: UnitId,
        basis: PumpSizingBasis,
    ) -> Result<PumpSizingEstimate, String> {
        basis.validate()?;
        if flowsheet
            .unit(pump)
            .is_none_or(|u| u.kind != UnitKind::Pump)
        {
            return Err("Select a pump to estimate its sizing.".into());
        }
        if self.unit_currency(pump, fingerprints) != Currency::Current {
            return Err("Solve the current flowsheet to size this pump.".into());
        }
        let h = self.units[&pump]
            .rotating
            .as_ref()
            .and_then(|r| r.pump_hydraulics.as_ref())
            .ok_or("Pump hydraulics are unavailable. Sizing requires a solve with liquid flow.")?;
        for (port, name) in [(0, "inlet"), (1, "discharge")] {
            let stream = flowsheet
                .stream_at(PortRef::new(pump, port))
                .ok_or_else(|| format!("Sizing requires a connected pump {name}."))?;
            if self.stream_currency(flowsheet, stream.id, fingerprints) != Currency::Current {
                return Err(format!(
                    "Sizing requires a current pump {name} stream result."
                ));
            }
            let single_liquid = self
                .streams
                .get(&stream.id)
                .and_then(|s| s.state.as_ref())
                .is_some_and(|s| matches!(s.phases.as_slice(), [p] if p.label == "liquid"));
            if !single_liquid {
                return Err(format!(
                    "Sizing requires a single liquid phase at the pump {name}."
                ));
            }
        }
        basis.estimate(h)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EngineeringDensityResult;

    fn basis() -> PumpSizingBasis {
        PumpSizingBasis {
            pump_efficiency: 0.8,
            driver_service_margin: 0.2,
            vendor_npsh_required_m: Some(5.0),
        }
    }

    #[test]
    fn sizes_at_solved_point_and_preserves_a_signed_npsh_margin() {
        let mut h = PumpHydraulicsResult {
            inlet_volumetric_flow_m3_s: Some(0.01),
            differential_head_m: Some(200_000.0 / (1000.0 * 9.80665)),
            hydraulic_power_w: Some(2000.0),
            npsh_available_m: Some(4.0),
            npsh_note: None,
            inlet_density: EngineeringDensityResult {
                density_kg_m3: Some(1000.0),
                basis: "analytical fixture".into(),
                validity: Some(validity_label(ValidityStatus::WithinDeclaredDomain).into()),
                pressure_corrected: None,
            },
        };
        let estimate = basis().estimate(&h).unwrap();
        assert_eq!(estimate.flow_m3_s, 0.01);
        assert!((estimate.head_m - 20.394_324_259_6).abs() < 1e-9);
        assert_eq!(estimate.hydraulic_power_w, 2000.0);
        assert_eq!(estimate.shaft_power_w, 2500.0);
        assert_eq!(estimate.driver_rating_w, 3000.0);
        assert_eq!(estimate.npsh_margin_m, Some(-1.0));
        assert!(estimate.npsh_margin_note.is_some());

        h.npsh_available_m = None;
        h.npsh_note = Some("bubble pressure unavailable in fixture".into());
        let estimate = basis().estimate(&h).unwrap();
        assert_eq!(estimate.driver_rating_w, 3000.0);
        assert_eq!(estimate.npsh_margin_m, None);
        assert_eq!(
            estimate.npsh_available_m.as_ref().err(),
            h.npsh_note.as_ref()
        );

        h.inlet_density.validity = Some(validity_label(ValidityStatus::Extrapolated).into());
        assert!(basis().estimate(&h).unwrap_err().contains("domain"));
    }

    #[test]
    fn rejects_nonphysical_or_nonfinite_assumptions() {
        for value in [f64::NAN, f64::INFINITY, -0.5, 0.0, 1.01] {
            assert!(
                PumpSizingBasis {
                    pump_efficiency: value,
                    ..basis()
                }
                .validate()
                .is_err()
            );
        }
        for value in [f64::NAN, f64::INFINITY, -0.1] {
            assert!(
                PumpSizingBasis {
                    driver_service_margin: value,
                    ..basis()
                }
                .validate()
                .is_err()
            );
        }
        for value in [f64::NAN, f64::INFINITY, -0.1, 0.0] {
            assert!(
                PumpSizingBasis {
                    vendor_npsh_required_m: Some(value),
                    ..basis()
                }
                .validate()
                .is_err()
            );
        }
        assert!(
            PumpSizingBasis {
                pump_efficiency: 1.0,
                driver_service_margin: 0.0,
                vendor_npsh_required_m: None,
            }
            .validate()
            .is_ok()
        );
    }
}
