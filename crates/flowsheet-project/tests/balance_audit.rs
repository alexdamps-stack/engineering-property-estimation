//! Balance audits through the normal project solve path.
use std::ops::ControlFlow;

use flowsheet_core::units::SimpleLogicalSpec;
use flowsheet_core::units::simple_logical::{
    AuditDirection::{In, Out},
    AuditReference,
    AuditSource::{Energy, Material, UnitTerms},
    BalanceSpec, MultiplierSpec, TankSpec,
};
use flowsheet_core::{
    DiagnosticKind, Flowsheet, PortRef, SeparatorThermal, StreamId, UnitId, UnitKind, UnitSpec,
};
use flowsheet_project::{
    CubicVariantChoice, Currency, PackageSelection, Project, ResultSet, SolveFailure, solve_project,
};

fn connect(fs: &mut Flowsheet, from: UnitId, out: usize, to: UnitId, inlet: usize) -> StreamId {
    fs.connect(PortRef::new(from, out), PortRef::new(to, inlet))
        .unwrap()
}

fn spec(balance: BalanceSpec) -> UnitSpec {
    UnitSpec::SimpleLogical(SimpleLogicalSpec::Balance(balance))
}

fn tank_duty(q: f64) -> UnitSpec {
    UnitSpec::SimpleLogical(SimpleLogicalSpec::Tank(TankSpec {
        thermal: SeparatorThermal::Duty(Some(q)),
        ..Default::default()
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

#[test]
fn signed_envelope_keeps_flow_and_counts_connected_duty_and_exchange_once() {
    let mut project = Project::new(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["methane".into(), "propane".into()],
        "zero interactions for the balance audit test",
    ));
    let fs = &mut project.flowsheet;
    let audit = fs.add_unit(UnitKind::Balance);
    let energy_audit = fs.add_unit(UnitKind::Balance);
    let feed = fs.add_unit(UnitKind::Feed);
    let scale = fs.add_unit(UnitKind::Multiplier);
    let tank = fs.add_unit(UnitKind::Tank);
    let product = fs.add_unit(UnitKind::Product);
    let source = fs.add_unit(UnitKind::EnergySource);
    fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(330.0),
            pressure_pa: Some(2e6),
            molar_flow_mol_s: Some(2.0),
        },
    );
    fs.set_spec(
        scale,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::Multiplier(MultiplierSpec {
            factor: Some(2.0),
        })),
    );
    fs.set_spec(tank, tank_duty(300.0));
    project.feeds.insert(feed, vec![0.75, 0.25]);
    let inlet = connect(fs, feed, 0, scale, 0);
    connect(fs, scale, 1, tank, 0);
    let outlet = connect(fs, tank, 1, product, 0);
    let duty = connect(fs, source, 0, tank, 2);
    let refs = |direction| BalanceSpec::Audit {
        references: vec![
            AuditReference {
                source: Material(inlet),
                direction: In,
            },
            AuditReference {
                source: Material(outlet),
                direction: Out,
            },
            AuditReference {
                source: UnitTerms(tank),
                direction: In,
            },
            AuditReference {
                source: UnitTerms(scale),
                direction,
            },
            AuditReference {
                source: Energy(duty),
                direction: In,
            },
        ],
    };
    assert!(fs.unit(audit).unwrap().ports().is_empty());
    fs.set_spec(audit, spec(refs(In)));
    fs.set_spec(
        energy_audit,
        spec(BalanceSpec::Audit {
            references: vec![AuditReference {
                source: Energy(duty),
                direction: Out,
            }],
        }),
    );
    let results = solve(&project).unwrap();
    assert_eq!(results.streams[&outlet].molar_flow_mol_s, 4.0);
    assert_eq!(results.energy_streams[&duty].duty_w, 300.0);
    let report = &results.units[&audit];
    let residual = report.audit_residuals.as_ref().unwrap();
    assert_eq!(residual.component_flows_mol_s, [0.0, 0.0]);
    assert!(residual.energy_w.abs() < 1e-5, "{residual:?}");
    assert!(report.warnings.is_empty());
    assert_eq!(
        results.units[&energy_audit]
            .audit_residuals
            .as_ref()
            .unwrap()
            .energy_w,
        300.0
    );
    project.results = Some(results);
    let mut loaded = Project::from_json(&project.to_json().unwrap()).unwrap();
    assert_eq!(loaded.results, project.results);
    assert!(loaded.flowsheet.same_calculation_inputs(&project.flowsheet));
    let stored = loaded.results.as_ref().unwrap();
    assert_eq!(
        stored.unit_currency(audit, &loaded.fingerprints()),
        Currency::Current
    );

    // Energy source duty is calculated from the recipient. Its specification
    // must stale a reference to that energy stream even in an energy-only audit.
    loaded.flowsheet.set_spec(tank, tank_duty(350.0));
    assert_eq!(
        stored.unit_currency(energy_audit, &loaded.fingerprints()),
        Currency::Stale
    );
    loaded.flowsheet.set_spec(tank, tank_duty(300.0));
    loaded.flowsheet.set_spec(audit, spec(refs(Out)));
    let results = solve(&loaded).unwrap();
    let report = &results.units[&audit];
    let residual = report.audit_residuals.as_ref().unwrap();
    assert_eq!(residual.component_flows_mol_s, [3.0, 1.0]);
    let doubled_exchange = 2.0
        * results.units[&scale]
            .material_exchange
            .as_ref()
            .unwrap()
            .enthalpy_flow_w;
    assert!((residual.energy_w - doubled_exchange).abs() < 1e-5);
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.contains("failed to close"))
    );
    assert_eq!(results.streams, stored.streams);
    assert_eq!(results.energy_streams, stored.energy_streams);

    loaded.flowsheet.set_spec(
        audit,
        spec(BalanceSpec::Audit {
            references: vec![
                AuditReference {
                    source: Material(inlet),
                    direction: In,
                },
                AuditReference {
                    source: Material(inlet),
                    direction: Out,
                },
            ],
        }),
    );
    assert!(
        solve(&loaded)
            .unwrap_err()
            .message
            .contains("duplicate balance reference")
    );
    loaded.flowsheet.set_spec(audit, spec(refs(In)));

    // A deleted stream reference remains unavailable after saving, even
    // after the user reconnects the same process ports on reload.
    loaded.flowsheet.disconnect(duty).unwrap();
    let mut loaded = Project::from_json(&loaded.to_json().unwrap()).unwrap();
    let replacement = connect(&mut loaded.flowsheet, source, 0, tank, 2);
    assert_ne!(duty, replacement);
    let error = solve(&loaded).unwrap_err();
    assert!(error.message.contains(&format!(
        "unavailable balance reference to energy stream {duty}"
    )));
    assert!(
        loaded
            .flowsheet
            .diagnostics()
            .iter()
            .any(|d| d.kind == DiagnosticKind::InvalidBalanceReference(audit))
    );
}

