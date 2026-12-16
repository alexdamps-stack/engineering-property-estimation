use super::*;
use crate::editor::Failure;
use eframe::egui::Pos2;
use flowsheet_core::units::SimpleLogicalSpec;
use flowsheet_core::units::simple_logical::{CutterDestination, StreamCutterSpec};
use flowsheet_core::{PortRef, UnitId, UnitKind, UnitSpec};
use flowsheet_project::{PackageChoice, PackageSelection, solve_project};
use serde_json::Value;
use std::ops::ControlFlow;

fn feed_project(
    selection: PackageSelection,
    fractions: Vec<f64>,
    cutter: bool,
) -> (Editor, UnitId, StreamId, StreamId) {
    let mut ed = Editor::default();
    ed.new_project(selection);
    let feed = ed.add_unit_at(UnitKind::Feed, Pos2::ZERO);
    let product = ed.add_unit_at(UnitKind::Product, Pos2::ZERO);
    ed.fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(280.0),
            pressure_pa: Some(3e6),
            molar_flow_mol_s: Some(2.0),
        },
    );
    ed.feeds.insert(feed, fractions);
    if cutter {
        let cutter = ed.add_unit_at(UnitKind::StreamCutter, Pos2::ZERO);
        ed.fs.set_spec(
            cutter,
            UnitSpec::SimpleLogical(SimpleLogicalSpec::StreamCutter(StreamCutterSpec {
                destination: Some(CutterDestination::Alternate),
            })),
        );
        let inlet = ed
            .connect(PortRef::new(feed, 0), PortRef::new(cutter, 0))
            .unwrap();
        let outlet = ed
            .connect(PortRef::new(cutter, 1), PortRef::new(product, 0))
            .unwrap();
        (ed, feed, inlet, outlet)
    } else {
        let stream = ed
            .connect(PortRef::new(feed, 0), PortRef::new(product, 0))
            .unwrap();
        (ed, feed, stream, stream)
    }
}

fn solve(ed: &mut Editor) {
    let project = ed.to_project().unwrap();
    let package = project.package.prepare().unwrap();
    ed.results = Some(solve_project(&project, &package, |_| ControlFlow::Continue(()), 1).unwrap());
}

#[test]
fn selected_cutter_model_traces_match_a13_fixture() {
    let mut selection = PackageSelection::zero_interactions(
        PackageChoice::PengRobinson,
        vec!["methane".into(), "propane".into()],
        "A13 synthetic zero kij",
    );
    selection.ph_minimum_temperature_k = 250.0;
    let (mut ed, _, inlet, outlet) = feed_project(selection, vec![0.5, 0.5], true);
    solve(&mut ed);
    let fps = ed.fingerprints();
    let upstream = ed.stream_phase_source(inlet, &fps).ok().unwrap();
    let source = ed.stream_phase_source(outlet, &fps).ok().unwrap();
    assert_eq!(
        upstream.package.selection().variant,
        PackageChoice::PengRobinson
    );
    assert_eq!(
        source.package.selection().variant,
        PackageChoice::PengRobinsonBostonMathias
    );
    assert!(upstream.key != source.key);
    assert_eq!(source.key.fractions, [0.5, 0.5]);
    let solved_outlet = ed.results.as_ref().unwrap().streams[&outlet]
        .state
        .as_ref()
        .unwrap();
    assert_eq!(source.key.temperature_k, solved_outlet.temperature_k);
    assert_ne!(source.key.temperature_k, upstream.key.temperature_k);
    assert_eq!(source.key.pressure_pa, 3e6);

    let fixture: Value =
        serde_json::from_str(include_str!("../../../../validation/fixtures/a13-v1.json")).unwrap();
    let cases = fixture["cases"].as_array().unwrap();
    let [bubble, dew] = trace(&source.package, &source.key.fractions, source.bounds);
    let bubble = bubble.unwrap();
    let dew = dew.unwrap();
    for (branch, prefix) in [
        (&bubble, "trace-binary-bubble-"),
        (&dew, "binary-dew-pressure-PR-BM"),
    ] {
        let references: Vec<_> = cases
            .iter()
            .filter(|case| case["id"].as_str().unwrap().starts_with(prefix))
            .collect();
        assert!(!references.is_empty());
        for case in references {
            let t = case["T"].as_f64().unwrap();
            let expected = case["p"].as_f64().unwrap();
            let sample = branch.points.iter().find(|p| p.temperature_k == t).unwrap();
            let [abs, rel] =
                std::array::from_fn(|i| fixture["tolerances"]["pressure"][i].as_f64().unwrap());
            assert!((sample.pressure_pa - expected).abs() <= abs + rel * expected);
        }
    }

    ed.result_revision += 1;
    assert!(ed.stream_phase_source(outlet, &fps).ok().unwrap().key != source.key);
}

