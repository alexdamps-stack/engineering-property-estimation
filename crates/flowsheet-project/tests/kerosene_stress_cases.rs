//! Kerosene finishing, pipeline dispatch and receiving-terminal inventory.

use std::{ops::ControlFlow, path::Path};

use flowsheet_core::{UnitId, UnitSpec};
use flowsheet_project::{
    Currency, PreparedPackage, Project, ResultSet, StreamResult, solve_project,
};

const HYDROGEN: usize = 0;
const OLEFIN: usize = 1;
const PARAFFIN: usize = 2;
const CAMPAIGN_MIN: f64 = 480.0;
const LIQUID_DENSITY_KG_M3: f64 = 790.0;
const SLOP_HEADROOM_M3: f64 = 40.0;
const ON_SPEC_OLEFIN: f64 = 0.00005;

struct Mode {
    name: &'static str,
    off_spec_share: f64,
    conversion: f64,
    nominal_olefin: f64,
    nominal_cut_min: f64,
}

fn stream<'a>(project: &Project, result: &'a ResultSet, name: &str) -> &'a StreamResult {
    let edge = project
        .flowsheet
        .streams()
        .find(|s| s.name == name)
        .unwrap();
    &result.streams[&edge.id]
}

fn component_flow(stream: &StreamResult, component: usize) -> f64 {
    stream.molar_flow_mol_s * stream.state.as_ref().unwrap().mole_fractions[component]
}

fn olefin_mass_fraction(stream: &StreamResult, olefin_molar_mass: f64) -> f64 {
    component_flow(stream, OLEFIN) * olefin_molar_mass / stream.mass_flow_kg_s
}

fn set_feed(project: &mut Project, id: u64, rate: f64, composition: Vec<f64>) {
    let id = UnitId(id);
    let UnitSpec::Feed {
        temperature_k,
        pressure_pa,
        ..
    } = project.flowsheet.unit(id).unwrap().spec
    else {
        panic!("unit {id:?} should be a feed");
    };
    assert!(project.flowsheet.set_spec(
        id,
        UnitSpec::Feed {
            molar_flow_mol_s: Some(rate),
            temperature_k,
            pressure_pa,
        },
    ));
    project.feeds.insert(id, composition);
}

fn set_stress_point(
    project: &mut Project,
    mode: &Mode,
    throughput_t_h: f64,
    olefin: f64,
    cut_min: f64,
    molar_mass: &[f64],
) {
    let fresh_oil_kg_s = throughput_t_h / 3.6;
    for (id, share, grade) in [
        (1, mode.off_spec_share, olefin),
        (11, 1.0 - mode.off_spec_share, ON_SPEC_OLEFIN),
    ] {
        let olefin_mol_per_kg = grade / molar_mass[OLEFIN];
        let paraffin_mol_per_kg = (1.0 - grade) / molar_mass[PARAFFIN];
        let mol_per_kg = olefin_mol_per_kg + paraffin_mol_per_kg;
        set_feed(
            project,
            id,
            fresh_oil_kg_s * share * mol_per_kg,
            vec![
                0.0,
                olefin_mol_per_kg / mol_per_kg,
                paraffin_mol_per_kg / mol_per_kg,
            ],
        );
    }
    let makeup = 0.12 * fresh_oil_kg_s * mode.off_spec_share / molar_mass[PARAFFIN];
    set_feed(project, 2, makeup, vec![1.0, 0.0, 0.0]);
    assert!(project.flowsheet.set_spec(
        UnitId(14),
        UnitSpec::Splitter {
            fraction_to_first: Some(cut_min / CAMPAIGN_MIN),
        },
    ));
}

fn near(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual:.12e} != {expected:.12e} within {tolerance:.3e}"
    );
}