#[test]
fn recycle_audit_runs_once_after_final_connected_stream_closure() {
    let mut project =
        Project::from_json(include_str!("../../../examples/recycle.flowsheet.json")).unwrap();
    let audit = project.flowsheet.add_unit(UnitKind::Balance);
    let heater = UnitId(3);
    project.flowsheet.set_spec(
        audit,
        spec(BalanceSpec::Audit {
            references: vec![
                AuditReference {
                    source: Material(StreamId(1)),
                    direction: In,
                },
                AuditReference {
                    source: Material(StreamId(4)),
                    direction: Out,
                },
                AuditReference {
                    source: UnitTerms(heater),
                    direction: In,
                },
            ],
        }),
    );
    let mut steps = vec![];
    let results = solve_project(
        &project,
        &project.package.prepare().unwrap(),
        |step| {
            steps.push(step);
            ControlFlow::Continue(())
        },
        0,
    )
    .unwrap();
    let last = steps.last().unwrap();
    assert_eq!(last.unit, audit);
    assert_eq!(last.iteration, results.recycle.as_ref().unwrap().iterations);
    assert_eq!(steps.iter().filter(|step| step.unit == audit).count(), 1);
    let report = &results.units[&audit];
    let residual = report.audit_residuals.as_ref().unwrap();
    assert!(
        residual
            .component_flows_mol_s
            .iter()
            .all(|n| n.abs() < 1e-6),
        "{residual:?}"
    );
    assert!(residual.energy_w.abs() < 1e-2, "{residual:?}");
    assert!(report.warnings.is_empty(), "{report:?}");
}

#[test]
fn legacy_record_retains_connections_until_explicit_conversion() {
    let mut project =
        Project::from_json(include_str!("../../../examples/recycle.flowsheet.json")).unwrap();
    let id = project.flowsheet.add_unit(UnitKind::Balance);
    project.flowsheet.set_spec(id, spec(BalanceSpec::Legacy));
    let product_stream = StreamId(4);
    let original = project.flowsheet.disconnect(product_stream).unwrap();
    let first = connect(
        &mut project.flowsheet,
        original.from.unit,
        original.from.port,
        id,
        0,
    );
    let second = connect(
        &mut project.flowsheet,
        id,
        1,
        original.to.unit,
        original.to.port,
    );
    let text = project.to_json().unwrap();
    assert!(!text.contains("\"mode\""));
    let mut loaded = Project::from_json(&text).unwrap();
    assert_eq!(
        loaded.flowsheet.unit(id).unwrap().spec,
        spec(BalanceSpec::Legacy)
    );
    assert!(loaded.flowsheet.same_calculation_inputs(&project.flowsheet));
    assert!(solve(&loaded).unwrap_err().message.contains("legacy ports"));
    assert!(!loaded.flowsheet.set_spec(id, spec(BalanceSpec::default())));
    loaded.flowsheet.disconnect(first);
    loaded.flowsheet.disconnect(second);
    assert!(loaded.flowsheet.set_spec(id, spec(BalanceSpec::default())));
    assert!(loaded.flowsheet.unit(id).unwrap().ports().is_empty());
}
