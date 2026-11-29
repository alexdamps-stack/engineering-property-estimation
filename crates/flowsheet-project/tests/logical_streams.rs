//! A17 logical boundaries through the normal project solve and save paths.
use std::ops::ControlFlow;

use flowsheet_core::units::SimpleLogicalSpec;
use flowsheet_core::units::simple_logical::{MultiplierSpec, SelectorSpec, VirtualStreamSpec};
use flowsheet_core::{PortRef, SpecChangeError, StreamId, UnitId, UnitKind, UnitSpec};
use flowsheet_project::{
    CubicVariantChoice, Currency, PackageSelection, Project, ResultSet, SolveFailure, StreamResult,
    solve_project,
};

fn project() -> Project {
    Project::new(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["methane".into(), "propane".into()],
        "explicit zero-interaction approximation for logical routing tests",
    ))
}

fn feed(project: &mut Project, n: f64, t: f64, z: [f64; 2]) -> UnitId {
    let id = project.flowsheet.add_unit(UnitKind::Feed);
    project.flowsheet.set_spec(
        id,
        UnitSpec::Feed {
            temperature_k: Some(t),
            pressure_pa: Some(2e6),
            molar_flow_mol_s: Some(n),
        },
    );
    project.feeds.insert(id, z.to_vec());
    id
}

fn connect(project: &mut Project, from: UnitId, out: usize, to: UnitId, inlet: usize) -> StreamId {
    project
        .flowsheet
        .connect(PortRef::new(from, out), PortRef::new(to, inlet))
        .unwrap()
}

fn multiplier(factor: Option<f64>) -> UnitSpec {
    UnitSpec::SimpleLogical(SimpleLogicalSpec::Multiplier(MultiplierSpec { factor }))
}

fn selector(inlets: u16, selected_inlet: Option<u16>) -> UnitSpec {
    UnitSpec::SimpleLogical(SimpleLogicalSpec::Selector(SelectorSpec {
        inlets,
        selected_inlet,
    }))
}

fn virtual_stream(inlets: u16, selected_inlet: Option<u16>, outlet_factors: Vec<f64>) -> UnitSpec {
    UnitSpec::SimpleLogical(SimpleLogicalSpec::VirtualStream(VirtualStreamSpec {
        inlets,
        selected_inlet,
        outlet_factors,
    }))
}

fn solve(project: &Project) -> Result<ResultSet, SolveFailure> {
    solve_project(
        project,
        &project.package.prepare().unwrap(),
        |_| ControlFlow::Continue(()),
        0,
    )
}

struct LogicalLine {
    project: Project,
    multiplier: UnitId,
    selector: UnitId,
    fresh: StreamId,
    comparison: StreamId,
    scaled: StreamId,
    product: StreamId,
}

fn logical_line() -> LogicalLine {
    let mut project = project();
    let first = feed(&mut project, 2.0, 300.0, [0.75, 0.25]);
    let other = feed(&mut project, 3.0, 360.0, [0.0, 1.0]);
    let multiplier = project.flowsheet.add_unit(UnitKind::Multiplier);
    let selector = project.flowsheet.add_unit(UnitKind::Selector);
    let output = project.flowsheet.add_unit(UnitKind::Product);
    let fresh = connect(&mut project, first, 0, multiplier, 0);
    let comparison = connect(&mut project, other, 0, selector, 2);
    let scaled = connect(&mut project, multiplier, 1, selector, 1);
    let product = connect(&mut project, selector, 0, output, 0);
    LogicalLine {
        project,
        multiplier,
        selector,
        fresh,
        comparison,
        scaled,
        product,
    }
}

fn enthalpy_flow(stream: &StreamResult) -> f64 {
    stream
        .state
        .as_ref()
        .map_or(0.0, |s| stream.molar_flow_mol_s * s.enthalpy_j_mol)
}

fn component_flow(stream: &StreamResult, i: usize) -> f64 {
    stream
        .state
        .as_ref()
        .map_or(0.0, |s| stream.molar_flow_mol_s * s.mole_fractions[i])
}

