//! Pressure/enthalpy flash with bracketed temperature and pure-fluid lever rule.
use crate::{
    FlashOptions, FlashPhase, MultiphaseOptions, PR_CRITICAL_VOLUME_OVER_COVOLUME, PureSaturation,
    TpFlash,
    flash::{
        ADDITIONAL_PHASE, SplitStability, TpFlashSeed, check_phase_stability, tp_flash_seeded,
    },
    vlle_tp_flash,
};
use thermo_models::{CUBIC_TEMPERATURE_RANGE_K, CubicModel, RootSelection};
use thermo_types::{
    CalculationError as Error, Diagnostic, DiagnosticSeverity, Phase, Pressure, Temperature,
};

#[derive(Debug, Clone, Copy)]
pub struct PhFlashOptions {
    /// Explicit search interval in K, within the homogeneous 200..=600 K envelope.
    pub minimum_temperature_k: f64,
    pub maximum_temperature_k: f64,
    pub max_iterations: usize,
    /// |h - h_target| / max(|h_target|, 1 J/mol). Must be positive and <= 1e-6.
    pub energy_tolerance: f64,
    pub tp: FlashOptions,
}

impl Default for PhFlashOptions {
    fn default() -> Self {
        Self {
            minimum_temperature_k: CUBIC_TEMPERATURE_RANGE_K[0],
            maximum_temperature_k: CUBIC_TEMPERATURE_RANGE_K[1],
            max_iterations: 100,
            energy_tolerance: 1e-10,
            tp: FlashOptions::default(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct PhFlash {
    pub temperature_k: f64,
    pub pressure_pa: f64,
    /// J/mol of feed, on the model's caloric reference.
    pub target_enthalpy: f64,
    pub enthalpy: f64,
    /// (h - h_target) / max(|h_target|, 1 J/mol).
    pub scaled_energy_residual: f64,
    pub phases: Vec<FlashPhase>,
    /// Outer temperature iterations; pure saturation inversion counted separately.
    pub iterations: usize,
    /// TP evidence, absent only for a pure saturation lever-rule result.
    pub tp: Option<TpFlash>,
    pub pure_saturation: Option<PureSaturation>,
    pub diagnostics: Vec<Diagnostic>,
}

impl TpFlash {
    /// Phase-fraction-weighted molar enthalpy, J/mol of feed.
    pub fn enthalpy(&self) -> f64 {
        mixture_enthalpy(&self.phases)
    }
}

fn mixture_enthalpy(phases: &[FlashPhase]) -> f64 {
    phases
        .iter()
        .map(|ph| ph.phase_fraction * ph.state.enthalpy)
        .sum()
}

pub(crate) fn result(
    target: f64,
    phases: Vec<FlashPhase>,
    iterations: usize,
    tp: Option<TpFlash>,
    sat: Option<PureSaturation>,
) -> Result<PhFlash, Error> {
    let enthalpy = mixture_enthalpy(&phases);
    let scaled_energy_residual = (enthalpy - target) / target.abs().max(1.0);
    if !scaled_energy_residual.is_finite() {
        return Err(Error::NumericalFailure(
            "nonfinite PH energy residual".into(),
        ));
    }
    let state = &phases[0].state;
    let mut diagnostics = tp
        .as_ref()
        .map(|r| r.diagnostics.clone())
        .unwrap_or_default();
    diagnostics.push(Diagnostic {
        code: if sat.is_some() { "A5-PURE-SATURATION-LEVER-RULE" } else { "A5-BRACKETED-TP-ENERGY" }.into(),
        severity: DiagnosticSeverity::Information,
        message: format!("PH energy uses phase-weighted total EOS enthalpy on reference {}; scale max(|h_target|, 1 J/mol). Computational envelope only; no global stability proof or critical-region qualification.",state.caloric_reference.identifier),
    });
    Ok(PhFlash {
        temperature_k: state.temperature_k,
        pressure_pa: state.pressure_pa,
        target_enthalpy: target,
        enthalpy,
        scaled_energy_residual,
        phases,
        iterations,
        tp,
        pure_saturation: sat,
        diagnostics,
    })
}

/// PH equilibrium of a fixed feed composition. Safeguarded Illinois interpolation
/// narrows the temperature bracket without an initial temperature guess.
/// When a TP sample indicates a third phase, a VLLE enthalpy can bound the
/// search, but only a successful ordinary TP sample can satisfy the target.
/// Other TP or stability failures propagate.
/// The temperature bracket assumes a regular equilibrium enthalpy branch. Pure
/// coexistence is solved explicitly at saturation; near-critical coexistence
/// above 0.95 Tc is outside this implementation's supported domain.
pub fn ph_flash(
    model: &CubicModel,
    pressure: Pressure,
    target_enthalpy: f64,
    options: PhFlashOptions,
) -> Result<PhFlash, Error> {
    ph_flash_from(model, pressure, target_enthalpy, options, f64::NAN)
}

/// PH equilibrium with a starting temperature (K). Invalid hints
/// and failed local searches use the ordinary package bracket.
pub fn ph_flash_from(
    model: &CubicModel,
    pressure: Pressure,
    target_enthalpy: f64,
    options: PhFlashOptions,
    temperature_hint_k: f64,
) -> Result<PhFlash, Error> {
    if !target_enthalpy.is_finite() {
        return Err(thermo_types::InputError::NonFinite("target enthalpy").into());
    }
    // A single active component stored as 1 − ε must take the pure lever-rule path;
    // bisection alone cannot resolve the enthalpy jump at the saturation temperature.
    if let Some(canonical) = crate::saturation::canonical_single_component(model)? {
        return ph_flash_from(
            &canonical,
            pressure,
            target_enthalpy,
            options,
            temperature_hint_k,
        );
    }
    let lo = options.minimum_temperature_k;
    let hi = options.maximum_temperature_k;
    if !lo.is_finite()
        || !hi.is_finite()
        || lo < CUBIC_TEMPERATURE_RANGE_K[0]
        || hi > CUBIC_TEMPERATURE_RANGE_K[1]
        || lo >= hi
        || !options.energy_tolerance.is_finite()
        || options.energy_tolerance <= 0.0
        || options.energy_tolerance > 1e-6
    {
        let [t_lo, t_hi] = CUBIC_TEMPERATURE_RANGE_K;
        return Err(Error::UnsupportedCapability(format!(
            "PH requires ordered bounds within {t_lo}..={t_hi} K and energy tolerance in (0, 1e-6]"
        )));
    }
    if options.max_iterations == 0 {
        return Err(Error::NonConvergence(
            "PH temperature iteration limit is zero".into(),
        ));
    }
    let [minimum, maximum] = model.caloric_temperature_range();
    let lo = lo.max(minimum);
    let hi = hi.min(maximum);
    if lo >= hi {
        return Err(Error::OutsideValidityDomain(format!(
            "PH bounds do not overlap an ordered caloric interval within {minimum}..={maximum} K"
        )));
    }
    let bounds = [lo, hi];
    if (lo..=hi).contains(&temperature_hint_k)
        && crate::saturation::single_active_component(model.fractions()).is_none()
        && let Ok(result) = solve_ph(
            model,
            pressure,
            target_enthalpy,
            options,
            bounds,
            SplitStability::Defer,
            Some(temperature_hint_k),
        )
    {
        return Ok(result);
    }
    // On any failure of the shortcut, rebuild the bracket from full equilibrium
    // samples, using the ordinary TP starts and VLLE enthalpy where required.
    solve_ph(
        model,
        pressure,
        target_enthalpy,
        options,
        bounds,
        SplitStability::Defer,
        None,
    )
    .or_else(|_| {
        solve_ph(
            model,
            pressure,
            target_enthalpy,
            options,
            bounds,
            SplitStability::Check,
            None,
        )
    })
}

fn solve_ph(
    model: &CubicModel,
    pressure: Pressure,
    target_enthalpy: f64,
    options: PhFlashOptions,
    [mut lo, mut hi]: [f64; 2],
    split_stability: SplitStability,
    temperature_hint_k: Option<f64>,
) -> Result<PhFlash, Error> {
    let sample = |temperature,
                  seed: Option<&TpFlashSeed>,
                  stability|
     -> Result<(f64, Option<TpFlash>), Error> {
        let temperature = Temperature::new(temperature)?;
        match tp_flash_seeded(model, temperature, pressure, options.tp, seed, stability) {
            Ok(tp) => Ok((tp.enthalpy(), Some(tp))),
            Err(Error::UnsupportedCapability(message))
                if message == ADDITIONAL_PHASE && stability == SplitStability::Check =>
            {
                // Use the equilibrium enthalpy on the cold or hot side of a
                // multiphase region, without accepting that state as a PH result.
                let multiphase = vlle_tp_flash(
                    model,
                    temperature,
                    pressure,
                    MultiphaseOptions {
                        max_iterations: options.tp.max_iterations,
                        tolerance: options.tp.tolerance,
                        trial_max_iterations: options.tp.stability.max_iterations,
                        trial_tolerance: options.tp.stability.tolerance,
                        tm_threshold: options.tp.stability.tm_threshold,
                        newton: options.tp.acceleration && options.tp.newton,
                        ..MultiphaseOptions::default()
                    },
                )?;
                let enthalpy = multiphase
                    .phases
                    .iter()
                    .map(|phase| phase.phase_fraction * phase.state.enthalpy)
                    .sum();
                Ok((enthalpy, None))
            }
            Err(error) => Err(error),
        }
    };
    let accept = |tp: Option<TpFlash>, iteration| {
        let tp = tp.ok_or_else(|| Error::UnsupportedCapability(
            "PH target requires a multiphase state. Use vlle_ph (vlle_ph_flash in thermo-solvers).".into()
        ))?;
        result(
            target_enthalpy,
            tp.phases.clone(),
            iteration,
            Some(tp),
            None,
        )
    };
    use crate::caloric_bracket::{Bracket, from_hint_with_slope};
    let ((mut h_lo, low), (mut h_hi, high)) = if let Some(hint) = temperature_hint_k {
        let slope = |state: &(f64, Option<TpFlash>)| {
            let [phase] = state.1.as_ref()?.phases.as_slice() else {
                return None;
            };
            Some(phase.state.cp)
        };
        match from_hint_with_slope([lo, hi], hint, slope, |t| {
            let (h, flash) = sample(t, None, SplitStability::Check)?;
            Ok((h - target_enthalpy, (h, flash)))
        }) {
            Some(Bracket::Exact(point)) => return accept(point.state.1, 0),
            Some(Bracket::Between([low, high])) => {
                lo = low.temperature;
                hi = high.temperature;
                (low.state, high.state)
            }
            None => {
                return Err(Error::NonConvergence(
                    "PH hint did not bracket the target".into(),
                ));
            }
        }
    } else {
        // Validate pressure and the inner solver before the separate saturation path.
        (
            sample(lo, None, SplitStability::Check)?,
            sample(hi, None, SplitStability::Check)?,
        )
    };
    let mut seed = high.as_ref().and_then(TpFlashSeed::from_flash);
    if let Some(index) = crate::saturation::single_active_component(model.fractions()) {
        let top = hi.min(0.95 * model.components()[index].critical_temperature());
        if top >= lo
            && let Some(sat) = pure_coexistence_temperature(
                model,
                index,
                pressure,
                lo,
                top,
                options.max_iterations,
            )?
        {
            let t = Temperature::new(sat.temperature_k)?;
            let liquid = model.evaluate(t, pressure, RootSelection::SmallestVolume)?;
            let vapor = model.evaluate(t, pressure, RootSelection::LargestVolume)?;
            let latent_heat = vapor.enthalpy - liquid.enthalpy;
            if latent_heat <= 0.0 || !latent_heat.is_finite() {
                return Err(Error::NumericalFailure(
                    "PH pure coexistence has nonpositive latent heat".into(),
                ));
            }
            let beta = (target_enthalpy - liquid.enthalpy) / latent_heat;
            // Include endpoints only within the requested energy tolerance.
            let budget = options.energy_tolerance * target_enthalpy.abs().max(1.0);
            if target_enthalpy >= liquid.enthalpy - budget
                && target_enthalpy <= vapor.enthalpy + budget
            {
                let beta = beta.clamp(0.0, 1.0);
                let phases = vec![
                    FlashPhase {
                        phase: Phase::Vapor,
                        phase_fraction: beta,
                        composition: model.fractions().to_vec(),
                        state: vapor,
                    },
                    FlashPhase {
                        phase: Phase::Liquid,
                        phase_fraction: 1.0 - beta,
                        composition: model.fractions().to_vec(),
                        state: liquid,
                    },
                ];
                let r = result(target_enthalpy, phases, 0, None, Some(sat))?;
                if r.scaled_energy_residual.abs() > options.energy_tolerance {
                    return Err(Error::NonConvergence("PH pure lever rule cannot satisfy the requested energy tolerance at floating-point precision".into()));
                }
                return Ok(r);
            }
        }
    }
    if target_enthalpy < h_lo || target_enthalpy > h_hi {
        return Err(Error::OutsideValidityDomain(format!(
            "PH target {target_enthalpy} J/mol is outside endpoint enthalpies [{h_lo}, {h_hi}] J/mol at [{lo}, {hi}] K"
        )));
    }
    let scale = target_enthalpy.abs().max(1.0);
    let (f_lo, f_hi) = (
        (h_lo - target_enthalpy) / scale,
        (h_hi - target_enthalpy) / scale,
    );
    for (residual, endpoint) in [(f_lo, low), (f_hi, high)] {
        if residual.abs() <= options.energy_tolerance {
            return accept(endpoint, 0);
        }
    }
    let mut bracket = TemperatureBracket::new(lo, hi, f_lo, f_hi);
    for iteration in 1..=options.max_iterations {
        let Some(temperature) = bracket.next(iteration) else {
            return Err(Error::NonConvergence("PH temperature bracket collapsed without energy convergence; unresolved coexistence or ill-conditioned state".into()));
        };
        let trial_seed = if split_stability == SplitStability::Defer {
            seed.as_ref()
        } else {
            None
        };
        let (h, mut flash) = sample(temperature, trial_seed, split_stability)?;
        let residual = (h - target_enthalpy) / scale;
        let converged = residual.abs() <= options.energy_tolerance;
        let budget = options.energy_tolerance * scale;
        let outside_envelope = h < h_lo - budget || h > h_hi + budget;
        if split_stability == SplitStability::Defer && (converged || outside_envelope) {
            if let Some(tp) = flash.as_mut()
                && tp.phases.len() == 2
            {
                tp.phase_stability = check_phase_stability(
                    model,
                    Temperature::new(temperature)?,
                    pressure,
                    &tp.phases,
                    options.tp.stability,
                )?;
            }
            if outside_envelope {
                return Err(Error::NonConvergence(
                    "PH sample left the monotone enthalpy envelope".into(),
                ));
            }
        }
        if converged {
            return accept(flash, iteration);
        }
        if split_stability == SplitStability::Defer {
            seed = flash.as_ref().and_then(TpFlashSeed::from_flash);
        }
        if residual < 0.0 {
            h_lo = h;
        } else {
            h_hi = h;
        }
        bracket.update(temperature, residual);
    }
    Err(Error::NonConvergence(format!(
        "PH energy iteration exhausted {} iterations",
        options.max_iterations
    )))
}

/// Illinois weighting from gamma–phi PH, with the multiphase PH periodic
/// bisection safeguard. Interpolation weights are only used to propose a
/// temperature. Callers test convergence against the actual sampled residual.
pub(crate) struct TemperatureBracket {
    lo: f64,
    hi: f64,
    weighted_lo: f64,
    weighted_hi: f64,
    replaced_low: Option<bool>,
    previous_check_width: f64,
}

impl TemperatureBracket {
    pub(crate) fn new(lo: f64, hi: f64, residual_lo: f64, residual_hi: f64) -> Self {
        Self {
            lo,
            hi,
            weighted_lo: residual_lo,
            weighted_hi: residual_hi,
            replaced_low: None,
            previous_check_width: hi - lo,
        }
    }

    pub(crate) fn next(&mut self, iteration: usize) -> Option<f64> {
        let width = self.hi - self.lo;
        let secant = self.lo - self.weighted_lo / (self.weighted_hi - self.weighted_lo) * width;
        let mut bisect = !(self.lo < secant && secant < self.hi);
        if iteration.is_multiple_of(3) {
            bisect |= width > 0.5 * self.previous_check_width;
            self.previous_check_width = width;
        }
        let temperature = if bisect {
            self.lo + 0.5 * width
        } else {
            secant
        };
        (self.lo < temperature && temperature < self.hi).then_some(temperature)
    }

    pub(crate) fn update(&mut self, temperature: f64, residual: f64) {
        let replace_low = residual < 0.0;
        if replace_low {
            self.lo = temperature;
            self.weighted_lo = residual;
            if self.replaced_low == Some(true) {
                self.weighted_hi *= 0.5;
            }
        } else {
            self.hi = temperature;
            self.weighted_hi = residual;
            if self.replaced_low == Some(false) {
                self.weighted_lo *= 0.5;
            }
        }
        self.replaced_low = Some(replace_low);
    }
}

/// Below 0.95 Tc, a single root lies on the liquid or vapor side of the
/// critical volume. With three roots use the actual outer-root Gibbs difference.
/// This brackets coexistence without evaluating saturation pressures outside the
/// EOS pressure envelope (e.g. water at the 200 K lower temperature bound).
pub(crate) fn pure_coexistence_temperature(
    model: &CubicModel,
    index: usize,
    pressure: Pressure,
    mut lo: f64,
    mut hi: f64,
    max_iterations: usize,
) -> Result<Option<PureSaturation>, Error> {
    let sample = |t: f64| -> Result<(f64, Option<PureSaturation>), Error> {
        let temperature = Temperature::new(t)?;
        let l = model.ln_fugacity(temperature, pressure, RootSelection::SmallestVolume)?;
        let v = model.ln_fugacity(temperature, pressure, RootSelection::LargestVolume)?;
        if l.root_count < 3 {
            let sign = if l.molar_volume / model.covolume() < PR_CRITICAL_VOLUME_OVER_COVOLUME {
                -1.0
            } else {
                1.0
            };
            return Ok((sign, None));
        }
        let difference = l.ln_fugacity_coefficients[index] - v.ln_fugacity_coefficients[index];
        Ok((
            difference,
            Some(PureSaturation {
                temperature_k: t,
                pressure_pa: pressure.value(),
                liquid_compressibility: l.compressibility,
                vapor_compressibility: v.compressibility,
                liquid_molar_volume: l.molar_volume,
                vapor_molar_volume: v.molar_volume,
                ln_fugacity_coefficient: v.ln_fugacity_coefficients[index],
                fugacity_residual: difference.abs(),
                iterations: 0,
            }),
        ))
    };
    let (left, left_sat) = sample(lo)?;
    let (right, right_sat) = sample(hi)?;
    for sat in [left_sat, right_sat].into_iter().flatten() {
        if sat.fugacity_residual <= 1e-12 {
            return Ok(Some(sat));
        }
    }
    if left > 0.0 || right < 0.0 {
        return Ok(None);
    }
    for iteration in 1..=max_iterations {
        let mid = lo + (hi - lo) / 2.0;
        let (difference, sat) = sample(mid)?;
        if let Some(mut sat) = sat
            && difference.abs() <= 1e-12
        {
            sat.iterations = iteration;
            return Ok(Some(sat));
        }
        if difference < 0.0 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Err(Error::NonConvergence(
        "PH pure saturation temperature iteration exhausted".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use thermo_data::ComponentDatabase;
    use thermo_models::CubicVariant;
    use thermo_types::{ComponentId, Composition, CompositionBasis, NormalizationPolicy};

    fn model(feed: &[(&str, f64)], kij: Vec<Vec<f64>>) -> CubicModel {
        let composition = Composition::new(
            CompositionBasis::Mole,
            feed.iter()
                .map(|&(id, fraction)| (ComponentId::new(id).unwrap(), fraction))
                .collect(),
            NormalizationPolicy::RequireUnitSum,
        )
        .unwrap();
        CubicModel::new(
            &ComponentDatabase::embedded().unwrap(),
            &composition,
            CubicVariant::PengRobinson,
            kij,
            "PH regression interactions",
        )
        .unwrap()
    }

    #[test]
    fn deferred_stability_checks_the_accepted_two_phase_point() {
        // #243: the full cold endpoint must use VLLE, but the 300 K target
        // is on the two-phase branch.
        let model = model(
            &[
                ("nitrogen", 0.628421052631579),
                ("methanol", 0.003157894736842105),
                ("water", 0.3684210526315789),
            ],
            vec![vec![0.0; 3]; 3],
        );
        let pressure = Pressure::new(1e6).unwrap();
        let options = PhFlashOptions::default();
        let tp = crate::tp_flash(
            &model,
            Temperature::new(300.0).unwrap(),
            pressure,
            options.tp,
        )
        .unwrap();
        let ph = solve_ph(
            &model,
            pressure,
            tp.enthalpy(),
            options,
            [200.0, 600.0],
            SplitStability::Defer,
            None,
        )
        .unwrap();
        assert!(ph.iterations > 1);
        assert!((ph.temperature_k - 300.0).abs() <= 2e-7);
        assert!(ph.scaled_energy_residual.abs() <= options.energy_tolerance);
        let verified = ph.tp.unwrap().phase_stability;
        assert_eq!(verified.len(), 2);
        assert!(verified.iter().all(|phase| phase.stable_in_trials));

        // A provisional split near 225 K has a converged two-phase enthalpy,
        // but the accepted split's stability check finds a third phase.
        let cold = tp_flash_seeded(
            &model,
            Temperature::new(225.0).unwrap(),
            pressure,
            options.tp,
            None,
            SplitStability::Defer,
        )
        .unwrap();
        assert_eq!(cold.phases.len(), 2);
        assert!(cold.phase_stability.is_empty());
        let metastable_target = cold.enthalpy();
        assert!(matches!(
            solve_ph(&model, pressure, metastable_target, options, [200.0, 600.0], SplitStability::Defer, None),
            Err(Error::UnsupportedCapability(message)) if message == ADDITIONAL_PHASE
        ));
        let regular_error = ph_flash(&model, pressure, metastable_target, options).unwrap_err();
        assert!(matches!(
            &regular_error,
            Error::UnsupportedCapability(message) if message.contains("vlle_ph")
        ));
        assert_eq!(
            ph_flash_from(&model, pressure, metastable_target, options, 225.0)
                .unwrap_err()
                .to_string(),
            regular_error.to_string()
        );
    }

    #[test]
    fn propane_water_invariant_retries_the_full_ph_bracket() {
        // #240: the target is inside the three-phase invariant enthalpy step.
        let model = model(
            &[("propane", 0.9957), ("water", 0.0043)],
            vec![vec![0.0, 0.5], vec![0.5, 0.0]],
        );
        let pressure = Pressure::new(2e6).unwrap();
        let options = PhFlashOptions::default();
        let target = -6795.525837714403;
        let lo = options
            .minimum_temperature_k
            .max(model.caloric_temperature_range()[0]);
        let hi = options
            .maximum_temperature_k
            .min(model.caloric_temperature_range()[1]);
        let fast = solve_ph(
            &model,
            pressure,
            target,
            options,
            [lo, hi],
            SplitStability::Defer,
            None,
        );
        let full = solve_ph(
            &model,
            pressure,
            target,
            options,
            [lo, hi],
            SplitStability::Check,
            None,
        );
        assert!(fast.is_err());
        assert_eq!(
            ph_flash(&model, pressure, target, options)
                .unwrap_err()
                .to_string(),
            full.unwrap_err().to_string()
        );
    }

    #[test]
    fn temperature_bracket_bisects_when_interpolation_stalls() {
        let mut bracket = TemperatureBracket::new(200.0, 600.0, -1e-18, 1.0);
        assert_eq!(bracket.next(1), Some(400.0));

        bracket = TemperatureBracket::new(200.0, 600.0, -0.01, 1.0);
        for iteration in 1..=2 {
            let t = bracket.next(iteration).unwrap();
            assert!(t < 210.0);
            bracket.update(t, -0.01);
        }
        let low = bracket.lo;
        assert_eq!(bracket.next(3), Some(low + 0.5 * (600.0 - low)));

        bracket = TemperatureBracket::new(low, low.next_up(), -1.0, 1.0);
        assert_eq!(bracket.next(1), None);
    }
}
