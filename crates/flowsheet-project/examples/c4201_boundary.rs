//! Audit the saved Aspen boundary before a reactive column solve is available.

use std::collections::BTreeMap;

use property_packages::{AminePackage, FlowsheetPackage};
use serde::Deserialize;
use thermo_types::CalculationError;

#[derive(Deserialize)]
struct Case {
    component_order: Vec<String>,
    column: Column,
    streams: BTreeMap<String, Stream>,
}

#[derive(Deserialize)]
struct Column {
    stage_pressure_kpa: [f64; 7],
}

#[derive(Deserialize)]
struct Stream {
    stage: usize,
    pressure_bara: f64,
    mass_flow_kg_h: f64,
    true_total_kmol_h: f64,
    true_component_flows_kmol_h: Vec<f64>,
    mole_vapor_fraction: f64,
    enthalpy_flow_gcal_h: f64,
    #[serde(default)]
    phases: BTreeMap<String, SavedPhase>,
}

#[derive(Deserialize)]
struct SavedPhase {
    true_total_kmol_h: f64,
    mass_flow_kg_h: f64,
    mole_fractions: Vec<f64>,
}

fn main() {
    let case: Case = serde_json::from_str(include_str!(
        "../../../validation/columns/c4201-boundary-v1.json"
    ))
    .expect("read C-4201 boundary fixture");
    let [sour, lean, sweet, rich] = ["S1", "S3", "42-14", "42-18"].map(|id| &case.streams[id]);
    let stage_pressure_pa = case.column.stage_pressure_kpa.map(|p| p * 1_000.0);
    for stream in [sour, sweet, rich] {
        assert!(
            (stream.pressure_bara * 100_000.0 - stage_pressure_pa[stream.stage - 1]).abs() < 1e-8
        );
    }
    assert!(lean.pressure_bara * 100_000.0 > stage_pressure_pa[lean.stage - 1]);
    assert_eq!(stage_pressure_pa[6] - stage_pressure_pa[0], 20_000.0);
    let index = |id| {
        case.component_order
            .iter()
            .position(|candidate| candidate == id)
            .expect("Aspen component ID")
    };
    for (name, stream) in &case.streams {
        assert_eq!(
            stream.true_component_flows_kmol_h.len(),
            case.component_order.len()
        );
        let n = &stream.true_component_flows_kmol_h;
        assert!((n.iter().sum::<f64>() - stream.true_total_kmol_h).abs() <= 2e-6);
        let charge = n[index("MDEA+")] + n[index("H3O+")]
            - n[index("HS-")]
            - n[index("HCO3-")]
            - 2.0 * (n[index("S--")] + n[index("CO3--")])
            - n[index("OH-")];
        assert!(charge.abs() <= 2e-8, "{name} charge residual {charge}");
    }

    let vapor = &sour.phases["vapor"];
    let condensate = &sour.phases["liquid"];
    assert!((vapor.mass_flow_kg_h + condensate.mass_flow_kg_h - sour.mass_flow_kg_h).abs() < 1e-5);
    assert!(
        (vapor.true_total_kmol_h / sour.true_total_kmol_h - sour.mole_vapor_fraction).abs() < 1e-8
    );
    for phase in [vapor, condensate] {
        assert_eq!(phase.mole_fractions.len(), case.component_order.len());
        assert!((phase.mole_fractions.iter().sum::<f64>() - 1.0).abs() < 1e-8);
    }
    for (i, &overall) in sour.true_component_flows_kmol_h.iter().enumerate() {
        let rebuilt = vapor.true_total_kmol_h * vapor.mole_fractions[i]
            + condensate.true_total_kmol_h * condensate.mole_fractions[i];
        assert!(
            (rebuilt - overall).abs() <= 2e-6,
            "S1 phase split at index {i}"
        );
    }

    // Reconstruct conserved apparent inventories through R-1. Carbonate and
    // bicarbonate each contribute one acid carbon and one water oxygen.
    // COS and the mercaptans have their own conserved molecular inventories.
    let apparent = |stream: &Stream| {
        let n = &stream.true_component_flows_kmol_h;
        let mut flows = n[..=index("MDEA")].to_vec();
        let carbonate = n[index("HCO3-")] + n[index("CO3--")];
        flows[index("CO2")] += carbonate;
        flows[index("H2S")] += n[index("HS-")] + n[index("S--")];
        flows[index("MDEA")] += n[index("MDEA+")];
        flows[index("WATER")] += carbonate + n[index("OH-")] + n[index("H3O+")];
        flows
    };
    let [sour_n, lean_n, sweet_n, rich_n] = [sour, lean, sweet, rich].map(apparent);
    let mass_residual =
        (sweet.mass_flow_kg_h + rich.mass_flow_kg_h) - (sour.mass_flow_kg_h + lean.mass_flow_kg_h);
    assert!(mass_residual.abs() <= 2e-5);
    println!("Saved Aspen mass residual (out - in), kg/h: {mass_residual:+.9}");
    let mut max_residual: f64 = 0.0;
    for (i, ((a, b), (c, d))) in sour_n
        .iter()
        .zip(&lean_n)
        .zip(sweet_n.iter().zip(&rich_n))
        .enumerate()
    {
        let residual = c + d - a - b;
        assert!(
            residual.abs() <= 2e-6,
            "{} residual {residual}",
            case.component_order[i]
        );
        max_residual = max_residual.max(residual.abs());
    }
    println!("Maximum apparent-species residual, kmol/h: {max_residual:.3e}");
    let duty = ((sweet.enthalpy_flow_gcal_h + rich.enthalpy_flow_gcal_h)
        - (sour.enthalpy_flow_gcal_h + lean.enthalpy_flow_gcal_h))
        * 4.184e9
        / 3600.0;
    // Half a unit in the last reported digit per enthalpy-flow term.
    assert!(duty.abs() < 0.13);
    println!("Saved Aspen enthalpy-flow residual, W: {duty:+.4}");
    println!(
        "S1 liquid phase, kmol/h: {:.9}",
        condensate.true_total_kmol_h
    );
    println!("S1 liquid phase, kg/h: {:.9}", condensate.mass_flow_kg_h);
    for id in ["CO2", "H2S"] {
        let i = index(id);
        let wet_ppm = 1e6 * sweet_n[i] / sweet.true_total_kmol_h;
        let dry_ppm = 1e6 * sweet_n[i] / (sweet.true_total_kmol_h - sweet_n[index("WATER")]);
        let removal = 100.0 * (sour_n[i] - sweet_n[i]) / sour_n[i];
        let mdea = index("MDEA");
        println!(
            "{id}: sweet {wet_ppm:.6} wet ppm, {dry_ppm:.6} dry ppm, removal {removal:.6}%, lean loading {:.8}, rich loading {:.8}",
            lean_n[i] / lean_n[mdea],
            rich_n[i] / rich_n[mdea],
        );
    }

    let required = [
        "water",
        "methyldiethanolamine",
        "carbon-dioxide",
        "hydrogen-sulfide",
    ];
    let err = AminePackage::new(required.map(String::from).to_vec()).unwrap_err();
    assert!(matches!(err, CalculationError::OutsideValidityDomain(_)));
    println!("C-4201 minimum solvent roster: {err}");
    let mea = AminePackage::new(AminePackage::COMPONENTS.map(String::from).to_vec()).unwrap();
    let err = mea.require_flowsheet_equilibrium().unwrap_err();
    assert!(matches!(err, CalculationError::UnsupportedCapability(_)));
    println!("Amine flowsheet capability: {err}");
}
