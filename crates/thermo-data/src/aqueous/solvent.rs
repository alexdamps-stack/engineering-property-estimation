//! Versioned solvent chemistry and data requirements for reactive aqueous packages.

use thermo_types::MOLAR_GAS_CONSTANT;

use super::{
    AqueousActivityBasis, AqueousReaction, AqueousSpecies, AqueousSystem, Catalog, Chemistry,
    Extract, FeedMapping, missing,
};
use serde::Deserialize;
use std::{collections::BTreeMap, sync::OnceLock};
use thermo_types::{
    CalculationError, ComponentId, DataMetadata, InputError, Pressure, Temperature,
};

const SCHEMA: &str = "aqueous-solvent-1";
const MEA: &str = include_str!("../../../../data/source-extracts/aqueous-mea-v1.json");

/// Closed-liquid bounds for this chemistry extract. They are numerical bounds,
/// independent of a provider's domain and of measured phase equilibrium.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SolventChemistryDomain {
    pub temperature_k: f64,
    pub liquid_pressure_pa: f64,
    /// Mass of apparent amine divided by mass of apparent amine plus water.
    pub max_unloaded_amine_mass_fraction: f64,
    /// Apparent dissolved CO₂ per apparent amine, with both in mol.
    pub max_liquid_co2_mol_per_mol_amine: f64,
}

/// Joint limits to be established by qualification of a complete package.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QualifiedSolventDomain {
    pub temperature_k: [f64; 2],
    pub total_pressure_pa: [f64; 2],
    pub feed_co2_mole_fraction: [f64; 2],
    pub unloaded_amine_mass_fraction: [f64; 2],
    pub liquid_co2_mol_per_mol_amine: [f64; 2],
}

/// Values at the chemistry extract's reference T and p, on its stated basis.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StandardState {
    pub formation_gibbs_j_per_mol: f64,
    pub formation_enthalpy_j_per_mol: f64,
}

/// Difference between the liquid and ideal-gas standards for the same
/// molecule, at the chemistry extract's reference T and p.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StandardPhaseTransfer {
    /// ln(f_liquid / p_reference) at unit liquid activity.
    pub ln_fugacity_over_reference_pressure: f64,
    /// Standard gas-to-liquid transfer enthalpy, J/mol of transferred species.
    pub enthalpy_j_per_mol: f64,
}

/// Reference to a separate formulation-specific, versioned parameter extract.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SolventParameterSet {
    pub id: String,
    pub version: String,
    pub source_url: String,
    pub source_notice: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Amine {
    id: String,
    cas: String,
    molar_mass_kg_per_mol: f64,
    source_url: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SolventExtract {
    schema: String,
    id: String,
    version: String,
    source: String,
    source_url: String,
    source_notice: String,
    equilibrium_constant_basis: AqueousActivityBasis,
    chemistry_domain: SolventChemistryDomain,
    qualified_package_domain: Option<QualifiedSolventDomain>,
    water_molar_mass_kg_per_mol: f64,
    amine: Amine,
    species: Vec<AqueousSpecies>,
    standard_states: BTreeMap<String, StandardState>,
    gas_standard_states: BTreeMap<String, StandardState>,
    reactions: BTreeMap<String, BTreeMap<String, i16>>,
    feed_mappings: Vec<FeedMapping>,
    liquid_activity_formulation: String,
    liquid_interactions: Option<SolventParameterSet>,
    volatile_standard_states: Option<SolventParameterSet>,
    vapor_fugacity: Option<SolventParameterSet>,
    phase_caloric_data: Option<SolventParameterSet>,
}

/// An aqueous chemistry dataset. Phase model assets are tracked independently.
pub struct SolventDataset {
    catalog: Catalog,
    domain: SolventChemistryDomain,
    qualified_package_domain: Option<QualifiedSolventDomain>,
    metadata: DataMetadata,
    amine: Amine,
    standard_states: BTreeMap<String, StandardState>,
    gas_standard_states: BTreeMap<String, StandardState>,
    reaction_enthalpies: BTreeMap<String, f64>,
    liquid_activity_formulation: String,
    liquid_interactions: Option<SolventParameterSet>,
    volatile_standard_states: Option<SolventParameterSet>,
    vapor_fugacity: Option<SolventParameterSet>,
    phase_caloric_data: Option<SolventParameterSet>,
}

/// MEA standards from Sadegh (2013) at 25 °C and 1 bar.
pub fn mea_chemistry() -> Result<&'static SolventDataset, CalculationError> {
    static DATA: OnceLock<Result<SolventDataset, CalculationError>> = OnceLock::new();
    DATA.get_or_init(|| SolventDataset::load(MEA))
        .as_ref()
        .map_err(Clone::clone)
}

