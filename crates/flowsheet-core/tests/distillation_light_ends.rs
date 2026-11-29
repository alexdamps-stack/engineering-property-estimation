//! Light-ends distillation (#275): a demethanizer with a partial vapor
//! condenser. The vapor in equilibrium with the feed at its bubble point is
//! mostly methane; treated as a liquid it is near-critical or boils below
//! the 200 K package interval, so the column cannot start from its bubble
//! point. The converged column lies inside the domain.
//!
//! The feeds are the demethanizer feeds of the gas-plant benchmark (#251) on
//! its first recycle pass (flash-drum liquid at 2.8 MPa after the feed
//! heater, recycles at zero flow) at two heater temperatures, rounded to
//! four decimals. PR-BM with the explicit synthetic zero-kij
//! approximation of the A8 demonstration for this numerical regression.
#[path = "../examples/support/mod.rs"]
mod support;

use flowsheet_core::units::ColumnSpec;
use flowsheet_core::units::columns::{
    BottomSpecification, ColumnInternals, DistillationColumnSpec, DistillationCondenser,
    TopSpecification,
};
use flowsheet_core::*;
use property_packages::{CubicPackage, FlowsheetPackage, SaturationKind};
use thermo_models::CubicVariant;

const PRESSURE_PA: f64 = 2.8e6;
const DISTILLATE_FRACTION: f64 = 0.35;

fn package() -> CubicPackage {
    support::demonstration(CubicVariant::PengRobinsonBostonMathias, 1.0).1
}

/// The bubble point of the feed's incipient vapor at the column pressure,
/// the condenser start before #275, fails with `expected`.
fn incipient_vapor_has_no_bubble_point(
    package: &dyn FlowsheetPackage,
    z: &[f64],
    first_tray_pressure_pa: f64,
    expected: &str,
) {
    let feed = package
        .saturation_temperature(z, first_tray_pressure_pa, SaturationKind::Bubble)
        .unwrap();
    let e = package
        .saturation_temperature(&feed.vapor_composition, PRESSURE_PA, SaturationKind::Bubble)
        .unwrap_err()
        .to_string();
    assert!(e.contains(expected), "{e}");
}

/// Feed → demethanizer (6 trays, partial vapor condenser, reflux ratio 0.8,
/// D/F 0.35) with distillate, bottoms and both duties connected.
fn demethanizer(
    package: &CubicPackage,
    z: &[f64],
    feed_k: f64,
    flow: f64,
    condenser_pressure_drop_pa: f64,
) -> (Calculation, UnitId, [StreamId; 2]) {
    let mut fs = Flowsheet::new();
    let source = fs.add_unit(UnitKind::Feed);
    let column = fs.add_unit(UnitKind::DistillationColumn);
    assert!(fs.set_spec(
        source,
        UnitSpec::Feed {
            temperature_k: Some(feed_k),
            pressure_pa: Some(PRESSURE_PA + condenser_pressure_drop_pa),
            molar_flow_mol_s: Some(flow),
        }
    ));
    fs.try_set_spec(
        column,
        UnitSpec::Columns(ColumnSpec::Distillation(DistillationColumnSpec {
            internals: ColumnInternals::Trays(6),
            feed_stages: vec![3],
            pressure_pa: Some(PRESSURE_PA),
            condenser_pressure_drop_pa,
            condenser: DistillationCondenser::PartialVapor,
            top: TopSpecification::RefluxRatio(Some(0.8)),
            bottom: BottomSpecification::DistillateFraction(Some(DISTILLATE_FRACTION)),
            ..Default::default()
        })),
    )
    .unwrap();
    fs.connect(PortRef::new(source, 0), PortRef::new(column, 4))
        .unwrap();
    let products = [0, 1].map(|port| {
        let product = fs.add_unit(UnitKind::Product);
        fs.connect(PortRef::new(column, port), PortRef::new(product, 0))
            .unwrap()
    });
    let sink = fs.add_unit(UnitKind::EnergySink);
    fs.connect(PortRef::new(column, 2), PortRef::new(sink, 0))
        .unwrap();
    let heat = fs.add_unit(UnitKind::EnergySource);
    assert!(fs.set_spec(
        heat,
        UnitSpec::EnergySource {
            duty: EnergySourceDuty::Calculated
        }
    ));
    fs.connect(PortRef::new(heat, 0), PortRef::new(column, 3))
        .unwrap();
    let feeds: FeedCompositions = [(source, support::composition(z))].into();
    let calc = fs
        .solve(package, &feeds)
        .unwrap_or_else(|e| panic!("{}", e.message));
    (calc, column, products)
}

