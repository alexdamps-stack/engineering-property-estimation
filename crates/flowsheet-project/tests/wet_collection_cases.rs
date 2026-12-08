use std::{ops::ControlFlow, path::Path};

use flowsheet_core::{StreamId, UnitId, UnitSpec, units::SolidsSpec};
use flowsheet_project::{Currency, Project, ResultSet, StreamResult, solve_project};

const VENTURI: UnitId = UnitId(29);
const FLUE: UnitId = UnitId(1);
const HYDROGEN: UnitId = UnitId(8);
const WASH: UnitId = UnitId(30);
const CO2: usize = 0;
const WATER: usize = 3;
const WATER_MOLAR_MASS: f64 = 0.018015268;
const CO2_MOLAR_MASS: f64 = 0.0440095;

fn project(mode: &str) -> Project {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../examples/stress-tests/calcium-looping-wet-{mode}.flowsheet.json",
    ));
    Project::load(&path).unwrap()
}

fn solve(project: &Project) -> ResultSet {
    solve_project(
        project,
        &project.package.prepare().unwrap(),
        |_| ControlFlow::Continue(()),
        0,
    )
    .unwrap_or_else(|e| panic!("{e:?}"))
}

fn scale_feeds(project: &mut Project, scale: f64) {
    for id in [FLUE, HYDROGEN, WASH] {
        let UnitSpec::Feed {
            temperature_k,
            pressure_pa,
            molar_flow_mol_s: Some(rate),
        } = project.flowsheet.unit(id).unwrap().spec
        else {
            panic!("expected fluid feed");
        };
        assert!(project.flowsheet.set_spec(
            id,
            UnitSpec::Feed {
                molar_flow_mol_s: Some(rate * scale),
                temperature_k,
                pressure_pa,
            }
        ));
    }
    for id in [UnitId(23), UnitId(27)] {
        let UnitSpec::ParticleFeed(mut feed) = project.flowsheet.unit(id).unwrap().spec.clone()
        else {
            panic!("expected solid feed");
        };
        for rate in &mut feed.populations[0].dry_constituents[0].class_mass_kg_s {
            *rate *= scale;
        }
        assert!(project.flowsheet.set_spec(id, UnitSpec::ParticleFeed(feed)));
    }
}

fn component(stream: &StreamResult, index: usize) -> f64 {
    stream
        .state
        .as_ref()
        .map_or(0.0, |s| s.mole_fractions[index] * stream.molar_flow_mol_s)
}

fn bins(stream: &StreamResult) -> &[f64] {
    &stream
        .particle_populations
        .iter()
        .find(|p| p.inventory.name == "Fly ash surrogate")
        .unwrap()
        .inventory
        .dry_constituents[0]
        .class_mass_kg_s
}

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual:.12e} != {expected:.12e} (absolute tolerance {tolerance:.1e})"
    );
}

