//! Experimental single-pass sieve-tray reference.
//!
//! The transport calculation follows Almoslh et al. (2020), equations
//! 17–25, with input froth density, liquid residence time and operating
//! velocity bounds. This module evaluates one tray at a specified state.

use super::packing_data::GRAVITY_M_S2;
use crate::unit::{Sign, SpecIssue, SpecProblem, check_value};

/// Geometry and dry-deck loss coefficient for a single-pass sieve tray.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SieveTrayGeometry {
    /// Total active bubbling area, m².
    pub bubbling_area_m2: f64,
    /// Open hole area divided by active bubbling area.
    pub hole_area_fraction: f64,
    /// Hole pitch, m.
    pub hole_pitch_m: f64,
    /// Outlet weir length, m.
    pub weir_length_m: f64,
    /// Outlet weir height, m.
    pub weir_height_m: f64,
    /// Orifice discharge coefficient for gas flow on the hole-area basis.
    pub discharge_coefficient: f64,
}

/// Uniform single-pass tray specification for the rate-based column.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SieveTraySpec {
    pub geometry: SieveTrayGeometry,
    /// Vertical pitch of the trays, m.
    pub spacing_m: f64,
    pub relative_froth_density: f64,
    pub liquid_residence_s: f64,
    pub minimum_vapor_velocity_m_s: f64,
    pub flood_vapor_velocity_m_s: f64,
}

impl SieveTraySpec {
    pub(super) fn issues(self, shell_diameter_m: Option<f64>, out: &mut Vec<SpecIssue>) {
        let geometry = self.geometry;
        for (field, value) in [
            ("tray bubbling area", geometry.bubbling_area_m2),
            ("tray open area fraction", geometry.hole_area_fraction),
            ("tray hole pitch", geometry.hole_pitch_m),
            ("tray weir length", geometry.weir_length_m),
            ("tray weir height", geometry.weir_height_m),
            ("tray discharge coefficient", geometry.discharge_coefficient),
            ("tray spacing", self.spacing_m),
            ("tray relative froth density", self.relative_froth_density),
            ("tray liquid residence time", self.liquid_residence_s),
            (
                "tray minimum vapor velocity",
                self.minimum_vapor_velocity_m_s,
            ),
            ("tray flood vapor velocity", self.flood_vapor_velocity_m_s),
        ] {
            check_value(out, field, value, Sign::Positive);
        }
        for (field, outside) in [
            (
                "tray open area fraction",
                geometry.hole_area_fraction >= 1.0,
            ),
            (
                "tray discharge coefficient",
                geometry.discharge_coefficient > 1.0,
            ),
            (
                "tray relative froth density",
                self.relative_froth_density >= 1.0,
            ),
            (
                "tray minimum vapor velocity",
                self.minimum_vapor_velocity_m_s >= self.flood_vapor_velocity_m_s,
            ),
            ("tray weir height", geometry.weir_height_m >= self.spacing_m),
            (
                "tray bubbling area",
                shell_diameter_m.is_some_and(|d| {
                    d > 0.0 && geometry.bubbling_area_m2 > std::f64::consts::PI * d.powi(2) / 4.0
                }),
            ),
        ] {
            if outside {
                out.push(SpecIssue {
                    field,
                    problem: SpecProblem::OutOfRange,
                });
            }
        }
    }
}

/// Local operating data on actual volume and active-area bases.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SieveTrayOperatingPoint {
    /// Actual liquid volume flow, m³/s.
    pub liquid_flow_m3_s: f64,
    /// Actual vapor volume flow, m³/s.
    pub vapor_flow_m3_s: f64,
    /// Liquid mass density, kg/m³.
    pub liquid_density_kg_m3: f64,
    /// Vapor mass density, kg/m³.
    pub vapor_density_kg_m3: f64,
    /// Liquid surface tension, N/m.
    pub surface_tension_n_m: f64,
    /// Relative froth density on the liquid basis, between zero and one.
    pub relative_froth_density: f64,
    /// Liquid residence time for the single pass, s.
    pub liquid_residence_s: f64,
    /// Supplied minimum active-area vapor velocity above unacceptable weeping.
    pub minimum_vapor_velocity_m_s: f64,
    /// Supplied active-area vapor velocity at the limiting flood condition.
    pub flood_vapor_velocity_m_s: f64,
}

