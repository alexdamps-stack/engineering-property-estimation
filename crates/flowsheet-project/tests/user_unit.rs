//! Native User unit modes through the normal project solve and format-4 load.

use std::ops::ControlFlow;

use flowsheet_core::units::SimpleLogicalSpec;
use flowsheet_core::units::simple_logical::{
    CalculatorSpec, CustomThermal, CustomUnitSpec, EquationModelSpec, MaterialCellProperty,
    SetQuantity, SetSource, SetSpec, SetStreamProperty, SetTarget, SetTargetField, SpreadsheetCell,
    SpreadsheetSpec, UserUnitSpec,
};
use flowsheet_core::{
    DiagnosticKind, PortRef, SpecChangeError, StreamId, UnitId, UnitKind, UnitSpec,
};
use flowsheet_project::{
    CubicVariantChoice, Currency, PackageSelection, Project, ResultSet, SolveFailure, solve_project,
};

fn project() -> Project {
    Project::new(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["methane".into(), "ethane".into()],
        "explicit zero interactions for custom unit closure",
    ))
}

fn feed(
    project: &mut Project,
    temperature_k: Option<f64>,
    molar_flow_mol_s: Option<f64>,
) -> UnitId {
    let id = project.flowsheet.add_unit(UnitKind::Feed);
    project
        .flowsheet
        .set_spec(id, feed_spec(temperature_k, molar_flow_mol_s));
    project.feeds.insert(id, vec![0.6, 0.4]);
    id
}

fn feed_spec(temperature_k: Option<f64>, molar_flow_mol_s: Option<f64>) -> UnitSpec {
    UnitSpec::Feed {
        temperature_k,
        molar_flow_mol_s,
        pressure_pa: Some(500_000.0),
    }
}

fn connect(
    project: &mut Project,
    from: UnitId,
    outlet: usize,
    to: UnitId,
    inlet: usize,
) -> StreamId {
    project
        .flowsheet
        .connect(PortRef::new(from, outlet), PortRef::new(to, inlet))
        .unwrap()
}

fn to_product(project: &mut Project, from: UnitId, outlet: usize) -> StreamId {
    let product = project.flowsheet.add_unit(UnitKind::Product);
    connect(project, from, outlet, product, 0)
}

fn mode(spec: UserUnitSpec) -> UnitSpec {
    UnitSpec::SimpleLogical(SimpleLogicalSpec::UserUnit(spec))
}

fn sheet(cells: &[(&str, SpreadsheetCell)]) -> SpreadsheetSpec {
    SpreadsheetSpec {
        cells: cells
            .iter()
            .map(|(address, cell)| (address.parse().unwrap(), cell.clone()))
            .collect(),
    }
}

fn formula(text: &str) -> SpreadsheetCell {
    SpreadsheetCell::Formula(text.into())
}

fn material(stream: Option<StreamId>, property: MaterialCellProperty) -> SpreadsheetCell {
    SpreadsheetCell::Material { stream, property }
}

fn solve(project: &Project) -> Result<ResultSet, SolveFailure> {
    solve_project(
        project,
        &project.package.prepare().unwrap(),
        |_| ControlFlow::Continue(()),
        0,
    )
}

