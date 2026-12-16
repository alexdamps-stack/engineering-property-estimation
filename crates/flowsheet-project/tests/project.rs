//! Persistence, invalidation and recalculation of projects (A9, #54), and the
//! demonstration project against the independent A2 process fixture.

use std::ops::ControlFlow;
use std::path::PathBuf;

use flowsheet_core::units::heat_transport::{HeatExchangerSizingBasis, HeatExchangerSizingIssue};
use flowsheet_core::{
    ExchangerSpec, MAX_IDENTIFIER, PortRef, PressureSpec, StreamId, UnitId, UnitKind, UnitSpec,
};
use flowsheet_project::{
    CubicVariantChoice, Currency, Fingerprint, Fingerprints, MAX_PROJECT_FILE_BYTES, MAX_STREAMS,
    MAX_UNITS, Project, ProjectError, ResultSet, demonstration, run_acceptance, solve_project,
};

fn solve(project: &Project) -> ResultSet {
    let package = project.package.prepare().unwrap();
    solve_project(project, &package, |_| ControlFlow::Continue(()), 0).unwrap()
}

fn unit(project: &Project, kind: UnitKind) -> UnitId {
    project
        .flowsheet
        .units()
        .find(|u| u.kind == kind)
        .unwrap()
        .id
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("flowsheet-project-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn demonstration_project_reproduces_the_independent_process_fixture() {
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("../../../validation/fixtures/process-v1.json")).unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let variant = if case["variant"] == "PR" {
            CubicVariantChoice::PengRobinson
        } else {
            CubicVariantChoice::PengRobinsonBostonMathias
        };
        let close = |key: &str, actual: f64, expected: f64| {
            let budget = &fixture["tolerances"][key];
            assert!(
                (actual - expected).abs()
                    <= budget[0].as_f64().unwrap() + budget[1].as_f64().unwrap() * expected.abs(),
                "{} {key}: {actual} != {expected}",
                case["variant"]
            );
        };
        let project = demonstration(variant);
        let r = solve(&project);
        for expected in case["streams"].as_array().unwrap() {
            let name = expected["id"].as_str().unwrap();
            let s = project
                .flowsheet
                .streams()
                .find(|s| s.name == name)
                .unwrap();
            let result = &r.streams[&s.id];
            let state = result.state.as_ref().unwrap();
            close(
                "temperature_K",
                state.temperature_k,
                expected["T"].as_f64().unwrap(),
            );
            assert_eq!(state.pressure_pa, expected["p"].as_f64().unwrap());
            close(
                "enthalpy_J_per_mol",
                state.enthalpy_j_mol,
                expected["target_h"].as_f64().unwrap(),
            );
            close(
                "phase_fraction",
                result.molar_flow_mol_s / 120.0,
                expected["flow_mol_per_s"].as_f64().unwrap() / 120.0,
            );
            for (x, z) in state
                .mole_fractions
                .iter()
                .zip(expected["z"].as_array().unwrap())
            {
                close("composition", *x, z.as_f64().unwrap());
            }
            if state.phases.len() == 2 {
                close(
                    "phase_fraction",
                    state.vapor_fraction.unwrap(),
                    expected["vapor_fraction"].as_f64().unwrap(),
                );
            }
        }
        let cooler = unit(&project, UnitKind::Cooler);
        close(
            "enthalpy_J_per_mol",
            r.units[&cooler].duty_w / 120.0,
            case["cooler_duty_W"].as_f64().unwrap() / 120.0,
        );
    }
}

#[test]
fn acceptance_workflow_passes() {
    let dir = scratch("acceptance");
    let report = run_acceptance(&dir).unwrap();
    assert_eq!(report.steps.len(), 7, "{:#?}", report.steps);
    assert!(report.max_reload_relative_difference <= 1e-9);
    assert!(report.separator_temperature_k[1] > report.separator_temperature_k[0]);
}

#[test]
fn save_reload_preserves_inputs_selection_layout_and_results() {
    let mut project = demonstration(CubicVariantChoice::PengRobinson);
    project.results = Some(solve(&project));
    project.display_units = flowsheet_project::DisplayUnitSet::Si;
    let text = project.to_json().unwrap();
    let loaded = Project::from_json(&text).unwrap();
    assert_eq!(loaded.package, project.package);
    assert_eq!(loaded.feeds, project.feeds);
    assert_eq!(loaded.layout, project.layout);
    assert_eq!(loaded.display_units, project.display_units);
    assert_eq!(loaded.results, project.results);
    let a: Vec<_> = project.flowsheet.units().cloned().collect();
    let b: Vec<_> = loaded.flowsheet.units().cloned().collect();
    assert_eq!(a, b);
    let a: Vec<_> = project.flowsheet.streams().cloned().collect();
    let b: Vec<_> = loaded.flowsheet.streams().cloned().collect();
    assert_eq!(a, b);
    assert_eq!(loaded.fingerprints(), project.fingerprints());
    assert_eq!(loaded.to_json().unwrap(), text);

    // Through the file system as well.
    let path = scratch("roundtrip").join("p.flowsheet.json");
    project.save(&path).unwrap();
    assert_eq!(Project::load(&path).unwrap().to_json().unwrap(), text);
}

