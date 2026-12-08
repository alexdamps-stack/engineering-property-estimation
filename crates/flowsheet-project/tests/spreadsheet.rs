use std::ops::ControlFlow;

use flowsheet_core::units::SimpleLogicalSpec;
use flowsheet_core::units::simple_logical::{
    AdjustSpec, AuditDirection, AuditReference, AuditSource, BalanceSolveSpec, BalanceSpec,
    CellAddress, MaterialCellProperty, MultiplierSpec, SetQuantity, SetSource, SetSpec,
    SetStreamProperty, SetTarget, SetTargetField, SpreadsheetCell, SpreadsheetSpec,
};
use flowsheet_core::{
    DiagnosticKind, EnergySourceDuty, PortRef, StreamId, ThermalSpec, UnitId, UnitKind, UnitSpec,
};
use flowsheet_project::{
    CubicVariantChoice, Currency, PackageSelection, Project, ResultSet, export_spreadsheet_csv,
    parse_spreadsheet_csv, recycle_demonstration, solve_project,
};

fn project() -> Project {
    Project::new(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["methane".into()],
        "pure methane for calculator stream binding tests",
    ))
}

fn solve(project: &Project) -> ResultSet {
    solve_project(
        project,
        &project.package.prepare().unwrap(),
        |_| ControlFlow::Continue(()),
        0,
    )
    .unwrap()
}

fn formula(text: &str) -> SpreadsheetCell {
    SpreadsheetCell::Formula(text.into())
}

fn material(stream: StreamId, property: MaterialCellProperty) -> SpreadsheetCell {
    SpreadsheetCell::Material {
        stream: Some(stream),
        property,
    }
}

fn set_cells(project: &mut Project, sheet: UnitId, cells: &[(&str, SpreadsheetCell)]) {
    let spec = SpreadsheetSpec {
        cells: cells
            .iter()
            .map(|(address, cell)| (address.parse::<CellAddress>().unwrap(), cell.clone()))
            .collect(),
    };
    assert!(project.flowsheet.set_spec(
        sheet,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::Spreadsheet(spec))
    ));
}

#[test]
fn arithmetic_resolves_forward_references_and_reports_independent_cell_errors() {
    let mut project = project();
    let sheet = project.flowsheet.add_unit(UnitKind::Spreadsheet);
    set_cells(
        &mut project,
        sheet,
        &[
            ("A1", formula(" = ( B2 + -2 ) * 1.5e1 / +3 - 1")),
            ("B2", formula("2 + 3 * 4 - 8 / 2 / 2")),
            ("A2", formula("b2 - .5")),
            ("A3", formula("A4 + H16 + A5")),
            ("A4", formula("A3")),
            ("A5", formula("A4")),
            ("A6", formula("A5")),
            ("A7", formula("A7")),
            ("B3", formula("H16")),
            ("B4", formula("1 / -0")),
            ("B5", formula("1e999")),
            ("B6", formula("1e308 * 10 / 10")),
            ("B7", formula("1 + )")),
            ("B8", formula("Z99")),
            ("B9", formula(&" ".repeat(513))),
            ("B10", formula(&format!("{}1", "-".repeat(33)))),
            ("B11", formula("1 + 2 unexpected")),
        ],
    );
    let solved = solve(&project);
    let cells = solved.units[&sheet].spreadsheet.as_ref().unwrap();
    assert_eq!(cells["A1"], Ok(49.0));
    assert_eq!(cells["B2"], Ok(12.0));
    assert_eq!(cells["A2"], Ok(11.5));
    for address in ["A3", "A4", "A5", "A7"] {
        assert_eq!(
            cells[address].as_ref().unwrap_err(),
            "Circular cell reference"
        );
    }
    for (address, error) in [
        ("A6", "Cell A5 has an error"),
        ("B3", "Cell H16 is empty"),
        ("B4", "Division by zero"),
        ("B5", "Non-finite value"),
        ("B6", "Non-finite value"),
        ("B7", "Invalid arithmetic formula"),
        ("B8", "Cell address must be in A1:H16"),
        ("B9", "Formula exceeds 512 bytes"),
        ("B10", "Formula nesting exceeds 32 levels"),
        ("B11", "Invalid arithmetic formula"),
    ] {
        assert_eq!(cells[address].as_ref().unwrap_err(), error);
    }
}

