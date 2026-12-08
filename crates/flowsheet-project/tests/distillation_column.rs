//! Normal flowsheet execution, independent references, and project persistence.

use std::ops::ControlFlow;

use flowsheet_core::units::ColumnSpec;
use flowsheet_core::units::columns::{
    BottomSpecification, ColumnInternals, DistillationColumnSpec, DistillationSizingResult,
    LiquidSideDraw, TopSpecification,
    packing::{PackedSectionBasis, PackedSectionSpec, StageRounding},
};
use flowsheet_core::{EnergySourceDuty, PortRef, StreamId, UnitId, UnitKind, UnitSpec};
use flowsheet_project::{
    CubicVariantChoice, PackageSelection, Project, ResultSet, SolveFailure, solve_project,
};
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("../../../validation/columns/distillation-v1.json");

fn number(value: &Value) -> f64 {
    value.as_f64().unwrap()
}

#[test]
fn project_solves_and_round_trips_tray_and_packed_sizing_without_changing_mesh_results() {
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let mut rig = ColumnCase::new(case);
        rig.project.results = Some(rig.solve().unwrap());
        let legacy = rig.project.to_json().unwrap();
        assert!(!legacy.contains("\"sizing\""));
        let mut original = Project::from_json(&legacy).unwrap().results.unwrap();
        let mut input: Value = serde_json::from_str(&legacy).unwrap();
        let saved_column = input["units"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|unit| unit["kind"] == "distillation_column")
            .unwrap();
        saved_column["spec"]["unit"]["sizing"] = json!({
            "allowable_vapor_velocity_m_s": 1.5,
            "capacity_fraction": 0.8,
            "vapor_area_fraction": 0.9,
            "non_contacting_height_m": 2.0,
            "height_basis": if case["packed_height_m"].is_null() {
                json!({"kind": "trays", "tray_spacing_m": 0.6, "overall_tray_efficiency": 0.5})
            } else {
                json!({"kind": "packed"})
            },
        });
        rig.project = Project::from_json(&input.to_string()).unwrap();
        let mut sized = rig.solve().unwrap();
        // A sizing edit changes the input fingerprints, including downstream
        // results. The actual solved streams and unit balances are identical.
        for (id, stream) in &mut original.streams {
            stream.fingerprint = sized.streams[id].fingerprint;
        }
        for (id, stream) in &mut original.energy_streams {
            stream.fingerprint = sized.energy_streams[id].fingerprint;
        }
        assert_eq!(sized.streams, original.streams);
        assert_eq!(sized.energy_streams, original.energy_streams);
        let sized_unit = sized.units.get_mut(&rig.column).unwrap();
        let original_unit = original.units.get_mut(&rig.column).unwrap();
        assert_ne!(sized_unit.fingerprint, original_unit.fingerprint);
        original_unit.fingerprint = sized_unit.fingerprint;
        let result = sized_unit.distillation_column.as_mut().unwrap();
        let Some(DistillationSizingResult::Estimated { estimate }) = result.sizing.take() else {
            panic!("expected preliminary shell dimensions");
        };
        assert!((2..=result.stage_temperatures_k.len()).contains(&estimate.controlling_stage));
        assert!(estimate.shell_inside_diameter_m > 0.0);
        assert_eq!(sized_unit, original_unit);
        let result = sized_unit.distillation_column.as_mut().unwrap();
        if let Some(height) = result.packed_height_m {
            assert_eq!(estimate.contacting_height_m, height);
            assert_eq!(estimate.actual_trays, None);
        } else {
            let trays = 2 * u32::from(count(&case["internal_stages"]));
            assert_eq!(estimate.actual_trays, Some(trays));
            assert_eq!(estimate.contacting_height_m, f64::from(trays) * 0.6);
        }
        assert_eq!(
            estimate.shell_straight_height_m,
            estimate.contacting_height_m + 2.0
        );
        result.sizing = Some(DistillationSizingResult::Estimated { estimate });
        rig.project.results = Some(sized);
        let saved = rig.project.to_json().unwrap();
        assert_eq!(
            Project::from_json(&saved).unwrap().to_json().unwrap(),
            saved
        );
    }
}

