use std::collections::BTreeMap;

use super::{CalcContext, UnitOutput, separation::separate};
use crate::{MaterialStream, Sign, SpecIssue, SpecProblem, check_optional};
use property_packages::EquilibriumState;
use thermo_types::{Phase, ValidityStatus};

/// Screening rating for a tangential, reverse-flow gas cyclone without inlet vanes.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CycloneSpec {
    pub body_diameter_m: Option<f64>,
    pub gas_outlet_diameter_m: Option<f64>,
    pub inlet_height_m: Option<f64>,
    pub inlet_width_m: Option<f64>,
    pub vortex_finder_immersion_m: Option<f64>,
    pub total_height_m: Option<f64>,
    pub cylinder_height_m: Option<f64>,
    pub dust_outlet_diameter_m: Option<f64>,
    /// User-supplied dynamic viscosity at the inlet condition.
    pub gas_viscosity_pa_s: Option<f64>,
}

impl CycloneSpec {
    pub(super) fn issues(&self) -> Vec<SpecIssue> {
        let mut issues = Vec::new();
        for (field, value) in [
            ("body diameter", self.body_diameter_m),
            ("gas outlet diameter", self.gas_outlet_diameter_m),
            ("inlet height", self.inlet_height_m),
            ("inlet width", self.inlet_width_m),
            ("vortex finder immersion", self.vortex_finder_immersion_m),
            ("total height", self.total_height_m),
            ("cylinder height", self.cylinder_height_m),
            ("dust outlet diameter", self.dust_outlet_diameter_m),
            ("inlet gas viscosity", self.gas_viscosity_pa_s),
        ] {
            check_optional(&mut issues, field, value, Sign::Positive);
        }
        issues
    }

    fn geometry(&self) -> Result<CycloneGeometry, String> {
        let [
            Some(body),
            Some(outlet),
            Some(inlet_height),
            Some(inlet_width),
            Some(immersion),
            Some(height),
            Some(cylinder),
            Some(spigot),
        ] = [
            self.body_diameter_m,
            self.gas_outlet_diameter_m,
            self.inlet_height_m,
            self.inlet_width_m,
            self.vortex_finder_immersion_m,
            self.total_height_m,
            self.cylinder_height_m,
            self.dust_outlet_diameter_m,
        ]
        else {
            return Err("Missing cyclone geometry".into());
        };
        if !(outlet < body
            && spigot < body
            && inlet_width < body
            && inlet_height <= immersion
            && immersion < cylinder
            && cylinder < height)
        {
            return Err("Cyclone requires gas outlet diameter, dust outlet diameter and inlet width below body diameter, and inlet height ≤ immersion < cylinder height < total height".into());
        }
        let area = inlet_height * inlet_width;
        let outlet_ratio = outlet / body;
        let length = (2.3 * outlet * (body.powi(2) / area).cbrt()).min(height - immersion);
        let penetration = immersion + length - cylinder;
        if penetration <= 0.0 {
            return Err("Cyclone vortex must terminate in the cone for this grade method".into());
        }
        let cone_ratio = 1.0 - (1.0 - spigot / body) * penetration / (height - cylinder);
        let factor = std::f64::consts::PI * body.powi(2) / area
            * (2.0 * (1.0 - outlet_ratio.powi(2)) * (immersion - inlet_height / 2.0) / body
                + penetration / (3.0 * body) * (1.0 + cone_ratio + cone_ratio.powi(2))
                + (cylinder - outlet_ratio.powi(2) * length - immersion) / body);
        if !factor.is_finite() || factor <= 0.0 {
            return Err("Cyclone geometry gives an invalid Leith–Licht factor".into());
        }
        Ok(CycloneGeometry {
            body,
            area,
            outlet,
            factor,
        })
    }

