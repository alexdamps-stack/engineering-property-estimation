//! Stichlmair, Bravo and Fair (1989), doi:10.1016/0950-4214(89)80016-7.

use super::{FilmProperties, GRAVITY_M_S2, Packing};

const VOIDAGE_EXPONENT: f64 = 4.65;
const HOLDUP_LOADING_FACTOR: f64 = 20.0;

#[derive(Clone, Copy)]
struct PackingConstants {
    area: f64,
    voidage: f64,
    friction: [f64; 3],
}

impl TryFrom<Packing> for PackingConstants {
    type Error = String;

    fn try_from(packing: Packing) -> Result<Self, Self::Error> {
        Ok(match packing {
            // Stichlmair et al. (1989), Table 1, dumped metal Pall rings.
            Packing::MetalPallRing25 => Self {
                area: 215.0,
                voidage: 0.94,
                friction: [0.05, 1.0, 3.0],
            },
            // Dry-curve fit in the University of Adelaide hot potassium
            // carbonate study, Table 2.2.5 (2 in).
            Packing::MetalPallRing50 => Self {
                area: 102.0,
                voidage: 0.96,
                friction: [15.98, -1.56, 2.54],
            },
            Packing::Mellapak250Y => {
                return Err("Stichlmair coefficients are unavailable for Mellapak 250Y".into());
            }
        })
    }
}

pub(in crate::units::columns) struct StichlmairBed {
    packing: PackingConstants,
    gas: FilmProperties,
    liquid_head_pa_m: f64,
    preload_holdup: f64,
    filled_drop: f64,
}

impl StichlmairBed {
    pub(in crate::units::columns) fn new(
        packing: Packing,
        gas: FilmProperties,
        liquid: &FilmProperties,
    ) -> Result<Self, String> {
        Self::with_constants(packing.try_into()?, gas, liquid)
    }

    fn with_constants(
        packing: PackingConstants,
        gas: FilmProperties,
        liquid: &FilmProperties,
    ) -> Result<Self, String> {
        if !(liquid.viscosity_pa_s > 0.0 && liquid.viscosity_pa_s <= 0.005) {
            return Err("Stichlmair holdup requires liquid viscosity at or below 5 mPa·s".into());
        }
        if !(gas.density_kg_m3 > 0.0
            && liquid.density_kg_m3.is_finite()
            && liquid.density_kg_m3 > gas.density_kg_m3
            && gas.viscosity_pa_s.is_finite()
            && gas.viscosity_pa_s > 0.0
            && gas.mass_flux_kg_m2_s.is_finite()
            && gas.mass_flux_kg_m2_s > 0.0
            && liquid.mass_flux_kg_m2_s.is_finite()
            && liquid.mass_flux_kg_m2_s > 0.0)
        {
            return Err("Stichlmair requires positive phase loads and a denser liquid".into());
        }
        let liquid_velocity = liquid.mass_flux_kg_m2_s / liquid.density_kg_m3;
        let froude = liquid_velocity.powi(2) * packing.area
            / (GRAVITY_M_S2 * packing.voidage.powf(VOIDAGE_EXPONENT));
        let preload_holdup = 0.555 * froude.cbrt();
        if !(preload_holdup > 0.0 && preload_holdup < packing.voidage) {
            return Err(
                "Stichlmair pre-loading liquid holdup is outside the packing voidage".into(),
            );
        }
        Ok(Self {
            packing,
            gas,
            liquid_head_pa_m: liquid.density_kg_m3 * GRAVITY_M_S2,
            preload_holdup,
            filled_drop: ((packing.voidage / preload_holdup - 1.0) / HOLDUP_LOADING_FACTOR).sqrt(),
        })
    }

    /// Dry drop, location of the irrigated maximum, and wet/dry exponent.
    fn branch(&self, gas_flux: f64) -> (f64, f64, f64) {
        let eps = self.packing.voidage;
        let diameter = 6.0 * (1.0 - eps) / self.packing.area;
        let re = diameter * gas_flux / self.gas.viscosity_pa_s;
        let [c1, c2, c3] = self.packing.friction;
        let inverse_re_term = c1 / re;
        let inverse_sqrt_re_term = c2 / re.sqrt();
        let friction = inverse_re_term + inverse_sqrt_re_term + c3;
        let slope = (-inverse_re_term - 0.5 * inverse_sqrt_re_term) / friction;
        let exponent = (2.0 + slope) / 3.0;
        let dry = 0.75 * friction * (1.0 - eps) / eps.powf(VOIDAGE_EXPONENT) * gas_flux.powi(2)
            / (self.gas.density_kg_m3 * diameter * self.liquid_head_pa_m);
        // Eq. (18): at the maximum, d[wet drop / wet multiplier]/d[wet drop] = 0.
        let turning_drop = bisect_increasing(0.0, self.filled_drop, |drop| {
            let holdup = self.holdup(drop);
            holdup >= eps
                || 2.0
                    * HOLDUP_LOADING_FACTOR
                    * self.preload_holdup
                    * drop.powi(2)
                    * (exponent / (1.0 - eps + holdup) + VOIDAGE_EXPONENT / (eps - holdup))
                    >= 1.0
        });
        (dry, turning_drop, exponent)
    }