#[test]
fn project_preserves_the_column_solve_with_an_invalid_sizing_basis() {
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    let mut rig = ColumnCase::new(&fixture["cases"][0]);
    let mut baseline = rig.solve().unwrap();
    let mut input: Value = serde_json::from_str(&rig.project.to_json().unwrap()).unwrap();
    let saved_column = input["units"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|unit| unit["kind"] == "distillation_column")
        .unwrap();
    saved_column["spec"]["unit"]["sizing"] = json!({
        "allowable_vapor_velocity_m_s": 1.5,
        "capacity_fraction": 1.01,
        "vapor_area_fraction": 0.9,
        "non_contacting_height_m": 2.0,
        "height_basis": {"kind": "packed"}
    });
    rig.project = Project::from_json(&input.to_string()).unwrap();
    let mut solved = rig.solve().unwrap();
    let unit = solved.units.get_mut(&rig.column).unwrap();
    let result = unit.distillation_column.as_mut().unwrap();
    assert!(matches!(
        result.sizing.take(),
        Some(DistillationSizingResult::InvalidBasis { message }) if message.contains("capacity_fraction")
    ));
    let baseline = baseline.units.get_mut(&rig.column).unwrap();
    baseline.fingerprint = unit.fingerprint;
    assert_eq!(unit, baseline);
}

fn count(value: &Value) -> u16 {
    u16::try_from(value.as_u64().unwrap()).unwrap()
}

struct ColumnCase {
    project: Project,
    column: UnitId,
    products: Vec<StreamId>,
    energy_ports: [StreamId; 2],
}