    pub(super) fn calculate(
        &self,
        inlet: &MaterialStream,
        ctx: &CalcContext,
    ) -> Result<UnitOutput, String> {
        let gas = DryGas::from_inlet(inlet)?;
        let state = gas.state;
        let geometry = self.geometry()?;
        let viscosity = self
            .gas_viscosity_pa_s
            .ok_or("Missing inlet gas viscosity")?;
        let density = state.phases[0].state.mass_density;
        let velocity = gas.volume_m3_s / geometry.area;
        let loading = dry_mass(inlet) / gas.volume_m3_s;
        let exponent = geometry.exponent(state.temperature_k);
        if !(5.0..=25.0).contains(&velocity)
            || !(273.15..=450.0).contains(&state.temperature_k)
            || !(0.0..=0.001).contains(&loading)
            || !(0.0..1.0).contains(&exponent)
        {
            return Err("Cyclone screening requires inlet velocity 5–25 m/s, gas temperature 273.15–450 K, dry dust loading ≤ 1 g/m³ and a vortex exponent in [0, 1)".into());
        }
        let pressure_drop = pressure_drop(geometry.area, geometry.outlet, density, velocity);
        let mut grades = BTreeMap::new();
        for population in inlet
            .particles
            .iter()
            .filter(|p| p.dry_mass_flow_kg_s() > 0.0)
        {
            let spec = &population.specification;
            if spec.mesh_edges_m.is_empty() {
                return Err(format!("Cyclone requires a size mesh for '{}'", spec.name));
            }
            let mut by_constituent = BTreeMap::new();
            for solid in spec
                .dry_constituents
                .iter()
                .filter(|s| s.class_mass_kg_s.iter().any(|&m| m > 0.0))
            {
                let id = &solid.component;
                let solid_density = population.dry_properties[id]
                    .density_kg_m3
                    .filter(|&rho| rho.is_finite() && rho > density)
                    .ok_or_else(|| {
                        format!("Cyclone requires particle density above gas density for '{id}'")
                    })?;
                let curve = spec
                    .mesh_edges_m
                    .windows(2)
                    .map(|edges| {
                        let diameter = edges[0] + (edges[1] - edges[0]) / 2.0;
                        geometry.grade(diameter, solid_density, velocity, viscosity, exponent)
                    })
                    .collect();
                by_constituent.insert(id.clone(), curve);
            }
            grades.insert(spec.name.clone(), by_constituent);
        }
        collect(
            inlet,
            ctx,
            gas,
            pressure_drop,
            Some(velocity),
            grades,
            "Cyclone screening estimate: Leith–Licht grade and Shepherd–Lapple pressure drop. Experimental grade and pressure agreement is limited.",
        )
    }
}

struct CycloneGeometry {
    body: f64,
    area: f64,
    outlet: f64,
    factor: f64,
}

impl CycloneGeometry {
    fn exponent(&self, temperature: f64) -> f64 {
        1.0 - (1.0 - 0.67 * self.body.powf(0.14)) * (temperature / 283.0).powf(0.3)
    }

    fn grade(
        &self,
        diameter: f64,
        density: f64,
        velocity: f64,
        viscosity: f64,
        exponent: f64,
    ) -> f64 {
        let inertia = density * diameter.powi(2) * velocity * (exponent + 1.0)
            / (18.0 * viscosity * self.body);
        -(-2.0 * (self.factor * inertia).powf(1.0 / (2.0 * exponent + 2.0))).exp_m1()
    }
}

fn pressure_drop(area: f64, outlet: f64, density: f64, velocity: f64) -> f64 {
    (16.0 * area / outlet.powi(2)) * density * velocity.powi(2) / 2.0
}

/// Measured or scenario-specified dry grade and gas pressure loss at an operating point.
/// Used by the baghouse and ESP; no flow, loading, cleaning or electrical scaling.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SpecifiedDryCollectorSpec {
    pub pressure_drop_pa: Option<f64>,
    pub mesh_edges_m: Vec<f64>,
    pub capture_by_bin: Vec<f64>,
}

