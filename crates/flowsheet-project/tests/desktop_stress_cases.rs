//! Solve and round-trip the reacting stress projects across throughput, quality and dispatch modes.
use std::{ops::ControlFlow, path::Path};

use flowsheet_core::{UnitId, UnitKind, UnitSpec};
use flowsheet_project::revision_diff::compare_projects;
use flowsheet_project::revision_export::issued_record_json;
use flowsheet_project::revisions::{RevisionStore, sha256};
use flowsheet_project::study_run::{
    RunCapture, RunOutcome, RunResult, list_runs, run_baseline, run_result,
};
use flowsheet_project::{
    Project, RecycleStudySeed, ResultSet, StreamResult, solve_project,
    solve_project_with_recycle_seed,
};

fn stream<'a>(project: &Project, result: &'a ResultSet, name: &str) -> &'a StreamResult {
    let edge = project
        .flowsheet
        .streams()
        .find(|s| s.name == name)
        .unwrap();
    &result.streams[&edge.id]
}

fn scale_feeds(project: &mut Project, factor: f64) -> Vec<f64> {
    let mut input = vec![0.0; project.package.components.len()];
    for (&id, fractions) in &project.feeds {
        let mut spec = project.flowsheet.unit(id).unwrap().spec.clone();
        let UnitSpec::Feed {
            molar_flow_mol_s: Some(ref mut rate),
            ..
        } = spec
        else {
            panic!("expected a specified feed rate")
        };
        *rate *= factor;
        for (total, fraction) in input.iter_mut().zip(fractions) {
            *total += *rate * fraction;
        }
        assert!(project.flowsheet.set_spec(id, spec));
    }
    input
}

fn check_balance(project: &Project, result: &ResultSet, available: &[f64]) {
    let mut output = vec![0.0; available.len()];
    for edge in project
        .flowsheet
        .streams()
        .filter(|s| project.flowsheet.unit(s.to.unit).unwrap().kind == UnitKind::Product)
    {
        let outlet = &result.streams[&edge.id];
        assert!(outlet.molar_flow_mol_s > 0.0);
        for (total, fraction) in output
            .iter_mut()
            .zip(&outlet.state.as_ref().unwrap().mole_fractions)
        {
            *total += outlet.molar_flow_mol_s * fraction;
        }
    }
    for (feed, products) in available.iter().zip(output) {
        assert!(
            (feed - products).abs() < 1e-7 * feed.max(1.0),
            "component balance: {feed} in, {products} out"
        );
    }
}

struct Scenario {
    name: &'static str,
    product: &'static str,
    component: &'static str,
    purity_limits: [f64; 2],
    upset_feed: &'static [f64],
    reactor: UnitId,
    divider: UnitId,
    conversion: f64,
    load_limit: f64,
    load: fn(&Project, &ResultSet) -> f64,
}

