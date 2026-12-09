//! Boundary acceptance tests. The existing reacting stress projects exercise
//! the recycle and reaction paths separately.

use std::{collections::BTreeMap, ops::ControlFlow, path::Path};

use flowsheet_core::units::simple_logical::{
    AuditDirection::{In, Out},
    AuditReference, AuditSource, BalanceSpec, SimpleLogicalSpec,
};
use flowsheet_core::units::{
    SolidsSpec,
    solids::{ScreenSpec, SolidsSeparatorSpec},
};
use flowsheet_core::{
    DryConstituentSpec, ParticleFeedSpec, ParticlePopulationSpec, PortRef, PressureSpec,
    RecycleSolver, SolidPropertyInput, StreamId, UnitId, UnitKind, UnitSpec,
};
use flowsheet_project::{
    CubicVariantChoice, Currency, PackageSelection, Project, ResultSet, SolveFailure, solve_project,
};

const PRESSURE_PA: f64 = 200_000.0;
const WET_TEMPERATURE_K: f64 = 350.0;
const WATER_MOL_S: f64 = 2.0;
const METHANOL_MOL_S: f64 = 0.1;

fn solve(project: &Project) -> Result<ResultSet, SolveFailure> {
    solve_project(
        project,
        &project.package.prepare().unwrap(),
        |_| ControlFlow::Continue(()),
        123,
    )
}

fn custom() -> SolidPropertyInput {
    SolidPropertyInput {
        source: "Analytical test specification".into(),
        temperature_range_k: [280.0, 900.0],
        cp_j_kg_k: 800.0,
        density_kg_m3: Some(2600.0),
        formation_enthalpy_j_kg: None,
    }
}

fn feed_project(mixed: bool, target: UnitKind) -> (Project, UnitId, StreamId) {
    let package = PackageSelection::default_for(
        CubicVariantChoice::NrtlIdealGas,
        ["methanol", "water"].map(str::to_owned).to_vec(),
        "",
    );
    let mut project = Project::new(package);
    let feed = project.flowsheet.add_unit(UnitKind::Feed);
    let target = project.flowsheet.add_unit(target);
    let population = ParticlePopulationSpec {
        name: "Screen feed".into(),
        temperature_k: if mixed { WET_TEMPERATURE_K } else { 300.0 },
        mesh_edges_m: vec![0.0, 0.0002, 0.001, 0.002],
        dry_constituents: vec![
            DryConstituentSpec {
                component: "test_mineral".into(),
                class_mass_kg_s: vec![0.2, 0.25, 0.35],
                properties: Some(custom()),
            },
            DryConstituentSpec {
                component: "calcium_oxide".into(),
                class_mass_kg_s: vec![0.0, 0.1, 0.1],
                properties: None,
            },
        ],
        retained_liquid_kg_s: if mixed {
            BTreeMap::from([
                ("water".into(), WATER_MOL_S * 0.01801528),
                ("methanol".into(), METHANOL_MOL_S * 0.03204186),
            ])
        } else {
            BTreeMap::new()
        },
    };
    project.flowsheet.set_spec(
        feed,
        UnitSpec::ParticleFeed(ParticleFeedSpec {
            carrier_temperature_k: mixed.then_some(420.0),
            pressure_pa: mixed.then_some(PRESSURE_PA),
            carrier_molar_flow_mol_s: if mixed { 10.0 } else { 0.0 },
            populations: vec![
                population,
                ParticlePopulationSpec {
                    dry_constituents: vec![DryConstituentSpec {
                        component: "test_mineral".into(),
                        class_mass_kg_s: vec![0.5],
                        properties: Some(custom()),
                    }],
                    temperature_k: 398.15,
                    ..ParticlePopulationSpec::bulk("Bulk addition".into())
                },
            ],
        }),
    );
    if mixed {
        project.feeds.insert(feed, vec![1.0, 0.0]);
    }
    if project.flowsheet.unit(target).unwrap().kind == UnitKind::Valve {
        project.flowsheet.set_spec(
            target,
            UnitSpec::Valve {
                pressure: PressureSpec::OutletPressure(Some(100_000.0)),
            },
        );
        let product = project.flowsheet.add_unit(UnitKind::Product);
        project
            .flowsheet
            .connect(PortRef::new(target, 1), PortRef::new(product, 0))
            .unwrap();
    }
    let stream = project
        .flowsheet
        .connect(PortRef::new(feed, 0), PortRef::new(target, 0))
        .unwrap();
    (project, feed, stream)
}