impl SpecifiedDryCollectorSpec {
    pub(super) fn issues(&self) -> Vec<SpecIssue> {
        let mut issues = Vec::new();
        check_optional(
            &mut issues,
            "gas pressure drop",
            self.pressure_drop_pa,
            Sign::NonNegative,
        );
        if self.mesh_edges_m.len() < 2
            || self.mesh_edges_m.iter().any(|&v| !v.is_finite() || v < 0.0)
            || self.mesh_edges_m.windows(2).any(|p| p[0] >= p[1])
        {
            issues.push(SpecIssue {
                field: "grade mesh",
                problem: if self.mesh_edges_m.is_empty() {
                    SpecProblem::Missing
                } else {
                    SpecProblem::OutOfRange
                },
            });
        }
        if self.capture_by_bin.is_empty()
            || self.mesh_edges_m.len() != self.capture_by_bin.len() + 1
            || self.capture_by_bin.iter().any(|v| !(0.0..=1.0).contains(v))
        {
            issues.push(SpecIssue {
                field: "capture by bin",
                problem: if self.capture_by_bin.is_empty() {
                    SpecProblem::Missing
                } else {
                    SpecProblem::OutOfRange
                },
            });
        }
        issues
    }

    pub(super) fn calculate(
        &self,
        inlet: &MaterialStream,
        ctx: &CalcContext,
        method: &'static str,
    ) -> Result<UnitOutput, String> {
        let gas = DryGas::from_inlet(inlet)?;
        let pressure_drop = self.pressure_drop_pa.ok_or("Missing gas pressure drop")?;
        let grades = self.capture_curves(inlet, method)?;
        collect(inlet, ctx, gas, pressure_drop, None, grades, method)
    }

    pub(super) fn capture_curves(
        &self,
        inlet: &MaterialStream,
        method: &str,
    ) -> Result<CaptureCurves, String> {
        let mut grades = BTreeMap::new();
        for p in inlet
            .particles
            .iter()
            .filter(|p| p.dry_mass_flow_kg_s() > 0.0)
        {
            let spec = &p.specification;
            if spec.mesh_edges_m != self.mesh_edges_m {
                return Err(format!(
                    "{method} requires the specified size mesh for '{}'",
                    spec.name
                ));
            }
            grades.insert(
                spec.name.clone(),
                spec.dry_constituents
                    .iter()
                    .filter(|s| s.class_mass_kg_s.iter().any(|&m| m > 0.0))
                    .map(|s| (s.component.clone(), self.capture_by_bin.clone()))
                    .collect(),
            );
        }
        Ok(grades)
    }
}

type CaptureCurves = BTreeMap<String, BTreeMap<String, Vec<f64>>>;

/// Pressure and dry dust metrics for gas collection. Concentrations use actual gas
/// volume at their respective ports, with no reference-temperature conversion.
#[derive(Debug, Clone)]
pub struct DryCollectionResult {
    pub pressure_drop_pa: f64,
    pub inlet_velocity_m_s: Option<f64>,
    pub inlet_dust_kg_m3: f64,
    pub outlet_fines_kg_s: f64,
    pub outlet_fines_kg_m3: f64,
    /// Capture fractions by population name, constituent ID and increasing bin.
    pub capture_by_bin: CaptureCurves,
}

pub(super) fn dry_mass(stream: &MaterialStream) -> f64 {
    stream
        .particles
        .iter()
        .map(crate::ParticlePopulation::dry_mass_flow_kg_s)
        .sum()
}

pub(super) fn gas_volume(state: &EquilibriumState, molar_flow: f64) -> Result<f64, String> {
    let [phase] = state.phases.as_slice() else {
        return Err("Collector requires a single vapor phase".into());
    };
    if phase.phase != Phase::Vapor
        || phase.phase_fraction != 1.0
        || phase.state.validity == ValidityStatus::Extrapolated
        || !phase.state.mass_density.is_finite()
        || phase.state.mass_density <= 0.0
    {
        return Err(
            "Collector requires a single vapor phase with properties within the package domain"
                .into(),
        );
    }
    let volume = molar_flow * phase.state.molar_volume;
    if !volume.is_finite() || volume <= 0.0 {
        return Err("Collector requires positive actual gas flow".into());
    }
    Ok(volume)
}

struct DryGas<'a> {
    state: &'a EquilibriumState,
    volume_m3_s: f64,
}