#[test]
fn custom_unit_flashes_mapped_states_and_reports_closed_component_and_energy_balances() {
    let mut project = project();
    let source = feed(&mut project, Some(300.0), Some(2.0));
    let unit = project.flowsheet.add_unit(UnitKind::UserUnit);
    let energy = project.flowsheet.add_unit(UnitKind::EnergySource);
    let inlet = connect(&mut project, source, 0, unit, 0);
    let outlet = to_product(&mut project, unit, 1);
    let duty = connect(&mut project, energy, 0, unit, 2);
    let mut spec = CustomUnitSpec {
        sheet: sheet(&[
            ("A1", material(None, MaterialCellProperty::Temperature)),
            ("A2", material(None, MaterialCellProperty::Pressure)),
            ("B1", formula("=A1 + 30")),
            ("B2", formula("=A2 * 0.8")),
            ("B3", SpreadsheetCell::Number(500.0)),
        ]),
        outlet_pressure: Some("B2".parse().unwrap()),
        thermal: CustomThermal::OutletTemperature(Some("B1".parse().unwrap())),
    };
    for thermal in [
        spec.thermal,
        CustomThermal::Duty(Some("B3".parse().unwrap())),
        CustomThermal::Adiabatic,
    ] {
        spec.thermal = thermal;
        assert!(
            project
                .flowsheet
                .set_spec(unit, mode(UserUnitSpec::Custom(spec.clone())))
        );
        let saved = project.to_json().unwrap();
        let loaded = Project::from_json(&saved).unwrap();
        assert!(loaded.flowsheet.same_calculation_inputs(&project.flowsheet));
        let solved = solve(&loaded).unwrap();
        let input = solved.streams[&inlet].state.as_ref().unwrap();
        let result = &solved.streams[&outlet];
        let state = result.state.as_ref().unwrap();
        assert_eq!(state.pressure_pa, 400_000.0);
        assert_eq!(state.mole_fractions, input.mole_fractions);
        assert_eq!(result.molar_flow_mol_s, 2.0);
        assert_eq!(solved.units[&unit].max_scaled_component_residual, Some(0.0));
        let q = solved.units[&unit].duty_w;
        assert_eq!(solved.energy_streams[&duty].duty_w, q);
        assert!((2.0 * (state.enthalpy_j_mol - input.enthalpy_j_mol) - q).abs() < 1e-4);
        match thermal {
            CustomThermal::OutletTemperature(_) => {
                assert_eq!(state.temperature_k, 330.0);
                assert!(q > 0.0);
            }
            CustomThermal::Duty(_) => assert_eq!(q, 500.0),
            CustomThermal::Adiabatic => assert_eq!(q, 0.0),
        }
    }
}

#[test]
fn equation_model_solves_wall_balance_and_persists_named_values() {
    let mut project = project();
    let source = feed(&mut project, Some(300.0), Some(2.0));
    let unit = project.flowsheet.add_unit(UnitKind::UserUnit);
    let energy = project.flowsheet.add_unit(UnitKind::EnergySource);
    let inlet = connect(&mut project, source, 0, unit, 0);
    let outlet = to_product(&mut project, unit, 1);
    let duty = connect(&mut project, energy, 0, unit, 2);
    let spec = EquationModelSpec {
        source: "
            param T_source = 650  # K
            param rad = 3e-8
            param UA = 120
            unknown T_wall = 350
            unknown Q = 5000
            let Q_film = UA * (T_wall - T_in)
            eq Q = rad * (T_source^4 - T_wall^4)
            eq Q_film = Q
            let p_out = p_in * 0.8
        "
        .into(),
    };
    project
        .flowsheet
        .try_set_spec(unit, mode(UserUnitSpec::EquationModel(spec)))
        .unwrap();
    let mut project = Project::from_json(&project.to_json().unwrap()).unwrap();
    let solved = solve(&project).unwrap();
    let values = solved.units[&unit].equation_values.as_ref().unwrap();
    let wall = values["T_wall"];
    let q = values["Q"];
    assert!((300.0..650.0).contains(&wall));
    assert!((q - 3e-8 * (650.0_f64.powi(4) - wall.powi(4))).abs() < 1e-5);
    assert!((q - 120.0 * (wall - 300.0)).abs() < 1e-5);
    let input = solved.streams[&inlet].state.as_ref().unwrap();
    let state = solved.streams[&outlet].state.as_ref().unwrap();
    assert_eq!(state.pressure_pa, 400_000.0);
    assert_eq!(state.mole_fractions, input.mole_fractions);
    assert_eq!(solved.streams[&outlet].molar_flow_mol_s, 2.0);
    assert_eq!(solved.units[&unit].max_scaled_component_residual, Some(0.0));
    assert_eq!(solved.energy_streams[&duty].duty_w, q);
    assert!((2.0 * (state.enthalpy_j_mol - input.enthalpy_j_mol) - q).abs() < 1e-4);

    project.results = Some(solved.clone());
    let loaded = Project::from_json(&project.to_json().unwrap()).unwrap();
    assert_eq!(loaded.results.as_ref(), Some(&solved));
    assert_eq!(
        solved.unit_currency(unit, &loaded.fingerprints()),
        Currency::Current
    );
    project
        .flowsheet
        .set_spec(source, feed_spec(Some(310.0), Some(2.0)));
    assert_eq!(
        solved.unit_currency(unit, &project.fingerprints()),
        Currency::Stale
    );
}

