use std::{ops::ControlFlow, path::Path};

use flowsheet_core::{StreamId, UnitId, UnitSpec, units::SolidsSpec};
use flowsheet_project::{Currency, Project, ResultSet, StreamResult, solve_project};

const COMPONENTS: usize = 8;
const CO2: usize = 0;
const FLUE: UnitId = UnitId(1);
const HYDROGEN: UnitId = UnitId(8);
const ASH: UnitId = UnitId(27);
const CYCLONE: UnitId = UnitId(29);
const BAGHOUSE: UnitId = UnitId(30);
const ESP: UnitId = UnitId(31);

fn project(mode: &str) -> Project {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../examples/stress-tests/calcium-looping-dusty-{mode}.flowsheet.json",
    ));
    Project::load(&path).unwrap()
}

fn solve(project: &Project) -> ResultSet {
    solve_project(
        project,
        &project.package.prepare().unwrap(),
        |_| ControlFlow::Continue(()),
        0,
    )
    .unwrap_or_else(|e| panic!("{e:?}"))
}

fn set_rate(project: &mut Project, rate: f64) {
    let co2 = project.feeds[&FLUE][CO2];
    for (id, flow) in [(FLUE, rate), (HYDROGEN, rate * co2)] {
        let UnitSpec::Feed {
            temperature_k,
            pressure_pa,
            ..
        } = project.flowsheet.unit(id).unwrap().spec
        else {
            panic!("expected fluid feed");
        };
        assert!(project.flowsheet.set_spec(
            id,
            UnitSpec::Feed {
                molar_flow_mol_s: Some(flow),
                temperature_k,
                pressure_pa,
            }
        ));
    }
    for id in [ASH, UnitId(23)] {
        let UnitSpec::ParticleFeed(mut feed) = project.flowsheet.unit(id).unwrap().spec.clone()
        else {
            panic!("expected solid feed");
        };
        for rate_kg_s in &mut feed.populations[0].dry_constituents[0].class_mass_kg_s {
            *rate_kg_s *= rate / 100.0;
        }
        assert!(project.flowsheet.set_spec(id, UnitSpec::ParticleFeed(feed)));
    }
}

fn bins(stream: &StreamResult) -> &[f64] {
    &stream.particle_populations[0].inventory.dry_constituents[0].class_mass_kg_s
}

fn gas(stream: &StreamResult, component: usize) -> f64 {
    stream.state.as_ref().map_or(0.0, |s| {
        s.mole_fractions[component] * stream.molar_flow_mol_s
    })
}

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual:.12e} != {expected:.12e}"
    );
}