fn close(a: f64, b: f64, atol: f64) {
    assert!(
        (a - b).abs() <= atol,
        "{a} ≠ {b} (absolute tolerance {atol})"
    );
}

#[test]
fn dry_and_mixed_feeds_preserve_inventory_and_energy_through_file_round_trip() {
    for mixed in [false, true] {
        let (mut project, feed, id) = feed_project(mixed, UnitKind::Product);
        let package = project.package.prepare().unwrap();
        let result = solve(&project).unwrap();
        let s = &result.streams[&id];
        let [sized, bulk] = s.particle_populations.as_slice() else {
            panic!("two populations")
        };
        let temperature = sized.inventory.temperature_k;
        assert_eq!(temperature, if mixed { WET_TEMPERATURE_K } else { 300.0 });
        for (&actual, expected) in sized
            .bin_mass_fractions
            .as_ref()
            .unwrap()
            .iter()
            .zip([0.2, 0.35, 0.45])
        {
            close(actual, expected, 1e-14);
        }
        assert_eq!(bulk.bin_mass_fractions, None);
        close(sized.dry_mass_flow_kg_s, 1.0, 1e-14);
        close(bulk.dry_mass_flow_kg_s, 0.5, 1e-14);
        close(bulk.dry_enthalpy_flow_w, 40_000.0, 1e-8);
        let cao = &sized.dry_properties["calcium_oxide"];
        assert!(cao.source.contains("NIST"));
        assert_eq!(cao.density_kg_m3, None);
        if !mixed {
            // Independent JANAF check at 300 K anchored to the table's 298.15 K reference.
            close(cao.sensible_enthalpy_j_kg, 0.078e3 / 0.056077, 30.0);
        }
        let dry_h =
            (temperature - 298.15) * 0.8 * 800.0 + 0.2 * cao.sensible_enthalpy_j_kg + 40_000.0;
        if mixed {
            let retained_state = sized.retained_liquid_state.as_ref().unwrap();
            assert_eq!(retained_state.validity, "within declared domain");
            assert!(retained_state.inferred_regression_interval);
            let components = package.package().formation_components().unwrap();
            let retained = &sized.inventory.retained_liquid_kg_s;
            let water = retained["water"] / components[1].molar_mass().value();
            let methanol = retained["methanol"] / components[0].molar_mass().value();
            let n = water + methanol;
            let liquid = package
                .package()
                .tp(&[methanol / n, water / n], temperature, PRESSURE_PA)
                .unwrap();
            let carrier = package
                .package()
                .tp(&[1.0, 0.0], 420.0, PRESSURE_PA)
                .unwrap();
            close(s.molar_flow_mol_s, 10.0, 1e-14);
            close(
                s.mass_flow_kg_s,
                1.5 + 10.0 * carrier.molar_mass_kg_mol() + retained.values().sum::<f64>(),
                1e-12,
            );
            close(sized.retained_enthalpy_flow_w, n * liquid.enthalpy(), 1e-8);
            close(
                s.enthalpy_flow_w.unwrap(),
                dry_h + 10.0 * carrier.enthalpy() + n * liquid.enthalpy(),
                1e-8,
            );
            assert_eq!(s.state.as_ref().unwrap().mole_fractions, [1.0, 0.0]);
        } else {
            assert_eq!(s.molar_flow_mol_s, 0.0);
            assert!(s.state.is_none());
            assert!(project.feed_compositions().unwrap().is_empty());
            close(s.mass_flow_kg_s, 1.5, 1e-14);
            close(s.enthalpy_flow_w.unwrap(), dry_h, 1e-8);
        }
        project.results = Some(result.clone());
        let path = std::env::temp_dir().join(format!(
            "particle-feed-{}-{mixed}.flowsheet.json",
            std::process::id()
        ));
        project.save(&path).unwrap();
        drop(project);
        let mut reopened = Project::load(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(
            reopened.results.as_ref().unwrap().streams[&id],
            result.streams[&id]
        );
        assert_eq!(solve(&reopened).unwrap().streams[&id], result.streams[&id]);
        let UnitSpec::ParticleFeed(mut changed) =
            reopened.flowsheet.unit(feed).unwrap().spec.clone()
        else {
            panic!("particle feed")
        };
        changed.populations[0].dry_constituents[0].class_mass_kg_s[0] += 0.1;
        reopened
            .flowsheet
            .set_spec(feed, UnitSpec::ParticleFeed(changed));
        let fps = reopened.fingerprints();
        assert_eq!(
            reopened
                .results
                .as_ref()
                .unwrap()
                .stream_currency(&reopened.flowsheet, id, &fps),
            Currency::Stale
        );
    }
}

#[test]
fn zero_particle_mass_has_no_psd_and_missing_or_out_of_range_data_fails() {
    let (mut project, id, stream) = feed_project(false, UnitKind::Product);
    let UnitSpec::ParticleFeed(mut feed) = project.flowsheet.unit(id).unwrap().spec.clone() else {
        panic!("particle feed")
    };
    feed.populations.truncate(1);
    let set = |p: &mut Project, spec: &ParticleFeedSpec| {
        p.flowsheet
            .set_spec(id, UnitSpec::ParticleFeed(spec.clone()));
    };
    feed.populations[0].dry_constituents[0].properties = None;
    set(&mut project, &feed);
    let missing = solve(&project).unwrap_err();
    assert_eq!(missing.unit, Some(id));
    assert!(
        missing
            .message
            .contains("missing parameter: solid properties for test_mineral")
    );
    feed.populations[0].dry_constituents[0].properties = Some(custom());
    feed.populations[0].temperature_k = 275.0;
    set(&mut project, &feed);
    assert!(
        solve(&project)
            .unwrap_err()
            .message
            .contains("outside validity domain")
    );
    for dry in &mut feed.populations[0].dry_constituents {
        dry.class_mass_kg_s.fill(0.0);
    }
    set(&mut project, &feed);
    let result = solve(&project).unwrap();
    let r = &result.streams[&stream];
    assert_eq!(r.mass_flow_kg_s, 0.0);
    assert_eq!(r.enthalpy_flow_w, Some(0.0));
    assert_eq!(r.particle_populations[0].bin_mass_fractions, None);
    assert_eq!(r.particle_populations[0].inventory.mesh_edges_m.len(), 4);
}

#[test]
fn a_fluid_only_valve_rejects_flowing_particles() {
    let (project, _, _) = feed_project(false, UnitKind::Valve);
    let e = solve(&project).unwrap_err();
    assert_eq!(e.unit, Some(UnitId(2)));
    assert!(
        e.message
            .contains("unsupported particle or retained-liquid input")
    );
}

#[test]
fn existing_fluid_project_still_recalculates_on_its_saved_basis() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/demonstration.flowsheet.json");
    let project = Project::load(&path).unwrap();
    let previous = solve(&flowsheet_project::demonstration(
        CubicVariantChoice::PengRobinsonBostonMathias,
    ))
    .unwrap();
    let results = solve(&project).unwrap();
    for (id, stream) in results.streams {
        let prior = &previous.streams[&id];
        assert_eq!(stream.fingerprint, prior.fingerprint);
        close(stream.molar_flow_mol_s, prior.molar_flow_mol_s, 1e-9);
        close(stream.mass_flow_kg_s, prior.mass_flow_kg_s, 1e-9);
        match (&stream.state, &prior.state) {
            (Some(current), Some(saved)) => close(current.temperature_k, saved.temperature_k, 1e-8),
            (None, None) => {}
            _ => panic!("legacy stream {id} changed phase availability"),
        }
        assert!(stream.particle_populations.is_empty());
    }
}

