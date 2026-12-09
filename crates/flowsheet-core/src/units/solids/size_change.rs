use crate::{MaterialStream, Sign, SpecIssue, SpecProblem, check_optional};

use super::{JawCrusherRatingSpec, UnitOutput};

/// A specified breakage matrix or a calibrated whole-product jaw gradation rating.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CrusherSpec {
    pub mesh_edges_m: Vec<f64>,
    /// One row per parent class, with columns for daughter classes from fine to coarse.
    pub daughter_mass_fractions: Vec<Vec<f64>>,
    /// When present, use the reference jaw calibration instead of the matrix.
    pub jaw_rating: Option<JawCrusherRatingSpec>,
}

fn valid_mesh(edges: &[f64]) -> bool {
    edges.len() >= 2
        && edges.iter().all(|edge| edge.is_finite() && *edge >= 0.0)
        && edges.windows(2).all(|pair| pair[0] < pair[1])
}

impl CrusherSpec {
    /// Re-rate the whole product gradation of one calibrated crusher and feed recipe.
    ///
    /// The caller must establish that material, feed PSD, machine, and other operating
    /// conditions match the calibration series. Give increasing closed-side settings
    /// with cumulative mass fractions passing the same increasing sieve apertures.
    /// The result is mass fractions from the pan through the coarsest overflow class.
    /// This calculation is separate from application of a specified pass matrix.
    pub fn rate_sieve_gradation(
        css_m: f64,
        sieve_apertures_m: &[f64],
        observations: &[(f64, &[f64])],
    ) -> Result<Vec<f64>, String> {
        if sieve_apertures_m.is_empty()
            || sieve_apertures_m
                .iter()
                .any(|&aperture| !aperture.is_finite() || aperture <= 0.0)
            || sieve_apertures_m.windows(2).any(|pair| pair[0] >= pair[1])
        {
            return Err("Crusher sieve apertures must be positive and strictly increasing".into());
        }
        if observations.len() < 2
            || observations.windows(2).any(|pair| pair[0].0 >= pair[1].0)
            || observations.iter().any(|&(setting, passing)| {
                !setting.is_finite()
                    || setting <= 0.0
                    || passing.len() != sieve_apertures_m.len()
                    || passing.iter().any(|value| !(0.0..=1.0).contains(value))
                    || passing.windows(2).any(|pair| pair[0] > pair[1])
            })
        {
            return Err("Crusher calibration requires ordered positive settings and valid cumulative sieve fractions".into());
        }
        let pair = observations
            .windows(2)
            .find(|pair| (pair[0].0..=pair[1].0).contains(&css_m))
            .ok_or("Crusher setting lies outside the calibrated range")?;
        let [(low_setting, low_passing), (high_setting, high_passing)] = pair else {
            unreachable!("window contains two observations");
        };
        let weight = (css_m - low_setting) / (high_setting - low_setting);
        let cumulative = low_passing
            .iter()
            .zip(*high_passing)
            .map(|(&low, &high)| (1.0 - weight) * low + weight * high);
        let mut previous = 0.0;
        let mut fractions = Vec::with_capacity(sieve_apertures_m.len() + 1);
        for passing in cumulative.chain(std::iter::once(1.0)) {
            fractions.push(passing - previous);
            previous = passing;
        }
        Ok(fractions)
    }

    pub(super) fn issues(&self) -> Vec<SpecIssue> {
        if let Some(rating) = self.jaw_rating {
            return rating.issues();
        }
        let mut issues = Vec::new();
        if !valid_mesh(&self.mesh_edges_m) {
            issues.push(SpecIssue {
                field: "crusher mesh",
                problem: if self.mesh_edges_m.is_empty() {
                    SpecProblem::Missing
                } else {
                    SpecProblem::OutOfRange
                },
            });
        }
        let bins = self.mesh_edges_m.len().saturating_sub(1);
        let rows = &self.daughter_mass_fractions;
        if rows.is_empty()
            || rows.len() != bins
            || rows
                .iter()
                .enumerate()
                .any(|(parent, row)| !Self::valid_matrix_row(parent, row, bins))
        {
            issues.push(SpecIssue {
                field: "daughter mass fractions",
                problem: if rows.is_empty() {
                    SpecProblem::Missing
                } else {
                    SpecProblem::OutOfRange
                },
            });
        }
        issues
    }

