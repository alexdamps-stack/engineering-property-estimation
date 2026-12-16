//! Akula et al. (2023), Appendix A excess potential and Table 2 interactions.
//! Activities are derivatives of this potential, including the composition
//! dependence of the charge fractions, dielectric, and PDH coefficient.

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::PI;

use thermo_data::enrtl::mixed::{
    EnrtlElectrostatics, EnrtlInteraction, EnrtlSite, EnrtlSolventProperties, EnrtlSpecies,
    EnrtlSpeciesRole, MixedEnrtlParameters,
};
use thermo_types::{
    COMPOSITION_SUM_TOLERANCE, CalculationError as Error, DataMetadata, InputError,
    MOLAR_GAS_CONSTANT as R, ModelMetadata, Pressure, Temperature,
};

use super::{EnrtlTemperatureDerivatives, ION_BALANCE_TOLERANCE};
use crate::derivatives::Jet;

// Akula Appendix A, Table A1, in SI.
const AVOGADRO: f64 = 6.022_137e23;
const VACUUM_PERMITTIVITY: f64 = 8.854e-12;
const BOLTZMANN: f64 = 1.381e-23;
const ELECTRON_CHARGE: f64 = 1.602e-19;

type InteractionKey = (EnrtlSite, EnrtlSite);
const ZERO: Jet = Jet::constant(0.0);
const ONE: Jet = Jet::constant(1.0);

/// True-species liquid properties on pure-solvent and aqueous infinite-dilution
/// mole-fraction standards. This is a fixed-composition excess contribution.
#[derive(Debug, Clone)]
pub struct MixedEnrtlState {
    pub g_excess_over_rt: f64,
    pub molar_excess_gibbs_energy: f64,
    pub molar_excess_enthalpy: f64,
    /// Fixed true-composition excess heat capacity, J/(mol K).
    pub molar_excess_cp: f64,
    pub temperature_derivatives: EnrtlTemperatureDerivatives,
    /// Absent ionic coefficients at an ion-free state have no specified
    /// charge-ratio limit. All molecular coefficients are defined.
    pub ln_activity_coefficients: Vec<Option<f64>>,
    /// ln(xᵢ γᵢ), in true-species order. Zero activity is represented by None.
    pub ln_activities: Vec<Option<f64>>,
    pub ln_water_activity: Option<f64>,
}

/// Liquid activity evaluator for a complete explicit parameter set.
#[derive(Debug, Clone)]
pub struct MixedEnrtlModel {
    parameters: MixedEnrtlParameters,
    interactions: BTreeMap<InteractionKey, EnrtlInteraction>,
    cations: Vec<usize>,
    anions: Vec<usize>,
    charges: Vec<f64>,
    solvents: Vec<(usize, EnrtlSolventProperties)>,
    chen_song_water: Option<EnrtlSolventProperties>,
}

impl MixedEnrtlModel {
    pub fn new(parameters: MixedEnrtlParameters) -> Result<Self, Error> {
        Self::build(parameters, false)
    }

    /// Chen–Song ion-centered cells with water-only PDH and no Born term.
    /// Interactions use one common alpha and zero pair–pair energies.
    pub fn chen_song_water_pdh(parameters: MixedEnrtlParameters) -> Result<Self, Error> {
        Self::build(parameters, true)
    }