fn connect(project: &mut Project, from: UnitId, fp: usize, to: UnitId, tp: usize) -> StreamId {
    project
        .flowsheet
        .connect(PortRef::new(from, fp), PortRef::new(to, tp))
        .unwrap()
}

fn audit(project: &mut Project, inputs: &[StreamId], output: StreamId) -> UnitId {
    let audit = project.flowsheet.add_unit(UnitKind::Balance);
    let references = inputs
        .iter()
        .map(|&id| AuditReference {
            source: AuditSource::Material(id),
            direction: In,
        })
        .chain([AuditReference {
            source: AuditSource::Material(output),
            direction: Out,
        }])
        .collect();
    project.flowsheet.set_spec(
        audit,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::Balance(BalanceSpec::Audit {
            references,
        })),
    );
    audit
}

#[test]
fn mixer_adds_class_masses_and_conserves_reference_enthalpy() {
    for mixed in [false, true] {
        let (mut project, first, inlet) = feed_project(mixed, UnitKind::Mixer);
        let mixer = project.flowsheet.stream(inlet).unwrap().to.unit;
        let second = project.flowsheet.add_unit(UnitKind::Feed);
        let UnitSpec::ParticleFeed(mut second_spec) =
            project.flowsheet.unit(first).unwrap().spec.clone()
        else {
            panic!("particle feed")
        };
        second_spec.populations.truncate(1);
        second_spec.populations[0].temperature_k = if mixed { 355.0 } else { 330.0 };
        second_spec.populations[0].dry_constituents[0].class_mass_kg_s = vec![0.4, 0.1, 0.0];
        second_spec.populations[0].dry_constituents[1].class_mass_kg_s = vec![0.05, 0.0, 0.15];
        if mixed {
            let retained = &mut second_spec.populations[0].retained_liquid_kg_s;
            *retained.get_mut("water").unwrap() *= 2.0;
            *retained.get_mut("methanol").unwrap() *= 3.0;
            second_spec.pressure_pa = Some(2.5e5);
            second_spec.carrier_temperature_k = Some(400.0);
            project.feeds.insert(second, vec![0.8, 0.2]);
        }
        project
            .flowsheet
            .set_spec(second, UnitSpec::ParticleFeed(second_spec.clone()));
        let second_inlet = connect(&mut project, second, 0, mixer, 1);
        let product = project.flowsheet.add_unit(UnitKind::Product);
        let outlet = connect(&mut project, mixer, 2, product, 0);
        let balance_unit = audit(&mut project, &[inlet, second_inlet], outlet);
        let result = solve(&project).unwrap();
        let output = &result.streams[&outlet];
        let sized = output
            .particle_populations
            .iter()
            .find(|p| p.inventory.name == "Screen feed")
            .unwrap();
        for dry in &sized.inventory.dry_constituents {
            let expected = match dry.component.as_str() {
                "test_mineral" => [0.6, 0.35, 0.35],
                "calcium_oxide" => [0.05, 0.1, 0.25],
                id => panic!("unexpected constituent {id}"),
            };
            for (&mass, expected) in dry.class_mass_kg_s.iter().zip(expected) {
                close(mass, expected, 1e-14);
            }
        }
        close(sized.dry_mass_flow_kg_s, 1.7, 1e-14);
        for (&actual, mass) in sized
            .bin_mass_fractions
            .as_ref()
            .unwrap()
            .iter()
            .zip([0.65, 0.45, 0.60])
        {
            close(actual, mass / 1.7, 1e-14);
        }
        let expected_energy = [inlet, second_inlet]
            .into_iter()
            .map(|id| result.streams[&id].enthalpy_flow_w.unwrap())
            .sum();
        close(output.enthalpy_flow_w.unwrap(), expected_energy, 5e-5);
        for id in [mixer, balance_unit] {
            let unit = &result.units[&id];
            assert!(unit.warnings.is_empty(), "{:?}", unit.warnings);
            let balance = unit.particle_balance.as_ref().unwrap();
            assert!(balance.max_scaled_residual < 1e-12);
            assert!(unit.scaled_energy_residual.unwrap().abs() < 2e-9);
            for p in &balance.populations {
                assert!(
                    p.dry_kg_s
                        .values()
                        .flatten()
                        .chain(p.retained_liquid_kg_s.values())
                        .all(|v| v.abs() < 1e-13)
                );
            }
        }
        project.results = Some(result.clone());
        let path = std::env::temp_dir().join(format!(
            "particle-mixer-{}-{mixed}.flowsheet.json",
            std::process::id()
        ));
        project.save(&path).unwrap();
        let reopened = Project::load(&path).unwrap().results.unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(
            reopened.units[&balance_unit].particle_balance,
            result.units[&balance_unit].particle_balance
        );
        project.results = None;
        if mixed {
            close(output.molar_flow_mol_s, 20.0, 1e-14);
            let carrier = output.state.as_ref().unwrap();
            close(carrier.pressure_pa, PRESSURE_PA, 1e-10);
            close(carrier.mole_fractions[1], 0.1, 1e-14);
            close(
                sized.retained_liquid_state.as_ref().unwrap().pressure_pa,
                PRESSURE_PA,
                1e-10,
            );
            close(
                sized.inventory.retained_liquid_kg_s["water"],
                3.0 * WATER_MOL_S * 0.01801528,
                1e-14,
            );
            close(
                sized.inventory.retained_liquid_kg_s["methanol"],
                4.0 * METHANOL_MOL_S * 0.03204186,
                1e-14,
            );
        } else {
            assert!(output.state.is_none());
            assert!(sized.retained_liquid_state.is_none());
            assert!((300.0..330.0).contains(&sized.inventory.temperature_k));
        }

        second_spec.populations[0].mesh_edges_m[1] *= 2.0;
        project
            .flowsheet
            .set_spec(second, UnitSpec::ParticleFeed(second_spec));
        let failure = solve(&project).unwrap_err();
        assert_eq!(failure.unit, Some(mixer));
        assert!(failure.message.contains("incompatible meshes"));
    }
}