fn close(actual: f64, expected: f64, tol: f64) {
    assert!((actual - expected).abs() <= tol, "{actual} ≠ {expected}");
}

#[test]
fn scaled_and_unselected_streams_close_the_whole_flowsheet() {
    let mut line = logical_line();
    for (factor, selected) in [(2.0, 1), (0.5, 1), (1.0, 2), (2.0, 2), (0.0, 1)] {
        let fs = &mut line.project.flowsheet;
        fs.set_spec(line.multiplier, multiplier(Some(factor)));
        fs.set_spec(line.selector, selector(2, Some(selected)));
        line.project.results = Some(solve(&line.project).unwrap());
        let loaded = Project::from_json(&line.project.to_json().unwrap()).unwrap();
        assert!(
            loaded
                .flowsheet
                .same_calculation_inputs(&line.project.flowsheet)
        );
        assert_eq!(loaded.results, line.project.results);
        let fingerprints = loaded.fingerprints();
        let result = loaded.results.unwrap();
        let fresh = &result.streams[&line.fresh];
        let other = &result.streams[&line.comparison];
        let scaled = &result.streams[&line.scaled];
        let product = &result.streams[&line.product];
        let (chosen, rejected) = if selected == 1 {
            (scaled, other)
        } else {
            (other, scaled)
        };
        close(scaled.molar_flow_mol_s, factor * 2.0, 1e-12);
        if factor == 0.0 {
            assert!(scaled.state.is_none());
        } else {
            assert_eq!(scaled.state, fresh.state);
        }
        assert_eq!(product.molar_flow_mol_s, chosen.molar_flow_mol_s);
        assert_eq!(product.state, chosen.state);

        let added = result.units[&line.multiplier]
            .material_exchange
            .as_ref()
            .unwrap();
        let removed = result.units[&line.selector]
            .material_exchange
            .as_ref()
            .unwrap();
        close(added.molar_flow_mol_s, 2.0 * (factor - 1.0), 1e-12);
        close(removed.molar_flow_mol_s, -rejected.molar_flow_mol_s, 1e-12);
        close(
            added.enthalpy_flow_w,
            (factor - 1.0) * enthalpy_flow(fresh),
            1e-9,
        );
        close(removed.enthalpy_flow_w, -enthalpy_flow(rejected), 1e-9);
        for (i, inlet_component) in [1.5, 0.5].into_iter().enumerate() {
            close(
                added.component_flows_mol_s[i],
                (factor - 1.0) * inlet_component,
                1e-12,
            );
            close(
                removed.component_flows_mol_s[i],
                -component_flow(rejected, i),
                1e-12,
            );
            close(
                component_flow(product, i),
                inlet_component
                    + component_flow(other, i)
                    + added.component_flows_mol_s[i]
                    + removed.component_flows_mol_s[i],
                1e-12,
            );
        }
        close(
            enthalpy_flow(product),
            enthalpy_flow(fresh)
                + enthalpy_flow(other)
                + added.enthalpy_flow_w
                + removed.enthalpy_flow_w,
            1e-9,
        );
        for id in [line.multiplier, line.selector] {
            let u = &result.units[&id];
            assert_eq!(result.unit_currency(id, &fingerprints), Currency::Current);
            assert_eq!(u.duty_w, 0.0);
            assert!(u.max_scaled_component_residual.unwrap() < 1e-12);
            assert!(u.scaled_energy_residual.unwrap().abs() < 1e-12);
        }
    }
}

#[test]
fn selector_accounts_for_multiple_unselected_inlets_at_their_own_states() {
    let mut line = logical_line();
    line.project
        .flowsheet
        .set_spec(line.multiplier, multiplier(Some(1.0)));
    line.project
        .flowsheet
        .try_set_spec(line.selector, selector(3, Some(2)))
        .unwrap();
    let third = feed(&mut line.project, 4.0, 270.0, [0.25, 0.75]);
    let third = connect(&mut line.project, third, 0, line.selector, 3);

    let result = solve(&line.project).unwrap();
    let rejected = [&result.streams[&line.scaled], &result.streams[&third]];
    let exchange = result.units[&line.selector]
        .material_exchange
        .as_ref()
        .unwrap();
    assert_eq!(exchange.molar_flow_mol_s, -6.0);
    assert_eq!(exchange.component_flows_mol_s, [-2.5, -3.5]);
    close(
        exchange.enthalpy_flow_w,
        -rejected.into_iter().map(enthalpy_flow).sum::<f64>(),
        1e-9,
    );
    assert_eq!(
        result.streams[&line.product].state,
        result.streams[&line.comparison].state
    );
}

