use flowsheet_core::units::ColumnSpec;
use flowsheet_core::units::columns::packing::{
    PackedCalculation, PackedSectionBasis, PackedSectionSpec, RateBasedSpec, StageRounding,
};
use flowsheet_core::units::columns::packing_data::Packing;
use flowsheet_core::units::columns::{
    AbsorberSpec, BottomSpecification, ColumnInternals, ComponentTarget, DistillationColumnSpec,
    TopSpecification,
};
use flowsheet_core::{EnergySourceDuty, PortRef, UnitId, UnitKind, UnitSpec};
use flowsheet_project::{CubicVariantChoice, PackageSelection, Project};

fn project(variant: CubicVariantChoice, components: &[&str]) -> Project {
    Project::new(PackageSelection::zero_interactions(
        variant,
        components.iter().map(|&id| id.into()).collect(),
        "explicit zero-kij approximation for the solver benchmark",
    ))
}

fn feed(project: &mut Project, t: f64, p: f64, flow: f64, z: &[f64]) -> PortRef {
    let id = project.flowsheet.add_unit(UnitKind::Feed);
    assert!(project.flowsheet.set_spec(
        id,
        UnitSpec::Feed {
            temperature_k: Some(t),
            pressure_pa: Some(p),
            molar_flow_mol_s: Some(flow),
        }
    ));
    project.feeds.insert(id, z.to_vec());
    PortRef::new(id, 0)
}

fn connect(project: &mut Project, source: PortRef, unit: UnitId, port: usize) {
    project
        .flowsheet
        .connect(source, PortRef::new(unit, port))
        .unwrap();
}

fn products(project: &mut Project, column: UnitId, ports: [usize; 2]) {
    for port in ports {
        let product = project.flowsheet.add_unit(UnitKind::Product);
        connect(project, PortRef::new(column, port), product, 0);
    }
}

/// Total condenser and reboiler. At six trays inputs match the existing
/// independent purity-boilup-PR-BM reference in specs-v1.json. A longer
/// column keeps the same product specifications and a mid-column feed.
pub fn distillation(trays: u16) -> Project {
    let mut project = project(
        CubicVariantChoice::PengRobinsonBostonMathias,
        &["ethane", "propane"],
    );
    let source = feed(&mut project, 295.0, 2.3e6, 100.0, &[0.45, 0.55]);
    let column = project.flowsheet.add_unit(UnitKind::DistillationColumn);
    assert!(project.flowsheet.set_spec(
        column,
        UnitSpec::Columns(ColumnSpec::Distillation(DistillationColumnSpec {
            internals: ColumnInternals::Trays(trays),
            feed_stages: vec![trays / 2 + 1],
            pressure_pa: Some(2e6),
            top: TopSpecification::DistillatePurity(ComponentTarget {
                component: Some("ethane".into()),
                value: Some(0.95),
            }),
            bottom: BottomSpecification::BoilupRatio(Some(2.0)),
            ..Default::default()
        }))
    ));
    connect(&mut project, source, column, 4);
    products(&mut project, column, [0, 1]);
    let sink = project.flowsheet.add_unit(UnitKind::EnergySink);
    connect(&mut project, PortRef::new(column, 2), sink, 0);
    let heat = project.flowsheet.add_unit(UnitKind::EnergySource);
    assert!(project.flowsheet.set_spec(
        heat,
        UnitSpec::EnergySource {
            duty: EnergySourceDuty::Calculated,
        }
    ));
    connect(&mut project, PortRef::new(heat, 0), column, 3);
    project
}

/// Return 20% of the specified column's distillate to its feed stage.
pub fn distillation_recycle() -> Project {
    let mut project = distillation(6);
    let fs = &mut project.flowsheet;
    let column = fs
        .units()
        .find(|u| u.kind == UnitKind::DistillationColumn)
        .unwrap();
    let UnitSpec::Columns(ColumnSpec::Distillation(mut spec)) = column.spec.clone() else {
        unreachable!("benchmark distillation specifications");
    };
    let column = column.id;
    spec.feeds = 2;
    spec.feed_stages.push(4);
    assert!(fs.set_spec(column, UnitSpec::Columns(ColumnSpec::Distillation(spec))));
    let overhead = fs
        .streams()
        .find(|s| s.from == PortRef::new(column, 0))
        .unwrap()
        .id;
    let overhead = fs.disconnect(overhead).unwrap();
    let splitter = fs.add_unit(UnitKind::Splitter);
    assert!(fs.set_spec(
        splitter,
        UnitSpec::Splitter {
            fraction_to_first: Some(0.2)
        }
    ));
    let recycle = fs.add_unit(UnitKind::RecycleBlock);
    fs.connect(overhead.from, PortRef::new(splitter, 0))
        .unwrap();
    fs.connect(PortRef::new(splitter, 2), overhead.to).unwrap();
    fs.connect(PortRef::new(splitter, 1), PortRef::new(recycle, 0))
        .unwrap();
    fs.connect(PortRef::new(recycle, 1), PortRef::new(column, 5))
        .unwrap();
    project
}

/// The nitrogen/CO2 water wash used by the rate-based limiting-behavior test.
pub fn rate_based() -> Project {
    let mut project = project(
        CubicVariantChoice::PengRobinson,
        &["nitrogen", "carbon-dioxide", "water"],
    );
    let gas = feed(&mut project, 300.0, 3e5, 10.0, &[0.8, 0.2, 0.0]);
    let liquid = feed(&mut project, 288.0, 3.1e5, 200.0, &[0.0, 0.0, 1.0]);
    let column = project.flowsheet.add_unit(UnitKind::Absorber);
    assert!(project.flowsheet.set_spec(
        column,
        UnitSpec::Columns(ColumnSpec::Absorber(AbsorberSpec {
            pressure_pa: Some(3e5),
            internals: ColumnInternals::Packed(PackedSectionSpec {
                packing: None,
                hetp_m: None,
                basis: PackedSectionBasis::PackedHeight {
                    height_m: Some(2.0),
                    rounding: StageRounding::Nearest,
                },
            }),
            calculation: PackedCalculation::RateBased(RateBasedSpec {
                diameter_m: Some(0.8),
                segments: 4,
                packing: Packing::MetalPallRing50,
                critical_surface_tension_n_m: Some(0.075),
                gas_transport_neglected: vec!["water".into()],
                liquid_transport_neglected: vec!["nitrogen".into(), "carbon-dioxide".into()],
                ..Default::default()
            }),
        }))
    ));
    connect(&mut project, gas, column, 0);
    connect(&mut project, liquid, column, 1);
    products(&mut project, column, [2, 3]);
    project
}
