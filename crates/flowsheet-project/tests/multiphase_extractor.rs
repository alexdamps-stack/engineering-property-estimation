//! Liquid–liquid extractor (#189) through the project solve entry point:
//! independent reference, save/reload with results, legacy record.

use std::ops::ControlFlow;

use flowsheet_core::units::MultiphaseSpec;
use flowsheet_core::units::columns::packing::{PackedSectionBasis, PackedSectionSpec};
use flowsheet_core::units::multiphase::{
    ExtractorInternals, ExtractorSizingSpec, ExtractorThermal, FeedPhase, LiquidExtractorSpec,
};
use flowsheet_core::{PortRef, StreamId, UnitId, UnitKind, UnitSpec};
use flowsheet_project::{PackageChoice, PackageSelection, Project, solve_project};
use property_packages::RootSelection;
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("../../../validation/multiphase/extractor-v1.json");

fn numbers(v: &Value) -> Vec<f64> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_f64().unwrap())
        .collect()
}

fn project(case: &Value) -> (Project, UnitId, [StreamId; 2]) {
    let ids = case["components"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect();
    let mut project = Project::new(PackageSelection::default_for(
        PackageChoice::NrtlIdealGas,
        ids,
        "",
    ));
    let (t, p) = (
        case["temperature_K"].as_f64().unwrap(),
        case["pressure_Pa"].as_f64().unwrap(),
    );
    let fs = &mut project.flowsheet;
    let unit = fs.add_unit(UnitKind::LiquidExtractor);
    fs.set_spec(
        unit,
        UnitSpec::Multiphase(MultiphaseSpec::LiquidExtractor(LiquidExtractorSpec {
            internals: ExtractorInternals::Stages(case["stages"].as_u64().unwrap() as u16),
            pressure_pa: Some(p),
            thermal: ExtractorThermal::Isothermal {
                temperature_k: Some(t),
            },
            feed_phase: FeedPhase::Heavy,
            sizing: None,
        })),
    );
    for (port, inlet) in ["feed", "solvent"].into_iter().enumerate() {
        let source = fs.add_unit(UnitKind::Feed);
        fs.set_spec(
            source,
            UnitSpec::Feed {
                temperature_k: Some(t),
                pressure_pa: Some(p),
                molar_flow_mol_s: case[inlet]["molar_flow_mol_s"].as_f64(),
            },
        );
        project.feeds.insert(source, numbers(&case[inlet]["z"]));
        fs.connect(PortRef::new(source, 0), PortRef::new(unit, port))
            .unwrap();
    }
    let outlets = [2, 3].map(|port| {
        let product = fs.add_unit(UnitKind::Product);
        fs.connect(PortRef::new(unit, port), PortRef::new(product, 0))
            .unwrap()
    });
    (project, unit, outlets)
}

#[test]
fn extractor_solves_saves_and_reloads() {
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    let mut case = fixture["cases"][1].clone();
    case["components"] = fixture["components"].clone();
    let (mut project, unit, outlets) = project(&case);
    let result = solve_project(
        &project,
        &project.package.prepare().unwrap(),
        |_| ControlFlow::Continue(()),
        0,
    )
    .unwrap_or_else(|e| panic!("{}", e.message));
    let saved_unit = &result.units[&unit];
    assert!(saved_unit.max_scaled_component_residual.unwrap() < 1e-8);
    assert!(saved_unit.scaled_energy_residual.unwrap().abs() < 2e-9);
    let profile = saved_unit.liquid_extractor.as_ref().unwrap();
    assert!(profile.sizing.is_none());
    let reference = case["profile"].as_array().unwrap();
    let last = reference.last().unwrap();
    let raffinate = &result.streams[&outlets[1]];
    let tol = &fixture["tolerances"];
    for (a, b) in raffinate
        .state
        .as_ref()
        .unwrap()
        .mole_fractions
        .iter()
        .zip(numbers(&last["x_raffinate"]))
    {
        assert!((a - b).abs() <= tol["composition"][0].as_f64().unwrap());
    }
    assert_eq!(profile.stage_temperatures_k.len(), reference.len());
    assert!(profile.feed_is_heavy);
    assert_eq!(profile.duty_w, saved_unit.duty_w);
    project.results = Some(result);
    let saved = project.to_json().unwrap();
    let reopened = Project::from_json(&saved).unwrap();
    assert_eq!(reopened.to_json().unwrap(), saved);
    assert!(!saved.contains("\"sizing\""));
    assert_eq!(
        reopened.results.as_ref().unwrap().units[&unit].liquid_extractor,
        project.results.as_ref().unwrap().units[&unit].liquid_extractor
    );
    assert_eq!(
        reopened.flowsheet.unit(unit).unwrap().spec,
        project.flowsheet.unit(unit).unwrap().spec
    );
}

#[test]
fn extractor_sizing_uses_solved_liquid_volumes_and_preserves_balances() {
    // Same synthetic PR system as the core extractor liquid-root test.
    let case = json!({
        "components": ["propane", "methanol", "water"],
        "temperature_K": 300.0,
        "pressure_Pa": 5e6,
        "stages": 4,
        "feed": {"molar_flow_mol_s": 1.0, "z": [0.9, 0.1, 0.0]},
        "solvent": {"molar_flow_mol_s": 0.8, "z": [0.0, 0.0, 1.0]},
    });
    let (mut project, unit, outlets) = project(&case);
    project.package = PackageSelection::zero_interactions(
        PackageChoice::PengRobinson,
        project.package.components.clone(),
        "synthetic extractor test with water-propane kij = 0.5",
    );
    project.package.kij[0][2] = 0.5;
    project.package.kij[2][0] = 0.5;
    let prepared = project.package.prepare().unwrap();
    let solve = |project: &Project| {
        solve_project(project, &prepared, |_| ControlFlow::Continue(()), 0).unwrap()
    };
    let UnitSpec::Multiphase(MultiphaseSpec::LiquidExtractor(mut spec)) =
        project.flowsheet.unit(unit).unwrap().spec.clone()
    else {
        panic!("extractor specification");
    };
    spec.internals = ExtractorInternals::Packed(PackedSectionSpec {
        packing: None,
        hetp_m: Some(0.75),
        basis: PackedSectionBasis::TheoreticalStages(4),
    });
    spec.feed_phase = FeedPhase::Light;
    let set = |project: &mut Project, spec| {
        assert!(project.flowsheet.set_spec(
            unit,
            UnitSpec::Multiphase(MultiphaseSpec::LiquidExtractor(spec))
        ));
    };
    set(&mut project, spec.clone());
    let baseline = solve(&project);

    spec.sizing = Some(ExtractorSizingSpec {
        permissible_combined_velocity_m_s: Some(0.01),
        liquid_load_factor: Some(1.2),
    });
    set(&mut project, spec.clone());
    let sized = solve(&project);
    let sized_unit = &sized.units[&unit];
    let profile = sized_unit.liquid_extractor.as_ref().unwrap();
    let estimate = profile.sizing.as_ref().unwrap();
    assert!(
        sized_unit
            .warnings
            .iter()
            .any(|w| w.starts_with("LLX-SIZING-UNASSESSED-PROPERTIES"))
    );
    let mut loads = Vec::new();
    for (stage, &temperature_k) in profile.stage_temperatures_k.iter().enumerate() {
        let molar_volume = |composition: &[f64]| {
            prepared
                .package()
                .homogeneous(
                    composition,
                    temperature_k,
                    spec.pressure_pa.unwrap(),
                    RootSelection::SmallestVolume,
                )
                .unwrap()
                .molar_volume
        };
        let extract =
            profile.extract_flows_mol_s[stage] * molar_volume(&profile.extract_compositions[stage]);
        let raffinate = profile.raffinate_flows_mol_s[stage]
            * molar_volume(&profile.raffinate_compositions[stage]);
        assert_eq!(estimate.stage_loads[stage].extract_m3_s, extract);
        assert_eq!(estimate.stage_loads[stage].raffinate_m3_s, raffinate);
        loads.push(extract + raffinate);
    }
    let max_load = loads.iter().copied().fold(0.0, f64::max);
    assert_eq!(loads[estimate.controlling_stage - 1], max_load);
    assert!((estimate.required_cross_section_m2 - max_load * 120.0).abs() < 1e-12);
    assert_eq!(profile.packed_height_m, Some(3.0));
    assert_eq!(
        estimate.packed_section_volume_m3,
        Some(estimate.required_cross_section_m2 * 3.0)
    );
    let mut without_sizing = sized_unit.clone();
    assert_ne!(
        without_sizing.fingerprint,
        baseline.units[&unit].fingerprint
    );
    without_sizing.fingerprint = baseline.units[&unit].fingerprint;
    without_sizing
        .warnings
        .retain(|w| !w.starts_with("LLX-SIZING-"));
    without_sizing.liquid_extractor.as_mut().unwrap().sizing = None;
    assert_eq!(without_sizing, baseline.units[&unit]);
    for outlet in outlets {
        let mut sized_outlet = sized.streams[&outlet].clone();
        sized_outlet.fingerprint = baseline.streams[&outlet].fingerprint;
        assert_eq!(sized_outlet, baseline.streams[&outlet]);
    }
    project.results = Some(sized);
    let saved = project.to_json().unwrap();
    assert_eq!(
        Project::from_json(&saved).unwrap().to_json().unwrap(),
        saved
    );

    spec.sizing = Some(ExtractorSizingSpec {
        liquid_load_factor: Some(0.5),
        ..spec.sizing.unwrap()
    });
    set(&mut project, spec);
    let mut invalid = solve(&project).units[&unit].clone();
    assert!(invalid.liquid_extractor.as_ref().unwrap().sizing.is_none());
    assert!(
        invalid
            .warnings
            .iter()
            .any(|w| w.starts_with("LLX-SIZING-INVALID-BASIS"))
    );
    invalid.warnings.retain(|w| !w.starts_with("LLX-SIZING-"));
    invalid.fingerprint = baseline.units[&unit].fingerprint;
    assert_eq!(invalid, baseline.units[&unit]);
}

#[test]
fn extrapolated_liquid_properties_block_sizing_only() {
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    let mut case = fixture["cases"][0].clone();
    case["components"] = fixture["components"].clone();
    let (mut project, unit, _) = project(&case);
    let UnitSpec::Multiphase(MultiphaseSpec::LiquidExtractor(mut spec)) =
        project.flowsheet.unit(unit).unwrap().spec.clone()
    else {
        panic!("extractor specification");
    };
    spec.sizing = Some(ExtractorSizingSpec {
        permissible_combined_velocity_m_s: Some(0.01),
        liquid_load_factor: Some(1.0),
    });
    project.flowsheet.set_spec(
        unit,
        UnitSpec::Multiphase(MultiphaseSpec::LiquidExtractor(spec)),
    );
    let result = solve_project(
        &project,
        &project.package.prepare().unwrap(),
        |_| ControlFlow::Continue(()),
        0,
    )
    .unwrap();
    let unit = &result.units[&unit];
    assert!(unit.liquid_extractor.as_ref().unwrap().sizing.is_none());
    assert!(
        unit.warnings
            .iter()
            .any(|w| w.starts_with("LLX-SIZING-OUTSIDE-DOMAIN") && w.contains("extrapolated"))
    );
}

#[test]
fn drawn_only_extractor_record_opens_with_its_connections() {
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    let mut case = fixture["cases"][0].clone();
    case["components"] = fixture["components"].clone();
    let (project, unit, _) = project(&case);
    let mut old: Value = serde_json::from_str(&project.to_json().unwrap()).unwrap();
    let record = old["units"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|u| u["kind"] == "liquid_extractor")
        .unwrap();
    record["spec"]["unit"] = json!({"kind": "liquid_extractor"});
    let reopened = Project::from_json(&old.to_string()).unwrap();
    let extractor = reopened.flowsheet.unit(unit).unwrap();
    assert_eq!(
        extractor.spec,
        UnitSpec::Multiphase(MultiphaseSpec::LiquidExtractor(Default::default()))
    );
    for stream in project.flowsheet.streams() {
        assert_eq!(reopened.flowsheet.stream(stream.id).unwrap(), stream);
    }
    assert!(
        extractor
            .issues()
            .iter()
            .any(|issue| issue.field == "column pressure")
    );
}