#[test]
fn edits_invalidate_exactly_the_affected_results() {
    let mut project = demonstration(CubicVariantChoice::PengRobinsonBostonMathias);
    let r = solve(&project);
    let fs = &project.flowsheet;
    let feed2 = fs
        .units()
        .filter(|u| u.kind == UnitKind::Feed)
        .nth(1)
        .unwrap()
        .id;
    let feed1 = unit(&project, UnitKind::Feed);

    // Names are not inputs.
    let stream = project.flowsheet.streams().next().unwrap().id;
    project.flowsheet.rename_stream(stream, "renamed");
    project.flowsheet.rename_unit(feed1, "Natural gas");
    let fps = project.fingerprints();
    assert!(
        project
            .flowsheet
            .units()
            .all(|u| r.unit_currency(u.id, &fps) == Currency::Current)
    );

    // A feed composition edit invalidates that feed and everything downstream.
    project.feeds.get_mut(&feed2).unwrap()[0] = 0.69;
    project.feeds.get_mut(&feed2).unwrap()[1] = 0.16;
    let fps = project.fingerprints();
    assert_eq!(r.unit_currency(feed1, &fps), Currency::Current);
    for u in project.flowsheet.units().filter(|u| u.id != feed1) {
        assert_eq!(r.unit_currency(u.id, &fps), Currency::Stale, "{}", u.name);
    }
    let a = project
        .flowsheet
        .stream_at(PortRef::new(feed1, 0))
        .unwrap()
        .id;
    assert_eq!(
        r.stream_currency(&project.flowsheet, a, &fps),
        Currency::Current
    );

    // A package change invalidates everything.
    let mut other = demonstration(CubicVariantChoice::PengRobinsonBostonMathias);
    let r = solve(&other);
    other.package.variant = CubicVariantChoice::PengRobinson;
    let fps = other.fingerprints();
    assert!(
        other
            .flowsheet
            .units()
            .all(|u| r.unit_currency(u.id, &fps) == Currency::Stale)
    );

    // A disconnected stream leaves no result for the downstream unit.
    let mut cut = demonstration(CubicVariantChoice::PengRobinsonBostonMathias);
    let r = solve(&cut);
    let sep = unit(&cut, UnitKind::Separator);
    let into_sep = cut.flowsheet.stream_at(PortRef::new(sep, 0)).unwrap().id;
    cut.flowsheet.disconnect(into_sep);
    let fps = cut.fingerprints();
    assert_eq!(r.unit_currency(sep, &fps), Currency::Stale);
    assert_eq!(
        r.stream_currency(&cut.flowsheet, into_sep, &fps),
        Currency::Missing
    );
}

#[test]
fn results_of_another_package_or_provenance_are_stale() {
    let project = demonstration(CubicVariantChoice::PengRobinsonBostonMathias);
    let r = solve(&project);
    let own = project.fingerprints();
    assert_eq!(own.package, Fingerprints::package(&project.package));
    // The package fingerprint covers the selection and the provenance
    // (engine revision, model and data versions) of the running program, so
    // results produced under any other package fingerprint are stale.
    let foreign =
        Fingerprints::compute_with(&project.flowsheet, &project.feeds, Some(Fingerprint(1)));
    let unbuildable = Fingerprints::compute_with(&project.flowsheet, &project.feeds, None);
    for fps in [&foreign, &unbuildable] {
        assert!(
            project
                .flowsheet
                .units()
                .all(|u| r.unit_currency(u.id, fps) == Currency::Stale)
        );
        assert!(project.flowsheet.streams().all(|s| r.stream_currency(
            &project.flowsheet,
            s.id,
            fps
        ) == Currency::Stale));
    }
    assert_ne!(own.combined(), foreign.combined());
}

#[test]
fn failed_and_cancelled_solves_return_no_results() {
    let mut project = demonstration(CubicVariantChoice::PengRobinsonBostonMathias);
    let package = project.package.prepare().unwrap();
    let valve = unit(&project, UnitKind::Valve);
    project.flowsheet.set_spec(
        valve,
        UnitSpec::Valve {
            pressure: PressureSpec::OutletPressure(Some(9.0e6)),
        },
    );
    let f = solve_project(&project, &package, |_| ControlFlow::Continue(()), 0).unwrap_err();
    assert_eq!(f.unit, Some(valve));
    assert!(!f.cancelled);
    assert!(f.message.contains("V-100"), "{}", f.message);

    let mut calls = 0;
    let f = solve_project(
        &project,
        &package,
        |p| {
            calls += 1;
            assert_eq!(p.total, 8);
            ControlFlow::Break(())
        },
        0,
    )
    .unwrap_err();
    assert!(f.cancelled);
    assert_eq!(calls, 1);

    // Missing composition is reported before any calculation.
    let feed = unit(&project, UnitKind::Feed);
    project.feeds.remove(&feed);
    let f = solve_project(&project, &package, |_| ControlFlow::Continue(()), 0).unwrap_err();
    assert_eq!(f.unit, Some(feed));
    assert!(f.message.contains("missing composition"));
    assert_eq!(project.input_issues().len(), 1);
    project.feeds.insert(feed, vec![0.5, 0.5, 0.0, 0.0, 0.1]);
    assert!(project.input_issues()[0].message.contains("normalize"));
}

#[test]
fn malformed_and_foreign_files_are_rejected() {
    let project = demonstration(CubicVariantChoice::PengRobinsonBostonMathias);
    let text = project.to_json().unwrap();
    let edit = |from: &str, to: &str| {
        assert!(text.contains(from), "{from}");
        Project::from_json(&text.replacen(from, to, 1))
    };
    let newer = flowsheet_project::FORMAT_VERSION + 1;
    assert_eq!(
        edit(
            "\"format_version\": 5",
            &format!("\"format_version\": {newer}")
        )
        .unwrap_err(),
        ProjectError::UnsupportedVersion(Some(newer))
    );
    assert_eq!(
        edit("\"format_version\": 5", "\"format_version\": 0").unwrap_err(),
        ProjectError::UnsupportedVersion(Some(0))
    );
    assert_eq!(
        edit("\"format_version\": 5", "\"format\": 4").unwrap_err(),
        ProjectError::UnsupportedVersion(None)
    );
    assert!(matches!(
        edit("\"generator\"", "\"unexpected\": 0, \"generator\""),
        Err(ProjectError::Format(_))
    ));
    assert!(matches!(
        edit("0.88,", "0.88, 0.0,"),
        Err(ProjectError::Invalid(_))
    ));
    assert!(matches!(
        Project::from_json("not json"),
        Err(ProjectError::Format(_))
    ));
    assert!(matches!(
        Project::load(std::path::Path::new("does/not/exist.json")),
        Err(ProjectError::Io(_))
    ));
}

