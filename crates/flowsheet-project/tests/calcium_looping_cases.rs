//! Native projects, including the gas tear and the analytically closed solid circuit.

use std::{ops::ControlFlow, path::Path};

use flowsheet_core::units::SolidsSpec;
use flowsheet_core::units::solids::{CalciumLoopingSpec, calcium_sorbent};
use flowsheet_core::{StreamId, UnitId, UnitKind, UnitSpec};
use flowsheet_project::{Currency, Project, ResultSet, SolveFailure, StreamResult, solve_project};

const LOOP: UnitId = UnitId(5);
const FLUE: UnitId = UnitId(1);
const HYDROGEN: UnitId = UnitId(8);
const SHIFT: UnitId = UnitId(12);
const CO2: usize = 0;
const H2: usize = 1;
const WATER: usize = 3;
const N2: usize = 4;
const O2: usize = 5;
const CO: usize = 6;
const SO2: usize = 7;
const CALCINER: UnitId = UnitId(20);
const RECOVERY: UnitId = UnitId(21);
const MAKEUP: UnitId = UnitId(23);
const RETURN: StreamId = StreamId(21);

fn project(mode: &str) -> Project {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../examples/stress-tests/calcium-looping-{mode}.flowsheet.json"
    ));
    Project::load(&path).unwrap()
}

fn explicit_project(mode: &str) -> Project {
    project(&format!("explicit-{mode}"))
}

fn solve(project: &Project) -> Result<ResultSet, SolveFailure> {
    solve_project(
        project,
        &project.package.prepare().unwrap(),
        |_| ControlFlow::Continue(()),
        0,
    )
}

fn spec(project: &Project) -> CalciumLoopingSpec {
    let UnitSpec::Solids(SolidsSpec::CalciumLooping(spec)) =
        project.flowsheet.unit(LOOP).unwrap().spec
    else {
        panic!("missing calcium loop");
    };
    spec
}

fn set_spec(project: &mut Project, spec: CalciumLoopingSpec) {
    assert!(
        project
            .flowsheet
            .set_spec(LOOP, UnitSpec::Solids(SolidsSpec::CalciumLooping(spec)))
    );
}

fn feeds(project: &mut Project, rate: f64, co2: f64, so2: f64, o2: f64, temperature: f64) {
    let flue = project.feeds.get_mut(&FLUE).unwrap();
    flue[CO2] = co2;
    flue[SO2] = so2;
    flue[O2] = o2;
    flue[N2] = 1.0 - co2 - so2 - o2 - flue[WATER];
    for (unit, rate, temperature) in [(FLUE, rate, temperature), (HYDROGEN, rate * co2, 380.0)] {
        assert!(project.flowsheet.set_spec(
            unit,
            UnitSpec::Feed {
                molar_flow_mol_s: Some(rate),
                temperature_k: Some(temperature),
                pressure_pa: Some(112_000.0),
            }
        ));
    }
}

fn amount(stream: &StreamResult, species: usize) -> f64 {
    stream
        .state
        .as_ref()
        .map_or(0.0, |s| s.mole_fractions[species] * stream.molar_flow_mol_s)
}

fn close(actual: f64, expected: f64, scale: f64) {
    assert!(
        (actual - expected).abs() <= 2e-8 * scale.max(1.0),
        "{actual:.12e} != {expected:.12e} at scale {scale:.12e}"
    );
}

