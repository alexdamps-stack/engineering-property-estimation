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

/// Six-species screening reduction of the DWSIM Plus guide's MEA parameters.
/// The returned interactions require the Chen–Song water-PDH formulation.
pub fn reduced_mea_water_pdh() -> MixedEnrtlParameters {
    use EnrtlSite::{IonPair, Molecule};
    use EnrtlSpeciesRole::{HenrySolute, Ion, Solvent};
    let theta_offset = 298.15;
    let slope = -0.25647;
    let quadratic = -0.00379;
    let water = EnrtlSolventProperties {
        molar_mass_kg_per_mol: 0.01801528,
        dielectric: [78.54, 31989.38, theta_offset],
        density_kg_per_m3: [
            quadratic,
            slope - 2.0 * quadratic * theta_offset,
            997.0474 - slope * theta_offset + quadratic * theta_offset * theta_offset,
        ],
    };
    let carbamate = IonPair {
        cation: 3,
        anion: 4,
    };
    let bicarbonate = IonPair {
        cation: 3,
        anion: 5,
    };
    let sites = [
        Molecule(0),
        Molecule(1),
        Molecule(2),
        carbamate,
        bicarbonate,
    ];
    let mut interactions = Vec::new();
    for from in sites {
        for to in sites {
            let (a, b_kelvin) = match (from, to) {
                (Molecule(0), Molecule(1)) => (0.8270, 1616.5),
                (Molecule(1), Molecule(0)) => (-1.6974, -1422.8),
                (Molecule(0), pair) if pair == carbamate => (8.6390, 4330.6),
                (pair, Molecule(0)) if pair == carbamate => (-4.3474, -1619.4),
                (Molecule(0), pair) if pair == bicarbonate => (6.6966, -3457.6),
                (pair, Molecule(0)) if pair == bicarbonate => (-3.2317, 1691.2),
                (Molecule(i), Molecule(j)) if i == j => continue,
                (Molecule(_), IonPair { .. }) => (8.0, 0.0),
                (IonPair { .. }, Molecule(_)) => (-4.0, 0.0),
                _ => (0.0, 0.0),
            };
            interactions.push(EnrtlInteraction {
                from,
                to,
                alpha: 0.2,
                a: a - b_kelvin / theta_offset,
                b_kelvin,
            });
        }
    }
    let species = [
        ("aqueous:water", Solvent(Some(water))),
        ("aqueous:monoethanolamine", Solvent(None)),
        ("aqueous:carbon-dioxide", HenrySolute),
        ("aqueous:monoethanolammonium", Ion(1)),
        ("aqueous:mea-carbamate", Ion(-1)),
        ("aqueous:bicarbonate", Ion(-1)),
    ]
    .into_iter()
    .map(|(id, role)| EnrtlSpecies {
        id: ComponentId::new(id).expect("fixed aqueous species ID"),
        role,
    })
    .collect();
    MixedEnrtlParameters {
        metadata: DataMetadata {
            identifier: "reduced-mea-chen-song-screening".into(),
            version: "1.0.0".into(),
            source: "DWSIM Plus v11.0.1 guide Eqs. 25–29 and Table 13, six-species reduction"
                .into(),
        },
        domain: MixedEnrtlDomain {
            temperature_k: [303.15, 403.15],
            pressure_pa: [7_000.0, 210_000.0],
            max_ionic_strength_mole_fraction: 0.15,
        },
        species,
        water_index: 0,
        interactions,
        electrostatics: Some(EnrtlElectrostatics {
            closest_approach: 14.9,
            born_prefactor_k: 0.0,
        }),
    }
}

/// Natural log of forward K and its fixed-pressure T derivative on the
/// native eNRTL references. Order is carbamate and bicarbonate formation.
pub fn reduced_mea_reaction_terms(t: thermo_types::Temperature) -> [[f64; 2]; 2] {
    let t = t.value();
    let reciprocal_delta = t.recip() - 298.15_f64.recip();
    let reverse = -1.6974 - 1422.8 * reciprocal_delta;
    let reverse_weight = (-0.2 * reverse).exp();
    let ln_gamma = 0.8270 + 1616.5 * reciprocal_delta + reverse_weight * reverse;
    let gamma_slope = (-1616.5 + 1422.8 * reverse_weight * (1.0 - 0.2 * reverse)) / t.powi(2);
    let ln_10 = std::f64::consts::LN_10;
    let net = 235.482 - 12092.1 / t - 36.7816 * t.ln()
        + ln_10 * (2677.91 / t + 0.3869 + 0.0004277 * t)
        - ln_gamma;
    let slope =
        (12092.1 - ln_10 * 2677.91) / t.powi(2) - 36.7816 / t + ln_10 * 0.0004277 - gamma_slope;
    [
        [net - (2.8898 - 3635.09 / t), slope - 3635.09 / t.powi(2)],
        [net, slope],
    ]
}

/// MEA vapor pressure and CO₂ aqueous Henry constant, each as ln(Pa) and
/// its T derivative. Water saturation and CO₂ pressure correction are separate.
pub fn reduced_mea_volatility_terms(t: thermo_types::Temperature) -> [[f64; 2]; 2] {
    let t = t.value();
    let antoine_denominator = t - 273.15 + 171.2;
    [
        [
            133.322_f64.ln()
                + std::f64::consts::LN_10 * (7.44237 - 1560.9667 / antoine_denominator),
            std::f64::consts::LN_10 * 1560.9667 / antoine_denominator.powi(2),
        ],
        [
            1e6_f64.ln() - 6.8346 + 1.2817e4 / t - 3.7668e6 / t.powi(2) + 2.997e8 / t.powi(3),
            -1.2817e4 / t.powi(2) + 2.0 * 3.7668e6 / t.powi(3) - 3.0 * 2.997e8 / t.powi(4),
        ],
    ]
}
