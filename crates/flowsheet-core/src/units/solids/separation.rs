use std::collections::BTreeMap;

use super::UnitOutput;
use crate::{MaterialStream, ParticlePopulation, Sign, SpecIssue, SpecProblem, check_optional};

/// Simple solids separator (#202) with a specified dry mass recovery.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SolidsSeparatorSpec {
    /// Fraction of each dry constituent and class routed to the solids outlet.
    pub solids_recovery: Option<f64>,
}

impl SolidsSeparatorSpec {
    pub(super) fn issues(&self) -> Vec<SpecIssue> {
        let mut issues = Vec::new();
        check_optional(
            &mut issues,
            "solids recovery",
            self.solids_recovery,
            Sign::Fraction,
        );
        issues
    }

    pub(super) fn calculate(&self, inlet: &MaterialStream) -> Result<UnitOutput, String> {
        let recovery = self.solids_recovery.ok_or("missing solids recovery")?;
        Ok(separate(inlet, |_, _, _| recovery, false))
    }
}

/// Screen (#208) with one specified grade efficiency for each inlet size bin.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScreenSpec {
    /// Dry mass fractions to oversize, in the order of increasing bin size.
    pub oversize_recovery_by_bin: Vec<f64>,
}

impl ScreenSpec {
    pub(super) fn issues(&self) -> Vec<SpecIssue> {
        let mut issues = Vec::new();
        if self.oversize_recovery_by_bin.is_empty() {
            issues.push(SpecIssue {
                field: "oversize recovery by bin",
                problem: SpecProblem::Missing,
            });
        }
        for &grade in &self.oversize_recovery_by_bin {
            check_optional(
                &mut issues,
                "oversize recovery by bin",
                Some(grade),
                Sign::Fraction,
            );
            if !issues.is_empty() {
                break;
            }
        }
        issues
    }

    pub(super) fn calculate(&self, inlet: &MaterialStream) -> Result<UnitOutput, String> {
        let grades = &self.oversize_recovery_by_bin;
        let mut mesh = None;
        for population in &inlet.particles {
            if population.dry_mass_flow_kg_s() == 0.0 {
                continue;
            }
            let p = &population.specification;
            if p.mesh_edges_m.is_empty() {
                return Err(format!(
                    "Screen requires a size distribution; population '{}' has unknown particle size",
                    p.name
                ));
            }
            let bins = p.mesh_edges_m.len() - 1;
            if grades.len() != bins {
                return Err(format!(
                    "Screen needs one oversize recovery per inlet size bin; population '{}' has {bins} bins but {} recoveries were specified",
                    p.name,
                    grades.len()
                ));
            }
            if let Some(first) = mesh
                && first != &p.mesh_edges_m
            {
                return Err(format!(
                    "Screen requires a common size mesh; population '{}' has different bin edges",
                    p.name
                ));
            }
            mesh = Some(&p.mesh_edges_m);
        }
        Ok(separate(inlet, |_, _, bin| grades[bin], true))
    }
}

/// Dry mass recovery to the solids or oversize outlet. Zero feed mass gives
/// an undefined recovery for that constituent or for the whole unit.
#[derive(Debug, Clone)]
pub struct SolidsSeparationResult {
    pub dry_recovery_fraction: Option<f64>,
    pub constituent_recovery_fractions: BTreeMap<String, Option<f64>>,
    pub dry_collection: Option<super::DryCollectionResult>,
    pub wet_collection: Option<super::WetCollectionResult>,
}

pub(super) fn separate(
    inlet: &MaterialStream,
    recovery: impl Fn(&str, &str, usize) -> f64,
    recovered_first: bool,
) -> UnitOutput {
    let mut bypass = inlet.clone();
    let mut recovered = crate::engine::empty();
    let mut mass_by_constituent = BTreeMap::<String, [f64; 2]>::new();
    for (feed, reject) in inlet.particles.iter().zip(&mut bypass.particles) {
        let mut product = feed.clone();
        let mut population_feed = 0.0;
        let mut population_recovered = 0.0;
        for (solids, fines) in product
            .specification
            .dry_constituents
            .iter_mut()
            .zip(&mut reject.specification.dry_constituents)
        {
            let totals = mass_by_constituent
                .entry(solids.component.clone())
                .or_default();
            for (bin, (caught, remainder)) in solids
                .class_mass_kg_s
                .iter_mut()
                .zip(&mut fines.class_mass_kg_s)
                .enumerate()
            {
                let mass = *caught;
                // Zero dry inventory needs no matching grade curve or size mesh.
                if mass > 0.0 {
                    *caught = mass * recovery(&feed.specification.name, &solids.component, bin);
                    *remainder = mass - *caught;
                }
                totals[0] += mass;
                totals[1] += *caught;
                population_feed += mass;
                population_recovered += *caught;
            }
        }
        update_dry_enthalpy(&mut product);
        update_dry_enthalpy(reject);
        let fraction = fraction_of(population_recovered, population_feed).unwrap_or(0.0);
        product.scale_retained_liquid(fraction);
        reject.scale_retained_liquid(1.0 - fraction);
        recovered.particles.push(product);
    }

    let feed_mass = mass_by_constituent.values().map(|m| m[0]).sum();
    let recovered_mass = mass_by_constituent.values().map(|m| m[1]).sum();
    let outlets = if recovered_first {
        vec![recovered, bypass]
    } else {
        vec![bypass, recovered]
    };
    let mut output = UnitOutput::new(outlets, 0.0, vec![]);
    output.solids_separation = Some(SolidsSeparationResult {
        dry_recovery_fraction: fraction_of(recovered_mass, feed_mass),
        constituent_recovery_fractions: mass_by_constituent
            .into_iter()
            .map(|(id, [feed, recovered])| (id, fraction_of(recovered, feed)))
            .collect(),
        dry_collection: None,
        wet_collection: None,
    });
    output
}

fn fraction_of(part: f64, total: f64) -> Option<f64> {
    (total > 0.0).then(|| part / total)
}

fn update_dry_enthalpy(population: &mut ParticlePopulation) {
    population.dry_enthalpy_flow_w = 0.0;
    for solid in &population.specification.dry_constituents {
        let mass: f64 = solid.class_mass_kg_s.iter().sum();
        if mass == 0.0 {
            population.dry_properties.remove(&solid.component);
        } else {
            population.dry_enthalpy_flow_w +=
                mass * population.dry_properties[&solid.component].sensible_enthalpy_j_kg;
        }
    }
}
