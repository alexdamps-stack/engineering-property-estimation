use std::{collections::BTreeMap, ops::ControlFlow, path::Path};

use flowsheet_core::units::SolidsSpec;
use flowsheet_core::units::solids::{CakeSeparationSpec, DryerSpec, SolidsWasherSpec};
use flowsheet_core::{
    DryConstituentSpec, ParticleFeedSpec, ParticlePopulationSpec, PortRef, SolidPropertyInput,
    StreamId, UnitId, UnitKind, UnitSpec,
};
use flowsheet_project::{
    CubicVariantChoice, Currency, PackageSelection, Project, ResultSet, StreamResult, solve_project,
};

const WATER: f64 = 0.018015268;
const METHANOL: f64 = 0.03204216;

fn solve(project: &Project) -> ResultSet {
    solve_project(
        project,
        &project.package.prepare().unwrap(),
        |_| ControlFlow::Continue(()),
        0,
    )
    .unwrap_or_else(|e| panic!("{e:?}"))
}

#[track_caller]
fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual:.12e} != {expected:.12e}"
    );
}

fn gas(stream: &StreamResult, component: usize) -> f64 {
    stream.state.as_ref().map_or(0.0, |s| {
        s.mole_fractions[component] * stream.molar_flow_mol_s
    })
}

fn retained(stream: &StreamResult, id: &str) -> f64 {
    stream
        .particle_populations
        .iter()
        .map(|p| {
            p.inventory
                .retained_liquid_kg_s
                .get(id)
                .copied()
                .unwrap_or(0.0)
        })
        .sum()
}

fn dry(stream: &StreamResult, id: &str) -> f64 {
    stream
        .particle_populations
        .iter()
        .flat_map(|p| &p.inventory.dry_constituents)
        .filter(|c| c.component == id)
        .flat_map(|c| &c.class_mass_kg_s)
        .sum()
}

fn wet_cake_project(
    components: [&str; 2],
    variant: CubicVariantChoice,
    retained_liquid_kg_s: BTreeMap<String, f64>,
    temperature_k: f64,
    pressure_pa: f64,
) -> (Project, UnitId) {
    let package = PackageSelection::default_for(
        variant,
        components.map(str::to_owned).to_vec(),
        "Zero PR binary interactions for the dilute water/nitrogen screening check",
    );
    let mut project = Project::new(package);
    let feed = project.flowsheet.add_unit(UnitKind::Feed);
    project.flowsheet.set_spec(
        feed,
        UnitSpec::ParticleFeed(ParticleFeedSpec {
            pressure_pa: Some(pressure_pa),
            carrier_molar_flow_mol_s: 0.0,
            carrier_temperature_k: None,
            populations: vec![ParticlePopulationSpec {
                temperature_k,
                retained_liquid_kg_s,
                dry_constituents: vec![DryConstituentSpec {
                    component: "calcium_carbonate".into(),
                    class_mass_kg_s: vec![0.4],
                    properties: Some(SolidPropertyInput {
                        source:
                            "Constant heat capacity assumption for the analytical balance check"
                                .into(),
                        temperature_range_k: [280.0, 400.0],
                        cp_j_kg_k: 800.0,
                        density_kg_m3: None,
                        formation_enthalpy_j_kg: None,
                    }),
                }],
                ..ParticlePopulationSpec::bulk("Mineral cake".into())
            }],
        }),
    );
    (project, feed)
}

