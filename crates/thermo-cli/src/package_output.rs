//! Common phase and equilibrium output for flowsheet property packages.
use super::phase_label;
use property_packages::PhaseProperties;
use serde_json::{Value, json};

pub(super) fn equilibrium_json(
    id: &str,
    calculation: &str,
    components: &[String],
    x: &[f64],
    equilibrium: &property_packages::EquilibriumState,
) -> Value {
    let phases: Vec<_> = equilibrium
        .phases
        .iter()
        .map(|phase| {
            let mut result = json!({
                "phase": phase_label(phase.phase),
                "phase_fraction": phase.phase_fraction,
                "mole_fractions": phase.composition,
                "state": state_json(&phase.state),
            });
            if let Some(speciation) = &phase.speciation {
                result["speciation"] = json!(speciation);
            }
            result
        })
        .collect();
    json!({
        "case": id,
        "calculation": calculation,
        "components": components,
        "feed_mole_fractions": x,
        "temperature_K": equilibrium.temperature_k,
        "pressure_Pa_absolute": equilibrium.pressure_pa,
        "enthalpy_J_per_mol": equilibrium.enthalpy(),
        "molar_vapor_fraction": equilibrium.vapor_fraction(),
        "phase_count": phases.len(),
        "phases": phases,
        "convergence": {
            "iterations": equilibrium.iterations,
            "max_abs_ln_fugacity_residual": equilibrium.convergence.max_ln_fugacity_residual,
            "max_abs_component_balance_residual": equilibrium.convergence.max_component_balance_residual,
            "scaled_energy_residual": equilibrium.convergence.scaled_energy_residual,
        },
        "diagnostics": equilibrium.diagnostics.iter().map(|d| json!({
            "code": d.code, "message": d.message,
        })).collect::<Vec<_>>(),
    })
}

pub(super) fn state_json(s: &PhaseProperties) -> Value {
    let mut result = json!({
        "temperature_K": s.temperature_k,
        "pressure_Pa_absolute": s.pressure_pa,
        "Z": s.compressibility,
        "molar_volume_m3_per_mol": s.molar_volume,
        "mass_density_kg_per_m3": s.mass_density,
        "ln_fugacity_coefficients": s.ln_fugacity_coefficients,
        "enthalpy_J_per_mol": s.enthalpy,
        "residual_enthalpy_J_per_mol": s.residual_enthalpy,
        "entropy_J_per_mol_K": s.entropy,
        "cp_J_per_mol_K": s.cp,
        "provenance": {
            "model": {"id": s.model.identifier, "implementation": s.model.implementation_version, "formulation": s.model.formulation},
            "data": {"id": s.data.identifier, "version": s.data.version, "source": s.data.source},
            "caloric_reference": {"id": s.caloric_reference.identifier, "definition": s.caloric_reference.definition},
            "validity": format!("{:?}", s.validity),
        },
    });
    if let Some(cv) = s.cv {
        result["cv_J_per_mol_K"] = json!(cv);
    }
    if let Some(speed) = s.speed_of_sound {
        result["speed_of_sound_m_per_s"] = json!(speed);
    }
    result
}
