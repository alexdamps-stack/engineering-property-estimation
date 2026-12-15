//! Eliminate liquid rates from the separator balance. Only the final
//! candidate pays for a full stability-tested TP flash.
use super::*;
use crate::SeparatorPrediction;
use crate::numerics::{Block, solve_dense};
use property_packages::RootSelection::{self, LargestVolume, SmallestVolume};

struct System<'a> {
    package: &'a dyn FlowsheetPackage,
    t: f64,
    p: f64,
    fresh: Vec<f64>,
    // A = I - B, including the downstream split in the return map B.
    a: Block,
    split: Vec<f64>,
}

struct Trial {
    v: Vec<f64>,
    l: Vec<f64>,
    residual: Vec<f64>,
    norm: f64,
}

fn dot(row: &[f64], x: &[f64]) -> f64 {
    row.iter().zip(x).map(|(a, b)| a * b).sum()
}

impl Plan<'_> {
    fn system(&self, seed: &[f64]) -> Option<(System<'_>, Vec<f64>)> {
        let n = self.count;
        let index = self
            .steps
            .iter()
            .position(|(_, op)| matches!(op, Transfer::Vapor(..)))?;
        let (out, Transfer::Vapor(inlet, t, p)) = self.steps[index] else {
            return None;
        };
        let fresh = self.first.streams[&inlet].component_flows_mol_s(n);
        let mut v = self.first.streams[&out].component_flows_mol_s(n);
        // Apply the observed recoveries to the frozen-model feed. This
        // also works when a component has zero downstream recovery.
        let delta = self.feed_delta(seed)?;
        for i in 0..n {
            if fresh[i] <= 0.0 || v[i] <= 0.0 || v[i] >= fresh[i] {
                return None;
            }
            v[i] *= 1.0 + delta[i] / fresh[i];
        }
        let mut split = vec![1.0; n];
        for (_, op) in &self.steps[index + 1..] {
            let Transfer::Scale(_, fractions) = op else {
                return None;
            };
            for (s, f) in split.iter_mut().zip(fractions) {
                *s *= f;
            }
        }
        if split.iter().all(|&s| s == 0.0) {
            return None;
        }
        let mut a = vec![vec![0.0; n]; n];
        let mut basis = vec![0.0; n];
        for j in 0..n {
            basis[j] = split[j];
            let column = self.feed_delta(&basis)?;
            basis[j] = 0.0;
            for i in 0..n {
                a[i][j] = f64::from(i == j) - column[i];
            }
        }
        Some((
            System {
                package: self.package,
                t,
                p,
                fresh,
                a,
                split,
            },
            v,
        ))
    }

    pub(super) fn simultaneous(
        &self,
        seed: &[f64],
        tol: f64,
        check: &mut impl FnMut() -> Result<(), SolveError>,
        attempt: &mut Option<SeparatorPrediction>,
    ) -> Result<Option<Tears>, SolveError> {
        let start = std::time::Instant::now();
        let Some((system, v)) = self.system(seed) else {
            return Ok(None);
        };
        let mut stats = SeparatorPrediction {
            assembly: start.elapsed(),
            ..Default::default()
        };
        let prediction = system
            .solve(v, check, &mut stats)?
            .and_then(|trial| system.verify(self, &trial, tol));
        stats.elapsed = start.elapsed();
        stats.supplied_seed = prediction.is_some();
        *attempt = Some(stats);
        stats.record();
        Ok(prediction)
    }
}