fn check_explicit(
    mode: &str,
    rate: f64,
    co2: f64,
    so2: f64,
    settings: CalciumLoopingSpec,
    integrated: &ResultSet,
) {
    let mut project = explicit_project(mode);
    feeds(&mut project, rate, co2, so2, 0.03, 410.0);
    let UnitSpec::ParticleFeed(mut feed) = project.flowsheet.unit(MAKEUP).unwrap().spec.clone()
    else {
        panic!("missing CaO makeup");
    };
    let makeup = settings.purge_fraction * settings.calcium_to_co2_ratio * rate * co2;
    feed.populations = vec![calcium_sorbent(298.15, [makeup, 0.0, 0.0])];
    assert!(
        project
            .flowsheet
            .set_spec(MAKEUP, UnitSpec::ParticleFeed(feed))
    );
    let solved = solve(&project)
        .unwrap_or_else(|e| panic!("explicit {mode}, {rate} mol/s, CO₂={co2}, SO₂={so2}: {e:?}"));
    let baseline = integrated.units[&LOOP].calcium_looping.unwrap();
    let carbonator = solved.units[&LOOP].calcium_stage.unwrap();
    let calciner = solved.units[&CALCINER].calcium_stage.unwrap();
    let stream = |id| &solved.streams[&StreamId(id)];
    for (actual, expected) in [
        (carbonator.carbonation_mol_s, baseline.carbonation_mol_s),
        (carbonator.sulfation_mol_s, baseline.sulfation_mol_s),
        (calciner.regeneration_mol_s, baseline.regeneration_mol_s),
        (carbonator.vessel_duty_w, baseline.carbonator_duty_w),
        (calciner.vessel_duty_w, baseline.calciner_duty_w),
        (
            carbonator.gas_conditioning_duty_w + calciner.gas_conditioning_duty_w,
            baseline.gas_cooling_duty_w,
        ),
    ] {
        close(actual, expected, expected.abs());
    }

    let species = |id, component| {
        stream(id).particle_populations[0]
            .inventory
            .dry_constituents
            .iter()
            .find(|c| c.component == component)
            .map_or(0.0, |c| c.class_mass_kg_s[0])
    };
    for (i, (component, molar_mass)) in [
        ("calcium_oxide", 0.056077),
        ("calcium_carbonate", 0.1000869),
        ("calcium_sulfate", 0.1361406),
    ]
    .into_iter()
    .enumerate()
    {
        let returned = species(21, component) / molar_mass;
        let purged = species(23, component) / molar_mass;
        assert!(returned > 0.0 && purged > 0.0);
        close(returned, baseline.recycle_mol_s[i], returned);
        close(purged, baseline.purge_mol_s[i], purged);
        close(
            returned + purged,
            species(19, component) / molar_mass,
            returned,
        );
    }
    let p_carbonate = species(23, "calcium_carbonate") / 0.1000869;
    let p_sulfate = species(23, "calcium_sulfate") / 0.1361406;
    close(
        p_carbonate + p_sulfate + species(23, "calcium_oxide") / 0.056077,
        makeup,
        makeup,
    );
    close(
        amount(stream(1), CO2) - amount(stream(5), CO2),
        carbonator.carbonation_mol_s,
        rate,
    );
    close(
        carbonator.carbonation_mol_s - calciner.regeneration_mol_s,
        p_carbonate,
        p_carbonate,
    );
    close(carbonator.sulfation_mol_s, p_sulfate, p_sulfate);
    close(amount(stream(18), N2), amount(stream(2), N2), rate);

    // Both product grades and product rates, using the connected gas utilization train.
    for (id, component) in [(6, CO2), (11, CO)] {
        let old = &integrated.streams[&StreamId(id)];
        let new = stream(id);
        let dry_fraction =
            |s: &StreamResult| amount(s, component) / (s.molar_flow_mol_s - amount(s, WATER));
        close(dry_fraction(new), dry_fraction(old), 1.0);
        close(
            new.state.as_ref().unwrap().mole_fractions[component],
            old.state.as_ref().unwrap().mole_fractions[component],
            1.0,
        );
        close(amount(new, component), amount(old, component), rate);
    }

    let recycle = solved.recycle.as_ref().unwrap();
    assert_eq!(
        recycle.tears.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        [13, RETURN.0]
    );
    assert!(recycle.max_scaled_residual <= 1e-10);
    for id in [LOOP, CALCINER, RECOVERY, UnitId(22)] {
        let unit = &solved.units[&id];
        assert!(unit.material_exchange.is_none());
        assert!(unit.max_scaled_component_residual.unwrap() <= 1e-8);
        assert!(unit.particle_balance.as_ref().unwrap().max_scaled_residual <= 1e-8);
        assert!(unit.scaled_energy_residual.unwrap().abs() <= 2e-9);
    }
    let carbonator_q = solved.units[&LOOP].duty_w;
    let calciner_q = solved.units[&CALCINER].duty_w;
    close(
        carbonator_q + calciner_q,
        integrated.units[&LOOP].duty_w,
        baseline.calciner_duty_w,
    );
    for (id, expected) in [
        (15, calciner.vessel_duty_w),
        (16, -carbonator.vessel_duty_w),
        (17, -carbonator.gas_conditioning_duty_w),
        (24, -calciner.gas_conditioning_duty_w),
    ] {
        close(
            solved.energy_streams[&StreamId(id)].duty_w,
            expected,
            expected.abs(),
        );
    }
    let enthalpy = |id| {
        let s = stream(id);
        s.enthalpy_flow_w.unwrap_or_else(|| {
            s.state
                .as_ref()
                .map_or(0.0, |state| state.enthalpy_j_mol * s.molar_flow_mol_s)
        })
    };
    let solid_and_gas_h = enthalpy(2) + enthalpy(5) + enthalpy(23) - enthalpy(1) - enthalpy(22);
    let database = thermo_data::ComponentDatabase::embedded().unwrap();
    let hf = |id| database.get(id).unwrap().standard_formation_enthalpy();
    let carbonation_heat = -1_206_870.0 + 635_090.0 - hf("carbon-dioxide");
    let sulfation_heat = -1_434_100.0 + 635_090.0 - hf("sulfur-dioxide") - 0.5 * hf("oxygen");
    close(
        solid_and_gas_h + p_carbonate * carbonation_heat + p_sulfate * sulfation_heat,
        carbonator_q + calciner_q,
        baseline.calciner_duty_w,
    );
}

