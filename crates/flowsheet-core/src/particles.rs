//! Mass-based particle populations at material boundaries.

use std::collections::{BTreeMap, BTreeSet};

use property_packages::{EquilibriumState, FlowsheetPackage};
pub use thermo_data::SolidPropertyInput;
use thermo_models::IDEAL_GAS_CALORIC_REFERENCE_ID;
pub use thermo_models::{SOLID_ENTHALPY_REFERENCE, SolidProperties};
use thermo_types::{CalculationError, Phase, ValidityStatus};

use crate::{MaterialStream, Sign, SpecIssue, SpecProblem, check_optional};

/// A feed with free carrier flow and one or more specified particle populations.
/// A carrier flow of zero requires no carrier composition and performs no carrier flash.
#[derive(Debug, Clone, PartialEq)]
pub struct ParticleFeedSpec {
    pub carrier_temperature_k: Option<f64>,
    pub pressure_pa: Option<f64>,
    pub carrier_molar_flow_mol_s: f64,
    pub populations: Vec<ParticlePopulationSpec>,
}

impl ParticleFeedSpec {
    pub(crate) fn solve(
        &self,
        package: &dyn FlowsheetPackage,
        composition: Option<&thermo_types::Composition>,
    ) -> Result<MaterialStream, String> {
        let state = if self.carrier_molar_flow_mol_s > 0.0 {
            let z: Vec<_> = composition
                .ok_or("missing particle feed carrier composition")?
                .entries()
                .iter()
                .map(|(_, x)| *x)
                .collect();
            let state = package
                .tp(
                    &z,
                    self.carrier_temperature_k
                        .ok_or("missing carrier temperature")?,
                    self.pressure_pa.ok_or("missing feed pressure")?,
                )
                .map_err(|e| e.to_string())?;
            if !(self.populations.iter().all(is_dry_brine_seed)
                && state.phases.iter().all(|phase| {
                    phase.state.caloric_reference.identifier
                        == property_packages::KclBrinePackage::REFERENCE
                }))
            {
                require_particle_carrier_reference(&state).map_err(|e| e.to_string())?;
            }
            Some(state)
        } else {
            None
        };
        let particles = self
            .populations
            .iter()
            .map(|p| {
                p.solve(package, self.pressure_pa)
                    .map_err(|e| format!("{}: {e}", p.name))
            })
            .collect::<Result<_, _>>()?;
        Ok(MaterialStream {
            molar_flow_mol_s: self.carrier_molar_flow_mol_s,
            state,
            particles,
        })
    }

    pub fn issues(&self) -> Vec<SpecIssue> {
        let mut issues = Vec::new();
        let wet = self
            .populations
            .iter()
            .any(|p| p.retained_liquid_kg_s.values().any(|&m| m > 0.0));
        if self.carrier_molar_flow_mol_s > 0.0 {
            check_optional(
                &mut issues,
                "carrier temperature",
                self.carrier_temperature_k,
                Sign::Positive,
            );
        }
        if self.carrier_molar_flow_mol_s > 0.0 || wet || self.pressure_pa.is_some() {
            check_optional(
                &mut issues,
                "feed pressure",
                self.pressure_pa,
                Sign::Positive,
            );
        }
        if !self.carrier_molar_flow_mol_s.is_finite() || self.carrier_molar_flow_mol_s < 0.0 {
            issues.push(SpecIssue {
                field: "carrier molar flow",
                problem: SpecProblem::OutOfRange,
            });
        }
        let mut names = BTreeSet::new();
        if self.populations.is_empty() {
            issues.push(SpecIssue {
                field: "particle populations",
                problem: SpecProblem::Empty,
            });
        }
        for (population, p) in self.populations.iter().enumerate() {
            let mut push = |field, reason| {
                issues.push(SpecIssue {
                    field: "particle population",
                    problem: SpecProblem::ParticlePopulation(ParticlePopulationIssue {
                        population,
                        field,
                        reason,
                    }),
                });
            };
            if p.name.trim().is_empty() {
                push(ParticleField::Name, "Enter a population name.");
            } else if !names.insert(p.name.trim()) {
                push(ParticleField::Name, "Use a unique population name.");
            }
            p.validate_fields(push);
        }
        issues
    }
}

/// An editable field within a particle population. Indices are zero-based.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParticleField {
    Name,
    Temperature,
    Edge(usize),
    AddBin,
    AddConstituent,
    Constituent(usize),
    DryMass { constituent: usize, bin: usize },
    RetainedMass(usize),
}

