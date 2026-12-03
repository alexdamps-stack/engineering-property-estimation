//! NRTL-IG (NRTL liquid + ideal-gas vapor) CLI cases. Interactions come only from
//! the embedded dataset; a missing pair or pure-liquid correlation is an error.
use crate::{Case, phase_label};
use serde::Deserialize;
use serde_json::{Value, json};
use thermo_data::{AqueousHenryDatabase, ComponentDatabase, LiquidDatabase};
use thermo_models::{
    ActivityModel, ActivityPhaseState, HENRY_TEMPERATURE_RANGE_K,
    INFERRED_REGRESSION_INTERVAL_CODE, INFERRED_REGRESSION_INTERVAL_WARNING, VaporModel,
};
use thermo_solvers::{
    ActivityFlashPhase, ActivityOptions, ActivitySaturation, activity_bubble_pressure,
    activity_bubble_temperature, activity_dew_pressure, activity_dew_temperature,
    activity_ph_flash, activity_tp_flash,
};
use thermo_types::{
    ComponentId, Composition, CompositionBasis, Diagnostic, DiagnosticSeverity,
    NormalizationPolicy, Pressure, Temperature, ValidityStatus,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub(crate) fn henry_coefficient(input: &str) -> Result<Value> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct HenryCase {
        id: String,
        calculation: String,
        component: String,
        #[serde(rename = "temperature_K")]
        temperature_k: f64,
    }

    let case: HenryCase = serde_json::from_str(input)?;
    let database = AqueousHenryDatabase::embedded()?;
    let component_db = ComponentDatabase::embedded()?;
    let component = component_db.get(&case.component)?;
    let record = database.get(component.id())?;
    let temperature = Temperature::new(case.temperature_k)?;
    let provenance = database.metadata();
    Ok(json!({
        "case": case.id, "calculation": case.calculation,
        "component": component.id(), "cas": component.cas(), "solvent": "water",
        "temperature_K": temperature.value(),
        "Hscp_mol_per_m3_Pa": record.solubility(temperature)?,
        "d_ln_Hscp_d_inverse_T_K": record.slope_kelvin(),
        "available_for_molecular_flash": record.phase_equilibrium(),
        "reference": record.reference(), "reference_key": record.reference_key(),
        "source_type": record.source_type(),
        "data": {"id":provenance.identifier,"version":provenance.version,"source":provenance.source},
    }))
}

fn state_json(s: &ActivityPhaseState) -> Value {
    json!({
        "ln_fugacity_coefficients": s.ln_fugacity_coefficients,
        "ln_activity_coefficients": s.excess.as_ref().map(|e| e.ln_activity_coefficients.clone()),
        "excess_enthalpy_J_per_mol": s.excess.as_ref().map(|e| e.excess_enthalpy),
        "enthalpy_J_per_mol": s.enthalpy, "entropy_J_per_mol_K": s.entropy,
        "gibbs_energy_J_per_mol": s.gibbs_energy, "cp_J_per_mol_K": s.cp,
        "molar_volume_m3_per_mol": s.molar_volume, "mass_density_kg_per_m3": s.mass_density,
        "validity": validity(s.validity),
        "nrtl_regression_interval_inferred": s.inferred_regression_interval,
    })
}

/// Diagnostic entries for a saturation result whose liquid rests on an inferred
/// NRTL regression interval (flashes carry the solver's own diagnostic).
fn saturation_diagnostics(inferred: bool) -> Vec<Value> {
    if !inferred {
        return Vec::new();
    }
    vec![json!({
        "code": INFERRED_REGRESSION_INTERVAL_CODE,
        "severity": format!("{:?}", DiagnosticSeverity::Warning),
        "message": INFERRED_REGRESSION_INTERVAL_WARNING,
    })]
}

fn validity(v: ValidityStatus) -> &'static str {
    match v {
        ValidityStatus::WithinDeclaredDomain => "within NRTL regression temperature interval",
        ValidityStatus::Extrapolated => {
            "NRTL parameters extrapolated outside their regression temperature interval"
        }
        ValidityStatus::Unassessed => {
            "NRTL regression interval not assessed (no interval, or no interacting pair present)"
        }
    }
}

fn phases_json(phases: &[ActivityFlashPhase]) -> Vec<Value> {
    phases
        .iter()
        .map(|ph| {
            let mut v = state_json(&ph.state);
            v["label"] = json!(phase_label(ph.phase));
            v["molar_phase_fraction"] = json!(ph.phase_fraction);
            v["mole_fractions"] = json!(ph.composition);
            v
        })
        .collect()
}