impl SolventDataset {
    pub fn load(text: &str) -> Result<Self, CalculationError> {
        let extract: SolventExtract = serde_json::from_str(text)
            .map_err(|error| missing(format!("aqueous solvent dataset: {error}")))?;
        let domain = extract.chemistry_domain;
        if extract.schema != SCHEMA || ComponentId::new(&extract.id).is_err() {
            return Err(missing("aqueous solvent schema or dataset ID"));
        }
        if [
            &extract.version,
            &extract.amine.cas,
            &extract.amine.source_url,
            &extract.liquid_activity_formulation,
        ]
        .iter()
        .any(|value| value.trim().is_empty())
            || !extract.amine.molar_mass_kg_per_mol.is_finite()
            || extract.amine.molar_mass_kg_per_mol <= 0.0
            || !(0.0..1.0).contains(&domain.max_unloaded_amine_mass_fraction)
            || domain.max_unloaded_amine_mass_fraction == 0.0
            || !domain.max_liquid_co2_mol_per_mol_amine.is_finite()
            || domain.max_liquid_co2_mol_per_mol_amine <= 0.0
        {
            return Err(missing("aqueous solvent provenance or chemistry bounds"));
        }
        for asset in [
            &extract.liquid_interactions,
            &extract.volatile_standard_states,
            &extract.vapor_fugacity,
            &extract.phase_caloric_data,
        ]
        .into_iter()
        .flatten()
        {
            if [
                &asset.id,
                &asset.version,
                &asset.source_url,
                &asset.source_notice,
            ]
            .iter()
            .any(|value| value.trim().is_empty())
            {
                return Err(missing("aqueous solvent parameter set provenance"));
            }
        }
        if let Some(qualified) = extract.qualified_package_domain {
            let intervals = [
                qualified.temperature_k,
                qualified.total_pressure_pa,
                qualified.feed_co2_mole_fraction,
                qualified.unloaded_amine_mass_fraction,
                qualified.liquid_co2_mol_per_mol_amine,
            ];
            if intervals
                .iter()
                .any(|&[lo, hi]| !lo.is_finite() || !hi.is_finite() || lo < 0.0 || lo > hi)
                || qualified.temperature_k[0] == 0.0
                || qualified.total_pressure_pa[0] == 0.0
                || qualified.feed_co2_mole_fraction[1] > 1.0
                || qualified.unloaded_amine_mass_fraction[1] >= 1.0
                || extract.liquid_interactions.is_none()
                || extract.volatile_standard_states.is_none()
                || extract.vapor_fugacity.is_none()
                || extract.phase_caloric_data.is_none()
            {
                return Err(missing(
                    "qualified aqueous solvent domain or required phase assets",
                ));
            }
        }
        let mut reaction_enthalpies = BTreeMap::new();
        let mut reactions = Vec::new();
        for (id, stoichiometry) in extract.reactions {
            let mut delta_g = 0.0;
            let mut delta_h = 0.0;
            for (species, &nu) in &stoichiometry {
                let state = extract
                    .standard_states
                    .get(species)
                    .ok_or_else(|| missing(format!("standard state for {species} in {id}")))?;
                delta_g += f64::from(nu) * state.formation_gibbs_j_per_mol;
                delta_h += f64::from(nu) * state.formation_enthalpy_j_per_mol;
            }
            if !delta_h.is_finite() {
                return Err(missing(format!("reaction standard enthalpy for {id}")));
            }
            reaction_enthalpies.insert(id.clone(), delta_h);
            reactions.push(AqueousReaction {
                id,
                stoichiometry,
                log10_k: -delta_g
                    / (MOLAR_GAS_CONSTANT * domain.temperature_k * std::f64::consts::LN_10),
            });
        }
        // The shared aqueous domain uses molality of total apparent solute.
        // The tighter wt% and loading checks are made separately in assemble.
        let max_amine_molality = domain.max_unloaded_amine_mass_fraction
            / ((1.0 - domain.max_unloaded_amine_mass_fraction)
                * extract.amine.molar_mass_kg_per_mol);
        let catalog = Catalog::from_extract(
            Extract {
                schema: extract.schema,
                version: extract.version.clone(),
                equilibrium_constant_basis: extract.equilibrium_constant_basis,
                temperature_k: domain.temperature_k,
                pressure_pa: domain.liquid_pressure_pa,
                max_apparent_solute_mol_per_kg_water: max_amine_molality
                    * (1.0 + domain.max_liquid_co2_mol_per_mol_amine),
                water_molar_mass_kg_per_mol: extract.water_molar_mass_kg_per_mol,
                source: extract.source.clone(),
                source_url: extract.source_url.clone(),
                source_notice: extract.source_notice,
                species: extract.species,
                reactions,
                feed_mappings: extract.feed_mappings,
            },
            true,
        )?;
        let amine = catalog
            .feed_ids
            .get(&extract.amine.id)
            .map(|&index| &catalog.extract.feed_mappings[index])
            .filter(|mapping| mapping.id == extract.amine.id && mapping.elements.nitrogen > 0)
            .ok_or_else(|| missing("apparent amine mapping"))?;
        if amine.reactions.is_empty()
            || !catalog
                .extract
                .feed_mappings
                .iter()
                .any(|record| record.id == "carbon-dioxide")
        {
            return Err(missing(
                "amine reactions or apparent carbon dioxide mapping",
            ));
        }
        for (id, state) in &extract.standard_states {
            if !catalog.species.contains_key(id)
                || !state.formation_gibbs_j_per_mol.is_finite()
                || !state.formation_enthalpy_j_per_mol.is_finite()
            {
                return Err(missing(format!("invalid aqueous standard state {id}")));
            }
        }
        for (id, state) in &extract.gas_standard_states {
            if !catalog
                .extract
                .feed_mappings
                .iter()
                .any(|mapping| &mapping.id == id)
                || !state.formation_gibbs_j_per_mol.is_finite()
                || !state.formation_enthalpy_j_per_mol.is_finite()
            {
                return Err(missing(format!("invalid ideal-gas standard state {id}")));
            }
        }
        Ok(Self {
            catalog,
            domain,
            qualified_package_domain: extract.qualified_package_domain,
            metadata: DataMetadata {
                identifier: extract.id,
                version: extract.version,
                source: format!("{} ({})", extract.source, extract.source_url),
            },
            amine: extract.amine,
            standard_states: extract.standard_states,
            gas_standard_states: extract.gas_standard_states,
            reaction_enthalpies,
            liquid_activity_formulation: extract.liquid_activity_formulation,
            liquid_interactions: extract.liquid_interactions,
            volatile_standard_states: extract.volatile_standard_states,
            vapor_fugacity: extract.vapor_fugacity,
            phase_caloric_data: extract.phase_caloric_data,
        })
    }