#[test]
fn oversized_duplicated_and_out_of_range_content_is_rejected() {
    let project = demonstration(CubicVariantChoice::PengRobinsonBostonMathias);
    let value: serde_json::Value = serde_json::from_str(&project.to_json().unwrap()).unwrap();
    let load = |edit: &dyn Fn(&mut serde_json::Value)| {
        let mut v = value.clone();
        edit(&mut v);
        Project::from_json(&v.to_string())
    };
    let invalid = |r: Result<Project, ProjectError>, needle: &str| match r {
        Err(ProjectError::Invalid(m)) => assert!(m.contains(needle), "{m}"),
        other => panic!("expected Invalid containing {needle:?}, got {other:?}"),
    };

    // Duplicate layout entries are rejected like duplicate feeds (#140).
    invalid(
        load(&|v| {
            let first = v["layout"][0].clone();
            v["layout"].as_array_mut().unwrap().push(first);
        }),
        "appears twice",
    );
    // Identifiers outside the persisted range are rejected (#132).
    for id in [0, MAX_IDENTIFIER + 1, u64::MAX] {
        invalid(
            load(&|v| v["units"][0]["id"] = id.into()),
            "unit identifier",
        );
        invalid(
            load(&|v| v["streams"][0]["id"] = id.into()),
            "stream identifier",
        );
    }
    // Collection and file size limits (#140).
    invalid(
        load(&|v| {
            let unit = v["units"][0].clone();
            let units = v["units"].as_array_mut().unwrap();
            for i in 0..=MAX_UNITS as u64 {
                let mut u = unit.clone();
                u["id"] = (1_000_000 + i).into();
                units.push(u);
            }
        }),
        "units exceed",
    );
    invalid(
        load(&|v| {
            let stream = v["streams"][0].clone();
            let streams = v["streams"].as_array_mut().unwrap();
            streams.extend(std::iter::repeat_n(stream, MAX_STREAMS + 1));
        }),
        "streams exceed",
    );
    let mut huge = project.to_json().unwrap();
    huge.push_str(&" ".repeat(MAX_PROJECT_FILE_BYTES as usize));
    invalid(Project::from_json(&huge), "MiB limit");
    let path = std::env::temp_dir().join(format!(
        "flowsheet-project-oversized-{}.json",
        std::process::id()
    ));
    std::fs::write(&path, &huge).unwrap();
    let loaded = Project::load(&path);
    std::fs::remove_file(&path).unwrap();
    invalid(loaded, "MiB limit");
}

#[test]
fn the_last_allocated_identifiers_save_and_reopen() {
    let mut project = demonstration(CubicVariantChoice::PengRobinsonBostonMathias);
    let feed = project.flowsheet.add_unit(UnitKind::Feed);
    let last_unit = project.flowsheet.add_unit(UnitKind::Product);
    let mut value: serde_json::Value = serde_json::from_str(&project.to_json().unwrap()).unwrap();
    value["units"][last_unit.0 as usize - 1]["id"] = (MAX_IDENTIFIER - 1).into();
    value["streams"][0]["id"] = (MAX_IDENTIFIER - 1).into();
    let mut loaded = Project::from_json(&value.to_string()).unwrap();
    let product = loaded.flowsheet.try_add_unit(UnitKind::Product).unwrap();
    assert_eq!(product, UnitId(MAX_IDENTIFIER));
    assert_eq!(
        loaded
            .flowsheet
            .connect(PortRef::new(feed, 0), PortRef::new(product, 0)),
        Ok(StreamId(MAX_IDENTIFIER))
    );
    let reopened = Project::from_json(&loaded.to_json().unwrap()).unwrap();
    assert!(
        reopened
            .flowsheet
            .same_calculation_inputs(&loaded.flowsheet)
    );
}

