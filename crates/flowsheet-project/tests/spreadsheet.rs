use std::ops::ControlFlow;

use flowsheet_core::units::SimpleLogicalSpec;
use flowsheet_core::units::simple_logical::{
    CellAddress, MaterialCellProperty, MultiplierSpec, SpreadsheetCell, SpreadsheetSpec,
};
use flowsheet_core::{
    EnergySourceDuty, PortRef, StreamId, ThermalSpec, UnitId, UnitKind, UnitSpec,
};
use flowsheet_project::{
    CubicVariantChoice, Currency, PackageSelection, Project, ResultSet, recycle_demonstration,
    solve_project,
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
