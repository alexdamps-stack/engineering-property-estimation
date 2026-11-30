//! Pure-component inputs for petroleum liquid-equivalent TBP curves (#190).
//! Selected NIST Chemistry WebBook SRD 69 fluid-property evaluations, identified
//! by CAS. See `data/source-extracts/petroleum-light-ends.md` for sources and basis.

/// Pure light-end boiling point at 101 325 Pa and saturated-liquid molar
/// density at 60 °F (288.705555… K, each fluid at its own vapor pressure).
#[derive(Debug, Clone, Copy)]
pub struct PetroleumLightEnd {
    pub normal_boiling_point_k: f64,
    pub saturated_liquid_molar_density_mol_m3: f64,
}

/// Qualified TBP inputs, matched to a database component by CAS number.
pub fn petroleum_light_end(cas: &str) -> Option<PetroleumLightEnd> {
    let (normal_boiling_point_k, saturated_liquid_molar_density_mol_m3) = match cas {
        "74-84-0" => (184.568_588, 11_837.244_2), // ethane
        "74-98-6" => (231.036_248, 11_490.649_3), // propane
        _ => return None,
    };
    Some(PetroleumLightEnd {
        normal_boiling_point_k,
        saturated_liquid_molar_density_mol_m3,
    })
}