fn solve_and_check(
    project: &Project,
    package: &PreparedPackage,
    mode: &Mode,
    throughput_t_h: f64,
    feed_olefin: f64,
    cut_min: f64,
) -> ResultSet {
    let result =
        solve_project(project, package, |_| ControlFlow::Continue(()), 0).unwrap_or_else(|error| {
            panic!(
                "{} {throughput_t_h} t/h at {} mass% olefin, {cut_min} min cut: {}",
                mode.name,
                100.0 * feed_olefin,
                error.message
            )
        });
    let component_data = package.package().formation_components().unwrap();
    let molar_mass = component_data[OLEFIN].molar_mass().value();
    let read = |name| stream(project, &result, name);
    let off_spec = read("Off-spec feed");
    let on_spec = read("On-spec bypass");
    let makeup = read("Fresh hydrogen");
    let charge = read("Skid charge");
    let gas = read("Separator gas");
    let recycle = read("Hydrogen recycle");
    let purge = read("Hydrogen purge");
    let line_inlet = read("Pipeline inlet");
    let line_outlet = read("Pipeline delivery");
    let slop = read("Interface to slop");
    let inventory = read("Slop inventory");
    let saleable = read("Saleable kerosene");

    near(
        off_spec.mass_flow_kg_s * 3.6,
        throughput_t_h * mode.off_spec_share,
        1e-8,
    );
    near(
        on_spec.mass_flow_kg_s * 3.6,
        throughput_t_h * (1.0 - mode.off_spec_share),
        1e-8,
    );
    near(
        olefin_mass_fraction(off_spec, molar_mass),
        feed_olefin,
        1e-12,
    );
    near(
        olefin_mass_fraction(on_spec, molar_mass),
        ON_SPEC_OLEFIN,
        1e-12,
    );
    near(
        makeup.molar_flow_mol_s,
        0.12 * off_spec.mass_flow_kg_s / component_data[PARAFFIN].molar_mass().value(),
        1e-8,
    );

    let reactor = result.units[&UnitId(5)].reaction.as_ref().unwrap();
    let extent = reactor.extents_mol_s[0];
    assert!(extent > 0.0);
    near(
        extent,
        mode.conversion * component_flow(charge, OLEFIN),
        1e-9,
    );
    assert!(
        reactor
            .details
            .as_ref()
            .unwrap()
            .max_scaled_element_residual
            < 1e-9
    );
    assert!(reactor.standard_reaction_enthalpy_w < 0.0);
    assert!(result.recycle.as_ref().unwrap().max_scaled_residual <= 1e-10);
    assert!(recycle.molar_flow_mol_s > 0.0 && purge.molar_flow_mol_s > 0.0);
    assert!(recycle.state.as_ref().unwrap().mole_fractions[HYDROGEN] > 0.95);
    near(
        component_flow(charge, HYDROGEN),
        component_flow(makeup, HYDROGEN) + component_flow(recycle, HYDROGEN),
        1e-8,
    );

    let feeds = [off_spec, on_spec, makeup];
    let outlets = [saleable, inventory, purge];
    let inlet_mass: f64 = feeds.iter().map(|s| s.mass_flow_kg_s).sum();
    let outlet_mass: f64 = outlets.iter().map(|s| s.mass_flow_kg_s).sum();
    near(outlet_mass, inlet_mass, 1e-8 * inlet_mass);
    for (component, generation) in [-extent, -extent, extent].into_iter().enumerate() {
        near(reactor.generation_mol_s[component], generation, 1e-9);
        near(
            component_flow(recycle, component),
            0.40 * component_flow(gas, component),
            1e-9,
        );
        near(
            component_flow(purge, component),
            0.60 * component_flow(gas, component),
            1e-9,
        );
        let fresh: f64 = feeds.iter().map(|s| component_flow(s, component)).sum();
        let discharged: f64 = outlets.iter().map(|s| component_flow(s, component)).sum();
        near(discharged, fresh + generation, 1e-8 * fresh.max(1.0));
    }

    let power = |s: &&StreamResult| s.molar_flow_mol_s * s.state.as_ref().unwrap().enthalpy_j_mol;
    let inlet_power: f64 = feeds.iter().map(power).sum();
    let outlet_power: f64 = outlets.iter().map(power).sum();
    let duty: f64 = result.units.values().map(|u| u.duty_w).sum();
    near(
        outlet_power - inlet_power + reactor.standard_reaction_enthalpy_w,
        duty,
        2e-8 * inlet_power.abs().max(outlet_power.abs()),
    );

    let pressure_loss = line_inlet.state.as_ref().unwrap().pressure_pa
        - line_outlet.state.as_ref().unwrap().pressure_pa;
    let area = std::f64::consts::PI * 0.25_f64.powi(2) / 4.0;
    let velocity = line_outlet.mass_flow_kg_s / (LIQUID_DENSITY_KG_M3 * area);
    let darcy_drop = 0.022 * (1000.0 / 0.25) * LIQUID_DENSITY_KG_M3 * velocity.powi(2) / 2.0;
    near(pressure_loss, darcy_drop, 1e-7);
    assert!(pressure_loss > 0.0);
    for pipe_end in [line_inlet, line_outlet] {
        let phases = &pipe_end.state.as_ref().unwrap().phases;
        assert_eq!(phases.len(), 1);
        assert_eq!(phases[0].label, "liquid");
    }

    let product_olefin = olefin_mass_fraction(saleable, molar_mass);
    near(
        product_olefin,
        olefin_mass_fraction(inventory, molar_mass),
        1e-10,
    );
    assert!(product_olefin <= 0.0010, "0.10 mass% product limit");
    assert_eq!(
        product_olefin <= 0.0002,
        mode.name == "finishing" || feed_olefin <= 0.005,
        "0.02 mass% product limit"
    );

    let minutes_to_seconds = 60.0;
    let campaign_s = CAMPAIGN_MIN * minutes_to_seconds;
    let cut_s = cut_min * minutes_to_seconds;
    let slop_m3 = inventory.mass_flow_kg_s * campaign_s / LIQUID_DENSITY_KG_M3;
    near(slop.mass_flow_kg_s, inventory.mass_flow_kg_s, 1e-9);
    near(
        slop_m3,
        line_outlet.mass_flow_kg_s * cut_s / LIQUID_DENSITY_KG_M3,
        1e-7,
    );
    near(
        saleable.mass_flow_kg_s * campaign_s,
        line_outlet.mass_flow_kg_s * (campaign_s - cut_s),
        1e-5,
    );
    assert_eq!(
        slop_m3 > SLOP_HEADROOM_M3,
        throughput_t_h == 100.0 && cut_min == 30.0
    );

    println!(
        "{} {throughput_t_h:>3} t/h at {:.2} mass%, {cut_min:.0} min: outlet {:.4} t/h, saleable {:.4} t/h at {:.5} mass%, slop {:.3} m³, Δp {:.3} kPa, makeup/recycle/purge {:.4}/{:.4}/{:.4} mol/s, recycle {:.3} mol% H₂, extent {extent:.5} mol/s",
        mode.name,
        100.0 * feed_olefin,
        line_outlet.mass_flow_kg_s * 3.6,
        saleable.mass_flow_kg_s * 3.6,
        100.0 * product_olefin,
        slop_m3,
        pressure_loss / 1000.0,
        makeup.molar_flow_mol_s,
        recycle.molar_flow_mol_s,
        purge.molar_flow_mol_s,
        100.0 * recycle.state.as_ref().unwrap().mole_fractions[HYDROGEN],
    );
    result
}

