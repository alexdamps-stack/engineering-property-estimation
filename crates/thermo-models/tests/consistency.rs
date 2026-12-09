use proptest::prelude::*;
use thermo_data::ComponentDatabase;
use thermo_models::*;
use thermo_types::{
    CalculationError, ComponentId, Composition, CompositionBasis, MOLAR_GAS_CONSTANT as R,
    NormalizationPolicy, Pressure, Temperature,
};

fn mixture(ids: &[&str], x: &[f64], variant: CubicVariant) -> CubicModel {
    let c = Composition::new(
        CompositionBasis::Mole,
        ids.iter()
            .zip(x)
            .map(|(id, x)| (ComponentId::new(*id).unwrap(), *x))
            .collect(),
        NormalizationPolicy::Normalize,
    )
    .unwrap();
    CubicModel::new(
        &ComponentDatabase::embedded().unwrap(),
        &c,
        variant,
        vec![vec![0.0; ids.len()]; ids.len()],
        "explicit synthetic zero kij",
    )
    .unwrap()
}
fn eval(m: &CubicModel, t: f64, p: f64) -> HomogeneousState {
    m.evaluate(
        Temperature::new(t).unwrap(),
        Pressure::new(p).unwrap(),
        RootSelection::LargestVolume,
    )
    .unwrap()
}
fn close(a: f64, b: f64, atol: f64, rtol: f64) {
    assert!(
        a.is_finite() && b.is_finite() && (a - b).abs() <= atol + rtol * b.abs(),
        "{a:e} != {b:e}, delta={:e}",
        (a - b).abs()
    );
}

#[test]
fn cubic_phase_derivatives_follow_the_selected_root() {
    let ids = ["ethane", "propane", "carbon-dioxide"];
    let db = ComponentDatabase::embedded().unwrap();
    for variant in [
        CubicVariant::PengRobinson,
        CubicVariant::PengRobinsonBostonMathias,
        CubicVariant::SoaveRedlichKwong,
    ] {
        for (x, t, p, split_roots) in [
            ([0.35, 0.4, 0.25], 280.0, 0.9e6, true),
            ([0.12, 0.5, 0.38], 420.0, 2.0e6, false),
            ([2e-5, 0.99995, 3e-5], 370.0, 4.25e6, false),
            ([2e-5, 0.99995, 3e-5], 310.0, 1.15e6, true),
        ] {
            let composition = Composition::new(
                CompositionBasis::Mole,
                ids.iter()
                    .zip(x)
                    .map(|(&id, f)| (ComponentId::new(id).unwrap(), f))
                    .collect(),
                NormalizationPolicy::RequireUnitSum,
            )
            .unwrap();
            let m = CubicModel::new(
                &db,
                &composition,
                variant,
                vec![
                    vec![0.0, 0.02, -0.02],
                    vec![0.02, 0.0, 0.01],
                    vec![-0.02, 0.01, 0.0],
                ],
                "synthetic symmetric interactions",
            )
            .unwrap();
            let (temperature, pressure) = (Temperature::new(t).unwrap(), Pressure::new(p).unwrap());
            for root in [RootSelection::SmallestVolume, RootSelection::LargestVolume] {
                let base = m.ln_fugacity(temperature, pressure, root).unwrap();
                if split_roots {
                    assert_eq!(base.root_count, 3, "{variant:?} at {t} K and {p} Pa");
                }
                let derivatives = m
                    .phase_composition_derivatives(temperature, pressure, root)
                    .unwrap();
                let at_volume = m
                    .ln_fugacity_composition_derivatives_at_volume(
                        temperature,
                        pressure,
                        base.molar_volume,
                    )
                    .unwrap();
                assert_eq!(derivatives.ln_fugacity, at_volume);
                let slopes = m
                    .ln_fugacity_temperature_derivatives(temperature, pressure, root)
                    .unwrap();
                let at = |t| {
                    m.ln_fugacity(Temperature::new(t).unwrap(), pressure, root)
                        .unwrap()
                        .ln_fugacity_coefficients
                };
                let dt = 1e-4;
                let (above, below) = (at(t + dt), at(t - dt));
                for (i, slope) in slopes.iter().enumerate() {
                    close(*slope, (above[i] - below[i]) / (2.0 * dt), 3e-9, 2e-6);
                }
                let h = 2e-6;
                for j in 0..x.len() {
                    let shift = |delta| {
                        let fractions: Vec<_> = x
                            .iter()
                            .enumerate()
                            .map(|(i, x)| x + delta * (f64::from(i == j) - x))
                            .collect();
                        m.with_fractions(&fractions)
                            .unwrap()
                            .evaluate(temperature, pressure, root)
                            .unwrap()
                    };
                    let (above, below) = (shift(h), shift(-h));
                    for (i, row) in derivatives.ln_fugacity.iter().enumerate() {
                        close(
                            row[j],
                            (above.ln_fugacity_coefficients[i] - below.ln_fugacity_coefficients[i])
                                / (2.0 * h),
                            1e-7,
                            2e-6,
                        );
                    }
                    close(
                        derivatives.enthalpy[j],
                        (above.enthalpy - below.enthalpy) / (2.0 * h),
                        2e-4,
                        2e-6,
                    );
                }
            }
        }
    }
}