impl ColumnCase {
    fn new(case: &Value) -> Self {
        let variant = match case["variant"].as_str().unwrap() {
            "PR" => CubicVariantChoice::PengRobinson,
            "PR-BM" => CubicVariantChoice::PengRobinsonBostonMathias,
            other => panic!("unexpected fixture variant {other}"),
        };
        let ids: Vec<_> = case["ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|id| id.as_str().unwrap().to_owned())
            .collect();
        let mut project = Project::new(PackageSelection::zero_interactions(
            variant,
            ids,
            "zero interactions in the independent column references",
        ));
        let fs = &mut project.flowsheet;
        let column = fs.add_unit(UnitKind::DistillationColumn);
        let feeds = case["feeds"].as_array().unwrap();
        let draws = case["draws"].as_array().unwrap();
        let spec = DistillationColumnSpec {
            feeds: u16::try_from(feeds.len()).unwrap(),
            side_draws: u16::try_from(draws.len()).unwrap(),
            feed_stages: feeds.iter().map(|feed| count(&feed["stage"])).collect(),
            liquid_draws: draws
                .iter()
                .map(|draw| LiquidSideDraw {
                    stage: count(&draw["stage"]),
                    molar_flow_mol_s: Some(number(&draw["molar_flow_mol_s"])),
                })
                .collect(),
            internals: match case["packed_height_m"].as_f64() {
                None => ColumnInternals::Trays(count(&case["internal_stages"])),
                Some(height_m) => ColumnInternals::Packed(PackedSectionSpec {
                    packing: None,
                    hetp_m: Some(number(&case["hetp_m"])),
                    basis: PackedSectionBasis::PackedHeight {
                        height_m: Some(height_m),
                        rounding: StageRounding::Nearest,
                    },
                }),
            },
            pressure_pa: Some(number(&case["pressure_Pa"])),
            top: TopSpecification::RefluxRatio(Some(number(&case["reflux_ratio"]))),
            bottom: BottomSpecification::DistillateFraction(Some(number(
                &case["distillate_fraction"],
            ))),
            ..Default::default()
        };
        fs.set_spec(column, UnitSpec::Columns(ColumnSpec::Distillation(spec)));
        for (i, f) in feeds.iter().enumerate() {
            let feed = fs.add_unit(UnitKind::Feed);
            fs.set_spec(
                feed,
                UnitSpec::Feed {
                    temperature_k: Some(number(&f["temperature_K"])),
                    pressure_pa: Some(number(&f["pressure_Pa"])),
                    molar_flow_mol_s: Some(number(&f["molar_flow_mol_s"])),
                },
            );
            project.feeds.insert(
                feed,
                f["z"].as_array().unwrap().iter().map(number).collect(),
            );
            fs.connect(PortRef::new(feed, 0), PortRef::new(column, 4 + i))
                .unwrap();
        }
        let product_ports = [0, 1]
            .into_iter()
            .chain((0..draws.len()).map(|i| 4 + feeds.len() + i));
        let products = product_ports
            .map(|i| {
                let product = fs.add_unit(UnitKind::Product);
                fs.connect(PortRef::new(column, i), PortRef::new(product, 0))
                    .unwrap()
            })
            .collect();
        let sink = fs.add_unit(UnitKind::EnergySink);
        let source = fs.add_unit(UnitKind::EnergySource);
        fs.set_spec(
            source,
            UnitSpec::EnergySource {
                duty: EnergySourceDuty::Calculated,
            },
        );
        let condenser = fs
            .connect(PortRef::new(column, 2), PortRef::new(sink, 0))
            .unwrap();
        let reboiler = fs
            .connect(PortRef::new(source, 0), PortRef::new(column, 3))
            .unwrap();
        Self {
            project,
            column,
            products,
            energy_ports: [condenser, reboiler],
        }
    }

    fn solve(&self) -> Result<ResultSet, SolveFailure> {
        solve_project(
            &self.project,
            &self.project.package.prepare().unwrap(),
            |_| ControlFlow::Continue(()),
            0,
        )
    }
}

#[test]
fn single_feed_trays_and_two_feed_packing_match_independent_mesh_references() {
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let mut rig = ColumnCase::new(case);
        let result = rig
            .solve()
            .unwrap_or_else(|e| panic!("{}: {}", case["id"], e.message));
        let unit = &result.units[&rig.column];
        let column = unit.distillation_column.as_ref().unwrap();
        let compare = |field: &str, actual: f64, expected: f64| {
            let range = &fixture["tolerances"][field];
            let tolerance = number(&range[0]) + number(&range[1]) * expected.abs();
            assert!(
                (actual - expected).abs() <= tolerance,
                "{} {field}: {actual} differs from {expected} by more than {tolerance}",
                case["id"]
            );
        };
        let temperatures = case["stage_temperatures_K"].as_array().unwrap();
        assert_eq!(column.stage_temperatures_k.len(), temperatures.len());
        for (actual, expected) in column.stage_temperatures_k.iter().zip(temperatures) {
            compare("temperature_K", *actual, number(expected));
        }
        for (port, duty, field) in [
            (
                rig.energy_ports[0],
                column.condenser_duty_w,
                "condenser_duty_W",
            ),
            (
                rig.energy_ports[1],
                column.reboiler_duty_w,
                "reboiler_duty_W",
            ),
        ] {
            compare("duty_W", duty, number(&case[field]));
            assert_eq!(result.energy_streams[&port].duty_w, duty);
        }
        assert_eq!(column.packed_height_m, case["packed_height_m"].as_f64());
        assert!(unit.max_scaled_component_residual.unwrap() < 1e-9);
        assert!(unit.scaled_energy_residual.unwrap().abs() < 1e-9);
        for (stream, expected) in rig.products.iter().zip(case["outlets"].as_array().unwrap()) {
            let actual = &result.streams[stream];
            compare(
                "molar_flow_mol_s",
                actual.molar_flow_mol_s,
                number(&expected["molar_flow_mol_s"]),
            );
            let phase = actual.state.as_ref().unwrap();
            assert_eq!(phase.vapor_fraction, Some(0.0));
            for (actual, expected) in phase
                .mole_fractions
                .iter()
                .zip(expected["z"].as_array().unwrap())
            {
                compare("composition", *actual, number(expected));
            }
        }
        rig.project.results = Some(result);
        let saved = rig.project.to_json().unwrap();
        let reopened = Project::from_json(&saved).unwrap();
        assert_eq!(reopened.to_json().unwrap(), saved);
        assert_eq!(
            reopened.flowsheet.unit(rig.column).unwrap().spec,
            rig.project.flowsheet.unit(rig.column).unwrap().spec
        );
    }
}

