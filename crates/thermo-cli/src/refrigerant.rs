use super::package_output::{equilibrium_json, state_json};
use property_packages::{FlowsheetPackage, RefrigerantPackage, RootSelection, SaturationKind};
use serde::Deserialize;
use serde_json::{Value, json};

#[test]
fn example_states() {
    let run = |json: &str| super::calculate_input(json).unwrap();
    let liquid = run(include_str!(
        "../../../examples/refrigerant-r717-liquid.json"
    ));
    assert!(liquid["state"]["mass_density_kg_per_m3"].as_f64().unwrap() > 550.);
    assert!(liquid["state"]["cv_J_per_mol_K"].as_f64().unwrap() > 0.);
    assert!(liquid["state"]["speed_of_sound_m_per_s"].as_f64().unwrap() > 0.);
    let dew = run(include_str!("../../../examples/refrigerant-r717-dew.json"));
    assert!((dew["temperature_K"].as_f64().unwrap() - 263.09585).abs() < 0.001);
    let high = run(include_str!(
        "../../../examples/refrigerant-r744-gas-cooler.json"
    ));
    assert_eq!(high["phases"][0]["phase"], "supercritical");
    let valve = run(include_str!(
        "../../../examples/refrigerant-r744-valve.json"
    ));
    assert!((valve["molar_vapor_fraction"].as_f64().unwrap() - 0.51015512).abs() < 1e-7);
    let ideal = run(include_str!(
        "../../../examples/refrigerant-r744-compression.json"
    ));
    assert!(
        ideal["convergence"]["scaled_entropy_residual"]
            .as_f64()
            .unwrap()
            .abs()
            < 1e-9
    );
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    id: String,
    model: String,
    calculation: String,
    components: Vec<String>,
    mole_fractions: Vec<f64>,
    #[serde(rename = "temperature_K", alias = "temperature_k")]
    temperature: Option<f64>,
    #[serde(
        rename = "pressure_Pa",
        alias = "pressure_pa",
        alias = "pressure_Pa_absolute"
    )]
    pressure: Option<f64>,
    #[serde(rename = "enthalpy_J_per_mol", alias = "enthalpy_j_per_mol")]
    enthalpy: Option<f64>,
    #[serde(rename = "entropy_J_per_mol_K", alias = "entropy_j_per_mol_k")]
    entropy: Option<f64>,
    root: Option<String>,
}

pub(super) fn calculate(input: &str) -> Result<Value, Box<dyn std::error::Error>> {
    let case: Input = serde_json::from_str(input)?;
    let package =
        RefrigerantPackage::new(&case.components, RefrigerantPackage::TEMPERATURE_RANGE_K)?;
    let x = &case.mole_fractions;
    let op = case.calculation.as_str();
    if case.root.is_some() && op != "homogeneous" {
        return Err("Only homogeneous evaluation takes a phase root".into());
    }
    let equilibrium = match (
        op,
        case.temperature,
        case.pressure,
        case.enthalpy,
        case.entropy,
    ) {
        ("homogeneous", Some(t), Some(p), None, None) => {
            let root = match case.root.as_deref() {
                Some("liquid") => RootSelection::SmallestVolume,
                Some("vapor") => RootSelection::LargestVolume,
                Some("minimum-gibbs") => RootSelection::MinimumGibbs,
                _ => return Err("Specify liquid, vapor or minimum-gibbs for the root".into()),
            };
            let state = package.homogeneous(x, t, p, root)?;
            return Ok(
                json!({"case":case.id,"calculation":op,"components":case.components,"mole_fractions":x,"root":case.root,"state":state_json(&state)}),
            );
        }
        ("bubble-pressure" | "dew-pressure", Some(_), None, None, None)
        | ("bubble-temperature" | "dew-temperature", None, Some(_), None, None) => {
            let kind = if op.starts_with("bubble") {
                SaturationKind::Bubble
            } else {
                SaturationKind::Dew
            };
            let sat = if let Some(t) = case.temperature {
                package.saturation_pressure(x, t, kind)?
            } else {
                package.saturation_temperature(x, case.pressure.ok_or("Missing pressure")?, kind)?
            };
            return Ok(
                json!({"case":case.id,"calculation":op,"components":case.components,
                "temperature_K":sat.temperature_k,"pressure_Pa_absolute":sat.pressure_pa,
                "liquid":state_json(&sat.liquid),"vapor":state_json(&sat.vapor),
                "max_abs_ln_fugacity_residual":sat.max_ln_fugacity_residual,"iterations":sat.iterations}),
            );
        }
        ("tp-flash", Some(t), Some(p), None, None) => package.tp(x, t, p)?,
        ("ph-flash", None, Some(p), Some(h), None) => package.ph(x, p, h)?,
        ("ps-flash", None, Some(p), None, Some(s)) => package.ps(x, p, s)?,
        _ => {
            return Err(format!(
                "Invalid {} inputs for {op}. Specify exactly the independent state variables.",
                case.model
            )
            .into());
        }
    };
    let mut result = equilibrium_json(&case.id, op, &case.components, x, &equilibrium);
    result["entropy_J_per_mol_K"] = json!(equilibrium.entropy());
    result["convergence"]["scaled_entropy_residual"] =
        json!(equilibrium.convergence.scaled_entropy_residual);
    Ok(result)
}