    /// Validate one parent row of the specified pass matrix.
    pub fn valid_matrix_row(parent: usize, row: &[f64], bins: usize) -> bool {
        row.len() == bins
            && row.iter().enumerate().all(|(daughter, &value)| {
                (0.0..=1.0).contains(&value) && (daughter <= parent || value == 0.0)
            })
            && (row.iter().sum::<f64>() - 1.0).abs() <= 1e-10
    }

    pub(super) fn calculate(&self, inlet: &MaterialStream) -> Result<UnitOutput, String> {
        if let Some(rating) = self.jaw_rating {
            return rating.calculate(inlet);
        }
        let mut outlet = inlet.clone();
        for population in &mut outlet.particles {
            if population.dry_mass_flow_kg_s() == 0.0 {
                continue;
            }
            if population.specification.mesh_edges_m != self.mesh_edges_m {
                return Err(format!(
                    "Crusher requires its specified feed mesh for population '{}'",
                    population.specification.name,
                ));
            }
            if population.retained_mass_flow_kg_s() > 0.0 {
                return Err("The specified crusher matrix requires dry particles".into());
            }
            for constituent in &mut population.specification.dry_constituents {
                let mut daughters = vec![0.0; self.daughter_mass_fractions.len()];
                for (&mass, row) in constituent
                    .class_mass_kg_s
                    .iter()
                    .zip(&self.daughter_mass_fractions)
                {
                    let row_total: f64 = row.iter().sum();
                    for (&fraction, total) in row.iter().zip(&mut daughters) {
                        *total += mass * (fraction / row_total);
                    }
                }
                constituent.class_mass_kg_s = daughters;
            }
        }
        Ok(UnitOutput::new(
            vec![outlet],
            0.0,
            vec!["Specified crusher breakage matrix. Leave the power port open.".into()],
        ))
    }
}

/// Monodisperse, compact seed agglomeration with a constant collision kernel.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GranulatorSpec {
    pub seed_diameter_m: Option<f64>,
    pub product_mesh_edges_m: Vec<f64>,
    pub calibration_residence_s: Option<f64>,
    /// Outlet/inlet particle count at calibration, at the same seed number concentration.
    pub calibration_count_ratio: Option<f64>,
    /// Plug-flow contact time in rating mode.
    pub residence_s: Option<f64>,
    /// Outlet/inlet count target in design mode.
    pub target_count_ratio: Option<f64>,
}

#[derive(Debug, Clone, Copy)]
pub struct GranulationResult {
    pub residence_s: f64,
    pub count_ratio: f64,
}