fn provenance(model: &ActivityModel) -> Result<Value> {
    let m = model.metadata();
    let c = ActivityModel::caloric_reference();
    let data = |d: thermo_types::DataMetadata| json!({"id":d.identifier,"version":d.version,"source":d.source});
    let data_json = if model.is_aqueous_henry() {
        data(model.data_metadata().clone())
    } else {
        json!({
            "components": data(ComponentDatabase::embedded()?.metadata()),
            "liquid_and_nrtl": data(LiquidDatabase::embedded()?.metadata()),
        })
    };
    Ok(json!({
        "model":{"id":m.identifier,"implementation":m.implementation_version,"formulation":m.formulation},
        "data":data_json,
        "caloric_reference":{"id":c.identifier,"definition":c.definition},
    }))
}

fn diagnostics(d: &[Diagnostic]) -> Vec<Value> {
    d.iter()
        .map(|d| json!({"code":d.code,"severity":format!("{:?}",d.severity),"message":d.message}))
        .collect()
}

fn saturation_json(
    case: &Case,
    kind: &str,
    s: &ActivitySaturation,
    model: &ActivityModel,
) -> Result<Value> {
    if model.is_aqueous_henry() {
        return Ok(json!({
            "case": case.id, "calculation": kind, "components": case.components,
            "temperature_K": s.temperature_k, "pressure_Pa_absolute": s.pressure_pa,
            "liquid_mole_fractions": s.liquid, "vapor_mole_fractions": s.vapor,
            "convergence": {"iterations": s.iterations, "max_abs_ln_fugacity_residual": s.max_ln_fugacity_residual},
            "provenance": provenance(model)?,
        }));
    }
    // NRTL validity of the saturated liquid (feed for bubble, incipient for dew).
    let liquid = model
        .nrtl()
        .excess_at(Temperature::new(s.temperature_k)?, &s.liquid)?;
    let (liquid_validity, inferred) = (liquid.validity, liquid.inferred_regression_interval);
    Ok(json!({
        "case": case.id, "calculation": kind, "components": case.components,
        "temperature_K": s.temperature_k, "pressure_Pa_absolute": s.pressure_pa,
        "liquid_mole_fractions": s.liquid, "vapor_mole_fractions": s.vapor,
        "convergence": {"iterations": s.iterations, "max_abs_ln_fugacity_residual": s.max_ln_fugacity_residual},
        "incipient_phase": if kind.starts_with("bubble") { "vapor" } else { "liquid" },
        "liquid_validity": validity(liquid_validity),
        "liquid_nrtl_regression_interval_inferred": inferred,
        "provenance": provenance(model)?,
        "diagnostics": saturation_diagnostics(inferred),
    }))
}

