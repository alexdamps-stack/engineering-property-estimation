//! Format 5 reactor records and migration of legacy inline chemistry.

use std::ops::ControlFlow;

use flowsheet_core::units::reactors::conversion_sizing::{
    ConversionReactorSizing, VolumeReference,
};
use flowsheet_core::{
    BatchPeakSource, BatchSizingResult, KineticOptions, MAX_IDENTIFIER, NamedReaction, PortRef,
    ReactionDefinition, ReactionExtent, ReactionId, ReactionKind, ReactionLibrary, ReactionSetId,
    SeparatorThermal, UnitKind, UnitSpec,
};
use flowsheet_project::{
    CubicVariantChoice, Currency, EquilibriumReactorSizingError, EquilibriumReactorSizingInputs,
    EquilibriumReactorVolumeBasis, PackageSelection, Project, ProjectError, ResultSet,
    size_equilibrium_reactor, solve_project,
};
use serde_json::{Value, json};
use thermo_types::ValidityStatus;

const COMPONENTS: [&str; 5] = ["methane", "oxygen", "nitrogen", "carbon-dioxide", "water"];

fn reactor_project(spec: UnitSpec, kind: UnitKind, library: ReactionLibrary) -> Project {
    let mut project = Project::new(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        COMPONENTS.iter().map(|c| c.to_string()).collect(),
        "explicit synthetic zero-kij approximation; A17 reactor persistence test",
    ));
    let fs = &mut project.flowsheet;
    let feed = fs.add_unit(UnitKind::Feed);
    fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(450.0),
            pressure_pa: Some(1.5e5),
            molar_flow_mol_s: Some(2.0),
        },
    );
    let reactor = fs.add_unit(kind);
    fs.set_spec(reactor, spec);
    fs.set_reactions(library);
    let product = fs.add_unit(UnitKind::Product);
    fs.connect(PortRef::new(feed, 0), PortRef::new(reactor, 0))
        .unwrap();
    fs.connect(PortRef::new(reactor, 1), PortRef::new(product, 0))
        .unwrap();
    project.feeds.insert(feed, vec![0.08, 0.2, 0.72, 0.0, 0.0]);
    project
}

fn set(
    library: &mut ReactionLibrary,
    kind: ReactionKind,
    reactions: impl IntoIterator<Item = ReactionDefinition>,
) -> ReactionSetId {
    let id = library.add_set(kind.to_string(), kind).unwrap();
    for (index, definition) in reactions.into_iter().enumerate() {
        let reaction = library
            .add_reaction(NamedReaction {
                source: None,
                name: format!("Reaction {}", index + 1),
                definition,
            })
            .unwrap();
        assert!(library.include(id, reaction));
    }
    id
}

fn combustion() -> (UnitSpec, ReactionLibrary) {
    let mut library = ReactionLibrary::default();
    let set = set(
        &mut library,
        ReactionKind::Conversion,
        [ReactionDefinition::Conversion(vec![
            ("methane".into(), -1.0),
            ("oxygen".into(), -2.0),
            ("carbon-dioxide".into(), 1.0),
            ("water".into(), 2.0),
        ])],
    );
    let reaction = library.sets()[&set].reactions[0];
    (
        UnitSpec::ConversionReactor {
            reaction_set: Some(set),
            extents: [(
                reaction,
                ReactionExtent::Conversion {
                    key: Some("methane".into()),
                    fraction: Some(0.75),
                },
            )]
            .into(),
            thermal: SeparatorThermal::OutletTemperature(Some(560.0)),
            pressure_drop_pa: 2.0e4,
            sizing: None,
        },
        library,
    )
}

fn yields() -> UnitSpec {
    UnitSpec::YieldReactor {
        mass_yields: vec![("carbon-dioxide".into(), 2.75), ("water".into(), 2.25)],
        inerts: vec!["nitrogen".into()],
        thermal: SeparatorThermal::OutletTemperature(Some(500.0)),
        pressure_drop_pa: 0.0,
        sizing: None,
    }
}

#[test]
fn format_four_inline_conversion_migrates_without_changing_the_solve() {
    let (spec, library) = combustion();
    let native = reactor_project(spec, UnitKind::ConversionReactor, library);
    let mut legacy: serde_json::Value = serde_json::from_str(&native.to_json().unwrap()).unwrap();
    legacy["format_version"] = 4.into();
    legacy.as_object_mut().unwrap().remove("reaction_library");
    legacy["units"][1]["tag"] = "Combustor".into();
    legacy["units"][1]["spec"] = serde_json::json!({
        "type": "conversion_reactor",
        "reactions": [{
            "coefficients": [
                {"component": "methane", "coefficient": -1.0},
                {"component": "oxygen", "coefficient": -2.0},
                {"component": "carbon-dioxide", "coefficient": 1.0},
                {"component": "water", "coefficient": 2.0}
            ],
            "extent": {"conversion": {"key": "methane", "fraction": 0.75}}
        }],
        "thermal": {"outlet_temperature_k": 560.0},
        "pressure_drop_pa": 2.0e4
    });
    // Keep the exact thermal record spelling from the writer. It is shared
    // by both versions and independent of reaction storage.
    let saved: serde_json::Value = serde_json::from_str(&native.to_json().unwrap()).unwrap();
    legacy["units"][1]["spec"]["thermal"] = saved["units"][1]["spec"]["thermal"].clone();

    let migrated = Project::from_json(&legacy.to_string()).unwrap();
    let reactor = migrated.flowsheet.units().nth(1).unwrap();
    let sets = migrated.flowsheet.reactions().sets();
    assert_eq!(sets.len(), 1);
    assert_eq!(sets.values().next().unwrap().name, "Combustor");
    assert_eq!(
        migrated.flowsheet.reactions().names_for(&reactor.spec),
        ["Combustor reaction 1"]
    );
    assert_eq!(migrated.fingerprints(), native.fingerprints());

    let solve = |project: &Project| {
        let package = project.package.prepare().unwrap();
        solve_project(project, &package, |_| ControlFlow::Continue(()), 0).unwrap()
    };
    let mut migrated_results = solve(&migrated);
    let mut native_results = solve(&native);
    for results in [&mut migrated_results, &mut native_results] {
        assert!(
            results.units[&reactor.id]
                .conversion_reactor_sizing
                .is_none()
        );
        results
            .units
            .get_mut(&reactor.id)
            .unwrap()
            .reaction
            .as_mut()
            .unwrap()
            .reaction_names
            .clear();
    }
    // Comparing the serialized results also distinguishes 0.0 from -0.0.
    assert_eq!(
        serde_json::to_string(&migrated_results).unwrap(),
        serde_json::to_string(&native_results).unwrap()
    );

    #[cfg(target_os = "linux")]
    {
        // IEEE-754 values produced by the format 4 engine at 707f328 on Linux.
        let outlet = migrated
            .flowsheet
            .stream_at(PortRef::new(reactor.id, 1))
            .unwrap()
            .id;
        let stream = &migrated_results.streams[&outlet];
        let state = stream.state.as_ref().unwrap();
        let unit = &migrated_results.units[&reactor.id];
        let reaction = unit.reaction.as_ref().unwrap();
        let values = [
            stream.molar_flow_mol_s,
            state.temperature_k,
            state.pressure_pa,
            unit.duty_w,
            reaction.extents_mol_s[0],
            reaction.standard_reaction_enthalpy_w,
        ];
        let bits: Vec<_> = values
            .into_iter()
            .chain(state.mole_fractions.iter().copied())
            .map(f64::to_bits)
            .collect();
        assert_eq!(
            bits,
            [
                0x3fff_ffff_ffff_ffff,
                0x4081_8000_0000_0000,
                0x40ff_bd00_0000_0000,
                0xc0f5_c51a_a6b0_7d77,
                0x3fbe_b851_eb85_1eb8,
                0xc0f7_832e_4244_1356,
                0x3f94_7ae1_47ae_147d,
                0x3fb4_7ae1_47ae_147d,
                0x3fe7_0a3d_70a3_d70b,
                0x3fae_b851_eb85_1eb9,
                0x3fbe_b851_eb85_1eb9,
            ]
        );
        assert_eq!(unit.fingerprint.to_string(), "eb635275fc17cd5b");
    }
}