#[test]
fn bindings_read_final_streams_and_round_trip_with_precise_currency() {
    let mut project = project();
    let fs = &mut project.flowsheet;
    // The first unit in process order can observe streams solved later.
    let sheet = fs.add_unit(UnitKind::Spreadsheet);
    let unrelated = fs.add_unit(UnitKind::Spreadsheet);
    let feed = fs.add_unit(UnitKind::Feed);
    fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(300.0),
            pressure_pa: Some(2e6),
            molar_flow_mol_s: Some(2.0),
        },
    );
    project.feeds.insert(feed, vec![1.0]);
    let heater = fs.add_unit(UnitKind::Heater);
    let at_duty = |duty| UnitSpec::HeatExchange {
        thermal: ThermalSpec::Duty(Some(duty)),
        pressure_drop_pa: 0.0,
    };
    fs.set_spec(heater, at_duty(250.0));
    let source = fs.add_unit(UnitKind::EnergySource);
    fs.set_spec(
        source,
        UnitSpec::EnergySource {
            duty: EnergySourceDuty::Calculated,
        },
    );
    let product = fs.add_unit(UnitKind::Product);
    let multiplier = fs.add_unit(UnitKind::Multiplier);
    fs.set_spec(
        multiplier,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::Multiplier(MultiplierSpec {
            factor: Some(0.0),
        })),
    );
    let inlet = fs
        .connect(PortRef::new(feed, 0), PortRef::new(heater, 0))
        .unwrap();
    fs.connect(PortRef::new(heater, 1), PortRef::new(multiplier, 0))
        .unwrap();
    let energy = fs
        .connect(PortRef::new(source, 0), PortRef::new(heater, 2))
        .unwrap();
    let empty = fs
        .connect(PortRef::new(multiplier, 1), PortRef::new(product, 0))
        .unwrap();
    use MaterialCellProperty as P;
    set_cells(
        &mut project,
        sheet,
        &[
            ("A1", formula("A2 / B2")),
            (
                "A2",
                SpreadsheetCell::Energy {
                    stream: Some(energy),
                },
            ),
            ("B2", material(inlet, P::MolarFlow)),
            ("C2", material(inlet, P::Temperature)),
            ("D2", material(inlet, P::Pressure)),
            ("E2", material(inlet, P::MassFlow)),
            ("F2", material(inlet, P::MolarEnthalpy)),
            ("A3", material(empty, P::Temperature)),
            ("B3", material(empty, P::MolarFlow)),
            (
                "C3",
                SpreadsheetCell::Energy {
                    stream: Some(inlet),
                },
            ),
            ("D3", SpreadsheetCell::Energy { stream: None }),
        ],
    );
    let results = solve(&project);
    let cells = results.units[&sheet].spreadsheet.as_ref().unwrap();
    assert_eq!(cells["A1"], Ok(125.0));
    assert_eq!(cells["A2"], Ok(250.0));
    assert_eq!(cells["C2"], Ok(300.0));
    assert_eq!(cells["D2"], Ok(2e6));
    assert_eq!(cells["E2"], Ok(results.streams[&inlet].mass_flow_kg_s));
    assert_eq!(
        cells["F2"],
        Ok(results.streams[&inlet]
            .state
            .as_ref()
            .unwrap()
            .enthalpy_j_mol)
    );
    assert_eq!(
        cells["A3"],
        Err(format!("Stream {empty} has no thermodynamic state"))
    );
    assert_eq!(cells["B3"], Ok(0.0));
    assert_eq!(
        cells["C3"],
        Err(format!("No solved stream of this type for {inlet}"))
    );
    assert_eq!(cells["D3"], Err("Choose a stream".into()));
    assert_eq!(results.units[&sheet].max_scaled_component_residual, None);
    project.results = Some(results.clone());
    let json = project.to_json().unwrap();
    let mut loaded = Project::from_json(&json).unwrap();
    assert_eq!(loaded.to_json().unwrap(), json);
    assert_eq!(loaded.results, project.results);
    assert_eq!(
        solve(&loaded).units[&sheet].spreadsheet,
        results.units[&sheet].spreadsheet
    );
    assert_eq!(
        results.unit_currency(sheet, &loaded.fingerprints()),
        Currency::Current
    );

    loaded.flowsheet.rename_stream(energy, "Heat");
    assert_eq!(
        results.unit_currency(sheet, &loaded.fingerprints()),
        Currency::Current
    );
    loaded.flowsheet.set_spec(heater, at_duty(500.0));
    let changed = loaded.fingerprints();
    assert_eq!(results.unit_currency(sheet, &changed), Currency::Stale);
    assert_eq!(
        results.unit_currency(unrelated, &changed),
        Currency::Current
    );
    assert_eq!(
        solve(&loaded).units[&sheet].spreadsheet.as_ref().unwrap()["A1"],
        Ok(250.0)
    );

    // Reload with a deleted, highest-numbered stream and reconnect its former
    // ports. The new stream cannot silently inherit the old cell binding.
    let deleted = loaded.flowsheet.disconnect(empty).unwrap();
    let mut loaded = Project::from_json(&loaded.to_json().unwrap()).unwrap();
    assert_ne!(
        loaded.flowsheet.connect(deleted.from, deleted.to).unwrap(),
        empty
    );
    let recalculated = solve(&loaded);
    assert_eq!(
        recalculated.units[&sheet].spreadsheet.as_ref().unwrap()["B3"],
        Err(format!("No solved stream of this type for {empty}"))
    );
}