#[test]
fn filtrate_and_cake_preserve_water_and_dissolved_solute_independently() {
    let (mut project, feed) = wet_cake_project(
        ["water", "methanol"],
        CubicVariantChoice::NrtlIdealGas,
        BTreeMap::from([("water".into(), 0.8), ("methanol".into(), 0.2)]),
        350.0,
        200_000.0,
    );
    let filter = project.flowsheet.add_unit(UnitKind::RotaryFilter);
    project.flowsheet.set_spec(
        filter,
        UnitSpec::Solids(SolidsSpec::RotaryFilter(CakeSeparationSpec {
            solids_recovery: Some(0.75),
            cake_liquor_fraction: Some(0.25),
        })),
    );
    let filtrate = project.flowsheet.add_unit(UnitKind::Product);
    let cake = project.flowsheet.add_unit(UnitKind::Product);
    project
        .flowsheet
        .connect(PortRef::new(feed, 0), PortRef::new(filter, 0))
        .unwrap();
    let f = project
        .flowsheet
        .connect(PortRef::new(filter, 1), PortRef::new(filtrate, 0))
        .unwrap();
    let c = project
        .flowsheet
        .connect(PortRef::new(filter, 2), PortRef::new(cake, 0))
        .unwrap();
    let result = solve(&project);
    let f = &result.streams[&f];
    let c = &result.streams[&c];
    // Independent mass split. Dry capture is 0.30 kg/s, so 25 wt% wet basis
    // takes 0.10 kg/s of mixed liquor and rejects the remaining 0.90 kg/s.
    close(retained(c, "water"), 0.08, 1e-12);
    close(retained(c, "methanol"), 0.02, 1e-12);
    close(gas(f, 0) * WATER, 0.72, 1e-7);
    close(gas(f, 1) * METHANOL, 0.18, 1e-7);
    close(dry(f, "calcium_carbonate"), 0.1, 1e-12);
    close(dry(c, "calcium_carbonate"), 0.3, 1e-12);
    assert_eq!(c.molar_flow_mol_s, 0.0);
    close(result.units[&filter].duty_w, 0.0, 0.0);
    project.flowsheet.set_spec(
        filter,
        UnitSpec::Solids(SolidsSpec::RotaryFilter(CakeSeparationSpec {
            solids_recovery: Some(0.75),
            cake_liquor_fraction: Some(0.9),
        })),
    );
    let error = solve_project(
        &project,
        &project.package.prepare().unwrap(),
        |_| ControlFlow::Continue(()),
        0,
    )
    .unwrap_err();
    assert!(error.message.contains("of liquor but only"), "{error:?}");
}

#[test]
fn recycled_wash_liquor_matches_independent_two_component_balance() {
    let (mut project, feed) = wet_cake_project(
        ["water", "methanol"],
        CubicVariantChoice::NrtlIdealGas,
        BTreeMap::from([("water".into(), 0.8), ("methanol".into(), 0.2)]),
        350.0,
        200_000.0,
    );
    let fs = &mut project.flowsheet;
    let wash = fs.add_unit(UnitKind::SolidsWasher);
    fs.set_spec(
        wash,
        UnitSpec::Solids(SolidsSpec::SolidsWasher(SolidsWasherSpec {
            cake_liquor_fraction: Some(0.20),
        })),
    );
    let fresh = fs.add_unit(UnitKind::Feed);
    fs.set_spec(
        fresh,
        UnitSpec::Feed {
            temperature_k: Some(350.0),
            pressure_pa: Some(200_000.0),
            molar_flow_mol_s: Some(1.0 / WATER),
        },
    );
    project.feeds.insert(fresh, vec![1.0, 0.0]);
    let mixer = fs.add_unit(UnitKind::Mixer);
    let splitter = fs.add_unit(UnitKind::Splitter);
    fs.set_spec(
        splitter,
        UnitSpec::Splitter {
            fraction_to_first: Some(0.4),
        },
    );
    let cake = fs.add_unit(UnitKind::Product);
    let purge = fs.add_unit(UnitKind::Product);
    let mut connect = |a, ap, b, bp| {
        fs.connect(PortRef::new(a, ap), PortRef::new(b, bp))
            .unwrap()
    };
    connect(feed, 0, wash, 0);
    connect(fresh, 0, mixer, 0);
    connect(mixer, 2, wash, 1);
    connect(wash, 3, splitter, 0);
    let returned = connect(splitter, 1, mixer, 1);
    let purge = connect(splitter, 2, purge, 0);
    let cake = connect(wash, 2, cake, 0);
    let result = solve(&project);

    // Cake retains 0.1 kg/s. With no reaction or selective removal, the
    // external outlets carry 2 kg/s of liquor and 0.2 kg/s of methanol.
    // The outlet liquor is therefore 10 wt% methanol. The internal
    // recirculation is 0.4 / 0.6 times the 1.9 kg/s external liquor purge.
    let cake = &result.streams[&cake];
    let returned = &result.streams[&returned];
    let purge = &result.streams[&purge];
    close(retained(cake, "water"), 0.09, 1e-8);
    close(retained(cake, "methanol"), 0.01, 1e-8);
    close(gas(returned, 0) * WATER, 1.14, 1e-8);
    close(gas(returned, 1) * METHANOL, 0.19 * (0.4 / 0.6), 1e-8);
    close(gas(purge, 0) * WATER, 1.71, 1e-8);
    close(gas(purge, 1) * METHANOL, 0.19, 1e-8);
    assert!(result.recycle.unwrap().max_scaled_residual <= 1e-10);
}

