use property_packages::{
    EosCgKnockoutPackage, FlowsheetPackage, ReactiveMeaPackage, RootSelection,
};
use serde_json::{Value, json};

use super::{
    Case,
    package_output::{equilibrium_json, state_json},
};

pub(super) fn calculate(case: Case) -> Result<Value, Box<dyn std::error::Error>> {
    if case.kij.is_some()
        || case.interaction_source.is_some()
        || case.saturation_temperature_bounds_k.is_some()
        || case.saturation_pressure_bounds_pa.is_some()
        || case.envelope_step_k.is_some()
        || case.envelope_maximum_points.is_some()
    {
        return Err(format!(
            "{} uses embedded parameters and rejects cubic and saturation inputs",
            case.model
        )
        .into());
    }
    let package: Box<dyn FlowsheetPackage> = if case.model == EosCgKnockoutPackage::LABEL {
        Box::new(EosCgKnockoutPackage::new(
            case.components.clone(),
            EosCgKnockoutPackage::TEMPERATURE_RANGE_K,
        )?)
    } else {
        Box::new(ReactiveMeaPackage::new(
            case.components.clone(),
            ReactiveMeaPackage::TEMPERATURE_RANGE_K,
        )?)
    };
    let x = &case.mole_fractions;
    let p = case
        .pressure_pa
        .ok_or_else(|| format!("{} requires pressure_Pa", case.model))?;
    let calculation = case.calculation.as_deref().unwrap_or("homogeneous");
    let temperature = || {
        case.temperature_k
            .ok_or_else(|| format!("{} requires temperature_K", case.model))
    };
    if calculation == "homogeneous" {
        if case.enthalpy_j_per_mol.is_some() {
            return Err("Homogeneous phase evaluation expects temperature, not enthalpy".into());
        }
        let (root, phase) = match case.root.as_deref() {
            Some("liquid") => (RootSelection::SmallestVolume, "liquid"),
            Some("vapor") => (RootSelection::LargestVolume, "vapor"),
            _ => {
                return Err(
                    format!("{} homogeneous root must be liquid or vapor", case.model).into(),
                );
            }
        };
        let state = package.homogeneous(x, temperature()?, p, root)?;
        return Ok(json!({
            "case": case.id,
            "calculation": calculation,
            "components": case.components,
            "mole_fractions": x,
            "phase": phase,
            "state": state_json(&state),
        }));
    }
    if case.root.is_some() {
        return Err("Root is not an input of an equilibrium flash".into());
    }
    let equilibrium = match calculation {
        "tp-flash" if case.enthalpy_j_per_mol.is_none() => package.tp(x, temperature()?, p)?,
        "ph-flash" if case.temperature_k.is_none() => package.ph(
            x,
            p,
            case.enthalpy_j_per_mol
                .ok_or_else(|| format!("{} PH requires enthalpy_J_per_mol", case.model))?,
        )?,
        "tp-flash" | "ph-flash" => {
            return Err("Specify temperature for TP or enthalpy for PH".into());
        }
        _ => {
            return Err(
                format!("{} supports homogeneous, tp-flash and ph-flash", case.model).into(),
            );
        }
    };
    Ok(equilibrium_json(
        &case.id,
        calculation,
        &case.components,
        x,
        &equilibrium,
    ))
}
