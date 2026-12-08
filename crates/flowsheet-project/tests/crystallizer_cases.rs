use std::{ops::ControlFlow, path::Path};

use flowsheet_core::{StreamId, UnitId, UnitSpec, units::SolidsSpec};
use flowsheet_project::{Currency, PackageChoice, Project, ResultSet, SolveFailure, solve_project};

const FEED: UnitId = UnitId(1);
const CRYSTALLIZER: UnitId = UnitId(2);
const INLET: StreamId = StreamId(1);
const VAPOR: StreamId = StreamId(2);
const SLURRY: StreamId = StreamId(3);
const DUTY: StreamId = StreamId(4);
const KCL_MOLAR_MASS: f64 = 0.074551;
const WATER_MOLAR_MASS: f64 = 0.018015268;

fn example() -> Project {
    Project::load(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/kcl-brine-crystallizer.flowsheet.json"),
    )
    .unwrap()
}

fn set_brine(project: &mut Project, molality: f64) {
    let package = project.package.build().unwrap();
    let masses = package.component_molar_masses_kg_mol().unwrap();
    let flows: Vec<_> = project
        .package
        .components
        .iter()
        .zip(masses)
        .map(|(c, mass)| {
            if c == "water" {
                assert_eq!(mass, WATER_MOLAR_MASS);
                mass.recip()
            } else {
                assert_eq!(mass, KCL_MOLAR_MASS);
                molality
            }
        })
        .collect();
    let total: f64 = flows.iter().sum();
    project
        .feeds
        .insert(FEED, flows.iter().map(|n| n / total).collect());
    let UnitSpec::ParticleFeed(mut feed) = project.flowsheet.unit(FEED).unwrap().spec.clone()
    else {
        panic!("missing seeded feed");
    };
    feed.carrier_molar_flow_mol_s = total;
    project
        .flowsheet
        .set_spec(FEED, UnitSpec::ParticleFeed(feed));
}

fn solve(project: &Project) -> Result<ResultSet, SolveFailure> {
    solve_project(
        project,
        &project.package.prepare().unwrap(),
        |_| ControlFlow::Continue(()),
        0,
    )
}

#[track_caller]
fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual:.12e} != {expected:.12e}"
    );
}

fn check_yield(project: &Project, result: &ResultSet) {
    let unit = &result.units[&CRYSTALLIZER];
    let crystals = unit.crystallization.unwrap();
    let inlet = &result.streams[&INLET];
    let vapor = &result.streams[&VAPOR];
    let slurry = &result.streams[&SLURRY];
    let kcl = project
        .package
        .components
        .iter()
        .position(|id| id == "potassium_chloride")
        .unwrap();
    let water = 1 - kcl;
    let dissolved_sat = 26.46 / 73.54;
    let expected_yield = 5.0 * KCL_MOLAR_MASS - dissolved_sat;
    assert!(vapor.state.is_none());
    assert_eq!(vapor.mass_flow_kg_s, 0.0);
    assert_eq!(vapor.molar_flow_mol_s, 0.0);
    let inlet_state = inlet.state.as_ref().unwrap();
    let outlet_state = slurry.state.as_ref().unwrap();
    let component_flow = |stream: &flowsheet_project::StreamResult, i| {
        stream.molar_flow_mol_s * stream.state.as_ref().unwrap().mole_fractions[i]
    };
    close(
        component_flow(slurry, water),
        component_flow(inlet, water),
        1e-10,
    );
    close(
        component_flow(slurry, kcl) * KCL_MOLAR_MASS,
        dissolved_sat,
        1e-11,
    );
    close(crystals.new_crystals_kg_s, expected_yield, 1e-11);
    close(
        crystals.mother_liquor_kcl_mass_fraction.unwrap(),
        0.2646,
        1e-11,
    );
    close(crystals.dry_seed_feed_kg_s, 0.1, 1e-13);
    close(
        slurry
            .particle_populations
            .iter()
            .map(|p| p.dry_mass_flow_kg_s)
            .sum(),
        0.1 + expected_yield,
        1e-11,
    );
    close(inlet.mass_flow_kg_s, slurry.mass_flow_kg_s, 1e-11);
    close(inlet_state.temperature_k, 298.15, 1e-10);
    close(outlet_state.temperature_k, 298.15, 1e-10);
    // Independent heat calculation from Parker Table XV A and Kilday, with
    // equal feed/product temperatures and pure solid at zero reference.
    let sat_m = dissolved_sat / KCL_MOLAR_MASS;
    let phi_sat = -450.0 - 30.0 * (sat_m - 4.6255) / (5.0 - 4.6255);
    let expected_duty = 17_241.0 * (sat_m - 5.0) + 4.184 * (sat_m * phi_sat + 2400.0);
    close(unit.duty_w, expected_duty, 1e-6);
    // Independent Archer Hess comparison at the native unit's exact liquid
    // endpoints, from liquid_h(T_REF, sat_m) - liquid_h(T_REF, 5) in compare.py.
    // Allow a 1% engineering difference between the Parker and Archer fits.
    let archer_at_native_endpoints: f64 = -2_385.535_016_107_606;
    close(
        unit.duty_w,
        archer_at_native_endpoints,
        0.01 * archer_at_native_endpoints.abs(),
    );
    close(result.energy_streams[&DUTY].duty_w, unit.duty_w, 1e-9);
    close(
        slurry.enthalpy_flow_w.unwrap() - inlet.enthalpy_flow_w.unwrap(),
        unit.duty_w,
        1e-9,
    );
    assert!(unit.max_scaled_component_residual.unwrap() < 1e-12);
    assert!(unit.scaled_energy_residual.unwrap().abs() < 1e-12);
    assert!(unit.reaction.is_none());
    assert!(unit.calcium_stage.is_none());
}