impl GranulatorSpec {
    pub(super) fn issues(&self) -> Vec<SpecIssue> {
        let mut issues = Vec::new();
        for (field, value) in [
            ("seed diameter", self.seed_diameter_m),
            ("calibration residence time", self.calibration_residence_s),
        ] {
            check_optional(&mut issues, field, value, Sign::Positive);
        }
        if let Some(time) = self.residence_s {
            check_optional(&mut issues, "residence time", Some(time), Sign::Positive);
        }
        for (field, value) in [("calibration count ratio", self.calibration_count_ratio)]
            .into_iter()
            .chain(
                (self.residence_s.is_none() || self.target_count_ratio.is_some())
                    .then_some(("target count ratio", self.target_count_ratio)),
            )
        {
            check_optional(&mut issues, field, value, Sign::Fraction);
            if value.is_some_and(|ratio| ratio == 0.0 || ratio == 1.0) {
                issues.push(SpecIssue {
                    field,
                    problem: SpecProblem::OutOfRange,
                });
            }
        }
        if self.residence_s.is_some() && self.target_count_ratio.is_some() {
            issues.push(SpecIssue {
                field: "choose residence time or target count ratio",
                problem: SpecProblem::OutOfRange,
            });
        }
        if !valid_mesh(&self.product_mesh_edges_m)
            || self.seed_diameter_m.is_some_and(|seed| {
                self.product_mesh_edges_m
                    .first()
                    .is_none_or(|first| seed < *first)
                    || self.product_mesh_edges_m.last().is_none_or(|last| {
                        // Limit the count-index conversion to a well-resolved range.
                        (last / seed).powi(3) > 1e9 || seed >= *last
                    })
            })
        {
            issues.push(SpecIssue {
                field: "granulator product mesh",
                problem: SpecProblem::OutOfRange,
            });
        }
        issues
    }

    pub(super) fn calculate(&self, inlet: &MaterialStream) -> Result<UnitOutput, String> {
        let seed = self.seed_diameter_m.ok_or("missing seed diameter")?;
        let calibration_time = self
            .calibration_residence_s
            .ok_or("missing calibration time")?;
        let calibration_ratio = self
            .calibration_count_ratio
            .ok_or("missing calibration count ratio")?;
        let rate = ((1.0 - calibration_ratio) / calibration_ratio) / calibration_time;
        let time = self
            .residence_s
            .or_else(|| {
                self.target_count_ratio
                    .map(|ratio| ((1.0 - ratio) / ratio) / rate)
            })
            .ok_or("missing residence time or target count ratio")?;
        let exposure = rate * time;
        let count_ratio = 1.0 / (1.0 + exposure);
        if !rate.is_finite() || !time.is_finite() || !exposure.is_finite() || count_ratio == 0.0 {
            return Err(
                "Granulator calibration or contact time is outside the numerical range".into(),
            );
        }
        let mut outlet = inlet.clone();
        let mut flowing = outlet.particles.iter_mut().filter(|p| p.has_flow());
        if let Some(population) = flowing.next() {
            let p = &mut population.specification;
            if flowing.next().is_some()
                || p.retained_liquid_kg_s.values().any(|&mass| mass > 0.0)
                || p.dry_constituents.len() != 1
                || p.mesh_edges_m.len() < 2
            {
                return Err(
                    "Granulator requires one dry, sized, single-constituent seed population".into(),
                );
            }
            let dry = &mut p.dry_constituents[0];
            let mut occupied = dry
                .class_mass_kg_s
                .iter()
                .copied()
                .enumerate()
                .filter(|(_, mass)| *mass > 0.0);
            let (Some((index, mass)), None) = (occupied.next(), occupied.next()) else {
                return Err("Granulator requires one populated seed size class".into());
            };
            if seed < p.mesh_edges_m[index] || seed >= p.mesh_edges_m[index + 1] {
                return Err("Specified seed diameter must lie in the populated feed class".into());
            }
            let edges = &self.product_mesh_edges_m;
            let partition: Vec<_> = edges
                .iter()
                .map(|&edge| mass_tail(edge, seed, count_ratio))
                .collect();
            let tail = *partition.last().ok_or("missing product mesh")?;
            if tail > 1e-10 {
                return Err(format!(
                    "Extend the granulator product mesh: {tail:.6e} of dry mass lies beyond its upper edge"
                ));
            }
            p.mesh_edges_m = edges.clone();
            dry.class_mass_kg_s = partition
                .windows(2)
                .map(|pair| mass * (pair[0] - pair[1]))
                .collect();
            // Fold only roundoff-scale/unresolved tail into the last reported bin.
            if let Some(last) = dry.class_mass_kg_s.last_mut() {
                *last += mass * tail;
            }
        }
        let mut output = UnitOutput::new(
            vec![outlet],
            0.0,
            vec!["The constant-kernel model assumes the calibration seed concentration.".into()],
        );
        if inlet.has_flowing_particles() {
            output.granulation = Some(GranulationResult {
                residence_s: time,
                count_ratio,
            });
        }
        Ok(output)
    }
}