/// Whole-tray hydraulic output and factors for binary film conductances.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SieveTrayRating {
    /// Clear-liquid-equivalent height, m.
    pub clear_liquid_height_m: f64,
    /// Interfacial area over the tray, m².
    pub interfacial_area_m2: f64,
    /// Local vapor velocity divided by the supplied flood velocity.
    pub flood_fraction: f64,
    /// Dry orifice pressure loss, Pa.
    pub dry_pressure_drop_pa: f64,
    /// Dry loss plus clear-liquid head, Pa.
    pub pressure_drop_pa: f64,
    liquid_film_factor: f64,
    vapor_film_factor: f64,
}

impl SieveTrayGeometry {
    fn valid_dry_geometry(self) -> bool {
        positive(self.bubbling_area_m2)
            && positive(self.hole_area_fraction)
            && self.hole_area_fraction < 1.0
            && positive(self.discharge_coefficient)
            && self.discharge_coefficient <= 1.0
    }

    /// Gas-only deck loss in Pa at an actual vapor flow in m³/s.
    ///
    /// Uses vapor mass density in kg/m³ and the total open hole area.
    /// Liquid geometry, froth properties and wet operating limits do not enter.
    pub fn dry_pressure_drop_pa(
        self,
        vapor_flow_m3_s: f64,
        vapor_density_kg_m3: f64,
    ) -> Result<f64, String> {
        if !self.valid_dry_geometry() {
            return Err("invalid sieve-tray dry-deck geometry or discharge coefficient".into());
        }
        if !positive(vapor_flow_m3_s) || !positive(vapor_density_kg_m3) {
            return Err("dry-deck loss requires positive finite vapor flow and density".into());
        }
        let hole_velocity = (vapor_flow_m3_s / self.bubbling_area_m2) / self.hole_area_fraction;
        let pressure_drop_pa =
            0.5 * vapor_density_kg_m3 * (hole_velocity / self.discharge_coefficient).powi(2);
        if !positive(pressure_drop_pa) {
            return Err("sieve-tray dry-deck loss is outside the numerical range".into());
        }
        Ok(pressure_drop_pa)
    }

