use property_packages::{EquilibriumState, FlowsheetPackage, ReactiveMeaPackage, RootSelection};
use thermo_types::{CalculationError, MOLAR_GAS_CONSTANT as R, Phase};

fn package() -> ReactiveMeaPackage {
    ReactiveMeaPackage::new(
        ReactiveMeaPackage::COMPONENTS.map(String::from).to_vec(),
        ReactiveMeaPackage::TEMPERATURE_RANGE_K,
    )
    .unwrap()
}

fn normalized(mut feed: [f64; 5]) -> [f64; 5] {
    let total: f64 = feed.iter().sum();
    for z in &mut feed {
        *z /= total;
    }
    feed
}

fn solvent(mass_fraction: f64, loading: f64) -> [f64; 5] {
    normalized([
        (1.0 - mass_fraction) / 0.018_015_28,
        mass_fraction / 0.061_083,
        loading * mass_fraction / 0.061_083,
        0.0,
        0.0,
    ])
}

fn assert_near(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual} vs {expected} ± {tolerance}"
    );
}

fn round_trip(package: &ReactiveMeaPackage, state: &EquilibriumState) {
    let ph = package
        .ph(&state.mole_fractions, state.pressure_pa, state.enthalpy())
        .unwrap_or_else(|e| {
            panic!(
                "PH at {} K, {:?}: {e}",
                state.temperature_k, state.mole_fractions
            )
        });
    assert_near(ph.temperature_k, state.temperature_k, 5e-7);
    assert_eq!(ph.phases.len(), state.phases.len());
    assert!(ph.convergence.scaled_energy_residual.unwrap().abs() <= 1e-10);
    for (a, b) in state.phases.iter().zip(ph.phases) {
        assert_eq!(a.phase, b.phase);
        assert_near(a.phase_fraction, b.phase_fraction, 2e-8);
    }
}

#[test]
fn ideal_vapor_datum_and_no_amine_flue_gas_tp_ph() {
    let p = package();
    for i in 0..5 {
        let x = std::array::from_fn::<_, 5, _>(|j| f64::from(i == j));
        let vapor = p
            .homogeneous(&x, 298.15, 100_000.0, RootSelection::LargestVolume)
            .unwrap();
        assert_eq!(
            vapor.caloric_reference.identifier,
            ReactiveMeaPackage::REFERENCE
        );
        assert_eq!(vapor.enthalpy, 0.0);
        assert_eq!(vapor.entropy, 0.0);
        assert_eq!(vapor.ln_fugacity_coefficients, vec![0.0; 5]);
        assert_near(vapor.compressibility, 1.0, 3e-16);
    }
    let z = [0.012, 0.0, 0.037, 0.805, 0.146];
    let tp = p.tp(&z, 288.15, 101_300.0).unwrap();
    let phase = &tp.phases[0];
    assert_eq!(tp.phases.len(), 1);
    assert_eq!(phase.phase, Phase::Vapor);
    assert_near(phase.state.molar_volume, R * 288.15 / 101_300.0, 1e-14);
    round_trip(&p, &tp);
    assert!(matches!(
        p.tp(&[0.1, 0.0, 0.0, 0.9, 0.0], 288.15, 101_300.0),
        Err(CalculationError::UnsupportedCapability(_))
    ));
}