#[test]
fn mixer_rejects_carrier_on_incompatible_enthalpy_reference() {
    let (mut project, _, inlet) = feed_project(false, UnitKind::Mixer);
    project.package = PackageSelection::default_for(
        CubicVariantChoice::Gerg2008,
        ["methane", "ethane"].map(str::to_owned).to_vec(),
        "",
    );
    let mixer = project.flowsheet.stream(inlet).unwrap().to.unit;
    let gas = project.flowsheet.add_unit(UnitKind::Feed);
    project.flowsheet.set_spec(
        gas,
        UnitSpec::Feed {
            temperature_k: Some(310.0),
            pressure_pa: Some(500_000.0),
            molar_flow_mol_s: Some(1.0),
        },
    );
    project.feeds.insert(gas, vec![0.95, 0.05]);
    connect(&mut project, gas, 0, mixer, 1);
    let product = project.flowsheet.add_unit(UnitKind::Product);
    connect(&mut project, mixer, 2, product, 0);
    let failure = solve(&project).unwrap_err();
    assert_eq!(failure.unit, Some(mixer));
    assert!(
        failure
            .message
            .contains("pure ideal-gas zeros at 298.15 K and 1 bar"),
        "{}",
        failure.message
    );
}

#[test]
fn mixer_splitter_recycle_from_empty_matches_analytical_class_flows() {
    check_mixer_splitter_particle_recycle(RecycleSolver::Wegstein);
}

