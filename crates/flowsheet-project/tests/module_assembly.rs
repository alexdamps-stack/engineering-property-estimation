//! Composed units through project Solve, persistence and result invalidation.

use std::ops::ControlFlow;

use flowsheet_core::units::SimpleLogicalSpec;
use flowsheet_core::units::simple_logical::UserUnitSpec;
use flowsheet_core::units::simple_logical::module_assembly::{
    ModuleAssemblySpec, ModuleDefinition, ModuleImplementation, ModuleKind,
};
use flowsheet_core::{PortRef, StreamId, UnitId, UnitKind, UnitSpec};
use flowsheet_project::{
    CubicVariantChoice, Currency, EditInputs, PackageSelection, Project, ResultSet, UtilityCatalog,
    solve_project,
};

struct ConnectedHeater {
    unit: UnitId,
    inlet: StreamId,
    outlet: StreamId,
    energy: StreamId,
}

fn project() -> Project {
    Project::new(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["methane".into(), "ethane".into()],
        "explicit zero interactions for module assembly regression checks",
    ))
}

fn add_heater(project: &mut Project, model: ModuleAssemblySpec) -> ConnectedHeater {
    let fs = &mut project.flowsheet;
    let feed = fs.add_unit(UnitKind::Feed);
    let unit = fs.add_unit(UnitKind::UserUnit);
    let product = fs.add_unit(UnitKind::Product);
    let source = fs.add_unit(UnitKind::EnergySource);
    fs.try_set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(300.0),
            pressure_pa: Some(500_000.0),
            molar_flow_mol_s: Some(2.0),
        },
    )
    .unwrap();
    fs.try_set_spec(
        unit,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::UserUnit(UserUnitSpec::ModuleAssembly(
            model,
        ))),
    )
    .unwrap();
    project.feeds.insert(feed, vec![0.6, 0.4]);
    ConnectedHeater {
        unit,
        inlet: fs
            .connect(PortRef::new(feed, 0), PortRef::new(unit, 0))
            .unwrap(),
        outlet: fs
            .connect(PortRef::new(unit, 1), PortRef::new(product, 0))
            .unwrap(),
        energy: fs
            .connect(PortRef::new(source, 0), PortRef::new(unit, 2))
            .unwrap(),
    }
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

fn check_heater(solved: &ResultSet, heater: &ConnectedHeater, conductance: f64) {
    let inlet = solved.streams[&heater.inlet].state.as_ref().unwrap();
    let outlet = &solved.streams[&heater.outlet];
    let state = outlet.state.as_ref().unwrap();
    let result = &solved.units[&heater.unit];
    let expected_duty = conductance * (450.0 - (inlet.temperature_k + state.temperature_k) / 2.0);
    assert!((300.0..450.0).contains(&state.temperature_k));
    assert_eq!(outlet.molar_flow_mol_s, 2.0);
    assert_eq!(state.mole_fractions, inlet.mole_fractions);
    assert_eq!(result.max_scaled_component_residual, Some(0.0));
    assert_eq!(solved.energy_streams[&heater.energy].duty_w, result.duty_w);
    assert!((expected_duty - result.duty_w).abs() < 1e-4);
    assert!((2.0 * (state.enthalpy_j_mol - inlet.enthalpy_j_mol) - result.duty_w).abs() < 1e-4);
    assert!((result.equation_values.as_ref().unwrap()["T_out"] - state.temperature_k).abs() < 1e-7);
}

fn authored_heater(conductance: f64) -> ModuleAssemblySpec {
    let mut model = ModuleAssemblySpec::heater_starter();
    model.definitions.push(ModuleDefinition {
        id: 1,
        interface_version: 1,
        name: "Film correlation".into(),
        implementation: ModuleImplementation::Equation {
            source: "Q = UA * (T_utility - (T_in + T_out) / 2)".into(),
        },
    });
    let law = model
        .modules
        .iter_mut()
        .find(|module| module.id == 2)
        .unwrap();
    law.kind = ModuleKind::Authored { definition: 1 };
    law.parameter_overrides.insert("UA".into(), conductance);
    model
}