#[test]
fn ternary_column_closes_with_an_inactive_package_component() {
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    let mut case = fixture["cases"][0].clone();
    case["ids"] = json!(["methane", "nitrogen", "ethane", "propane"]);
    case["feeds"][0]["z"] = json!([0.06, 0.0, 0.39, 0.55]);
    let rig = ColumnCase::new(&case);
    let result = rig.solve().unwrap();
    let unit = &result.units[&rig.column];
    assert!(unit.max_scaled_component_residual.unwrap() < 1e-9);
    assert!(unit.scaled_energy_residual.unwrap().abs() < 1e-9);
    let product = |stream| {
        &result.streams[&stream]
            .state
            .as_ref()
            .unwrap()
            .mole_fractions
    };
    let top = product(rig.products[0]);
    let bottom = product(rig.products[1]);
    assert_eq!((top[1], bottom[1]), (0.0, 0.0));
    assert!(top[0] > 0.06 && bottom[0] < 0.06);
}

/// Deethanizer of the gas-plant benchmark (#276): the PR-BM demonstration
/// components with zero interactions, ten internal stages plus the total
/// condenser and reboiler, feed on stage 6 and D/F 0.15. Nitrogen takes its
/// mole fraction from the propane and is listed last to exercise selection
/// of the composition reference component.
fn deethanizer(
    feed_pressure_pa: f64,
    pressure_pa: f64,
    reflux_ratio: f64,
    nitrogen: f64,
) -> ColumnCase {
    let mut ids = flowsheet_project::DEMONSTRATION_COMPONENTS;
    ids.swap(3, 4);
    let z = [
        0.000_256_291_658_777_531,
        0.075_519_442_497_761_44,
        0.914_979_644_657_080_1 - nitrogen,
        0.009_244_621_186_381_533,
        nitrogen,
    ];
    ColumnCase::new(&json!({
        "variant": "PR-BM",
        "ids": ids,
        "feeds": [{
            "stage": 6,
            "temperature_K": 323.666_245_431_195_4,
            "pressure_Pa": feed_pressure_pa,
            "molar_flow_mol_s": 22.619_797_906_352_296,
            "z": z,
        }],
        "draws": [],
        "internal_stages": 10,
        "pressure_Pa": pressure_pa,
        "reflux_ratio": reflux_ratio,
        "distillate_fraction": 0.15,
    }))
}

