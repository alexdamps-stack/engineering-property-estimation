//! Independent total molar-flow closures through the project and engine APIs.

use std::{collections::BTreeMap, ops::ControlFlow};

use flowsheet_core::units::SimpleLogicalSpec;
use flowsheet_core::units::simple_logical::{
    AuditDirection, AuditReference, AuditSource, BalanceSolveSpec, BalanceSpec, SetSource, SetSpec,
    SetStreamProperty, SetTarget, SetTargetField,
};
use flowsheet_core::{
    DiagnosticKind, MaterialStream, PortRef, RecycleOptions, StreamId, UnitId, UnitKind, UnitSpec,
    UnitStatus,
};
use flowsheet_project::{
    CubicVariantChoice, Currency, PackageSelection, Project, ResultSet, SolveFailure,
    recycle_demonstration, solve_project,
};

fn connect(project: &mut Project, from: UnitId, port: usize, to: UnitId) -> StreamId {
    project
        .flowsheet
        .connect(PortRef::new(from, port), PortRef::new(to, 0))
        .unwrap()
}

fn feed_spec(flow: Option<f64>) -> UnitSpec {
    UnitSpec::Feed {
        temperature_k: Some(330.0),
        pressure_pa: Some(5e6),
        molar_flow_mol_s: flow,
    }
}

fn material(stream: StreamId, direction: AuditDirection) -> AuditReference {
    AuditReference {
        source: AuditSource::Material(stream),
        direction,
    }
}

fn install(project: &mut Project, id: UnitId, mode: BalanceSpec) {
    assert!(project.flowsheet.set_spec(
        id,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::Balance(mode))
    ));
}

fn solve(project: &Project) -> Result<ResultSet, SolveFailure> {
    solve_project(
        project,
        &project.package.prepare().unwrap(),
        |_| ControlFlow::Continue(()),
        0,
    )
}

fn design(feed: UnitId, inlet: StreamId, outlet: StreamId, upper: f64) -> BalanceSolveSpec {
    BalanceSolveSpec {
        adjustable: Some(SetTarget {
            unit: feed,
            field: SetTargetField::MolarFlow,
        }),
        references: vec![
            material(inlet, AuditDirection::In),
            material(outlet, AuditDirection::Out),
        ],
        lower_bound_mol_s: Some(1.0),
        upper_bound_mol_s: Some(upper),
        tolerance_mol_s: Some(1e-8),
    }
}

struct Case {
    project: Project,
    block: UnitId,
    feed: UnitId,
    fixed: UnitId,
    splitter: UnitId,
    fresh: StreamId,
    reference: StreamId,
    outlet: StreamId,
    design: BalanceSolveSpec,
}

fn splitter_case() -> Case {
    let mut project = Project::new(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["methane".into()],
        "analytic total molar flow",
    ));
    let fs = &mut project.flowsheet;
    let feed = fs.add_unit(UnitKind::Feed);
    let fixed = fs.add_unit(UnitKind::Feed);
    let splitter = fs.add_unit(UnitKind::Splitter);
    let first = fs.add_unit(UnitKind::Product);
    let second = fs.add_unit(UnitKind::Product);
    let fixed_sink = fs.add_unit(UnitKind::Product);
    let block = fs.add_unit(UnitKind::Balance);
    fs.set_spec(feed, feed_spec(None));
    fs.set_spec(fixed, feed_spec(Some(2.5)));
    fs.set_spec(
        splitter,
        UnitSpec::Splitter {
            fraction_to_first: Some(0.25),
        },
    );
    project.feeds.insert(feed, vec![1.0]);
    project.feeds.insert(fixed, vec![1.0]);
    let fresh = connect(&mut project, feed, 0, splitter);
    let outlet = connect(&mut project, splitter, 1, first);
    connect(&mut project, splitter, 2, second);
    let reference = connect(&mut project, fixed, 0, fixed_sink);
    let design = design(feed, reference, outlet, 19.0);
    install(
        &mut project,
        block,
        BalanceSpec::SolveTotalMolarFlow(design.clone()),
    );
    Case {
        project,
        block,
        feed,
        fixed,
        splitter,
        fresh,
        reference,
        outlet,
        design,
    }
}

