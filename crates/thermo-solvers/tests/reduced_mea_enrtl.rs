use thermo_data::enrtl::mixed::{
    EnrtlElectrostatics, EnrtlInteraction, EnrtlSite, EnrtlSolventProperties, EnrtlSpecies,
    EnrtlSpeciesRole, akula_mea_water_w2,
};
use thermo_models::MixedEnrtlModel;
use thermo_solvers::speciation::{
    MeaEquilibriumConstants, MeaLiquidStandards, MeaVolatilityStandard, REDUCED_MEA_SPECIES_IDS,
    ReducedMeaEnrtl,
};
use thermo_types::{
    CalculationError, ComponentId, DataMetadata, MOLAR_GAS_CONSTANT, Pressure, Temperature,
};

const ORDER: [usize; 6] = [3, 5, 1, 4, 0, 2];
const WATER_MOLAR_MASS: f64 = 0.01802;
const MEA_MOLAR_MASS: f64 = 0.06108;

fn test_model() -> MixedEnrtlModel {
    use EnrtlSite::{IonPair, Molecule};
    use EnrtlSpeciesRole::{HenrySolute, Ion, Solvent};
    let mut parameters = akula_mea_water_w2();
    parameters.metadata.identifier = "synthetic-reduced-mea-test".into();
    parameters.metadata.source = "Manufactured single-liquid equilibrium".into();
    parameters.domain.max_ionic_strength_mole_fraction = 0.25;
    let water = Solvent(Some(EnrtlSolventProperties {
        molar_mass_kg_per_mol: WATER_MOLAR_MASS,
        dielectric: [78.0, 30_500.0, 298.0],
        density_kg_per_m3: [0.0, -0.21, 1005.0],
    }));
    let mea = Solvent(Some(EnrtlSolventProperties {
        molar_mass_kg_per_mol: MEA_MOLAR_MASS,
        dielectric: [33.0, 14_500.0, 298.0],
        density_kg_per_m3: [0.0, -0.31, 1090.0],
    }));
    let roles = [water, mea, HenrySolute, Ion(1), Ion(-1), Ion(-1)];
    parameters.species = ORDER
        .map(|i| EnrtlSpecies {
            id: ComponentId::new(REDUCED_MEA_SPECIES_IDS[i]).unwrap(),
            role: roles[i],
        })
        .to_vec();
    parameters.water_index = 4;
    parameters.electrostatics = Some(EnrtlElectrostatics {
        closest_approach: 14.9,
        born_prefactor_k: 27_850.0,
    });
    let sites = [
        Molecule(4),
        Molecule(2),
        Molecule(5),
        IonPair {
            cation: 0,
            anion: 3,
        },
        IonPair {
            cation: 0,
            anion: 1,
        },
    ];
    parameters.interactions.clear();
    for (i, &from) in sites.iter().enumerate() {
        for (j, &to) in sites.iter().enumerate() {
            if matches!(from, Molecule(_)) && i == j {
                continue;
            }
            parameters.interactions.push(EnrtlInteraction {
                from,
                to,
                alpha: 0.2,
                a: match (i, j) {
                    (0, 1) => 0.45,
                    (1, 0) => -0.2,
                    _ => 0.0,
                },
                b_kelvin: 0.0,
            });
        }
    }
    MixedEnrtlModel::new(parameters).unwrap()
}

fn native_log_quotients([water, mea, co2, meah, carbamate, bicarbonate]: [f64; 6]) -> [f64; 2] {
    [
        meah + carbamate - co2 - 2.0 * mea,
        meah + bicarbonate - co2 - mea - water,
    ]
}

fn constants_for_moles(model: &MixedEnrtlModel, target: [f64; 6]) -> MeaEquilibriumConstants {
    let temperature = Temperature::new(323.15).unwrap();
    let pressure = Pressure::new(101_325.0).unwrap();
    let sum: f64 = target.iter().sum();
    let state = model
        .evaluate(temperature, pressure, &ORDER.map(|i| target[i] / sum))
        .unwrap();
    let mut ln = [0.0; 6];
    for (i, index) in ORDER.into_iter().enumerate() {
        ln[index] = state.ln_activities[i].unwrap();
    }
    MeaEquilibriumConstants {
        temperature,
        pressure,
        activity_model: model.metadata(),
        activity_data: model.data_metadata().clone(),
        reaction_data: DataMetadata {
            identifier: "manufactured-reaction-standards".into(),
            version: "1".into(),
            source: "Exact reaction quotients at the prescribed state".into(),
        },
        native_ln_k: native_log_quotients(ln),
    }
}