#[test]
fn original_v4_specs_and_invalid_logical_values_have_explicit_diagnostics() {
    let mut line = logical_line();
    let json = line.project.to_json().unwrap();
    assert!(!json.contains("\"factor\""));
    assert!(!json.contains("\"selected_inlet\""));
    line.project = Project::from_json(&json).unwrap();
    let error = solve(&line.project).unwrap_err().message;
    assert!(
        error.contains("flow factor") && error.contains("selected inlet"),
        "{error}"
    );

    line.project
        .flowsheet
        .set_spec(line.selector, selector(2, Some(2)));
    for factor in [f64::NAN, -1.0, f64::MAX] {
        line.project
            .flowsheet
            .set_spec(line.multiplier, multiplier(Some(factor)));
        let error = solve(&line.project).unwrap_err().message;
        let expected = if factor == f64::MAX {
            "nonfinite extensive"
        } else {
            "flow factor"
        };
        assert!(error.contains(expected), "{error}");
    }
    line.project
        .flowsheet
        .set_spec(line.multiplier, multiplier(Some(1.0)));
    line.project
        .flowsheet
        .set_spec(line.selector, selector(2, Some(3)));
    assert!(
        solve(&line.project)
            .unwrap_err()
            .message
            .contains("selected inlet")
    );
}

#[test]
fn final_recycle_closure_retains_the_multiplier_exchange() {
    check_logical_recycle(UnitKind::Multiplier, multiplier(Some(2.0)));
}

#[test]
fn final_recycle_closure_retains_the_virtual_stream_exchange() {
    check_logical_recycle(
        UnitKind::VirtualStream,
        virtual_stream(1, Some(1), vec![2.0]),
    );
}

fn check_logical_recycle(kind: UnitKind, spec: UnitSpec) {
    let mut project = project();
    let feed = feed(&mut project, 2.0, 330.0, [1.0, 0.0]);
    let mix = project.flowsheet.add_unit(UnitKind::Mixer);
    let scale = project.flowsheet.add_unit(kind);
    let split = project.flowsheet.add_unit(UnitKind::Splitter);
    let product = project.flowsheet.add_unit(UnitKind::Product);
    assert!(project.flowsheet.set_spec(scale, spec));
    project.flowsheet.set_spec(
        split,
        UnitSpec::Splitter {
            fraction_to_first: Some(0.25),
        },
    );
    let fresh = connect(&mut project, feed, 0, mix, 0);
    connect(&mut project, mix, 2, scale, 0);
    connect(&mut project, scale, 1, split, 0);
    connect(&mut project, split, 1, mix, 1);
    let product = connect(&mut project, split, 2, product, 0);

    let r = solve(&project).unwrap();
    assert!(r.recycle.as_ref().unwrap().max_scaled_residual <= 1e-10);
    let unit = &r.units[&scale];
    let exchange = unit.material_exchange.as_ref().unwrap();
    close(exchange.molar_flow_mol_s, 4.0, 1e-8);
    close(r.streams[&product].molar_flow_mol_s, 6.0, 1e-8);
    close(
        enthalpy_flow(&r.streams[&product]),
        enthalpy_flow(&r.streams[&fresh]) + exchange.enthalpy_flow_w,
        1e-5,
    );
    assert!(unit.max_scaled_component_residual.unwrap() <= 1e-8);
    assert!(unit.scaled_energy_residual.unwrap().abs() <= 2e-9);
}