#[test]
fn equation_model_reports_invalid_or_indeterminate_models() {
    let mut project = project();
    let source = feed(&mut project, Some(300.0), Some(2.0));
    let unit = project.flowsheet.add_unit(UnitKind::UserUnit);
    connect(&mut project, source, 0, unit, 0);
    let outlet = to_product(&mut project, unit, 1);
    for (model, expected) in [
        ("let T_out = T_in + T_delta", "Line 1: 'T_delta'"),
        ("unknown T_out = 310", "0 equations and 1 unknowns"),
        ("unknown T_out = 310\neq T_in = 300", "independently cover"),
        (
            "unknown T_out = 310\neq T_out = T_out",
            "Singular equation Jacobian",
        ),
        ("let T_out = 310\nlet Q = 50", "either T_out or Q"),
        ("let T_out = sqrt(-1)", "Line 1: Non-finite value"),
        ("let p_out = 0", "outlet pressure must be positive"),
    ] {
        project.flowsheet.set_spec(
            unit,
            mode(UserUnitSpec::EquationModel(EquationModelSpec {
                source: model.into(),
            })),
        );
        let error = solve(&project).unwrap_err();
        assert_eq!(error.unit, Some(unit));
        assert!(error.message.contains(expected), "{error:?}");
    }

    project.flowsheet.set_spec(
        unit,
        mode(UserUnitSpec::EquationModel(EquationModelSpec {
            source: "let T_out = T_in + sqrt(4) + -2^2 + 2^3^2 / 128".into(),
        })),
    );
    let solved = solve(&project).unwrap();
    assert_eq!(
        solved.streams[&outlet]
            .state
            .as_ref()
            .unwrap()
            .temperature_k,
        302.0
    );
}

