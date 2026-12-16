use std::ops::ControlFlow;

use flowsheet_core::units::SimpleLogicalSpec;
use flowsheet_core::units::simple_logical::{CutterDestination, StreamCutterSpec};
use flowsheet_core::{PortRef, StreamId, UnitId, UnitKind, UnitSpec};
use flowsheet_project::{
    Currency, LibraryPackage, PackageChoice, PackageId, PackageSelection, Project, Subflowsheet,
    solve_project,
};

const BM: PackageId = PackageId(2);
const PR: PackageId = PackageId(3);
const SECOND_BM: PackageId = PackageId(4);

fn project() -> Project {
    let default = PackageSelection::zero_interactions(
        PackageChoice::PengRobinson,
        vec!["methane".into(), "propane".into()],
        "Zero interactions for package library tests",
    );
    let alternate = default.with_model(PackageChoice::PengRobinsonBostonMathias, "");
    let mut project = Project::new(default.clone());
    for (id, selection) in [
        (BM, alternate.clone()),
        (PR, default),
        (SECOND_BM, alternate),
    ] {
        project.package_library.insert(
            id,
            LibraryPackage {
                name: None,
                selection,
            },
        );
    }
    project
}

fn feed(project: &mut Project) -> UnitId {
    let id = project.flowsheet.add_unit(UnitKind::Feed);
    assert!(project.flowsheet.set_spec(
        id,
        UnitSpec::Feed {
            temperature_k: Some(410.0),
            pressure_pa: Some(4e6),
            molar_flow_mol_s: Some(2.0),
        },
    ));
    project.feeds.insert(id, vec![0.75, 0.25]);
    id
}

fn branch(project: &mut Project, destinations: &[PackageId]) -> (Vec<UnitId>, Vec<StreamId>) {
    let mut units = vec![feed(project)];
    for &id in destinations {
        let cutter = project.flowsheet.add_unit(UnitKind::StreamCutter);
        assert!(project.flowsheet.set_spec(
            cutter,
            UnitSpec::SimpleLogical(SimpleLogicalSpec::StreamCutter(StreamCutterSpec {
                destination: Some(CutterDestination::Package(id)),
            })),
        ));
        units.push(cutter);
    }
    units.push(project.flowsheet.add_unit(UnitKind::Product));
    let streams = units
        .windows(2)
        .enumerate()
        .map(|(index, pair)| {
            project
                .flowsheet
                .connect(
                    PortRef::new(pair[0], usize::from(index > 0)),
                    PortRef::new(pair[1], 0),
                )
                .unwrap()
        })
        .collect();
    (units, streams)
}

#[test]
fn persists_library_assignments_and_invalidates_only_dependent_results() {
    let mut project = project();
    let (units, streams) = branch(&mut project, &[BM, PR, SECOND_BM]);
    let (_, other) = branch(&mut project, &[BM]);
    let default = project.package.prepare().unwrap();
    let result = solve_project(&project, &default, |_| ControlFlow::Continue(()), 0).unwrap();
    for (index, id) in [None, Some(BM), Some(PR), Some(SECOND_BM)]
        .into_iter()
        .enumerate()
    {
        assert_eq!(result.units[&units[index]].package_id, id);
        assert_eq!(result.streams[&streams[index]].package_id, id);
    }
    assert_eq!(
        result.streams[&streams[1]].provenance,
        result.streams[&streams[3]].provenance,
    );
    assert_eq!(
        result.units[units.last().unwrap()].package_id,
        Some(SECOND_BM)
    );
    project.results = Some(result);
    let json = project.to_json().unwrap();
    assert!(json.contains("\"format_version\": 7"));
    let mut reopened = Project::from_json(&json).unwrap();
    assert_eq!(reopened.to_json().unwrap(), json);

    let before = reopened.fingerprints();
    reopened.package_library.get_mut(&PR).unwrap().name = Some("Return PR".into());
    assert_eq!(reopened.fingerprints(), before);
    reopened
        .package_library
        .get_mut(&PR)
        .unwrap()
        .selection
        .ph_minimum_temperature_k += 1.0;
    let after = reopened.fingerprints();
    let results = reopened.results.as_ref().unwrap();
    let currency = |stream| results.stream_currency(&reopened.flowsheet, stream, &after);
    assert_eq!(currency(streams[0]), Currency::Current);
    assert_eq!(currency(streams[1]), Currency::Current);
    assert_eq!(currency(streams[2]), Currency::Stale);
    assert_eq!(currency(streams[3]), Currency::Stale);
    assert_eq!(currency(other[1]), Currency::Current);
}