fn compare_defaults(project: &Project, name: &str, mode: &str, factor: f64, upset: bool) {
    use flowsheet_core::{RecycleMethod, RecycleOptions};
    let package = project.package.prepare().unwrap();
    let feeds = project.feed_compositions().unwrap();
    let mut samples = [[0u128; 6]; 2];
    let mut passes = [0; 2];
    let mut units = [0u64; 2];
    let mut reference = None;
    for round in 0..=6 {
        for offset in 0..2 {
            let i = (round + offset) % 2;
            let mut options = RecycleOptions::default();
            if i == 0 {
                options.method = RecycleMethod::BOUNDED_WEGSTEIN;
            }
            let report = project
                .flowsheet
                .solve_network_with_recycle_options(package.package(), &feeds, options, |_| {
                    ControlFlow::Continue(())
                })
                .unwrap();
            if round > 0 {
                samples[i][round - 1] = report.performance.elapsed.as_micros();
            } else if i == 1 {
                let work = report.performance.work;
                let predictions = &report.performance.separator_predictions;
                if std::env::var_os("FLOW_FIXED_EXTENT").is_none() {
                    assert_eq!(predictions.len(), usize::from(name != "condensate"));
                    assert!(predictions.iter().all(|p| p.supplied_seed));
                }
                for p in predictions {
                    println!(
                        "SEPARATOR,{name},{mode},{factor},{upset},{},{},{},{},{}",
                        p.newton_steps,
                        p.rejected_trials,
                        p.supplied_seed,
                        p.assembly.as_nanos(),
                        p.elapsed.as_nanos()
                    );
                }
                println!(
                    "WORK,{name},{mode},{factor},{upset},{},{},{},{}",
                    work.tp_requests,
                    work.tp_samples,
                    work.tpd_iterations,
                    work.fugacity_evaluations
                );
            }
            let closure = report.recycle.as_ref().unwrap();
            assert!(closure.max_scaled_residual <= options.tolerance);
            assert_eq!(closure.reduced_start, i == 1);
            passes[i] = closure.iterations;
            units[i] = report
                .performance
                .units
                .values()
                .map(|u| u.executions)
                .sum();
            let baseline = reference.get_or_insert_with(|| report.clone());
            let close =
                |x: f64, y: f64| assert!((x - y).abs() <= 1e-7 * y.abs().max(1.0), "{x} vs {y}");
            for (id, stream) in &report.streams {
                let expected = &baseline.streams[id];
                close(stream.molar_flow_mol_s, expected.molar_flow_mol_s);
                close(stream.enthalpy_flow_w(), expected.enthalpy_flow_w());
                if let (Some(a), Some(b)) = (&stream.state, &expected.state) {
                    close(a.temperature_k, b.temperature_k);
                    close(a.pressure_pa, b.pressure_pa);
                    assert_eq!(a.phases.len(), b.phases.len());
                    for (left, right) in a.phases.iter().zip(&b.phases) {
                        assert_eq!(left.phase, right.phase);
                        close(left.phase_fraction, right.phase_fraction);
                        for (&x, &y) in left.composition.iter().zip(&right.composition) {
                            close(x, y);
                        }
                    }
                } else {
                    assert_eq!(stream.state.is_none(), expected.state.is_none());
                }
            }
            for (id, unit) in &report.units {
                close(unit.duty_w, baseline.units[id].duty_w);
            }
        }
    }
    let times = samples.map(|mut s| {
        s.sort_unstable();
        (s[2] + s[3]) / 2
    });
    println!(
        "DEFAULT,{name},{mode},{factor},{upset},{},{},{},{},{},{}",
        passes[0], passes[1], units[0], units[1], times[0], times[1]
    );
}