    fn build(parameters: MixedEnrtlParameters, chen_song: bool) -> Result<Self, Error> {
        use EnrtlSpeciesRole::{HenrySolute, Ion, Solvent};
        if parameters.species.is_empty() {
            return Err(InputError::EmptyComposition.into());
        }
        let provenance = &parameters.metadata;
        if [
            &provenance.identifier,
            &provenance.version,
            &provenance.source,
        ]
        .iter()
        .any(|value| value.trim().is_empty())
        {
            return Err(Error::MissingParameter(
                "mixed eNRTL dataset provenance".into(),
            ));
        }
        let domain = parameters.domain;
        for [lo, hi] in [domain.temperature_k, domain.pressure_pa] {
            if !lo.is_finite() || !hi.is_finite() || lo <= 0.0 || lo > hi {
                return Err(Error::MissingParameter("mixed eNRTL T or p bounds".into()));
            }
        }
        if !domain.max_ionic_strength_mole_fraction.is_finite()
            || domain.max_ionic_strength_mole_fraction < 0.0
        {
            return Err(Error::MissingParameter(
                "mixed eNRTL ionic-strength bound".into(),
            ));
        }
        if !matches!(
            parameters.species.get(parameters.water_index),
            Some(EnrtlSpecies {
                role: Solvent(_),
                ..
            })
        ) {
            return Err(Error::MissingParameter(
                "mixed eNRTL water solvent index".into(),
            ));
        }
        let mut ids = BTreeSet::new();
        let mut molecules = Vec::new();
        let mut cations = Vec::new();
        let mut anions = Vec::new();
        let mut charges = Vec::new();
        let mut solvents = Vec::new();
        for (i, species) in parameters.species.iter().enumerate() {
            if !ids.insert(species.id.clone()) {
                return Err(InputError::DuplicateComponent.into());
            }
            match species.role {
                Solvent(properties) => {
                    if let Some(properties) = properties {
                        solvents.push((i, properties));
                    }
                    molecules.push(i);
                    charges.push(0.0);
                }
                HenrySolute => {
                    molecules.push(i);
                    charges.push(0.0);
                }
                Ion(z) if z != 0 => {
                    if z > 0 {
                        cations.push(i);
                    } else {
                        anions.push(i);
                    }
                    charges.push(f64::from(z));
                }
                Ion(_) => return Err(Error::MissingParameter("mixed eNRTL ion charge".into())),
            }
        }
        if cations.is_empty() != anions.is_empty() {
            return Err(Error::MissingParameter(
                "mixed eNRTL requires both ion signs".into(),
            ));
        }
        if !cations.is_empty() {
            validate_electrostatics(&parameters, &solvents, chen_song)?;
        }
        let interactions =
            validate_interactions(&parameters.interactions, &molecules, &cations, &anions)?;
        let chen_song_water = if chen_song {
            let alpha = parameters.interactions.first().map(|row| row.alpha);
            if parameters.interactions.iter().any(|row| {
                Some(row.alpha) != alpha
                    || (matches!(row.from, EnrtlSite::IonPair { .. })
                        && matches!(row.to, EnrtlSite::IonPair { .. })
                        && (row.a != 0.0 || row.b_kelvin != 0.0))
            }) {
                return Err(Error::UnsupportedCapability(
                    "Chen–Song water-PDH requires uniform alpha and zero pair–pair energies".into(),
                ));
            }
            Some(
                solvents
                    .iter()
                    .find(|(index, _)| *index == parameters.water_index)
                    .ok_or_else(|| {
                        Error::MissingParameter("Chen–Song PDH water properties".into())
                    })?
                    .1,
            )
        } else {
            None
        };
        Ok(Self {
            parameters,
            interactions,
            cations,
            anions,
            charges,
            solvents,
            chen_song_water,
        })
    }

    pub fn species(&self) -> &[EnrtlSpecies] {
        &self.parameters.species
    }

    /// Pure-water solvent index used for aqueous infinite-dilution standards.
    pub fn water_index(&self) -> usize {
        self.parameters.water_index
    }

    pub fn metadata(&self) -> ModelMetadata {
        if self.chen_song_water.is_some() {
            return ModelMetadata {
                identifier: "mixed-enrtl-chen-song-water-pdh".into(),
                implementation_version: "1.0.0".into(),
                formulation:
                    "Chen–Song local composition with conditioned ion cells and pure-water PDH"
                        .into(),
            };
        }
        ModelMetadata {
            identifier: "mixed-enrtl-akula-2023-potential-derivatives".into(),
            implementation_version: "1.0.0".into(),
            formulation: concat!(
                "Akula et al. (2023) Appendix A and Table 2, ",
                "composition and temperature derivatives of the aqueous-referenced potential"
            )
            .into(),
        }
    }

    pub fn data_metadata(&self) -> &DataMetadata {
        &self.parameters.metadata
    }