#[test]
fn conversion_reactor_volume_uses_the_selected_solved_flow_and_persists() {
    let (spec, library) = combustion();
    let mut project = reactor_project(spec, UnitKind::ConversionReactor, library);
    let reactor = project.flowsheet.units().nth(1).unwrap().id;
    let package = project.package.prepare().unwrap();
    let solve = |project: &Project| {
        solve_project(project, &package, |_| ControlFlow::Continue(()), 0).unwrap()
    };
    let baseline = solve(&project);
    let mut reference_flows = Vec::new();
    for (reference, fill_fraction) in [
        (VolumeReference::InletActual, Some(0.75)),
        (VolumeReference::OutletActual, None),
    ] {
        let mut spec = project.flowsheet.unit(reactor).unwrap().spec.clone();
        let UnitSpec::ConversionReactor { sizing, .. } = &mut spec else {
            unreachable!();
        };
        *sizing = Some(ConversionReactorSizing {
            reference,
            residence_time_s: Some(60.0),
            fill_fraction,
        });
        project.flowsheet.set_spec(reactor, spec);
        assert_eq!(
            baseline.unit_currency(reactor, &project.fingerprints()),
            Currency::Stale
        );
        let mut results = solve(&project);
        let stream = project
            .flowsheet
            .stream_at(PortRef::new(reactor, reference.port()))
            .unwrap();
        let material = &results.streams[&stream.id];
        let state = material.state.as_ref().unwrap();
        let [phase] = state.phases.as_slice() else {
            panic!("expected single phase for this analytical case");
        };
        let flow = material.mass_flow_kg_s / phase.density_kg_m3;
        let report = results.units[&reactor]
            .conversion_reactor_sizing
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap();
        assert_eq!(report.reference, reference);
        assert_eq!(report.reference_temperature_k, state.temperature_k);
        assert_eq!(report.reference_pressure_pa, state.pressure_pa);
        assert_eq!(report.fill_fraction, fill_fraction);
        assert!((report.reference_volume_flow_m3_s / flow - 1.0).abs() < 1e-12);
        assert!((report.working_volume_m3 / (60.0 * flow) - 1.0).abs() < 1e-12);
        match fill_fraction {
            Some(f) => {
                assert!((report.gross_volume_m3.unwrap() / (60.0 * flow / f) - 1.0).abs() < 1e-12)
            }
            None => assert_eq!(report.gross_volume_m3, None),
        }
        reference_flows.push(flow);

        assert_eq!(state, baseline.streams[&stream.id].state.as_ref().unwrap());
        project.results = Some(results.clone());
        let loaded = Project::from_json(&project.to_json().unwrap()).unwrap();
        assert_eq!(
            loaded.flowsheet.unit(reactor).unwrap().spec,
            project.flowsheet.unit(reactor).unwrap().spec
        );
        assert_eq!(loaded.results.unwrap(), results);

        let sized = results.units.get_mut(&reactor).unwrap();
        sized.conversion_reactor_sizing = None;
        sized.fingerprint = baseline.units[&reactor].fingerprint;
        assert_eq!(*sized, baseline.units[&reactor]);
    }
    assert!(reference_flows[1] > reference_flows[0]);
}

#[test]
fn conversion_sizing_errors_leave_the_process_solved() {
    let (spec, library) = combustion();
    let mut project = reactor_project(spec, UnitKind::ConversionReactor, library);
    let reactor = project.flowsheet.units().nth(1).unwrap().id;
    let package = project.package.prepare().unwrap();
    for (residence_time_s, fill_fraction, field) in [
        (None, None, "Enter a residence time"),
        (Some(0.0), None, "Residence time"),
        (Some(f64::INFINITY), None, "Residence time"),
        (Some(60.0), Some(0.0), "Fill fraction"),
        (Some(60.0), Some(1.1), "Fill fraction"),
        (Some(60.0), Some(f64::NAN), "Fill fraction"),
        (Some(60.0), Some(f64::from_bits(1)), "representable range"),
    ] {
        let mut spec = project.flowsheet.unit(reactor).unwrap().spec.clone();
        let UnitSpec::ConversionReactor { sizing, .. } = &mut spec else {
            unreachable!();
        };
        *sizing = Some(ConversionReactorSizing {
            reference: VolumeReference::InletActual,
            residence_time_s,
            fill_fraction,
        });
        project.flowsheet.set_spec(reactor, spec);
        let results = solve_project(&project, &package, |_| ControlFlow::Continue(()), 0).unwrap();
        let result = &results.units[&reactor];
        assert!(result.reaction.is_some());
        let message = result
            .conversion_reactor_sizing
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap_err();
        assert!(message.contains(field), "{message}");
    }
}

