//! Michelsen tangent-plane-distance (TPD) stability assessment with a finite,
//! documented trial set. A negative TPD at any trial proves instability; the
//! absence of negative values among finite trials is evidence, not proof, of
//! global stability.
use crate::equilibrium_model::EquilibriumModel;
use crate::flash::dominant_eigenvalue_step;
use std::ops::ControlFlow;
use thermo_models::{CubicModel, RootSelection};
use thermo_types::parallel;
use thermo_types::performance::{add_work, measure_work, work_so_far};
use thermo_types::{CalculationError as Error, Pressure, Temperature};

/// Iteration limits and thresholds for each TPD trial.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StabilityOptions {
    /// Successive-substitution limit per trial.
    pub max_iterations: usize,
    /// Convergence: max |Δ ln W_i| between iterations.
    pub tolerance: f64,
    /// Modified TPD below this value classifies the feed as unstable.
    pub tm_threshold: f64,
    /// Add one near-pure trial per active component (n ≥ 2).
    pub pure_component_trials: bool,
}

impl Default for StabilityOptions {
    fn default() -> Self {
        Self {
            max_iterations: 2000,
            tolerance: 1e-10,
            tm_threshold: -1e-8,
            pure_component_trials: true,
        }
    }
}

/// Largest accepted TPD-trial convergence tolerance (max |Δ ln W_i|).
pub const MAX_STABILITY_TOLERANCE: f64 = 1e-6;
/// Most negative accepted TPD instability threshold. A more negative threshold
/// would classify genuinely unstable feeds as stable.
pub const MIN_TM_THRESHOLD: f64 = -1e-6;