    pub fn evaluate(
        &self,
        temperature: Temperature,
        pressure: Pressure,
        fractions: &[f64],
    ) -> Result<MixedEnrtlState, Error> {
        let t = temperature.value();
        let p = pressure.value();
        let domain = self.parameters.domain;
        if !(domain.temperature_k[0]..=domain.temperature_k[1]).contains(&t)
            || !(domain.pressure_pa[0]..=domain.pressure_pa[1]).contains(&p)
        {
            return Err(Error::OutsideValidityDomain(
                "mixed eNRTL dataset T or p bounds".into(),
            ));
        }
        if fractions.len() != self.charges.len() {
            return Err(InputError::ComponentMismatch.into());
        }
        if fractions.iter().any(|x| !x.is_finite()) {
            return Err(InputError::NonFinite("true species mole fraction").into());
        }
        if fractions.iter().any(|&x| x < 0.0) {
            return Err(InputError::Negative("true species mole fraction").into());
        }
        let total: f64 = fractions.iter().sum();
        if (total - 1.0).abs() > COMPOSITION_SUM_TOLERANCE {
            return Err(InputError::NotNormalized.into());
        }
        let x: Vec<_> = fractions.iter().map(|x| Jet::constant(x / total)).collect();
        let positive: f64 = self.cations.iter().map(|&i| x[i].v * self.charges[i]).sum();
        let negative: f64 = self.anions.iter().map(|&i| -x[i].v * self.charges[i]).sum();
        let ionic_strength = 0.5
            * x.iter()
                .zip(&self.charges)
                .map(|(x, charge)| x.v * charge * charge)
                .sum::<f64>();
        if (positive - negative).abs() > ION_BALANCE_TOLERANCE * (positive + negative)
            || ionic_strength > domain.max_ionic_strength_mole_fraction * (1.0 + 8.0 * f64::EPSILON)
        {
            return Err(Error::OutsideValidityDomain(
                "mixed eNRTL requires electroneutrality and ionic strength inside the dataset bounds".into(),
            ));
        }
        if !x
            .iter()
            .zip(self.species())
            .any(|(x, s)| x.v > 0.0 && matches!(s.role, EnrtlSpeciesRole::Solvent(_)))
        {
            return Err(Error::OutsideValidityDomain(
                "mixed eNRTL requires positive molecular solvent".into(),
            ));
        }
        let ionic = ionic_strength > 0.0;
        let g = self.extensive_potential(Jet::variable(t), &x, ionic);
        let mut moles = x;
        let mut coefficients = Vec::with_capacity(moles.len());
        for (i, &charge) in self.charges.iter().enumerate() {
            let amount = moles[i];
            let coefficient = if ionic || charge == 0.0 {
                moles[i] = Jet::variable(amount.v);
                let derivative = self.extensive_potential(Jet::constant(t), &moles, ionic).d;
                moles[i] = amount;
                Some(derivative)
            } else {
                None
            };
            coefficients.push(coefficient);
        }
        let excess_h = -R * t * t * g.d;
        let excess_cp = -R * (2.0 * t * g.d + t * t * g.dd);
        let normalized_total: f64 = moles.iter().map(|n| n.v).sum();
        let activities: Vec<_> = coefficients
            .iter()
            .zip(&moles)
            .map(|(&coefficient, n)| {
                coefficient
                    .filter(|_| n.v > 0.0)
                    .map(|g| (n.v / normalized_total).ln() + g)
            })
            .collect();
        if [g.v, g.d, g.dd, excess_h, excess_cp]
            .iter()
            .any(|v| !v.is_finite())
            || coefficients
                .iter()
                .chain(&activities)
                .flatten()
                .any(|v| !v.is_finite())
        {
            return Err(Error::NumericalFailure(
                "mixed eNRTL excess potential or derivative is nonfinite".into(),
            ));
        }
        Ok(MixedEnrtlState {
            g_excess_over_rt: g.v / normalized_total,
            molar_excess_gibbs_energy: R * t * g.v / normalized_total,
            molar_excess_enthalpy: excess_h / normalized_total,
            molar_excess_cp: excess_cp / normalized_total,
            temperature_derivatives: EnrtlTemperatureDerivatives {
                d_g_over_rt_dt: g.d / normalized_total,
                d2_g_over_rt_dt2: g.dd / normalized_total,
            },
            ln_water_activity: activities[self.parameters.water_index],
            ln_activity_coefficients: coefficients,
            ln_activities: activities,
        })
    }