/// A preflight issue with an exact inspector target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParticlePopulationIssue {
    pub population: usize,
    pub field: ParticleField,
    pub reason: &'static str,
}

impl ParticlePopulationIssue {
    pub(crate) fn message(self, feed: &ParticleFeedSpec) -> String {
        let p = &feed.populations[self.population];
        let mut location = format!("Population {}", self.population + 1);
        if !p.name.trim().is_empty() {
            location.push_str(&format!(" ({})", p.name.trim()));
        }
        let field = match self.field {
            ParticleField::Name => "name".into(),
            ParticleField::Temperature => "particle temperature".into(),
            ParticleField::Edge(edge) => format!("size edge {}", edge + 1),
            ParticleField::AddBin => "size mesh".into(),
            ParticleField::AddConstituent => "dry constituents".into(),
            ParticleField::Constituent(i) => format!("dry constituent {}", i + 1),
            ParticleField::DryMass { constituent, bin } => {
                let id = &p.dry_constituents[constituent].component;
                let owner = if id.trim().is_empty() {
                    format!("constituent {}", constituent + 1)
                } else {
                    format!("constituent {} ({id})", constituent + 1)
                };
                if p.mesh_edges_m.is_empty() && bin == 0 {
                    format!("{owner}, bulk dry mass flow")
                } else {
                    format!("{owner}, bin {} dry mass flow", bin + 1)
                }
            }
            ParticleField::RetainedMass(i) => {
                let id = p.retained_liquid_kg_s.keys().nth(i).expect("retained row");
                format!("retained liquid row {} ({id})", i + 1)
            }
        };
        format!("{location} · {field}. {}", self.reason)
    }
}