#[test]
fn spreadsheet_reads_converged_recycle_output() {
    let mut project = recycle_demonstration(CubicVariantChoice::PengRobinson);
    let stream = project
        .flowsheet
        .streams()
        .find(|s| s.name == "recycle")
        .unwrap()
        .id;
    let sheet = project.flowsheet.add_unit(UnitKind::Spreadsheet);
    set_cells(
        &mut project,
        sheet,
        &[("A1", material(stream, MaterialCellProperty::MolarFlow))],
    );
    let results = solve(&project);
    assert!(results.recycle.is_some());
    let unit = &results.units[&sheet];
    assert_eq!(unit.max_scaled_component_residual, None);
    assert_eq!(
        unit.spreadsheet.as_ref().unwrap()["A1"],
        Ok(results.streams[&stream].molar_flow_mol_s)
    );
}

#[test]
fn csv_results_reimport_as_values_and_preserve_literal_text() {
    let mut project = project();
    let sheet = project.flowsheet.add_unit(UnitKind::Spreadsheet);
    let mut spec = parse_spreadsheet_csv(
        "\u{feff}1.2345678901234567,\"012\",=2+2,\"say \"\"hi\"\", then\r\nβ\"\r\n,\"\",,'note\r\n"
            .as_bytes(),
    )
    .unwrap();
    let address = |s: &str| s.parse::<CellAddress>().unwrap();
    assert_eq!(
        spec.cells[&address("B1")],
        SpreadsheetCell::Text("012".into())
    );
    assert_eq!(
        spec.cells[&address("C1")],
        SpreadsheetCell::Text("=2+2".into())
    );
    assert_eq!(
        spec.cells[&address("D1")],
        SpreadsheetCell::Text("say \"hi\", then\r\nβ".into())
    );
    assert!(!spec.cells.contains_key(&address("A2")));
    assert_eq!(
        spec.cells[&address("B2")],
        SpreadsheetCell::Text(String::new())
    );
    spec.cells.insert(address("A3"), formula("=A1 * 10"));
    spec.cells.insert(address("B3"), formula("=A1 / 0"));
    spec.cells.insert(address("C3"), formula("=C1"));
    project.flowsheet.set_spec(
        sheet,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::Spreadsheet(spec.clone())),
    );
    let results = solve(&project);
    let values = results.units[&sheet].spreadsheet.as_ref().unwrap();
    assert_eq!(values["C3"], Err("Cell C1 contains text".into()));
    let csv = export_spreadsheet_csv(&spec, values).unwrap();
    assert_eq!(
        csv,
        "1.2345678901234567,\"012\",\"'=2+2\",\"say \"\"hi\"\", then\r\nβ\"\r\n,\"\",,\"''note\"\r\n12.345678901234567,\"Error: Division by zero\",\"Error: Cell C1 contains text\",\r\n"
    );
    let imported = parse_spreadsheet_csv(csv.as_bytes()).unwrap();
    for cell in ["A1", "B1", "C1", "D1", "B2", "D2"] {
        assert_eq!(imported.cells[&address(cell)], spec.cells[&address(cell)]);
    }
    assert_eq!(
        imported.cells[&address("A3")],
        SpreadsheetCell::Number(values["A3"].clone().unwrap())
    );
    assert_eq!(
        imported.cells[&address("B3")],
        SpreadsheetCell::Text("Error: Division by zero".into())
    );
    let loaded = Project::from_json(&project.to_json().unwrap()).unwrap();
    assert_eq!(
        SpreadsheetSpec::of(&loaded.flowsheet.unit(sheet).unwrap().spec),
        Some(&spec)
    );
}