#[test]
fn conversion_sizing_checks_the_liquid_density_domain_and_flow_state() {
    use flowsheet_core::MaterialStream;

    let package = PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["ethane".into(), "propane".into()],
        "explicit synthetic zero-kij approximation",
    )
    .prepare()
    .unwrap();
    let package = package.package();
    let spec = ConversionReactorSizing {
        reference: VolumeReference::InletActual,
        residence_time_s: Some(5.0),
        fill_fraction: Some(1.0),
    };
    let mut stream = MaterialStream {
        particles: Vec::new(),
        molar_flow_mol_s: 2.0,
        state: Some(package.tp(&[0.3, 0.7], 260.0, 3e6).unwrap()),
    };
    let report = spec.estimate(Some(&stream), package).unwrap();
    assert_eq!(report.reference_phase, "liquid");
    assert!(report.volume_basis.contains("COSTALD"));
    assert_eq!(report.gross_volume_m3, Some(report.working_volume_m3));
    let flow = stream
        .engineering_liquid_volume_flow_m3_s(package)
        .unwrap()
        .unwrap();
    assert_eq!(report.working_volume_m3, 5.0 * flow);

    let state = stream.state.as_mut().unwrap();
    let mut additional_phase = state.phases[0].clone();
    additional_phase.phase_fraction = 0.5;
    state.phases[0].phase_fraction = 0.5;
    state.phases.push(additional_phase);
    assert!(
        spec.estimate(Some(&stream), package)
            .unwrap_err()
            .contains("Multiphase")
    );

    let state = stream.state.as_mut().unwrap();
    state.phases.pop();
    state.phases[0].phase_fraction = 1.0;
    state.phases[0].state.validity = ValidityStatus::Extrapolated;
    assert!(
        spec.estimate(Some(&stream), package)
            .unwrap_err()
            .contains("validity domain")
    );
    stream.molar_flow_mol_s = 0.0;
    assert!(
        spec.estimate(Some(&stream), package)
            .unwrap_err()
            .contains("positive molar flow")
    );
    assert!(
        spec.estimate(None, package)
            .unwrap_err()
            .contains("solved stream")
    );

    let water = PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["water".into()],
        "Pure water has no binary interactions",
    )
    .prepare()
    .unwrap();
    let water = water.package();
    let stream = MaterialStream {
        particles: Vec::new(),
        molar_flow_mol_s: 2.0,
        state: Some(water.tp(&[1.0], 300.0, 1.2e7).unwrap()),
    };
    let message = spec.estimate(Some(&stream), water).unwrap_err();
    assert!(
        message.contains("Engineering liquid volume unavailable")
            && message.contains("qualified up to"),
        "{message}"
    );

    let nrtl = PackageSelection::default_for(
        flowsheet_project::PackageChoice::NrtlIdealGas,
        vec!["methanol".into(), "water".into()],
        "",
    )
    .prepare()
    .unwrap();
    let nrtl = nrtl.package();
    let stream = MaterialStream {
        particles: Vec::new(),
        molar_flow_mol_s: 2.0,
        state: Some(nrtl.tp(&[0.5, 0.5], 350.0, 2e5).unwrap()),
    };
    let message = spec.estimate(Some(&stream), nrtl).unwrap_err();
    assert!(
        message.contains("Engineering liquid volume unavailable")
            && message.contains("engineering liquid density"),
        "{message}"
    );
}

fn format_four_reactor_specs() -> [(UnitKind, Value); 4] {
    let coefficients = json!([
        {"component": "methane", "coefficient": -1.0},
        {"component": "oxygen", "coefficient": -2.0},
        {"component": "carbon-dioxide", "coefficient": 1.0},
        {"component": "water", "coefficient": 2.0}
    ]);
    let power_law = |rate_basis, pre_exponential| {
        json!({
            "coefficients": coefficients,
            "phase": "vapor",
            "basis": "molar_concentration_mol_m3",
            "rate_basis": rate_basis,
            "rate": {
                "type": "power_law",
                "forward": {
                    "constant": {
                        "pre_exponential": pre_exponential,
                        "activation_energy_j_mol": 0.0,
                        "temperature_exponent": 0.0,
                        "reference_temperature_k": null
                    },
                    "orders": [{"component": "methane", "order": 1.0}]
                },
                "reverse": null
            }
        })
    };
    let kinetics = json!({
        "reactions": [
            power_law("reactor_volume", 0.025),
            power_law("catalyst_mass", 0.00006)
        ],
        "catalyst_bulk_density_kg_m3": 800.0,
        "liquid_volume": "engineering_density"
    });
    [
        (
            UnitKind::EquilibriumReactor,
            json!({
                "type": "equilibrium_reactor",
                "reactions": [{
                    "coefficients": coefficients,
                    "constant": {"correlation": {"a": -3.0, "b": 0.0, "c": 0.0, "d": 0.0}}
                }],
                "equilibrium": {"fugacity": "ideal_gas", "temperature_approach_k": 12.0},
                "thermal": {"outlet_temperature_k": 510.0},
                "pressure_drop_pa": 2000.0
            }),
        ),
        (
            UnitKind::Cstr,
            json!({
                "type": "cstr",
                "kinetics": kinetics,
                "volume_m3": 1.0,
                "thermal": {"outlet_temperature_k": 510.0},
                "pressure_drop_pa": 2000.0
            }),
        ),
        (
            UnitKind::PlugFlowReactor,
            json!({
                "type": "plug_flow",
                "kinetics": kinetics,
                "length_m": 1.8,
                "diameter_m": 0.55,
                "thermal": {"isothermal_k": 510.0},
                "pressure_drop_pa": 2000.0
            }),
        ),
        (
            UnitKind::BatchReactor,
            json!({
                "type": "batch",
                "kinetics": kinetics,
                "reaction_time_s": 0.75,
                "thermal": {"isothermal_k": 510.0}
            }),
        ),
    ]
}

