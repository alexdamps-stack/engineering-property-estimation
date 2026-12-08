//! Caloric parameters for identified solid constituents.

use serde::{Deserialize, Serialize};

/// Project-supplied constant-property approximation at the specified temperature range.
/// Formation enthalpy, when supplied, is for the solid at 298.15 K and 1 bar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SolidPropertyInput {
    pub source: String,
    pub temperature_range_k: [f64; 2],
    pub cp_j_kg_k: f64,
    pub density_kg_m3: Option<f64>,
    pub formation_enthalpy_j_kg: Option<f64>,
}

impl SolidPropertyInput {
    pub fn numbers(&self) -> impl Iterator<Item = f64> + '_ {
        self.temperature_range_k
            .into_iter()
            .chain([self.cp_j_kg_k])
            .chain(self.density_kg_m3)
            .chain(self.formation_enthalpy_j_kg)
    }

    pub fn is_valid(&self) -> bool {
        let [lo, hi] = self.temperature_range_k;
        self.numbers().all(f64::is_finite)
            && !self.source.trim().is_empty()
            && lo > 0.0
            && lo <= super::REFERENCE_TEMPERATURE
            && hi >= super::REFERENCE_TEMPERATURE
            && hi > lo
            && self.cp_j_kg_k > 0.0
            && self.density_kg_m3.is_none_or(|rho| rho > 0.0)
    }
}

/// Embedded standard-pressure Shomate data in molar SI units.
pub struct SolidShomate {
    pub coefficients: [f64; 5],
    pub molar_mass_kg_mol: f64,
    pub temperature_range_k: [f64; 2],
    pub formation_enthalpy_j_mol: f64,
    pub density_kg_m3: Option<f64>,
    pub source: &'static str,
    pub version: &'static str,
}

pub fn solid_shomate(id: &str) -> Option<SolidShomate> {
    match id {
        "calcium_oxide" => Some(SolidShomate {
            coefficients: [49.95403, 4.887916, -0.352056, 0.046187, -0.825097],
            molar_mass_kg_mol: 0.056077,
            temperature_range_k: [298.0, 3200.0],
            formation_enthalpy_j_mol: -635_090.0,
            density_kg_m3: None,
            source: "NIST Chemistry WebBook SRD 69, Chase (1998), CaO(s), CAS 1305-78-8",
            version: "nist-janaf-cao-v1",
        }),
        super::kcl_water::KCL_COMPONENT_ID => Some(SolidShomate {
            coefficients: [35.41597, 70.03472, -91.38233, 52.52426, 0.153460],
            molar_mass_kg_mol: super::kcl_water::KCL_MOLAR_MASS_KG_MOL,
            temperature_range_k: super::kcl_water::KCL_BRINE_TEMPERATURE_RANGE_K,
            formation_enthalpy_j_mol: -436_684.1,
            density_kg_m3: Some(super::kcl_water::KCL_MOLAR_MASS_KG_MOL / 37.532e-6),
            source: "NIST Chemistry WebBook SRD 69, Chase (1998), KCl(cr), CAS 7447-40-7; USGS TEI-821 Table 2.3 room-temperature molar volume",
            version: "nist-janaf-kcl-usgs-volume-v1",
        }),
        _ => None,
    }
}