#[test]
fn oversized_projects_do_not_replace_an_existing_file() {
    let path = scratch("write-limits").join("project.json");
    let baseline = demonstration(CubicVariantChoice::PengRobinson);
    baseline.save(&path).unwrap();
    let original = std::fs::read(&path).unwrap();

    let mut oversized = Project::new(baseline.package.clone());
    for _ in 0..=MAX_UNITS {
        oversized.flowsheet.add_unit(UnitKind::Product);
    }
    assert!(
        matches!(oversized.save(&path), Err(ProjectError::Invalid(message)) if message.contains("units exceed"))
    );

    let mut oversized = baseline;
    let product = unit(&oversized, UnitKind::Product);
    oversized
        .flowsheet
        .rename_unit(product, "\\".repeat(MAX_PROJECT_FILE_BYTES as usize / 2));
    assert!(
        matches!(oversized.save(&path), Err(ProjectError::Invalid(message)) if message.contains("MiB limit"))
    );
    assert_eq!(std::fs::read(&path).unwrap(), original);
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn reloaded_projects_continue_identifiers_and_tags() {
    let mut project = demonstration(CubicVariantChoice::PengRobinsonBostonMathias);
    project.results = Some(solve(&project));
    // Delete the last stream and unit, then save: no identifier may be reused
    // for a result that belonged to the deleted items.
    let liquid = project
        .flowsheet
        .units()
        .find(|u| u.name == "Liquid")
        .unwrap()
        .id;
    project.flowsheet.remove_unit(liquid);
    let text = project.to_json().unwrap();
    let mut loaded = Project::from_json(&text).unwrap();
    assert!(!loaded.results.as_ref().unwrap().units.contains_key(&liquid));
    let p = loaded.flowsheet.add_unit(UnitKind::Product);
    assert_eq!(loaded.flowsheet.unit(p).unwrap().name, "Product 2");
    let m = loaded.flowsheet.add_unit(UnitKind::Mixer);
    assert_eq!(loaded.flowsheet.unit(m).unwrap().name, "M-101");
    let fps: Fingerprints = loaded.fingerprints();
    assert_eq!(
        loaded.results.as_ref().unwrap().unit_currency(p, &fps),
        Currency::Missing
    );
}

#[test]
fn version_5_is_written_and_version_1_to_4_files_still_load() {
    assert_eq!(flowsheet_project::FORMAT_VERSION, 7);
    let mut project = demonstration(CubicVariantChoice::PengRobinson);
    project.results = Some(solve(&project));
    let text = project.to_json().unwrap();
    assert!(text.contains("\"format_version\": 5"));

    // Versions 1 to 3 have neither reactor nor energy records. A compatible
    // project is written back as version 5.
    for old in [1, 2, 3, 4] {
        let older = text.replacen(
            "\"format_version\": 5",
            &format!("\"format_version\": {old}"),
            1,
        );
        let loaded = Project::from_json(&older).unwrap();
        assert_eq!(loaded.results, project.results);
        assert_eq!(loaded.to_json().unwrap(), text);
    }

    // The committed A10 example is a version-1 input-only project.
    let example = include_str!("../../../examples/recycle.flowsheet.json");
    assert!(example.contains("\"format_version\": 1"));
    let loaded = Project::from_json(example).unwrap();
    assert!(loaded.to_json().unwrap().contains("\"format_version\": 5"));
}

#[test]
fn subflowsheets_write_version_6_and_legacy_windows_get_tags_in_order() {
    let mut project = demonstration(CubicVariantChoice::PengRobinson);
    let units: Vec<_> = project.flowsheet.units().map(|unit| unit.id).collect();
    project.subflowsheets = vec![
        flowsheet_project::Subflowsheet {
            units: units[4..6].to_vec(),
            minimized: true,
            tag: 9,
            name: Some("Separation".into()),
            parent: None,
            solve_as_block: None,
            package: None,
        },
        flowsheet_project::Subflowsheet {
            units: units[..3].to_vec(),
            minimized: false,
            tag: 3,
            name: None,
            parent: None,
            solve_as_block: None,
            package: None,
        },
    ];
    let saved = project.to_json().unwrap();
    assert!(saved.contains("\"format_version\": 6"));
    let reopened = Project::from_json(&saved).unwrap();
    assert_eq!(reopened.subflowsheets, project.subflowsheets);
    assert_eq!(reopened.to_json().unwrap(), saved);
    assert!(
        reopened
            .flowsheet
            .same_calculation_inputs(&project.flowsheet)
    );

    let mut legacy: serde_json::Value = serde_json::from_str(&saved).unwrap();
    legacy["format_version"] = 5.into();
    for window in legacy["subflowsheets"].as_array_mut().unwrap() {
        window.as_object_mut().unwrap().remove("tag");
        window.as_object_mut().unwrap().remove("name");
    }
    let reopened = Project::from_json(&legacy.to_string()).unwrap();
    assert_eq!(reopened.subflowsheets[0].tag, 1);
    assert_eq!(reopened.subflowsheets[1].tag, 2);
    assert_eq!(
        reopened.subflowsheets[0].units,
        project.subflowsheets[0].units
    );
    assert!(reopened.subflowsheets[0].minimized);
    assert!(reopened.subflowsheets[0].name.is_none());
}

#[test]
fn nested_subflowsheets_round_trip_and_validate_the_tree() {
    use flowsheet_project::{MAX_SUBFLOWSHEET_DEPTH, Subflowsheet, SubflowsheetTree};

    let mut project = demonstration(CubicVariantChoice::PengRobinson);
    let units: Vec<_> = project.flowsheet.units().map(|unit| unit.id).collect();
    project.subflowsheets = vec![
        Subflowsheet {
            units: units[..2].to_vec(),
            minimized: true,
            tag: 3,
            name: None,
            parent: Some(1),
            solve_as_block: None,
            package: None,
        },
        Subflowsheet {
            units: vec![units[2]],
            minimized: false,
            tag: 1,
            name: None,
            parent: None,
            solve_as_block: None,
            package: None,
        },
    ];

    let saved = project.to_json().unwrap();
    assert!(saved.contains("\"format_version\": 7"));
    let loaded = Project::from_json(&saved).unwrap();
    assert_eq!(loaded.subflowsheets, project.subflowsheets);
    assert!(loaded.flowsheet.same_calculation_inputs(&project.flowsheet));
    let tree = SubflowsheetTree::new(&loaded.subflowsheets);
    assert_eq!(tree.innermost(units[0]), Some(0));
    assert_eq!(tree.ancestors(0).collect::<Vec<_>>(), [1]);
    assert_eq!(tree.path(0), "SF-01 › SF-03");
    let boundary: Vec<_> = tree
        .boundary_streams(1, &loaded.flowsheet)
        .map(|s| s.id)
        .collect();
    let expected: Vec<_> = loaded
        .flowsheet
        .streams()
        .filter(|s| units[..3].contains(&s.from.unit) != units[..3].contains(&s.to.unit))
        .map(|s| s.id)
        .collect();
    assert!(!boundary.is_empty());
    assert_eq!(boundary, expected);

    for (field, value) in [
        ("parent", serde_json::json!(3)),
        ("parent", serde_json::json!(99)),
        ("units", serde_json::json!([units[0].0])),
    ] {
        let mut invalid: serde_json::Value = serde_json::from_str(&saved).unwrap();
        invalid["subflowsheets"][1][field] = value;
        assert!(Project::from_json(&invalid.to_string()).is_err());
    }
    let older = saved.replace("\"format_version\": 7", "\"format_version\": 6");
    assert!(Project::from_json(&older).is_err());

    for depth in 2..=MAX_SUBFLOWSHEET_DEPTH {
        let tag = depth as u64 + 2;
        let root = project.subflowsheets.last_mut().unwrap();
        root.parent = Some(tag);
        project.subflowsheets.push(Subflowsheet {
            units: vec![],
            minimized: false,
            tag,
            name: None,
            parent: None,
            solve_as_block: None,
            package: None,
        });
        assert_eq!(project.to_json().is_ok(), depth < MAX_SUBFLOWSHEET_DEPTH);
    }
}

/// The demonstration feeds routed through a heat exchanger that moves 1 kW
/// from feed B (350 K, hot side) to feed A (330 K, cold side).
fn exchanger_project() -> (Project, UnitId) {
    let mut project = demonstration(CubicVariantChoice::PengRobinsonBostonMathias);
    let fs = &mut project.flowsheet;
    let feed_at = |fs: &flowsheet_core::Flowsheet, t: f64| {
        fs.units()
            .find(|u| matches!(u.spec, UnitSpec::Feed { temperature_k: Some(x), .. } if x == t))
            .unwrap()
            .id
    };
    let (a, b) = (feed_at(fs, 330.0), feed_at(fs, 350.0));
    let others: Vec<_> = fs
        .units()
        .filter(|u| u.kind != UnitKind::Feed)
        .map(|u| u.id)
        .collect();
    for id in others {
        fs.remove_unit(id);
    }
    let ex = fs.add_unit(UnitKind::HeatExchanger);
    fs.set_spec(
        ex,
        UnitSpec::HeatExchanger {
            thermal: ExchangerSpec::Duty(Some(1000.0)),
            hot_pressure_drop_pa: 0.0,
            cold_pressure_drop_pa: 0.0,
            sizing: None,
        },
    );
    fs.connect(PortRef::new(b, 0), PortRef::new(ex, 0)).unwrap();
    fs.connect(PortRef::new(a, 0), PortRef::new(ex, 1)).unwrap();
    for port in [2, 3] {
        let product = fs.add_unit(UnitKind::Product);
        fs.connect(PortRef::new(ex, port), PortRef::new(product, 0))
            .unwrap();
    }
    project.layout.retain(|id, _| *id == a || *id == b);
    (project, ex)
}

#[test]
fn exchanger_transferred_duty_is_stored_saved_and_reloaded() {
    let (mut project, ex) = exchanger_project();
    let results = solve(&project);
    let r = &results.units[&ex];
    assert_eq!(r.duty_w, 0.0);
    assert_eq!(r.transferred_duty_w, Some(1000.0));
    assert_eq!(r.heat_exchanger_sizing, None);
    for (id, u) in &results.units {
        if *id != ex {
            assert_eq!(u.transferred_duty_w, None, "unit {id}");
        }
    }
    project.results = Some(results);
    let text = project.to_json().unwrap();
    assert!(text.contains("\"format_version\": 5"));
    assert_eq!(text.matches("\"transferred_duty_w\": 1000.0").count(), 1);
    let loaded = Project::from_json(&text).unwrap();
    assert_eq!(loaded.results, project.results);
    let fps = loaded.fingerprints();
    assert_eq!(
        loaded.results.as_ref().unwrap().unit_currency(ex, &fps),
        Currency::Current
    );

    // A version-2 file has no transferred duty: it loads without one and is
    // written back as version 4, still without one until recalculated.
    let v2 = text
        .replacen("\"format_version\": 5", "\"format_version\": 2", 1)
        .replace("\"transferred_duty_w\": 1000.0,", "");
    assert!(!v2.contains("transferred_duty_w"));
    let loaded = Project::from_json(&v2).unwrap();
    let stored = &loaded.results.as_ref().unwrap().units[&ex];
    assert_eq!((stored.duty_w, stored.transferred_duty_w), (0.0, None));
    assert_eq!(stored.heat_exchanger_sizing, None);
    let resaved = loaded.to_json().unwrap();
    assert!(resaved.contains("\"format_version\": 5"));
    assert!(!resaved.contains("transferred_duty_w"));

    // Non-finite values cannot be saved.
    project
        .results
        .as_mut()
        .unwrap()
        .units
        .get_mut(&ex)
        .unwrap()
        .transferred_duty_w = Some(f64::INFINITY);
    assert!(matches!(project.to_json(), Err(ProjectError::Invalid(_))));
}

fn set_sizing(project: &mut Project, ex: UnitId, basis: HeatExchangerSizingBasis) {
    let mut spec = project.flowsheet.unit(ex).unwrap().spec.clone();
    let UnitSpec::HeatExchanger { sizing, .. } = &mut spec else {
        unreachable!()
    };
    *sizing = Some(basis);
    project.flowsheet.set_spec(ex, spec);
}

fn sizing_basis() -> HeatExchangerSizingBasis {
    HeatExchangerSizingBasis {
        overall_u_w_m2_k: Some(200.0),
        correction_factor: Some(0.8),
        minimum_approach_k: Some(5.0),
        maximum_profile_deviation_k: Some(1.0),
        area_margin_fraction: Some(0.20),
    }
}

#[test]
fn opt_in_sizing_uses_normal_project_solve_and_keeps_material_results() {
    let (mut project, ex) = exchanger_project();
    for (id, temperature, flow) in [
        (
            project
                .flowsheet
                .stream_at(PortRef::new(ex, 0))
                .unwrap()
                .from
                .unit,
            350.0,
            20.0,
        ),
        (
            project
                .flowsheet
                .stream_at(PortRef::new(ex, 1))
                .unwrap()
                .from
                .unit,
            330.0,
            100.0,
        ),
    ] {
        project.flowsheet.set_spec(
            id,
            UnitSpec::Feed {
                temperature_k: Some(temperature),
                pressure_pa: Some(200_000.0),
                molar_flow_mol_s: Some(flow),
            },
        );
    }
    let ordinary = solve(&project);
    let basis = sizing_basis();
    set_sizing(&mut project, ex, basis);
    let loaded = Project::from_json(&project.to_json().unwrap()).unwrap();
    assert_eq!(
        loaded.flowsheet.unit(ex).unwrap().spec,
        project.flowsheet.unit(ex).unwrap().spec
    );
    let sized = solve(&loaded);
    let result = &sized.units[&ex];
    let estimate = result
        .heat_exchanger_sizing
        .as_ref()
        .unwrap()
        .as_ref()
        .unwrap();
    assert!(estimate.minimum_sampled_approach_k >= 5.0);
    assert!((estimate.required_ua_w_k * estimate.corrected_lmtd_k - 1000.0).abs() < 1e-9);
    assert_eq!(
        estimate.calculated_area_m2 * 1.2,
        estimate.area_with_margin_m2
    );
    assert_eq!(result.duty_w, 0.0);
    assert_eq!(
        result.scaled_energy_residual,
        ordinary.units[&ex].scaled_energy_residual
    );
    for (id, stream) in &sized.streams {
        assert_eq!(stream.state, ordinary.streams[id].state);
        assert_eq!(
            stream.molar_flow_mol_s,
            ordinary.streams[id].molar_flow_mol_s
        );
    }
    project.results = Some(sized);
    let loaded = Project::from_json(&project.to_json().unwrap()).unwrap();
    assert_eq!(loaded.results, project.results);
    assert_eq!(
        loaded
            .results
            .as_ref()
            .unwrap()
            .unit_currency(ex, &loaded.fingerprints()),
        Currency::Current
    );
    set_sizing(
        &mut project,
        ex,
        HeatExchangerSizingBasis {
            correction_factor: None,
            ..basis
        },
    );
    assert_eq!(
        project
            .results
            .as_ref()
            .unwrap()
            .unit_currency(ex, &project.fingerprints()),
        Currency::Stale
    );
    let missing = solve(&project);
    let result = &missing.units[&ex];
    assert!(matches!(
        &result.heat_exchanger_sizing,
        Some(Err(HeatExchangerSizingIssue::MissingData { .. }))
    ));
    assert_eq!(result.transferred_duty_w, Some(1000.0));
}

#[test]
fn solved_condensing_exchanger_is_outside_sensible_sizing_domain() {
    let (mut project, ex) = exchanger_project();
    project.package = flowsheet_project::PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["propane".into()],
        "Pure propane test",
    );
    project.package.ph_minimum_temperature_k = 200.0;
    project.package.ph_maximum_temperature_k = 400.0;
    for (port, temperature, flow) in [(0, 350.0, 1.0), (1, 225.0, 100.0)] {
        let feed = project
            .flowsheet
            .stream_at(PortRef::new(ex, port))
            .unwrap()
            .from
            .unit;
        project.feeds.insert(feed, vec![1.0]);
        project.flowsheet.set_spec(
            feed,
            UnitSpec::Feed {
                temperature_k: Some(temperature),
                pressure_pa: Some(1_000_000.0),
                molar_flow_mol_s: Some(flow),
            },
        );
    }
    project.flowsheet.set_spec(
        ex,
        UnitSpec::HeatExchanger {
            thermal: ExchangerSpec::HotOutletTemperature(Some(275.0)),
            hot_pressure_drop_pa: 0.0,
            cold_pressure_drop_pa: 0.0,
            sizing: Some(sizing_basis()),
        },
    );
    let result = solve(&project);
    let result = &result.units[&ex];
    assert!(result.transferred_duty_w.unwrap() > 0.0);
    assert!(matches!(&result.heat_exchanger_sizing,
        Some(Err(HeatExchangerSizingIssue::OutsideDomain { message })) if message.contains("changes phase")));
}