    /// Estimate hydraulic and transfer quantities at the supplied local loads.
    pub fn rate(self, point: SieveTrayOperatingPoint) -> Result<SieveTrayRating, String> {
        let area = self.bubbling_area_m2;
        if !self.valid_dry_geometry()
            || ![self.hole_pitch_m, self.weir_length_m, self.weir_height_m]
                .into_iter()
                .all(positive)
        {
            return Err("invalid single-pass sieve-tray geometry or discharge coefficient".into());
        }
        if ![
            point.liquid_flow_m3_s,
            point.vapor_flow_m3_s,
            point.liquid_density_kg_m3,
            point.vapor_density_kg_m3,
            point.surface_tension_n_m,
            point.liquid_residence_s,
            point.relative_froth_density,
            point.minimum_vapor_velocity_m_s,
            point.flood_vapor_velocity_m_s,
        ]
        .into_iter()
        .all(positive)
            || point.relative_froth_density >= 1.0
            || point.liquid_density_kg_m3 <= point.vapor_density_kg_m3
            || point.minimum_vapor_velocity_m_s >= point.flood_vapor_velocity_m_s
        {
            return Err(
                "invalid sieve-tray phase properties, froth data or vapor velocity bounds".into(),
            );
        }

        let velocity = point.vapor_flow_m3_s / area;
        if velocity < point.minimum_vapor_velocity_m_s {
            return Err("sieve-tray vapor velocity is below the supplied weeping limit".into());
        }
        if velocity >= point.flood_vapor_velocity_m_s {
            return Err("sieve-tray vapor velocity is at or above the supplied flood limit".into());
        }

        let flood_fraction = velocity / point.flood_vapor_velocity_m_s;
        let flow_parameter = point.liquid_flow_m3_s / point.vapor_flow_m3_s
            * (point.liquid_density_kg_m3 / point.vapor_density_kg_m3).sqrt();
        let clear_liquid_height_m = 0.6
            * self.weir_height_m.sqrt()
            * (flow_parameter * self.hole_pitch_m * area / self.weir_length_m).powf(0.25);
        let weber =
            velocity.powi(2) * point.vapor_density_kg_m3 * clear_liquid_height_m * flow_parameter
                / point.surface_tension_n_m;
        let (area_constant, exponent) =
            if flow_parameter <= 3.0 * self.weir_length_m * clear_liquid_height_m / area {
                (40.0, 0.37)
            } else {
                (43.0, 0.53)
            };
        let interfacial_area_m2 =
            area_constant * area * weber.powf(exponent) / self.hole_area_fraction.powf(0.3);

        let dry_pressure_drop_pa =
            self.dry_pressure_drop_pa(point.vapor_flow_m3_s, point.vapor_density_kg_m3)?;
        let pressure_drop_pa = dry_pressure_drop_pa
            + point.liquid_density_kg_m3 * GRAVITY_M_S2 * clear_liquid_height_m;
        let f_factor = velocity * point.vapor_density_kg_m3.sqrt();
        let liquid_film_factor = 4.127e8_f64.sqrt()
            * (0.21313 * f_factor + 0.15)
            * point.liquid_flow_m3_s
            * point.liquid_residence_s;
        let froth = point.relative_froth_density;
        let vapor_film_factor =
            (10300.0 - 8670.0 * flood_fraction) * flood_fraction * (1.0 - froth) / froth
                * clear_liquid_height_m.sqrt()
                * area;

        if ![
            clear_liquid_height_m,
            interfacial_area_m2,
            flood_fraction,
            pressure_drop_pa,
            liquid_film_factor,
            vapor_film_factor,
        ]
        .into_iter()
        .all(positive)
        {
            return Err("sieve-tray calculation produced an invalid rating".into());
        }
        Ok(SieveTrayRating {
            clear_liquid_height_m,
            interfacial_area_m2,
            flood_fraction,
            dry_pressure_drop_pa,
            pressure_drop_pa,
            liquid_film_factor,
            vapor_film_factor,
        })
    }
}

impl SieveTrayRating {
    /// Whole-tray liquid and vapor film conductances (k × area), in m³/s.
    pub fn film_conductances(
        &self,
        liquid_diffusivity_m2_s: f64,
        vapor_diffusivity_m2_s: f64,
    ) -> Result<[f64; 2], String> {
        let liquid = self.liquid_conductance(liquid_diffusivity_m2_s);
        let vapor = self.vapor_conductance(vapor_diffusivity_m2_s);
        if !positive(liquid) || !positive(vapor) {
            return Err(
                "sieve-tray film conductances require positive finite diffusivities".into(),
            );
        }
        Ok([liquid, vapor])
    }

    pub(super) fn liquid_conductance(&self, diffusivity_m2_s: f64) -> f64 {
        self.liquid_film_factor * diffusivity_m2_s.sqrt()
    }

    pub(super) fn vapor_conductance(&self, diffusivity_m2_s: f64) -> f64 {
        self.vapor_film_factor * diffusivity_m2_s.sqrt()
    }
}