fn check_saved(mut project: Project, result: ResultSet, path: &Path) {
    project.results = Some(result);
    project.save(path).unwrap();
    let reopened = Project::load(path).unwrap();
    assert_eq!(reopened.to_json().unwrap(), project.to_json().unwrap());
    let fingerprints = reopened.fingerprints();
    let results = reopened.results.as_ref().unwrap();
    for unit in reopened.flowsheet.units() {
        assert_eq!(
            results.unit_currency(unit.id, &fingerprints),
            Currency::Current
        );
    }
    for stream in reopened.flowsheet.streams() {
        assert_eq!(
            results.stream_currency(&reopened.flowsheet, stream.id, &fingerprints),
            Currency::Current,
        );
    }
}

#[test]
fn reacting_kerosene_dispatch_and_finishing() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/stress-tests");
    let save_path = std::env::temp_dir().join(format!(
        "reacting-kerosene-stress-{}.flowsheet.json",
        std::process::id()
    ));
    for mode in [
        Mode {
            name: "direct",
            off_spec_share: 0.10,
            conversion: 0.75,
            nominal_olefin: 0.005,
            nominal_cut_min: 15.0,
        },
        Mode {
            name: "finishing",
            off_spec_share: 0.90,
            conversion: 0.995,
            nominal_olefin: 0.02,
            nominal_cut_min: 30.0,
        },
    ] {
        let project =
            Project::load(&examples.join(format!("kerosene-{}.flowsheet.json", mode.name)))
                .unwrap();
        assert_eq!(
            project.package.components,
            ["hydrogen", "1-dodecene", "n-dodecane"]
        );
        let package = project.package.prepare().unwrap();
        let molar_mass: Vec<_> = package
            .package()
            .formation_components()
            .unwrap()
            .iter()
            .map(|c| c.molar_mass().value())
            .collect();
        let nominal = solve_and_check(
            &project,
            &package,
            &mode,
            50.0,
            mode.nominal_olefin,
            mode.nominal_cut_min,
        );
        check_saved(project.clone(), nominal, &save_path);

        for throughput_t_h in [25.0, 50.0, 100.0] {
            for feed_olefin in [0.005, 0.02] {
                for cut_min in [15.0, 30.0] {
                    if throughput_t_h == 50.0
                        && feed_olefin == mode.nominal_olefin
                        && cut_min == mode.nominal_cut_min
                    {
                        continue;
                    }
                    let mut point = project.clone();
                    set_stress_point(
                        &mut point,
                        &mode,
                        throughput_t_h,
                        feed_olefin,
                        cut_min,
                        &molar_mass,
                    );
                    let result = solve_and_check(
                        &point,
                        &package,
                        &mode,
                        throughput_t_h,
                        feed_olefin,
                        cut_min,
                    );
                    check_saved(point, result, &save_path);
                }
            }
        }
    }
    std::fs::remove_file(save_path).unwrap();
}