#[test]
fn format_four_equilibrium_and_kinetic_reactors_migrate_without_changing_the_solve() {
    for (kind, inline_spec) in format_four_reactor_specs() {
        let project = reactor_project(kind.default_spec(), kind, ReactionLibrary::default());
        let mut legacy: Value = serde_json::from_str(&project.to_json().unwrap()).unwrap();
        legacy["format_version"] = 4.into();
        let tag = format!("Migrated {kind}");
        legacy["units"][1]["tag"] = json!(tag);
        legacy["units"][1]["spec"] = inline_spec;

        let mut migrated = Project::from_json(&legacy.to_string()).unwrap();
        let reactor = migrated.flowsheet.units().nth(1).unwrap();
        let (reaction_kind, id) = reactor.spec.reaction_set().unwrap();
        let library = migrated.flowsheet.reactions();
        let set = &library.sets()[&id.unwrap()];
        assert_eq!(library.sets().len(), 1);
        assert_eq!(set.name, tag);
        assert_eq!(set.kind, reaction_kind);
        let names = match kind {
            UnitKind::EquilibriumReactor => vec![format!("{tag} reaction 1")],
            _ => vec![format!("{tag} reaction 1"), format!("{tag} reaction 2")],
        };
        assert_eq!(library.names_for(&reactor.spec), names);

        let package = migrated.package.prepare().unwrap();
        let results = solve_project(&migrated, &package, |_| ControlFlow::Continue(()), 0).unwrap();
        let unit = &results.units[&reactor.id];
        assert!(unit.batch_sizing.is_none());
        let reaction = unit.reaction.as_ref().unwrap();
        assert_eq!(reaction.reaction_names, names);
        assert_eq!(reaction.extents_mol_s.len(), names.len());
        assert!(reaction.extents_mol_s.iter().all(|&extent| extent > 0.0));

        let reactor_id = reactor.id;
        migrated.results = Some(results);
        let reloaded = Project::from_json(&migrated.to_json().unwrap()).unwrap();
        assert_eq!(reloaded.results, migrated.results);
        assert_eq!(reloaded.fingerprints(), migrated.fingerprints());
        assert_eq!(
            reloaded
                .results
                .as_ref()
                .unwrap()
                .unit_currency(reactor_id, &reloaded.fingerprints()),
            Currency::Current
        );
        if kind == UnitKind::EquilibriumReactor {
            check_equilibrium_vapor_sizing(reloaded, reactor_id);
        }
    }
}

fn check_equilibrium_vapor_sizing(mut project: Project, reactor: flowsheet_core::UnitId) {
    use EquilibriumReactorSizingError as Error;
    use EquilibriumReactorVolumeBasis::{OutletEngineeringLiquid, OutletVapor};

    let inputs = EquilibriumReactorSizingInputs {
        basis: OutletVapor,
        residence_time_s: 30.0,
        volume_margin_fraction: 0.25,
    };
    let current = project.fingerprints();
    let size = |results: Option<&ResultSet>, inputs| {
        size_equilibrium_reactor(&project.flowsheet, results, &current, reactor, inputs)
    };
    let saved = project.to_json().unwrap();
    let results = project.results.as_ref();
    let estimate = size(results, inputs).unwrap();
    let outlet = &results.unwrap().streams[&estimate.outlet_stream];
    let state = outlet.state.as_ref().unwrap();
    let expected_flow = outlet.molar_flow_mol_s
        * state.phases[0].compressibility
        * thermo_types::MOLAR_GAS_CONSTANT
        * 510.0
        / 148_000.0;
    assert_eq!(estimate.outlet_temperature_k, 510.0);
    assert_eq!(estimate.outlet_pressure_pa, 148_000.0);
    assert!((estimate.outlet_volume_flow_m3_s / expected_flow - 1.0).abs() < 1e-12);
    assert!((estimate.nominal_working_volume_m3 / (expected_flow * 30.0) - 1.0).abs() < 1e-12);
    assert!((estimate.working_volume_with_margin_m3 / (expected_flow * 37.5) - 1.0).abs() < 1e-12);
    assert_eq!(project.to_json().unwrap(), saved);
    assert!(matches!(size(None, inputs), Err(Error::MissingData(_))));
    for bad_time in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        let invalid = EquilibriumReactorSizingInputs {
            residence_time_s: bad_time,
            ..inputs
        };
        assert!(matches!(
            size(results, invalid),
            Err(Error::InvalidInput(_))
        ));
    }
    for bad_margin in [-0.01, f64::NAN, f64::INFINITY] {
        let invalid = EquilibriumReactorSizingInputs {
            volume_margin_fraction: bad_margin,
            ..inputs
        };
        assert!(matches!(
            size(results, invalid),
            Err(Error::InvalidInput(_))
        ));
    }
    let overflow = EquilibriumReactorSizingInputs {
        volume_margin_fraction: f64::MAX,
        residence_time_s: f64::MAX,
        ..inputs
    };
    assert!(matches!(
        size(results, overflow),
        Err(Error::OutsideDomain(_))
    ));
    let wrong_basis = EquilibriumReactorSizingInputs {
        basis: OutletEngineeringLiquid,
        ..inputs
    };
    assert!(matches!(
        size(results, wrong_basis),
        Err(Error::OutsideDomain(_))
    ));

    let mut invalid_state = results.unwrap().clone();
    let phases = &mut invalid_state
        .streams
        .get_mut(&estimate.outlet_stream)
        .unwrap()
        .state
        .as_mut()
        .unwrap()
        .phases;
    let mut second = phases[0].clone();
    second.label = "liquid".into();
    phases.push(second);
    assert!(matches!(
        size(Some(&invalid_state), inputs),
        Err(Error::OutsideDomain(_))
    ));
    let phases = &mut invalid_state
        .streams
        .get_mut(&estimate.outlet_stream)
        .unwrap()
        .state
        .as_mut()
        .unwrap()
        .phases;
    phases.pop();
    phases[0].validity = "extrapolated".into();
    assert!(matches!(
        size(Some(&invalid_state), inputs),
        Err(Error::OutsideDomain(_))
    ));

    project.feeds.values_mut().next().unwrap()[0] += 0.01;
    assert_eq!(
        size_equilibrium_reactor(
            &project.flowsheet,
            project.results.as_ref(),
            &project.fingerprints(),
            reactor,
            inputs
        ),
        Err(Error::StaleResults)
    );
}

