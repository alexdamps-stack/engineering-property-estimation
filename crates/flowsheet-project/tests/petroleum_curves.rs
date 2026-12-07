//! Petroleum fractionator product curves, cut points and gap/overlap specs (#190)
//! against the independent references of `petroleum-curves-v1.json` (Python
//! standard library on the teqp columns of `petroleum-v1.json`); explicit
//! failures; persistence and results saved before the curves.

use std::ops::ControlFlow;

use flowsheet_core::units::ColumnSpec;
use flowsheet_core::units::columns::{
    BottomSpecification, CUT_POINT_TOLERANCE_K, ColumnInternals, ColumnPressureDrop, CurveBasis,
    CutPoint, DistillationCondenser, DrawRate, FractionatorBottom, FractionatorTop, GapOverlap,
    GapProduct, PetroleumFractionatorSpec, SideProduct, TopSpecification,
};
use flowsheet_core::{EnergySourceDuty, PortRef, StreamId, UnitId, UnitKind, UnitSpec};
use flowsheet_project::{
    PackageChoice, PackageSelection, Project, ResultSet, SolveFailure, solve_project,
};
use serde_json::{Value, json};
use thermo_data::PseudoComponentInput;

const COLUMNS: &str = include_str!("../../../validation/columns/petroleum-v1.json");
const CURVES: &str = include_str!("../../../validation/columns/petroleum-curves-v1.json");

fn number(value: &Value) -> f64 {
    value.as_f64().unwrap()
}

fn count(value: &Value) -> u16 {
    u16::try_from(value.as_u64().unwrap()).unwrap()
}

fn numbers(value: &Value) -> Vec<f64> {
    value.as_array().unwrap().iter().map(number).collect()
}

fn columns() -> Value {
    serde_json::from_str(COLUMNS).unwrap()
}

fn curves() -> Value {
    serde_json::from_str(CURVES).unwrap()
}