#[test]
fn feed_and_product_requirements_across_two_calcium_loop_modes() {
    let database = thermo_data::ComponentDatabase::embedded().unwrap();
    for mode in ["standard", "tight"] {
        for rate in [50.0, 100.0, 150.0] {
            for co2 in [0.05, 0.18] {
                for so2 in [50e-6, 500e-6] {
                    let mut project = project(mode);
                    feeds(&mut project, rate, co2, so2, 0.03, 410.0);
                    let solved = solve(&project).unwrap_or_else(|e| {
                        panic!("{mode}, {rate} mol/s, CO₂={co2}, SO₂={so2}: {e:?}")
                    });
                    let run = &solved.units[&LOOP];
                    let sorbent = run.calcium_looping.unwrap();
                    let settings = spec(&project);
                    check_explicit(mode, rate, co2, so2, settings, &solved);
                    let stream = |id| &solved.streams[&StreamId(id)];
                    let (flue, stack, hot, cooled, product, purge) = (
                        stream(1),
                        stream(5),
                        stream(2),
                        stream(6),
                        stream(11),
                        stream(14),
                    );
                    let [cao, carbonate, sulfate] = sorbent.recycle_mol_s;
                    let [purge_cao, purge_carbonate, purge_sulfate] = sorbent.purge_mol_s;
                    let carbonated = sorbent.carbonation_mol_s;
                    let regenerated = sorbent.regeneration_mol_s;
                    let sulfated = sorbent.sulfation_mol_s;
                    let makeup = sorbent.makeup_cao_mol_s;
                    assert!(carbonated > regenerated && regenerated > 0.0 && sulfated > 0.0);
                    assert!(cao > 0.0 && carbonate > 0.0 && sulfate > 0.0);
                    assert!(purge_cao > 0.0 && purge_carbonate > 0.0 && purge_sulfate > 0.0);
                    close(purge_cao + purge_carbonate + purge_sulfate, makeup, makeup);
                    close(
                        cao + carbonate + sulfate + makeup,
                        rate * co2 * settings.calcium_to_co2_ratio,
                        rate,
                    );
                    for (returned, discharged) in
                        sorbent.recycle_mol_s.into_iter().zip(sorbent.purge_mol_s)
                    {
                        close(
                            returned * settings.purge_fraction,
                            discharged * (1.0 - settings.purge_fraction),
                            rate,
                        );
                    }
                    close(sulfated, rate * so2 * 0.92, rate * so2);
                    close(sulfated, purge_sulfate, rate * so2);
                    close(
                        regenerated,
                        (carbonate + carbonated) * settings.calcination,
                        rate,
                    );
                    close(carbonated - regenerated, purge_carbonate, rate);
                    close(amount(flue, CO2) - amount(stack, CO2), carbonated, rate);
                    close(amount(hot, CO2), regenerated, rate);
                    close(amount(cooled, CO2), regenerated, rate);
                    close(amount(stack, SO2), rate * so2 * 0.08, rate * so2);
                    close(amount(flue, O2) - amount(stack, O2), 0.5 * sulfated, rate);

                    let capture = carbonated / (co2 * rate);
                    let purity = amount(cooled, CO2) / cooled.molar_flow_mol_s;
                    let co_purity = amount(product, CO) / product.molar_flow_mol_s;
                    assert!(capture >= 0.85 && purity >= 0.95 && co_purity >= 0.98);
                    assert_eq!(
                        capture >= 0.95,
                        mode == "tight" || co2 == 0.18 || so2 == 50e-6
                    );
                    assert_eq!(purity >= 0.98, mode == "tight" || co2 == 0.18);
                    assert_eq!(co_purity >= 0.99, mode == "tight");

                    let reaction = solved.units[&SHIFT].reaction.as_ref().unwrap();
                    assert!(reaction.extents_mol_s[0] > 0.0);
                    close(
                        reaction.extents_mol_s[0],
                        0.12 * amount(stream(9), CO2),
                        rate,
                    );
                    assert!(
                        reaction
                            .details
                            .as_ref()
                            .unwrap()
                            .max_scaled_element_residual
                            < 1e-9
                    );
                    assert!(amount(stream(13), CO2) > 0.0);
                    assert!(solved.recycle.as_ref().unwrap().max_scaled_residual <= 1e-10);
                    for i in [CO2, H2, WATER, N2, O2, CO, SO2] {
                        let solid_uptake = match i {
                            CO2 => purge_carbonate,
                            SO2 => purge_sulfate,
                            O2 => purge_sulfate * 0.5,
                            _ => 0.0,
                        };
                        let gas_input = amount(flue, i) + amount(stream(7), i);
                        let gas_output = amount(stack, i) + amount(product, i) + amount(purge, i);
                        close(
                            gas_output + solid_uptake,
                            gas_input + reaction.generation_mol_s[i],
                            rate,
                        );
                    }
                    // The fluid dataset and solid formula masses have independent
                    // rounding, so mass has a looser tolerance than atom balances.
                    let mass_in =
                        flue.mass_flow_kg_s + stream(7).mass_flow_kg_s + makeup * 0.0560774;
                    let solid_purge_mass = purge_cao * 0.0560774
                        + purge_carbonate * 0.1000869
                        + purge_sulfate * 0.1361400;
                    let mass_out = stack.mass_flow_kg_s
                        + product.mass_flow_kg_s
                        + purge.mass_flow_kg_s
                        + solid_purge_mass;
                    assert!((mass_out - mass_in).abs() <= 2e-6 * mass_in);

                    let gas_energy = |stream: &StreamResult| {
                        let formation: f64 = project
                            .package
                            .components
                            .iter()
                            .enumerate()
                            .map(|(i, id)| {
                                amount(stream, i)
                                    * database.get(id).unwrap().standard_formation_enthalpy()
                            })
                            .sum();
                        formation
                            + stream.molar_flow_mol_s
                                * stream.state.as_ref().unwrap().enthalpy_j_mol
                    };
                    let solid_out: f64 = sorbent
                        .purge_mol_s
                        .into_iter()
                        .zip([
                            (-635_090.0, 50.0),
                            (-1_206_870.0, 110.0),
                            (-1_434_100.0, 115.0),
                        ])
                        .map(|(n, (h, cp))| {
                            n * (h + cp * (settings.calciner_temperature_k - 298.15))
                        })
                        .sum();
                    let whole_in = gas_energy(flue) + gas_energy(stream(7)) - makeup * 635_090.0;
                    let whole_out =
                        gas_energy(stack) + gas_energy(product) + gas_energy(purge) + solid_out;
                    let heat: f64 = project
                        .flowsheet
                        .units()
                        .filter(|u| !u.kind.is_boundary())
                        .map(|u| solved.units[&u.id].duty_w)
                        .sum();
                    close(whole_out - whole_in, heat, whole_in.abs());
                    assert!(sorbent.calciner_duty_w > 0.0);
                    close(
                        run.duty_w,
                        sorbent.calciner_duty_w
                            + sorbent.carbonator_duty_w
                            + sorbent.gas_cooling_duty_w,
                        run.duty_w.abs(),
                    );
                    close(
                        solved.energy_streams[&StreamId(15)].duty_w,
                        sorbent.calciner_duty_w,
                        sorbent.calciner_duty_w,
                    );
                    close(
                        solved.energy_streams[&StreamId(16)].duty_w,
                        -sorbent.carbonator_duty_w,
                        sorbent.carbonator_duty_w.abs(),
                    );
                    assert!(sorbent.gas_cooling_duty_w < 0.0);
                    close(
                        solved.energy_streams[&StreamId(17)].duty_w,
                        -sorbent.gas_cooling_duty_w,
                        -sorbent.gas_cooling_duty_w,
                    );
                    assert!(run.max_scaled_component_residual.unwrap() <= 1e-8);
                    assert!(run.scaled_energy_residual.unwrap().abs() <= 2e-9);
                    if rate == 100.0 {
                        println!(
                            "{mode}: CO₂={co2:.2}, SO₂={so2:.0e}, capture={capture:.6}, recovered={:.6}, dry feed={purity:.6}, CO={co_purity:.6}, CO flow={:.4}, return={cao:.5}/{carbonate:.5}/{sulfate:.5}, makeup={makeup:.5}, Qcar={:.4} kW, Qcalc={:.4} kW, Qcool={:.4} kW",
                            regenerated / (co2 * rate),
                            amount(product, CO),
                            sorbent.carbonator_duty_w / 1000.0,
                            sorbent.calciner_duty_w / 1000.0,
                            sorbent.gas_cooling_duty_w / 1000.0,
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn nominal_projects_reopen_with_current_solid_and_fluid_results() {
    for mode in ["standard", "tight"] {
        let mut project = project(mode);
        let result = solve(&project).unwrap();
        let path = std::env::temp_dir().join(format!(
            "calcium-looping-{}-{mode}.flowsheet.json",
            std::process::id()
        ));
        let solid_result = result.units[&LOOP].calcium_looping.unwrap();
        project.results = Some(result);
        project.save(&path).unwrap();
        let reopened = Project::load(&path);
        std::fs::remove_file(path).unwrap();
        let reopened = reopened.unwrap();
        let saved = reopened.results.as_ref().unwrap();
        assert_eq!(
            saved.unit_currency(LOOP, &reopened.fingerprints()),
            Currency::Current
        );
        assert_eq!(saved.units[&LOOP].calcium_looping, Some(solid_result));
        assert_eq!(
            reopened.flowsheet.unit(LOOP).unwrap().kind,
            UnitKind::CalciumLooping
        );
        let solved = solve(&reopened).unwrap();
        assert_eq!(solved.units[&LOOP].calcium_looping, Some(solid_result));
    }
}

#[test]
fn nominal_explicit_projects_save_reopen_and_recalculate() {
    for mode in ["standard", "tight"] {
        let mut project = explicit_project(mode);
        let result = solve(&project).unwrap();
        let snapshot = (
            result.units[&LOOP].calcium_stage.unwrap(),
            result.units[&CALCINER].calcium_stage.unwrap(),
            result.streams[&RETURN].particle_populations.clone(),
        );
        let path = std::env::temp_dir().join(format!(
            "calcium-looping-explicit-{}-{mode}.flowsheet.json",
            std::process::id()
        ));
        project.results = Some(result);
        project.save(&path).unwrap();
        drop(project);
        let reopened = Project::load(&path);
        std::fs::remove_file(path).unwrap();
        let mut reopened = reopened.unwrap();
        let fingerprints = reopened.fingerprints();
        let saved = reopened.results.as_ref().unwrap();
        for id in [LOOP, CALCINER] {
            assert_eq!(saved.unit_currency(id, &fingerprints), Currency::Current);
        }
        assert_eq!(
            saved.stream_currency(&reopened.flowsheet, RETURN, &fingerprints),
            Currency::Current
        );
        let read = |r: &ResultSet| {
            (
                r.units[&LOOP].calcium_stage.unwrap(),
                r.units[&CALCINER].calcium_stage.unwrap(),
                r.streams[&RETURN].particle_populations.clone(),
            )
        };
        assert_eq!(read(saved), snapshot);
        assert_eq!(read(&solve(&reopened).unwrap()), snapshot);

        let UnitSpec::ParticleFeed(mut feed) =
            reopened.flowsheet.unit(MAKEUP).unwrap().spec.clone()
        else {
            panic!("missing CaO makeup");
        };
        feed.populations[0].dry_constituents[0].class_mass_kg_s[0] *= 1.1;
        assert!(
            reopened
                .flowsheet
                .set_spec(MAKEUP, UnitSpec::ParticleFeed(feed))
        );
        assert_eq!(
            reopened
                .results
                .as_ref()
                .unwrap()
                .unit_currency(LOOP, &reopened.fingerprints()),
            Currency::Stale
        );
    }
}

#[test]
fn explicit_stages_reject_size_resolved_sorbent() {
    let mut project = explicit_project("standard");
    let UnitSpec::ParticleFeed(mut feed) = project.flowsheet.unit(MAKEUP).unwrap().spec.clone()
    else {
        panic!("missing CaO makeup");
    };
    feed.populations[0].mesh_edges_m = vec![0.0001, 0.001];
    assert!(
        project
            .flowsheet
            .set_spec(MAKEUP, UnitSpec::ParticleFeed(feed))
    );
    assert!(
        solve(&project)
            .unwrap_err()
            .message
            .contains("dry bulk sorbent")
    );
}

#[test]
fn solid_capacity_and_operating_constraints() {
    let mut project = project("standard");
    let baseline = spec(&project);
    feeds(&mut project, 100.0, 0.05, 500e-6, 0.03, 410.0);
    let high_sulfur = solve(&project).unwrap();
    feeds(&mut project, 100.0, 0.05, 50e-6, 0.03, 410.0);
    let low_sulfur = solve(&project).unwrap();
    assert!(
        low_sulfur.units[&LOOP]
            .calcium_looping
            .unwrap()
            .carbonation_mol_s
            > high_sulfur.units[&LOOP]
                .calcium_looping
                .unwrap()
                .carbonation_mol_s
    );

    feeds(&mut project, 100.0, 0.05, 500e-6, 0.0, 410.0);
    let oxygen_starved = solve(&project).unwrap();
    assert_eq!(
        oxygen_starved.units[&LOOP]
            .calcium_looping
            .unwrap()
            .sulfation_mol_s,
        0.0
    );
    close(
        amount(&oxygen_starved.streams[&StreamId(5)], SO2),
        0.05,
        1.0,
    );

    feeds(&mut project, 100.0, 0.05, 500e-6, 0.03, 300.0);
    assert!(
        solve(&project)
            .unwrap_err()
            .message
            .contains("vapor flue-gas")
    );
    feeds(&mut project, 100.0, 0.05, 500e-6, 0.03, 410.0);

    set_spec(
        &mut project,
        CalciumLoopingSpec {
            calciner_temperature_k: 1050.0,
            ..baseline
        },
    );
    assert!(solve(&project).unwrap_err().message.contains("too low"));
    set_spec(
        &mut project,
        CalciumLoopingSpec {
            purge_fraction: 0.0,
            ..baseline
        },
    );
    assert!(
        solve(&project)
            .unwrap_err()
            .message
            .contains("purge fraction")
    );
}