    pub fn metadata(&self) -> &DataMetadata {
        &self.metadata
    }

    /// Molar masses of apparent water and amine, respectively, in kg/mol.
    pub fn solvent_molar_masses_kg_per_mol(&self) -> [f64; 2] {
        [
            self.catalog.extract.water_molar_mass_kg_per_mol,
            self.amine.molar_mass_kg_per_mol,
        ]
    }

    pub fn chemistry_domain(&self) -> SolventChemistryDomain {
        self.domain
    }

    pub fn qualified_package_domain(&self) -> Option<QualifiedSolventDomain> {
        self.qualified_package_domain
    }

    pub fn liquid_activity_formulation(&self) -> &str {
        &self.liquid_activity_formulation
    }

    pub fn standard_state(&self, species: &str) -> Result<StandardState, CalculationError> {
        self.standard_states
            .get(species)
            .copied()
            .ok_or_else(|| missing(format!("aqueous standard state {species}")))
    }

    /// Reference-point reaction enthalpy from the same standard states as K.
    /// Excess enthalpy and the enthalpy of phase transfer are separate.
    pub fn reaction_standard_enthalpy(&self, reaction: &str) -> Result<f64, CalculationError> {
        self.reaction_enthalpies
            .get(reaction)
            .copied()
            .ok_or_else(|| missing(format!("reaction standard enthalpy {reaction}")))
    }

