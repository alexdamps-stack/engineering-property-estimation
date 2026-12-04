//! Rocha–Bravo–Fair corrugated-sheet hydraulics (1993, simplified holdup)
//! and mass transfer (1996). Equation bases: docs/a17-columns-rate-based.md.

use super::{FilmProperties, GRAVITY_M_S2};
use std::f64::consts::{FRAC_1_SQRT_2, PI};

// Standard metal Mellapak 250Y, Tsai (2010), Table 6.1.
pub(super) const AREA_M2_M3: f64 = 250.0;
pub(super) const VOID_FRACTION: f64 = 0.95;
const SIDE_M: f64 = 0.017;
const SIN_CORRUGATION: f64 = FRAC_1_SQRT_2;
const OPEN_CHANNEL: f64 = VOID_FRACTION * SIN_CORRUGATION;
// RBF (1993), Eqs. 6–7 and 29. The reference gradient in the effective
// gravity equation is distinct from the pressure gradient at the fold.
const FLOOD_REFERENCE_PA_M: f64 = 1025.0;
const HOLDUP_SENSITIVITY: f64 = 0.614 + 71.35 * SIDE_M;
// RBF (1996), as used for Mellapak by Tsai (2010), §6.2.1.
const SURFACE_ENHANCEMENT: f64 = 0.35;

#[derive(Debug, Clone)]
pub(in crate::units::columns) struct RochaBravoFair {
    pub area_m2_m3: f64,
    pub pressure_drop_pa_m: f64,
    /// Liquid volume per packed bed volume.
    pub holdup: f64,
    /// Superficial gas mass flux divided by the flux at the sub-flood fold.
    pub flood_fraction: f64,
    gas_reynolds: f64,
    gas_kinematic_viscosity: f64,
    liquid_channel_velocity: f64,
}

impl RochaBravoFair {
    pub fn evaluate(
        gas: &FilmProperties,
        liquid: &FilmProperties,
        surface_tension: f64,
        contact_angle_deg: f64,
    ) -> Result<Self, String> {
        let gas_velocity = gas.mass_flux_kg_m2_s / gas.density_kg_m3;
        let liquid_velocity = liquid.mass_flux_kg_m2_s / liquid.density_kg_m3;
        if ![
            gas_velocity,
            liquid_velocity,
            gas.density_kg_m3,
            gas.viscosity_pa_s,
            liquid.viscosity_pa_s,
            surface_tension,
        ]
        .into_iter()
        .all(|v| v.is_finite() && v > 0.0)
            || !liquid.density_kg_m3.is_finite()
            || liquid.density_kg_m3 <= gas.density_kg_m3
            || !(0.0..=180.0).contains(&contact_angle_deg)
        {
            return Err("Rocha–Bravo–Fair requires positive finite phase loads and properties, a denser liquid, and a contact angle from 0 to 180 degrees".into());
        }

        // RBF (1993), Eqs. 18–19. The characteristic length in all three
        // dimensionless groups is the corrugation side, in metres in the fit.
        let re = liquid.mass_flux_kg_m2_s * SIDE_M / liquid.viscosity_pa_s;
        let we = liquid.mass_flux_kg_m2_s * liquid_velocity * SIDE_M / surface_tension;
        let fr = liquid_velocity.powi(2) / (GRAVITY_M_S2 * SIDE_M);
        let wetting_cosine = contact_angle_deg.to_radians().cos();
        let wetting = 29.12 * (we * fr).powf(0.15) * SIDE_M.powf(0.359)
            / (re.powf(0.2)
                * VOID_FRACTION.powf(0.6)
                * (1.0 - 0.93 * wetting_cosine).powf(0.3)
                * SIN_CORRUGATION.powf(0.3));
        let reduced_gravity = GRAVITY_M_S2 * (1.0 - gas.density_kg_m3 / liquid.density_kg_m3);
        let zero_gas_holdup = (4.0 * wetting / SIDE_M).powf(2.0 / 3.0)
            * (3.0 * liquid.viscosity_pa_s * liquid_velocity
                / (liquid.density_kg_m3 * OPEN_CHANNEL * reduced_gravity))
                .cbrt();
        let limit = (1.0 / HOLDUP_SENSITIVITY).min(VOID_FRACTION);
        if !(zero_gas_holdup > 0.0 && zero_gas_holdup < limit) {
            return Err(
                "Rocha–Bravo–Fair zero-gas holdup is outside the pressure-drop closure's range"
                    .into(),
            );
        }

        // Parametrize the hydraulic curve by holdup. The maximum possible
        // dry gradient is its fold. With z = h / h0, the derivative has
        // the sign of 3 - K h0 z (5 z³ - 2), decreasing for z >= 1.
        let fold = bisect(zero_gas_holdup, limit, |h| {
            HOLDUP_SENSITIVITY * h * (5.0 * (h / zero_gas_holdup).powi(3) - 2.0) >= 3.0
        });
        let wet_gradient = |h: f64| FLOOD_REFERENCE_PA_M * (1.0 - (zero_gas_holdup / h).powi(3));
        let dry_gradient = |h: f64| wet_gradient(h) * (1.0 - HOLDUP_SENSITIVITY * h).powi(5);
        let dry_at_fold = dry_gradient(fold);

        let (quadratic, linear) = dry_gradient_coefficients(gas);
        let dry = gas_velocity * (quadratic * gas_velocity + linear);
        if !dry.is_finite() || dry >= dry_at_fold {
            return Err("Rocha–Bravo–Fair flooding exceeded: no sub-flood holdup solution".into());
        }
        let holdup = bisect(zero_gas_holdup, fold, |h| dry_gradient(h) >= dry);
        // The dry pressure-drop law is quadratic in the superficial velocity.
        let flood_velocity =
            2.0 * dry_at_fold / (linear + (linear * linear + 4.0 * quadratic * dry_at_fold).sqrt());
        let pressure_drop_pa_m = dry / (1.0 - HOLDUP_SENSITIVITY * holdup).powi(5);

        // RBF (1996) film velocities use the published ε h_L and
        // ε(1 - h_L) factors; the dry pressure-drop velocity uses ε.
        let liquid_channel_velocity = liquid_velocity / (OPEN_CHANNEL * holdup);
        let gas_channel_velocity = gas_velocity / (OPEN_CHANNEL * (1.0 - holdup));
        let gas_kinematic_viscosity = gas.viscosity_pa_s / gas.density_kg_m3;
        Ok(Self {
            area_m2_m3: SURFACE_ENHANCEMENT * wetting * AREA_M2_M3,
            pressure_drop_pa_m,
            holdup,
            flood_fraction: gas_velocity / flood_velocity,
            gas_reynolds: (gas_channel_velocity + liquid_channel_velocity) * SIDE_M
                / gas_kinematic_viscosity,
            gas_kinematic_viscosity,
            liquid_channel_velocity,
        })
    }