#[test]
fn broyden_preserves_particle_inventories_in_mixed_and_dry_recycles() {
    check_mixer_splitter_particle_recycle(RecycleSolver::Broyden);
}

fn check_mixer_splitter_particle_recycle(solver: RecycleSolver) {
    for mixed in [false, true] {
        let (mut project, _, feed) = feed_project(mixed, UnitKind::Mixer);
        project.recycle_solver = solver;
        let mixer = project.flowsheet.stream(feed).unwrap().to.unit;
        let splitter = project.flowsheet.add_unit(UnitKind::Splitter);
        let product = project.flowsheet.add_unit(UnitKind::Product);
        let circulating = connect(&mut project, mixer, 2, splitter, 0);
        let recycle = connect(&mut project, splitter, 1, mixer, 1);
        let exit = connect(&mut project, splitter, 2, product, 0);
        let balance = audit(&mut project, &[feed], exit);
        for fraction in [0.4, 0.0] {
            project.flowsheet.set_spec(
                splitter,
                UnitSpec::Splitter {
                    fraction_to_first: Some(fraction),
                },
            );
            let result = solve(&project).unwrap();
            let closure = result.recycle.as_ref().unwrap();
            assert!(closure.max_scaled_residual <= 1e-8);
            assert_eq!(closure.tears[0].0, recycle.0);
            assert!(result.units[&balance].warnings.is_empty());
            let fresh = &result.streams[&feed];
            for (id, ratio) in [
                (circulating, 1.0 / (1.0 - fraction)),
                (recycle, fraction / (1.0 - fraction)),
                (exit, 1.0),
            ] {
                let stream = &result.streams[&id];
                close(
                    stream.molar_flow_mol_s,
                    fresh.molar_flow_mol_s * ratio,
                    2e-7,
                );
                close(
                    stream.enthalpy_flow_w.unwrap(),
                    fresh.enthalpy_flow_w.unwrap() * ratio,
                    3e-3,
                );
                for actual in &stream.particle_populations {
                    let expected = fresh
                        .particle_populations
                        .iter()
                        .find(|p| p.inventory.name == actual.inventory.name)
                        .unwrap();
                    for dry in &actual.inventory.dry_constituents {
                        let source = expected
                            .inventory
                            .dry_constituents
                            .iter()
                            .find(|c| c.component == dry.component)
                            .unwrap();
                        for (&mass, &before) in
                            dry.class_mass_kg_s.iter().zip(&source.class_mass_kg_s)
                        {
                            close(mass, ratio * before, 2e-8);
                        }
                    }
                    for (id, mass) in &actual.inventory.retained_liquid_kg_s {
                        close(
                            *mass,
                            ratio * expected.inventory.retained_liquid_kg_s[id],
                            2e-9,
                        );
                    }
                    if ratio == 0.0 {
                        assert_eq!(actual.bin_mass_fractions, None);
                        assert!(actual.retained_liquid_state.is_none());
                    }
                }
            }
        }
    }
}