impl StabilityOptions {
    /// Reject values that would disable or corrupt the TPD test: a non-finite,
    /// non-positive or excessive tolerance and a non-finite, non-negative or
    /// excessively negative threshold (`UnsupportedCapability`), and a zero
    /// iteration limit (`NonConvergence`). A NaN threshold, for example, makes
    /// every `tm < threshold` comparison false and hides instability.
    pub fn validate(&self) -> Result<(), Error> {
        if !self.tolerance.is_finite()
            || self.tolerance <= 0.0
            || self.tolerance > MAX_STABILITY_TOLERANCE
            || !self.tm_threshold.is_finite()
            || self.tm_threshold >= 0.0
            || self.tm_threshold < MIN_TM_THRESHOLD
        {
            return Err(Error::UnsupportedCapability(format!(
                "stability options require a finite tolerance in (0, {MAX_STABILITY_TOLERANCE:e}] and a finite negative TPD threshold in [{MIN_TM_THRESHOLD:e}, 0)"
            )));
        }
        if self.max_iterations == 0 {
            return Err(Error::NonConvergence(
                "TPD trial iteration limit is zero".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrialInitialization {
    /// Trial composition carried over from a preceding cubic PH or PS sample.
    PreviousSample,
    /// W_i = z_i K_i with Wilson K.
    WilsonVapor,
    /// W_i = z_i / K_i with Wilson K.
    WilsonLiquid,
    /// Near-pure trial of this component index (model order).
    PureComponent(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrialOutcome {
    /// Nontrivial stationary point.
    Converged,
    /// Converged to the feed composition (no information).
    TrivialSolution,
    /// Limit reached after a TPD below the threshold was found: instability is shown,
    /// but the stationary point was not located.
    IterationLimitAfterNegativeTpd,
    /// Limit reached without a TPD below the threshold: inconclusive. The assessment
    /// returns `NonConvergence` unless another trial proved instability.
    IterationLimitInconclusive,
    /// Stopped once the iterate came within 1e-6 (mole fraction) of the nontrivial
    /// stationary point already located by the trial at this index of `trials`; it
    /// carries no new information and is not used to initialise a split.
    DuplicateOf(usize),
}

impl TrialOutcome {
    /// True for a trial whose composition is a usable nontrivial stationary point
    /// (or a negative-TPD iterate) for classifying the feed and initialising a split.
    pub fn locates_stationary_point(self) -> bool {
        matches!(self, Self::Converged | Self::IterationLimitAfterNegativeTpd)
    }
}

#[derive(Debug, Clone)]
pub struct TrialResult {
    pub initialization: TrialInitialization,
    pub outcome: TrialOutcome,
    /// Modified TPD tm = 1 + Σ W_i (ln W_i + ln φ_i(w) − ln z_i − ln φ_i(z) − 1).
    pub tangent_plane_distance: f64,
    /// Normalized trial composition w = W / ΣW in model order (zeros for inactive).
    pub composition: Vec<f64>,
    pub compressibility: f64,
    pub iterations: usize,
}

#[derive(Debug, Clone)]
pub struct StabilityAssessment {
    /// True when no trial produced tm below the threshold. Finite trials only.
    pub stable_in_trials: bool,
    /// Minimum-Gibbs root of the tested composition.
    pub feed_compressibility: f64,
    pub trials: Vec<TrialResult>,
    pub options: StabilityOptions,
}

impl StabilityAssessment {
    /// Trial with the lowest TPD, if any trial ran.
    pub fn most_negative(&self) -> Option<&TrialResult> {
        self.trials.iter().min_by(|a, b| {
            a.tangent_plane_distance
                .total_cmp(&b.tangent_plane_distance)
        })
    }
}

/// Wilson K_i = (Pc_i/p) exp(5.373 (1+ω_i)(1 − Tc_i/T)) in model order.
pub fn wilson_k(model: &CubicModel, temperature: Temperature, pressure: Pressure) -> Vec<f64> {
    model
        .components()
        .iter()
        .map(|c| {
            c.critical_pressure() / pressure.value()
                * (5.373
                    * (1.0 + c.acentric_factor())
                    * (1.0 - c.critical_temperature() / temperature.value()))
                .exp()
        })
        .collect()
}

/// Assess the stability of the model's composition at T and p. Each trial is a
/// successive-substitution search for a TPD stationary point using the minimum-Gibbs
/// root at the trial composition. Trial set: Wilson vapor-like, Wilson liquid-like
/// and (optionally) one near-pure trial per active component.
///
/// The first trial that proves instability (tm below the threshold) ends the
/// assessment; later trials are not run. A trial that exhausts its iteration limit
/// without a negative TPD is inconclusive: the assessment returns `NonConvergence`
/// only when no trial proved instability.
pub fn assess_stability(
    model: &CubicModel,
    temperature: Temperature,
    pressure: Pressure,
    options: StabilityOptions,
) -> Result<StabilityAssessment, Error> {
    options.validate()?;
    assess_stability_impl(model, temperature, pressure, options)
}

pub(crate) fn assess_stability_impl<M: EquilibriumModel>(
    model: &M,
    temperature: Temperature,
    pressure: Pressure,
    options: StabilityOptions,
) -> Result<StabilityAssessment, Error> {
    assess_stability_seeded(model, temperature, pressure, options, None)
}

pub(crate) fn assess_stability_seeded<M: EquilibriumModel>(
    model: &M,
    temperature: Temperature,
    pressure: Pressure,
    options: StabilityOptions,
    seed: Option<&[f64]>,
) -> Result<StabilityAssessment, Error> {
    let z = model.fractions();
    let active: Vec<usize> = (0..z.len()).filter(|i| z[*i] > 0.0).collect();
    let feed = model.ln_fugacity(temperature, pressure, RootSelection::MinimumGibbs)?;
    let mut assessment = StabilityAssessment {
        stable_in_trials: true,
        feed_compressibility: feed.compressibility,
        trials: Vec::new(),
        options,
    };
    // A single active component has only the trivial stationary point once the
    // minimum-Gibbs root is selected.
    if active.len() < 2 {
        return Ok(assessment);
    }
    let d: Vec<f64> = active
        .iter()
        .map(|&i| z[i].ln() + feed.ln_fugacity_coefficients[i])
        .collect();
    // Test the preceding composition once. Negative TPD is already sufficient
    // evidence and the split also has a warm start. A seed that cannot prove
    // instability must not participate in deduplication of the regular starts.
    if let Some(seed) = seed
        && let Ok(trial) = run_trial(
            model,
            temperature,
            pressure,
            &active,
            z,
            &d,
            TrialInitialization::PreviousSample,
            &active.iter().map(|&i| seed[i]).collect::<Vec<_>>(),
            StabilityOptions {
                max_iterations: 1,
                ..options
            },
            &mut |_| None,
        )
        && trial.tangent_plane_distance < options.tm_threshold
        && trial.outcome.locates_stationary_point()
    {
        assessment.stable_in_trials = false;
        assessment.trials.push(trial);
        return Ok(assessment);
    }
    let k = model.wilson_values(temperature, pressure);
    let mut starts = vec![
        (
            TrialInitialization::WilsonVapor,
            active.iter().map(|&i| z[i] * k[i]).collect::<Vec<_>>(),
        ),
        (
            TrialInitialization::WilsonLiquid,
            active.iter().map(|&i| z[i] / k[i]).collect(),
        ),
    ];
    if options.pure_component_trials {
        for (position, &j) in active.iter().enumerate() {
            let others = (active.len() - 1) as f64;
            starts.push((
                TrialInitialization::PureComponent(j),
                (0..active.len())
                    .map(|p| {
                        if p == position {
                            1.0 - 1e-3
                        } else {
                            1e-3 / others
                        }
                    })
                    .collect(),
            ));
        }
    }
    let unstable = ordered_trials(
        starts.len(),
        &mut assessment.trials,
        |i, duplicate| {
            let (initialization, w0) = &starts[i];
            run_trial(
                model,
                temperature,
                pressure,
                &active,
                z,
                &d,
                *initialization,
                w0,
                options,
                duplicate,
            )
        },
        |earlier, point| {
            earlier.iter().position(|t| {
                t.outcome == TrialOutcome::Converged
                    && active.iter().all(|&i| {
                        (t.composition[i] - point.composition[i]).abs() <= DUPLICATE_DISTANCE
                    })
            })
        },
        |point, index| point.outcome = TrialOutcome::DuplicateOf(index),
        |trial| {
            trial.tangent_plane_distance < options.tm_threshold
                && trial.outcome.locates_stationary_point()
        },
    )?;
    if unstable {
        assessment.stable_in_trials = false;
        return Ok(assessment);
    }
    if let Some(slow) = assessment
        .trials
        .iter()
        .find(|t| t.outcome == TrialOutcome::IterationLimitInconclusive)
    {
        return Err(Error::NonConvergence(format!(
            "TPD trial {:?} exhausted {} iterations without a negative TPD; stability undetermined",
            slow.initialization, options.max_iterations
        )));
    }
    Ok(assessment)
}

/// Evaluate starts independently, then apply any cross-trial duplicate check
/// to the same prefix of iterates that serial execution would have visited.
pub(crate) fn ordered_trials<T: Clone + Send>(
    starts: usize,
    trials: &mut Vec<T>,
    run: impl Fn(usize, &mut dyn FnMut(&T) -> Option<usize>) -> Result<T, Error> + Sync,
    duplicate: impl Fn(&[T], &T) -> Option<usize>,
    mark_duplicate: impl Fn(&mut T, usize),
    should_stop: impl Fn(&T) -> bool,
) -> Result<bool, Error> {
    let append = |trials: &mut Vec<T>, trial: T| {
        let stop = should_stop(&trial);
        trials.push(trial);
        stop
    };
    if parallel::threads() == 1 || starts <= 1 {
        for i in 0..starts {
            let trial = run(i, &mut |point| duplicate(trials, point))?;
            if append(trials, trial) {
                return Ok(true);
            }
        }
        return Ok(false);
    }
    let evaluate = |i| {
        let mut candidates = Vec::new();
        let (trial, work) = measure_work(|| {
            run(i, &mut |point| {
                candidates.push((point.clone(), work_so_far()));
                None
            })
        });
        (trial, work, candidates)
    };
    let stopped = parallel::ordered(starts, evaluate, |_, (trial, work, candidates)| {
        let earlier_duplicate = candidates.into_iter().find_map(|(mut point, work)| {
            let index = duplicate(trials, &point)?;
            mark_duplicate(&mut point, index);
            Some((Ok(point), work))
        });
        let (trial, work) = earlier_duplicate.unwrap_or((trial, work));
        add_work(work);
        match trial {
            Ok(trial) => {
                if append(trials, trial) {
                    ControlFlow::Break(Ok(true))
                } else {
                    ControlFlow::Continue(())
                }
            }
            Err(error) => ControlFlow::Break(Err(error)),
        }
    });
    match stopped {
        ControlFlow::Break(result) => result,
        ControlFlow::Continue(()) => Ok(false),
    }
}

/// Mole-fraction distance below which a trial iterate is taken to have reached an
/// earlier trial's stationary point (same scale as the trivial-solution test).
const DUPLICATE_DISTANCE: f64 = 1e-6;

pub(crate) struct TpdPoint<T> {
    pub(crate) composition: Vec<f64>,
    pub(crate) tm: f64,
    pub(crate) change: f64,
    pub(crate) next: Vec<f64>,
    pub(crate) extra: T,
}

pub(crate) fn tpd_point<T>(
    ln_w: &[f64],
    active: &[usize],
    reference: &[f64],
    composition: impl FnOnce(&[f64], f64) -> Vec<f64>,
    coefficients: impl FnOnce(&[f64]) -> Result<(Vec<f64>, T), Error>,
) -> Result<TpdPoint<T>, Error> {
    // Include rejected extrapolation evaluations. Accepted evaluations are reused
    // by the next trial iteration, so count them only here.
    thermo_types::performance::Work::TpdIteration.record();
    let big_w: Vec<f64> = ln_w.iter().map(|l| l.exp()).collect();
    let total: f64 = big_w.iter().sum();
    if !total.is_finite() || total <= 0.0 {
        return Err(Error::NumericalFailure(
            "TPD trial amounts left the representable range".into(),
        ));
    }
    let composition = composition(&big_w, total);
    let (phi, extra) = coefficients(&composition)?;
    let mut tm = 1.0;
    let mut change: f64 = 0.0;
    let mut next = Vec::with_capacity(active.len());
    for (q, &i) in active.iter().enumerate() {
        tm += big_w[q] * (ln_w[q] + phi[i] - reference[q] - 1.0);
        let value = reference[q] - phi[i];
        change = change.max((value - ln_w[q]).abs());
        next.push(value);
    }
    if !tm.is_finite() {
        return Err(Error::NumericalFailure("nonfinite TPD".into()));
    }
    Ok(TpdPoint {
        composition,
        tm,
        change,
        next,
        extra,
    })
}

/// Keep three consecutive substitution iterates for every fifth step. A rejected
/// extrapolation leaves the ordinary substitution intact. Keep an accepted
/// point's evaluation for the next iteration.
pub(crate) struct TpdAcceleration<T> {
    history: Vec<Vec<f64>>,
    accepted: Option<TpdPoint<T>>,
}

impl<T> TpdAcceleration<T> {
    pub(crate) fn new() -> Self {
        Self {
            history: Vec::new(),
            accepted: None,
        }
    }

    pub(crate) fn point(
        &mut self,
        ln_w: &[f64],
        evaluate: &impl Fn(&[f64]) -> Result<TpdPoint<T>, Error>,
    ) -> Result<TpdPoint<T>, Error> {
        self.accepted.take().map_or_else(|| evaluate(ln_w), Ok)
    }

    pub(crate) fn newton(
        &mut self,
        ln_w: &[f64],
        active: &[usize],
        point: &TpdPoint<T>,
        derivatives: impl FnOnce() -> Option<Vec<Vec<f64>>>,
        evaluate: &impl Fn(&[f64]) -> Result<TpdPoint<T>, Error>,
    ) -> Option<Vec<f64>> {
        // Use the local model near a stationary point. The original descent
        // iteration continues if the Newton trial is outside its local basin.
        if point.change > 0.1 {
            return None;
        }
        let phi = derivatives()?;
        let jacobian = active
            .iter()
            .map(|&i| {
                active
                    .iter()
                    .map(|&j| f64::from(i == j) + phi[i][j] * point.composition[j])
                    .collect()
            })
            .collect();
        let residual: Vec<_> = ln_w
            .iter()
            .zip(&point.next)
            .map(|(w, next)| w - next)
            .collect();
        let step = crate::flash::linear_step(jacobian, &residual)?;
        if step.iter().any(|d| d.abs() > 0.2) {
            return None;
        }
        let candidate: Vec<_> = ln_w.iter().zip(step).map(|(w, d)| w + d).collect();
        let trial = evaluate(&candidate).ok()?;
        if trial.tm <= point.tm && trial.change < 0.5 * point.change {
            self.history.clear();
            self.accepted = Some(trial);
            return Some(candidate);
        }
        None
    }

    pub(crate) fn advance(
        &mut self,
        iteration: usize,
        limit: usize,
        next: Vec<f64>,
        tm: f64,
        evaluate: &impl Fn(&[f64]) -> Result<TpdPoint<T>, Error>,
    ) -> Vec<f64> {
        if iteration >= limit || !matches!(iteration % 5, 0 | 3 | 4) {
            return next;
        }
        self.history.push(next.clone());
        if iteration.is_multiple_of(5) {
            let extrapolated = dominant_eigenvalue_step(&self.history);
            self.history.clear();
            if let Some(candidate) = extrapolated
                && let Ok(point) = evaluate(&candidate)
                && point.tm <= tm
            {
                self.accepted = Some(point);
                return candidate;
            }
        }
        next
    }
}

#[allow(clippy::too_many_arguments)]
fn run_trial<M: EquilibriumModel>(
    model: &M,
    temperature: Temperature,
    pressure: Pressure,
    active: &[usize],
    z: &[f64],
    d: &[f64],
    initialization: TrialInitialization,
    w0: &[f64],
    options: StabilityOptions,
    duplicate: &mut dyn FnMut(&TrialResult) -> Option<usize>,
) -> Result<TrialResult, Error> {
    thermo_types::performance::Work::TpdTrial.record();
    let n = z.len();
    let mut ln_w: Vec<f64> = w0.iter().map(|w| w.ln()).collect();
    let mut best: Option<(f64, Vec<f64>, f64)> = None;
    let evaluate = |ln_w: &[f64]| {
        tpd_point(
            ln_w,
            active,
            d,
            |big, total| normalized(model_fractions_of(active, big, total, n)),
            |w| {
                let fug = model.with_fractions(w)?.ln_fugacity(
                    temperature,
                    pressure,
                    RootSelection::MinimumGibbs,
                )?;
                Ok((
                    fug.ln_fugacity_coefficients,
                    (fug.compressibility, fug.molar_volume),
                ))
            },
        )
    };
    let mut acceleration = TpdAcceleration::new();
    for iteration in 1..=options.max_iterations {
        let point = acceleration.point(&ln_w, &evaluate)?;
        let w = &point.composition;
        let (tm, change, (compressibility, volume)) = (point.tm, point.change, point.extra);
        if best.as_ref().is_none_or(|(b, _, _)| tm < *b) {
            best = Some((tm, w.clone(), compressibility));
        }
        let trivial = active.iter().all(|&i| (w[i] - z[i]).abs() <= 1e-6);
        if !trivial && change <= DUPLICATE_DISTANCE {
            let mut candidate = TrialResult {
                initialization,
                outcome: TrialOutcome::Converged,
                tangent_plane_distance: tm,
                composition: w.clone(),
                compressibility,
                iterations: iteration,
            };
            if let Some(index) = duplicate(&candidate) {
                candidate.outcome = TrialOutcome::DuplicateOf(index);
                return Ok(candidate);
            }
        }
        if change <= options.tolerance || (trivial && change <= 1e-8) {
            return Ok(TrialResult {
                initialization,
                outcome: if trivial {
                    TrialOutcome::TrivialSolution
                } else {
                    TrialOutcome::Converged
                },
                tangent_plane_distance: tm,
                composition: point.composition,
                compressibility,
                iterations: iteration,
            });
        }
        if iteration < options.max_iterations
            && iteration.is_multiple_of(5)
            && let Some(candidate) = acceleration.newton(
                &ln_w,
                active,
                &point,
                || {
                    model
                        .ln_fugacity_composition_derivatives(w, temperature, pressure, volume)
                        .ok()
                        .flatten()
                },
                &evaluate,
            )
        {
            ln_w = candidate;
        } else {
            ln_w =
                acceleration.advance(iteration, options.max_iterations, point.next, tm, &evaluate);
        }
    }
    let Some((tm, composition, compressibility)) = best else {
        return Err(Error::NonConvergence(format!(
            "TPD trial {initialization:?} has a zero iteration limit; stability undetermined"
        )));
    };
    Ok(TrialResult {
        initialization,
        outcome: if tm < options.tm_threshold {
            TrialOutcome::IterationLimitAfterNegativeTpd
        } else {
            TrialOutcome::IterationLimitInconclusive
        },
        tangent_plane_distance: tm,
        composition,
        compressibility,
        iterations: options.max_iterations,
    })
}

pub(crate) fn model_fractions_of(
    active: &[usize],
    big_w: &[f64],
    total: f64,
    n: usize,
) -> Vec<f64> {
    let mut w = vec![0.0; n];
    for (p, &i) in active.iter().enumerate() {
        w[i] = big_w[p] / total;
    }
    w
}

/// Remove last-bit roundoff so the model's unit-sum check applies to exact input.
pub(crate) fn normalized(mut x: Vec<f64>) -> Vec<f64> {
    let sum: f64 = x.iter().sum();
    x.iter_mut().for_each(|v| *v /= sum);
    x
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speculative_trial_error_after_a_duplicate_keeps_the_serial_checkpoint() {
        use thermo_types::performance::Work;

        let run = |threads| {
            parallel::with_threads(threads, || {
                measure_work(|| {
                    let mut trials = Vec::new();
                    let result = ordered_trials(
                        4,
                        &mut trials,
                        |i, duplicate| {
                            Work::TpdTrial.record();
                            Work::TpdIteration.record();
                            if let Some(index) = duplicate(&i) {
                                return Ok(index);
                            }
                            Work::TpdIteration.record();
                            if i > 0 {
                                Err(Error::NumericalFailure(format!("trial {i}")))
                            } else {
                                Ok(i)
                            }
                        },
                        |earlier, &point| (point == 1 && earlier == [0]).then_some(0),
                        |point, index| *point = index,
                        |_| false,
                    );
                    (trials, result.unwrap_err().to_string())
                })
            })
        };
        let ((trials, error), work) = run(1);
        assert_eq!(trials, [0, 0]);
        assert!(error.ends_with("trial 2"));
        assert_eq!(work.tpd_iterations, 5);
        assert_eq!(((trials, error), work), run(4));
    }

    #[test]
    fn tpd_newton_rejects_an_uphill_trial() {
        let point = TpdPoint {
            composition: vec![0.4, 0.6],
            tm: -0.1,
            change: 0.01,
            next: vec![0.01, 0.0],
            extra: (),
        };
        let uphill = |_: &[f64]| {
            Ok(TpdPoint {
                composition: vec![0.4, 0.6],
                tm: -0.09,
                change: 0.0,
                next: vec![0.0, 0.0],
                extra: (),
            })
        };
        let mut acceleration = TpdAcceleration::new();
        let result = acceleration.newton(
            &[0.0, 0.0],
            &[0, 1],
            &point,
            || Some(vec![vec![0.0; 2]; 2]),
            &uphill,
        );
        assert!(result.is_none());
        assert_eq!(
            acceleration.advance(5, 10, point.next, point.tm, &uphill),
            [0.01, 0.0]
        );
    }

    #[test]
    fn tpd_extrapolation_only_advances_downhill() {
        let candidate = |ln_w: &[f64]| {
            Ok(TpdPoint {
                composition: Vec::new(),
                tm: (ln_w[0] - 2.0).abs(),
                change: 0.0,
                next: Vec::new(),
                extra: (),
            })
        };
        for (tm, expected) in [(0.01, 2.0), (-0.01, 1.75)] {
            let mut step = TpdAcceleration::new();
            step.advance(3, 10, vec![1.0], tm, &candidate);
            step.advance(4, 10, vec![1.5], tm, &candidate);
            assert_eq!(step.advance(5, 10, vec![1.75], tm, &candidate), [expected]);
        }
    }
}