    fn extensive_potential(&self, t: Jet, n: &[Jet], ionic: bool) -> Jet {
        let total = n.iter().copied().fold(ZERO, |sum, value| sum + value);
        let weights: Vec<_> = n
            .iter()
            .zip(&self.charges)
            .map(|(&n, z)| n * z.abs().max(1.0))
            .collect();
        let cations = charge_fractions(&self.cations, &weights, ionic);
        let anions = charge_fractions(&self.anions, &weights, ionic);
        let active = |i| ionic || self.charges[i] == 0.0;
        let mut excess = ZERO;
        let water = self.parameters.water_index;
        for (j, &weight) in weights.iter().enumerate().filter(|(j, _)| active(*j)) {
            if ionic && self.chen_song_water.is_some() && self.charges[j] != 0.0 {
                excess =
                    excess + weight * self.conditioned_ion_cell(j, t, &weights, &cations, &anions);
                continue;
            }
            let mut numerator = ZERO;
            let mut denominator = ZERO;
            for (i, &neighbor) in weights.iter().enumerate().filter(|(i, _)| active(*i)) {
                if self.charges[i] * self.charges[j] > 0.0 {
                    continue;
                }
                let (g, tau) = self.local_interaction(i, j, t, &cations, &anions);
                numerator = numerator + neighbor * g * tau;
                denominator = denominator + neighbor * g;
            }
            excess = excess + weight * (numerator / denominator);
            if !matches!(self.species()[j].role, EnrtlSpeciesRole::Solvent(_)) {
                let (_, tau_wj) = self.local_interaction(water, j, t, &cations, &anions);
                let (g_jw, tau_jw) = self.local_interaction(j, water, t, &cations, &anions);
                excess = excess - weight * (tau_wj + g_jw * tau_jw);
            }
        }
        if ionic {
            excess = excess + self.electrostatic_potential(t, n, total);
        }
        excess
    }

    fn conditioned_ion_cell(
        &self,
        ion: usize,
        temperature: Jet,
        weights: &[Jet],
        cations: &[(usize, Jet)],
        anions: &[(usize, Jet)],
    ) -> Jet {
        use EnrtlSite::{IonPair, Molecule};
        let positive = self.charges[ion] > 0.0;
        let opposite = if positive { anions } else { cations };
        let opposite_total = opposite
            .iter()
            .fold(ZERO, |sum, &(index, _)| sum + weights[index]);
        let mut cell = ZERO;
        for &(partner, share) in opposite {
            let pair = if positive {
                IonPair {
                    cation: ion,
                    anion: partner,
                }
            } else {
                IonPair {
                    cation: partner,
                    anion: ion,
                }
            };
            let mut numerator = ZERO;
            let mut denominator = opposite_total;
            let mut reference = ZERO;
            for (molecule, &amount) in weights
                .iter()
                .enumerate()
                .filter(|(index, _)| self.charges[*index] == 0.0)
            {
                let (_, average_tau) =
                    self.local_interaction(ion, molecule, temperature, cations, anions);
                let (_, from_pair, _) =
                    self.binary_interaction((pair, Molecule(molecule)), temperature);
                let (_, toward_pair, alpha) =
                    self.binary_interaction((Molecule(molecule), pair), temperature);
                let tau = average_tau - from_pair + toward_pair;
                let weighted_neighbor = amount * (tau * -alpha).exp();
                numerator = numerator + weighted_neighbor * tau;
                denominator = denominator + weighted_neighbor;
                if molecule == self.water_index() {
                    reference = tau;
                }
            }
            cell = cell + share * (numerator / denominator - reference);
        }
        let (g_iw, tau_iw) =
            self.local_interaction(ion, self.water_index(), temperature, cations, anions);
        cell - g_iw * tau_iw
    }

    fn local_interaction(
        &self,
        i: usize,
        j: usize,
        t: Jet,
        cations: &[(usize, Jet)],
        anions: &[(usize, Jet)],
    ) -> (Jet, Jet) {
        use EnrtlSite::{IonPair, Molecule};
        let pair = |cation, anion| IonPair { cation, anion };
        let (zi, zj) = (self.charges[i], self.charges[j]);
        let mixed = |pool: &[(usize, Jet)], key: &dyn Fn(usize) -> InteractionKey| {
            let (g, alpha) = pool.iter().fold((ZERO, ZERO), |(g, alpha), &(index, y)| {
                let (term_g, _, term_alpha) = self.binary_interaction(key(index), t);
                (g + y * term_g, alpha + y * term_alpha)
            });
            (g, -g.ln() / alpha)
        };
        let molecule_ion = |m, ion, z, molecule_first| {
            let pool = if z > 0.0 { anions } else { cations };
            mixed(pool, &|opposite| {
                let ion_pair = if z > 0.0 {
                    pair(ion, opposite)
                } else {
                    pair(opposite, ion)
                };
                if molecule_first {
                    (Molecule(m), ion_pair)
                } else {
                    (ion_pair, Molecule(m))
                }
            })
        };
        match (zi == 0.0, zj == 0.0) {
            (true, true) => {
                let (g, tau, _) = self.binary_interaction((Molecule(i), Molecule(j)), t);
                (g, tau)
            }
            (true, false) => molecule_ion(i, j, zj, true),
            (false, true) => molecule_ion(j, i, zi, false),
            (false, false) if zi > 0.0 => mixed(cations, &|other| (pair(i, j), pair(other, j))),
            (false, false) => mixed(anions, &|other| (pair(j, i), pair(j, other))),
        }
    }