#[test]
fn checks_library_contracts_before_calculation() {
    let mut project = project();
    let (units, _) = branch(&mut project, &[BM]);
    let default = project.package.prepare().unwrap();
    let solve = |project: &Project| {
        solve_project(project, &default, |_| panic!("preflight must reject"), 0).unwrap_err()
    };
    let selected = &mut project.package_library.get_mut(&BM).unwrap().selection;
    selected.kij[0][1] = 0.01;
    selected.kij[1][0] = 0.01;
    let failure = solve(&project);
    assert_eq!(failure.unit, Some(units[1]));
    assert!(
        failure
            .message
            .contains("identical interaction matrices and sources")
    );

    let default_selection = project.package.clone();
    project.package_library.get_mut(&BM).unwrap().selection =
        default_selection.with_model(PackageChoice::SoaveRedlichKwong, "test approximation");
    let failure = solve(&project);
    for text in ["PR", "SRK", "missing stream cutter compatibility contract"] {
        assert!(failure.message.contains(text), "{}", failure.message);
    }

    project.package_library.remove(&BM);
    let failure = solve(&project);
    assert!(failure.message.contains("destination package is missing"));
}

#[test]
fn legacy_destinations_keep_their_fingerprints_and_results_in_formats_four_to_six() {
    let mut project = project();
    let (units, _) = branch(&mut project, &[BM, PR]);
    project.package_library.clear();
    for (unit, destination) in [
        (units[1], CutterDestination::Alternate),
        (units[2], CutterDestination::Project),
    ] {
        assert!(project.flowsheet.set_spec(
            unit,
            UnitSpec::SimpleLogical(SimpleLogicalSpec::StreamCutter(StreamCutterSpec {
                destination: Some(destination),
            })),
        ));
    }
    let solve = |project: &Project| {
        let package = project.package.prepare().unwrap();
        solve_project(project, &package, |_| ControlFlow::Continue(()), 0).unwrap()
    };
    let expected = solve(&project);
    let fingerprints = project.fingerprints();
    let json = project.to_json().unwrap();
    assert!(json.contains("\"format_version\": 5"));
    for version in [4, 5, 6] {
        let older = json.replacen(
            "\"format_version\": 5",
            &format!("\"format_version\": {version}"),
            1,
        );
        let loaded = Project::from_json(&older).unwrap();
        assert_eq!(loaded.fingerprints(), fingerprints);
        assert_eq!(solve(&loaded), expected);
    }
}

#[test]
fn package_library_and_nested_windows_share_format_seven() {
    let mut project = project();
    let (outer, _) = branch(&mut project, &[]);
    let (inner, _) = branch(&mut project, &[]);
    project.subflowsheets = vec![
        Subflowsheet {
            units: outer,
            minimized: false,
            tag: 1,
            name: None,
            parent: None,
            solve_as_block: None,
            package: None,
        },
        Subflowsheet {
            units: inner,
            minimized: false,
            tag: 2,
            name: None,
            parent: Some(1),
            solve_as_block: None,
            package: None,
        },
    ];
    let json = project.to_json().unwrap();
    assert!(json.contains("\"format_version\": 7"));
    let reopened = Project::from_json(&json).unwrap();
    assert_eq!(reopened.package_library, project.package_library);
    assert_eq!(reopened.subflowsheets, project.subflowsheets);

    project.subflowsheets[1].parent = None;
    assert!(project.to_json().unwrap().contains("\"format_version\": 7"));
    project.package_library.clear();
    assert!(project.to_json().unwrap().contains("\"format_version\": 6"));
}