    pub fn gas_coefficient(&self, diffusivity: f64) -> f64 {
        let schmidt = self.gas_kinematic_viscosity / diffusivity;
        0.054 * diffusivity / SIDE_M * self.gas_reynolds.powf(0.8) * schmidt.cbrt()
    }

    pub fn liquid_coefficient(&self, diffusivity: f64) -> f64 {
        2.0 * (0.9 * diffusivity * self.liquid_channel_velocity / (PI * SIDE_M)).sqrt()
    }
}

fn dry_gradient_coefficients(gas: &FilmProperties) -> (f64, f64) {
    // RBF (1993), Eqs. 20–23. Expand the Reynolds term to allow the dry
    // equation to be inverted for the gas velocity at the hydraulic fold.
    (
        0.177 * gas.density_kg_m3 / (SIDE_M * OPEN_CHANNEL.powi(2)),
        88.774 * gas.viscosity_pa_s / (SIDE_M.powi(2) * OPEN_CHANNEL),
    )
}

fn bisect(mut lower: f64, mut upper: f64, above_root: impl Fn(f64) -> bool) -> f64 {
    for _ in 0..52 {
        let middle = lower.midpoint(upper);
        if above_root(middle) {
            upper = middle;
        } else {
            lower = middle;
        }
    }
    lower.midpoint(upper)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gas(velocity_m_s: f64) -> FilmProperties {
        FilmProperties {
            mass_flux_kg_m2_s: 1.18 * velocity_m_s,
            density_kg_m3: 1.18,
            viscosity_pa_s: 1.84e-5,
        }
    }

    fn liquid() -> FilmProperties {
        FilmProperties {
            mass_flux_kg_m2_s: 997.0 * 24.44 / 3600.0,
            density_kg_m3: 997.0,
            viscosity_pa_s: 8.9e-4,
        }
    }

    #[test]
    fn agrees_with_pressure_parameterized_equation_check() {
        // Independent scalar check parameterized by pressure gradient:
        // maximize p(1 - K h(p))^5, then solve on its lower-pressure side.
        // The fluid properties and 65° contact angle are case inputs.
        let bed = RochaBravoFair::evaluate(&gas(1.5), &liquid(), 0.072, 65.0).unwrap();
        for (calculated, expected) in [
            (bed.pressure_drop_pa_m, 102.854635970209),
            (bed.holdup, 0.0350489200704032),
            (bed.area_m2_m3, 44.0298076422233),
            (bed.flood_fraction, 0.374345463976129),
            (bed.gas_coefficient(1.6e-5), 0.0291507259785839),
            (bed.liquid_coefficient(1.9e-9), 0.000192170349502090),
        ] {
            assert!((calculated / expected - 1.0).abs() < 1e-10);
        }
    }

    #[test]
    fn approaches_the_fold_from_below_and_rejects_out_of_domain_inputs() {
        let liquid = liquid();
        let near_flood = RochaBravoFair::evaluate(&gas(4.00699), &liquid, 0.072, 65.0).unwrap();
        assert!(near_flood.flood_fraction > 0.99999);
        assert!(near_flood.pressure_drop_pa_m < 848.34);
        let error = RochaBravoFair::evaluate(&gas(4.007), &liquid, 0.072, 65.0).unwrap_err();
        assert!(error.contains("flooding exceeded"));
        assert!(RochaBravoFair::evaluate(&gas(1.5), &liquid, 0.0, 65.0).is_err());
        assert!(RochaBravoFair::evaluate(&gas(1.5), &liquid, 0.072, 181.0).is_err());
    }

    #[test]
    fn uses_mellapak_billet_schultes_pressure_basis() {
        // Independent substitution in Billet–Schultes Eqs. 11, 24–25,
        // 28–30 at the same air/water point, 0.427 m tower diameter.
        let (drop, holdup) =
            super::super::billet_schultes_mellapak_drop(&gas(1.5), &liquid(), 0.427).unwrap();
        assert!((drop / 144.42710557633606 - 1.0).abs() < 1e-10);
        assert!((holdup / 0.077388788089608 - 1.0).abs() < 1e-10);
    }
}