    /// Compute the fugacity scale and heat of transfer from the matched
    /// standards. Add ln(a_liquid) to the returned ln scale for the liquid
    /// chemical potential expressed as a fugacity. A flash also needs a vapor
    /// fugacity model and standards over its full T and p range.
    pub fn reference_phase_transfer(
        &self,
        component: &ComponentId,
    ) -> Result<StandardPhaseTransfer, CalculationError> {
        let mapping = self
            .catalog
            .feed_ids
            .get(component.as_str())
            .map(|&index| &self.catalog.extract.feed_mappings[index])
            .ok_or_else(|| missing(format!("aqueous mapping for {}", component.as_str())))?;
        let mut species = mapping.species.iter();
        let liquid_species = match (species.next(), species.next()) {
            (Some((id, &1)), None)
                if self.catalog.extract.species[self.catalog.species[id]].charge == 0 =>
            {
                id
            }
            _ => {
                return Err(CalculationError::UnsupportedCapability(format!(
                    "molecular phase transfer for {}",
                    mapping.id
                )));
            }
        };
        let liquid = self.standard_state(liquid_species)?;
        let gas = self
            .gas_standard_states
            .get(&mapping.id)
            .ok_or_else(|| missing(format!("ideal-gas standard state {}", mapping.id)))?;
        let delta_g = liquid.formation_gibbs_j_per_mol - gas.formation_gibbs_j_per_mol;
        let delta_h = liquid.formation_enthalpy_j_per_mol - gas.formation_enthalpy_j_per_mol;
        Ok(StandardPhaseTransfer {
            ln_fugacity_over_reference_pressure: delta_g
                / (MOLAR_GAS_CONSTANT * self.domain.temperature_k),
            enthalpy_j_per_mol: delta_h,
        })
    }

    pub fn liquid_interactions(&self) -> Result<&SolventParameterSet, CalculationError> {
        self.parameter_set(&self.liquid_interactions, "liquid interactions")
    }

    pub fn volatile_standard_states(&self) -> Result<&SolventParameterSet, CalculationError> {
        self.parameter_set(&self.volatile_standard_states, "volatile standard states")
    }

    pub fn vapor_fugacity(&self) -> Result<&SolventParameterSet, CalculationError> {
        self.parameter_set(&self.vapor_fugacity, "vapor fugacity model")
    }

    pub fn phase_caloric_data(&self) -> Result<&SolventParameterSet, CalculationError> {
        self.parameter_set(&self.phase_caloric_data, "phase caloric data")
    }

    fn parameter_set<'a>(
        &self,
        set: &'a Option<SolventParameterSet>,
        name: &str,
    ) -> Result<&'a SolventParameterSet, CalculationError> {
        set.as_ref()
            .ok_or_else(|| missing(format!("{} {name}", self.metadata.identifier)))
    }

    /// Assemble apparent moles for one liquid. A positive amine and water are
    /// required. At zero apparent CO₂, no carbonate or carbamate is selected.
    pub fn assemble(
        &self,
        feed_moles: &[(ComponentId, f64)],
        temperature: Temperature,
        pressure: Pressure,
    ) -> Result<AqueousSystem, CalculationError> {
        let mut system = self
            .catalog
            .assemble(feed_moles, Chemistry::ExplicitReactive)?
            .ok_or(InputError::ComponentMismatch)?;
        let amount = |id| {
            system
                .apparent_feed()
                .iter()
                .find(|(component, _)| component.as_str() == id)
                .map_or(0.0, |(_, moles)| *moles)
        };
        let amine_moles = amount(self.amine.id.as_str());
        if amine_moles == 0.0 {
            return Err(CalculationError::UnsupportedCapability(format!(
                "{} chemistry requires positive apparent {}",
                self.metadata.identifier, self.amine.id
            )));
        }
        let amine_to_water_mass_ratio =
            amine_moles / system.feed_water_kg() * self.amine.molar_mass_kg_per_mol;
        let unloaded_mass_fraction = amine_to_water_mass_ratio / (1.0 + amine_to_water_mass_ratio);
        let loading = amount("carbon-dioxide") / amine_moles;
        let rounding = 1.0 + 8.0 * f64::EPSILON;
        if !unloaded_mass_fraction.is_finite()
            || unloaded_mass_fraction > self.domain.max_unloaded_amine_mass_fraction * rounding
            || loading > self.domain.max_liquid_co2_mol_per_mol_amine * rounding
        {
            return Err(CalculationError::OutsideValidityDomain(format!(
                "{} requires unloaded amine mass fraction at most {} and CO₂ loading at most {} mol/mol",
                self.metadata.identifier,
                self.domain.max_unloaded_amine_mass_fraction,
                self.domain.max_liquid_co2_mol_per_mol_amine
            )));
        }
        system
            .domain()
            .validate(temperature, pressure, system.apparent_solute_molality())?;
        system.metadata.clone_from(&self.metadata);
        Ok(system)
    }
}