    fn binary_interaction(&self, key: InteractionKey, t: Jet) -> (Jet, Jet, f64) {
        if key.0 == key.1 && matches!(key.0, EnrtlSite::Molecule(_)) {
            // Molecular diagonals have zero energy by definition. Their
            // nonrandomness does not enter any charge-fraction average.
            return (ONE, ZERO, 1.0);
        }
        let interaction = self.interactions[&key];
        let tau = Jet::constant(interaction.a) + Jet::constant(interaction.b_kelvin) / t;
        ((tau * -interaction.alpha).exp(), tau, interaction.alpha)
    }

    fn electrostatic_potential(&self, t: Jet, n: &[Jet], total: Jet) -> Jet {
        let electrostatics = self
            .parameters
            .electrostatics
            .expect("validated ionic dataset");
        let mut solvent_moles = ZERO;
        let mut solvent_mass = ZERO;
        let mut dielectric_mass_sum = ZERO;
        let mut solvent_volume = ZERO;
        let mut water_dielectric = ZERO;
        for &(i, properties) in &self.solvents {
            let mass = n[i] * properties.molar_mass_kg_per_mol;
            let [a, b, c] = properties.density_kg_per_m3;
            let density = (t * a + Jet::constant(b)) * t + Jet::constant(c);
            let [reference, slope, reference_t] = properties.dielectric;
            let dielectric =
                Jet::constant(reference) + (ONE / t - Jet::constant(1.0 / reference_t)) * slope;
            solvent_moles = solvent_moles + n[i];
            solvent_mass = solvent_mass + mass;
            solvent_volume = solvent_volume + mass / density;
            dielectric_mass_sum = dielectric_mass_sum + mass * dielectric;
            if i == self.parameters.water_index {
                water_dielectric = dielectric;
            }
        }
        let (epsilon, molar_density) = if let Some(water) = self.chen_song_water {
            let [a, b, c] = water.density_kg_per_m3;
            (
                water_dielectric,
                ((t * a + Jet::constant(b)) * t + Jet::constant(c))
                    * water.molar_mass_kg_per_mol.recip(),
            )
        } else {
            (
                dielectric_mass_sum / solvent_mass,
                solvent_moles / solvent_volume,
            )
        };
        let charge_squared = n
            .iter()
            .zip(&self.charges)
            .fold(ZERO, |sum, (&n, &z)| sum + n * (z * z));
        let ionic_strength = charge_squared * 0.5 / total;
        let rho = electrostatics.closest_approach;
        let coulomb_length = Jet::constant(
            ELECTRON_CHARGE * ELECTRON_CHARGE / (4.0 * PI * VACUUM_PERMITTIVITY * BOLTZMANN),
        ) / (epsilon * t);
        let a_x = (molar_density * (2.0 * PI * AVOGADRO) * coulomb_length).sqrt()
            * coulomb_length
            * (1.0 / 3.0);
        let pdh = a_x * charge_squared * (ionic_strength.sqrt() * rho).ln_1p() * (-2.0 / rho);
        let born = charge_squared * (ONE / epsilon - ONE / water_dielectric) / t
            * electrostatics.born_prefactor_k;
        pdh + born
    }
}

fn charge_fractions(pool: &[usize], weights: &[Jet], ionic: bool) -> Vec<(usize, Jet)> {
    if !ionic {
        return Vec::new();
    }
    let total = pool.iter().fold(ZERO, |sum, &i| sum + weights[i]);
    pool.iter().map(|&i| (i, weights[i] / total)).collect()
}