fn check_case(results: &ResultSet, mode: &str) {
    let (co2_target, dust_limit_mg_m3, bag, esp) = match mode {
        "standard" => (
            0.95,
            10.0,
            ([0.85, 0.95, 0.98], 650.0),
            ([0.55, 0.75, 0.90], 140.0),
        ),
        "tight" => (
            0.98,
            1.0,
            ([0.94, 0.98, 0.99], 950.0),
            ([0.88, 0.94, 0.98], 210.0),
        ),
        _ => unreachable!("unexpected case mode"),
    };
    let stream = |id| &results.streams[&StreamId(id)];
    let report = |id| {
        results.units[&id]
            .solids_separation
            .as_ref()
            .unwrap()
            .dry_collection
            .as_ref()
            .unwrap()
    };
    let stack_fines = report(ESP).outlet_fines_kg_m3 * 1e6;
    let co2_grade = gas(stream(6), CO2) / (stream(6).molar_flow_mol_s - gas(stream(6), 3));
    assert!(co2_grade >= co2_target, "CO₂ grade {co2_grade}");
    assert!(
        (0.0..dust_limit_mg_m3).contains(&stack_fines) && stack_fines > 0.0,
        "stack dust {stack_fines} mg/m³"
    );
    let recycle = results.recycle.as_ref().unwrap();
    assert_eq!(
        recycle.tears.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        [13, 21]
    );
    assert!(recycle.max_scaled_residual <= 1e-10);
    assert!(stream(13).molar_flow_mol_s > 0.0);
    assert!(
        stream(21).particle_populations[0]
            .inventory
            .dry_constituents
            .iter()
            .all(|c| c.class_mass_kg_s[0] > 0.0)
    );
    for (id, (grade, loss)) in [(BAGHOUSE, bag), (ESP, esp)] {
        let dry = report(id);
        assert_eq!(
            dry.capture_by_bin["Fly ash surrogate"]["fly_ash_surrogate"],
            grade
        );
        assert_eq!(dry.pressure_drop_pa, loss);
        assert!(dry.inlet_velocity_m_s.is_none());
    }

    let carbonator = results.units[&UnitId(5)].calcium_stage.unwrap();
    let calciner = results.units[&UnitId(20)].calcium_stage.unwrap();
    assert!(carbonator.carbonation_mol_s > calciner.regeneration_mol_s);
    assert!(carbonator.sulfation_mol_s > 0.0 && calciner.regeneration_mol_s > 0.0);
    let shift = results.units[&UnitId(12)].reaction.as_ref().unwrap();
    assert!(shift.extents_mol_s[0] > 0.0);
    // External gas balance includes both reaction systems. Species converted to
    // or from the calcium solids appear as signed generation in the gas balance.
    let mut generation = shift.generation_mol_s.clone();
    generation[CO2] += calciner.regeneration_mol_s - carbonator.carbonation_mol_s;
    generation[5] -= 0.5 * carbonator.sulfation_mol_s;
    generation[7] -= carbonator.sulfation_mol_s;
    for (i, generated) in generation.into_iter().enumerate().take(COMPONENTS) {
        close(
            gas(stream(32), i) + gas(stream(11), i) + gas(stream(14), i),
            gas(stream(1), i) + gas(stream(7), i) + generated,
            2e-8,
        );
    }
    let purge = &stream(23).particle_populations[0]
        .inventory
        .dry_constituents;
    let solid = |id| {
        purge
            .iter()
            .find(|c| c.component == id)
            .unwrap()
            .class_mass_kg_s[0]
    };
    let carbonate = solid("calcium_carbonate") / 0.1000869;
    let sulfate = solid("calcium_sulfate") / 0.1361406;
    close(
        carbonate,
        carbonator.carbonation_mol_s - calciner.regeneration_mol_s,
        2e-8,
    );
    close(sulfate, carbonator.sulfation_mol_s, 2e-8);
    close(
        carbonate + sulfate + solid("calcium_oxide") / 0.056077,
        bins(stream(22))[0] / 0.056077,
        2e-8,
    );

    for (id, input, fines, catch) in [
        (CYCLONE, 27, 28, 29),
        (BAGHOUSE, 28, 30, 31),
        (ESP, 30, 32, 33),
    ] {
        let unit = &results.units[&id];
        let dry = report(id);
        assert!(unit.scaled_energy_residual.unwrap().abs() <= 2e-9);
        assert!(unit.particle_balance.as_ref().unwrap().max_scaled_residual <= 2e-9);
        let pressure = |sid| stream(sid).state.as_ref().unwrap().pressure_pa;
        close(
            pressure(input) - pressure(fines),
            dry.pressure_drop_pa,
            1e-8,
        );
        close(
            dry.outlet_fines_kg_s,
            bins(stream(fines)).iter().sum(),
            1e-14,
        );
        assert_eq!(stream(catch).molar_flow_mol_s, 0.0);
        let grades = &dry.capture_by_bin["Fly ash surrogate"]["fly_ash_surrogate"];
        for (i, &grade) in grades.iter().enumerate() {
            close(
                bins(stream(catch))[i],
                bins(stream(input))[i] * grade,
                1e-14,
            );
            close(
                bins(stream(fines))[i] + bins(stream(catch))[i],
                bins(stream(input))[i],
                1e-14,
            );
        }
    }
    for (bin, &fresh) in bins(stream(26)).iter().enumerate() {
        let out: f64 = [29, 31, 32, 33]
            .into_iter()
            .map(|id| bins(stream(id))[bin])
            .sum();
        close(out, fresh, 1e-14);
    }
}

#[test]
fn dusty_reacting_recycles_close_across_rates_and_product_grades() {
    for mode in ["standard", "tight"] {
        let mut previous = 0.0;
        for rate in [75.0, 100.0, 125.0] {
            let mut project = project(mode);
            set_rate(&mut project, rate);
            let results = solve(&project);
            check_case(&results, mode);
            let dry = results.units[&CYCLONE]
                .solids_separation
                .as_ref()
                .unwrap()
                .dry_collection
                .as_ref()
                .unwrap();
            assert!(dry.pressure_drop_pa > previous);
            previous = dry.pressure_drop_pa;
            println!(
                "{mode}, {rate} mol/s: cyclone velocity {:.4} m/s, loss {:.4} Pa, cyclone fines {:.6} mg/m³, stack {:.6} mg/m³",
                dry.inlet_velocity_m_s.unwrap(),
                dry.pressure_drop_pa,
                dry.outlet_fines_kg_m3 * 1e6,
                results.units[&ESP]
                    .solids_separation
                    .as_ref()
                    .unwrap()
                    .dry_collection
                    .as_ref()
                    .unwrap()
                    .outlet_fines_kg_m3
                    * 1e6
            );
        }
    }
}