#[test]
fn liquid_uses_apparent_gibbs_calorics_and_volume() {
    let package = package();
    let x = solvent(0.30, 0.20);
    let t = 310.15;
    let p = 102_300.0;
    let tp = package.tp(&x, t, p).unwrap();
    assert_eq!(tp.phases.len(), 1);
    assert_eq!(tp.phases[0].phase, Phase::Liquid);
    round_trip(&package, &tp);
    let valve = package.ph(&x, 100_000.0, tp.enthalpy()).unwrap();
    assert!(valve.temperature_k > t);
    let state = |t, p| {
        package
            .homogeneous(&x, t, p, RootSelection::SmallestVolume)
            .unwrap()
    };
    let center = state(t, p);
    let ideal = package
        .homogeneous(&x, t, p, RootSelection::LargestVolume)
        .unwrap();
    let g = |s: property_packages::PhaseProperties| s.enthalpy - s.temperature_k * s.entropy;
    let apparent_g_dep = R
        * t
        * x[..3]
            .iter()
            .zip(&center.ln_fugacity_coefficients)
            .map(|(x, phi)| x * phi)
            .sum::<f64>();
    assert_near(g(center.clone()) - g(ideal), apparent_g_dep, 1e-8);
    let d_t = 0.003;
    let low = state(t - d_t, p);
    let high = state(t + d_t, p);
    assert_near(
        (high.enthalpy - low.enthalpy) / (2.0 * d_t),
        center.cp,
        5e-5,
    );
    assert_near(
        (high.entropy - low.entropy) / (2.0 * d_t),
        center.cp / t,
        5e-7,
    );
    let dp = 100.0;
    assert_near(
        (g(state(t, p + dp)) - g(state(t, p - dp))) / (2.0 * dp),
        center.molar_volume,
        2e-12,
    );
    assert_near(
        center.compressibility,
        p * center.molar_volume / (R * t),
        1e-15,
    );
    assert!(center.ln_fugacity_coefficients[3].is_infinite());
}

#[test]
fn absorber_split_closes_and_treated_vapor_can_flow_downstream() {
    let package = package();
    let absorber = normalized([20.0, 2.5, 1.9, 22.5, 4.5]);
    let tp = package.tp(&absorber, 310.15, 102_300.0).unwrap();
    assert_eq!(tp.phases.len(), 2);
    assert!(tp.convergence.max_ln_fugacity_residual < 3e-9);
    assert!(tp.convergence.max_component_balance_residual.unwrap() < 1e-14);
    assert_eq!(&tp.phases[0].composition[3..], &[0.0, 0.0]);
    round_trip(&package, &tp);
    let vapor = &tp.phases[1];
    assert!(vapor.composition[1] > 0.0);
    for t in [310.15, 313.15] {
        let downstream = single_vapor(&package, &vapor.composition, t, tp.pressure_pa);
        round_trip(&package, &downstream);
    }
}

#[test]
fn stripper_split_closes_through_sump_and_respects_the_concentration_limit() {
    let package = package();
    let rich = solvent(0.31, 0.48);
    for t in [383.85, 390.0, 394.15] {
        let tp = package
            .tp(&rich, t, 192_300.0)
            .unwrap_or_else(|e| panic!("Stripper {t} K: {e}"));
        assert_eq!(tp.phases.len(), 2, "{t}");
        assert!(tp.convergence.max_ln_fugacity_residual < 3e-9);
        assert!(tp.convergence.max_component_balance_residual.unwrap() < 1e-14);
        round_trip(&package, &tp);
    }
    // At 398.25 K the rich-feed flash concentrates beyond 40 wt% MEA.
    assert!(matches!(
        package.tp(&rich, 398.25, 192_300.0),
        Err(CalculationError::OutsideValidityDomain(_))
    ));
    // The reboiler lean solution can be evaluated on the specified liquid
    // branch. A closed equilibrium flash would also leave the liquid bounds.
    let lean = solvent(0.31, 0.20);
    assert!(matches!(
        package.tp(&lean, 398.25, 192_300.0),
        Err(CalculationError::OutsideValidityDomain(_))
    ));
    let liquid = package
        .homogeneous(&lean, 398.25, 192_300.0, RootSelection::SmallestVolume)
        .unwrap();
    assert!(liquid.cp > 0.0 && liquid.mass_density > 0.0);
}

fn single_vapor(package: &ReactiveMeaPackage, x: &[f64], t: f64, p: f64) -> EquilibriumState {
    let state = package.tp(x, t, p).unwrap();
    assert_eq!(state.phases.len(), 1);
    assert_eq!(state.phases[0].phase, Phase::Vapor);
    state
}