fn directory_entries(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn saving_replaces_the_file_atomically_and_failures_keep_the_original() {
    let dir = scratch("atomic");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("p.flowsheet.json");
    let mut project = demonstration(CubicVariantChoice::PengRobinson);
    project.save(&path).unwrap();
    let original = std::fs::read_to_string(&path).unwrap();

    // Overwriting an existing file works and leaves no temporary files.
    project.display_units = flowsheet_project::DisplayUnitSet::Si;
    project.save(&path).unwrap();
    let replaced = std::fs::read_to_string(&path).unwrap();
    assert_ne!(replaced, original);
    assert_eq!(
        directory_entries(&dir),
        vec!["p.flowsheet.json".to_string()]
    );

    // A save that fails before writing leaves the file untouched.
    let mut broken = project.clone();
    let feed = unit(&broken, UnitKind::Feed);
    broken.feeds.get_mut(&feed).unwrap()[0] = f64::NAN;
    assert!(matches!(broken.save(&path), Err(ProjectError::Invalid(_))));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), replaced);

    // A save whose final rename fails cleans up its temporary file.
    let blocked = dir.join("blocked");
    std::fs::create_dir_all(blocked.join("occupied")).unwrap();
    assert!(matches!(project.save(&blocked), Err(ProjectError::Io(_))));
    assert!(blocked.join("occupied").is_dir());
    assert_eq!(
        directory_entries(&dir),
        vec!["blocked".to_string(), "p.flowsheet.json".to_string()]
    );

    // Windows refuses to replace a read-only file: the original survives.
    #[cfg(windows)]
    {
        let mut perms = std::fs::metadata(&path).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&path, perms.clone()).unwrap();
        project.display_units = flowsheet_project::DisplayUnitSet::ProcessMetric;
        let result = project.save(&path);
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        std::fs::set_permissions(&path, perms).unwrap();
        assert!(matches!(result, Err(ProjectError::Io(_))), "{result:?}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), replaced);
        assert_eq!(
            directory_entries(&dir),
            vec!["blocked".to_string(), "p.flowsheet.json".to_string()]
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn invalid_logical_records_are_rejected_on_save_and_load() {
    use flowsheet_core::units::SimpleLogicalSpec;
    use flowsheet_core::units::simple_logical::{
        MaterialCellProperty, SelectorSpec, SpreadsheetCell, SpreadsheetSpec, VirtualStreamSpec,
    };
    use serde_json::{Value, json};

    let dir = scratch("logical-structure");
    let path = dir.join("p.flowsheet.json");
    let mut project = Project::new(demonstration(CubicVariantChoice::PengRobinson).package);
    let sheet = project.flowsheet.add_unit(UnitKind::Spreadsheet);
    let route = project.flowsheet.add_unit(UnitKind::VirtualStream);
    let selector = project.flowsheet.add_unit(UnitKind::Selector);
    let sheet_spec = |cell| {
        UnitSpec::SimpleLogical(SimpleLogicalSpec::Spreadsheet(SpreadsheetSpec {
            cells: [("A1".parse().unwrap(), cell)].into(),
        }))
    };
    project
        .flowsheet
        .try_set_spec(
            sheet,
            sheet_spec(SpreadsheetCell::Energy {
                stream: Some(StreamId(50)),
            }),
        )
        .unwrap();
    project.save(&path).unwrap();
    let original = std::fs::read_to_string(&path).unwrap();
    let loaded = Project::from_json(&original).unwrap();
    assert!(loaded.flowsheet.same_calculation_inputs(&project.flowsheet));
    assert!(loaded.flowsheet.stream(StreamId(50)).is_none());
    let file: Value = serde_json::from_str(&original).unwrap();

    for (kind, spec, key, value, field) in [
        (
            sheet,
            sheet_spec(SpreadsheetCell::Energy {
                stream: Some(StreamId(0)),
            }),
            "cells",
            json!({"A1": {"type": "energy", "stream": 0}}),
            "spreadsheet cell A1: stream ID 0",
        ),
        (
            sheet,
            sheet_spec(SpreadsheetCell::Material {
                stream: Some(StreamId(MAX_IDENTIFIER + 1)),
                property: MaterialCellProperty::MolarFlow,
            }),
            "cells",
            json!({"A1": {"type": "material", "stream": MAX_IDENTIFIER + 1, "property": "molar_flow_mol_s"}}),
            "spreadsheet cell A1: stream ID",
        ),
        (
            selector,
            UnitSpec::SimpleLogical(SimpleLogicalSpec::Selector(SelectorSpec {
                inlets: 1,
                selected_inlet: Some(1),
            })),
            "inlets",
            json!(1),
            "inlets 1 is outside 2..=12",
        ),
        (
            route,
            UnitSpec::SimpleLogical(SimpleLogicalSpec::VirtualStream(VirtualStreamSpec {
                outlet_factors: vec![],
                ..VirtualStreamSpec::default()
            })),
            "outlet_factors",
            json!([]),
            "outlets must be between",
        ),
        (
            route,
            UnitSpec::SimpleLogical(SimpleLogicalSpec::VirtualStream(VirtualStreamSpec {
                inlets: 13,
                ..VirtualStreamSpec::default()
            })),
            "inlets",
            json!(13),
            "inlets 13 is outside 1..=12",
        ),
    ] {
        let mut invalid = project.clone();
        invalid.flowsheet.try_set_spec(kind, spec).unwrap();
        let error = invalid.save(&path).unwrap_err();
        assert!(
            matches!(&error, ProjectError::Invalid(message) if message.contains(field)),
            "{error}"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        let mut invalid = file.clone();
        let unit = invalid["units"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|u| u["id"] == json!(kind.0))
            .unwrap();
        unit["spec"]["unit"][key] = value;
        let error = Project::from_json(&invalid.to_string()).unwrap_err();
        assert!(error.to_string().contains(field), "{error}");
    }
    assert_eq!(directory_entries(&dir), vec!["p.flowsheet.json"]);
    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[test]
fn non_finite_numbers_are_rejected_when_saving() {
    let base = demonstration(CubicVariantChoice::PengRobinson);
    let invalid = |p: &Project| matches!(p.to_json(), Err(ProjectError::Invalid(_)));
    assert!(base.to_json().is_ok());

    let mut p = base.clone();
    let cooler = unit(&p, UnitKind::Cooler);
    let UnitSpec::HeatExchange { thermal, .. } = p.flowsheet.unit(cooler).unwrap().spec else {
        panic!("cooler spec");
    };
    p.flowsheet.set_spec(
        cooler,
        UnitSpec::HeatExchange {
            thermal,
            pressure_drop_pa: f64::INFINITY,
        },
    );
    assert!(invalid(&p));

    let mut p = base.clone();
    let valve = unit(&p, UnitKind::Valve);
    p.flowsheet.set_spec(
        valve,
        UnitSpec::Valve {
            pressure: PressureSpec::OutletPressure(Some(f64::NAN)),
        },
    );
    assert!(invalid(&p));

    let mut p = base.clone();
    let feed = unit(&p, UnitKind::Feed);
    p.feeds.get_mut(&feed).unwrap()[1] = f64::NEG_INFINITY;
    assert!(invalid(&p));

    let mut p = base.clone();
    p.layout.insert(feed, [f32::NAN, 0.0]);
    assert!(invalid(&p));

    let mut p = base.clone();
    p.package.kij[0][1] = f64::NAN;
    assert!(invalid(&p));

    let mut p = base.clone();
    let mut r = solve(&p);
    r.units.values_mut().next().unwrap().duty_w = f64::NAN;
    p.results = Some(r);
    assert!(invalid(&p));

    let mut p = base.clone();
    let mut r = solve(&p);
    let s = r.streams.values_mut().next().unwrap();
    s.state.as_mut().unwrap().mole_fractions[0] = f64::INFINITY;
    p.results = Some(r);
    assert!(invalid(&p));
}

#[test]
fn solving_with_a_package_of_another_selection_fails() {
    let project = demonstration(CubicVariantChoice::PengRobinsonBostonMathias);
    let mut other = project.package.clone();
    other.variant = CubicVariantChoice::PengRobinson;
    let stale = other.prepare().unwrap();
    let f = solve_project(&project, &stale, |_| ControlFlow::Continue(()), 0).unwrap_err();
    assert!(!f.cancelled);
    assert!(
        f.message.contains("different package selection"),
        "{}",
        f.message
    );

    let mut options = project.package.clone();
    options.ph_maximum_temperature_k = 550.0;
    let f = solve_project(
        &project,
        &options.prepare().unwrap(),
        |_| ControlFlow::Continue(()),
        0,
    )
    .unwrap_err();
    assert!(f.message.contains("different package selection"));

    // The prepared package carries the same identity as the selection.
    let own = project.package.prepare().unwrap();
    assert_eq!(
        Some(own.fingerprint()),
        Fingerprints::package(&project.package)
    );
    assert_eq!(own.provenance(), &project.package.provenance().unwrap());
    let r = solve_project(&project, &own, |_| ControlFlow::Continue(()), 0).unwrap();
    let fps = project.fingerprints();
    assert!(
        project
            .flowsheet
            .units()
            .all(|u| r.unit_currency(u.id, &fps) == Currency::Current)
    );
}

#[test]
fn stored_results_must_match_the_component_count() {
    let mut project = demonstration(CubicVariantChoice::PengRobinson);
    project.results = Some(solve(&project));
    let text = project.to_json().unwrap();
    let mut value: serde_json::Value = serde_json::from_str(&text).unwrap();
    let streams = value["results"]["streams"].as_object_mut().unwrap();
    let state = streams.values_mut().next().unwrap()["state"]
        .as_object_mut()
        .unwrap();
    state["mole_fractions"].as_array_mut().unwrap().pop();
    let err = Project::from_json(&value.to_string()).unwrap_err();
    assert!(
        matches!(&err, ProjectError::Invalid(m) if m.contains("mole fractions")),
        "{err}"
    );

    let mut value: serde_json::Value = serde_json::from_str(&text).unwrap();
    let streams = value["results"]["streams"].as_object_mut().unwrap();
    let phase = &mut streams.values_mut().next().unwrap()["state"]["phases"][0];
    phase["mole_fractions"]
        .as_array_mut()
        .unwrap()
        .push(0.0.into());
    assert!(matches!(
        Project::from_json(&value.to_string()),
        Err(ProjectError::Invalid(_))
    ));
}

#[test]
fn packages_without_components_are_rejected_on_load() {
    let project = demonstration(CubicVariantChoice::PengRobinson);
    let mut value: serde_json::Value = serde_json::from_str(&project.to_json().unwrap()).unwrap();
    value["package"]["components"] = serde_json::json!([]);
    value["package"]["kij"] = serde_json::json!([]);
    value["feeds"] = serde_json::json!([]);
    let err = Project::from_json(&value.to_string()).unwrap_err();
    assert!(
        matches!(&err, ProjectError::Package(m) if m.contains("at least one component")),
        "{err}"
    );
}

#[test]
fn energy_streams_and_every_unit_kind_round_trip_in_version_4() {
    let mut project = demonstration(CubicVariantChoice::PengRobinsonBostonMathias);
    let cooler = unit(&project, UnitKind::Cooler);
    let fs = &mut project.flowsheet;
    let sink = fs.add_unit(UnitKind::EnergySink);
    // Cooler energy port follows its two material ports.
    let q = fs
        .connect(PortRef::new(cooler, 2), PortRef::new(sink, 0))
        .unwrap();
    let results = solve(&project);
    let removed = -results.units[&cooler].duty_w;
    assert!(removed > 0.0);
    assert_eq!(results.energy_streams[&q].duty_w, removed);
    assert!(!results.streams.contains_key(&q));
    project.results = Some(results);
    // Every kind's default record is written and read back.
    for kind in UnitKind::ALL {
        project.flowsheet.add_unit(kind);
    }
    let text = project.to_json().unwrap();
    assert!(text.contains("\"energy_streams\""));
    assert!(text.contains("\"type\": \"cstr\""));
    let loaded = Project::from_json(&text).unwrap();
    assert!(loaded.flowsheet.same_calculation_inputs(&project.flowsheet));
    assert_eq!(loaded.results, project.results);
    assert_eq!(loaded.to_json().unwrap(), text);
    let fps = loaded.fingerprints();
    let stored = loaded.results.as_ref().unwrap();
    assert_eq!(
        stored.stream_currency(&loaded.flowsheet, q, &fps),
        Currency::Current
    );
    // The energy stream depends on both ends: editing the cooler makes it stale.
    let mut edited = loaded.clone();
    edited.flowsheet.set_spec(
        cooler,
        UnitSpec::HeatExchange {
            thermal: flowsheet_core::ThermalSpec::OutletTemperature(Some(250.0)),
            pressure_drop_pa: 0.0,
        },
    );
    let fps = edited.fingerprints();
    assert_eq!(
        stored.stream_currency(&edited.flowsheet, q, &fps),
        Currency::Stale
    );
}