#[test]
fn equilibrium_liquid_sizing_uses_the_package_engineering_volume() {
    use flowsheet_core::{
        Correlation, EquilibriumConstant, EquilibriumOptions, EquilibriumReaction, FugacityBasis,
    };
    use flowsheet_project::EquilibriumReactorVolumeBasis::OutletEngineeringLiquid;

    let mut library = ReactionLibrary::default();
    let reaction_set = set(
        &mut library,
        ReactionKind::Equilibrium,
        [ReactionDefinition::Equilibrium(EquilibriumReaction {
            coefficients: vec![
                ("methane".into(), -1.0),
                ("propane".into(), -1.0),
                ("ethane".into(), 2.0),
            ],
            // Synthetic equilibrium constant used only to exercise the sizing basis.
            constant: EquilibriumConstant::Correlation(Correlation {
                a: 8.0,
                b: 0.0,
                c: 0.0,
                d: 0.0,
            }),
        })],
    );
    let mut project = reactor_project(
        UnitSpec::EquilibriumReactor {
            reaction_set: Some(reaction_set),
            equilibrium: EquilibriumOptions {
                fugacity: FugacityBasis::IdealGas,
                temperature_approach_k: 0.0,
            },
            thermal: SeparatorThermal::OutletTemperature(Some(230.0)),
            pressure_drop_pa: 0.0,
        },
        UnitKind::EquilibriumReactor,
        library,
    );
    project.package = PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        ["methane", "ethane", "propane"].map(str::to_owned).to_vec(),
        "explicit synthetic zero-kij approximation for a liquid sizing test",
    );
    let feed = project.flowsheet.units().next().unwrap().id;
    let reactor = project.flowsheet.units().nth(1).unwrap().id;
    project.feeds.insert(feed, vec![0.05, 0.90, 0.05]);
    project.flowsheet.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(230.0),
            pressure_pa: Some(6.0e6),
            molar_flow_mol_s: Some(2.0),
        },
    );
    let package = project.package.prepare().unwrap();
    let mut results = solve_project(&project, &package, |_| ControlFlow::Continue(()), 0).unwrap();
    let current = project.fingerprints();
    let size = |results: &ResultSet| {
        size_equilibrium_reactor(
            &project.flowsheet,
            Some(results),
            &current,
            reactor,
            EquilibriumReactorSizingInputs {
                basis: OutletEngineeringLiquid,
                residence_time_s: 80.0,
                volume_margin_fraction: 0.0,
            },
        )
    };
    let estimate = size(&results).unwrap();
    let stream = &results.streams[&estimate.outlet_stream];
    let phase = &stream.state.as_ref().unwrap().phases[0];
    let expected = 80.0 * stream.mass_flow_kg_s
        / phase
            .engineering_liquid_density
            .as_ref()
            .unwrap()
            .density_kg_m3
            .unwrap();
    assert!(estimate.density_basis.starts_with("COSTALD"));
    assert!((estimate.density_kg_m3 / phase.density_kg_m3 - 1.0).abs() > 1e-3);
    assert!((estimate.nominal_working_volume_m3 / expected - 1.0).abs() < 1e-12);
    assert_eq!(
        estimate.nominal_working_volume_m3,
        estimate.working_volume_with_margin_m3
    );

    let stream = results.streams.get_mut(&estimate.outlet_stream).unwrap();
    stream.state.as_mut().unwrap().phases[0].engineering_liquid_density = None;
    assert!(matches!(
        size(&results),
        Err(EquilibriumReactorSizingError::MissingData(_))
    ));
}

#[test]
fn batch_sizing_round_trips_and_leaves_the_average_flow_solve_intact() {
    let kind = UnitKind::BatchReactor;
    let project = reactor_project(kind.default_spec(), kind, ReactionLibrary::default());
    let mut legacy: Value = serde_json::from_str(&project.to_json().unwrap()).unwrap();
    legacy["format_version"] = 4.into();
    legacy["units"][1]["spec"] = format_four_reactor_specs()
        .into_iter()
        .find_map(|(k, spec)| (k == kind).then_some(spec))
        .unwrap();
    let legacy = Project::from_json(&legacy.to_string()).unwrap();
    let reactor = legacy.flowsheet.units().nth(1).unwrap().id;
    let package = legacy.package.prepare().unwrap();
    let solve = |project: &Project| {
        solve_project(project, &package, |_| ControlFlow::Continue(()), 0).unwrap()
    };
    let baseline = solve(&legacy);
    assert!(baseline.units[&reactor].batch_sizing.is_none());
    let mut json: Value = serde_json::from_str(&legacy.to_json().unwrap()).unwrap();
    assert!(json["units"][1]["spec"].get("sizing").is_none());
    let sizing = json!({
        "cycle_time_s": 100.0,
        "parallel_vessels": 2,
        "fill_fraction": 0.8,
        "volume_basis": {
            "type": "specified_peak",
            "peak_m3_per_mol_charged": 0.001
        }
    });
    json["units"][1]["spec"]["sizing"] = sizing.clone();
    let mut project = Project::from_json(&json.to_string()).unwrap();
    assert_ne!(
        baseline.units[&reactor].fingerprint,
        project.fingerprints().units[&reactor]
    );
    let results = solve(&project);
    assert_eq!(
        results.units[&reactor].batch_sizing,
        Some(BatchSizingResult::Estimated {
            cycle_time_s: 100.0,
            parallel_vessels: 2,
            fill_fraction: 0.8,
            average_inlet_mol_s: 2.0,
            charge_mol_per_vessel: 100.0,
            peak_source: BatchPeakSource::Specified,
            peak_m3_per_mol_charged: 0.001,
            peak_occupied_volume_m3_per_vessel: 0.1,
            minimum_internal_volume_m3_per_vessel: 0.125,
        })
    );
    let check_solve = |results: &flowsheet_project::ResultSet| {
        let actual = &results.units[&reactor];
        let baseline = &baseline.units[&reactor];
        assert_eq!(actual.duty_w, baseline.duty_w);
        assert_eq!(actual.reaction, baseline.reaction);
        assert_eq!(
            actual.scaled_energy_residual,
            baseline.scaled_energy_residual
        );
        assert_eq!(
            actual.max_scaled_component_residual,
            baseline.max_scaled_component_residual
        );
    };
    check_solve(&results);
    for (id, stream) in &results.streams {
        assert_eq!(
            stream.molar_flow_mol_s,
            baseline.streams[id].molar_flow_mol_s
        );
        assert_eq!(stream.state, baseline.streams[id].state);
    }
    project.results = Some(results);
    let reloaded = Project::from_json(&project.to_json().unwrap()).unwrap();
    assert_eq!(reloaded.results, project.results);
    assert_eq!(
        reloaded
            .results
            .unwrap()
            .unit_currency(reactor, &project.fingerprints()),
        Currency::Current
    );

    for (field, value) in [("cycle_time_s", json!(0.01)), ("fill_fraction", json!(1.0))] {
        json["units"][1]["spec"]["sizing"] = sizing.clone();
        json["units"][1]["spec"]["sizing"][field] = value;
        let results = solve(&Project::from_json(&json.to_string()).unwrap());
        assert!(matches!(
            &results.units[&reactor].batch_sizing,
            Some(BatchSizingResult::InvalidInput { field: invalid, .. }) if invalid == field
        ));
        check_solve(&results);
    }

    json["units"][1]["spec"]["sizing"] = sizing;
    json["units"][1]["spec"]["sizing"]["volume_basis"] =
        json!({"type": "sampled_liquid_trajectory"});
    let results = solve(&Project::from_json(&json.to_string()).unwrap());
    assert!(matches!(
        &results.units[&reactor].batch_sizing,
        Some(BatchSizingResult::OutOfDomain { reason }) if reason.contains("single liquid phase")
    ));
    check_solve(&results);
}