#[test]
fn composed_heaters_reuse_an_authored_relation_and_retain_balances_on_reload() {
    let mut project = project();
    let builtin = add_heater(&mut project, ModuleAssemblySpec::heater_starter());
    let authored = add_heater(&mut project, authored_heater(100.0));
    let other_instance = add_heater(&mut project, authored_heater(60.0));
    let solved = solve(&project);
    check_heater(&solved, &builtin, 100.0);
    check_heater(&solved, &authored, 100.0);
    check_heater(&solved, &other_instance, 60.0);
    assert!(
        (solved.units[&builtin.unit].duty_w - solved.units[&authored.unit].duty_w).abs() < 1e-7
    );
    assert!(solved.units[&other_instance.unit].duty_w < solved.units[&authored.unit].duty_w);

    project
        .module_layout
        .entry(authored.unit)
        .or_default()
        .insert(2, [80.0, 120.0]);
    project.results = Some(solved.clone());
    let mut loaded = Project::from_json(&project.to_json().unwrap()).unwrap();
    assert_eq!(loaded.module_layout, project.module_layout);
    assert_eq!(loaded.results.as_ref(), Some(&solved));
    assert!(loaded.flowsheet.same_calculation_inputs(&project.flowsheet));
    loaded
        .module_layout
        .get_mut(&authored.unit)
        .unwrap()
        .insert(2, [100.0, 120.0]);
    assert_eq!(
        solved.unit_currency(authored.unit, &loaded.fingerprints()),
        Currency::Current
    );
    loaded
        .flowsheet
        .try_set_spec(
            authored.unit,
            UnitSpec::SimpleLogical(SimpleLogicalSpec::UserUnit(UserUnitSpec::ModuleAssembly(
                authored_heater(80.0),
            ))),
        )
        .unwrap();
    let fingerprints = loaded.fingerprints();
    assert_eq!(
        solved.unit_currency(authored.unit, &fingerprints),
        Currency::Stale
    );
    assert_eq!(
        solved.unit_currency(other_instance.unit, &fingerprints),
        Currency::Current
    );
}

#[test]
fn native_routine_uses_the_same_graph_and_property_package() {
    let mut project = project();
    let mut model = authored_heater(100.0);
    model.definitions[0].implementation = ModuleImplementation::Routine {
        source: "let base = UA * (T_utility - (T_in + T_out) / 2)\n\
                 if T_in < 350 => base * 0.6\n\
                 else => base"
            .into(),
    };
    let heater = add_heater(&mut project, model);
    let loaded = Project::from_json(&project.to_json().unwrap()).unwrap();
    check_heater(&solve(&loaded), &heater, 60.0);
}

#[test]
fn project_rejects_bad_module_layout_but_can_save_editable_drafts() {
    let mut project = project();
    let heater = add_heater(&mut project, ModuleAssemblySpec::heater_starter());
    let placements = project.module_layout.entry(heater.unit).or_default();
    placements.insert(2, [25.0, 20.0]);
    placements.insert(u32::MAX, [100.0, 100.0]);
    let mut document: serde_json::Value =
        serde_json::from_str(&project.to_json().unwrap()).unwrap();
    let layout = document["module_layout"].as_array_mut().unwrap();
    assert_eq!(layout.len(), 1);
    layout.push(layout[0].clone());
    let err = Project::from_json(&document.to_string()).unwrap_err();
    assert!(err.to_string().contains("appears twice"), "{err:?}");

    let mut draft = ModuleAssemblySpec::heater_starter();
    draft.links.clear();
    project
        .flowsheet
        .try_set_spec(
            heater.unit,
            UnitSpec::SimpleLogical(SimpleLogicalSpec::UserUnit(UserUnitSpec::ModuleAssembly(
                draft,
            ))),
        )
        .unwrap();
    let rebuilt = Project::from_json(&project.to_json().unwrap()).unwrap();
    assert!(
        rebuilt
            .flowsheet
            .same_calculation_inputs(&project.flowsheet)
    );
}

#[test]
fn copying_an_assembled_unit_copies_its_internal_positions() {
    let mut project = project();
    let heater = add_heater(&mut project, ModuleAssemblySpec::heater_starter());
    let mut inputs = EditInputs {
        flowsheet: project.flowsheet,
        package: Some(project.package),
        package_library: Default::default(),
        recycle_solver: project.recycle_solver,
        feeds: project.feeds,
        layout: [(heater.unit, [10.0, 20.0])].into(),
        subflowsheets: Vec::new(),
        control_valve_sizing: Default::default(),
        module_layout: [(heater.unit, [(2, [80.0, 100.0])].into())].into(),
        utilities: UtilityCatalog::default(),
        inventory_control: project.inventory_control,
    };
    let clipboard = inputs.copy(&[heater.unit]).unwrap();
    let copy = inputs.paste(&clipboard, [100.0, 150.0]).unwrap()[&heater.unit];
    assert_eq!(inputs.layout[&copy], [110.0, 170.0]);
    assert_eq!(inputs.module_layout[&copy][&2], [80.0, 100.0]);
    inputs
        .module_layout
        .get_mut(&copy)
        .unwrap()
        .insert(2, [90.0, 100.0]);
    assert_eq!(inputs.module_layout[&heater.unit][&2], [80.0, 100.0]);
}