fn validate_electrostatics(
    parameters: &MixedEnrtlParameters,
    solvents: &[(usize, EnrtlSolventProperties)],
    chen_song: bool,
) -> Result<(), Error> {
    let Some(EnrtlElectrostatics {
        closest_approach,
        born_prefactor_k,
    }) = parameters.electrostatics
    else {
        return Err(Error::MissingParameter(
            "mixed eNRTL electrostatic parameters".into(),
        ));
    };
    if !closest_approach.is_finite()
        || closest_approach <= 0.0
        || !born_prefactor_k.is_finite()
        || if chen_song {
            born_prefactor_k != 0.0
        } else {
            born_prefactor_k <= 0.0
        }
    {
        return Err(Error::MissingParameter(
            "mixed eNRTL electrostatic parameter outside the formulation domain".into(),
        ));
    }
    for (i, species) in parameters.species.iter().enumerate() {
        if matches!(species.role, EnrtlSpeciesRole::Solvent(_))
            && (!chen_song || i == parameters.water_index)
            && !solvents.iter().any(|&(index, _)| i == index)
        {
            return Err(Error::MissingParameter(format!(
                "mixed eNRTL dielectric and density for {}",
                species.id.as_str()
            )));
        }
    }
    for &(i, solvent) in solvents {
        let [a, b, c] = solvent.density_kg_per_m3;
        let [reference, slope, reference_t] = solvent.dielectric;
        let [lo, hi] = parameters.domain.temperature_k;
        let vertex = if a > 0.0 {
            (-b / (2.0 * a)).clamp(lo, hi)
        } else {
            lo
        };
        let positive = |value: f64| value.is_finite() && value > 0.0;
        if !positive(solvent.molar_mass_kg_per_mol)
            || !positive(reference_t)
            || ![lo, hi]
                .into_iter()
                .all(|t| positive(reference + slope * (1.0 / t - 1.0 / reference_t)))
            || ![lo, hi, vertex]
                .into_iter()
                .all(|t| positive((a * t + b) * t + c))
        {
            return Err(Error::MissingParameter(format!(
                "mixed eNRTL invalid solvent properties for {}",
                parameters.species[i].id.as_str()
            )));
        }
    }
    Ok(())
}

fn validate_interactions(
    rows: &[EnrtlInteraction],
    molecules: &[usize],
    cations: &[usize],
    anions: &[usize],
) -> Result<BTreeMap<InteractionKey, EnrtlInteraction>, Error> {
    use EnrtlSite::{IonPair, Molecule};
    let mut required = BTreeSet::new();
    for &m in molecules {
        for &other in molecules {
            if m != other {
                required.insert((Molecule(m), Molecule(other)));
            }
        }
    }
    for &cation in cations {
        for &anion in anions {
            let pair = IonPair { cation, anion };
            required.insert((pair, pair));
            for &m in molecules {
                required.insert((pair, Molecule(m)));
                required.insert((Molecule(m), pair));
            }
            for &other in cations.iter().filter(|&&other| other != cation) {
                required.insert((
                    pair,
                    IonPair {
                        cation: other,
                        anion,
                    },
                ));
            }
            for &other in anions.iter().filter(|&&other| other != anion) {
                required.insert((
                    pair,
                    IonPair {
                        cation,
                        anion: other,
                    },
                ));
            }
        }
    }
    let mut interactions = BTreeMap::new();
    for &row in rows {
        let key = (row.from, row.to);
        if !required.remove(&key) {
            return Err(Error::UnsupportedCapability(format!(
                "duplicate or inapplicable mixed eNRTL interaction {key:?}"
            )));
        }
        if ![row.alpha, row.a, row.b_kelvin]
            .iter()
            .all(|v| v.is_finite())
            || row.alpha <= 0.0
            || (row.from == row.to && row.a != 0.0)
            || (matches!(row.from, IonPair { .. })
                && matches!(row.to, IonPair { .. })
                && row.b_kelvin != 0.0)
        {
            return Err(Error::MissingParameter(format!(
                "invalid mixed eNRTL interaction {key:?}"
            )));
        }
        interactions.insert(key, row);
    }
    if let Some(key) = required.first() {
        return Err(Error::MissingParameter(format!(
            "mixed eNRTL interaction {key:?}"
        )));
    }
    for (&(from, to), row) in &interactions {
        if row.alpha != interactions[&(to, from)].alpha {
            return Err(Error::UnsupportedCapability(format!(
                "mixed eNRTL requires symmetric alpha for {from:?} and {to:?}"
            )));
        }
    }
    Ok(interactions)
}