#[test]
fn wet_reacting_recycles_close_across_rates_and_product_grades() {
    for (mode, co2_target, dust_limit, grade, loss, capture, evaporation) in [
        (
            "standard",
            0.95,
            5.0,
            [0.95, 0.99, 0.997],
            2200.0,
            0.998,
            0.15,
        ),
        (
            "tight",
            0.98,
            1.0,
            [0.99, 0.999, 0.9995],
            4100.0,
            0.9995,
            0.18,
        ),
    ] {
        for scale in [0.75, 1.0, 1.25] {
            let mut project = project(mode);
            scale_feeds(&mut project, scale);
            let results = solve(&project);
            let stream = |id| &results.streams[&StreamId(id)];
            let unit = &results.units[&VENTURI];
            let report = unit
                .solids_separation
                .as_ref()
                .unwrap()
                .wet_collection
                .as_ref()
                .unwrap();
            let gas_in = stream(27);
            let wash = stream(28);
            let stack = stream(29);
            let slurry = stream(30);
            let co2 = stream(6);
            let purity = component(co2, CO2) / (co2.molar_flow_mol_s - component(co2, WATER));
            let dust = report.gas.outlet_fines_kg_m3 * 1e6;
            assert!(purity >= co2_target, "recovered dry CO₂ purity {purity}");
            assert!(dust > 0.0 && dust < dust_limit, "stack dust {dust} mg/m³");
            let recycle = results.recycle.as_ref().unwrap();
            assert_eq!(
                recycle.tears.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
                [13, 21]
            );
            assert!(recycle.max_scaled_residual <= 1e-10);
            assert!(stream(13).molar_flow_mol_s > 0.0);
            assert!(
                stream(21).particle_populations[0]
                    .inventory
                    .dry_constituents
                    .iter()
                    .all(|c| c.class_mass_kg_s[0] > 0.0)
            );

            assert!(unit.scaled_energy_residual.unwrap().abs() <= 2e-9);
            assert!(unit.particle_balance.as_ref().unwrap().max_scaled_residual <= 2e-9);
            assert_eq!(report.gas.pressure_drop_pa, loss);
            let gas_pressure = |s: &StreamResult| s.state.as_ref().unwrap().pressure_pa;
            close(gas_pressure(gas_in) - gas_pressure(stack), loss, 1e-8);
            close(gas_pressure(stack), gas_pressure(slurry), 1e-8);
            assert_eq!(
                report.gas.capture_by_bin["Fly ash surrogate"]["fly_ash_surrogate"],
                grade
            );
            for (bin, &efficiency) in grade.iter().enumerate() {
                close(bins(slurry)[bin], bins(gas_in)[bin] * efficiency, 1e-14);
                close(
                    bins(stack)[bin] + bins(slurry)[bin],
                    bins(stream(26))[bin],
                    1e-14,
                );
            }
            close(
                report.gas.outlet_fines_kg_s,
                bins(stack).iter().sum(),
                1e-14,
            );
            let mist = stack
                .particle_populations
                .iter()
                .find(|p| p.inventory.name == "Venturi liquor mist")
                .unwrap();
            assert!(mist.inventory.dry_constituents.is_empty());
            let mist_mass = &mist.inventory.retained_liquid_kg_s;
            let evap_moles = component(wash, WATER) * evaporation;
            close(
                report.water_evaporated_kg_s,
                evap_moles * WATER_MOLAR_MASS,
                1e-10,
            );
            close(report.liquor_mist_kg_s, mist_mass.values().sum(), 1e-14);
            for (index, id, molar_mass, evaporated) in [
                (WATER, "water", WATER_MOLAR_MASS, evap_moles),
                (CO2, "carbon-dioxide", CO2_MOLAR_MASS, 0.0),
            ] {
                let liquor_remaining = component(wash, index) - evaporated;
                close(
                    component(stack, index),
                    component(gas_in, index) + evaporated,
                    1e-12,
                );
                close(component(slurry, index), liquor_remaining * capture, 1e-12);
                close(
                    mist_mass[id],
                    liquor_remaining * (1.0 - capture) * molar_mass,
                    1e-10,
                );
            }
            close(
                report.slurry_liquor_kg_s,
                component(slurry, WATER) * WATER_MOLAR_MASS
                    + component(slurry, CO2) * CO2_MOLAR_MASS,
                1e-9,
            );

            let carbonator = results.units[&UnitId(5)].calcium_stage.unwrap();
            let calciner = results.units[&UnitId(20)].calcium_stage.unwrap();
            let shift = results.units[&UnitId(12)].reaction.as_ref().unwrap();
            assert!(carbonator.carbonation_mol_s > calciner.regeneration_mol_s);
            assert!(carbonator.sulfation_mol_s > 0.0 && calciner.regeneration_mol_s > 0.0);
            assert!(shift.extents_mol_s[0] > 0.0);
            let mut generation = shift.generation_mol_s.clone();
            generation[CO2] += calciner.regeneration_mol_s - carbonator.carbonation_mol_s;
            generation[5] -= 0.5 * carbonator.sulfation_mol_s;
            generation[7] -= carbonator.sulfation_mol_s;
            for (i, generated) in generation.into_iter().enumerate() {
                let mist_moles = match i {
                    CO2 => mist_mass["carbon-dioxide"] / CO2_MOLAR_MASS,
                    WATER => mist_mass["water"] / WATER_MOLAR_MASS,
                    _ => 0.0,
                };
                close(
                    component(stack, i)
                        + component(slurry, i)
                        + component(stream(11), i)
                        + component(stream(14), i)
                        + mist_moles,
                    component(stream(1), i)
                        + component(stream(7), i)
                        + component(wash, i)
                        + generated,
                    2e-8,
                );
            }
            let purge = &stream(23).particle_populations[0]
                .inventory
                .dry_constituents;
            let solid = |id| {
                purge
                    .iter()
                    .find(|c| c.component == id)
                    .unwrap()
                    .class_mass_kg_s[0]
            };
            let carbonate = solid("calcium_carbonate") / 0.1000869;
            let sulfate = solid("calcium_sulfate") / 0.1361406;
            close(
                carbonate,
                carbonator.carbonation_mol_s - calciner.regeneration_mol_s,
                2e-8,
            );
            close(sulfate, carbonator.sulfation_mol_s, 2e-8);
            close(
                carbonate + sulfate + solid("calcium_oxide") / 0.056077,
                stream(22).particle_populations[0]
                    .inventory
                    .dry_constituents[0]
                    .class_mass_kg_s[0]
                    / 0.056077,
                2e-8,
            );
            println!(
                "{mode}, {} mol/s: dry CO₂ {:.4}%, fines {dust:.6} mg/m³, pressure loss {loss} Pa, water evaporated {:.6} kg/s, mist {:.6} kg/s, slurry liquor {:.6} kg/s, duty {:.3} kW",
                100.0 * scale,
                100.0 * purity,
                report.water_evaporated_kg_s,
                report.liquor_mist_kg_s,
                report.slurry_liquor_kg_s,
                unit.duty_w / 1000.0,
            );
        }
    }
}

