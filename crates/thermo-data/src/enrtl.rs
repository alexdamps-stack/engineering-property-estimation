//! Versioned interaction data for the aqueous Chen–Evans eNRTL model.
//! See `data/source-extracts/enrtl-chen-evans-nacl-v1.md` for source locators.

use thermo_types::DataMetadata;

pub mod mixed;

/// Isothermal, completely dissociated NaCl in water. All entries are explicit.
pub struct EnrtlNaclParameters {
    /// Water, cation, anion, in that order.
    pub species_ids: [&'static str; 3],
    pub temperature_k: f64,
    pub pressure_pa: f64,
    pub max_salt_molality: f64,
    pub water_molar_mass_kg_per_mol: f64,
    pub tau_water_salt: f64,
    pub tau_salt_water: f64,
    pub alpha: f64,
    pub pdh_closest_approach: f64,
    /// Chen et al. (1982), Eq. 29. Order follows the equation.
    pub water_a_phi_coefficients: [f64; 6],
    pub water_a_phi_reference_temperature_k: f64,
}

impl EnrtlNaclParameters {
    pub fn metadata(&self) -> DataMetadata {
        DataMetadata {
            identifier: "aqueous-enrtl-chen-evans-nacl".into(),
            version: "1.0.0".into(),
            source: concat!(
                "Chen and Evans (1986), Table 1, doi:10.1002/aic.690320311; ",
                "Chen et al. (1982), Eq. 29, doi:10.1002/aic.690280410; ",
                "data/source-extracts/enrtl-chen-evans-nacl-v1.md"
            )
            .into(),
        }
    }
}

pub static ENRTL_NACL_V1: EnrtlNaclParameters = EnrtlNaclParameters {
    species_ids: ["aqueous:water", "aqueous:sodium-ion", "aqueous:chloride"],
    temperature_k: 298.15,
    pressure_pa: 101_325.0,
    max_salt_molality: 6.0,
    water_molar_mass_kg_per_mol: 0.018_015_268,
    tau_water_salt: 9.0234,
    tau_salt_water: -4.5916,
    alpha: 0.2,
    pdh_closest_approach: 14.9,
    water_a_phi_coefficients: [
        -61.44534,
        2.864468,
        183.5379,
        -0.6820223,
        0.0007875695,
        58.95788,
    ],
    water_a_phi_reference_temperature_k: 273.15,
};