pub(crate) fn is_dry_brine_seed(spec: &ParticlePopulationSpec) -> bool {
    matches!(spec.dry_constituents.as_slice(), [seed]
        if seed.component == "potassium_chloride" && seed.properties.is_none())
        && spec.retained_liquid_kg_s.values().all(|&mass| mass == 0.0)
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParticlePopulationSpec {
    pub name: String,
    pub temperature_k: f64,
    /// Strictly increasing bin edges in m. Empty edges denote one bulk mass class.
    pub mesh_edges_m: Vec<f64>,
    pub dry_constituents: Vec<DryConstituentSpec>,
    /// Specified liquid held by this population, kg/s by package component ID.
    /// Its mass and energy are separate from the free carrier.
    pub retained_liquid_kg_s: BTreeMap<String, f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DryConstituentSpec {
    pub component: String,
    pub class_mass_kg_s: Vec<f64>,
    /// An explicit override or a user-supplied record for a constituent outside the database.
    pub properties: Option<SolidPropertyInput>,
}

impl ParticlePopulationSpec {
    pub fn bulk(name: String) -> Self {
        Self {
            name,
            temperature_k: thermo_data::REFERENCE_TEMPERATURE,
            mesh_edges_m: Vec::new(),
            dry_constituents: Vec::new(),
            retained_liquid_kg_s: BTreeMap::new(),
        }
    }

    pub(crate) fn is_valid(&self) -> bool {
        let mut valid = true;
        self.validate_fields(|_, _| valid = false);
        valid
    }

    fn validate_fields(&self, mut issue: impl FnMut(ParticleField, &'static str)) {
        let edges = &self.mesh_edges_m;
        let bins = edges.len().saturating_sub(1).max(1);
        let mass_is_valid = |m: f64| m.is_finite() && m >= 0.0;
        let mut components = BTreeSet::new();
        if !self.temperature_k.is_finite() || self.temperature_k <= 0.0 {
            issue(
                ParticleField::Temperature,
                "Enter a finite temperature above 0 K.",
            );
        }
        if edges.len() == 1 {
            issue(
                ParticleField::AddBin,
                "A size mesh needs at least two edges.",
            );
        }
        for (i, &edge) in edges.iter().enumerate() {
            if !mass_is_valid(edge) {
                issue(
                    ParticleField::Edge(i),
                    "Enter a finite, nonnegative diameter.",
                );
            } else if i > 0 && edge <= edges[i - 1] {
                issue(
                    ParticleField::Edge(i),
                    "Enter a diameter larger than the preceding edge.",
                );
            }
        }
        if self.dry_constituents.is_empty() {
            issue(
                ParticleField::AddConstituent,
                "Add at least one dry constituent.",
            );
        }
        for (constituent, c) in self.dry_constituents.iter().enumerate() {
            if c.component.trim().is_empty() {
                issue(
                    ParticleField::Constituent(constituent),
                    "Enter a constituent ID.",
                );
            } else if !components.insert(c.component.trim()) {
                issue(
                    ParticleField::Constituent(constituent),
                    "Use a unique dry constituent ID.",
                );
            }
            for bin in 0..bins.max(c.class_mass_kg_s.len()) {
                let target = ParticleField::DryMass { constituent, bin };
                match c.class_mass_kg_s.get(bin).copied() {
                    _ if bin >= bins => issue(target, "Remove the mass outside the size mesh."),
                    None => issue(target, "Enter a dry mass flow for this bin."),
                    Some(m) if !mass_is_valid(m) => {
                        issue(target, "Enter a finite, nonnegative dry mass flow.")
                    }
                    Some(_) => {}
                }
            }
        }
        for (i, (id, &mass)) in self.retained_liquid_kg_s.iter().enumerate() {
            if id.trim().is_empty() {
                issue(
                    ParticleField::RetainedMass(i),
                    "Remove the retained liquid row with an empty component ID.",
                );
            } else if !mass_is_valid(mass) {
                issue(
                    ParticleField::RetainedMass(i),
                    "Enter a finite, nonnegative retained liquid mass flow.",
                );
            }
        }
    }

    pub(crate) fn solve(
        &self,
        package: &dyn FlowsheetPackage,
        pressure_pa: Option<f64>,
    ) -> Result<ParticlePopulation, CalculationError> {
        let mut dry_properties = BTreeMap::new();
        let mut dry_enthalpy_flow_w = 0.0;
        for dry in &self.dry_constituents {
            let mass: f64 = dry.class_mass_kg_s.iter().sum();
            if mass == 0.0 {
                continue;
            }
            let properties = package.solid_properties(
                &dry.component,
                dry.properties.as_ref(),
                self.temperature_k,
            )?;
            dry_enthalpy_flow_w += mass * properties.sensible_enthalpy_j_kg;
            dry_properties.insert(dry.component.clone(), properties);
        }
        let (retained_enthalpy_flow_w, retained_state) = if self
            .retained_liquid_kg_s
            .values()
            .any(|&m| m > 0.0)
        {
            let pressure = pressure_pa.ok_or_else(|| {
                CalculationError::MissingParameter("pressure for retained liquid".into())
            })?;
            let components = package.formation_components()?;
            let mut moles = vec![0.0; components.len()];
            for (id, &mass) in &self.retained_liquid_kg_s {
                let i = components
                    .iter()
                    .position(|c| c.id() == id)
                    .ok_or_else(|| {
                        CalculationError::MissingParameter(format!(
                            "retained liquid component {id} in the fluid package"
                        ))
                    })?;
                moles[i] = mass / components[i].molar_mass().value();
            }
            let n: f64 = moles.iter().sum();
            let fractions: Vec<_> = moles.iter().map(|m| m / n).collect();
            let state = package.tp(&fractions, self.temperature_k, pressure)?;
            if state
                .phases
                .iter()
                .filter(|p| p.phase_fraction > 0.0)
                .any(|p| {
                    p.phase != Phase::Liquid || p.state.validity == ValidityStatus::Extrapolated
                })
            {
                return Err(CalculationError::OutsideValidityDomain(
                        "retained liquid must be liquid at particle temperature and feed pressure, within the package's evaluable domain".into(),
                ));
            }
            require_particle_carrier_reference(&state)?;
            (n * state.enthalpy(), Some(state))
        } else {
            (0.0, None)
        };
        Ok(ParticlePopulation {
            specification: self.clone(),
            dry_properties,
            dry_enthalpy_flow_w,
            retained_enthalpy_flow_w,
            retained_state,
        })
    }
}

pub(crate) fn require_particle_carrier_reference(
    state: &EquilibriumState,
) -> Result<(), CalculationError> {
    if state
        .phases
        .iter()
        .all(|p| p.state.caloric_reference.identifier == IDEAL_GAS_CALORIC_REFERENCE_ID)
    {
        Ok(())
    } else {
        Err(CalculationError::UnsupportedCapability(
            "particle streams require the fluid enthalpy reference with pure ideal-gas zeros at 298.15 K and 1 bar".into(),
        ))
    }
}

#[derive(Debug, Clone)]
pub struct ParticlePopulation {
    pub specification: ParticlePopulationSpec,
    pub dry_properties: BTreeMap<String, SolidProperties>,
    pub dry_enthalpy_flow_w: f64,
    pub retained_enthalpy_flow_w: f64,
    pub retained_state: Option<EquilibriumState>,
}

impl ParticlePopulation {
    pub(crate) fn has_flow(&self) -> bool {
        self.dry_mass_flow_kg_s() > 0.0 || self.retained_mass_flow_kg_s() > 0.0
    }

    pub(crate) fn scale(&mut self, fraction: f64) {
        for dry in &mut self.specification.dry_constituents {
            dry.class_mass_kg_s
                .iter_mut()
                .for_each(|mass| *mass *= fraction);
        }
        self.dry_enthalpy_flow_w *= fraction;
        self.scale_retained_liquid(fraction);
        if fraction == 0.0 {
            self.dry_properties.clear();
        }
    }

    pub(crate) fn scale_retained_liquid(&mut self, fraction: f64) {
        for mass in self.specification.retained_liquid_kg_s.values_mut() {
            *mass *= fraction;
        }
        self.retained_enthalpy_flow_w *= fraction;
        if self.retained_mass_flow_kg_s() == 0.0 {
            self.retained_state = None;
        }
    }

    fn enthalpy_flow_w(&self) -> f64 {
        self.dry_enthalpy_flow_w + self.retained_enthalpy_flow_w
    }

    pub fn dry_mass_flow_kg_s(&self) -> f64 {
        self.specification
            .dry_constituents
            .iter()
            .flat_map(|c| &c.class_mass_kg_s)
            .sum()
    }

    pub fn retained_mass_flow_kg_s(&self) -> f64 {
        self.specification.retained_liquid_kg_s.values().sum()
    }

    pub fn thermal_scale_w(&self) -> f64 {
        let dry_heat_capacity_rate: f64 = self
            .specification
            .dry_constituents
            .iter()
            .filter_map(|c| {
                let properties = self.dry_properties.get(&c.component)?;
                let mass: f64 = c.class_mass_kg_s.iter().sum();
                Some(mass * properties.cp_j_kg_k)
            })
            .sum();
        let liquid_scale = self.retained_state.as_ref().map_or(0.0, |state| {
            let flow = self.retained_mass_flow_kg_s() / state.molar_mass_kg_mol();
            flow * crate::engine::molar_thermal_scale(state)
        });
        dry_heat_capacity_rate * self.specification.temperature_k + liquid_scale
    }

    pub fn bin_mass_fractions(&self) -> Option<Vec<f64>> {
        let total = self.dry_mass_flow_kg_s();
        let mesh = &self.specification.mesh_edges_m;
        (!mesh.is_empty() && total > 0.0).then(|| {
            let mut bins = vec![0.0; mesh.len() - 1];
            for constituent in &self.specification.dry_constituents {
                for (sum, &mass) in bins.iter_mut().zip(&constituent.class_mass_kg_s) {
                    *sum += mass;
                }
            }
            bins.iter_mut().for_each(|mass| *mass /= total);
            bins
        })
    }
}

/// Signed inventories for one named population. Each dry residual uses the
/// population's class order, or one entry for a bulk population.
#[derive(Debug, Clone, PartialEq)]
pub struct ParticleResidual {
    pub name: String,
    pub mesh_edges_m: Vec<f64>,
    pub dry_kg_s: BTreeMap<String, Vec<f64>>,
    pub retained_liquid_kg_s: BTreeMap<String, f64>,
}

#[derive(Default)]
pub(crate) struct ParticleBalance(BTreeMap<String, PopulationFlows>);

#[derive(Default)]
struct PopulationFlows {
    mesh_edges_m: Vec<f64>,
    dry: BTreeMap<String, Vec<[f64; 2]>>,
    liquid: BTreeMap<String, [f64; 2]>,
}

impl ParticleBalance {
    pub(crate) fn add_bulk_generation(
        &mut self,
        generation: &crate::engine::ParticleGeneration,
    ) -> Result<(), String> {
        let flows = self.0.entry(generation.name.clone()).or_default();
        check_mesh(&generation.name, &flows.mesh_edges_m, &[])?;
        for (id, &mass) in &generation.dry_kg_s {
            let pair = &mut flows
                .dry
                .entry(id.clone())
                .or_insert_with(|| vec![[0.0; 2]])[0];
            // Generation adds to the input side, consumption to the output side.
            if mass < 0.0 {
                pair[1] -= mass;
            } else {
                pair[0] += mass;
            }
        }
        Ok(())
    }

    pub(crate) fn add(&mut self, stream: &MaterialStream, outlet: bool) -> Result<(), String> {
        self.add_on_basis(stream, outlet, true, false)
    }

    pub(crate) fn add_on_basis(
        &mut self,
        stream: &MaterialStream,
        outlet: bool,
        audit_liquid_by_population: bool,
        audit_dry_totals: bool,
    ) -> Result<(), String> {
        let side = usize::from(outlet);
        for population in stream.particles.iter().filter(|p| p.has_flow()) {
            let spec = &population.specification;
            let mesh = if audit_dry_totals {
                &[][..]
            } else {
                &spec.mesh_edges_m[..]
            };
            let flows = self
                .0
                .entry(spec.name.clone())
                .or_insert_with(|| PopulationFlows {
                    mesh_edges_m: mesh.to_vec(),
                    ..Default::default()
                });
            check_mesh(&spec.name, &flows.mesh_edges_m, mesh)?;
            for constituent in &spec.dry_constituents {
                let classes = flows
                    .dry
                    .entry(constituent.component.clone())
                    .or_insert_with(|| vec![[0.0; 2]; mesh.len().saturating_sub(1).max(1)]);
                if audit_dry_totals {
                    classes[0][side] += constituent.class_mass_kg_s.iter().sum::<f64>();
                } else {
                    for (pair, mass) in classes.iter_mut().zip(&constituent.class_mass_kg_s) {
                        pair[side] += mass;
                    }
                }
            }
            if audit_liquid_by_population {
                for (id, mass) in &spec.retained_liquid_kg_s {
                    flows.liquid.entry(id.clone()).or_default()[side] += mass;
                }
            }
        }
        Ok(())
    }

    pub(crate) fn finish(self) -> Result<(Vec<ParticleResidual>, f64), String> {
        let mut maximum = 0.0_f64;
        let mut residual = |[input, output]: [f64; 2]| {
            if !input.is_finite() || !output.is_finite() {
                return Err("nonfinite particle mass balance term".to_owned());
            }
            let value = output - input;
            maximum = maximum.max(value.abs() / input.max(output).max(f64::MIN_POSITIVE));
            Ok(value)
        };
        let mut inventories = Vec::new();
        for (
            name,
            PopulationFlows {
                mesh_edges_m,
                dry,
                liquid,
            },
        ) in self.0
        {
            let mut dry_kg_s = BTreeMap::new();
            for (id, classes) in dry {
                dry_kg_s.insert(
                    id,
                    classes
                        .into_iter()
                        .map(&mut residual)
                        .collect::<Result<_, _>>()?,
                );
            }
            let mut retained_liquid_kg_s = BTreeMap::new();
            for (id, pair) in liquid {
                retained_liquid_kg_s.insert(id, residual(pair)?);
            }
            inventories.push(ParticleResidual {
                name,
                mesh_edges_m,
                dry_kg_s,
                retained_liquid_kg_s,
            });
        }
        Ok((inventories, maximum))
    }
}

fn check_mesh(name: &str, a: &[f64], b: &[f64]) -> Result<(), String> {
    if a == b {
        Ok(())
    } else {
        Err(format!(
            "particle population {name:?} has incompatible meshes; use the same class edges or bulk basis"
        ))
    }
}

pub(crate) fn mix_populations(
    inputs: &[MaterialStream],
    package: &dyn FlowsheetPackage,
    pressure: Option<f64>,
) -> Result<Vec<ParticlePopulation>, String> {
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for population in inputs.iter().flat_map(|s| &s.particles) {
        groups
            .entry(&population.specification.name)
            .or_default()
            .push(population);
    }
    groups
        .into_values()
        .map(|group| {
            let first = group[0];
            let active: Vec<_> = group.into_iter().filter(|p| p.has_flow()).collect();
            if active.is_empty() {
                return Ok(first.clone());
            }
            mix_population(&active, package, pressure)
                .map_err(|e| format!("{}: {e}", first.specification.name))
        })
        .collect()
}

fn mix_population(
    active: &[&ParticlePopulation],
    package: &dyn FlowsheetPackage,
    pressure: Option<f64>,
) -> Result<ParticlePopulation, String> {
    let first = active[0];
    if active.len() == 1
        && first
            .retained_state
            .as_ref()
            .is_none_or(|s| Some(s.pressure_pa) == pressure)
    {
        return Ok(first.clone());
    }
    let mut spec = first.specification.clone();
    let mut dry = BTreeMap::<_, DryConstituentSpec>::new();
    let mut liquid = BTreeMap::<_, f64>::new();
    let mut target = 0.0;
    let mut minimum = 0.0_f64;
    let mut maximum = f64::MAX;
    for p in active {
        let inlet = &p.specification;
        check_mesh(&spec.name, &spec.mesh_edges_m, &inlet.mesh_edges_m)?;
        target += p.enthalpy_flow_w();
        for properties in p.dry_properties.values() {
            let [lo, hi] = properties.temperature_range_k;
            minimum = minimum.max(lo);
            maximum = maximum.min(hi);
        }
        for constituent in &inlet.dry_constituents {
            if constituent.class_mass_kg_s.iter().all(|&mass| mass == 0.0) {
                continue;
            }
            let sum =
                dry.entry(constituent.component.clone())
                    .or_insert_with(|| DryConstituentSpec {
                        class_mass_kg_s: vec![0.0; constituent.class_mass_kg_s.len()],
                        ..constituent.clone()
                    });
            if sum.properties != constituent.properties {
                return Err(format!(
                    "conflicting dry properties for {}",
                    constituent.component
                ));
            }
            for (total, mass) in sum
                .class_mass_kg_s
                .iter_mut()
                .zip(&constituent.class_mass_kg_s)
            {
                *total += mass;
            }
        }
        for (id, mass) in &inlet.retained_liquid_kg_s {
            if *mass > 0.0 {
                *liquid.entry(id.clone()).or_default() += mass;
            }
        }
    }
    if !dry.is_empty() {
        spec.dry_constituents = dry.into_values().collect();
    }
    if liquid.values().any(|&mass| mass > 0.0) {
        let [lo, hi] = package.temperature_interval();
        minimum = minimum.max(lo);
        maximum = maximum.min(hi);
    }
    spec.retained_liquid_kg_s = liquid;
    if minimum > maximum || !target.is_finite() {
        return Err("no common valid temperature interval or finite enthalpy target".into());
    }
    let mut evaluate = |t| {
        spec.temperature_k = t;
        spec.solve(package, pressure).map_err(|e| e.to_string())
    };
    let start = active.iter().map(|p| p.thermal_scale_w()).sum::<f64>()
        / active
            .iter()
            .map(|p| p.thermal_scale_w() / p.specification.temperature_k)
            .sum::<f64>();
    let start = if start.is_finite() {
        start
    } else {
        first.specification.temperature_k
    };
    let temperature = crate::numerics::bracketed_root(
        |t| {
            let p = evaluate(t)?;
            let difference = p.enthalpy_flow_w() - target;
            if difference.abs() <= 1e-12 * p.thermal_scale_w().max(target.abs()).max(1.0) {
                Ok(0.0)
            } else {
                Ok(difference)
            }
        },
        start,
        minimum,
        maximum,
        1e-9,
    )
    .map_err(|e| format!("cannot close particle enthalpy at the mixer pressure: {e}"))?;
    evaluate(temperature)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn particle_preflight_reports_bad_edges_and_each_missing_or_extra_mass() {
        let mut population = ParticlePopulationSpec::bulk("Powder".into());
        population.mesh_edges_m = vec![0.1, 0.1, 0.05, 0.3];
        population.dry_constituents = vec![
            DryConstituentSpec {
                component: "calcium_oxide".into(),
                class_mass_kg_s: vec![0.0, -0.5],
                properties: None,
            },
            DryConstituentSpec {
                component: "calcium_carbonate".into(),
                class_mass_kg_s: vec![0.0, 0.0, 0.0, 0.5],
                properties: None,
            },
        ];
        assert!(!population.is_valid());
        let mut fields = Vec::new();
        population.validate_fields(|field, _| fields.push(field));
        assert_eq!(
            fields,
            [
                ParticleField::Edge(1),
                ParticleField::Edge(2),
                ParticleField::DryMass {
                    constituent: 0,
                    bin: 1
                },
                ParticleField::DryMass {
                    constituent: 0,
                    bin: 2
                },
                ParticleField::DryMass {
                    constituent: 1,
                    bin: 3
                },
            ],
        );
    }
}