#[test]
fn density_provenance_matches_han_and_held_out_hartono() {
    let package = package();
    let state = |x: &[f64], t| {
        package
            .homogeneous(x, t, 192_300.0, RootSelection::SmallestVolume)
            .unwrap()
    };
    // Han et al. ThermoML dataset 5 at 700 kPa. The model assumes
    // incompressibility across these pressures.
    let han = state(&[0.8878, 0.1122, 0.0, 0.0, 0.0], 393.15);
    assert_near(han.mass_density, 949.1, 2.0);
    // Hartono et al. je401081e dataset 1, 323.15 K, unloaded
    // mass fraction 0.3 and apparent CO₂ mole fraction 0.0328.
    let [water, mea, ..] = solvent(0.30, 0.0);
    let hartono = state(&[0.9672 * water, 0.9672 * mea, 0.0328, 0.0, 0.0], 323.15);
    assert_near(hartono.mass_density, 1054.64, 10.0);
}

#[test]
fn native_co2_fugacity_at_the_pressure_anchor() {
    let package = package();
    let t = 313.15;
    let database = thermo_data::LiquidDatabase::embedded().unwrap();
    let water = database.pure("water").unwrap();
    let p_sat = water
        .vapor_pressure(thermo_types::Temperature::new(t).unwrap())
        .unwrap()
        .pressure;
    // Independently calculated from the source equations by
    // validation/electrolytes/check-reduced-mea-capture.py.
    for (loading, reference) in [(0.20, 8.0265), (0.40, 171.8598), (0.50, 3344.7048)] {
        let x = solvent(0.30, loading);
        let phase = package
            .homogeneous(&x, t, p_sat, RootSelection::SmallestVolume)
            .unwrap();
        let co2_fugacity = x[2] * p_sat * phase.ln_fugacity_coefficients[2].exp();
        assert_near(co2_fugacity, reference, 5e-5 * reference);
    }
}

#[test]
fn carbon_free_solvent_and_carrier_close_without_carbon_transfer() {
    let package = package();
    let mut x = solvent(0.30, 0.0);
    x[3] = 0.4;
    x[4] = 0.1;
    let tp = package.tp(&normalized(x), 318.0, 102_300.0).unwrap();
    assert_eq!(tp.phases.len(), 2);
    assert_eq!(
        tp.phases[0].state.ln_fugacity_coefficients[2],
        f64::NEG_INFINITY
    );
    assert!(tp.convergence.max_ln_fugacity_residual < 3e-9);
    assert!(tp.convergence.max_component_balance_residual.unwrap() < 1e-14);
    round_trip(&package, &tp);
}

#[test]
fn shuffled_roster_and_out_of_scope_operations() {
    let p = ReactiveMeaPackage::new(
        [
            "oxygen",
            "monoethanolamine",
            "nitrogen",
            "carbon-dioxide",
            "water",
        ]
        .map(String::from)
        .to_vec(),
        [300.0, 400.0],
    )
    .unwrap();
    let [w, mea, c, n, o] = normalized([20.0, 2.5, 1.9, 22.5, 4.5]);
    let x = [o, mea, n, c, w];
    let state = p.tp(&x, 310.15, 102_300.0).unwrap();
    assert_eq!(state.phases[0].composition[0], 0.0);
    assert_eq!(state.phases[0].composition[2], 0.0);
    assert!(state.phases[0].composition[4] > 0.0);
    assert!(!ReactiveMeaPackage::accepts_roster(&["water".into()]));
    assert!(matches!(
        p.ps(&x, 102_300.0, -10.0),
        Err(CalculationError::UnsupportedCapability(_))
    ));
    assert!(matches!(
        p.homogeneous(&x, 310.15, 102_300.0, RootSelection::MinimumGibbs),
        Err(CalculationError::UnsupportedCapability(_))
    ));
    assert!(matches!(
        p.tp(&x, 310.15, 220_000.0),
        Err(CalculationError::OutsideValidityDomain(_))
    ));
    assert!(matches!(
        p.homogeneous(
            &[0.0, 0.5, 0.0, 0.0, 0.5],
            310.15,
            102_300.0,
            RootSelection::SmallestVolume
        ),
        Err(CalculationError::OutsideValidityDomain(_))
    ));
}