#[test]
fn splitter_equation_is_atomic_and_persisted_with_audit() {
    let Case {
        mut project,
        block,
        feed,
        fixed,
        fresh,
        reference,
        outlet,
        mut design,
        ..
    } = splitter_case();
    let audit = project.flowsheet.add_unit(UnitKind::Balance);
    install(
        &mut project,
        audit,
        BalanceSpec::Audit {
            references: vec![
                material(reference, AuditDirection::In),
                material(outlet, AuditDirection::Out),
            ],
        },
    );
    assert_eq!(project.flowsheet.unit_status(feed), Some(UnitStatus::Ready));
    assert!(project.flowsheet.unit(block).unwrap().ports().is_empty());
    let original = project.to_json().unwrap();
    let package = project.package.prepare().unwrap();
    let feeds = project.feed_compositions().unwrap();
    let calc = project.flowsheet.solve(package.package(), &feeds).unwrap();
    assert!(calc.is_current(&project.flowsheet, &feeds, package.package()));
    assert_eq!(calc.order, project.flowsheet.calculation_order().unwrap());
    assert_eq!(calc.order.last(), Some(&block));
    let result = solve(&project).unwrap();
    let solution = result.units[&block].balance_solve.unwrap();
    // With a fixed 2.5 mol/s crossing, closure is 0.25 F - 2.5 = 0.
    assert_eq!(solution.input_mol_s, 10.0);
    assert_eq!(solution.residual_mol_s, 0.0);
    assert_eq!(solution.evaluations, 4);
    assert_eq!(result.streams[&fresh].molar_flow_mol_s, 10.0);
    assert_eq!(
        result.units[&audit]
            .audit_residuals
            .as_ref()
            .unwrap()
            .component_flows_mol_s,
        vec![0.0]
    );
    assert_eq!(project.to_json().unwrap(), original);

    project.results = Some(result);
    let mut loaded = Project::from_json(&project.to_json().unwrap()).unwrap();
    assert!(loaded.flowsheet.same_calculation_inputs(&project.flowsheet));
    assert_eq!(
        loaded.results.as_ref().unwrap().units[&block].balance_solve,
        Some(solution)
    );
    assert_eq!(
        loaded
            .results
            .as_ref()
            .unwrap()
            .unit_currency(block, &loaded.fingerprints()),
        Currency::Current
    );
    loaded.flowsheet.set_spec(fixed, feed_spec(Some(3.0)));
    let old = loaded.results.as_ref().unwrap();
    let fingerprints = loaded.fingerprints();
    assert_eq!(old.unit_currency(block, &fingerprints), Currency::Stale);
    assert_eq!(
        old.stream_currency(&loaded.flowsheet, fresh, &fingerprints),
        Currency::Stale
    );
    assert_eq!(old.unit_currency(audit, &fingerprints), Currency::Stale);

    // The new fixed crossing yields an endpoint solution at 0.25 * 12 = 3.
    design.lower_bound_mol_s = Some(12.0);
    install(&mut loaded, block, BalanceSpec::SolveTotalMolarFlow(design));
    let endpoint = solve(&loaded).unwrap().units[&block].balance_solve.unwrap();
    assert_eq!(endpoint.input_mol_s, 12.0);
    assert_eq!(endpoint.evaluations, 3);
}