#[test]
fn localized_csv_round_trips_numbers_and_quoted_text() {
    use flowsheet_project::{
        SpreadsheetCsvDialect, SpreadsheetCsvSource, export_spreadsheet_csv_with_dialect,
    };

    let path = std::env::temp_dir().join(format!("worksheet-local-{}.csv", std::process::id()));
    let input = "26,85;49,015;\"Kühlung, 2 m³; \"\"Süd\"\"\"\r\n";
    std::fs::write(&path, input).unwrap();
    let source = SpreadsheetCsvSource::read(&path).unwrap();
    assert!(source.parse(SpreadsheetCsvDialect::CommaDot).is_err());
    let dialect = SpreadsheetCsvDialect::SemicolonComma;
    let spec = source.parse(dialect).unwrap();
    let cell = |address: &str| &spec.cells[&address.parse().unwrap()];
    assert_eq!(cell("A1"), &SpreadsheetCell::Number(26.85));
    assert_eq!(cell("B1"), &SpreadsheetCell::Number(49.015));
    assert_eq!(
        cell("C1"),
        &SpreadsheetCell::Text("Kühlung, 2 m³; \"Süd\"".into())
    );

    let values = [("A1".to_owned(), Ok(26.85)), ("B1".to_owned(), Ok(49.015))].into();
    let exported = export_spreadsheet_csv_with_dialect(&spec, &values, dialect).unwrap();
    assert_eq!(exported, format!("\u{feff}{input}"));
    std::fs::write(&path, exported).unwrap();
    assert_eq!(
        SpreadsheetCsvSource::read(&path)
            .unwrap()
            .parse(dialect)
            .unwrap(),
        spec
    );
    std::fs::write(&path, "26.85,49.015\r\n").unwrap();
    assert!(
        SpreadsheetCsvSource::read(&path)
            .unwrap()
            .parse(dialect)
            .is_err()
    );
    std::fs::remove_file(path).unwrap();
}

#[test]
fn csv_reports_malformed_encoding_fields_and_grid_limits() {
    for (input, message) in [
        ("1,\"oops", "row 1, column 2: unterminated quoted field"),
        (
            "1,\"a\"x",
            "row 1, column 2: expected a comma or line ending",
        ),
        ("1\na\"b", "row 2, column 1: unexpected quote"),
        ("1\r2", "row 1, column 1: expected a comma or line ending"),
        ("1,1e999", "row 1, column 2: expected a finite number"),
        (",,,,,,,,", "row 1, column 9: outside A1:H16"),
        (
            "\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n1",
            "row 17, column 1: outside A1:H16",
        ),
    ] {
        assert!(
            parse_spreadsheet_csv(input.as_bytes())
                .unwrap_err()
                .contains(message),
            "{input:?}"
        );
    }
    assert!(parse_spreadsheet_csv(&[255]).unwrap_err().contains("UTF-8"));
    assert!(
        parse_spreadsheet_csv(&vec![b'x'; 256 * 1024 + 1])
            .unwrap_err()
            .contains("exceeds")
    );
}