    fn holdup(&self, dimensionless_drop: f64) -> f64 {
        self.preload_holdup * (1.0 + HOLDUP_LOADING_FACTOR * dimensionless_drop.powi(2))
    }

    // Rearrange Eq. (16) to express dry drop in terms of the irrigated drop.
    fn equivalent_dry_drop(&self, wet_drop: f64, exponent: f64) -> f64 {
        let eps = self.packing.voidage;
        let holdup = self.holdup(wet_drop);
        wet_drop * (1.0 - holdup / eps).max(0.0).powf(VOIDAGE_EXPONENT)
            / (1.0 + holdup / (1.0 - eps)).powf(exponent)
    }

    #[cfg(test)]
    fn pressure_drop_pa_m(&self) -> Result<f64, String> {
        self.irrigated_hydraulics().map(|(drop, _)| drop)
    }

    pub(in crate::units::columns) fn irrigated_hydraulics(&self) -> Result<(f64, f64), String> {
        let (dry, turning_drop, exponent) = self.branch(self.gas.mass_flux_kg_m2_s);
        if !(dry > 0.0 && dry < self.equivalent_dry_drop(turning_drop, exponent)) {
            return Err("Stichlmair pressure drop has no sub-flooding solution".into());
        }
        let wet = bisect_increasing(0.0, turning_drop, |drop| {
            self.equivalent_dry_drop(drop, exponent) >= dry
        });
        Ok((wet * self.liquid_head_pa_m, self.holdup(wet)))
    }

    pub(in crate::units::columns) fn flooding_fraction(&self) -> Result<f64, String> {
        let gas_flux = self.gas.mass_flux_kg_m2_s;
        let mut high = gas_flux;
        let mut low = gas_flux;
        // Bracket at the same liquid load and phase properties. Starting at
        // the operating flux keeps the bracket tight for both sides of flood.
        let is_flooded = |flux| {
            let (dry, turning_drop, exponent) = self.branch(flux);
            dry >= self.equivalent_dry_drop(turning_drop, exponent)
        };
        for _ in 0..100 {
            if is_flooded(low) {
                low *= 0.5;
            } else if !is_flooded(high) {
                high *= 2.0;
            } else {
                return Ok(gas_flux / bisect_increasing(low, high, is_flooded));
            }
        }
        Err("Stichlmair could not bracket the gas load at flooding".into())
    }
}

fn bisect_increasing(mut low: f64, mut high: f64, predicate: impl Fn(f64) -> bool) -> f64 {
    for _ in 0..60 {
        let mid = low.midpoint(high);
        if predicate(mid) {
            high = mid;
        } else {
            low = mid;
        }
    }
    low.midpoint(high)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appendix_a_irrigated_drop_and_flood_point() {
        let packing = PackingConstants {
            area: 260.0,
            voidage: 0.68,
            friction: [32.0, 7.0, 1.0],
        };
        let liquid = FilmProperties {
            mass_flux_kg_m2_s: 6.0,
            density_kg_m3: 1200.0,
            viscosity_pa_s: 0.0024,
        };
        let mut gas = FilmProperties {
            mass_flux_kg_m2_s: 2.0,
            density_kg_m3: 5.0,
            viscosity_pa_s: 5e-5,
        };
        let bed = StichlmairBed::with_constants(packing, gas, &liquid).unwrap();
        // The published results round intermediate numbers and the flood
        // velocity to 0.64 m/s.
        assert!((bed.pressure_drop_pa_m().unwrap() - 539.81).abs() < 1.0);
        let fraction = bed.flooding_fraction().unwrap();
        assert!((fraction - 0.625).abs() < 0.005);
        gas.mass_flux_kg_m2_s *= 0.99 / fraction;
        let near_flood = StichlmairBed::with_constants(packing, gas, &liquid).unwrap();
        assert!(near_flood.pressure_drop_pa_m().unwrap() > 1500.0);
        gas.mass_flux_kg_m2_s *= 1.01 / 0.99;
        let over = StichlmairBed::with_constants(packing, gas, &liquid).unwrap();
        assert!((over.flooding_fraction().unwrap() - 1.01).abs() < 1e-10);
        assert!(over.pressure_drop_pa_m().is_err());
    }
}