#[test]
fn virtual_stream_copies_source_state_and_accounts_for_all_boundaries() {
    let mut project = project();
    let other = feed(&mut project, 3.0, 360.0, [0.0, 1.0]);
    let source = feed(&mut project, 2.0, 250.0, [0.75, 0.25]);
    let block = project.flowsheet.add_unit(UnitKind::VirtualStream);
    assert_eq!(
        project.flowsheet.unit(block).unwrap().spec,
        virtual_stream(1, Some(1), vec![1.0])
    );
    project
        .flowsheet
        .try_set_spec(block, virtual_stream(2, Some(2), vec![0.5, 2.5, 0.0]))
        .unwrap();
    let other = connect(&mut project, other, 0, block, 0);
    let source = connect(&mut project, source, 0, block, 1);
    let outlets = [2, 3, 4].map(|port| {
        let product = project.flowsheet.add_unit(UnitKind::Product);
        connect(&mut project, block, port, product, 0)
    });

    let result = solve(&project).unwrap();
    let selected = &result.streams[&source];
    assert_eq!(selected.state.as_ref().unwrap().phases.len(), 2);
    let discarded = &result.streams[&other];
    for (i, expected) in [1.0, 5.0, 0.0].into_iter().enumerate() {
        let stream = &result.streams[&outlets[i]];
        assert_eq!(stream.molar_flow_mol_s, expected);
        if expected > 0.0 {
            assert_eq!(stream.state, selected.state);
        } else {
            assert!(stream.state.is_none());
        }
    }
    let unit = &result.units[&block];
    let exchange = unit.material_exchange.as_ref().unwrap();
    assert_eq!(unit.duty_w, 0.0);
    assert_eq!(exchange.molar_flow_mol_s, 1.0);
    assert_eq!(exchange.component_flows_mol_s, [3.0, -2.0]);
    close(
        exchange.enthalpy_flow_w,
        2.0 * enthalpy_flow(selected) - enthalpy_flow(discarded),
        1e-9,
    );
    assert!(unit.max_scaled_component_residual.unwrap() <= 1e-8);
    assert!(unit.scaled_energy_residual.unwrap().abs() <= 2e-9);

    project.results = Some(result);
    let loaded = Project::from_json(&project.to_json().unwrap()).unwrap();
    assert!(loaded.flowsheet.same_calculation_inputs(&project.flowsheet));
    assert_eq!(loaded.results, project.results);
    let result = solve(&loaded).unwrap();
    assert_eq!(result.units[&block], loaded.results.unwrap().units[&block]);
}

#[test]
fn virtual_stream_keeps_an_empty_selected_inlet_and_reports_discarded_flow() {
    let mut project = project();
    let other = feed(&mut project, 3.0, 360.0, [0.0, 1.0]);
    let empty = feed(&mut project, 0.0, 270.0, [0.75, 0.25]);
    let block = project.flowsheet.add_unit(UnitKind::VirtualStream);
    assert!(project.flowsheet.set_spec(
        block,
        virtual_stream(2, Some(2), vec![f64::MAX, f64::MAX, 0.0]),
    ));
    let other = connect(&mut project, other, 0, block, 0);
    let empty = connect(&mut project, empty, 0, block, 1);
    let outlets = [2, 3, 4].map(|port| {
        let product = project.flowsheet.add_unit(UnitKind::Product);
        connect(&mut project, block, port, product, 0)
    });
    let result = solve(&project).unwrap();
    for outlet in &outlets[..2] {
        assert_eq!(result.streams[outlet].molar_flow_mol_s, 0.0);
        assert_eq!(result.streams[outlet].state, result.streams[&empty].state);
    }
    assert_eq!(result.streams[&outlets[2]].molar_flow_mol_s, 0.0);
    assert!(result.streams[&outlets[2]].state.is_none());
    let exchange = result.units[&block].material_exchange.as_ref().unwrap();
    assert_eq!(exchange.molar_flow_mol_s, -3.0);
    assert_eq!(exchange.component_flows_mol_s, [0.0, -3.0]);
    assert_eq!(
        exchange.enthalpy_flow_w,
        -enthalpy_flow(&result.streams[&other])
    );
}