#[test]
fn recycle_equation_uses_only_converged_trials() {
    let mut project = recycle_demonstration(CubicVariantChoice::PengRobinson);
    let stream = |name| {
        project
            .flowsheet
            .streams()
            .find(|s| s.name == name)
            .unwrap()
            .id
    };
    let (fresh, recycle, product) = (stream("fresh"), stream("recycle"), stream("product"));
    let adjustable = project.flowsheet.stream(fresh).unwrap().from.unit;
    let splitter = project.flowsheet.stream(recycle).unwrap().from.unit;
    project.flowsheet.set_spec(adjustable, feed_spec(None));
    project.flowsheet.set_spec(
        splitter,
        UnitSpec::Splitter {
            fraction_to_first: Some(0.25),
        },
    );
    let fixed = project.flowsheet.add_unit(UnitKind::Feed);
    let sink = project.flowsheet.add_unit(UnitKind::Product);
    project.flowsheet.set_spec(fixed, feed_spec(Some(25.0)));
    project
        .feeds
        .insert(fixed, project.feeds[&adjustable].clone());
    let reference = connect(&mut project, fixed, 0, sink);
    let block = project.flowsheet.add_unit(UnitKind::Balance);
    let mut spec = design(adjustable, reference, recycle, 110.0);
    spec.lower_bound_mol_s = Some(40.0);
    spec.tolerance_mol_s = Some(1e-6);
    install(&mut project, block, BalanceSpec::SolveTotalMolarFlow(spec));
    let result = solve(&project).unwrap();
    let solution = result.units[&block].balance_solve.unwrap();
    // R = (F + R)/4 and R = 25, hence F = P = 75 mol/s.
    assert!((solution.input_mol_s - 75.0).abs() <= 3e-6);
    assert!(solution.residual_mol_s.abs() <= 1e-6);
    assert!((result.streams[&product].molar_flow_mol_s - 75.0).abs() <= 3e-6);
    assert!(result.recycle.unwrap().max_scaled_residual <= 1e-10);

    let package = project.package.prepare().unwrap();
    let feeds = project.feed_compositions().unwrap();
    let guesses = BTreeMap::from([(
        recycle,
        MaterialStream {
            particles: Vec::new(),
            molar_flow_mol_s: 0.0,
            state: None,
        },
    )]);
    let explicit = project
        .flowsheet
        .solve_recycles(
            package.package(),
            &feeds,
            &guesses,
            RecycleOptions::default(),
            |_| ControlFlow::Continue(()),
        )
        .unwrap();
    assert!((explicit.units[&block].balance_solve.unwrap().input_mol_s - 75.0).abs() <= 3e-6);
    let failed = project
        .flowsheet
        .solve_recycles(
            package.package(),
            &feeds,
            &guesses,
            RecycleOptions {
                maximum_iterations: 1,
                ..Default::default()
            },
            |_| ControlFlow::Continue(()),
        )
        .unwrap_err();
    assert_eq!(failed.unit, Some(block));
    assert!(failed.message.contains("trial 1"));
    assert!(failed.message.contains("Recycle did not converge"));
}