fn near(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "actual={actual:.15e}, expected={expected:.15e}, tolerance={tolerance:.1e}"
    );
}

#[test]
fn liquid_fugacity_and_enthalpy_follow_the_equilibrated_gibbs_energy() {
    let model = test_model();
    let adapter = ReducedMeaEnrtl::new(&model).unwrap();
    let feed = [8.0, 1.0, 0.4];
    let equilibrium = constants_for_moles(&model, [7.95, 0.55, 0.15, 0.25, 0.20, 0.05]);
    let t = equilibrium.temperature.value();
    let p = equilibrium.pressure.value();
    let standards = MeaLiquidStandards {
        volatility_data: equilibrium.reaction_data.clone(),
        equilibrium,
        d_ln_k_dt: [-0.015, -0.02],
        volatility: [(1.2e4_f64, 0.045), (250.0, 0.065), (3.0e8, 0.014)].map(
            |(fugacity, slope)| MeaVolatilityStandard {
                ln_standard_fugacity_pa: fugacity.ln(),
                d_ln_standard_fugacity_dt: slope,
            },
        ),
    };
    let at_offset = |dt| {
        let mut shifted = standards.clone();
        shifted.equilibrium.temperature = Temperature::new(t + dt).unwrap();
        for (k, slope) in shifted
            .equilibrium
            .native_ln_k
            .iter_mut()
            .zip(shifted.d_ln_k_dt)
        {
            *k += slope * dt;
        }
        for standard in &mut shifted.volatility {
            standard.ln_standard_fugacity_pa += standard.d_ln_standard_fugacity_dt * dt;
        }
        adapter
            .liquid_phase(feed, &shifted)
            .unwrap()
            .gibbs_departure_j_mol_apparent
            / (t + dt)
    };
    let phase = adapter.liquid_phase(feed, &standards).unwrap();
    let step = 0.001;
    let differentiated_enthalpy = -t.powi(2) * (at_offset(step) - at_offset(-step)) / (2.0 * step);
    near(
        phase.enthalpy_departure_j_mol_apparent,
        differentiated_enthalpy,
        2e-5,
    );
    let extensive_departure = |component: usize, delta| {
        let mut perturbed = feed;
        perturbed[component] += delta;
        adapter
            .liquid_phase(perturbed, &standards)
            .unwrap()
            .gibbs_departure_j_mol_apparent
            * perturbed.iter().sum::<f64>()
    };
    for (index, &amount) in feed.iter().enumerate() {
        let step = 1e-5;
        let derivative =
            (extensive_departure(index, step) - extensive_departure(index, -step)) / (2.0 * step);
        let ideal_fugacity = p * amount / feed.iter().sum::<f64>();
        let calculated =
            MOLAR_GAS_CONSTANT * t * (phase.ln_fugacity_pa[index].unwrap() - ideal_fugacity.ln());
        near(calculated, derivative, 1e-4);
    }
    let unloaded = adapter.liquid_phase([8.0, 1.0, 0.0], &standards).unwrap();
    assert_eq!(unloaded.ln_fugacity_pa[2], None);
    assert!(unloaded.enthalpy_departure_j_mol_apparent.is_finite());
}

#[test]
fn supplied_model_and_native_constants_close_two_reactions_and_inventories() {
    let model = test_model();
    let adapter = ReducedMeaEnrtl::new(&model).unwrap();
    for (feed, target) in [
        ([8.0, 1.0, 0.4], [7.95, 0.55, 0.15, 0.25, 0.20, 0.05]),
        ([8.0, 1.0, 0.9], [7.50, 0.26, 0.28, 0.62, 0.12, 0.50]),
    ] {
        let constants = constants_for_moles(&model, target);
        for scale in [1.0, 1000.0] {
            let liquid = adapter
                .solve(feed.map(|value| value * scale), &constants)
                .unwrap();
            let amounts = liquid.species_moles.map(|value| value / scale);
            for (actual, expected) in amounts.into_iter().zip(target) {
                near(actual, expected, 3e-10);
            }
            let [water, mea, co2, meah, carbamate, bicarbonate] = amounts;
            near(water + bicarbonate, feed[0], 1e-14);
            near(mea + meah + carbamate, feed[1], 1e-14);
            near(co2 + carbamate + bicarbonate, feed[2], 1e-14);
            near(meah - carbamate - bicarbonate, 0.0, 1e-14);
            for residual in liquid.mass_action_residuals.unwrap() {
                near(residual, 0.0, 1e-10);
            }
            assert!(liquid.activity_updates > 0);
        }
    }
}