#[test]
fn virtual_stream_resizes_by_port_identity_and_rejects_connected_port_removal() {
    let mut project = project();
    let source = feed(&mut project, 2.0, 330.0, [1.0, 0.0]);
    let block = project.flowsheet.add_unit(UnitKind::VirtualStream);
    let product = project.flowsheet.add_unit(UnitKind::Product);
    let first_in = connect(&mut project, source, 0, block, 0);
    let first_out = connect(&mut project, block, 1, product, 0);
    project
        .flowsheet
        .try_set_spec(block, virtual_stream(12, Some(1), vec![1.0; 12]))
        .unwrap();
    let ports = project.flowsheet.unit(block).unwrap().ports();
    for i in 1..=12 {
        assert_eq!(ports[i - 1].label(), format!("in {i}"));
        assert_eq!(ports[i + 11].label(), format!("out {i}"));
    }
    let last_source = feed(&mut project, 2.0, 330.0, [0.0, 1.0]);
    let last_in = connect(&mut project, last_source, 0, block, 11);
    let last_product = project.flowsheet.add_unit(UnitKind::Product);
    let last_out = connect(&mut project, block, 23, last_product, 0);
    let fs = &mut project.flowsheet;
    assert_eq!(fs.stream(first_in).unwrap().to, PortRef::new(block, 0));
    assert_eq!(fs.stream(first_out).unwrap().from, PortRef::new(block, 12));
    assert!(matches!(
        fs.try_set_spec(block, virtual_stream(11, Some(1), vec![1.0; 12])),
        Err(SpecChangeError::ConnectedPortRemoved(p)) if p == PortRef::new(block, 11)
    ));
    assert!(matches!(
        fs.try_set_spec(block, virtual_stream(12, Some(1), vec![1.0; 11])),
        Err(SpecChangeError::ConnectedPortRemoved(p)) if p == PortRef::new(block, 23)
    ));
    assert_eq!(fs.unit(block).unwrap().ports(), ports);
    assert_eq!(fs.stream(first_out).unwrap().from, PortRef::new(block, 12));
    fs.disconnect(last_in);
    fs.disconnect(last_out);
    fs.try_set_spec(block, virtual_stream(1, Some(1), vec![1.0]))
        .unwrap();
    assert_eq!(fs.stream(first_in).unwrap().to, PortRef::new(block, 0));
    assert_eq!(fs.stream(first_out).unwrap().from, PortRef::new(block, 1));
}

#[test]
fn virtual_stream_validates_source_factors_port_counts_and_connections() {
    let mut project = project();
    let source = feed(&mut project, 2.0, 330.0, [1.0, 0.0]);
    let block = project.flowsheet.add_unit(UnitKind::VirtualStream);
    let product = project.flowsheet.add_unit(UnitKind::Product);
    connect(&mut project, source, 0, block, 0);
    connect(&mut project, block, 1, product, 0);

    for (spec, field) in [
        (virtual_stream(1, None, vec![1.0]), "source inlet"),
        (virtual_stream(1, Some(2), vec![1.0]), "source inlet"),
        (virtual_stream(1, Some(1), vec![-1.0]), "outlet flow factor"),
        (
            virtual_stream(1, Some(1), vec![f64::NAN]),
            "outlet flow factor",
        ),
        (
            virtual_stream(1, Some(1), vec![f64::MAX]),
            "nonfinite extensive",
        ),
        (virtual_stream(13, Some(1), vec![1.0]), "inlets"),
        (virtual_stream(1, Some(1), vec![1.0; 13]), "outlets"),
    ] {
        project.flowsheet.try_set_spec(block, spec).unwrap();
        let error = solve(&project).unwrap_err().message;
        assert!(error.contains(field), "{error}");
    }

    project
        .flowsheet
        .try_set_spec(block, virtual_stream(2, Some(2), vec![1.0, 1.0]))
        .unwrap();
    let error = solve(&project).unwrap_err().message;
    assert!(error.contains("in 2") && error.contains("out 2"), "{error}");
}