fn check_demethanizer(
    z: &[f64],
    feed_k: f64,
    flow: f64,
    condenser_pressure_drop_pa: f64,
    expected_seed_failure: &str,
) {
    let cubic = package();
    let package: &dyn FlowsheetPackage = &cubic;
    let tray_pressure_pa = PRESSURE_PA + condenser_pressure_drop_pa;
    incipient_vapor_has_no_bubble_point(package, z, tray_pressure_pa, expected_seed_failure);
    let (calc, column, [top, bottom]) =
        demethanizer(&cubic, z, feed_k, flow, condenser_pressure_drop_pa);

    let balance = calc.units[&column].balance.as_ref().unwrap();
    assert!(balance.max_scaled_component_residual <= 1e-8, "{balance:?}");
    assert!(balance.scaled_energy_residual.abs() <= 2e-9, "{balance:?}");

    // Temperatures rise from the condenser to the reboiler inside the
    // package interval.
    let temperatures = &calc.units[&column]
        .distillation_column
        .as_ref()
        .unwrap()
        .stage_temperatures_k;
    assert_eq!(temperatures.len(), 8);
    assert!(
        temperatures.windows(2).all(|t| t[0] < t[1]),
        "{temperatures:?}"
    );
    assert!(temperatures[0] > 200.0 && temperatures[7] < 400.0);
    assert!(feed_k < temperatures[7]);

    // A methane-rich vapor distillate at the specified rate and a bottoms
    // product stripped of methane.
    let (top, bottom) = (&calc.streams[&top], &calc.streams[&bottom]);
    assert!((top.molar_flow_mol_s - DISTILLATE_FRACTION * flow).abs() <= 1e-9 * flow);
    let (top, bottom) = (top.state.as_ref().unwrap(), bottom.state.as_ref().unwrap());
    assert_eq!(top.vapor_fraction(), Some(1.0));
    assert_eq!(bottom.vapor_fraction(), Some(0.0));
    assert!(
        top.mole_fractions[0] > 2.0 * z[0],
        "{:?}",
        top.mole_fractions
    );
    assert!(
        bottom.mole_fractions[0] < 0.5 * z[0],
        "{:?}",
        bottom.mole_fractions
    );

    // The vapor distillate leaves at its dew point and the bottoms at their
    // bubble point under the package, at the converged end temperatures.
    let dew = package
        .saturation_temperature(&top.mole_fractions, PRESSURE_PA, SaturationKind::Dew)
        .unwrap();
    assert!((dew.temperature_k - temperatures[0]).abs() < 1e-6);
    let bubble = package
        .saturation_temperature(
            &bottom.mole_fractions,
            tray_pressure_pa,
            SaturationKind::Bubble,
        )
        .unwrap();
    assert!((bubble.temperature_k - temperatures[7]).abs() < 1e-6);
}

#[test]
fn demethanizer_starts_without_a_near_critical_condenser_bubble_point() {
    // Benchmark feed heater at 245 K.
    check_demethanizer(
        &[0.2124, 0.2217, 0.4880, 0.0, 0.0779],
        245.0,
        120.0,
        0.0,
        "near-critical",
    );
}

#[test]
fn demethanizer_starts_when_the_condenser_bubble_point_has_no_boundary() {
    // Benchmark feed heater at 270 K.
    check_demethanizer(
        &[0.1375, 0.2019, 0.5958, 0.0, 0.0648],
        270.0,
        80.0,
        0.0,
        "no verified boundary",
    );
}

#[test]
fn demethanizer_starts_with_a_condenser_pressure_drop() {
    check_demethanizer(
        &[0.1375, 0.2019, 0.5958, 0.0, 0.0648],
        270.0,
        80.0,
        1_000.0,
        "no verified boundary",
    );
}
