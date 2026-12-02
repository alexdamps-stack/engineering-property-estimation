//! Inputs for the Akula et al. mixed-solvent eNRTL excess Gibbs potential.

use thermo_types::{ComponentId, DataMetadata};

/// Pure-solvent inputs for Appendix A mixing rules and B14 / D7 correlations.
#[derive(Debug, Clone, Copy)]
pub struct EnrtlSolventProperties {
    pub molar_mass_kg_per_mol: f64,
    /// `[A, B (K), C (K)]` in ε = A + B(1/T − 1/C).
    pub dielectric: [f64; 3],
    /// `[a, b, c]` for pure-solvent mass density (kg/m³) = aT² + bT + c.
    pub density_kg_per_m3: [f64; 3],
}

#[derive(Debug, Clone, Copy)]
pub enum EnrtlSpeciesRole {
    /// Pure-liquid standard state. Electrostatic properties are required
    /// for each solvent in datasets containing ions.
    Solvent(Option<EnrtlSolventProperties>),
    /// Neutral solute, referenced to infinite dilution in pure water.
    HenrySolute,
    /// Nonzero signed integer charge. Infinite dilution in pure water.
    Ion(i8),
}

#[derive(Debug, Clone)]
pub struct EnrtlSpecies {
    pub id: ComponentId,
    pub role: EnrtlSpeciesRole,
}

/// A molecule or a charge-pair site. Indices address the true-species list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum EnrtlSite {
    Molecule(usize),
    IonPair { cation: usize, anion: usize },
}

/// One directed interaction, with τ = a + b/T. Pair-to-pair rows use b = 0.
/// A pair's self-interaction supplies explicit α and has zero energy.
#[derive(Debug, Clone, Copy)]
pub struct EnrtlInteraction {
    pub from: EnrtlSite,
    pub to: EnrtlSite,
    pub alpha: f64,
    pub a: f64,
    pub b_kelvin: f64,
}

#[derive(Debug, Clone, Copy)]
pub struct EnrtlElectrostatics {
    /// Dimensionless ρ in the mole-fraction PDH term.
    pub closest_approach: f64,
    /// Common Born prefactor in K for the dataset's electrostatic convention.
    /// Multiplies Σ xᵢ zᵢ² (1/ε_mix − 1/ε_water) / T.
    pub born_prefactor_k: f64,
}

/// Evaluation envelope supplied by the parameter author. Pressure is bounded
/// even for records with pressure-independent excess functions.
#[derive(Debug, Clone, Copy)]
pub struct MixedEnrtlDomain {
    pub temperature_k: [f64; 2],
    pub pressure_pa: [f64; 2],
    pub max_ionic_strength_mole_fraction: f64,
}

#[derive(Debug, Clone)]
pub struct MixedEnrtlParameters {
    pub metadata: DataMetadata,
    pub domain: MixedEnrtlDomain,
    pub species: Vec<EnrtlSpecies>,
    pub water_index: usize,
    pub interactions: Vec<EnrtlInteraction>,
    pub electrostatics: Option<EnrtlElectrostatics>,
}

/// Water/MEA W2 molecular limit from Akula et al., Tables 1 and 4.
/// Nominal pressure and the numerical T interval bound this liquid evaluator.
pub fn akula_mea_water_w2() -> MixedEnrtlParameters {
    use EnrtlSite::Molecule;
    MixedEnrtlParameters {
        metadata: DataMetadata {
            identifier: "akula-mea-water-w2".into(),
            version: "1.0.0".into(),
            source: "Akula et al. (2023), doi:10.1002/aic.17935, Tables 1 and 4 (W2)".into(),
        },
        domain: MixedEnrtlDomain {
            temperature_k: [298.15, 363.15],
            pressure_pa: [101_325.0, 101_325.0],
            max_ionic_strength_mole_fraction: 0.0,
        },
        species: ["aqueous:water", "aqueous:monoethanolamine"]
            .into_iter()
            .map(|id| EnrtlSpecies {
                id: ComponentId::new(id).expect("fixed aqueous species ID"),
                role: EnrtlSpeciesRole::Solvent(None),
            })
            .collect(),
        water_index: 0,
        interactions: vec![
            EnrtlInteraction {
                from: Molecule(0),
                to: Molecule(1),
                alpha: 0.2,
                a: -0.5897,
                b_kelvin: 250.6,
            },
            EnrtlInteraction {
                from: Molecule(1),
                to: Molecule(0),
                alpha: 0.2,
                a: 1.998,
                b_kelvin: -1030.0,
            },
        ],
        electrostatics: None,
    }
}