fn positive(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example() -> (SieveTrayGeometry, SieveTrayOperatingPoint) {
        (
            SieveTrayGeometry {
                bubbling_area_m2: 0.2,
                hole_area_fraction: 0.1,
                hole_pitch_m: 0.012,
                weir_length_m: 0.35,
                weir_height_m: 0.04,
                discharge_coefficient: 0.65,
            },
            SieveTrayOperatingPoint {
                liquid_flow_m3_s: 0.00005,
                vapor_flow_m3_s: 0.16,
                liquid_density_kg_m3: 998.0,
                vapor_density_kg_m3: 1.5,
                surface_tension_n_m: 0.072,
                relative_froth_density: 0.25,
                liquid_residence_s: 2.0,
                minimum_vapor_velocity_m_s: 0.25,
                flood_vapor_velocity_m_s: 1.6,
            },
        )
    }

    #[test]
    fn matches_spray_and_mixed_froth_calculations() {
        let (geometry, mut point) = example();
        // Independent arithmetic on the published equations in SI.
        for (flow, expected) in [
            (
                0.00005,
                [
                    0.010346881162338,
                    1.288705242873884,
                    214.874773121964,
                    0.000032599699281,
                    0.814050656921146,
                ],
            ),
            (
                0.001,
                [
                    0.021880989614582,
                    3.395261973408063,
                    327.759515845852,
                    0.000651993985617,
                    1.183805028903991,
                ],
            ),
        ] {
            point.liquid_flow_m3_s = flow;
            let rating = geometry.rate(point).unwrap();
            let [liquid, vapor] = rating.film_conductances(2e-9, 2e-5).unwrap();
            let actual = [
                rating.clear_liquid_height_m,
                rating.interfacial_area_m2,
                rating.pressure_drop_pa,
                liquid,
                vapor,
            ];
            for (value, target) in actual.into_iter().zip(expected) {
                assert!((value - target).abs() < 1e-10, "{value} vs {target}");
            }
            assert!((rating.dry_pressure_drop_pa - 113.609467455621).abs() < 1e-10);
            assert!((rating.flood_fraction - 0.5).abs() < 1e-12);
        }
    }

    #[test]
    fn dry_deck_rating_uses_hole_velocity_without_liquid() {
        let (mut geometry, mut point) = example();
        geometry.bubbling_area_m2 = 0.3;
        geometry.discharge_coefficient = 0.8;
        point.vapor_flow_m3_s = 0.12;
        point.vapor_density_kg_m3 = 2.0;
        point.liquid_flow_m3_s = 0.0;
        // 0.12 m³/s through 0.03 m² of holes gives 4 m/s at the holes.
        // With Cd = 0.8 and rho = 2 kg/m³ the velocity head is 25 Pa.
        let dry_deck = SieveTrayGeometry {
            bubbling_area_m2: geometry.bubbling_area_m2,
            hole_area_fraction: geometry.hole_area_fraction,
            discharge_coefficient: geometry.discharge_coefficient,
            ..Default::default()
        };
        let dry = dry_deck
            .dry_pressure_drop_pa(point.vapor_flow_m3_s, point.vapor_density_kg_m3)
            .unwrap();
        assert!((dry - 25.0).abs() < 1e-12);
        assert!(geometry.rate(point).is_err());
        point.liquid_flow_m3_s = 0.00005;
        let wet = geometry.rate(point).unwrap();
        assert_eq!(wet.dry_pressure_drop_pa, dry);
        assert!(
            (wet.pressure_drop_pa
                - dry
                - point.liquid_density_kg_m3 * GRAVITY_M_S2 * wet.clear_liquid_height_m)
                .abs()
                < 1e-12
        );
        assert!(dry_deck.dry_pressure_drop_pa(0.12, f64::NAN).is_err());
        assert!(dry_deck.dry_pressure_drop_pa(-0.12, 2.0).is_err());
        let invalid = SieveTrayGeometry {
            hole_area_fraction: 1.0,
            ..dry_deck
        };
        assert!(invalid.dry_pressure_drop_pa(0.12, 2.0).is_err());
    }

    #[test]
    fn refuses_out_of_domain_inputs_and_loads() {
        let (mut geometry, mut point) = example();
        assert!(
            geometry
                .rate(point)
                .unwrap()
                .film_conductances(0.0, 2e-5)
                .is_err()
        );
        point.vapor_flow_m3_s = 0.01;
        assert!(geometry.rate(point).unwrap_err().contains("weeping"));
        point.vapor_flow_m3_s = geometry.bubbling_area_m2 * point.flood_vapor_velocity_m_s;
        assert!(geometry.rate(point).unwrap_err().contains("flood limit"));
        point.vapor_flow_m3_s = 0.16;
        point.relative_froth_density = 1.0;
        assert!(geometry.rate(point).unwrap_err().contains("froth"));
        geometry.hole_area_fraction = 1.0;
        assert!(geometry.rate(point).unwrap_err().contains("geometry"));
    }
}