#[test]
fn derivatives_and_thermodynamic_identities_on_reference_grid() {
    for variant in [
        CubicVariant::PengRobinson,
        CubicVariant::PengRobinsonBostonMathias,
    ] {
        for (ids, x) in [
            (vec!["methane", "propane"], vec![0.5, 0.5]),
            (
                vec!["methane", "ethane", "propane", "nitrogen", "carbon-dioxide"],
                vec![0.88, 0.06, 0.03, 0.02, 0.01],
            ),
        ] {
            let m = mixture(&ids, &x, variant);
            for t in [320., 360., 400.] {
                for p in [1e5, 1e6, 5e6] {
                    let s = eval(&m, t, p);
                    let v = s.molar_volume;
                    // Independent of the closed forms in `evaluate`: finite differences
                    // at constant V use the volumetric EOS to find p(T±dT, V).
                    let pressure = |temp: f64, vol: f64| {
                        m.pressure_derivatives(Temperature::new(temp).unwrap(), vol)
                            .unwrap()
                            .0
                    };
                    let (dt, dv) = (1e-3, v * 1e-6);
                    let pt_fd = (pressure(t + dt, v) - pressure(t - dt, v)) / (2. * dt);
                    let pv_fd = (pressure(t, v + dv) - pressure(t, v - dv)) / (2. * dv);
                    close(s.dp_dt, pt_fd, 1e-6, 1e-7);
                    close(s.dp_dv, pv_fd, 1e-3, 1e-7);
                    let at_volume = |temp: f64| {
                        let state = eval(&m, temp, pressure(temp, v));
                        close(state.molar_volume, v, 0., 1e-9);
                        state
                    };
                    let (up, down) = (at_volume(t + dt), at_volume(t - dt));
                    let cv_fd = (up.internal_energy - down.internal_energy) / (2. * dt);
                    close(s.cv, cv_fd, 1e-5, 1e-7);
                    close(s.cp - s.cv, -t * pt_fd * pt_fd / pv_fd, 1e-5, 1e-6);
                    let g: f64 = s
                        .ln_fugacity_coefficients
                        .iter()
                        .zip(&x)
                        .map(|(l, x)| l * x)
                        .sum();
                    close(
                        g,
                        (s.residual_enthalpy - t * s.residual_entropy) / (R * t),
                        1e-11,
                        1e-10,
                    );
                    for dt in [0.01, 0.003] {
                        let plus = eval(&m, t + dt, p);
                        let minus = eval(&m, t - dt, p);
                        close(
                            (plus.enthalpy - minus.enthalpy) / (2. * dt),
                            s.cp,
                            2e-6,
                            2e-7,
                        );
                        let dp = p * 1e-5;
                        let sp = eval(&m, t, p + dp);
                        let sm = eval(&m, t, p - dp);
                        close(
                            (sp.entropy - sm.entropy) / (2. * dp),
                            -(plus.molar_volume - minus.molar_volume) / (2. * dt),
                            1e-10,
                            1e-6,
                        );
                    }
                    // Numerical amount derivatives at fixed T,p: symmetry and Gibbs-Duhem.
                    for step in [1e-4, 3e-5] {
                        let mut jac = vec![vec![0.; x.len()]; x.len()];
                        for j in 0..x.len() {
                            let mut xp = x.clone();
                            let mut xm = x.clone();
                            xp[j] += step;
                            xm[j] -= step;
                            let plus = eval(&mixture(&ids, &xp, variant), t, p);
                            let minus = eval(&mixture(&ids, &xm, variant), t, p);
                            for (i, row) in jac.iter_mut().enumerate() {
                                row[j] = (plus.ln_fugacity_coefficients[i]
                                    - minus.ln_fugacity_coefficients[i])
                                    / (2. * step);
                            }
                        }
                        for j in 0..x.len() {
                            close(
                                jac.iter().zip(&x).map(|(row, x)| row[j] * x).sum(),
                                0.,
                                2e-7,
                                0.,
                            );
                            for (i, row) in jac.iter().enumerate() {
                                close(row[j], jac[j][i], 2e-7, 1e-6);
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn exact_factors_satisfy_all_pure_critical_constraints() {
    let db = ComponentDatabase::embedded().unwrap();
    // The mechanical derivatives are defined on 100..=1000 K; hydrogen's
    // critical point (33 K) lies below it and is refused there by design.
    for c in db
        .components()
        .iter()
        .filter(|c| (100.0..=1000.0).contains(&c.critical_temperature()))
    {
        for variant in [
            CubicVariant::PengRobinson,
            CubicVariant::PengRobinsonBostonMathias,
        ] {
            let model = mixture(&[c.id()], &[1.0], variant);
            let tc = c.critical_temperature();
            let pc = c.critical_pressure();
            let vc = 0.307_401_308_698_703_8 * R * tc / pc;
            let (p, first, second) = model
                .pressure_derivatives(Temperature::new(tc).unwrap(), vc)
                .unwrap();
            close(p, pc, 1e-6, 1e-12);
            close(first * vc / pc, 0.0, 1e-12, 0.0);
            close(second * vc * vc / pc, 0.0, 1e-11, 0.0);
        }
    }
}

#[test]
fn alpha_derivatives_and_bm_transition_are_explicit() {
    let db = ComponentDatabase::embedded().unwrap();
    for c in db.components() {
        let w = c.acentric_factor();
        let low = alpha_derivatives(CubicVariant::PengRobinsonBostonMathias, 1., w).unwrap();
        let high =
            alpha_derivatives(CubicVariant::PengRobinsonBostonMathias, 1. + 1e-10, w).unwrap();
        close(low.0, high.0, 1e-9, 1e-9);
        close(low.1, high.1, 1e-9, 1e-9);
        for variant in [
            CubicVariant::PengRobinson,
            CubicVariant::PengRobinsonBostonMathias,
        ] {
            for tr in [0.7, 0.99, 1.01, 1.5, 2.5] {
                let (a, d, d2) = alpha_derivatives(variant, tr, w).unwrap();
                for step in [1e-3, 3e-4] {
                    let plus = alpha_derivatives(variant, tr + step, w).unwrap();
                    let minus = alpha_derivatives(variant, tr - step, w).unwrap();
                    close((plus.0 - minus.0) / (2. * step), d, 2e-6, 2e-6);
                    close((plus.0 - 2. * a + minus.0) / (step * step), d2, 3e-6, 3e-6);
                }
            }
        }
    }
    let m = mixture(&["propane"], &[1.], CubicVariant::PengRobinsonBostonMathias);
    assert!(matches!(
        m.evaluate(
            Temperature::new(369.89).unwrap(),
            Pressure::new(1e5).unwrap(),
            RootSelection::LargestVolume
        ),
        Err(CalculationError::UnsupportedCapability(_))
    ));
}

#[test]
fn zero_trace_pure_limit_and_low_density() {
    for variant in [
        CubicVariant::PengRobinson,
        CubicVariant::PengRobinsonBostonMathias,
    ] {
        let pure = eval(&mixture(&["methane"], &[1.], variant), 400., 100.);
        let zero = eval(
            &mixture(&["methane", "propane"], &[1., 0.], variant),
            400.,
            100.,
        );
        let trace = eval(
            &mixture(&["methane", "propane"], &[1., 1e-14], variant),
            400.,
            100.,
        );
        close(zero.enthalpy, pure.enthalpy, 1e-10, 1e-12);
        close(trace.enthalpy, pure.enthalpy, 1e-8, 1e-12);
        close(pure.compressibility, 1., 2e-5, 0.);
        close(pure.ln_fugacity_coefficients[0], 0., 2e-5, 0.);
        assert_eq!(zero.ln_fugacity_coefficients.len(), 2);
    }
}

#[test]
fn invalid_missing_and_singular_requests_fail_explicitly() {
    let db = ComponentDatabase::embedded().unwrap();
    assert!(matches!(
        db.get("unknown"),
        Err(CalculationError::MissingParameter(_))
    ));
    let c = Composition::new(
        CompositionBasis::Mole,
        vec![(ComponentId::new("methane").unwrap(), 1.)],
        NormalizationPolicy::RequireUnitSum,
    )
    .unwrap();
    assert!(CubicModel::new(&db, &c, CubicVariant::PengRobinson, vec![], "missing").is_err());
    assert!(
        CubicModel::new(
            &db,
            &c,
            CubicVariant::PengRobinson,
            vec![vec![f64::NAN]],
            "invalid"
        )
        .is_err()
    );
    let m = mixture(&["propane"], &[1.], CubicVariant::PengRobinson);
    assert!(matches!(
        m.evaluate(
            Temperature::new(199.).unwrap(),
            Pressure::new(1e5).unwrap(),
            RootSelection::LargestVolume
        ),
        Err(CalculationError::OutsideValidityDomain(_))
    ));
    assert!(matches!(
        m.compressibility_roots(
            Temperature::new(369.89).unwrap(),
            Pressure::new(4251200.).unwrap()
        ),
        Err(CalculationError::NumericalFailure(_))
    ));
    assert!(
        m.residual_helmholtz(Temperature::new(300.).unwrap(), 1., f64::NAN)
            .is_err()
    );
    assert!(matches!(
        m.residual_helmholtz(Temperature::new(300.).unwrap(), f64::MAX, f64::MIN_POSITIVE),
        Err(CalculationError::NumericalFailure(_))
    ));
    for c in db.components() {
        assert!(c.ideal_gas(Temperature::new(199.).unwrap()).is_err());
        assert!(c.ideal_gas(Temperature::new(6001.).unwrap()).is_err());
        let [minimum, maximum] = c.ideal_gas_temperature_range();
        for endpoint in [minimum, maximum] {
            c.ideal_gas(Temperature::new(endpoint).unwrap()).unwrap();
        }
        for outside in [minimum - 1e-6, maximum + 1e-6] {
            assert!(
                matches!(
                    c.ideal_gas(Temperature::new(outside).unwrap()),
                    Err(CalculationError::OutsideValidityDomain(_))
                ),
                "{} at {outside} K",
                c.id()
            );
        }
        // Check the 1000 K join, or approach the endpoint when there is no upper interval.
        let join_or_limit = maximum.min(1000.);
        let lo = c
            .ideal_gas(Temperature::new(join_or_limit - 1e-6).unwrap())
            .unwrap();
        let hi = c
            .ideal_gas(Temperature::new((join_or_limit + 1e-6).min(maximum)).unwrap())
            .unwrap();
        close(lo.enthalpy, hi.enthalpy, 1e-3, 0.);
        close(lo.entropy, hi.entropy, 1e-6, 0.);
    }
}

/// `evaluate` and `ln_fugacity` (the flash entry point) share one root-acceptance
/// rule: on a grid that crosses the two-phase region, each selection is accepted by
/// both or by neither, accepted roots are identical, and `evaluate` never refuses a
/// root on mechanical grounds that `ln_fugacity` accepted. `MinimumGibbs` returns
/// the outer root with the lower reduced residual Gibbs energy.
#[test]
fn evaluate_and_ln_fugacity_share_root_acceptance() {
    let selections = [
        RootSelection::SmallestVolume,
        RootSelection::LargestVolume,
        RootSelection::MinimumGibbs,
    ];
    let mut three_root_states = 0;
    let mut refused = 0;
    for variant in [
        CubicVariant::PengRobinson,
        CubicVariant::PengRobinsonBostonMathias,
    ] {
        for (ids, x) in [
            (vec!["propane"], vec![1.0]),
            (vec!["methane", "propane"], vec![0.3, 0.7]),
            (vec!["water", "methanol"], vec![0.6, 0.4]),
        ] {
            let m = mixture(&ids, &x, variant);
            for k in 0..=40 {
                let t = Temperature::new(200. + 10. * f64::from(k)).unwrap();
                for e in 0..=30 {
                    let p = Pressure::new(10f64.powf(-1.5 + 0.3 * f64::from(e))).unwrap();
                    let mut outer = Vec::new();
                    for selection in selections {
                        let fug = m.ln_fugacity(t, p, selection);
                        let full = m.evaluate(t, p, selection);
                        match (&fug, &full) {
                            (Ok(f), Ok(s)) => {
                                assert_eq!(f.compressibility, s.compressibility);
                                assert_eq!(f.ln_fugacity_coefficients, s.ln_fugacity_coefficients);
                            }
                            (Err(a), Err(b)) => {
                                refused += 1;
                                let mechanical = |e: &CalculationError| {
                                    e.to_string().contains("mechanically unstable")
                                };
                                assert_eq!(mechanical(a), mechanical(b), "{a} / {b}");
                            }
                            (Ok(_), Err(b)) => assert!(
                                !b.to_string().contains("mechanically unstable"),
                                "evaluate refused a root ln_fugacity accepted: {b}"
                            ),
                            (Err(a), Ok(_)) => {
                                panic!("ln_fugacity refused a root evaluate accepted: {a}")
                            }
                        }
                        if let Ok(f) = fug
                            && selection != RootSelection::MinimumGibbs
                        {
                            outer.push(f);
                        }
                    }
                    if let ([small, large], Ok(min)) = (
                        outer.as_slice(),
                        m.ln_fugacity(t, p, RootSelection::MinimumGibbs),
                    ) && small.root_count == 3
                    {
                        three_root_states += 1;
                        let expected =
                            if large.reduced_residual_gibbs < small.reduced_residual_gibbs {
                                large
                            } else {
                                small
                            };
                        assert_eq!(min.compressibility, expected.compressibility);
                        assert_eq!(min.reduced_residual_gibbs, expected.reduced_residual_gibbs);
                    }
                }
            }
        }
    }
    assert!(
        three_root_states > 100,
        "{three_root_states} three-root states"
    );
    eprintln!("{three_root_states} three-root states, {refused} requests refused by both");
}

proptest! {
    #![proptest_config(ProptestConfig { cases: std::env::var("PROPTEST_CASES").ok().and_then(|v| v.parse().ok()).unwrap_or(64), rng_seed: proptest::test_runner::RngSeed::Fixed(0xA1A2A3), .. ProptestConfig::default() })]
    #[test]
    fn permutation_scaling_normalization_and_euler(t in 420f64..550.,p in 1e5f64..3e6,a in 0.05f64..0.95,scale in 0.1f64..100.,bm in any::<bool>()) {
        let variant=if bm { CubicVariant::PengRobinsonBostonMathias } else { CubicVariant::PengRobinson };
        let m=mixture(&["methane","propane"],&[a,1.-a],variant);
        let permuted=mixture(&["propane","methane"],&[(1.-a)*scale,a*scale],variant);
        let s=eval(&m,t,p); let other=eval(&permuted,t,p);
        close(s.enthalpy,other.enthalpy,1e-8,1e-11); close(s.cp,other.cp,1e-8,1e-11);
        close(s.ln_fugacity_coefficients[0],other.ln_fugacity_coefficients[1],1e-10,1e-10);
        let temp=Temperature::new(t).unwrap();
        let energy=m.residual_helmholtz(temp,s.molar_volume,1.).unwrap();
        close(m.residual_helmholtz(temp,s.molar_volume*scale,scale).unwrap(),energy*scale,1e-7,1e-11);
        // p = RT/v − (∂A_res/∂V)_T,n from the independent Helmholtz entry point.
        let dv=s.molar_volume*1e-6;
        let slope=(m.residual_helmholtz(temp,s.molar_volume+dv,1.).unwrap()-m.residual_helmholtz(temp,s.molar_volume-dv,1.).unwrap())/(2.*dv);
        close(R*t/s.molar_volume-slope,p,1e-6*p,1e-6);
    }
}