#[test]
fn specified_caloric_endpoints_match_the_independent_isothermal_fixture() {
    let reference: serde_json::Value = serde_json::from_str(include_str!(
        "../../../validation/solids/crystal-evidence/expected.json"
    ))
    .unwrap();
    let duty = reference["cooling_cases"]["isothermal_precipitation"]["duty_j_per_kg_water"]
        .as_f64()
        .unwrap();
    let package = example().package.build().unwrap();
    let enthalpy_rate = |molality| {
        let water_moles = WATER_MOLAR_MASS.recip();
        let total = water_moles + molality;
        let fractions = [water_moles / total, molality / total];
        package
            .tp(&fractions, 298.15, 100_000.0)
            .unwrap()
            .enthalpy()
            * total
    };
    // The independently stipulated outlet of 4.825 mol/kg differs from the
    // native saturation measurement, so this check compares calorics only.
    close(
        enthalpy_rate(4.825) - enthalpy_rate(5.0),
        duty,
        0.01 * duty.abs(),
    );
}

#[test]
fn native_crystallizer_closes_both_component_orders_in_both_allocation_modes() {
    for (reverse, grow) in [(false, true), (false, false), (true, true), (true, false)] {
        let mut project = example();
        assert_eq!(project.package.variant, PackageChoice::KclBrine);
        if reverse {
            project.package.components.reverse();
        }
        set_brine(&mut project, 5.0);
        let UnitSpec::Solids(SolidsSpec::Crystallizer(mut spec)) =
            project.flowsheet.unit(CRYSTALLIZER).unwrap().spec
        else {
            panic!("missing crystallizer");
        };
        spec.grow_sized_seeds = grow;
        project.flowsheet.set_spec(
            CRYSTALLIZER,
            UnitSpec::Solids(SolidsSpec::Crystallizer(spec)),
        );
        let results = solve(&project).unwrap();
        check_yield(&project, &results);
        let growth = results.units[&CRYSTALLIZER]
            .crystallization
            .unwrap()
            .seed_diameter_growth_m;
        let particles = &results.streams[&SLURRY].particle_populations;
        if grow {
            assert_eq!(particles.len(), 1);
            let d = growth.unwrap();
            close(d, 7.382_158_879_19e-6, 1e-14);
            for (i, (mass, seed_diameter)) in
                [(0.06, 0.00015), (0.04, 0.00025)].into_iter().enumerate()
            {
                close(
                    particles[0].inventory.dry_constituents[0].class_mass_kg_s[i],
                    mass * ((seed_diameter + d) / seed_diameter).powi(3),
                    1e-12,
                );
            }
        } else {
            assert_eq!(growth, None);
            assert_eq!(particles.len(), 2);
            assert_eq!(
                particles[0].inventory.mesh_edges_m,
                [0.0001, 0.0002, 0.0003]
            );
            assert_eq!(
                particles[0].inventory.dry_constituents[0].class_mass_kg_s,
                [0.06, 0.04]
            );
            assert!(particles[1].inventory.mesh_edges_m.is_empty());
        }
        project.results = Some(results.clone());
        let path = std::env::temp_dir().join(format!(
            "thermo-kcl-{reverse}-{grow}-{}.flowsheet.json",
            std::process::id()
        ));
        project.save(&path).unwrap();
        let reopened = Project::load(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        let saved = reopened.results.as_ref().unwrap();
        assert_eq!(
            saved.unit_currency(CRYSTALLIZER, &reopened.fingerprints()),
            Currency::Current
        );
        assert_eq!(
            saved.units[&CRYSTALLIZER].crystallization,
            results.units[&CRYSTALLIZER].crystallization
        );
        check_yield(&reopened, &solve(&reopened).unwrap());
    }
}

#[test]
fn unsupported_dissolution_pressure_and_cooling_fail_in_the_native_solve() {
    let mut project = example();
    set_brine(&mut project, 4.6);
    assert!(
        solve(&project)
            .unwrap_err()
            .message
            .contains("dissolution model")
    );
    let UnitSpec::ParticleFeed(mut feed) = project.flowsheet.unit(FEED).unwrap().spec.clone()
    else {
        panic!("missing seeded feed");
    };
    feed.pressure_pa = Some(101_000.0);
    project
        .flowsheet
        .set_spec(FEED, UnitSpec::ParticleFeed(feed.clone()));
    assert!(solve(&project).unwrap_err().message.contains("100000 Pa"));

    feed.pressure_pa = Some(100_000.0);
    feed.carrier_temperature_k = Some(300.0);
    project
        .flowsheet
        .set_spec(FEED, UnitSpec::ParticleFeed(feed));
    assert!(
        solve(&project)
            .unwrap_err()
            .message
            .contains("already-cooled")
    );
}

#[test]
fn undersaturated_unseeded_liquid_and_empty_feed_have_no_precipitation() {
    let mut project = example();
    set_brine(&mut project, 4.6);
    let UnitSpec::ParticleFeed(feed) = &project.flowsheet.unit(FEED).unwrap().spec else {
        panic!("missing seeded feed");
    };
    let flow = feed.carrier_molar_flow_mol_s;
    for flow in [flow, 0.0] {
        project.flowsheet.set_spec(
            FEED,
            UnitSpec::Feed {
                temperature_k: Some(298.15),
                pressure_pa: Some(100_000.0),
                molar_flow_mol_s: Some(flow),
            },
        );
        let results = solve(&project).unwrap();
        let unit = &results.units[&CRYSTALLIZER];
        let performance = unit.crystallization.unwrap();
        assert_eq!(performance.new_crystals_kg_s, 0.0);
        assert!(results.streams[&VAPOR].state.is_none());
        assert!(results.streams[&SLURRY].particle_populations.is_empty());
        assert_eq!(results.streams[&SLURRY].state.is_some(), flow > 0.0);
        assert_eq!(
            performance.mother_liquor_kcl_mass_fraction.is_some(),
            flow > 0.0
        );
        close(unit.duty_w, 0.0, 1e-8);
    }
}

#[test]
fn supersaturated_unseeded_feed_requires_bulk_allocation() {
    let mut project = example();
    project.flowsheet.set_spec(
        FEED,
        UnitSpec::Feed {
            temperature_k: Some(298.15),
            pressure_pa: Some(100_000.0),
            molar_flow_mol_s: Some(WATER_MOLAR_MASS.recip() + 5.0),
        },
    );
    assert!(
        solve(&project)
            .unwrap_err()
            .message
            .contains("requires flowing sized dry KCl seeds")
    );
    let UnitSpec::Solids(SolidsSpec::Crystallizer(mut spec)) =
        project.flowsheet.unit(CRYSTALLIZER).unwrap().spec
    else {
        panic!("missing crystallizer");
    };
    spec.grow_sized_seeds = false;
    project.flowsheet.set_spec(
        CRYSTALLIZER,
        UnitSpec::Solids(SolidsSpec::Crystallizer(spec)),
    );
    let solutions = solve(&project).unwrap();
    let particles = &solutions.streams[&SLURRY].particle_populations;
    assert_eq!(particles.len(), 1);
    assert!(particles[0].inventory.mesh_edges_m.is_empty());
    close(particles[0].dry_mass_flow_kg_s, 0.012_950_811_803_1, 1e-12);
}