impl System<'_> {
    fn solve(
        &self,
        v: Vec<f64>,
        check: &mut impl FnMut() -> Result<(), SolveError>,
        stats: &mut SeparatorPrediction,
    ) -> Result<Option<Trial>, SolveError> {
        let l = self.liquid(&v);
        let Some(mut trial) = self.evaluate(v, l) else {
            return Ok(None);
        };
        for iteration in 0..=12 {
            check()?;
            if trial.norm <= 1e-10 {
                return Ok(Some(trial));
            }
            if iteration == 12 {
                break;
            }
            stats.newton_steps += 1;
            let Some(step) = self.step(&trial) else {
                return Ok(None);
            };
            // Advance both phases along the same tangent. Recomputing
            // f - A v would lose the last digits of dilute liquid rates
            // when nearly all of a component leaves as vapor. Verification
            // independently rebuilds the feed from the returned vapor.
            let dl: Vec<_> = self.a.iter().map(|row| -dot(row, &step)).collect();
            let mut alpha = 1.0;
            let mut accepted = None;
            for _ in 0..8 {
                let v = trial
                    .v
                    .iter()
                    .zip(&step)
                    .map(|(x, d)| x + alpha * d)
                    .collect();
                let l = trial
                    .l
                    .iter()
                    .zip(&dl)
                    .map(|(x, d)| x + alpha * d)
                    .collect();
                if let Some(next) = self.evaluate(v, l)
                    && next.norm < trial.norm
                {
                    accepted = Some(next);
                    break;
                }
                stats.rejected_trials += 1;
                check()?;
                alpha *= 0.5;
            }
            let Some(next) = accepted else {
                return Ok(None);
            };
            trial = next;
        }
        Ok(None)
    }

    fn liquid(&self, v: &[f64]) -> Vec<f64> {
        self.fresh
            .iter()
            .zip(&self.a)
            .map(|(f, row)| f - dot(row, v))
            .collect()
    }

    fn evaluate(&self, v: Vec<f64>, l: Vec<f64>) -> Option<Trial> {
        let (liquid, x) = composition(&l)?;
        let (vapor, y) = composition(&v)?;
        if liquid.min(vapor) <= 1e-8 * (liquid + vapor)
            || x.iter().chain(&y).any(|&z| z <= 1e-14)
            || x.iter().zip(&y).all(|(a, b)| (a - b).abs() <= 1e-7)
        {
            return None;
        }
        let phi_v = self
            .package
            .ln_fugacity_coefficients(&y, self.t, self.p, LargestVolume)
            .ok()?;
        let phi_l = self
            .package
            .ln_fugacity_coefficients(&x, self.t, self.p, SmallestVolume)
            .ok()?;
        if phi_v.len() != v.len() || phi_l.len() != v.len() {
            return None;
        }
        let residual: Vec<_> = (0..v.len())
            .map(|i| (y[i] / x[i]).ln() + phi_v[i] - phi_l[i])
            .collect();
        if residual.iter().any(|r| !r.is_finite()) {
            return None;
        }
        let norm = residual.iter().fold(0.0_f64, |m, r| m.max(r.abs()));
        Some(Trial {
            v,
            l,
            residual,
            norm,
        })
    }

    // Package columns already differentiate ln(phi) along e_j - z.
    // Add d ln(z_i)/d n_j and convert to derivatives per mol/s.
    fn gradient(&self, rates: &[f64], root: RootSelection) -> Option<Block> {
        let (total, z) = composition(rates)?;
        let mut g = self
            .package
            .phase_composition_derivatives(&z, self.t, self.p, root)
            .ok()?
            .ln_fugacity;
        if g.len() != z.len() || g.iter().any(|row| row.len() != z.len()) {
            return None;
        }
        for (i, row) in g.iter_mut().enumerate() {
            for value in &mut *row {
                *value = (*value - 1.0) / total;
            }
            row[i] += 1.0 / rates[i];
        }
        Some(g)
    }

    fn jacobian(&self, trial: &Trial) -> Option<Block> {
        let mut j = self.gradient(&trial.v, LargestVolume)?;
        let gl = self.gradient(&trial.l, SmallestVolume)?;
        for (row, g) in j.iter_mut().zip(gl) {
            for (weight, a) in g.iter().zip(&self.a) {
                for (value, coeff) in row.iter_mut().zip(a) {
                    *value += weight * coeff;
                }
            }
        }
        Some(j)
    }

    fn step(&self, trial: &Trial) -> Option<Vec<f64>> {
        let mut j = self.jacobian(trial)?;
        // Scale the unknowns to fractional changes, independent of throughput.
        for row in &mut j {
            for (value, v) in row.iter_mut().zip(&trial.v) {
                *value *= v;
            }
        }
        let mut step = solve_dense(j, trial.residual.iter().map(|r| -r).collect())?;
        for (d, v) in step.iter_mut().zip(&trial.v) {
            *d *= v;
        }
        Some(step)
    }

    fn verify(&self, plan: &Plan<'_>, trial: &Trial, tol: f64) -> Option<Tears> {
        let tear: Vec<_> = trial
            .v
            .iter()
            .zip(&self.split)
            .map(|(v, s)| v * s)
            .collect();
        let delta = plan.feed_delta(&tear)?;
        let feed: Vec<_> = self.fresh.iter().zip(delta).map(|(f, d)| f + d).collect();
        let mut stream = self.verified_vapor(trial, &feed, tol)?;
        if plan.selective {
            let mut rates = stream.component_flows_mol_s(plan.count);
            for (v, s) in rates.iter_mut().zip(&self.split) {
                *v *= s;
            }
            return plan.reconstruct(&rates);
        }
        stream.molar_flow_mol_s *= self.split[0];
        Some(BTreeMap::from([(*plan.ids.first()?, stream)]))
    }

    fn verified_vapor(&self, trial: &Trial, feed: &[f64], tol: f64) -> Option<MaterialStream> {
        let (flow, z) = composition(feed)?;
        let flash = self.package.tp(&z, self.t, self.p).ok()?;
        if !two_phase(&flash) {
            return None;
        }
        let mut vapor = None;
        for (index, phase) in flash.phases.iter().enumerate() {
            let stream = crate::engine::phase_outlet(flow, &flash, index);
            let expected = if phase.phase == Phase::Vapor {
                &trial.v
            } else {
                &trial.l
            };
            if stream
                .component_flows_mol_s(feed.len())
                .iter()
                .zip(expected)
                .any(|(x, y)| !x.is_finite() || (x - y).abs() > tol * x.max(1.0))
            {
                return None;
            }
            if phase.phase == Phase::Vapor {
                vapor = Some(stream);
            }
        }
        vapor
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use property_packages::CubicPackage;
    use thermo_data::ComponentDatabase;
    use thermo_models::{CubicModel, CubicVariant};
    use thermo_types::{ComponentId, Composition, CompositionBasis, NormalizationPolicy};

    fn package() -> CubicPackage {
        let composition = Composition::new(
            CompositionBasis::Mole,
            ["methane", "propane"]
                .iter()
                .map(|id| (ComponentId::new(*id).unwrap(), 0.5))
                .collect(),
            NormalizationPolicy::RequireUnitSum,
        )
        .unwrap();
        let model = CubicModel::new(
            &ComponentDatabase::embedded().unwrap(),
            &composition,
            CubicVariant::PengRobinsonBostonMathias,
            vec![vec![0.0; 2]; 2],
            "zero interactions for recycle Jacobian test",
        )
        .unwrap();
        CubicPackage::new(model, Default::default())
    }

    #[test]
    fn recovers_independent_split_and_rejects_mismatched_feed() {
        let package = package();
        let feed = [5.0, 5.0];
        let flash = package.tp(&[0.5, 0.5], 250.0, 2e6).unwrap();
        assert!(two_phase(&flash));
        let index = flash
            .phases
            .iter()
            .position(|p| p.phase == Phase::Vapor)
            .unwrap();
        let v = crate::engine::phase_outlet(10.0, &flash, index).component_flows_mol_s(2);
        let system = System {
            package: &package,
            t: 250.0,
            p: 2e6,
            fresh: vec![feed[0] - 0.3 * v[0], feed[1] - 0.1 * v[0] - 0.2 * v[1]],
            a: vec![vec![0.7, 0.0], vec![-0.1, 0.8]],
            split: vec![0.5, 0.2],
        };
        let start = vec![0.95 * v[0], 1.05 * v[1]];
        assert!(
            system
                .solve(
                    start.clone(),
                    &mut || Err(SolveError::cancelled()),
                    &mut Default::default()
                )
                .is_err()
        );
        let trial = system
            .solve(start, &mut || Ok(()), &mut Default::default())
            .unwrap()
            .unwrap();
        assert!(system.verified_vapor(&trial, &feed, 1e-10).is_some());
        assert!(system.verified_vapor(&trial, &[5.1, 4.9], 1e-10).is_none());
        assert!(system.verified_vapor(&trial, &[10.0, 0.0], 1e-10).is_none());
    }

    #[test]
    fn coupled_phase_jacobian_matches_fixed_root_differences() {
        let package = package();
        for scale in [0.01, 1.0, 1000.0] {
            let system = System {
                package: &package,
                t: 250.0,
                p: 2e6,
                fresh: vec![4.0 * scale, 5.0 * scale],
                a: vec![vec![0.7, 0.0], vec![-0.1, 0.8]],
                split: vec![0.5, 0.2],
            };
            let evaluate = |v: Vec<f64>| {
                let l = system.liquid(&v);
                system.evaluate(v, l).unwrap()
            };
            let trial = evaluate(vec![4.5 * scale, 0.5 * scale]);
            let j = system.jacobian(&trial).unwrap();
            for d in [[1.0, 0.0], [0.0, 1.0], [-0.3, 0.7]] {
                let h = 1e-5 * scale;
                let at = |s: f64| {
                    evaluate(trial.v.iter().zip(d).map(|(x, w)| x + s * w).collect()).residual
                };
                let (plus, minus) = (at(h), at(-h));
                for i in 0..2 {
                    let fd = (plus[i] - minus[i]) / (2.0 * h);
                    assert!((dot(&j[i], &d) - fd).abs() * scale < 1e-7);
                }
            }
        }
    }

    #[test]
    fn rejects_disappearing_negative_trace_and_trivial_splits() {
        let package = package();
        let system = System {
            package: &package,
            t: 250.0,
            p: 2e6,
            fresh: vec![1.0, 1.0],
            a: vec![vec![0.5, 0.0], vec![0.0, 0.5]],
            split: vec![0.5, 0.5],
        };
        for v in [
            [0.0, 0.0],
            [1e-10, 2e-10],
            [2.1, 0.1],
            [1e-18, 0.1],
            [1.0, 1.0],
            [1.0, f64::NAN],
        ] {
            assert!(system.evaluate(v.to_vec(), system.liquid(&v)).is_none());
        }
    }
}