pub(crate) fn calculate(case: Case) -> Result<Value> {
    let is_henry = case.model == "Aqueous-Henry-IG";
    if case.kij.is_some() || case.interaction_source.is_some() {
        return Err(format!(
            "{} takes data from embedded sources; omit kij and interaction_source",
            case.model
        )
        .into());
    }
    if case.root.is_some() && !(is_henry && case.calculation.as_deref() == Some("homogeneous")) {
        return Err("root is not an input of NRTL-IG calculations; omit it".into());
    }
    let entries = case
        .components
        .iter()
        .zip(&case.mole_fractions)
        .map(|(id, x)| Ok((ComponentId::new(id)?, *x)))
        .collect::<std::result::Result<_, thermo_types::InputError>>()?;
    let composition = Composition::new(
        CompositionBasis::Mole,
        entries,
        NormalizationPolicy::RequireUnitSum,
    )?;
    let model = if is_henry {
        ActivityModel::aqueous_henry(&composition)?
    } else {
        ActivityModel::from_databases(
            &ComponentDatabase::embedded()?,
            &LiquidDatabase::embedded()?,
            &composition,
            VaporModel::IdealGas,
        )?
    };
    let o = if is_henry {
        let [minimum_temperature_k, maximum_temperature_k] = HENRY_TEMPERATURE_RANGE_K;
        ActivityOptions {
            minimum_temperature_k,
            maximum_temperature_k,
            ..ActivityOptions::default()
        }
    } else {
        ActivityOptions::default()
    };
    let calculation = case.calculation.as_deref().unwrap_or("homogeneous");
    let temperature = || -> Result<Temperature> {
        Ok(Temperature::new(
            case.temperature_k.ok_or("temperature_K is required")?,
        )?)
    };
    let pressure = || -> Result<Pressure> {
        Ok(Pressure::new(
            case.pressure_pa.ok_or("pressure_Pa is required")?,
        )?)
    };
    let enthalpy_only_ph = |name: &str| -> Result<()> {
        if case.enthalpy_j_per_mol.is_some() {
            return Err(format!("enthalpy_J_per_mol is not an input of {name}").into());
        }
        Ok(())
    };
    match calculation {
        "homogeneous" if is_henry => {
            enthalpy_only_ph(calculation)?;
            let (t, p) = (temperature()?, pressure()?);
            let state = match case.root.as_deref() {
                Some("smallest-volume") => model.liquid(t, p)?,
                Some("largest-volume") => model.vapor(t, p)?,
                _ => return Err("Aqueous-Henry-IG homogeneous root must be smallest-volume or largest-volume".into()),
            };
            Ok(json!({
                "case":case.id, "calculation":calculation,"components":case.components,
                "mole_fractions":model.fractions(),"temperature_K":t.value(),"pressure_Pa_absolute":p.value(),
                "label":phase_label(state.phase),"properties":state_json(&state),"provenance":provenance(&model)?,
            }))
        }
        "bubble-pressure" | "dew-pressure" => {
            enthalpy_only_ph(calculation)?;
            if case.pressure_pa.is_some() {
                return Err(format!("pressure is an output of {calculation}; omit pressure_Pa").into());
            }
            let t = temperature()?;
            let s = if calculation == "bubble-pressure" {
                activity_bubble_pressure(&model, t)?
            } else {
                activity_dew_pressure(&model, t, o)?
            };
            saturation_json(&case, calculation, &s, &model)
        }
        "bubble-temperature" | "dew-temperature" => {
            enthalpy_only_ph(calculation)?;
            if case.temperature_k.is_some() {
                return Err(format!("temperature is an output of {calculation}; omit temperature_K").into());
            }
            let p = pressure()?;
            let s = if calculation == "bubble-temperature" {
                activity_bubble_temperature(&model, p, o)?
            } else {
                activity_dew_temperature(&model, p, o)?
            };
            saturation_json(&case, calculation, &s, &model)
        }
        "tp-flash" => {
            enthalpy_only_ph(calculation)?;
            let r = activity_tp_flash(&model, temperature()?, pressure()?, o)?;
            Ok(json!({
                "case": case.id, "calculation": "tp-flash", "components": case.components,
                "feed_mole_fractions": model.fractions(),
                "temperature_K": r.temperature_k, "pressure_Pa_absolute": r.pressure_pa,
                "enthalpy_J_per_mol": r.enthalpy(), "phase_count": r.phases.len(),
                "molar_vapor_fraction": r.vapor_fraction(),
                "bubble_pressure_Pa": (!is_henry).then_some(r.bubble_pressure_pa),
                "dew_pressure_Pa": (!is_henry).then_some(r.dew_pressure_pa),
                "phases": phases_json(&r.phases),
                "convergence": {"successive_substitution_iterations": r.iterations,
                    "max_abs_ln_fugacity_residual": r.max_ln_fugacity_residual,
                    "max_abs_component_balance_residual": r.max_component_balance_residual},
                "liquid_stability_finite_trials": r.liquid_stability.as_ref().map(|s| s.stable_in_trials),
                "nrtl_regression_interval_inferred": r.inferred_regression_interval,
                "provenance": provenance(&model)?,
                "diagnostics": diagnostics(&r.diagnostics),
            }))
        }
        "ph-flash" => {
            if case.temperature_k.is_some() {
                return Err("temperature_K is an output of ph-flash; omit it".into());
            }
            let h = case.enthalpy_j_per_mol.ok_or("ph-flash requires enthalpy_J_per_mol")?;
            let r = activity_ph_flash(&model, pressure()?, h, o)?;
            Ok(json!({
                "case": case.id, "calculation": "ph-flash", "components": case.components,
                "feed_mole_fractions": model.fractions(),
                "temperature_K": r.temperature_k, "pressure_Pa_absolute": r.pressure_pa,
                "target_enthalpy_J_per_mol": r.target_enthalpy, "enthalpy_J_per_mol": r.enthalpy,
                "bubble_temperature_K": r.bubble_temperature_k, "dew_temperature_K": r.dew_temperature_k,
                "phase_count": r.phases.len(), "phases": phases_json(&r.phases),
                "convergence": {"temperature_iterations": r.iterations,
                    "scaled_energy_residual": r.scaled_energy_residual, "energy_scale_J_per_mol": r.energy_scale},
                "nrtl_regression_interval_inferred": r.inferred_regression_interval,
                "provenance": provenance(&model)?,
                "diagnostics": diagnostics(&r.diagnostics),
            }))
        }
        other => Err(format!(
            "{} calculation must be tp-flash, ph-flash, bubble-pressure, dew-pressure, bubble-temperature or dew-temperature (got {other})", case.model
        )
        .into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn case(json: &str) -> Case {
        serde_json::from_str(json).unwrap()
    }

    fn warnings(out: &Value) -> usize {
        out["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|d| {
                d["code"] == INFERRED_REGRESSION_INTERVAL_CODE
                    && d["severity"] == "Warning"
                    && d["message"] == INFERRED_REGRESSION_INTERVAL_WARNING
            })
            .count()
    }

    #[test]
    fn inferred_regression_interval_is_reported() {
        let tp = include_str!("../../../examples/nrtl-tp-flash-methanol-water.json");
        let out = crate::calculate(case(tp)).unwrap();
        assert_eq!(out["nrtl_regression_interval_inferred"], true);
        assert_eq!(warnings(&out), 1);
        for phase in out["phases"].as_array().unwrap() {
            let liquid = phase["label"] != "vapor";
            assert_eq!(
                phase["nrtl_regression_interval_inferred"], liquid,
                "{phase}"
            );
        }
        let mut ph = case(tp);
        ph.calculation = Some("ph-flash".into());
        ph.temperature_k = None;
        ph.enthalpy_j_per_mol = out["enthalpy_J_per_mol"].as_f64();
        let out = crate::calculate(ph).unwrap();
        assert_eq!(out["nrtl_regression_interval_inferred"], true);
        assert_eq!(warnings(&out), 1);
        let bubble = include_str!("../../../examples/nrtl-bubble-temperature-methanol-water.json");
        let out = crate::calculate(case(bubble)).unwrap();
        assert_eq!(out["liquid_nrtl_regression_interval_inferred"], true);
        assert_eq!(warnings(&out), 1);
        // A pure feed has no interacting pair, so no interval and no warning.
        let mut pure = case(bubble);
        pure.mole_fractions = vec![1.0, 0.0];
        let out = crate::calculate(pure).unwrap();
        assert_eq!(out["liquid_nrtl_regression_interval_inferred"], false);
        assert_eq!(warnings(&out), 0);
        let mut pure = case(tp);
        pure.mole_fractions = vec![1.0, 0.0];
        pure.temperature_k = Some(320.0);
        let out = crate::calculate(pure).unwrap();
        assert_eq!(out["nrtl_regression_interval_inferred"], false);
        assert_eq!(warnings(&out), 0);
    }

    #[test]
    fn nrtl_examples_and_schema_failures() {
        let tp = include_str!("../../../examples/nrtl-tp-flash-methanol-water.json");
        let result = crate::calculate(case(tp)).unwrap();
        assert_eq!(result["phase_count"], 2);
        assert!(
            result["convergence"]["max_abs_ln_fugacity_residual"]
                .as_f64()
                .unwrap()
                <= 1e-10
        );
        let mut ph = case(tp);
        ph.calculation = Some("ph-flash".into());
        ph.temperature_k = None;
        ph.enthalpy_j_per_mol = result["enthalpy_J_per_mol"].as_f64();
        let out = crate::calculate(ph).unwrap();
        assert!((out["temperature_K"].as_f64().unwrap() - 355.0).abs() < 1e-7);
        let bubble = include_str!("../../../examples/nrtl-bubble-temperature-methanol-water.json");
        let out = crate::calculate(case(bubble)).unwrap();
        let t = out["temperature_K"].as_f64().unwrap();
        assert!(t > 337.0 && t < 374.0);
        for invalid in [
            tp.replace(
                "\"model\": \"NRTL-IG\"",
                "\"model\": \"NRTL-IG\", \"kij\": [[0,0],[0,0]]",
            ),
            tp.replace(
                "\"model\": \"NRTL-IG\"",
                "\"model\": \"NRTL-IG\", \"root\": \"minimum-gibbs\"",
            ),
            tp.replace("\"tp-flash\"", "\"homogeneous\""),
            tp.replace("\"methanol\"", "\"ethane\""),
            bubble.replace("\"pressure_Pa\": 101325.0", "\"temperature_K\": 350.0"),
        ] {
            assert!(
                serde_json::from_str::<Case>(&invalid)
                    .map(crate::calculate)
                    .is_ok_and(|r| r.is_err()),
                "{invalid}"
            );
        }
    }
}