fn separation_project(kind: UnitKind, mixed: bool) -> (Project, UnitId, UnitId, [StreamId; 3]) {
    let (mut project, feed, inlet) = feed_project(mixed, kind);
    let unit = project.flowsheet.stream(inlet).unwrap().to.unit;
    let [first, second] = [1, 2].map(|port| {
        let product = project.flowsheet.add_unit(UnitKind::Product);
        connect(&mut project, unit, port, product, 0)
    });
    (project, feed, unit, [inlet, first, second])
}

fn screen_spec(recoveries: Vec<f64>) -> UnitSpec {
    UnitSpec::Solids(SolidsSpec::Screen(ScreenSpec {
        oversize_recovery_by_bin: recoveries,
    }))
}

fn separator_spec(recovery: f64) -> UnitSpec {
    UnitSpec::Solids(SolidsSpec::SolidsSeparator(SolidsSeparatorSpec {
        solids_recovery: Some(recovery),
    }))
}

#[test]
fn legacy_unspecified_solids_records_keep_their_ports_and_need_specs() {
    for (kind, identifier, missing) in [
        (
            UnitKind::SolidsSeparator,
            "solids_separator",
            "solids recovery",
        ),
        (UnitKind::Screen, "screen", "oversize recovery by bin"),
    ] {
        let (project, _, unit, _) = separation_project(kind, false);
        let saved: serde_json::Value = serde_json::from_str(&project.to_json().unwrap()).unwrap();
        let record = saved["units"]
            .as_array()
            .unwrap()
            .iter()
            .find(|record| record["id"] == unit.0)
            .unwrap();
        assert_eq!(
            record["spec"],
            serde_json::json!({ "type": "solids", "unit": { "kind": identifier } })
        );
        let reopened = Project::from_json(&saved.to_string()).unwrap();
        let restored = reopened.flowsheet.unit(unit).unwrap();
        assert_eq!(restored.kind, kind);
        assert_eq!(
            restored.ports(),
            project.flowsheet.unit(unit).unwrap().ports()
        );
        assert!(restored.issues().iter().any(|issue| {
            issue.field == missing && issue.problem == flowsheet_core::SpecProblem::Missing
        }));
    }
}

fn check_separation_balance(results: &ResultSet, unit: UnitId, ports: [StreamId; 3]) {
    let r = &results.units[&unit];
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert!(r.max_scaled_component_residual.unwrap() <= 1e-12);
    assert!(r.particle_balance.as_ref().unwrap().max_scaled_residual <= 1e-12);
    assert!(r.scaled_energy_residual.unwrap().abs() <= 1e-12);
    let [inlet, first, second] = ports.map(|id| &results.streams[&id]);
    close(
        inlet.mass_flow_kg_s,
        first.mass_flow_kg_s + second.mass_flow_kg_s,
        1e-12,
    );
    close(
        inlet.enthalpy_flow_w.unwrap(),
        first.enthalpy_flow_w.unwrap() + second.enthalpy_flow_w.unwrap(),
        1e-8,
    );
}