#[test]
fn dryer_matches_water_evaporation_and_independent_latent_heat() {
    let (mut project, feed) = wet_cake_project(
        ["water", "nitrogen"],
        CubicVariantChoice::PengRobinson,
        BTreeMap::from([("water".into(), 0.01)]),
        298.15,
        101_325.0,
    );
    let dryer = project.flowsheet.add_unit(UnitKind::Dryer);
    project.flowsheet.set_spec(
        dryer,
        UnitSpec::Solids(SolidsSpec::Dryer(DryerSpec {
            water_evaporation_fraction: Some(0.5),
            outlet_temperature_k: Some(298.15),
        })),
    );
    let nitrogen = project.flowsheet.add_unit(UnitKind::Feed);
    project.flowsheet.set_spec(
        nitrogen,
        UnitSpec::Feed {
            temperature_k: Some(298.15),
            pressure_pa: Some(101_325.0),
            molar_flow_mol_s: Some(100.0),
        },
    );
    project.feeds.insert(nitrogen, vec![0.0, 1.0]);
    let product = project.flowsheet.add_unit(UnitKind::Product);
    let exhaust = project.flowsheet.add_unit(UnitKind::Product);
    project
        .flowsheet
        .connect(PortRef::new(feed, 0), PortRef::new(dryer, 0))
        .unwrap();
    project
        .flowsheet
        .connect(PortRef::new(nitrogen, 0), PortRef::new(dryer, 1))
        .unwrap();
    let cake = project
        .flowsheet
        .connect(PortRef::new(dryer, 2), PortRef::new(product, 0))
        .unwrap();
    let gas_out = project
        .flowsheet
        .connect(PortRef::new(dryer, 3), PortRef::new(exhaust, 0))
        .unwrap();
    let result = solve(&project);
    let evaporated = 0.005;
    close(retained(&result.streams[&cake], "water"), evaporated, 1e-14);
    close(gas(&result.streams[&gas_out], 0) * WATER, evaporated, 1e-9);
    // NIST IAPWS-95 saturation table, 25 °C: latent heat 2441.7 kJ/kg.
    // At fixed T and dilute exhaust allow 5% for cubic and reference-state differences.
    let reference = evaporated * 2_441_700.0;
    close(result.units[&dryer].duty_w, reference, 0.05 * reference);
    println!(
        "Isothermal dryer duty {:.2} W, IAPWS-95 estimate {reference:.2} W",
        result.units[&dryer].duty_w
    );
    project.flowsheet.set_spec(
        nitrogen,
        UnitSpec::Feed {
            temperature_k: Some(298.15),
            pressure_pa: Some(101_325.0),
            molar_flow_mol_s: Some(0.1),
        },
    );
    let error = solve_project(
        &project,
        &project.package.prepare().unwrap(),
        |_| ControlFlow::Continue(()),
        0,
    )
    .unwrap_err();
    assert!(error.message.contains("dryer gas outlet"), "{error:?}");
}

#[test]
fn legacy_centrifuge_power_link_loads_without_a_duty_and_blocks_solving() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/stress-tests/calcium-looping-purge-standard.flowsheet.json");
    let mut project = Project::load(&path).unwrap();
    project.results = Some(solve(&project));
    let source = project.flowsheet.add_unit(UnitKind::EnergySource);
    let base = project.flowsheet.unit(UnitId(32)).unwrap();
    assert_eq!(base.kind, UnitKind::Centrifuge);
    let mut file: serde_json::Value = serde_json::from_str(&project.to_json().unwrap()).unwrap();
    file["streams"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "id": 999,
            "name": "Legacy centrifuge power",
            "from": {"unit": source.0, "port": 0},
            "to": {"unit": base.id.0, "port": 3},
        }));
    file["results"]["energy_streams"]["999"] = serde_json::json!({
        "fingerprint": "0000000000000000",
        "duty_w": 0.0,
    });

    let mut loaded = Project::from_json(&file.to_string()).unwrap();
    let legacy = StreamId(999);
    assert!(loaded.flowsheet.stream(legacy).is_some());
    assert!(
        !loaded
            .results
            .as_ref()
            .unwrap()
            .energy_streams
            .contains_key(&legacy)
    );
    let diagnostics = loaded.flowsheet.recycle_diagnostics();
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    let message = &diagnostics[0].message;
    assert!(
        message.contains("specified cake separation method"),
        "{message}"
    );
    assert!(
        message.contains("Disconnect energy stream Legacy centrifuge power"),
        "{message}"
    );

    let error = solve_project(
        &loaded,
        &loaded.package.prepare().unwrap(),
        |_| panic!("The legacy link must block solving before calculation starts"),
        0,
    )
    .unwrap_err();
    assert!(error.message.contains(message), "{error:?}");

    loaded.flowsheet.remove_unit(source);
    let solved = solve(&loaded);
    assert!(solved.units[&base.id].solids_separation.is_some());
    assert!(!solved.energy_streams.contains_key(&legacy));
    assert!(solved.units[&UnitId(39)].duty_w > 0.0);
}