#[test]
fn batch_sizing_samples_the_hotter_single_liquid_reaction_charge() {
    use flowsheet_core::{
        Arrhenius, BatchSizingSpec, BatchThermal, BatchVolumeBasis, ConcentrationBasis,
        KineticReaction, RateBasis, RateLaw, RateTerm, ReactingPhase,
    };

    // The enabled reaction is vapor-only. A compressed liquid propane charge
    // remains compositionally constant, isolating the temperature change.
    let mut library = ReactionLibrary::default();
    let reaction_set = set(
        &mut library,
        ReactionKind::Kinetic,
        [ReactionDefinition::Kinetic(KineticReaction {
            orders_from_stoichiometry: false,
            coefficients: vec![
                ("ethane".into(), -2.0),
                ("methane".into(), 1.0),
                ("propane".into(), 1.0),
            ],
            phase: ReactingPhase::Vapor,
            basis: ConcentrationBasis::MolarConcentration,
            rate_basis: RateBasis::ReactorVolume,
            rate: RateLaw::PowerLaw {
                forward: RateTerm {
                    constant: Arrhenius {
                        pre_exponential: Some(0.01),
                        ..Default::default()
                    },
                    orders: vec![("ethane".into(), 1.0)],
                },
                reverse: None,
            },
        })],
    );
    let spec = UnitSpec::Batch {
        reaction_set: Some(reaction_set),
        kinetics: KineticOptions::default(),
        reaction_time_s: Some(100.0),
        thermal: BatchThermal::Isothermal(Some(300.0)),
        sizing: Some(BatchSizingSpec {
            cycle_time_s: Some(600.0),
            parallel_vessels: Some(2),
            fill_fraction: Some(0.8),
            volume_basis: Some(BatchVolumeBasis::SampledLiquidTrajectory),
        }),
    };
    let mut project = reactor_project(spec, UnitKind::BatchReactor, library);
    project.package = PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        ["methane", "ethane", "propane"].map(str::to_owned).to_vec(),
        "pure propane sizing test",
    );
    let feed = project.flowsheet.units().next().unwrap().id;
    let reactor = project.flowsheet.units().nth(1).unwrap().id;
    let pressure_pa = 2.0e6;
    let composition = vec![0.0, 0.0, 1.0];
    project.flowsheet.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(280.0),
            pressure_pa: Some(pressure_pa),
            molar_flow_mol_s: Some(2.0),
        },
    );
    project.feeds.insert(feed, composition.clone());
    let package = project.package.prepare().unwrap();
    let peak = package
        .package()
        .engineering_liquid_density(&composition, 300.0, pressure_pa)
        .unwrap()
        .molar_volume;
    let results = solve_project(&project, &package, |_| ControlFlow::Continue(()), 0).unwrap();
    let Some(BatchSizingResult::Estimated {
        peak_source: BatchPeakSource::ReactionSample { reaction_elapsed_s },
        peak_m3_per_mol_charged,
        minimum_internal_volume_m3_per_vessel,
        ..
    }) = &results.units[&reactor].batch_sizing
    else {
        panic!(
            "expected a sampled sizing estimate, got {:?}",
            results.units[&reactor].batch_sizing
        );
    };
    assert_eq!(*reaction_elapsed_s, 0.0);
    assert!((peak_m3_per_mol_charged / peak - 1.0).abs() < 1e-12);
    assert!((minimum_internal_volume_m3_per_vessel / (750.0 * peak) - 1.0).abs() < 1e-12);
}

#[test]
fn reaction_identifiers_are_bounded_on_read_and_write() {
    let (spec, library) = combustion();
    let mut project = reactor_project(spec, UnitKind::ConversionReactor, library);
    let valid: Value = serde_json::from_str(&project.to_json().unwrap()).unwrap();
    for bad in [0, MAX_IDENTIFIER + 1] {
        for field in [
            "/reaction_library/reactions",
            "/reaction_library/sets",
            "/reaction_library/sets/1/reactions/0",
            "/units/1/spec/reaction_set",
            "/units/1/spec/extents",
        ] {
            let mut invalid = valid.clone();
            let value = invalid.pointer_mut(field).unwrap();
            if let Some(map) = value.as_object_mut() {
                let record = map.remove("1").unwrap();
                map.insert(bad.to_string(), record);
            } else {
                *value = json!(bad);
            }
            assert!(
                matches!(Project::from_json(&invalid.to_string()), Err(ProjectError::Invalid(e))
                    if e.contains(&format!("outside 1..={MAX_IDENTIFIER}"))),
                "{field} accepted {bad}"
            );
        }
    }

    let reactor = project.flowsheet.units().nth(1).unwrap();
    let mut spec = reactor.spec.clone();
    spec.set_reaction_set(Some(ReactionSetId(MAX_IDENTIFIER + 1)));
    project.flowsheet.set_spec(reactor.id, spec);
    assert!(
        matches!(project.to_json(), Err(ProjectError::Invalid(e)) if e.contains("reaction set reference"))
    );
}

#[test]
fn reopening_reserves_unresolved_reaction_and_set_ids() {
    let (spec, library) = combustion();
    let project = reactor_project(spec, UnitKind::ConversionReactor, library);
    let valid: Value = serde_json::from_str(&project.to_json().unwrap()).unwrap();
    for (path, collection) in [
        ("/reaction_library/sets/1/reactions/0", "reactions"),
        ("/units/1/spec/extents", "reactions"),
        ("/units/1/spec/reaction_set", "sets"),
    ] {
        let mut dangling = valid.clone();
        let value = dangling.pointer_mut(path).unwrap();
        if let Some(map) = value.as_object_mut() {
            let extent = map.remove("1").unwrap();
            map.insert((MAX_IDENTIFIER - 1).to_string(), extent);
        } else {
            *value = json!(MAX_IDENTIFIER - 1);
        }
        let restored = Project::from_json(&dangling.to_string()).unwrap();
        let mut library = restored.flowsheet.reactions().clone();
        if collection == "reactions" {
            let reaction = library.reactions()[&ReactionId(1)].clone();
            assert_eq!(
                library.add_reaction(reaction.clone()),
                Some(ReactionId(MAX_IDENTIFIER))
            );
            assert_eq!(library.add_reaction(reaction), None);
        } else {
            assert_eq!(
                library.add_set("Last".into(), ReactionKind::Conversion),
                Some(ReactionSetId(MAX_IDENTIFIER))
            );
            assert_eq!(
                library.add_set("Overflow".into(), ReactionKind::Conversion),
                None
            );
        }
    }
}