fn add_follower(project: &mut Project) -> (UnitId, StreamId, SetTarget) {
    let fs = &mut project.flowsheet;
    let feed = fs.add_unit(UnitKind::Feed);
    fs.set_spec(feed, feed_spec(300.0, None));
    project.feeds.insert(feed, vec![1.0]);
    let product = fs.add_unit(UnitKind::Product);
    let outlet = fs
        .connect(PortRef::new(feed, 0), PortRef::new(product, 0))
        .unwrap();
    (
        feed,
        outlet,
        SetTarget {
            unit: feed,
            field: SetTargetField::MolarFlow,
        },
    )
}

fn feed_spec(temperature: f64, flow: Option<f64>) -> UnitSpec {
    UnitSpec::Feed {
        temperature_k: Some(temperature),
        pressure_pa: Some(2e6),
        molar_flow_mol_s: flow,
    }
}

fn writer(
    project: &mut Project,
    sheet: UnitId,
    address: &str,
    quantity: SetQuantity,
    target: SetTarget,
) -> UnitId {
    let id = project.flowsheet.add_unit(UnitKind::Set);
    project.flowsheet.set_spec(
        id,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::Set(SetSpec {
            source: Some(SetSource::SpreadsheetCell {
                sheet,
                cell: address.parse().unwrap(),
                quantity: Some(quantity),
            }),
            target: Some(target),
        })),
    );
    id
}

#[test]
fn spreadsheet_export_owns_one_unset_field_and_tracks_only_its_dependencies() {
    let mut project = project();
    let (feed, outlet, target) = add_follower(&mut project);
    let sheet = project.flowsheet.add_unit(UnitKind::Spreadsheet);
    let input = SpreadsheetCell::Specification(Some(SetTarget {
        unit: feed,
        field: SetTargetField::Temperature,
    }));
    let observation = material(outlet, MaterialCellProperty::MolarFlow);
    let assign = |project: &mut Project, source: SpreadsheetCell, unused: &str| {
        set_cells(
            project,
            sheet,
            &[
                ("A1", SpreadsheetCell::Number(0.01)),
                ("A2", source),
                ("B1", formula("=A1 * A2")),
                ("B2", observation.clone()),
                ("C1", formula(unused)),
            ],
        )
    };
    assign(&mut project, input.clone(), "0");
    let set = writer(&mut project, sheet, "B1", SetQuantity::MolarFlow, target);

    let mut project = Project::from_json(&project.to_json().unwrap()).unwrap();
    let results = solve(&project);
    assert_eq!(results.streams[&outlet].molar_flow_mol_s, 3.0);
    let values = results.units[&sheet].spreadsheet.as_ref().unwrap();
    assert_eq!(
        (values["A2"].clone(), values["B2"].clone()),
        (Ok(300.0), Ok(3.0))
    );
    assert_eq!(
        target
            .field
            .input(&project.flowsheet.unit(feed).unwrap().spec),
        Some(None)
    );
    assert!(
        project
            .flowsheet
            .calculation_order()
            .unwrap()
            .iter()
            .position(|&id| id == set)
            < project
                .flowsheet
                .calculation_order()
                .unwrap()
                .iter()
                .position(|&id| id == feed)
    );

    assign(&mut project, input.clone(), "42");
    assert_eq!(
        results.unit_currency(feed, &project.fingerprints()),
        Currency::Current
    );
    project.flowsheet.set_spec(feed, feed_spec(320.0, None));
    assert_eq!(
        results.unit_currency(set, &project.fingerprints()),
        Currency::Stale
    );
    assert_eq!(solve(&project).streams[&outlet].molar_flow_mol_s, 3.2);

    let duplicate = writer(&mut project, sheet, "B1", SetQuantity::MolarFlow, target);
    assert!(
        project
            .flowsheet
            .diagnostics()
            .iter()
            .any(|d| d.kind == DiagnosticKind::InvalidSetLink(duplicate)
                && d.message.contains("already has a Set writer"))
    );
    project.flowsheet.remove_unit(duplicate).unwrap();

    project
        .flowsheet
        .set_spec(feed, feed_spec(320.0, Some(5.0)));
    assert!(
        project
            .flowsheet
            .diagnostics()
            .iter()
            .any(|d| d.kind == DiagnosticKind::InvalidSetLink(set)
                && d.message.contains("clear the fixed molar flow"))
    );
    assert_eq!(
        target
            .field
            .input(&project.flowsheet.unit(feed).unwrap().spec),
        Some(Some(5.0))
    );
    project.flowsheet.set_spec(feed, feed_spec(320.0, None));

    let wrong_units = writer(&mut project, sheet, "A2", SetQuantity::MolarFlow, target);
    assert!(
        project
            .flowsheet
            .diagnostics()
            .iter()
            .any(|d| d.kind == DiagnosticKind::InvalidSetLink(wrong_units)
                && d.message.contains("uses Temperature (K)"))
    );
    project.flowsheet.remove_unit(wrong_units).unwrap();

    set_cells(&mut project, sheet, &[("B1", formula("=1 / 0"))]);
    let failure = solve_project(
        &project,
        &project.package.prepare().unwrap(),
        |_| ControlFlow::Continue(()),
        0,
    )
    .unwrap_err();
    assert_eq!(failure.unit, Some(set));
    assert!(failure.message.contains("B1: Division by zero"));
    assert_eq!(
        target
            .field
            .input(&project.flowsheet.unit(feed).unwrap().spec),
        Some(None)
    );

    assign(&mut project, observation.clone(), "42");
    assert!(project.flowsheet.diagnostics().iter().any(|d| matches!(&d.kind, DiagnosticKind::SetCycle(cycle) if cycle.contains(&feed) && cycle.contains(&set))));
}