#[test]
fn wet_projects_save_reopen_recalculate_and_invalidate_saved_results_after_edit() {
    for mode in ["standard", "tight"] {
        let mut project = project(mode);
        let expected = solve(&project);
        project.results = Some(expected.clone());
        let path = std::env::temp_dir().join(format!(
            "thermo-wet-{mode}-{}.flowsheet.json",
            std::process::id()
        ));
        project.save(&path).unwrap();
        let mut reopened = Project::load(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        let recomputed = solve(&reopened);
        let saved = reopened.results.as_ref().unwrap();
        assert_eq!(
            saved.unit_currency(VENTURI, &reopened.fingerprints()),
            Currency::Current
        );
        assert_eq!(
            saved.units[&VENTURI].solids_separation,
            expected.units[&VENTURI].solids_separation
        );
        assert_eq!(
            recomputed.units[&VENTURI].solids_separation,
            expected.units[&VENTURI].solids_separation
        );
        for id in [StreamId(29), StreamId(30)] {
            assert_eq!(
                saved.streams[&id].particle_populations,
                recomputed.streams[&id].particle_populations
            );
        }
        let UnitSpec::Solids(SolidsSpec::VenturiScrubber(mut spec)) =
            reopened.flowsheet.unit(VENTURI).unwrap().spec.clone()
        else {
            panic!("expected venturi scrubber");
        };
        spec.droplet_recovery = Some(1.0);
        assert!(
            reopened
                .flowsheet
                .set_spec(VENTURI, UnitSpec::Solids(SolidsSpec::VenturiScrubber(spec)))
        );
        assert_eq!(
            reopened
                .results
                .as_ref()
                .unwrap()
                .unit_currency(VENTURI, &reopened.fingerprints()),
            Currency::Stale
        );
        let no_mist = solve(&reopened);
        assert_eq!(no_mist.streams[&StreamId(29)].particle_populations.len(), 1);
        assert!(
            no_mist.streams[&StreamId(30)].molar_flow_mol_s
                > expected.streams[&StreamId(30)].molar_flow_mol_s
        );
    }
}