#[test]
fn rank_bracket_and_cancellation_fail_without_changing_previous_results() {
    let Case {
        mut project,
        block,
        fresh,
        splitter,
        mut design,
        ..
    } = splitter_case();
    project.results = Some(solve(&project).unwrap());
    let package = project.package.prepare().unwrap();
    let feeds = project.feed_compositions().unwrap();
    let original = project.to_json().unwrap();
    // Cancel after the two endpoints and accepted midpoint, at the rank probe.
    let mut outer_trials = 0;
    let cancelled = project
        .flowsheet
        .solve_with_progress(package.package(), &feeds, |p| {
            if p.unit == block && p.completed == 0 {
                outer_trials += 1;
            }
            if outer_trials == 4 {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        })
        .unwrap_err();
    assert!(cancelled.cancelled);
    assert_eq!(project.to_json().unwrap(), original);

    design.lower_bound_mol_s = Some(11.0);
    install(
        &mut project,
        block,
        BalanceSpec::SolveTotalMolarFlow(design.clone()),
    );
    let before = project.to_json().unwrap();
    let error = solve(&project).unwrap_err();
    assert_eq!(error.unit, Some(block));
    assert!(error.message.contains("infeasible bracket"));
    assert_eq!(project.to_json().unwrap(), before);

    // Using the full splitter envelope gives zero for every value of F.
    let second = project
        .flowsheet
        .stream_at(PortRef::new(splitter, 2))
        .unwrap()
        .id;
    design.references[0] = material(fresh, AuditDirection::In);
    design
        .references
        .push(material(second, AuditDirection::Out));
    install(
        &mut project,
        block,
        BalanceSpec::SolveTotalMolarFlow(design),
    );
    let error = solve(&project).unwrap_err();
    assert_eq!(error.unit, Some(block));
    assert!(error.message.contains("rank deficient"));
}

#[test]
fn preflight_rejects_unsupported_modes_missing_equation_and_conflicting_authors() {
    let Case {
        mut project,
        block,
        feed,
        splitter,
        reference,
        design,
        ..
    } = splitter_case();
    let mut unsupported = design.clone();
    unsupported.adjustable = Some(SetTarget {
        unit: splitter,
        field: SetTargetField::SplitFraction,
    });
    install(
        &mut project,
        block,
        BalanceSpec::SolveTotalMolarFlow(unsupported),
    );
    assert!(
        solve(&project)
            .unwrap_err()
            .message
            .contains("supports only an unset feed molar-flow input")
    );
    let mut unsupported = design.clone();
    unsupported.references.push(AuditReference {
        source: AuditSource::UnitTerms(splitter),
        direction: AuditDirection::In,
    });
    install(
        &mut project,
        block,
        BalanceSpec::SolveTotalMolarFlow(unsupported),
    );
    assert!(
        solve(&project)
            .unwrap_err()
            .message
            .contains("only material stream references")
    );
    let mut incomplete = design.clone();
    incomplete.references.pop();
    install(
        &mut project,
        block,
        BalanceSpec::SolveTotalMolarFlow(incomplete),
    );
    assert!(
        solve(&project)
            .unwrap_err()
            .message
            .contains("missing outlet material reference")
    );

    install(
        &mut project,
        block,
        BalanceSpec::SolveTotalMolarFlow(design.clone()),
    );
    project.flowsheet.set_spec(feed, feed_spec(Some(10.0)));
    assert!(
        solve(&project)
            .unwrap_err()
            .message
            .contains("clear the fixed molar flow")
    );
    project.flowsheet.set_spec(feed, feed_spec(None));
    let set = project.flowsheet.add_unit(UnitKind::Set);
    project.flowsheet.set_spec(
        set,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::Set(SetSpec {
            source: Some(SetSource::MaterialStream {
                stream: reference,
                property: SetStreamProperty::MolarFlow,
            }),
            target: design.adjustable,
        })),
    );
    assert!(
        solve(&project)
            .unwrap_err()
            .message
            .contains("already has a Set writer")
    );
    project.flowsheet.remove_unit(set);

    let adjust = project.flowsheet.add_unit(UnitKind::Adjust);
    let diagnostics = project.flowsheet.diagnostics();
    assert!(
        diagnostics
            .iter()
            .any(|d| d.kind == DiagnosticKind::InvalidBalanceSolve(block)
                && d.message.contains("only one outer solve"))
    );
    assert!(
        diagnostics
            .iter()
            .any(|d| d.kind == DiagnosticKind::InvalidAdjustLink(adjust))
    );
    project.flowsheet.remove_unit(adjust);
    let second = project.flowsheet.add_unit(UnitKind::Balance);
    install(
        &mut project,
        second,
        BalanceSpec::SolveTotalMolarFlow(design),
    );
    assert!(
        solve(&project)
            .unwrap_err()
            .message
            .contains("only one outer solve")
    );

    let json = project.to_json().unwrap();
    let unsupported = json.replace("solve_total_molar_flow", "solve_energy");
    assert!(
        Project::from_json(&unsupported)
            .unwrap_err()
            .to_string()
            .contains("solve_energy")
    );
}