#[test]
fn saved_spreadsheet_input_stays_unset_during_adjust_and_balance_trials() {
    let mut project = project();
    let (source, source_out, source_input) = add_follower(&mut project);
    let (follower, follower_out, follower_input) = add_follower(&mut project);
    let (reference, reference_out, _) = add_follower(&mut project);
    project
        .flowsheet
        .set_spec(source, feed_spec(300.0, Some(6.0)));
    project
        .flowsheet
        .set_spec(reference, feed_spec(300.0, Some(7.0)));
    let sheet = project.flowsheet.add_unit(UnitKind::Spreadsheet);
    set_cells(
        &mut project,
        sheet,
        &[
            ("A1", SpreadsheetCell::Specification(Some(source_input))),
            ("A2", material(source_out, MaterialCellProperty::MolarFlow)),
        ],
    );
    let set = writer(
        &mut project,
        sheet,
        "A1",
        SetQuantity::MolarFlow,
        follower_input,
    );
    project.results = Some(solve(&project));
    let saved = project.to_json().unwrap();

    for (kind, spec) in [
        (
            UnitKind::Adjust,
            SimpleLogicalSpec::Adjust(AdjustSpec {
                measurement: Some(SetSource::MaterialStream {
                    stream: source_out,
                    property: SetStreamProperty::MolarFlow,
                }),
                adjustable: Some(source_input),
                lower_bound: Some(1.0),
                upper_bound: Some(9.0),
                setpoint: Some(7.0),
                tolerance: Some(1e-9),
            }),
        ),
        (
            UnitKind::Balance,
            SimpleLogicalSpec::Balance(BalanceSpec::SolveTotalMolarFlow(BalanceSolveSpec {
                adjustable: Some(source_input),
                references: vec![
                    AuditReference {
                        source: AuditSource::Material(reference_out),
                        direction: AuditDirection::In,
                    },
                    AuditReference {
                        source: AuditSource::Material(source_out),
                        direction: AuditDirection::Out,
                    },
                ],
                lower_bound_mol_s: Some(1.0),
                upper_bound_mol_s: Some(9.0),
                tolerance_mol_s: Some(1e-9),
            })),
        ),
    ] {
        let mut loaded = Project::from_json(&saved).unwrap();
        let old = loaded.results.as_ref().unwrap();
        assert_eq!(old.streams[&follower_out].molar_flow_mol_s, 6.0);
        assert_eq!(
            old.stream_currency(&loaded.flowsheet, follower_out, &loaded.fingerprints()),
            Currency::Current
        );

        loaded.flowsheet.set_spec(source, feed_spec(300.0, None));
        let outer = loaded.flowsheet.add_unit(kind);
        assert!(
            loaded
                .flowsheet
                .set_spec(outer, UnitSpec::SimpleLogical(spec))
        );
        let mut loaded = Project::from_json(&loaded.to_json().unwrap()).unwrap();
        let old = loaded.results.as_ref().unwrap();
        let fingerprints = loaded.fingerprints();
        for id in [sheet, set, follower] {
            assert_eq!(old.unit_currency(id, &fingerprints), Currency::Stale);
        }
        assert_eq!(
            old.stream_currency(&loaded.flowsheet, follower_out, &fingerprints),
            Currency::Stale
        );
        assert_eq!(
            old.stream_currency(&loaded.flowsheet, reference_out, &fingerprints),
            Currency::Current
        );

        let package = loaded.package.prepare().unwrap();
        let failure =
            solve_project(&loaded, &package, |_| ControlFlow::Continue(()), 0).unwrap_err();
        let message = format!("molar flow on {source} has no fixed input value");
        assert_eq!(failure.unit, Some(outer));
        assert!(
            failure.message.contains("A1") && failure.message.contains(&message),
            "{}",
            failure.message
        );

        // Export the solved stream instead. The outer solve can now feed B,
        // and the report-only Process input cell still shows an unset value.
        loaded.flowsheet.remove_unit(set).unwrap();
        writer(
            &mut loaded,
            sheet,
            "A2",
            SetQuantity::MolarFlow,
            follower_input,
        );
        let report = solve(&loaded);
        let source_flow = report.streams[&source_out].molar_flow_mol_s;
        assert!((source_flow - 7.0).abs() <= 1e-9);
        assert_eq!(report.streams[&follower_out].molar_flow_mol_s, source_flow);
        assert_eq!(
            report.units[&sheet].spreadsheet.as_ref().unwrap()["A1"],
            Err(message)
        );
    }
}