fn case(id: &str) -> Value {
    columns()["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id)
        .unwrap()
        .clone()
}

fn selection(case: &Value) -> PackageSelection {
    let components = case["components"].as_array().unwrap();
    let database = components
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .filter(|id| !id.starts_with("pseudo:"))
        .map(str::to_owned)
        .collect();
    let pseudo = components
        .iter()
        .filter(|c| c["id"].as_str().unwrap().starts_with("pseudo:"))
        .map(|c| {
            PseudoComponentInput::new(
                c["id"].as_str().unwrap(),
                number(&c["normal_boiling_point_K"]),
                number(&c["specific_gravity"]),
            )
        })
        .collect();
    PackageSelection::with_pseudo_components(
        PackageChoice::PengRobinson,
        database,
        pseudo,
        case["kij"]
            .as_array()
            .unwrap()
            .iter()
            .map(numbers)
            .collect(),
        case["kij_note"].as_str().unwrap(),
    )
}

fn spec_for(case: &Value) -> PetroleumFractionatorSpec {
    let draws = case["draws"].as_array().unwrap();
    PetroleumFractionatorSpec {
        side_draws: u16::try_from(draws.len()).unwrap(),
        include_light_ends: false,
        feeds: 1,
        feed_stages: vec![count(&case["feeds"][0]["stage"])],
        products: draws
            .iter()
            .map(|d| SideProduct {
                stage: count(&d["stage"]),
                rate: match d.get("standard_liquid_volume_flow_m3_s") {
                    Some(v) => DrawRate::StandardLiquidVolume(Some(number(v))),
                    None => DrawRate::Molar(Some(number(&d["molar_flow_mol_s"]))),
                },
            })
            .collect(),
        pump_arounds: Vec::new(),
        side_strippers: Vec::new(),
        sizing: None,
        internals: ColumnInternals::Trays(count(&case["internal_stages"])),
        pressure_pa: Some(number(&case["pressure_Pa"])),
        condenser_pressure_drop_pa: number(&case["condenser_pressure_drop_Pa"]),
        pressure_drop: ColumnPressureDrop::PerStage(number(&case["stage_pressure_drop_Pa"])),
        condenser: match case["condenser"].as_str().unwrap() {
            "total" => DistillationCondenser::Total,
            _ => DistillationCondenser::PartialVapor,
        },
        top: TopSpecification::RefluxRatio(Some(number(&case["top"]["reflux_ratio"]))).into(),
        bottom: if case["steam"].is_null() {
            FractionatorBottom::Reboiler(BottomSpecification::DistillateFraction(Some(number(
                &case["bottom"]["distillate_fraction"],
            ))))
        } else {
            FractionatorBottom::StrippingSteam
        },
    }
}

/// The reference case with its side products specified by the fixture's
/// cut points, starting from `estimates` (mol/s).
fn cut_point_spec(estimates: [Option<f64>; 2]) -> PetroleumFractionatorSpec {
    let fixture = curves();
    let base = &fixture["cut_point_case"];
    let mut spec = spec_for(&case(base["base_case"].as_str().unwrap()));
    for (cut, estimate) in base["cut_points"].as_array().unwrap().iter().zip(estimates) {
        let k = usize::from(count(&cut["side_draw"])) - 1;
        spec.products[k].rate = DrawRate::CutPoint(CutPoint {
            basis: match cut["basis"].as_str().unwrap() {
                "tbp" => CurveBasis::Tbp,
                _ => CurveBasis::AstmD86,
            },
            volume_percent: number(&cut["volume_percent"]),
            temperature_k: Some(number(&cut["temperature_K"])),
            estimate_mol_s: estimate,
        });
    }
    spec
}

struct Rig {
    project: Project,
    column: UnitId,
    products: Vec<StreamId>,
}

impl Rig {
    fn new(case: &Value, spec: PetroleumFractionatorSpec) -> Self {
        let mut project = Project::new(selection(case));
        let fs = &mut project.flowsheet;
        let column = fs.add_unit(UnitKind::PetroleumFractionator);
        fs.set_spec(
            column,
            UnitSpec::Columns(ColumnSpec::PetroleumFractionator(spec.clone())),
        );
        let ports = fs.unit(column).unwrap().ports();
        let index = |label: &str| ports.iter().position(|p| p.label() == label).unwrap();
        let add_feed = |project: &mut Project, inlet: &Value, port: usize| {
            let feed = project.flowsheet.add_unit(UnitKind::Feed);
            project.flowsheet.set_spec(
                feed,
                UnitSpec::Feed {
                    temperature_k: Some(number(&inlet["temperature_K"])),
                    pressure_pa: Some(number(&inlet["pressure_Pa"])),
                    molar_flow_mol_s: Some(number(&inlet["molar_flow_mol_s"])),
                },
            );
            project.feeds.insert(feed, numbers(&inlet["z"]));
            project
                .flowsheet
                .connect(PortRef::new(feed, 0), PortRef::new(column, port))
                .unwrap();
        };
        add_feed(&mut project, &case["feeds"][0], 0);
        if !case["steam"].is_null() {
            add_feed(&mut project, &case["steam"], index("stripping steam"));
        }
        let fs = &mut project.flowsheet;
        let outlets: Vec<usize> = [1, 2]
            .into_iter()
            .chain((1..=spec.side_draws).map(|k| index(&format!("side draw {k}"))))
            .chain(ports.iter().position(|p| p.label() == "liquid distillate"))
            .collect();
        let products = outlets
            .into_iter()
            .map(|i| {
                let product = fs.add_unit(UnitKind::Product);
                fs.connect(PortRef::new(column, i), PortRef::new(product, 0))
                    .unwrap()
            })
            .collect();
        let sink = fs.add_unit(UnitKind::EnergySink);
        fs.connect(PortRef::new(column, 3), PortRef::new(sink, 0))
            .unwrap();
        if !spec.steam() {
            let source = fs.add_unit(UnitKind::EnergySource);
            fs.set_spec(
                source,
                UnitSpec::EnergySource {
                    duty: EnergySourceDuty::Calculated,
                },
            );
            fs.connect(
                PortRef::new(source, 0),
                PortRef::new(column, index("reboiler duty")),
            )
            .unwrap();
        }
        Self {
            project,
            column,
            products,
        }
    }

    fn set(&mut self, spec: PetroleumFractionatorSpec) {
        self.project.flowsheet.set_spec(
            self.column,
            UnitSpec::Columns(ColumnSpec::PetroleumFractionator(spec)),
        );
    }

    fn solve(&self) -> Result<ResultSet, SolveFailure> {
        solve_project(
            &self.project,
            &self.project.package.prepare().unwrap(),
            |_| ControlFlow::Continue(()),
            0,
        )
    }

    fn error(&self) -> String {
        let error = self.solve().unwrap_err();
        assert_eq!(error.unit, Some(self.column), "{}", error.message);
        error.message
    }
}

fn reference_cut(id: &str, product: &str, basis: CurveBasis, volume_percent: f64) -> CutPoint {
    let fixture = curves();
    let curve = fixture["products"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["case"] == id && p["product"] == product)
        .unwrap();
    let field = match basis {
        CurveBasis::Tbp => "tbp_K",
        CurveBasis::AstmD86 => "d86_K",
    };
    let point = curve[field]
        .as_array()
        .unwrap()
        .iter()
        .find(|point| number(&point[0]) == volume_percent)
        .unwrap();
    CutPoint {
        basis,
        volume_percent,
        temperature_k: Some(number(&point[1])),
        estimate_mol_s: None,
    }
}

fn assert_cut(result: &ResultSet, column: UnitId, label: &str, cut: CutPoint) {
    let point = reported_temperature(result, column, label, cut.basis, cut.volume_percent);
    assert!(
        (point - cut.temperature_k.unwrap()).abs() <= CUT_POINT_TOLERANCE_K,
        "{label}: {point} K"
    );
}

fn reported_temperature(
    result: &ResultSet,
    column: UnitId,
    label: &str,
    basis: CurveBasis,
    volume_percent: f64,
) -> f64 {
    let column = result.units[&column].distillation_column.as_ref().unwrap();
    let curve = column
        .product_curves
        .iter()
        .find(|c| c.product == label)
        .unwrap();
    let points = match basis {
        CurveBasis::Tbp => &curve.tbp_k,
        CurveBasis::AstmD86 => &curve.d86_k,
    };
    points.iter().find(|p| p[0] == volume_percent).unwrap()[1]
}

fn assert_reference_column(rig: &Rig, result: &ResultSet, base: &Value) {
    let unit = &result.units[&rig.column];
    assert!(unit.max_scaled_component_residual.unwrap() < 1e-9);
    assert!(unit.scaled_energy_residual.unwrap().abs() < 1e-9);
    let column = unit.distillation_column.as_ref().unwrap();
    let fixture = columns();
    let within = |actual: f64, expected: f64, quantity: &str| {
        let budget = numbers(&fixture["tolerances"][quantity]);
        assert!(
            (actual - expected).abs() <= budget[0] + expected.abs() * budget[1],
            "{quantity}: {actual} vs {expected}"
        );
    };
    within(
        column.reflux_mol_s.unwrap(),
        number(&base["reflux_mol_s"]),
        "molar_flow_mol_s",
    );
    within(
        column.condenser_duty_w.abs(),
        number(&base["condenser_duty_W"]),
        "duty_W",
    );
    within(
        column.reboiler_duty_w,
        number(&base["reboiler_duty_W"]),
        "duty_W",
    );
    for (t, expected) in column
        .stage_temperatures_k
        .iter()
        .zip(numbers(&base["stage_temperatures_K"]))
    {
        within(*t, expected, "temperature_K");
    }
    for (stream, expected) in rig.products.iter().zip(base["outlets"].as_array().unwrap()) {
        let actual = &result.streams[stream];
        within(
            actual.molar_flow_mol_s,
            number(&expected["molar_flow_mol_s"]),
            "molar_flow_mol_s",
        );
        for (x, z) in actual
            .state
            .as_ref()
            .unwrap()
            .mole_fractions
            .iter()
            .zip(numbers(&expected["z"]))
        {
            within(*x, z, "composition");
        }
    }
}

#[test]
fn petroleum_light_end_tbp_is_opt_in_and_round_trips() {
    // Isolate the curve-basis and persistence checks in a short column with
    // two nearby cuts. Adding light ends to the ten-tray, eight-cut fixture
    // can make its MESH Jacobian singular even with the legacy curve basis.
    let crude = case("crude-two-draws-reboiled-PR");
    let base = json!({
        "components": [
            {"id": "ethane"}, {"id": "propane"},
            crude["components"][0], crude["components"][1]
        ],
        "kij": vec![vec![0.0; 4]; 4],
        "kij_note": "Synthetic zero-kij case for testing the curve basis",
        "feeds": [{
            "stage": 2, "temperature_K": 400.0, "pressure_Pa": 750_000.0,
            "molar_flow_mol_s": 100.0, "z": [0.03, 0.06, 0.50, 0.41]
        }],
        "draws": [],
        "internal_stages": 1,
        "pressure_Pa": 750_000.0,
        "condenser_pressure_drop_Pa": 0.0,
        "stage_pressure_drop_Pa": 0.0,
        "condenser": "partial_vapor",
        "top": {"reflux_ratio": 1.2},
        "bottom": {"distillate_fraction": 0.35}
    });
    let mut spec = spec_for(&base);
    let mut rig = Rig::new(&base, spec.clone());
    let legacy = rig.solve().unwrap_or_else(|e| panic!("{}", e.message));

    spec.include_light_ends = true;
    rig.set(spec.clone());
    let result = rig.solve().unwrap_or_else(|e| panic!("{}", e.message));
    let column = result.units[&rig.column]
        .distillation_column
        .as_ref()
        .unwrap();
    let legacy_column = legacy.units[&rig.column]
        .distillation_column
        .as_ref()
        .unwrap();
    let overhead = &column.product_curves[0];
    assert_eq!(overhead.product, "overhead");
    assert!(overhead.light_end_liquid_equivalent);
    assert!(overhead.d86_k.is_empty());
    assert_eq!(overhead.excluded_mole_fraction, 0.0);
    assert!(legacy_column.product_curves[0].excluded_mole_fraction > 0.01);
    assert!(!legacy_column.product_curves[0].d86_k.is_empty());
    assert!(overhead.tbp_k[0][1] < legacy_column.product_curves[0].tbp_k[0][1]);
    assert_eq!(
        column.stage_temperatures_k,
        legacy_column.stage_temperatures_k
    );
    assert_eq!(column.reboiler_duty_w, legacy_column.reboiler_duty_w);

    // The same combined basis is used inside the outer cut-point solver.
    // Start from the reflux flow of the fixed-rate reference column.
    let cut = CutPoint {
        basis: CurveBasis::Tbp,
        volume_percent: 50.0,
        temperature_k: Some(overhead.tbp_k[3][1]),
        estimate_mol_s: column.reflux_mol_s,
    };
    let mut cut_spec = spec.clone();
    cut_spec.top = FractionatorTop::DistillateCutPoint(cut);
    rig.set(cut_spec);
    let cut_result = rig.solve().unwrap_or_else(|e| panic!("{}", e.message));
    assert_cut(&cut_result, rig.column, "overhead", cut);
    rig.set(spec);

    rig.project.results = Some(result);
    let saved = rig.project.to_json().unwrap();
    let reopened = Project::from_json(&saved).unwrap();
    assert_eq!(reopened.to_json().unwrap(), saved);
    let UnitSpec::Columns(ColumnSpec::PetroleumFractionator(spec)) =
        &reopened.flowsheet.unit(rig.column).unwrap().spec
    else {
        panic!("expected a fractionator")
    };
    assert!(spec.include_light_ends);
    assert!(
        reopened.results.unwrap().units[&rig.column]
            .distillation_column
            .as_ref()
            .unwrap()
            .product_curves[0]
            .light_end_liquid_equivalent
    );
}

#[test]
fn petroleum_light_end_tbp_refuses_unqualified_inputs_and_d86() {
    let dry = case("crude-two-draws-reboiled-PR");
    let mut spec = spec_for(&dry);
    spec.include_light_ends = true;
    let mut rig = Rig::new(&dry, spec.clone());
    assert!(rig.error().contains("needs ethane or propane in an inlet"));

    spec.top = FractionatorTop::DistillateCutPoint(reference_cut(
        "crude-two-draws-reboiled-PR",
        "overhead",
        CurveBasis::AstmD86,
        95.0,
    ));
    rig.set(spec);
    let error = rig.solve().unwrap_err().message;
    assert!(
        error.contains("ASTM D86 with the light-end liquid-equivalent curve basis"),
        "{error}"
    );

    let wet = case("crude-steam-stripped-PR");
    let mut spec = spec_for(&wet);
    spec.include_light_ends = true;
    let rig = Rig::new(&wet, spec);
    assert!(
        rig.error()
            .contains("no calibrated liquid-equivalent data for water")
    );
}

#[test]
fn gap_overlaps_recover_the_independent_column_with_an_end_cut() {
    let id = "crude-two-draws-reboiled-PR";
    let base = case(id);
    let mut spec = spec_for(&base);
    // Store the deeper product first, to distinguish stage order from port order.
    spec.products.swap(0, 1);
    let mut reference = base.clone();
    reference["outlets"].as_array_mut().unwrap().swap(2, 3);
    let bottom = reference_cut(id, "bottoms", CurveBasis::AstmD86, 50.0);
    spec.bottom = FractionatorBottom::ReboilerCutPoint(CutPoint {
        estimate_mol_s: Some(39.5),
        ..bottom
    });
    // Targets read from independently generated fixture curves at the reference
    // products' pseudo-component compositions.
    let targets = [
        (
            "side draw 1",
            "side draw 2",
            CurveBasis::AstmD86,
            GapProduct::SideDraw(2),
            15.2,
        ),
        (
            "overhead",
            "side draw 1",
            CurveBasis::Tbp,
            GapProduct::Distillate,
            14.8,
        ),
    ];
    let mut differences = Vec::new();
    for (draw, (lighter, heavier, basis, other_product, estimate)) in
        targets.into_iter().enumerate()
    {
        let difference = reference_cut(id, heavier, basis, 5.0)
            .temperature_k
            .unwrap()
            - reference_cut(id, lighter, basis, 95.0)
                .temperature_k
                .unwrap();
        assert!(difference < 0.0);
        differences.push(difference);
        spec.products[draw].rate = DrawRate::GapOverlap(GapOverlap {
            basis,
            other_product,
            difference_k: Some(difference),
            estimate_mol_s: Some(estimate),
        });
    }
    let mut rig = Rig::new(&base, spec);
    let result = rig.solve().unwrap_or_else(|e| panic!("{}", e.message));
    assert_reference_column(&rig, &result, &reference);
    assert_cut(&result, rig.column, "bottoms", bottom);
    for ((lighter, heavier, basis), expected) in [
        ("side draw 2", "side draw 1", CurveBasis::AstmD86),
        ("overhead", "side draw 2", CurveBasis::Tbp),
    ]
    .into_iter()
    .zip(&differences)
    {
        let temperature =
            |label, percent| reported_temperature(&result, rig.column, label, basis, percent);
        let actual = temperature(heavier, 5.0) - temperature(lighter, 95.0);
        assert!(
            (actual - expected).abs() <= CUT_POINT_TOLERANCE_K,
            "{actual} vs {expected}"
        );
    }

    rig.project.results = Some(result);
    let saved = rig.project.to_json().unwrap();
    let reopened = Project::from_json(&saved).unwrap();
    assert_eq!(reopened.to_json().unwrap(), saved);
    let value: Value = serde_json::from_str(&saved).unwrap();
    let record = value["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["kind"] == "petroleum_fractionator")
        .unwrap();
    assert_eq!(
        record["spec"]["unit"]["products"][0]["rate"],
        json!({"gap_overlap": {
            "basis": "astm_d86", "other_product": {"side_draw": 2},
            "difference_k": differences[0], "estimate_mol_s": 15.2,
        }})
    );
}

#[test]
fn invalid_gap_overlap_specifications_fail_explicitly() {
    let base = case("crude-two-draws-reboiled-PR");
    let mut spec = spec_for(&base);
    let valid = GapOverlap {
        difference_k: Some(-20.0),
        ..GapOverlap::default()
    };
    let mut rig = Rig::new(&base, spec.clone());
    for (gap, field) in [
        (
            GapOverlap {
                other_product: GapProduct::SideDraw(1),
                ..valid
            },
            "comparison product",
        ),
        (
            GapOverlap {
                other_product: GapProduct::SideDraw(3),
                ..valid
            },
            "comparison product",
        ),
        (
            GapOverlap {
                difference_k: None,
                ..valid
            },
            "temperature difference",
        ),
        (
            GapOverlap {
                difference_k: Some(f64::INFINITY),
                ..valid
            },
            "temperature difference",
        ),
        (
            GapOverlap {
                estimate_mol_s: Some(0.0),
                ..valid
            },
            "flow estimate",
        ),
    ] {
        spec.products[0].rate = DrawRate::GapOverlap(gap);
        rig.set(spec.clone());
        let message = rig.solve().unwrap_err().message;
        assert!(
            message.contains(&format!("side-product gap/overlap {field}")),
            "{message}"
        );
    }

    spec.products[0].rate = DrawRate::GapOverlap(GapOverlap {
        other_product: GapProduct::SideDraw(2),
        ..valid
    });
    spec.products[1].rate = DrawRate::GapOverlap(GapOverlap {
        other_product: GapProduct::SideDraw(1),
        ..valid
    });
    rig.set(spec.clone());
    let message = rig.solve().unwrap_err().message;
    assert!(
        message.contains("side-product gap/overlap comparison product")
            && message.contains("duplicate"),
        "{message}"
    );

    spec.products[0].rate = DrawRate::Molar(Some(15.0));
    spec.products[1].rate = DrawRate::GapOverlap(GapOverlap {
        other_product: GapProduct::Bottoms,
        difference_k: Some(300.0),
        ..valid
    });
    rig.set(spec);
    let message = rig.error();
    assert!(
        message.contains("side draw 2 to bottoms TBP gap/overlap target 300")
            && message.contains("is not attainable"),
        "{message}"
    );
}

#[test]
fn end_and_side_cut_points_recover_the_independent_reboiled_column() {
    let id = "crude-two-draws-reboiled-PR";
    let base = case(id);
    let top = CutPoint {
        estimate_mol_s: Some(56.0),
        ..reference_cut(id, "overhead", CurveBasis::Tbp, 95.0)
    };
    let bottom = reference_cut(id, "bottoms", CurveBasis::AstmD86, 50.0);
    let side = reference_cut(id, "side draw 1", CurveBasis::Tbp, 95.0);
    let mut spec = spec_for(&base);
    spec.top = FractionatorTop::DistillateCutPoint(top);
    spec.bottom = FractionatorBottom::ReboilerCutPoint(bottom);
    spec.products[0].rate = DrawRate::CutPoint(side);
    let mut rig = Rig::new(&base, spec.clone());
    let result = rig.solve().unwrap_or_else(|e| panic!("{}", e.message));
    for (label, cut) in [
        ("overhead", top),
        ("bottoms", bottom),
        ("side draw 1", side),
    ] {
        assert_cut(&result, rig.column, label, cut);
    }
    assert_reference_column(&rig, &result, &base);

    rig.project.results = Some(result);
    let saved = rig.project.to_json().unwrap();
    let reopened = Project::from_json(&saved).unwrap();
    assert_eq!(reopened.to_json().unwrap(), saved);
    assert_eq!(
        reopened.flowsheet.unit(rig.column).unwrap().spec,
        UnitSpec::Columns(ColumnSpec::PetroleumFractionator(spec))
    );
    let value: Value = serde_json::from_str(&saved).unwrap();
    let record = &value["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["kind"] == "petroleum_fractionator")
        .unwrap()["spec"]["unit"];
    assert_eq!(
        record["distillate_cut_point"],
        json!({"basis":"tbp", "volume_percent":95.0,
        "temperature_k": top.temperature_k, "estimate_mol_s":56.0})
    );
    assert_eq!(
        record["bottoms_cut_point"],
        json!({"basis":"astm_d86", "volume_percent":50.0,
        "temperature_k": bottom.temperature_k})
    );
}

#[test]
fn bottoms_cut_at_fixed_distillate_rate_recovers_reference_by_varying_reflux() {
    let id = "crude-two-draws-reboiled-PR";
    let base = case(id);
    let bottom = CutPoint {
        estimate_mol_s: Some(65.0),
        ..reference_cut(id, "bottoms", CurveBasis::Tbp, 50.0)
    };
    let mut spec = spec_for(&base);
    spec.top = TopSpecification::DistillateRate(Some(number(&base["distillate_mol_s"]))).into();
    spec.bottom = FractionatorBottom::ReboilerCutPoint(bottom);
    let rig = Rig::new(&base, spec);
    let result = rig.solve().unwrap_or_else(|e| panic!("{}", e.message));
    assert_cut(&result, rig.column, "bottoms", bottom);
    assert_reference_column(&rig, &result, &base);
}

#[test]
fn distillate_cut_on_a_steam_bottom_recovers_the_independent_partial_column() {
    let id = "crude-steam-stripped-PR";
    let base = case(id);
    let top = reference_cut(id, "overhead", CurveBasis::AstmD86, 95.0);
    let mut spec = spec_for(&base);
    spec.top = FractionatorTop::DistillateCutPoint(top);
    let rig = Rig::new(&base, spec);
    let result = rig.solve().unwrap_or_else(|e| panic!("{}", e.message));
    assert_cut(&result, rig.column, "overhead", top);
    assert_reference_column(&rig, &result, &base);
}

#[test]
fn split_distillate_curve_specs_use_both_outlets_at_a_fixed_liquid_rate() {
    let base = case("crude-volume-draws-partial-pressure-drop-PR");
    let mut spec = spec_for(&base);
    spec.condenser = DistillationCondenser::PartialVaporLiquid {
        liquid_distillate_mol_s: Some(5.0),
    };
    let mut rig = Rig::new(&base, spec.clone());
    let reference = rig.solve().unwrap_or_else(|e| panic!("{}", e.message));
    let vapor = &reference.streams[&rig.products[0]];
    let liquid = &reference.streams[rig.products.last().unwrap()];
    let product_moles = |i: usize| {
        vapor.molar_flow_mol_s * vapor.state.as_ref().unwrap().mole_fractions[i]
            + liquid.molar_flow_mol_s * liquid.state.as_ref().unwrap().mole_fractions[i]
    };
    // Independent TBP interpolation for the equal-width cuts in this assay.
    // Fill whole intervals and then the needed share of the last one.
    let components = base["components"].as_array().unwrap();
    let volumes: Vec<_> = components
        .iter()
        .enumerate()
        .map(|(i, c)| product_moles(i) * number(&c["standard_liquid_volume_m3_per_mol"]))
        .collect();
    let tb0 = number(&components[0]["normal_boiling_point_K"]);
    let width = number(&components[1]["normal_boiling_point_K"]) - tb0;
    let tbp = |fraction: f64| {
        let target = fraction * volumes.iter().sum::<f64>();
        let (i, upper_volume) = volumes
            .iter()
            .scan(0.0, |sum, v| {
                *sum += v;
                Some(*sum)
            })
            .enumerate()
            .find(|(_, upper)| *upper >= target)
            .unwrap();
        tb0 + width * (i as f64 + 0.5 - (upper_volume - target) / volumes[i])
    };
    let target = tbp(0.5);
    let gap_target =
        reported_temperature(&reference, rig.column, "side draw 2", CurveBasis::Tbp, 5.0)
            - tbp(0.95);
    let top = CutPoint {
        basis: CurveBasis::Tbp,
        volume_percent: 50.0,
        temperature_k: Some(target),
        estimate_mol_s: Some(70.0),
    };
    spec.top = FractionatorTop::DistillateCutPoint(top);
    rig.set(spec.clone());
    let result = rig.solve().unwrap_or_else(|e| panic!("{}", e.message));
    assert_cut(&result, rig.column, "total distillate", top);
    let column = result.units[&rig.column]
        .distillation_column
        .as_ref()
        .unwrap();
    for label in ["overhead", "liquid distillate"] {
        let curve = column
            .product_curves
            .iter()
            .find(|c| c.product == label)
            .unwrap();
        let median = curve.tbp_k.iter().find(|point| point[0] == 50.0).unwrap()[1];
        assert!(
            (median - target).abs() > 0.1,
            "{label}: {median} K vs {target} K"
        );
    }
    assert!((column.reflux_mol_s.unwrap() - 75.0).abs() < 2e-5);
    assert!((result.streams[&rig.products[0]].molar_flow_mol_s - 20.0).abs() < 1e-10);
    assert!((result.streams[rig.products.last().unwrap()].molar_flow_mol_s - 5.0).abs() < 1e-10);

    // Exercise the combined reporting path when the gap is the only spec that
    // uses total distillate. Keep the two volume-specified side products.
    spec.top = spec_for(&base).top;
    spec.products[1].rate = DrawRate::GapOverlap(GapOverlap {
        difference_k: Some(gap_target),
        estimate_mol_s: Some(10.0),
        ..GapOverlap::default()
    });
    rig.set(spec);
    let result = rig.solve().unwrap_or_else(|e| panic!("{}", e.message));
    let temperature =
        |label, percent| reported_temperature(&result, rig.column, label, CurveBasis::Tbp, percent);
    let actual = temperature("side draw 2", 5.0) - temperature("total distillate", 95.0);
    assert!((actual - gap_target).abs() <= CUT_POINT_TOLERANCE_K);
}

#[test]
fn invalid_and_overspecified_end_cuts_are_rejected() {
    let id = "crude-two-draws-reboiled-PR";
    let base = case(id);
    let mut spec = spec_for(&base);
    spec.top = FractionatorTop::DistillateCutPoint(CutPoint {
        basis: CurveBasis::AstmD86,
        volume_percent: 96.0,
        ..CutPoint::default()
    });
    spec.bottom = FractionatorBottom::ReboilerCutPoint(CutPoint {
        temperature_k: Some(450.0),
        estimate_mol_s: Some(-1.0),
        ..CutPoint::default()
    });
    let mut rig = Rig::new(&base, spec.clone());
    let issues = rig.project.flowsheet.unit(rig.column).unwrap().issues();
    let fields: Vec<_> = issues.iter().map(|i| i.field).collect();
    assert_eq!(
        fields,
        [
            "distillate cut-point volume percent",
            "distillate cut-point temperature",
            "bottoms cut-point flow estimate"
        ]
    );

    spec.top = FractionatorTop::DistillateCutPoint(CutPoint {
        temperature_k: Some(600.0),
        ..CutPoint::default()
    });
    spec.bottom =
        FractionatorBottom::ReboilerCutPoint(reference_cut(id, "bottoms", CurveBasis::Tbp, 50.0));
    rig.set(spec);
    let message = rig.error();
    assert!(
        message.contains("distillate cut point") && message.contains("is not attainable"),
        "{message}"
    );

    let json: Value = serde_json::from_str(&rig.project.to_json().unwrap()).unwrap();
    for (field, extra, expected) in [
        (
            "reflux_ratio",
            json!(2.0),
            "both a distillate cut point and another top specification",
        ),
        (
            "top_specification",
            json!({"distillate_rate_mol_s": 30.0}),
            "both a distillate cut point and another top specification",
        ),
        (
            "distillate_fraction",
            json!(0.3),
            "both a bottoms cut point and another reboiler specification",
        ),
        (
            "bottom_specification",
            json!({"bottoms_rate_mol_s": 40.0}),
            "both a bottoms cut point and another reboiler specification",
        ),
        (
            "stripping_steam",
            json!(true),
            "both stripping steam and a reboiler specification",
        ),
    ] {
        let mut overspecified = json.clone();
        let record = overspecified["units"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|u| u["kind"] == "petroleum_fractionator")
            .unwrap();
        record["spec"]["unit"][field] = extra;
        let message = Project::from_json(&overspecified.to_string())
            .unwrap_err()
            .to_string();
        assert!(message.contains(expected), "{message}");
    }
}

#[test]
fn reported_product_curves_match_the_references() {
    let fixture = curves();
    for id in ["crude-two-draws-reboiled-PR", "crude-steam-stripped-PR"] {
        let case = case(id);
        let rig = Rig::new(&case, spec_for(&case));
        let result = rig
            .solve()
            .unwrap_or_else(|e| panic!("{id}: {}", e.message));
        let unit = &result.units[&rig.column];
        assert!(unit.warnings.is_empty(), "{id}: {:?}", unit.warnings);
        let curves = &unit.distillation_column.as_ref().unwrap().product_curves;
        let expected: Vec<&Value> = fixture["products"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["case"] == id)
            .collect();
        assert_eq!(curves.len(), expected.len(), "{id}");
        for (actual, expected) in curves.iter().zip(expected) {
            assert_eq!(actual.product, expected["product"].as_str().unwrap());
            assert!(
                (actual.excluded_mole_fraction - number(&expected["excluded_mole_fraction"])).abs()
                    <= number(&expected["excluded_budget"]),
                "{id} {}",
                actual.product
            );
            for (points, reference, budget) in [
                (&actual.tbp_k, "tbp_K", "tbp_budget_K"),
                (&actual.d86_k, "d86_K", "d86_budget_K"),
            ] {
                for ((p, r), b) in points
                    .iter()
                    .zip(expected[reference].as_array().unwrap())
                    .zip(numbers(&expected[budget]))
                {
                    assert_eq!(p[0], number(&r[0]));
                    assert!(
                        (p[1] - number(&r[1])).abs() <= b,
                        "{id} {} {reference} {}: {} vs {} (budget {b})",
                        actual.product,
                        p[0],
                        p[1],
                        r[1]
                    );
                }
            }
        }
    }
}

#[test]
fn cut_point_products_reproduce_the_reference_column() {
    let fixture = curves();
    let cut_case = &fixture["cut_point_case"];
    let base = case(cut_case["base_case"].as_str().unwrap());
    let range = |field: &str| number(&columns()["tolerances"][field][0]);
    let mut rig = Rig::new(&base, cut_point_spec([None, None]));
    let result = rig.solve().unwrap_or_else(|e| panic!("{}", e.message));
    let unit = &result.units[&rig.column];
    assert!(unit.warnings.is_empty(), "{:?}", unit.warnings);
    assert!(unit.max_scaled_component_residual.unwrap() < 1e-9);
    assert!(unit.scaled_energy_residual.unwrap().abs() < 1e-9);
    let column = unit.distillation_column.as_ref().unwrap();
    for (actual, expected) in column
        .stage_temperatures_k
        .iter()
        .zip(numbers(&base["stage_temperatures_K"]))
    {
        assert!((actual - expected).abs() <= range("temperature_K"));
    }
    for (stream, expected) in rig.products.iter().zip(base["outlets"].as_array().unwrap()) {
        let actual = &result.streams[stream];
        let flow = number(&expected["molar_flow_mol_s"]);
        assert!(
            (actual.molar_flow_mol_s - flow).abs() <= range("molar_flow_mol_s"),
            "{} vs {flow}",
            actual.molar_flow_mol_s
        );
        let state = actual.state.as_ref().unwrap();
        for (x, z) in state.mole_fractions.iter().zip(numbers(&expected["z"])) {
            assert!((x - z).abs() <= range("composition"));
        }
    }
    // The reported curves meet the cut points.
    for cut in cut_case["cut_points"].as_array().unwrap() {
        let label = format!("side draw {}", cut["side_draw"]);
        let curve = column
            .product_curves
            .iter()
            .find(|c| c.product == label)
            .unwrap();
        let points = if cut["basis"] == "tbp" {
            &curve.tbp_k
        } else {
            &curve.d86_k
        };
        let point = points
            .iter()
            .find(|p| p[0] == number(&cut["volume_percent"]))
            .unwrap();
        assert!((point[1] - number(&cut["temperature_K"])).abs() <= CUT_POINT_TOLERANCE_K);
    }

    // Saved with its results, the project reloads unchanged.
    rig.project.results = Some(result);
    let saved = rig.project.to_json().unwrap();
    let reopened = Project::from_json(&saved).unwrap();
    assert_eq!(reopened.to_json().unwrap(), saved);
    let value: Value = serde_json::from_str(&saved).unwrap();
    let record = value["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["kind"] == "petroleum_fractionator")
        .unwrap()["spec"]["unit"]
        .clone();
    assert_eq!(
        record["products"][0]["rate"],
        json!({"cut_point": {
            "basis": "tbp",
            "volume_percent": 95.0,
            "temperature_k": number(&cut_case["cut_points"][0]["temperature_K"]),
        }})
    );
    assert_eq!(
        record["products"][1]["rate"]["cut_point"]["basis"],
        "astm_d86"
    );

    // Results saved before the curves existed load without them.
    let mut legacy = value.clone();
    let units = legacy["results"]["units"].as_object_mut().unwrap();
    let mut removed = false;
    for (_, u) in units.iter_mut() {
        if let Some(c) = u
            .get_mut("distillation_column")
            .and_then(Value::as_object_mut)
        {
            removed |= c.remove("product_curves").is_some();
        }
    }
    assert!(removed);
    let loaded = Project::from_json(&serde_json::to_string(&legacy).unwrap()).unwrap();
    let estimate = loaded.results.as_ref().unwrap().units[&rig.column]
        .distillation_column
        .as_ref()
        .unwrap();
    assert!(estimate.product_curves.is_empty());
}

#[test]
fn unattainable_or_invalid_cut_points_fail_explicitly() {
    let base = case("crude-two-draws-reboiled-PR");
    let mut rig = Rig::new(&base, spec_for(&base));
    let molar = spec_for(&base);
    let cut = |basis, volume_percent, temperature_k: Option<f64>| {
        DrawRate::CutPoint(CutPoint {
            basis,
            volume_percent,
            temperature_k,
            estimate_mol_s: Some(15.0),
        })
    };

    // Outside the pseudo-components' TBP range.
    let mut spec = molar.clone();
    spec.products[0].rate = cut(CurveBasis::Tbp, 50.0, Some(600.0));
    rig.set(spec);
    let message = rig.error();
    assert!(
        message.contains("is not attainable") && message.contains("TBP curve spans"),
        "{message}"
    );

    // Inside the range but heavier than a side product above the feed can
    // be: the draw grows until the column leaves no bottoms.
    let mut spec = molar.clone();
    spec.products[1].rate = cut(CurveBasis::Tbp, 50.0, Some(530.0));
    rig.set(spec);
    let message = rig.error();
    assert!(
        message.contains("cut-point specification could not be met"),
        "{message}"
    );

    // Specification issues: D86 above 95 vol% and a missing temperature.
    let mut spec = molar.clone();
    spec.products[0].rate = cut(CurveBasis::AstmD86, 97.0, None);
    rig.set(spec);
    let fields: Vec<_> = rig
        .project
        .flowsheet
        .unit(rig.column)
        .unwrap()
        .issues()
        .iter()
        .map(|i| i.field)
        .collect();
    assert_eq!(
        fields,
        [
            "side-product cut-point volume percent",
            "side-product cut-point temperature"
        ]
    );
}