#[test]
fn large_equilibrium_constants_preserve_molecular_co2() {
    let model = test_model();
    let adapter = ReducedMeaEnrtl::new(&model).unwrap();
    let mut constants = constants_for_moles(&model, [7.95, 0.55, 0.15, 0.25, 0.20, 0.05]);
    constants.reaction_data.source = "Synthetic strong-binding regression case".into();
    constants.native_ln_k = [20.0, 10.0];
    let liquid = adapter.solve([8.0, 1.0, 0.4], &constants).unwrap();
    let [water, mea, co2, meah, carbamate, bicarbonate] = liquid.species_moles;
    assert!(co2 > 0.0 && co2 < 1e-6, "molecular CO2: {co2:e} mol");
    near(co2 + carbamate + bicarbonate, 0.4, 1e-14);
    near(mea + meah + carbamate, 1.0, 1e-14);
    near(water + bicarbonate, 8.0, 1e-14);
    near(meah, carbamate + bicarbonate, 1e-14);
    let ln_activities = std::array::from_fn(|i| liquid.properties.ln_activities[i].unwrap());
    for (ln_q, ln_k) in native_log_quotients(ln_activities)
        .into_iter()
        .zip(constants.native_ln_k)
    {
        near(ln_q, ln_k, 1e-10);
    }
    for residual in liquid.mass_action_residuals.unwrap() {
        near(residual, 0.0, 1e-10);
    }
}

#[test]
fn endpoint_partitions_preserve_trace_reaction_products_and_free_amine() {
    let model = test_model();
    let adapter = ReducedMeaEnrtl::new(&model).unwrap();
    let weak_binding_target = |carbamate: f64, bicarbonate: f64| {
        let bound = carbamate + bicarbonate;
        [
            8.0 - bicarbonate,
            1.0 - bound - carbamate,
            0.4 - bound,
            bound,
            carbamate,
            bicarbonate,
        ]
    };
    let free_co2 = 2e-8;
    let free_mea = 3e-14;
    let carbamate = free_co2 - free_mea;
    for (feed, target) in [
        ([8.0, 1.0, 0.4], weak_binding_target(2e-12, 1e-18)),
        ([8.0, 1.0, 0.4], weak_binding_target(1e-18, 2e-12)),
        (
            [8.0, 1.0, 1.0],
            [
                7.0 + free_co2 + carbamate,
                free_mea,
                free_co2,
                1.0 - free_co2,
                carbamate,
                1.0 - free_co2 - carbamate,
            ],
        ),
    ] {
        let constants = constants_for_moles(&model, target);
        let liquid = adapter.solve(feed, &constants).unwrap();
        for (actual, expected) in liquid.species_moles.into_iter().zip(target) {
            near(actual, expected, 1e-8 * expected);
        }
        for residual in liquid.mass_action_residuals.unwrap() {
            near(residual, 0.0, 1e-10);
        }
    }
}

#[test]
fn half_loading_and_interior_carbamate_corner_preserve_trace_inventories() {
    let model = test_model();
    let adapter = ReducedMeaEnrtl::new(&model).unwrap();
    let below_corner = |free_co2| {
        [
            7.999_999_99,
            5e-8,
            free_co2,
            0.499_999_98,
            0.499_999_97,
            1e-8,
        ]
    };
    for (carbon, target, supplied_ln_k) in [
        (0.499_999_99, below_corner(1e-8), None),
        (
            0.5,
            below_corner(2e-8),
            Some([49.884_029_237_246_864, 13.641_217_147_110_163]),
        ),
        (0.500_000_01, below_corner(3e-8), None),
        (
            0.6,
            below_corner(0.100_000_02),
            Some([34.478_691_578_884_76, -1.766_395_951_097_670_1]),
        ),
        (
            0.6,
            [7.999_999_97, 3e-8, 0.1, 0.5, 0.499_999_97, 3e-8],
            None,
        ),
        (
            0.6,
            [
                7.999_999_95,
                1e-8,
                0.099_999_98,
                0.500_000_02,
                0.499_999_97,
                5e-8,
            ],
            None,
        ),
    ] {
        let mut constants = constants_for_moles(&model, target);
        if let Some(ln_k) = supplied_ln_k {
            constants.native_ln_k = ln_k;
        }
        let liquid = adapter.solve([8.0, 1.0, carbon], &constants).unwrap();
        for (actual, expected) in liquid.species_moles.into_iter().zip(target) {
            near(actual, expected, 1e-8 * expected);
        }
        let [water, mea, co2, meah, carbamate, bicarbonate] = liquid.species_moles;
        near(water + bicarbonate, 8.0, 1e-14);
        near(mea + meah + carbamate, 1.0, 1e-14);
        near(co2 + carbamate + bicarbonate, carbon, 1e-14);
        near(meah, carbamate + bicarbonate, 1e-14);
        let ln_activities = std::array::from_fn(|i| liquid.properties.ln_activities[i].unwrap());
        for (ln_q, ln_k) in native_log_quotients(ln_activities)
            .into_iter()
            .zip(constants.native_ln_k)
        {
            near(ln_q, ln_k, 1e-10);
        }
        for residual in liquid.mass_action_residuals.unwrap() {
            near(residual, 0.0, 1e-10);
        }
    }
}