fn run(case: Scenario) {
    let name = case.name;
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/stress-tests");
    let scratch = std::env::temp_dir().join(format!("flowsheet-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&scratch).unwrap();
    let saved = scratch.join("run.flowsheet.json");
    for (mode, purity_limit) in ["standard", "tight"].into_iter().zip(case.purity_limits) {
        let path = dir.join(format!("{name}-{mode}.flowsheet.json"));
        let mut nominal = None;
        for (factor, upset) in [(1.0, false), (0.25, false), (2.0, false), (1.0, true)] {
            let mut project = Project::load(&path).unwrap();
            if upset {
                *project.feeds.get_mut(&UnitId(1)).unwrap() = case.upset_feed.to_vec();
            }
            let input = scale_feeds(&mut project, factor);
            if std::env::var_os("FLOW_BENCHMARK_DEFAULTS").is_some()
                && std::env::var_os("FLOW_FIXED_EXTENT").is_none()
            {
                compare_defaults(&project, name, mode, factor, upset);
            }
            let result = solve_project(
                &project,
                &project.package.prepare().unwrap(),
                |_| ControlFlow::Continue(()),
                0,
            )
            .unwrap_or_else(|e| panic!("{name} {mode} at {factor}x, upset={upset}: {}", e.message));
            let closure = result.recycle.as_ref().unwrap();
            assert!(!closure.separator_recovery);
            assert!(
                closure.reduced_start,
                "{name} {mode} {factor}x upset={upset}"
            );
            assert_eq!(closure.iterations, 2);
            let reaction = result.units[&case.reactor]
                .reaction
                .as_ref()
                .expect("active reactor");
            let details = reaction.details.as_ref().unwrap();
            assert!(details.max_scaled_element_residual < 1e-9);
            assert!((details.reactions[0].key_conversion.unwrap() - case.conversion).abs() < 1e-8);
            let extent = reaction.extents_mol_s[0];
            assert!(extent > 0.0);
            let available: Vec<_> = input
                .iter()
                .zip(&reaction.generation_mol_s)
                .map(|(fresh, generated)| fresh + generated)
                .collect();
            check_balance(&project, &result, &available);
            assert!(result.recycle.as_ref().unwrap().max_scaled_residual <= 1e-10);
            let recycle = stream(&project, &result, "Recycle").molar_flow_mol_s;
            assert!(recycle > 0.0);
            if factor == 1.0 && !upset {
                let mut once_through = project.clone();
                assert!(once_through.flowsheet.set_spec(
                    case.divider,
                    UnitSpec::Splitter {
                        fraction_to_first: Some(0.0),
                    }
                ));
                let reference = solve_project(
                    &once_through,
                    &once_through.package.prepare().unwrap(),
                    |_| ControlFlow::Continue(()),
                    0,
                )
                .unwrap();
                assert_eq!(
                    stream(&once_through, &reference, "Recycle").molar_flow_mol_s,
                    0.0
                );
                let baseline = reference.units[&case.reactor]
                    .reaction
                    .as_ref()
                    .unwrap()
                    .extents_mol_s[0];
                println!(
                    "{name} {mode}: once-through extent {baseline:.5}, with recycle {extent:.5} mol/s"
                );
                assert!(extent > baseline + 1e-6);
            }
            let outlet = stream(&project, &result, case.product);
            let index = project
                .package
                .components
                .iter()
                .position(|c| c == case.component)
                .unwrap();
            let purity = outlet.state.as_ref().unwrap().mole_fractions[index];
            let rate = outlet.molar_flow_mol_s;
            // Freeze the attained reaction extent. This changes the recycle
            // Jacobian but leaves the physical fixed point unchanged.
            let mut fixed = project.clone();
            let mut spec = fixed.flowsheet.unit(case.reactor).unwrap().spec.clone();
            let UnitSpec::ConversionReactor { extents, .. } = &mut spec else {
                unreachable!()
            };
            assert_eq!(extents.len(), 1);
            *extents.values_mut().next().unwrap() =
                flowsheet_core::ReactionExtent::MolarExtent(Some(extent));
            assert!(fixed.flowsheet.set_spec(case.reactor, spec));
            if std::env::var_os("FLOW_FIXED_EXTENT").is_some() {
                compare_defaults(&fixed, name, mode, factor, upset);
            }
            let solved = solve_project(
                &fixed,
                &fixed.package.prepare().unwrap(),
                |_| ControlFlow::Continue(()),
                0,
            )
            .unwrap();
            let closure = solved.recycle.as_ref().unwrap();
            assert!(closure.reduced_start && closure.max_scaled_residual <= 1e-10);
            let fixed_reaction = solved.units[&case.reactor].reaction.as_ref().unwrap();
            assert_eq!(fixed_reaction.extents_mol_s[0], extent);
            assert!(
                fixed_reaction
                    .details
                    .as_ref()
                    .unwrap()
                    .max_scaled_element_residual
                    < 1e-9
            );
            check_balance(&fixed, &solved, &available);
            let returned = stream(&fixed, &solved, "Recycle").molar_flow_mol_s;
            assert!(returned > 0.0 && (returned - recycle).abs() <= 1e-7 * recycle.max(1.0));
            let product = stream(&fixed, &solved, case.product);
            assert!((product.state.as_ref().unwrap().mole_fractions[index] - purity).abs() < 1e-8);
            assert!((product.molar_flow_mol_s - rate).abs() <= 1e-7 * rate.max(1.0));

            let load = (case.load)(&project, &result);
            assert!(load > 0.0);
            let (nominal_rate, nominal_purity) = *nominal.get_or_insert((rate, purity));
            if !upset {
                assert!((rate - factor * nominal_rate).abs() < 1e-7 * nominal_rate);
                assert!((purity - nominal_purity).abs() < 1e-8);
                assert_eq!(purity >= case.purity_limits[1], mode == "tight");
            }
            println!(
                "{name} {mode} {factor}x upset={upset}: product {rate:.5} mol/s, purity {:.5} mol%, recovery {:.4}%, load {load:.3} / {:.1}, recycle {recycle:.4}, extent {extent:.4}",
                purity * 100.0,
                100.0 * purity * rate / available[index],
                case.load_limit
            );
            assert_eq!(
                purity >= purity_limit,
                !upset,
                "{name} {mode} product specification"
            );
            let overload = factor == 2.0 || (upset && mode == "tight");
            assert_eq!(
                load > case.load_limit,
                overload,
                "{name} {mode} load {load}"
            );
            project.results = Some(result);
            project.save(&saved).unwrap();
            let serialized = project.to_json().unwrap();
            drop(project);
            assert_eq!(
                serialized,
                Project::load(&saved).unwrap().to_json().unwrap()
            );
        }
    }
    std::fs::remove_file(saved).unwrap();
    std::fs::remove_dir(scratch).unwrap();
}

#[test]
fn condensate() {
    run(Scenario {
        name: "condensate",
        product: "Residue gas",
        component: "methane",
        purity_limits: [0.86, 0.89],
        upset_feed: &[0.80, 0.09, 0.08, 0.02, 0.01, 0.0],
        reactor: UnitId(17),
        divider: UnitId(19),
        conversion: 0.35,
        load_limit: 700.0, // cold-box refrigeration, kW
        load: |project, result| {
            assert!(stream(project, result, "Recovered gas").molar_flow_mol_s > 0.0);
            -result.units[&UnitId(4)].duty_w / 1000.0
        },
    });
}

#[test]
fn trace_component_recovers_with_standard_flash() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/stress-tests");
    for (mode, purity) in [("standard", 0.995), ("tight", 0.998)] {
        for scale in [0.25, 2.0] {
            let mut project =
                Project::load(&dir.join(format!("methanol-{mode}.flowsheet.json"))).unwrap();
            // Trace methane takes the coupled Newton trial outside its active-set guard.
            *project.feeds.get_mut(&UnitId(1)).unwrap() = vec![0.0, 0.68 - 1e-16, 0.32, 1e-16];
            let fresh = scale_feeds(&mut project, scale);
            let result = solve_project(
                &project,
                &project.package.prepare().unwrap(),
                |_| ControlFlow::Continue(()),
                0,
            )
            .unwrap();
            let closure = result.recycle.as_ref().unwrap();
            assert!(
                closure.separator_recovery && closure.reduced_start,
                "{closure:?}"
            );
            assert!(closure.max_scaled_residual <= 1e-10);
            let reaction = result.units[&UnitId(10)].reaction.as_ref().unwrap();
            assert!(reaction.extents_mol_s[0] > 0.0);
            let available: Vec<_> = fresh
                .iter()
                .zip(&reaction.generation_mol_s)
                .map(|(f, g)| f + g)
                .collect();
            check_balance(&project, &result, &available);
            assert!(stream(&project, &result, "Recycle").molar_flow_mol_s > 0.0);
            assert!(
                stream(&project, &result, "Stabilized methanol")
                    .state
                    .as_ref()
                    .unwrap()
                    .mole_fractions[0]
                    >= purity
            );
            project.results = Some(result);
            let restored = Project::from_json(&project.to_json().unwrap()).unwrap();
            assert!(
                restored
                    .results
                    .unwrap()
                    .recycle
                    .unwrap()
                    .separator_recovery
            );
        }
    }
}

#[test]
fn methanol() {
    run(Scenario {
        name: "methanol",
        product: "Stabilized methanol",
        component: "methanol",
        purity_limits: [0.995, 0.998],
        upset_feed: &[0., 0.54, 0.28, 0.18],
        reactor: UnitId(10),
        divider: UnitId(13),
        conversion: 0.25,
        load_limit: 535.0, // synthesis condenser cooling, kW
        load: |project, result| {
            assert!(stream(project, result, "Light ends").molar_flow_mol_s > 0.0);
            let line = stream(project, result, "Pipeline delivery");
            let berth = stream(project, result, "Berth loading");
            let total = stream(project, result, "Stabilized methanol").molar_flow_mol_s;
            assert!((line.molar_flow_mol_s + berth.molar_flow_mol_s - total).abs() < 1e-8);
            let dispatch_fraction = line.molar_flow_mol_s / total;
            assert!(
                (dispatch_fraction - 0.25).abs() < 1e-8 || (dispatch_fraction - 0.80).abs() < 1e-8
            );
            assert!(line.state.as_ref().unwrap().pressure_pa < 3e6);
            -result.units[&UnitId(11)].duty_w / 1000.0
        },
    });
}

#[test]
fn methanol_revisions_and_runs_reopen_with_the_captured_inputs() {
    let cases = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/stress-tests");
    let scratch = std::env::temp_dir().join(format!(
        "flowsheet-methanol-revisions-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&scratch).unwrap();
    let path = scratch.join("methanol.flowsheet.json");
    let mut draft = Project::load(&cases.join("methanol-standard.flowsheet.json")).unwrap();
    draft.save(&path).unwrap();
    let store = RevisionStore::for_project(&path).unwrap();
    let original = store
        .save_revision(None, &draft, "Test engineer", "", None)
        .unwrap();
    for (mode, feed_factor, purity_limit) in [("standard", 0.5, 0.995), ("tight", 1.5, 0.998)] {
        draft = Project::load(&cases.join(format!("methanol-{mode}.flowsheet.json"))).unwrap();
        let fresh_input = scale_feeds(&mut draft, feed_factor);
        let package = draft.package.prepare().unwrap();
        let run = RunCapture::flowsheet(&store, &draft, &package).unwrap();
        let id = list_runs(&store).unwrap().remove(0).id;
        let later_edit = scale_feeds(&mut draft, 1.2);
        assert_ne!(fresh_input, later_edit);

        let reopened = RevisionStore::for_project(&path).unwrap();
        let baseline = run_baseline(&reopened, &id).unwrap();
        let mut recorded = list_runs(&reopened).unwrap().remove(0);
        recorded.check_replay(&baseline).unwrap();
        recorded.engine = "unavailable engine build".into();
        assert!(recorded.check_replay(&baseline).is_err());
        assert!(!compare_projects(&baseline, &draft).is_empty());
        assert!(baseline.results.is_none());
        let solved = solve_project(&baseline, &package, |_| ControlFlow::Continue(()), 0).unwrap();
        run.complete_flowsheet(&solved).unwrap();
        let RunResult::Flowsheet(saved) = run_result(&reopened, &id).unwrap() else {
            panic!("expected saved flowsheet results");
        };
        assert_eq!(*saved, solved);
        let reaction = saved.units[&UnitId(10)].reaction.as_ref().unwrap();
        assert!(reaction.extents_mol_s[0] > 0.0);
        assert!(
            reaction
                .details
                .as_ref()
                .unwrap()
                .max_scaled_element_residual
                < 1e-9
        );
        let available: Vec<_> = fresh_input
            .iter()
            .zip(&reaction.generation_mol_s)
            .map(|(fresh, generated)| fresh + generated)
            .collect();
        check_balance(&baseline, &saved, &available);
        assert!(saved.recycle.as_ref().unwrap().max_scaled_residual <= 1e-10);
        assert!(stream(&baseline, &saved, "Recycle").molar_flow_mol_s > 0.0);
        assert!(
            stream(&baseline, &saved, "Stabilized methanol")
                .state
                .as_ref()
                .unwrap()
                .mole_fractions[0]
                >= purity_limit
        );

        let head = reopened.history().unwrap().head();
        let promoted = reopened
            .save_revision(head, &baseline, "Test engineer", mode, None)
            .unwrap();
        let runs = list_runs(&reopened).unwrap();
        let record = runs.iter().find(|record| record.id == id).unwrap();
        assert_eq!(record.snapshot, promoted.snapshot);
        assert!(matches!(record.outcome, Some(RunOutcome::Completed { .. })));
        reopened
            .issue_revision(
                Some(promoted.number),
                promoted.number,
                "Reviewer",
                "Engineering review",
            )
            .unwrap();
        let evidence: serde_json::Value =
            serde_json::from_str(&issued_record_json(&reopened, promoted.number).unwrap()).unwrap();
        assert_eq!(
            sha256(evidence["snapshot_json"].as_str().unwrap().as_bytes()),
            promoted.snapshot
        );
        assert_eq!(evidence["completed_runs"][0]["id"], id);
    }
    let baseline = store.load_revision(original.number).unwrap();
    let head = store.history().unwrap().head();
    let restored = store
        .save_revision(
            head,
            &baseline,
            "Test engineer",
            "Restore original",
            Some(original.number),
        )
        .unwrap();
    assert_eq!(restored.parent, head);
    assert_eq!(restored.restored_from, Some(original.number));
    assert!(compare_projects(&baseline, &store.load_revision(restored.number).unwrap()).is_empty());
    std::fs::remove_dir_all(scratch).unwrap();
}

#[test]
fn hydrogen() {
    run(Scenario {
        name: "hydrogen",
        product: "Hydrogen product",
        component: "hydrogen",
        purity_limits: [0.985, 0.998],
        upset_feed: &[0.60, 0.21, 0.06, 0.05, 0.08],
        reactor: UnitId(11),
        divider: UnitId(5),
        conversion: 0.75,
        load_limit: 56.0, // bulk-stage inlet including recycle, mol/s
        load: |project, result| stream(project, result, "Combined feed").molar_flow_mol_s,
    });
}

#[test]
fn hydrogen_ordered_continuation_across_feed_rates_and_purity_targets() {
    let standard = include_str!("../../../examples/stress-tests/hydrogen-standard.flowsheet.json");
    let tight = include_str!("../../../examples/stress-tests/hydrogen-tight.flowsheet.json");
    let package = Project::from_json(standard)
        .unwrap()
        .package
        .prepare()
        .unwrap();
    let mut previous: Option<RecycleStudySeed> = None;
    for (recipe, factor, target) in [
        (standard, 0.25, 0.985),
        (standard, 1.0, 0.985),
        (tight, 1.0, 0.998),
        (tight, 2.0, 0.998),
    ] {
        let mut project = Project::from_json(recipe).unwrap();
        let fresh = scale_feeds(&mut project, factor);
        let (continued, next) = solve_project_with_recycle_seed(
            &project,
            &package,
            previous.as_ref(),
            |_| ControlFlow::Continue(()),
            123,
        )
        .unwrap();
        let saved_guess = serde_json::to_string(&next.unwrap()).unwrap();
        previous = Some(serde_json::from_str(&saved_guess).unwrap());
        let independent =
            solve_project(&project, &package, |_| ControlFlow::Continue(()), 123).unwrap();
        let reactor = &continued.units[&UnitId(11)];
        assert!(reactor.scaled_energy_residual.unwrap().abs() <= 2e-9);
        let reaction = reactor.reaction.as_ref().unwrap();
        let reference_reaction = independent.units[&UnitId(11)].reaction.as_ref().unwrap();
        let extent = reaction.extents_mol_s[0];
        assert!(extent > 0.0);
        let details = reaction.details.as_ref().unwrap();
        assert!(details.max_scaled_element_residual < 1e-9);
        assert!((details.reactions[0].key_conversion.unwrap() - 0.75).abs() < 1e-8);
        assert!((extent - reference_reaction.extents_mol_s[0]).abs() < 1e-8 * extent);
        let available: Vec<_> = fresh
            .iter()
            .zip(&reaction.generation_mol_s)
            .map(|(feed, generation)| feed + generation)
            .collect();
        check_balance(&project, &continued, &available);
        assert!(continued.recycle.as_ref().unwrap().max_scaled_residual <= 1e-10);
        assert!(stream(&project, &continued, "Recycle").molar_flow_mol_s > 0.0);
        let product = stream(&project, &continued, "Hydrogen product");
        assert!(product.state.as_ref().unwrap().mole_fractions[0] >= target);
        for (&id, actual) in &continued.streams {
            let expected = &independent.streams[&id];
            assert_eq!(actual.fingerprint, expected.fingerprint);
            assert!(
                (actual.molar_flow_mol_s - expected.molar_flow_mol_s).abs()
                    < 1e-8 * expected.molar_flow_mol_s.max(1.0)
            );
            let enthalpy_flow = |stream: &StreamResult| {
                stream
                    .state
                    .as_ref()
                    .map_or(0.0, |state| state.enthalpy_j_mol * stream.molar_flow_mol_s)
            };
            let actual_energy = enthalpy_flow(actual);
            let expected_energy = enthalpy_flow(expected);
            assert!(
                (actual_energy - expected_energy).abs() < 1e-7 * expected_energy.abs().max(1.0)
            );
            assert_eq!(
                actual.engineering_liquid_volume_flow_m3_s.is_some(),
                expected.engineering_liquid_volume_flow_m3_s.is_some()
            );
        }
    }
}

fn terminal_mode(
    file: &str,
    product: &str,
    species: &str,
    flue_gas: bool,
    limits: [f64; 2],
    meets_tight: bool,
) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/stress-tests")
        .join(format!("{file}.flowsheet.json"));
    let saved = std::env::temp_dir().join(format!("{file}-{}.flowsheet.json", std::process::id()));
    for factor in [0.5, 1.0, 1.5] {
        let compositions: &[Option<&[f64]>] = if flue_gas {
            &[
                Some(&[0.05, 0., 0., 0.08, 0.75, 0.12, 0.]),
                Some(&[0.10, 0., 0., 0.06, 0.78, 0.06, 0.]),
                Some(&[0.18, 0., 0., 0.06, 0.73, 0.03, 0.]),
            ]
        } else {
            &[None]
        };
        for composition in compositions {
            let mut project = Project::load(&path).unwrap();
            if let Some(z) = composition {
                let fraction = z[0];
                project.feeds.insert(UnitId(1), z.to_vec());
                let mut spec = project.flowsheet.unit(UnitId(8)).unwrap().spec.clone();
                if let UnitSpec::Feed {
                    molar_flow_mol_s, ..
                } = &mut spec
                {
                    *molar_flow_mol_s = Some(100.0 * fraction);
                }
                project.flowsheet.set_spec(UnitId(8), spec);
            }
            let input = scale_feeds(&mut project, factor);
            let result = solve_project(
                &project,
                &project.package.prepare().unwrap(),
                |_| ControlFlow::Continue(()),
                0,
            )
            .unwrap_or_else(|e| panic!("{file} {factor}x {composition:?}: {}", e.message));
            let reaction = result.units[&UnitId(12)].reaction.as_ref().unwrap();
            assert!(reaction.extents_mol_s[0] > 0.0);
            assert!(
                reaction
                    .details
                    .as_ref()
                    .unwrap()
                    .max_scaled_element_residual
                    < 1e-9
            );
            assert!(result.recycle.as_ref().unwrap().max_scaled_residual < 1e-9);
            assert!(stream(&project, &result, "Recycle").molar_flow_mol_s > 0.0);
            let available: Vec<_> = input
                .iter()
                .zip(&reaction.generation_mol_s)
                .map(|(f, g)| f + g)
                .collect();
            check_balance(&project, &result, &available);
            let outlet = stream(&project, &result, product);
            let index = project
                .package
                .components
                .iter()
                .position(|c| c == species)
                .unwrap();
            let purity = outlet.state.as_ref().unwrap().mole_fractions[index];
            assert!(purity >= limits[0], "{file} missed standard purity");
            assert_eq!(purity >= limits[1], meets_tight, "{file} tight purity");
            let mut drop_kpa = 0.0;
            if !flue_gas {
                let inlet = stream(&project, &result, "Line inlet")
                    .state
                    .as_ref()
                    .unwrap();
                let delivery = stream(&project, &result, "Pipeline delivery")
                    .state
                    .as_ref()
                    .unwrap();
                drop_kpa = (inlet.pressure_pa - delivery.pressure_pa) / 1000.0;
                assert!(drop_kpa > 0.0);
                assert!(
                    delivery.pressure_pa > 0.99 * inlet.pressure_pa,
                    "{file} delivery below 99% of inlet pressure"
                );
                if product != "Pipeline delivery" {
                    assert!(delivery.mole_fractions[0] >= 0.99);
                    // Eight hours of blocked export, constant receipt and utilization.
                    let export = stream(&project, &result, "Pipeline delivery");
                    let buffer_m3 = export.mass_flow_kg_s * (8.0 * 3600.0) / 1000.0;
                    println!("{file} {factor}x: blocked-export buffer {buffer_m3:.2} m3");
                    assert_eq!(buffer_m3 > 20.0, !meets_tight && factor >= 1.0);
                    let split = stream(&project, &result, "Pipeline delivery").molar_flow_mol_s
                        / (20.0 * factor);
                    let target = if meets_tight { 0.35 } else { 0.80 };
                    assert!((split - target).abs() < 1e-8);
                }
            } else {
                let capture = stream(&project, &result, "CO2 feed");
                let conditioned = stream(&project, &result, "Conditioned flue gas");
                let co2_rate = |s: &StreamResult| {
                    s.molar_flow_mol_s * s.state.as_ref().unwrap().mole_fractions[0]
                };
                assert!((co2_rate(capture) / co2_rate(conditioned) - 0.90).abs() < 1e-8);
            }
            println!(
                "{file} {factor}x, fresh CO2 {:.3}, product {:.4} mol/s, purity {:.5} mol%, pipe loss {drop_kpa:.4} kPa, criteria {:?}",
                input[0],
                outlet.molar_flow_mol_s,
                100.0 * purity,
                limits.map(|v| purity >= v)
            );
            project.results = Some(result);
            project.save(&saved).unwrap();
            assert_eq!(
                Project::load(&saved).unwrap().to_json().unwrap(),
                project.to_json().unwrap()
            );
        }
    }
    std::fs::remove_file(saved).unwrap();
}

#[test]
fn co2_terminal_modes() {
    for mode in ["export", "utilization"] {
        terminal_mode(
            &format!("co2-terminal-{mode}"),
            "Purified product",
            "methane",
            false,
            [0.95, 0.99],
            mode == "utilization",
        );
    }
}
#[test]
fn lng_sendout_modes() {
    for mode in ["base", "peak"] {
        terminal_mode(
            &format!("lng-sendout-{mode}"),
            "Pipeline delivery",
            "methane",
            false,
            [0.96, 0.97],
            mode == "base",
        );
    }
}
#[test]
fn flue_carbon_modes() {
    for mode in ["dilute", "rich"] {
        terminal_mode(
            &format!("flue-carbon-{mode}"),
            "Purified product",
            "carbon-monoxide",
            true,
            [0.98, 0.99],
            mode == "rich",
        );
    }
}
