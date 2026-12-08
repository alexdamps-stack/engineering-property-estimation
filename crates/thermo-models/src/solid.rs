//! Incompressible dry-solid caloric properties.

use thermo_data::{REFERENCE_TEMPERATURE, SolidPropertyInput, solid_shomate};
use thermo_types::CalculationError;

pub const SOLID_ENTHALPY_REFERENCE: &str =
    "Sensible enthalpy relative to pure solid at 298.15 K and 1 bar";
/// Bump for changes to the solid method or its enthalpy reference.
pub const SOLID_PROPERTIES_REVISION: &str = "solid-properties-v1";

#[derive(Debug, Clone, PartialEq)]
pub struct SolidProperties {
    pub sensible_enthalpy_j_kg: f64,
    pub cp_j_kg_k: f64,
    pub density_kg_m3: Option<f64>,
    pub formation_enthalpy_j_kg: Option<f64>,
    pub temperature_range_k: [f64; 2],
    pub method: &'static str,
    pub source: String,
    pub data_version: String,
}

/// The dry phase carries sensible enthalpy. Reaction accounting may use the
/// separately reported formation enthalpy when species inventories change.
pub fn solid_properties(
    id: &str,
    input: Option<&SolidPropertyInput>,
    temperature_k: f64,
) -> Result<SolidProperties, CalculationError> {
    let check_temperature = |[lo, hi]: [f64; 2]| {
        if (lo..=hi).contains(&temperature_k) {
            Ok(())
        } else {
            Err(CalculationError::OutsideValidityDomain(format!(
                "{id} solid properties require {lo}–{hi} K (got {temperature_k} K)"
            )))
        }
    };
    if let Some(data) = input {
        if !data.is_valid() {
            return Err(CalculationError::MissingParameter(format!(
                "{id} needs a solid property source, positive heat capacity and a valid temperature interval including 298.15 K"
            )));
        }
        check_temperature(data.temperature_range_k)?;
        return Ok(SolidProperties {
            sensible_enthalpy_j_kg: data.cp_j_kg_k * (temperature_k - REFERENCE_TEMPERATURE),
            cp_j_kg_k: data.cp_j_kg_k,
            density_kg_m3: data.density_kg_m3,
            formation_enthalpy_j_kg: data.formation_enthalpy_j_kg,
            temperature_range_k: data.temperature_range_k,
            method: "Constant solid heat capacity v1 (specified)",
            source: data.source.clone(),
            data_version: "project specification".into(),
        });
    }
    let data = solid_shomate(id)
        .ok_or_else(|| CalculationError::MissingParameter(format!("solid properties for {id}")))?;
    check_temperature(data.temperature_range_k)?;
    let [a, b, c, d, e] = data.coefficients;
    let primitive =
        |t: f64| a * t + b * t.powi(2) / 2.0 + c * t.powi(3) / 3.0 + d * t.powi(4) / 4.0 - e / t;
    let t = temperature_k / 1000.0;
    Ok(SolidProperties {
        sensible_enthalpy_j_kg: 1000.0 * (primitive(t) - primitive(REFERENCE_TEMPERATURE / 1000.0))
            / data.molar_mass_kg_mol,
        cp_j_kg_k: (a + b * t + c * t.powi(2) + d * t.powi(3) + e / t.powi(2))
            / data.molar_mass_kg_mol,
        density_kg_m3: data.density_kg_m3,
        formation_enthalpy_j_kg: Some(data.formation_enthalpy_j_mol / data.molar_mass_kg_mol),
        temperature_range_k: data.temperature_range_k,
        method: "Solid Shomate v1",
        source: data.source.into(),
        data_version: data.version.into(),
    })
}