#[test]
fn changing_both_activity_and_constant_standards_preserves_mass_action() {
    let model = test_model();
    let adapter = ReducedMeaEnrtl::new(&model).unwrap();
    let constants = constants_for_moles(&model, [7.95, 0.55, 0.15, 0.25, 0.20, 0.05]);
    let shifts = adapter
        .molal_standard_state_shifts(constants.temperature, constants.pressure)
        .unwrap();
    let scale = -WATER_MOLAR_MASS.ln();
    // At pure water the binary NRTL infinite-dilution coefficient of MEA is
    // tau_water,mea + tau_mea,water * exp(-alpha * tau_mea,water).
    let ln_gamma_inf = 0.45 - 0.2 * 0.04_f64.exp();
    near(shifts[0], 0.0, 1e-15);
    near(shifts[1], scale - ln_gamma_inf, 1e-13);
    for shift in &shifts[2..] {
        near(*shift, scale, 1e-14);
    }
    let trace_mea = 1e-8;
    let dilute = adapter.solve([1.0, trace_mea, 0.0], &constants).unwrap();
    let activity = (dilute.properties.ln_activities[1].unwrap() + shifts[1]).exp();
    near(activity / (trace_mea / WATER_MOLAR_MASS), 1.0, 3e-8);

    let liquid = adapter.solve([8.0, 1.0, 0.4], &constants).unwrap();
    let molal_activities =
        std::array::from_fn(|i| liquid.properties.ln_activities[i].unwrap() + shifts[i]);
    let ln_q_molal = native_log_quotients(molal_activities);
    near(
        ln_q_molal[0],
        constants.native_ln_k[0] - scale + 2.0 * ln_gamma_inf,
        1e-10,
    );
    near(
        ln_q_molal[1],
        constants.native_ln_k[1] + ln_gamma_inf,
        1e-10,
    );
}

#[test]
fn carbon_free_domain_and_mismatched_constants_are_explicit() {
    let model = test_model();
    let adapter = ReducedMeaEnrtl::new(&model).unwrap();
    let mut constants = constants_for_moles(&model, [7.95, 0.55, 0.15, 0.25, 0.20, 0.05]);
    let liquid = adapter.solve([8.0, 1.0, 0.0], &constants).unwrap();
    assert_eq!(liquid.species_moles, [8.0, 1.0, 0.0, 0.0, 0.0, 0.0]);
    assert_eq!(liquid.mass_action_residuals, None);
    assert!(
        liquid.properties.ln_activities[2..]
            .iter()
            .all(Option::is_none)
    );
    assert!(matches!(
        adapter.solve([8.0, 1.0, 1.1], &constants),
        Err(CalculationError::OutsideValidityDomain(_))
    ));
    constants.pressure = Pressure::new(150_000.0).unwrap();
    assert!(matches!(
        adapter.solve([8.0, 1.0, 0.0], &constants),
        Err(CalculationError::OutsideValidityDomain(_))
    ));
    constants.activity_model.identifier = "Appendix B printed activities".into();
    assert!(matches!(
        adapter.solve([8.0, 1.0, 0.4], &constants),
        Err(CalculationError::UnsupportedCapability(_))
    ));
    constants.activity_model = model.metadata();
    constants.activity_data.identifier = "different eNRTL fit".into();
    assert!(matches!(
        adapter.solve([8.0, 1.0, 0.4], &constants),
        Err(CalculationError::UnsupportedCapability(_))
    ));
    constants.activity_data = model.data_metadata().clone();
    constants.reaction_data.source.clear();
    assert!(matches!(
        adapter.solve([8.0, 1.0, 0.4], &constants),
        Err(CalculationError::MissingParameter(_))
    ));
    let w2 = MixedEnrtlModel::new(akula_mea_water_w2()).unwrap();
    assert!(matches!(
        ReducedMeaEnrtl::new(&w2),
        Err(CalculationError::MissingParameter(_))
    ));
}