impl<'a> DryGas<'a> {
    fn from_inlet(inlet: &'a MaterialStream) -> Result<Self, String> {
        if inlet
            .particles
            .iter()
            .any(|p| p.retained_mass_flow_kg_s() > 0.0)
        {
            return Err("Dry collector cannot accept retained liquid".into());
        }
        let state = inlet
            .state
            .as_ref()
            .ok_or("Dry collector requires an inlet gas state")?;
        Ok(Self {
            state,
            volume_m3_s: gas_volume(state, inlet.molar_flow_mol_s)?,
        })
    }
}

fn collect(
    inlet: &MaterialStream,
    ctx: &CalcContext,
    gas: DryGas<'_>,
    pressure_drop: f64,
    velocity: Option<f64>,
    grades: CaptureCurves,
    note: &str,
) -> Result<UnitOutput, String> {
    let state = gas.state;
    let pressure = state.pressure_pa - pressure_drop;
    if !pressure.is_finite() || pressure <= 0.0 {
        return Err(
            "Collector pressure drop must leave positive absolute gas outlet pressure".into(),
        );
    }
    if grades
        .values()
        .flat_map(BTreeMap::values)
        .flatten()
        .any(|g| !(0.0..=1.0).contains(g))
    {
        return Err("Dry collector computed an invalid grade efficiency".into());
    }
    let outlet_state = if pressure_drop == 0.0 {
        state.clone()
    } else {
        ctx.ph(&state.mole_fractions, pressure, state.enthalpy())?
    };
    let outlet_volume = gas_volume(&outlet_state, inlet.molar_flow_mol_s)?;
    let mut result = separate(inlet, |p, c, bin| grades[p][c][bin], false);
    result.outlets[0].state = Some(outlet_state);
    let fines = dry_mass(&result.outlets[0]);
    let inlet_dust_kg_m3 = dry_mass(inlet) / gas.volume_m3_s;
    let outlet_fines_kg_m3 = fines / outlet_volume;
    if !inlet_dust_kg_m3.is_finite() || !outlet_fines_kg_m3.is_finite() {
        return Err("Dry collector dust concentration is nonfinite".into());
    }
    result
        .solids_separation
        .as_mut()
        .expect("separation result")
        .dry_collection = Some(DryCollectionResult {
        pressure_drop_pa: pressure_drop,
        inlet_velocity_m_s: velocity,
        inlet_dust_kg_m3,
        outlet_fines_kg_s: fines,
        outlet_fines_kg_m3,
        capture_by_bin: grades,
    });
    result.warnings.push(note.into());
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn number(value: &Value) -> f64 {
        value.as_f64().unwrap()
    }

    fn close(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() <= 1e-12_f64.max(expected.abs() * 1e-10),
            "{actual:.12e} != {expected:.12e}"
        );
    }

    #[test]
    fn cyclone_matches_independent_calculations_and_preserves_experimental_misses() {
        let geometry_source: Value = serde_json::from_str(include_str!(
            "../../../../../validation/solids/references/dirgo-leith-1985.json"
        ))
        .unwrap();
        let manifest: Value = serde_json::from_str(include_str!(
            "../../../../../validation/solids/references/manifest.json"
        ))
        .unwrap();
        let reference: Value = serde_json::from_str(include_str!(
            "../../../../../validation/solids/references/expected.json"
        ))
        .unwrap();
        let inputs = &manifest["cyclone"];
        let dimensions = &geometry_source["apparatus"]["geometry_m"];
        let particle_density = number(&geometry_source["apparatus"]["particle_density_kg_m3"]);
        let length = |id: &str| Some(number(&dimensions[id]));
        let temperature = number(&inputs["nominal_air_temperature_k"]);
        let density = number(&inputs["nominal_air_density_kg_m3"]);
        let viscosity = number(&inputs["nominal_air_dynamic_viscosity_pa_s"]);
        let geometry = CycloneSpec {
            body_diameter_m: length("D"),
            gas_outlet_diameter_m: length("De"),
            inlet_height_m: length("a"),
            inlet_width_m: length("b"),
            vortex_finder_immersion_m: length("S"),
            total_height_m: length("H"),
            cylinder_height_m: length("h"),
            dust_outlet_diameter_m: length("B"),
            gas_viscosity_pa_s: Some(viscosity),
        }
        .geometry()
        .unwrap();
        let calculated = &reference["cyclone"];
        let exponent = geometry.exponent(temperature);
        close(
            geometry.factor,
            number(&calculated["leith_licht_geometry_factor"]),
        );
        close(exponent, number(&calculated["vortex_exponent"]));
        let grade_velocity = number(&geometry_source["grade_efficiency"]["inlet_velocity_m_s"]);
        let mut max_grade_error: f64 = 0.0;
        for row in calculated["grade_comparison"].as_array().unwrap() {
            let grade = geometry.grade(
                number(&row["diameter_m"]),
                particle_density,
                grade_velocity,
                viscosity,
                exponent,
            );
            close(grade, number(&row["leith_licht_fraction"]));
            max_grade_error = max_grade_error.max(number(&row["leith_licht_minus_observed"]).abs());
        }
        assert!(
            max_grade_error
                > number(&manifest["tolerances"]["experimental_grade_screen_absolute_fraction"])
        );

        for row in calculated["pressure_comparison"].as_array().unwrap() {
            let loss = pressure_drop(
                geometry.area,
                geometry.outlet,
                density,
                number(&row["velocity_m_s"]),
            );
            close(loss, number(&row["shepherd_lapple_pa"]));
        }
        for case in inputs["synthetic_case_inputs"].as_array().unwrap() {
            let id = case["id"].as_str().unwrap();
            let row = &calculated["synthetic_gas_rate_and_psd_sweep"][id];
            let velocity = number(&case["velocity_m_s"]);
            let volume = velocity * geometry.area;
            let mut fines = 0.0;
            for (bin, diameter) in inputs["synthetic_representative_diameters_m"]
                .as_array()
                .unwrap()
                .iter()
                .enumerate()
            {
                let grade = geometry.grade(
                    number(diameter),
                    particle_density,
                    velocity,
                    viscosity,
                    exponent,
                );
                let feed = number(&inputs["synthetic_loading_kg_m3"])
                    * volume
                    * number(&case["mass_fractions"][bin]);
                let escaping = feed * (1.0 - grade);
                close(grade, number(&row["grade_fraction"][bin]));
                close(escaping, number(&row["outlet_fines_kg_s"][bin]));
                fines += escaping;
            }
            close(fines, number(&row["outlet_fines_total_kg_s"]));
        }

        let fly_ash: Value = serde_json::from_str(include_str!(
            "../../../../../validation/solids/references/dry-cyclone-expected.json"
        ))
        .unwrap();
        let dry_source: Value = serde_json::from_str(include_str!(
            "../../../../../validation/solids/references/dry-cyclone-observations.json"
        ))
        .unwrap();
        let roof = &dry_source["stairmand_fly_ash"]["geometry_m"];
        let outlet = number(&roof["vortex_finder_diameter"]);
        let area = number(&roof["inlet_height"]) * number(&roof["inlet_width"]);
        let density = number(&manifest["dry_cyclone"]["stairmand_nominal_air_density_kg_m3"]);
        let pressure_screen =
            number(&manifest["tolerances"]["experimental_pressure_screen_relative"]);
        for row in fly_ash["stairmand_fly_ash"]["comparisons"]
            .as_array()
            .unwrap()
        {
            let velocity = number(&row["inlet_velocity_m_s"]);
            let measured_loss = number(&row["measured_pressure_drop_pa"]);
            let loss = pressure_drop(area, outlet, density, velocity);
            close(
                loss,
                number(&row["untuned_shepherd_lapple_pressure_drop_pa"]),
            );
            assert_eq!(
                ((loss - measured_loss) / measured_loss).abs() <= pressure_screen,
                row["pressure_screen_pass"].as_bool().unwrap(),
            );
        }
    }
}