/// Dry mass fraction in clusters at or above the size boundary. Bins use
/// lower-inclusive edges. A k-seed cluster has a volume k times a seed.
fn mass_tail(edge: f64, seed: f64, count_ratio: f64) -> f64 {
    let mut first_above = (edge / seed).powi(3).floor().max(1.0);
    if seed * first_above.cbrt() < edge {
        first_above += 1.0;
    }
    let preceding = first_above - 1.0;
    if preceding == 0.0 {
        return 1.0;
    }
    let geometric_tail = if count_ratio < 0.5 {
        (preceding * (-count_ratio).ln_1p()).exp()
    } else {
        (1.0 - count_ratio).powf(preceding)
    };
    geometric_tail * (1.0 + preceding * count_ratio)
}

#[cfg(test)]
mod tests {
    #[test]
    fn measured_dolomite_gradation_at_held_out_jaw_settings() {
        let csv = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../validation/solids/size-change-evidence/dolomite-figure-4.csv"
        ));
        let mut rows = Vec::new();
        for line in csv.lines().skip(1) {
            let mut columns = line.split(',');
            let css_m = columns.next().unwrap().parse::<f64>().unwrap() / 1000.0;
            let role = columns.next().unwrap();
            let passing = columns
                .map(|pixel| (1537.0 - pixel.parse::<f64>().unwrap()) / (1537.0 - 170.0))
                .collect::<Vec<_>>();
            rows.push((css_m, role, passing));
        }
        let calibration: Vec<_> = rows
            .iter()
            .filter(|(_, role, _)| *role == "calibration")
            .map(|(css_m, _, passing)| (*css_m, passing.as_slice()))
            .collect();
        let sieves_m = [0.001, 0.002, 0.004, 0.0063, 0.008, 0.010];
        for (css_m, role, observed) in rows.iter() {
            if *role != "holdout" {
                continue;
            }
            let classes =
                super::CrusherSpec::rate_sieve_gradation(*css_m, &sieves_m, &calibration).unwrap();
            assert_eq!(classes.len(), sieves_m.len() + 1);
            assert!(classes.iter().all(|&fraction| fraction >= 0.0));
            assert!((classes.iter().sum::<f64>() - 1.0).abs() < 1e-14);
            let mut passing = 0.0;
            for (&fraction, &expected) in classes.iter().zip(observed) {
                passing += fraction;
                assert!((passing - expected).abs() <= 0.03);
            }
        }
        for (css_m, observed) in &calibration {
            let classes =
                super::CrusherSpec::rate_sieve_gradation(*css_m, &sieves_m, &calibration).unwrap();
            let mut passing = 0.0;
            for (&fraction, &expected) in classes.iter().zip(*observed) {
                passing += fraction;
                assert!((passing - expected).abs() < 1e-14);
            }
        }
        assert!(super::CrusherSpec::rate_sieve_gradation(0.0058, &sieves_m, &calibration).is_err());
        assert!(super::CrusherSpec::rate_sieve_gradation(0.0086, &sieves_m, &calibration).is_err());
    }

    use std::collections::BTreeMap;

    use crate::{DryConstituentSpec, ParticlePopulation, ParticlePopulationSpec};

    use super::*;

    fn feed(mesh: Vec<f64>, constituents: &[(&str, &[f64])]) -> MaterialStream {
        let mut feed = crate::engine::empty();
        feed.particles.push(ParticlePopulation {
            specification: ParticlePopulationSpec {
                name: "test inventory".into(),
                temperature_k: 298.15,
                mesh_edges_m: mesh,
                dry_constituents: constituents
                    .iter()
                    .map(|(component, masses)| DryConstituentSpec {
                        component: (*component).into(),
                        class_mass_kg_s: masses.to_vec(),
                        properties: None,
                    })
                    .collect(),
                retained_liquid_kg_s: BTreeMap::new(),
            },
            dry_properties: BTreeMap::new(),
            dry_enthalpy_flow_w: 0.0,
            retained_enthalpy_flow_w: 0.0,
            retained_state: None,
        });
        feed
    }

    #[test]
    fn crusher_conserves_each_constituent_across_daughter_bins() {
        let edges = vec![0.0, 1e-4, 2e-4, 4e-4];
        let feed = feed(
            edges.clone(),
            &[("a", &[2.0, 3.0, 10.0]), ("b", &[0.0, 6.0, 4.0])],
        );
        let mut spec = CrusherSpec {
            mesh_edges_m: edges,
            daughter_mass_fractions: vec![
                vec![1.0, 0.0, 0.0],
                vec![0.5, 0.5, 0.0],
                vec![0.25, 0.50, 0.25],
            ],
            jaw_rating: None,
        };
        assert!(spec.issues().is_empty());
        let result = spec.calculate(&feed).unwrap();
        let solids = &result.outlets[0].particles[0]
            .specification
            .dry_constituents;
        assert_eq!(solids[0].class_mass_kg_s, [6.0, 6.5, 2.5]);
        assert_eq!(solids[1].class_mass_kg_s, [4.0, 5.0, 1.0]);
        spec.daughter_mass_fractions[1] = vec![0.5, 0.25, 0.25];
        assert!(!spec.issues().is_empty());
    }

    #[test]
    fn granulation_mesh_refines_to_independent_aggregate_distribution() {
        let feed = feed(vec![0.0, 2.0], &[("seed", &[2.0])]);
        let count_ratio: f64 = 0.6;
        // Direct summation of Scott's geometric size-number solution. This
        // differs from the closed-form mass-tail partition in the solver.
        let clusters: Vec<_> = (1..=125)
            .map(|k| {
                let mass = count_ratio.powi(2) * (1.0 - count_ratio).powi(k - 1) * f64::from(k);
                (f64::from(k).cbrt(), mass)
            })
            .collect();
        let reference: f64 = clusters.iter().map(|(d, m)| d * m).sum();
        let mut finest_error = f64::INFINITY;
        for bins in [10, 20, 40, 80, 160, 320, 640, 1280] {
            let width = 5.0 / f64::from(bins);
            let spec = GranulatorSpec {
                seed_diameter_m: Some(1.0),
                product_mesh_edges_m: (0..=bins).map(|i| f64::from(i) * width).collect(),
                calibration_residence_s: Some(10.0),
                calibration_count_ratio: Some(count_ratio),
                residence_s: Some(10.0),
                target_count_ratio: None,
            };
            assert!(spec.issues().is_empty());
            let result = spec.calculate(&feed).unwrap();
            let masses = &result.outlets[0].particles[0]
                .specification
                .dry_constituents[0]
                .class_mass_kg_s;
            assert!((masses.iter().sum::<f64>() - 2.0).abs() < 1e-13);
            let mut mean = 0.0;
            for (edges, mass) in spec.product_mesh_edges_m.windows(2).zip(masses) {
                let expected: f64 = clusters
                    .iter()
                    .filter(|(d, _)| edges[0] <= *d && *d < edges[1])
                    .map(|(_, m)| m)
                    .sum();
                assert!((*mass / 2.0 - expected).abs() < 1e-12);
                mean += *mass / 2.0 * (edges[0] + edges[1]) / 2.0;
            }
            let error = (mean - reference).abs();
            assert!(error <= width / 2.0 + 1e-12);
            assert!(error < finest_error);
            finest_error = error;
        }
        assert!(finest_error / reference < 0.001);
    }
}