/// A component reaching the column only in trace amounts (#276) neither
/// stalls the MESH line search nor makes its Jacobian singular, and its own
/// balance closes to the solve precision rather than to the total flow.
#[test]
fn deethanizer_with_trace_nitrogen_converges() {
    for (feed_pressure, pressure, reflux_ratio) in [(2.0e6, 2.0e6, 2.0), (2.5e6, 2.4e6, 3.0)] {
        let reference = deethanizer(feed_pressure, pressure, reflux_ratio, 0.0)
            .solve()
            .unwrap();
        for nitrogen in [4.286_541_907_158_014_5e-8, 1e-8, 1e-10, 1e-12] {
            let case = format!("{pressure:e} Pa, reflux ratio {reflux_ratio}, N2 {nitrogen:e}");
            let rig = deethanizer(feed_pressure, pressure, reflux_ratio, nitrogen);
            let result = rig
                .solve()
                .unwrap_or_else(|e| panic!("{case}: {}", e.message));
            let unit = &result.units[&rig.column];
            assert!(unit.max_scaled_component_residual.unwrap() < 1e-9);
            assert!(unit.scaled_energy_residual.unwrap().abs() < 1e-9);
            let flow = |stream: StreamId| result.streams[&stream].molar_flow_mol_s;
            let fraction = |stream: StreamId, i: usize| {
                result.streams[&stream]
                    .state
                    .as_ref()
                    .unwrap()
                    .mole_fractions[i]
            };
            let [distillate, bottoms] = [rig.products[0], rig.products[1]];
            // Nitrogen leaves overhead; its own balance closes relatively.
            let feed = 22.619_797_906_352_296 * nitrogen;
            let top = flow(distillate) * fraction(distillate, 4);
            let bottom = flow(bottoms) * fraction(bottoms, 4);
            assert!(
                ((top + bottom) / feed - 1.0).abs() < 1e-9,
                "{case}: {top:e} + {bottom:e} != {feed:e}"
            );
            assert!(top > 0.999 * feed, "{case}: {top:e}");
            // The trace leaves the nitrogen-free profile in place.
            let column = unit.distillation_column.as_ref().unwrap();
            let base = reference.units[&rig.column]
                .distillation_column
                .as_ref()
                .unwrap();
            for (t, t0) in column
                .stage_temperatures_k
                .iter()
                .zip(&base.stage_temperatures_k)
            {
                assert!(
                    (t - t0).abs() < 1e-6 + 1e5 * nitrogen,
                    "{case}: {t} K vs {t0} K"
                );
            }
        }
    }
}

#[test]
fn legacy_column_keeps_its_feed_and_draw_connections() {
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    let rig = ColumnCase::new(&fixture["cases"][1]);
    let mut old: Value = serde_json::from_str(&rig.project.to_json().unwrap()).unwrap();
    let record = old["units"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|u| u["kind"] == "distillation_column")
        .unwrap();
    record["spec"]["unit"] = json!({"kind": "distillation_column", "feeds": 2, "side_draws": 1});
    let reopened = Project::from_json(&old.to_string()).unwrap();
    let fs = &reopened.flowsheet;
    let column = fs.unit(rig.column).unwrap();
    assert_eq!(
        column.ports(),
        rig.project.flowsheet.unit(rig.column).unwrap().ports()
    );
    for stream in rig.project.flowsheet.streams() {
        assert_eq!(fs.stream(stream.id).unwrap(), stream);
    }
    assert!(
        column
            .issues()
            .iter()
            .any(|issue| issue.field == "column pressure")
    );
    assert!(
        column
            .issues()
            .iter()
            .any(|issue| issue.field == "side-draw molar flow")
    );
}

#[test]
fn impossible_draw_or_feed_pressure_fails_at_the_column() {
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    let mut rig = ColumnCase::new(&fixture["cases"][1]);
    let original = rig.project.flowsheet.unit(rig.column).unwrap().spec.clone();
    let UnitSpec::Columns(ColumnSpec::Distillation(mut spec)) = original else {
        unreachable!();
    };
    spec.liquid_draws[0].molar_flow_mol_s = Some(80.0);
    rig.project.flowsheet.set_spec(
        rig.column,
        UnitSpec::Columns(ColumnSpec::Distillation(spec.clone())),
    );
    let error = rig.solve().unwrap_err();
    assert_eq!(error.unit, Some(rig.column));
    assert!(
        error.message.contains("positive bottoms flow"),
        "{}",
        error.message
    );

    spec.liquid_draws[0].molar_flow_mol_s = Some(6.0);
    spec.pressure_pa = Some(2.1e6);
    rig.project.flowsheet.set_spec(
        rig.column,
        UnitSpec::Columns(ColumnSpec::Distillation(spec)),
    );
    let error = rig.solve().unwrap_err();
    assert_eq!(error.unit, Some(rig.column));
    assert!(
        error.message.contains("exceeds feed 2 pressure"),
        "{}",
        error.message
    );
}