#[test]
fn eligibility_explains_unsolved_stale_failed_and_unsupported_states() {
    let pr = PackageSelection::zero_interactions(
        PackageChoice::PengRobinson,
        vec!["propane".into()],
        "Pure test stream",
    );
    let (mut ed, feed, id, _) = feed_project(pr, vec![1.0], false);
    let fps = ed.fingerprints();
    assert!(reason(&mut ed, id, &fps).contains("Solve the flowsheet"));
    solve(&mut ed);
    assert!(ed.stream_phase_source(id, &fps).is_ok());
    ed.failure = Some(Failure {
        unit: Some(feed),
        field: None,
        module_target: None,
        unit_fingerprint: fps.units.get(&feed).copied(),
        inputs: fps.combined(),
        message: "Failed test solve".into(),
        recycle: None,
        completed_at_unix_s: None,
    });
    assert!(reason(&mut ed, id, &fps).contains("latest solve failed"));
    ed.failure = None;
    ed.fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(290.0),
            pressure_pa: Some(3e6),
            molar_flow_mol_s: Some(2.0),
        },
    );
    let edited = ed.fingerprints();
    assert!(reason(&mut ed, id, &edited).contains("results are stale"));

    let mut srk = ed.package.clone().unwrap();
    srk.variant = PackageChoice::SoaveRedlichKwong;
    let (mut ed, _, id, _) = feed_project(srk, vec![1.0], false);
    solve(&mut ed);
    let fps = ed.fingerprints();
    assert!(reason(&mut ed, id, &fps).contains("available for PR and PR-BM"));

    let wet = PackageSelection::zero_interactions(
        PackageChoice::PengRobinson,
        vec!["propane".into(), "water".into()],
        "Composition scope test",
    );
    let (mut ed, feed, id, _) = feed_project(wet, vec![0.0, 1.0], false);
    solve(&mut ed);
    let fps = ed.fingerprints();
    assert!(reason(&mut ed, id, &fps).contains("Active component water"));
    ed.feeds.insert(feed, vec![1.0, 0.0]);
    solve(&mut ed);
    let fps = ed.fingerprints();
    assert!(ed.stream_phase_source(id, &fps).is_ok());
}

fn reason(ed: &mut Editor, id: StreamId, fps: &Fingerprints) -> String {
    ed.stream_phase_source(id, fps).err().expect("unavailable")
}

#[test]
fn cutter_outlet_eligibility_follows_the_solved_package() {
    use PackageChoice::{PengRobinson, SoaveRedlichKwong};
    use flowsheet_project::{LibraryPackage, PackageId};
    for (default, target) in [
        (SoaveRedlichKwong, PengRobinson),
        (PengRobinson, SoaveRedlichKwong),
    ] {
        let selection = |variant| {
            let mut s = PackageSelection::zero_interactions(
                variant,
                vec!["methane".into(), "propane".into()],
                "Test",
            );
            s.ph_minimum_temperature_k = 250.0;
            s
        };
        let (mut ed, _, _, outlet) = feed_project(selection(default), vec![0.5, 0.5], true);
        let id = PackageId(2);
        ed.package_library.insert(
            id,
            LibraryPackage {
                name: None,
                selection: selection(target),
            },
        );
        let cutter = ed.fs.stream(outlet).unwrap().from.unit;
        ed.fs.set_spec(
            cutter,
            UnitSpec::SimpleLogical(SimpleLogicalSpec::StreamCutter(StreamCutterSpec {
                destination: Some(CutterDestination::Package(id)),
            })),
        );
        solve(&mut ed);
        let fps = ed.fingerprints();
        if target == PengRobinson {
            let source = ed
                .stream_phase_source(outlet, &fps)
                .unwrap_or_else(|e| panic!("{e}"));
            for branch in trace(&source.package, &source.key.fractions, source.bounds) {
                assert!(!branch.unwrap().points.is_empty());
            }
        } else {
            assert!(reason(&mut ed, outlet, &fps).contains(target.descriptor().display_name));
        }
        ed.results
            .as_mut()
            .unwrap()
            .streams
            .get_mut(&outlet)
            .unwrap()
            .state = None;
        assert!(reason(&mut ed, outlet, &fps).contains("absent phase"));
    }
}