#[test]
fn spreadsheet_write_consumes_the_final_pass_value_when_a_recycle_converges() {
    let mut project = recycle_demonstration(CubicVariantChoice::PengRobinson);
    let recycle = project
        .flowsheet
        .streams()
        .find(|s| s.name == "recycle")
        .unwrap()
        .id;
    let (feed, outlet, target) = add_follower(&mut project);
    let fractions = project
        .feeds
        .iter()
        .find(|(id, _)| **id != feed)
        .unwrap()
        .1
        .clone();
    project.feeds.insert(feed, fractions);
    let sheet = project.flowsheet.add_unit(UnitKind::Spreadsheet);
    set_cells(
        &mut project,
        sheet,
        &[
            ("A1", material(recycle, MaterialCellProperty::MolarFlow)),
            ("B1", formula("=A1 + 2")),
        ],
    );
    writer(&mut project, sheet, "B1", SetQuantity::MolarFlow, target);
    let results = solve(&project);
    assert!(results.recycle.is_some());
    let final_flow = results.streams[&recycle].molar_flow_mol_s + 2.0;
    assert_eq!(
        results.units[&sheet].spreadsheet.as_ref().unwrap()["B1"],
        Ok(final_flow)
    );
    assert_eq!(results.streams[&outlet].molar_flow_mol_s, final_flow);
    assert_eq!(
        target
            .field
            .input(&project.flowsheet.unit(feed).unwrap().spec),
        Some(None)
    );
}