#[test]
fn reacting_purge_projects_close_and_meet_grades_at_three_rates() {
    for (mode, co_grade, cake_water_limit, hydro_capture) in
        [("standard", 0.98, 0.14, 0.94), ("tight", 0.99, 0.03, 0.98)]
    {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
            "../../examples/stress-tests/calcium-looping-purge-{mode}.flowsheet.json",
        ));
        for rate in [75.0, 100.0, 125.0] {
            let mut project = Project::load(&path).unwrap();
            for id in [1, 8, 27, 36, 41].map(UnitId) {
                let UnitSpec::Feed {
                    temperature_k,
                    pressure_pa,
                    molar_flow_mol_s,
                } = project.flowsheet.unit(id).unwrap().spec
                else {
                    panic!("expected fluid feed");
                };
                project.flowsheet.set_spec(
                    id,
                    UnitSpec::Feed {
                        temperature_k,
                        pressure_pa,
                        molar_flow_mol_s: molar_flow_mol_s.map(|n| n * rate / 100.0),
                    },
                );
            }
            let UnitSpec::ParticleFeed(mut feed) =
                project.flowsheet.unit(UnitId(23)).unwrap().spec.clone()
            else {
                panic!("expected fresh sorbent feed");
            };
            feed.populations[0].dry_constituents[0].class_mass_kg_s[0] *= rate / 100.0;
            project
                .flowsheet
                .set_spec(UnitId(23), UnitSpec::ParticleFeed(feed));
            let results = solve(&project);
            let s = |id| &results.streams[&StreamId(id)];
            let units = |id| &results.units[&UnitId(id)];
            let carbonator = units(5).calcium_stage.unwrap();
            let calciner = units(20).calcium_stage.unwrap();
            let shift = units(12).reaction.as_ref().unwrap();
            assert!(carbonator.carbonation_mol_s > calciner.regeneration_mol_s);
            assert!(carbonator.sulfation_mol_s > 0.0 && calciner.regeneration_mol_s > 0.0);
            assert!(shift.extents_mol_s[0] > 0.0);
            let recycle = results.recycle.as_ref().unwrap();
            assert!(recycle.max_scaled_residual <= 1e-10);
            assert!(s(13).molar_flow_mol_s > 0.0 && s(21).mass_flow_kg_s > 0.0);
            assert!(gas(s(37), 3) > 0.0);
            close(gas(s(37), 3), gas(s(35), 3) * 0.45, 1e-8);
            close(gas(s(33), 3), gas(s(34), 3) + gas(s(37), 3), 1e-8);
            close(gas(s(28), 3), 0.55 * gas(s(26), 3), 1e-8);
            let washed_moisture = if mode == "standard" { 0.28 } else { 0.20 };
            for (id, fraction) in [(30, 0.5), (32, 0.36), (39, washed_moisture)] {
                close(
                    retained(s(id), "water") / s(id).mass_flow_kg_s,
                    fraction,
                    1e-12,
                );
            }
            let co_fraction = gas(s(11), 6) / s(11).molar_flow_mol_s;
            let moisture = retained(s(42), "water") / s(42).mass_flow_kg_s;
            assert!(co_fraction >= co_grade && moisture <= cake_water_limit);
            close(
                retained(s(39), "water") - retained(s(42), "water"),
                (gas(s(41), 3) - gas(s(40), 3)) * WATER,
                1e-8,
            );
            assert!(units(39).duty_w > 0.0);
            close(
                results.energy_streams[&StreamId(43)].duty_w,
                units(39).duty_w,
                1e-9,
            );
            for id in [28, 30, 32, 34, 39] {
                assert!(units(id).scaled_energy_residual.unwrap().abs() < 2e-9);
                assert!(units(id).max_scaled_component_residual.unwrap() < 1e-8);
                assert!(
                    units(id)
                        .particle_balance
                        .as_ref()
                        .unwrap()
                        .max_scaled_residual
                        < 1e-8
                );
            }
            let mut generation = shift.generation_mol_s.clone();
            generation[0] += calciner.regeneration_mol_s - carbonator.carbonation_mol_s;
            generation[5] -= 0.5 * carbonator.sulfation_mol_s;
            generation[7] -= carbonator.sulfation_mol_s;
            let products = [5, 11, 14, 27, 29, 31, 38, 41, 42];
            let fresh_feeds = [1, 7, 22, 25, 34, 40];
            for (i, &generated) in generation.iter().enumerate() {
                let entering: f64 = fresh_feeds.iter().map(|&id| gas(s(id), i)).sum();
                let leaving: f64 = products.iter().map(|&id| gas(s(id), i)).sum::<f64>()
                    + if i == 3 {
                        retained(s(42), "water") / WATER
                    } else {
                        0.0
                    };
                close(leaving, entering + generated, 3e-7);
            }
            for constituent in ["calcium_oxide", "calcium_carbonate", "calcium_sulfate"] {
                close(
                    dry(s(28), constituent),
                    hydro_capture * dry(s(23), constituent),
                    1e-12,
                );
                close(
                    dry(s(30), constituent),
                    0.995 * dry(s(28), constituent),
                    1e-12,
                );
                close(
                    dry(s(32), constituent),
                    0.995 * dry(s(30), constituent),
                    1e-12,
                );
                close(
                    [27, 29, 31, 42]
                        .into_iter()
                        .map(|id| dry(s(id), constituent))
                        .sum(),
                    dry(s(23), constituent),
                    1e-12,
                );
            }
            close(
                dry(s(23), "calcium_carbonate") / 0.1000869,
                carbonator.carbonation_mol_s - calciner.regeneration_mol_s,
                2e-8,
            );
            close(
                dry(s(23), "calcium_sulfate") / 0.1361406,
                carbonator.sulfation_mol_s,
                2e-8,
            );
            let prepared = project.package.prepare().unwrap();
            let components = prepared.package().formation_components().unwrap();
            let generated_fluid_mass: f64 = generation
                .iter()
                .zip(components)
                .map(|(n, c)| n * c.molar_mass().value())
                .sum();
            let generated_dry_mass = (carbonator.carbonation_mol_s - calciner.regeneration_mol_s)
                * (0.1000869 - 0.056077)
                + carbonator.sulfation_mol_s * (0.1361406 - 0.056077);
            // The upstream calcium model uses rounded solid molecular weights.
            // Account for their small offset from the canonical gas weights.
            let net_generated_mass = generated_fluid_mass + generated_dry_mass;
            let fresh_mass: f64 = fresh_feeds.iter().map(|&id| s(id).mass_flow_kg_s).sum();
            assert!(net_generated_mass.abs() / fresh_mass < 2e-7);
            close(
                products.iter().map(|&id| s(id).mass_flow_kg_s).sum(),
                fresh_mass + net_generated_mass,
                3e-7,
            );
            println!(
                "{mode}, {rate} mol/s: CO {:.4}%, cake water {:.4}%, wash recycle {:.5} mol/s, dryer {:.3} kW",
                100.0 * co_fraction,
                100.0 * moisture,
                gas(s(37), 3),
                units(39).duty_w / 1000.0
            );
            if rate == 100.0 {
                project.results = Some(results.clone());
                let saved = std::env::temp_dir().join(format!(
                    "thermo-purge-{mode}-{}.flowsheet.json",
                    std::process::id()
                ));
                project.save(&saved).unwrap();
                let mut reopened = Project::load(&saved).unwrap();
                std::fs::remove_file(saved).unwrap();
                let id = UnitId(39);
                assert_eq!(
                    reopened
                        .results
                        .as_ref()
                        .unwrap()
                        .unit_currency(id, &reopened.fingerprints()),
                    Currency::Current
                );
                close(solve(&reopened).units[&id].duty_w, units(39).duty_w, 1e-8);
                let UnitSpec::Solids(SolidsSpec::Dryer(mut dryer)) =
                    reopened.flowsheet.unit(id).unwrap().spec
                else {
                    panic!("expected dryer");
                };
                dryer.water_evaporation_fraction = Some(0.5);
                reopened
                    .flowsheet
                    .set_spec(id, UnitSpec::Solids(SolidsSpec::Dryer(dryer)));
                assert_eq!(
                    reopened
                        .results
                        .as_ref()
                        .unwrap()
                        .unit_currency(id, &reopened.fingerprints()),
                    Currency::Stale
                );
            }
        }
    }
}