#[test]
fn reactor_specifications_and_results_round_trip() {
    for ((spec, library), kind) in [
        (combustion(), UnitKind::ConversionReactor),
        (
            (yields(), ReactionLibrary::default()),
            UnitKind::YieldReactor,
        ),
    ] {
        let mut project = reactor_project(spec.clone(), kind, library.clone());
        let package = project.package.prepare().unwrap();
        let results = solve_project(&project, &package, |_| ControlFlow::Continue(()), 0).unwrap();
        let reactor = project
            .flowsheet
            .units()
            .find(|u| u.kind == kind)
            .unwrap()
            .id;
        let stored = results.units[&reactor].reaction.clone().unwrap();
        assert_eq!(stored.generation_mol_s.len(), COMPONENTS.len());
        assert!(stored.standard_reaction_enthalpy_w < 0.0, "{kind}");
        assert_eq!(
            stored.extents_mol_s.len(),
            usize::from(kind == UnitKind::ConversionReactor)
        );
        project.results = Some(results);
        let text = project.to_json().unwrap();
        assert!(text.contains("\"format_version\": 5"));
        let loaded = Project::from_json(&text).unwrap();
        assert_eq!(loaded.flowsheet.unit(reactor).unwrap().spec, spec);
        assert_eq!(loaded.results, project.results);
        assert_eq!(
            loaded
                .results
                .as_ref()
                .unwrap()
                .unit_currency(reactor, &loaded.fingerprints()),
            Currency::Current
        );
        assert_eq!(loaded.to_json().unwrap(), text);

        // Editing the chemistry makes the stored result stale.
        let mut edited = loaded.clone();
        let mut spec = edited.flowsheet.unit(reactor).unwrap().spec.clone();
        match &mut spec {
            UnitSpec::ConversionReactor { extents, .. } => {
                *extents.values_mut().next().unwrap() = ReactionExtent::MolarExtent(Some(0.01));
            }
            UnitSpec::YieldReactor { mass_yields, .. } => mass_yields[0].1 = 3.0,
            _ => unreachable!(),
        }
        edited.flowsheet.set_spec(reactor, spec);
        assert_eq!(
            edited
                .results
                .as_ref()
                .unwrap()
                .unit_currency(reactor, &edited.fingerprints()),
            Currency::Stale
        );

        // A reactor cannot appear in a file that declares an older format.
        for old in [1, 2, 3] {
            let mut older: serde_json::Value = serde_json::from_str(&text).unwrap();
            older["format_version"] = old.into();
            if kind == UnitKind::ConversionReactor {
                let coefficients =
                    older["reaction_library"]["reactions"]["1"]["definition"]["reaction"].clone();
                let spec = older["units"][1]["spec"].as_object_mut().unwrap();
                spec.remove("reaction_set");
                let extents = spec.remove("extents").unwrap();
                spec.insert(
                    "reactions".into(),
                    json!([{"coefficients": coefficients, "extent": extents["1"]}]),
                );
            }
            older.as_object_mut().unwrap().remove("reaction_library");
            let err = Project::from_json(&older.to_string()).unwrap_err();
            assert!(
                matches!(&err, ProjectError::Invalid(m) if m.contains("requires format version 4")),
                "{err}"
            );
        }
    }
}

#[test]
fn malformed_reactor_records_and_values_are_rejected() {
    let (spec, library) = combustion();
    let project = reactor_project(spec, UnitKind::ConversionReactor, library);
    let text = project.to_json().unwrap();
    let edit = |from: &str, to: &str| {
        assert!(text.contains(from), "{from}");
        Project::from_json(&text.replacen(from, to, 1))
    };
    assert!(matches!(
        edit("\"coefficient\": -1.0", "\"coefficient\": \"x\""),
        Err(ProjectError::Format(_))
    ));
    assert!(matches!(
        edit("\"component\": \"methane\"", "\"species\": \"methane\""),
        Err(ProjectError::Format(_))
    ));
    // Nonfinite chemistry cannot be written.
    let mut bad = project.clone();
    let mut library = bad.flowsheet.reactions().clone();
    let ReactionDefinition::Conversion(coefficients) =
        &mut library.reaction_mut(ReactionId(1)).unwrap().definition
    else {
        unreachable!()
    };
    coefficients[0].1 = f64::NAN;
    bad.flowsheet.set_reactions(library);
    assert!(matches!(bad.to_json(), Err(ProjectError::Invalid(m)) if m.contains("not finite")));
}