#[test]
fn sized_reacting_cases_close_at_three_rates_and_rerate_at_design_point() {
    let granulator = UnitId(36);
    for (mode, count_ratio) in [("standard", 0.8), ("tight", 0.7)] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
            "../../examples/stress-tests/calcium-looping-sized-{mode}.flowsheet.json",
        ));
        for rate in [75.0, 100.0, 125.0] {
            let mut project = Project::load(&path).unwrap();
            set_rate(&mut project, rate);
            let design = solve(&project);
            check_case(&design, mode);
            let unit = design.units[&granulator].granulation.unwrap();
            close(unit.count_ratio, count_ratio, 1e-14);
            let catch = bins(&design.streams[&StreamId(29)]).iter().sum::<f64>();
            let seeds = bins(&design.streams[&StreamId(34)]);
            close(seeds[0], catch, 1e-15);
            assert_eq!(seeds[1..], [0.0, 0.0]);
            let product = bins(&design.streams[&StreamId(35)]);
            close(product.iter().sum(), catch, 1e-15);
            close(product[0] / catch, count_ratio * count_ratio, 1e-14);
            for id in [UnitId(35), granulator] {
                assert!(
                    design.units[&id]
                        .particle_balance
                        .as_ref()
                        .unwrap()
                        .max_scaled_residual
                        < 1e-12
                );
                assert!(design.units[&id].scaled_energy_residual.unwrap().abs() < 1e-12);
            }
            let UnitSpec::Solids(SolidsSpec::Granulator(mut spec)) =
                project.flowsheet.unit(granulator).unwrap().spec.clone()
            else {
                panic!("expected granulator specification");
            };
            spec.target_count_ratio = None;
            spec.residence_s = Some(unit.residence_s);
            project
                .flowsheet
                .set_spec(granulator, UnitSpec::Solids(SolidsSpec::Granulator(spec)));
            let rating = solve(&project);
            assert_eq!(rating.units[&granulator].granulation, Some(unit));
            assert_eq!(bins(&rating.streams[&StreamId(35)]), product);
        }
    }
}

#[test]
fn dusty_projects_save_reopen_and_invalidate_saved_results_after_grade_edit() {
    for mode in ["standard", "tight"] {
        let mut project = project(mode);
        let expected = solve(&project);
        project.results = Some(expected.clone());
        let path = std::env::temp_dir().join(format!(
            "thermo-dusty-{mode}-{}.flowsheet.json",
            std::process::id()
        ));
        project.save(&path).unwrap();
        let mut reopened = Project::load(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        let recomputed = solve(&reopened);
        for id in [CYCLONE, BAGHOUSE, ESP] {
            let saved = reopened.results.as_ref().unwrap();
            assert_eq!(
                saved.unit_currency(id, &reopened.fingerprints()),
                Currency::Current
            );
            assert_eq!(
                saved.units[&id].solids_separation,
                expected.units[&id].solids_separation
            );
            assert_eq!(
                recomputed.units[&id].solids_separation,
                expected.units[&id].solids_separation
            );
        }
        let UnitSpec::Solids(SolidsSpec::Baghouse(mut bag)) =
            reopened.flowsheet.unit(BAGHOUSE).unwrap().spec.clone()
        else {
            panic!("missing baghouse specification");
        };
        bag.capture_by_bin[0] -= 0.2;
        assert!(
            reopened
                .flowsheet
                .set_spec(BAGHOUSE, UnitSpec::Solids(SolidsSpec::Baghouse(bag)))
        );
        for id in [BAGHOUSE, ESP] {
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

#[test]
fn cyclone_responds_to_inlet_size_at_fixed_gas_rate_and_loading() {
    let mut project = project("standard");
    let base = solve(&project);
    let UnitSpec::ParticleFeed(mut ash) = project.flowsheet.unit(ASH).unwrap().spec.clone() else {
        panic!("missing fly ash feed");
    };
    ash.populations[0].dry_constituents[0].class_mass_kg_s = vec![0.00018, 0.00014, 0.00008];
    assert!(project.flowsheet.set_spec(ASH, UnitSpec::ParticleFeed(ash)));
    let finer = solve(&project);
    let base = base.units[&CYCLONE].solids_separation.as_ref().unwrap();
    let finer = finer.units[&CYCLONE].solids_separation.as_ref().unwrap();
    assert!(finer.dry_recovery_fraction < base.dry_recovery_fraction);
    let base = base.dry_collection.as_ref().unwrap();
    let finer = finer.dry_collection.as_ref().unwrap();
    assert_eq!(base.capture_by_bin, finer.capture_by_bin);
    close(base.pressure_drop_pa, finer.pressure_drop_pa, 1e-8);
    close(base.inlet_dust_kg_m3, finer.inlet_dust_kg_m3, 1e-12);
    assert!(finer.outlet_fines_kg_s > base.outlet_fines_kg_s);
}