fn reopen_separation(
    mut project: Project,
    results: &ResultSet,
    unit: UnitId,
    ports: [StreamId; 3],
) -> Project {
    let spec = project.flowsheet.unit(unit).unwrap().spec.clone();
    project.results = Some(results.clone());
    let path = std::env::temp_dir().join(format!(
        "particle-separation-{}-{}.flowsheet.json",
        std::process::id(),
        project.flowsheet.unit(unit).unwrap().kind.label()
    ));
    project.save(&path).unwrap();
    drop(project);
    let reopened = Project::load(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(reopened.flowsheet.unit(unit).unwrap().spec, spec);
    assert_eq!(
        reopened
            .results
            .as_ref()
            .unwrap()
            .unit_currency(unit, &reopened.fingerprints()),
        Currency::Current
    );
    for verified in [
        reopened.results.as_ref().unwrap(),
        &solve(&reopened).unwrap(),
    ] {
        assert_eq!(verified.units[&unit], results.units[&unit]);
        for id in ports {
            assert_eq!(verified.streams[&id], results.streams[&id]);
        }
    }
    reopened
}

#[test]
fn screen_matches_locked_report_and_changed_particle_distribution() {
    use serde_json::Value;

    let expected: Value = serde_json::from_str(include_str!(
        "../../../validation/solids/references/expected.json"
    ))
    .unwrap();
    let manifest: Value = serde_json::from_str(include_str!(
        "../../../validation/solids/references/manifest.json"
    ))
    .unwrap();
    let array = |value: &Value| serde_json::from_value::<Vec<f64>>(value.clone()).unwrap();
    let grade = array(&manifest["split"]["coarse_collection_fraction"]);
    let (mut project, feed, unit, ports) = separation_project(UnitKind::Screen, false);
    let UnitSpec::ParticleFeed(mut input) = project.flowsheet.unit(feed).unwrap().spec.clone()
    else {
        panic!("particle feed")
    };
    // The report specifies only bin order. The regular feed helper supplies
    // arbitrary physical bin edges for the native project.
    input.populations.truncate(1);
    input.populations[0].dry_constituents.truncate(1);

    for case in ["report", "changed_feed", "zero_coarse"] {
        let e = &expected["split"][case];
        input.populations[0].dry_constituents[0].class_mass_kg_s = array(&e["feed_kg_s"]);
        project
            .flowsheet
            .set_spec(feed, UnitSpec::ParticleFeed(input.clone()));
        project.flowsheet.set_spec(
            unit,
            screen_spec(if case == "zero_coarse" {
                vec![0.0; 3]
            } else {
                grade.clone()
            }),
        );
        let results = solve(&project).unwrap();
        check_separation_balance(&results, unit, ports);
        for (port, mass, psd) in [
            (1, "coarse_kg_s", "coarse_psd_mass_fraction"),
            (2, "fines_kg_s", "fines_psd_mass_fraction"),
        ] {
            let p = &results.streams[&ports[port]].particle_populations[0];
            let actual = &p.inventory.dry_constituents[0].class_mass_kg_s;
            let expected_masses = array(&e[mass]);
            assert_eq!(actual.len(), expected_masses.len());
            for (&actual, expected) in actual.iter().zip(expected_masses) {
                close(actual, expected, 1e-12);
            }
            if e[psd].is_null() {
                assert_eq!(p.bin_mass_fractions, None);
                assert_eq!(p.dry_mass_flow_kg_s, 0.0);
            } else {
                for (&actual, expected) in p
                    .bin_mass_fractions
                    .as_ref()
                    .unwrap()
                    .iter()
                    .zip(array(&e[psd]))
                {
                    close(actual, expected, 1e-12);
                }
            }
        }
        let recovery = results.units[&unit].solids_separation.as_ref().unwrap();
        let expected_recovery = e["coarse_recovery_fraction"].as_f64().unwrap();
        close(
            recovery.dry_recovery_fraction.unwrap(),
            expected_recovery,
            1e-12,
        );
        close(
            recovery.constituent_recovery_fractions["test_mineral"].unwrap(),
            expected_recovery,
            1e-12,
        );
        if case == "report" {
            project = reopen_separation(project, &results, unit, ports);
            project.flowsheet.set_spec(unit, screen_spec(vec![1.0; 3]));
            assert_eq!(
                project
                    .results
                    .as_ref()
                    .unwrap()
                    .unit_currency(unit, &project.fingerprints()),
                Currency::Stale
            );
            let all_coarse = solve(&project).unwrap();
            let p = &all_coarse.streams[&ports[2]].particle_populations[0];
            assert_eq!(p.inventory.dry_constituents[0].class_mass_kg_s, [0.0; 3]);
            assert_eq!(p.bin_mass_fractions, None);
        }
    }
    input.populations[0].dry_constituents[0]
        .class_mass_kg_s
        .fill(0.0);
    project
        .flowsheet
        .set_spec(feed, UnitSpec::ParticleFeed(input));
    let zero = solve(&project).unwrap();
    let recovery = zero.units[&unit].solids_separation.as_ref().unwrap();
    assert_eq!(recovery.dry_recovery_fraction, None);
    assert_eq!(
        recovery.constituent_recovery_fractions["test_mineral"],
        None
    );
}

#[test]
fn bulk_separator_preserves_meshes_and_routes_carrier_and_retained_liquid() {
    let (mut project, _, unit, ports) = separation_project(UnitKind::SolidsSeparator, true);
    project.flowsheet.set_spec(unit, separator_spec(0.7));
    let results = solve(&project).unwrap();
    check_separation_balance(&results, unit, ports);
    let [feed, fluid, recovered] = ports.map(|id| &results.streams[&id]);
    assert_eq!(feed.state, fluid.state);
    assert_eq!(feed.molar_flow_mol_s, fluid.molar_flow_mol_s);
    assert_eq!(recovered.molar_flow_mol_s, 0.0);
    assert!(recovered.state.is_none());
    for (stream, fraction) in [(fluid, 0.3), (recovered, 0.7)] {
        for (before, after) in feed
            .particle_populations
            .iter()
            .zip(&stream.particle_populations)
        {
            assert_eq!(before.inventory.mesh_edges_m, after.inventory.mesh_edges_m);
            for (a, b) in before
                .inventory
                .dry_constituents
                .iter()
                .zip(&after.inventory.dry_constituents)
            {
                for (&mass, &split) in a.class_mass_kg_s.iter().zip(&b.class_mass_kg_s) {
                    close(split, mass * fraction, 1e-14);
                }
            }
            for (id, mass) in &before.inventory.retained_liquid_kg_s {
                close(
                    after.inventory.retained_liquid_kg_s[id],
                    mass * fraction,
                    1e-14,
                );
            }
        }
    }
    let recovery = results.units[&unit].solids_separation.as_ref().unwrap();
    close(recovery.dry_recovery_fraction.unwrap(), 0.7, 1e-14);
    for id in ["calcium_oxide", "test_mineral"] {
        close(
            recovery.constituent_recovery_fractions[id].unwrap(),
            0.7,
            1e-14,
        );
    }
    let mut project = reopen_separation(project, &results, unit, ports);
    project.flowsheet.set_spec(unit, separator_spec(1.0));
    let results = solve(&project).unwrap();
    let fluid = &results.streams[&ports[1]];
    assert!(fluid.particle_populations.iter().all(|p| {
        p.dry_mass_flow_kg_s == 0.0
            && p.bin_mass_fractions.is_none()
            && p.retained_liquid_state.is_none()
    }));
}

#[test]
fn screen_rejects_unknown_particle_sizes_and_invalid_grade_definitions() {
    let (mut project, feed, unit, ports) = separation_project(UnitKind::Screen, true);
    project
        .flowsheet
        .set_spec(unit, screen_spec(vec![0.1, 0.5, 0.9]));
    let e = solve(&project).unwrap_err();
    assert_eq!(e.unit, Some(unit));
    assert!(
        e.message
            .contains("'Bulk addition' has unknown particle size")
    );
    let UnitSpec::ParticleFeed(mut input) = project.flowsheet.unit(feed).unwrap().spec.clone()
    else {
        panic!("particle feed")
    };
    input.populations.truncate(1);
    project
        .flowsheet
        .set_spec(feed, UnitSpec::ParticleFeed(input.clone()));
    let results = solve(&project).unwrap();
    check_separation_balance(&results, unit, ports);
    let recovery = results.units[&unit].solids_separation.as_ref().unwrap();
    close(
        recovery.constituent_recovery_fractions["test_mineral"].unwrap(),
        0.46 / 0.8,
        1e-14,
    );
    close(
        recovery.constituent_recovery_fractions["calcium_oxide"].unwrap(),
        0.14 / 0.2,
        1e-14,
    );
    let [feed_stream, coarse, fines] = ports.map(|id| &results.streams[&id]);
    assert_eq!(feed_stream.state, fines.state);
    assert_eq!(coarse.molar_flow_mol_s, 0.0);
    close(
        coarse.particle_populations[0].retained_mass_flow_kg_s,
        0.6 * feed_stream.particle_populations[0].retained_mass_flow_kg_s,
        1e-14,
    );

    let mut other_mesh = input.populations[0].clone();
    other_mesh.name = "Other mesh".into();
    other_mesh.mesh_edges_m[1] *= 2.0;
    input.populations.push(other_mesh);
    project
        .flowsheet
        .set_spec(feed, UnitSpec::ParticleFeed(input));
    let e = solve(&project).unwrap_err();
    assert_eq!(e.unit, Some(unit));
    assert!(e.message.contains("'Other mesh' has different bin edges"));
    project.flowsheet.set_spec(unit, screen_spec(vec![0.5]));
    let e = solve(&project).unwrap_err();
    assert_eq!(e.unit, Some(unit));
    assert!(
        e.message
            .contains("has 3 bins but 1 recoveries were specified")
    );
    project
        .flowsheet
        .set_spec(unit, screen_spec(vec![0.0, 0.5, 1.01]));
    assert!(project.flowsheet.diagnostics().iter().any(|d| {
        d.message.contains("oversize recovery by bin")
            && d.message.contains("must be between 0 and 1")
    }));
}