#[test]
fn legacy_user_unit_preserves_ports_and_zero_flow_cannot_take_duty() {
    let mut project = project();
    let source = feed(&mut project, Some(300.0), Some(0.0));
    let unit = project.flowsheet.add_unit(UnitKind::UserUnit);
    let inlet = connect(&mut project, source, 0, unit, 0);
    let outlet = to_product(&mut project, unit, 1);
    let json = project.to_json().unwrap();
    assert!(json.contains("\"kind\": \"user_unit\""));
    let record: serde_json::Value = serde_json::from_str(&json).unwrap();
    let unit_record = record["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|record| record["id"].as_u64() == Some(unit.0))
        .unwrap();
    assert!(unit_record["spec"]["unit"].get("mode").is_none());
    let mut project = Project::from_json(&json).unwrap();
    assert_eq!(
        project.flowsheet.unit(unit).unwrap().spec,
        mode(UserUnitSpec::Unconfigured)
    );
    assert_eq!(project.to_json().unwrap(), json);
    assert!(
        solve(&project)
            .unwrap_err()
            .message
            .contains("operating mode")
    );
    assert!(matches!(
        project.flowsheet.try_set_spec(
            unit,
            mode(UserUnitSpec::Calculator(CalculatorSpec::default()))
        ),
        Err(SpecChangeError::ConnectedPortRemoved(_))
    ));
    assert!(project.flowsheet.stream(inlet).is_some());
    assert!(project.flowsheet.stream(outlet).is_some());
    for (cell, expected) in [
        (SpreadsheetCell::Number(500.0), "zero-flow inlet"),
        (
            material(None, MaterialCellProperty::Pressure),
            "expected Duty (W)",
        ),
        (formula("=A1 + 1"), "Circular cell reference"),
    ] {
        assert!(project.flowsheet.set_spec(
            unit,
            mode(UserUnitSpec::Custom(CustomUnitSpec {
                sheet: sheet(&[("A1", cell)]),
                thermal: CustomThermal::Duty(Some("A1".parse().unwrap())),
                ..CustomUnitSpec::default()
            }))
        ));
        let error = solve(&project).unwrap_err();
        assert_eq!(error.unit, Some(unit));
        assert!(error.message.contains(expected), "{error:?}");
    }
    project
        .flowsheet
        .set_spec(unit, mode(UserUnitSpec::Custom(CustomUnitSpec::default())));
    let solved = solve(&project).unwrap();
    assert!(solved.streams[&outlet].state.is_none());
    assert_eq!(solved.units[&unit].duty_w, 0.0);
}

fn calculator(
    project: &mut Project,
    id: UnitId,
    cells: SpreadsheetSpec,
    targets: &[(&str, SetTarget)],
) {
    assert!(
        project.flowsheet.set_spec(
            id,
            mode(UserUnitSpec::Calculator(CalculatorSpec {
                sheet: cells,
                outputs: targets
                    .iter()
                    .map(|&(address, target)| (address.parse().unwrap(), target))
                    .collect(),
            }))
        )
    );
}

#[test]
fn calculator_reads_typed_values_and_writes_two_specs_in_dependency_order() {
    let mut project = project();
    let receiver = feed(&mut project, None, None);
    let result = to_product(&mut project, receiver, 0);
    let calc = project.flowsheet.add_unit(UnitKind::UserUnit);
    let source = feed(&mut project, Some(320.0), Some(2.0));
    let source_stream = to_product(&mut project, source, 0);
    let temperature = SetTarget {
        unit: receiver,
        field: SetTargetField::Temperature,
    };
    let flow = SetTarget {
        unit: receiver,
        field: SetTargetField::MolarFlow,
    };
    calculator(
        &mut project,
        calc,
        sheet(&[
            (
                "A1",
                material(Some(source_stream), MaterialCellProperty::Temperature),
            ),
            (
                "A2",
                SpreadsheetCell::Specification(Some(SetTarget {
                    unit: source,
                    ..flow
                })),
            ),
            ("B1", formula("=A1 + 15")),
            ("B2", formula("=A2 * 3")),
        ]),
        &[("B1", temperature), ("B2", flow)],
    );

    let mut project = Project::from_json(&project.to_json().unwrap()).unwrap();
    assert!(project.flowsheet.unit(calc).unwrap().ports().is_empty());
    let order = project.flowsheet.calculation_order().unwrap();
    let index = |id| order.iter().position(|&unit| unit == id).unwrap();
    assert!(index(source) < index(calc) && index(calc) < index(receiver));
    let solved = solve(&project).unwrap();
    assert_eq!(
        solved.streams[&result]
            .state
            .as_ref()
            .unwrap()
            .temperature_k,
        335.0
    );
    assert_eq!(solved.streams[&result].molar_flow_mol_s, 6.0);
    assert_eq!(
        solved.units[&calc].spreadsheet.as_ref().unwrap()["B2"],
        Ok(6.0)
    );
    assert_eq!(
        project.flowsheet.unit(receiver).unwrap().spec,
        feed_spec(None, None)
    );
    let cancelled = solve_project(
        &project,
        &project.package.prepare().unwrap(),
        |progress| {
            if progress.unit == receiver {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        },
        0,
    )
    .unwrap_err();
    assert!(cancelled.cancelled);
    assert_eq!(
        project.flowsheet.unit(receiver).unwrap().spec,
        feed_spec(None, None)
    );
    project.results = Some(solved.clone());
    let saved = Project::from_json(&project.to_json().unwrap()).unwrap();
    assert_eq!(saved.results.as_ref(), Some(&solved));
    project
        .flowsheet
        .set_spec(source, feed_spec(Some(330.0), Some(2.0)));
    assert_eq!(
        solved.unit_currency(receiver, &project.fingerprints()),
        Currency::Stale
    );
}

#[test]
fn calculator_shares_ownership_with_set_and_spreadsheet_exports() {
    let mut project = project();
    let receiver = feed(&mut project, None, Some(2.0));
    to_product(&mut project, receiver, 0);
    let source = feed(&mut project, Some(320.0), Some(1.0));
    let upstream = to_product(&mut project, source, 0);
    let target = SetTarget {
        unit: receiver,
        field: SetTargetField::Temperature,
    };
    let calc = project.flowsheet.add_unit(UnitKind::UserUnit);
    let cells = sheet(&[
        ("A1", SpreadsheetCell::Number(330.0)),
        ("B1", SpreadsheetCell::Number(340.0)),
    ]);
    calculator(
        &mut project,
        calc,
        cells.clone(),
        &[("A1", target), ("B1", target)],
    );
    assert!(project.flowsheet.diagnostics().iter().any(|d| {
        d.kind == DiagnosticKind::InvalidSetLink(calc)
            && d.message.contains("already has a Calculator writer")
    }));
    calculator(&mut project, calc, cells.clone(), &[("A1", target)]);
    let sheet_id = project.flowsheet.add_unit(UnitKind::Spreadsheet);
    project.flowsheet.set_spec(
        sheet_id,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::Spreadsheet(cells)),
    );
    let writer = project.flowsheet.add_unit(UnitKind::Set);
    for input in [
        SetSource::MaterialStream {
            stream: upstream,
            property: SetStreamProperty::Temperature,
        },
        SetSource::SpreadsheetCell {
            sheet: sheet_id,
            cell: "B1".parse().unwrap(),
            quantity: Some(SetQuantity::Temperature),
        },
    ] {
        project.flowsheet.set_spec(
            writer,
            UnitSpec::SimpleLogical(SimpleLogicalSpec::Set(SetSpec {
                source: Some(input),
                target: Some(target),
            })),
        );
        assert!(project.flowsheet.diagnostics().iter().any(|d| {
            d.kind == DiagnosticKind::InvalidSetLink(writer)
                && d.message.contains("already has a Calculator writer")
        }));
        assert!(solve(&project).is_err());
    }
}

#[test]
fn calculator_fails_atomically_on_cell_errors_unit_mismatches_and_process_cycles() {
    let mut project = project();
    let receiver = feed(&mut project, None, Some(2.0));
    let stream = to_product(&mut project, receiver, 0);
    let calc = project.flowsheet.add_unit(UnitKind::UserUnit);
    let target = SetTarget {
        unit: receiver,
        field: SetTargetField::Temperature,
    };
    for (cell, expected) in [
        (formula("=1 / 0"), "A1: Division by zero"),
        (
            material(Some(stream), MaterialCellProperty::MolarFlow),
            "uses Molar flow (mol/s)",
        ),
        (
            material(Some(stream), MaterialCellProperty::Temperature),
            "dependency cycle",
        ),
    ] {
        calculator(
            &mut project,
            calc,
            sheet(&[("A1", cell)]),
            &[("A1", target)],
        );
        let failure = solve(&project).unwrap_err();
        assert!(failure.message.contains(expected), "{failure:?}");
        assert!(project.results.is_none());
        assert_eq!(
            project.flowsheet.unit(receiver).unwrap().spec,
            feed_spec(None, Some(2.0))
        );
    }
}