/// Every option of the equilibrium, Gibbs and kinetic reactors survives a
/// save and load unchanged.
#[test]
fn equilibrium_and_kinetic_specifications_round_trip() {
    use flowsheet_core::{
        Arrhenius, BatchThermal, ConcentrationBasis, Correlation, EquilibriumConstant,
        EquilibriumOptions, EquilibriumReaction, FugacityBasis, KineticReaction, Kinetics,
        LhhwTerm, PlugFlowThermal, RateBasis, RateLaw, RateTerm, ReactingPhase,
    };
    let shift = vec![
        ("carbon-dioxide".to_string(), -1.0),
        ("water".to_string(), 1.0),
    ];
    let arrhenius = Arrhenius {
        pre_exponential: Some(2.5e-3),
        activation_energy_j_mol: 6.0e4,
        temperature_exponent: 0.5,
        reference_temperature_k: Some(500.0),
    };
    let lhhw = |a: f64| LhhwTerm {
        constant: Correlation {
            a,
            b: 1000.0,
            c: -0.5,
            d: 1e-3,
        },
        orders: vec![("methane".into(), 0.5)],
    };
    let kinetics = Kinetics {
        reactions: vec![
            KineticReaction {
                orders_from_stoichiometry: false,
                coefficients: shift.clone(),
                phase: ReactingPhase::Liquid,
                basis: ConcentrationBasis::Fugacity,
                rate_basis: RateBasis::CatalystMass,
                rate: RateLaw::PowerLaw {
                    forward: RateTerm {
                        constant: arrhenius,
                        orders: vec![("water".into(), 1.5)],
                    },
                    reverse: Some(RateTerm {
                        constant: Arrhenius {
                            pre_exponential: None,
                            ..arrhenius
                        },
                        orders: vec![],
                    }),
                },
            },
            KineticReaction {
                orders_from_stoichiometry: true,
                coefficients: shift.clone(),
                phase: ReactingPhase::Vapor,
                basis: ConcentrationBasis::MassFraction,
                rate_basis: RateBasis::ReactorVolume,
                rate: RateLaw::Lhhw {
                    kinetic: arrhenius,
                    driving_forward: lhhw(1.0),
                    driving_reverse: Some(lhhw(2.0)),
                    adsorption: vec![lhhw(3.0), lhhw(4.0)],
                    exponent: 2.0,
                },
            },
        ],
        catalyst_bulk_density_kg_m3: Some(900.0),
        liquid_volume: Default::default(),
    };
    let equilibrium = EquilibriumOptions {
        fugacity: FugacityBasis::IdealGas,
        temperature_approach_k: -15.0,
    };
    let mut library = ReactionLibrary::default();
    let equilibrium_set = set(
        &mut library,
        ReactionKind::Equilibrium,
        [
            EquilibriumReaction {
                coefficients: shift.clone(),
                constant: EquilibriumConstant::GibbsEnergy,
            },
            EquilibriumReaction {
                coefficients: shift.clone(),
                constant: EquilibriumConstant::Correlation(Correlation {
                    a: 1.0,
                    b: 2.0,
                    c: 3.0,
                    d: 4.0,
                }),
            },
        ]
        .into_iter()
        .map(ReactionDefinition::Equilibrium),
    );
    let kinetic_set = set(
        &mut library,
        ReactionKind::Kinetic,
        kinetics
            .reactions
            .into_iter()
            .map(ReactionDefinition::Kinetic),
    );
    let kinetics = KineticOptions {
        catalyst_bulk_density_kg_m3: kinetics.catalyst_bulk_density_kg_m3,
        liquid_volume: kinetics.liquid_volume,
    };
    let specs = [
        (
            UnitKind::EquilibriumReactor,
            UnitSpec::EquilibriumReactor {
                reaction_set: Some(equilibrium_set),
                equilibrium,
                thermal: SeparatorThermal::Duty(Some(-1.0e3)),
                pressure_drop_pa: 5.0e3,
            },
        ),
        (
            UnitKind::GibbsReactor,
            UnitSpec::GibbsReactor {
                inerts: vec!["nitrogen".into()],
                equilibrium,
                thermal: SeparatorThermal::Adiabatic,
                pressure_drop_pa: 0.0,
            },
        ),
        (
            UnitKind::Cstr,
            UnitSpec::Cstr {
                reaction_set: Some(kinetic_set),
                kinetics,
                volume_m3: Some(2.0),
                thermal: SeparatorThermal::OutletTemperature(Some(450.0)),
                pressure_drop_pa: 1.0e3,
            },
        ),
        (
            UnitKind::PlugFlowReactor,
            UnitSpec::PlugFlow {
                reaction_set: Some(kinetic_set),
                kinetics,
                length_m: Some(3.0),
                diameter_m: None,
                thermal: PlugFlowThermal::Coolant {
                    temperature_k: Some(400.0),
                    u_w_m2_k: Some(150.0),
                },
                pressure_drop_pa: 0.0,
            },
        ),
        (
            UnitKind::BatchReactor,
            UnitSpec::Batch {
                reaction_set: Some(kinetic_set),
                kinetics,
                reaction_time_s: Some(3600.0),
                thermal: BatchThermal::Adiabatic,
                sizing: None,
            },
        ),
    ];
    for (kind, spec) in specs {
        let project = reactor_project(spec.clone(), kind, library.clone());
        let text = project.to_json().unwrap();
        assert_eq!(
            text.matches("\"orders_from_stoichiometry\": true").count(),
            1
        );
        let loaded = Project::from_json(&text).unwrap();
        let unit = loaded.flowsheet.units().find(|u| u.kind == kind).unwrap();
        assert_eq!(unit.spec, spec, "{kind}");
        assert_eq!(loaded.flowsheet.reactions(), &library);
        assert_eq!(loaded.to_json().unwrap(), text, "{kind}");
    }
}

#[test]
fn a_solved_cstr_stores_its_reaction_and_component_results() {
    use flowsheet_core::{
        Arrhenius, ConcentrationBasis, KineticReaction, RateBasis, RateLaw, RateTerm, ReactingPhase,
    };
    let mut library = ReactionLibrary::default();
    let reaction_set = set(
        &mut library,
        ReactionKind::Kinetic,
        [ReactionDefinition::Kinetic(KineticReaction {
            orders_from_stoichiometry: false,
            coefficients: vec![
                ("methane".into(), -1.0),
                ("oxygen".into(), -2.0),
                ("carbon-dioxide".into(), 1.0),
                ("water".into(), 2.0),
            ],
            phase: ReactingPhase::Vapor,
            basis: ConcentrationBasis::MolarConcentration,
            rate_basis: RateBasis::ReactorVolume,
            rate: RateLaw::PowerLaw {
                forward: RateTerm {
                    constant: Arrhenius {
                        pre_exponential: Some(0.05),
                        ..Default::default()
                    },
                    orders: vec![("methane".into(), 1.0)],
                },
                reverse: None,
            },
        })],
    );
    let spec = UnitSpec::Cstr {
        reaction_set: Some(reaction_set),
        kinetics: KineticOptions::default(),
        volume_m3: Some(1.0),
        thermal: SeparatorThermal::OutletTemperature(Some(500.0)),
        pressure_drop_pa: 0.0,
    };
    let mut project = reactor_project(spec, UnitKind::Cstr, library);
    let package = project.package.prepare().unwrap();
    let results = solve_project(&project, &package, |_| ControlFlow::Continue(()), 0).unwrap();
    let reactor = project
        .flowsheet
        .units()
        .find(|u| u.kind == UnitKind::Cstr)
        .unwrap()
        .id;
    let stored = results.units[&reactor].reaction.clone().unwrap();
    assert_eq!(stored.extents_mol_s.len(), 1);
    let extent = stored.extents_mol_s[0];
    assert!(extent > 0.0 && extent < 0.16);
    let details = stored.details.as_ref().unwrap();
    let methane = details
        .components
        .iter()
        .find(|r| r.component == "methane")
        .unwrap();
    let reaction = &details.reactions[0];
    assert_eq!(reaction.key_reactant.as_deref(), Some("methane"));
    assert!((reaction.key_conversion.unwrap() - extent / methane.inlet_mol_s).abs() < 1e-12);
    assert!((methane.inlet_mol_s - methane.outlet_mol_s - extent).abs() < 1e-12);
    assert!(
        (reaction.standard_enthalpy_j_mol.unwrap() * extent - stored.standard_reaction_enthalpy_w)
            .abs()
            < 1e-8
    );
    assert!(details.max_scaled_element_residual < 1e-12);
    project.results = Some(results);
    let json = project.to_json().unwrap();
    let loaded = Project::from_json(&json).unwrap();
    assert_eq!(loaded.results, project.results);

    let mut legacy: serde_json::Value = serde_json::from_str(&json).unwrap();
    legacy["results"]["units"][reactor.0.to_string()]["reaction"]
        .as_object_mut()
        .unwrap()
        .remove("details");
    let loaded = Project::from_json(&legacy.to_string()).unwrap();
    let legacy = loaded.results.unwrap().units[&reactor]
        .reaction
        .clone()
        .unwrap();
    assert!(legacy.details.is_none());
    assert_eq!(legacy.extents_mol_s, stored.extents_mol_s);
}
