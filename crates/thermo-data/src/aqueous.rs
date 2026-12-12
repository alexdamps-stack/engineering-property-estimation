//! Apparent-feed mappings and true species for the embedded aqueous catalog.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use serde::Deserialize;
use thermo_types::{
    CalculationError, ComponentId, DataMetadata, InputError, Pressure, Temperature,
};

use crate::ComponentDatabase;
use crate::enrtl::ENRTL_NACL_V1;

pub mod reactive_co2_water;
pub mod solvent;

const SCHEMA: &str = "aqueous-speciation-1";
const VERSION: &str = "1.0.0";
const EXTRACT: &str = include_str!("../../../data/source-extracts/aqueous-speciation-v1.json");

/// Element order in the catalog's conserved inventories.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AqueousElement {
    Hydrogen,
    Oxygen,
    Carbon,
    Sodium,
    Chlorine,
    Nitrogen,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct Atoms {
    #[serde(rename = "H")]
    hydrogen: u8,
    #[serde(rename = "O")]
    oxygen: u8,
    #[serde(rename = "C")]
    carbon: u8,
    #[serde(rename = "Na")]
    sodium: u8,
    #[serde(rename = "Cl")]
    chlorine: u8,
    #[serde(rename = "N")]
    nitrogen: u8,
}

impl Atoms {
    fn counts(self) -> [u8; 6] {
        [
            self.hydrogen,
            self.oxygen,
            self.carbon,
            self.sodium,
            self.chlorine,
            self.nitrogen,
        ]
    }

    fn proton_condition(self) -> i32 {
        i32::from(self.hydrogen) - 2 * i32::from(self.oxygen) + 4 * i32::from(self.carbon)
    }
}

/// Standard states for dimensionless equilibrium activities.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AqueousActivityBasis {
    /// Solute activity is gamma times molality divided by 1 mol/kg, with
    /// gamma referenced to infinite dilution in water. The solvent standard
    /// state is pure liquid water at the calculation temperature and pressure.
    MolalityInfiniteDilutionPureLiquidWater,
}

/// True aqueous species record. Identity is independent of the apparent feed ID.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AqueousSpecies {
    pub id: String,
    pub charge: i8,
    elements: Atoms,
    #[serde(default)]
    pub solvent: bool,
}

impl AqueousSpecies {
    pub fn atoms(&self, element: AqueousElement) -> u8 {
        self.elements.counts()[element as usize]
    }
}

/// Equilibrium reaction with signed stoichiometry (products positive).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AqueousReaction {
    pub id: String,
    pub stoichiometry: BTreeMap<String, i16>,
    /// Decimal logarithm on the catalog's stated activity basis and domain.
    pub log10_k: f64,
}

/// Domain of the reduced aqueous chemistry dataset, independent of the
/// activity provider's additional limits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AqueousDomain {
    pub temperature_k: f64,
    pub pressure_pa: f64,
    pub max_apparent_solute_mol_per_kg_water: f64,
}

impl AqueousDomain {
    pub fn validate(
        self,
        temperature: Temperature,
        pressure: Pressure,
        apparent_solute_molality: f64,
    ) -> Result<(), CalculationError> {
        if !apparent_solute_molality.is_finite() {
            return Err(InputError::NonFinite("apparent solute molality").into());
        }
        if apparent_solute_molality < 0.0 {
            return Err(InputError::Negative("apparent solute molality").into());
        }
        // Feed amounts reconstructed at the upper bound can round a few ulps high.
        let molality_limit = self.max_apparent_solute_mol_per_kg_water * (1.0 + 8.0 * f64::EPSILON);
        if temperature.value() != self.temperature_k
            || pressure.value() != self.pressure_pa
            || apparent_solute_molality > molality_limit
        {
            return Err(CalculationError::OutsideValidityDomain(format!(
                "aqueous catalog requires {} K, {} Pa and at most {} mol apparent solute per kg feed water",
                self.temperature_k, self.pressure_pa, self.max_apparent_solute_mol_per_kg_water
            )));
        }
        Ok(())
    }
}

/// Closed single-liquid chemistry selected from the positive apparent feed.
/// The three sets of records have independent, lexically sorted ID orders.
#[derive(Debug, Clone, PartialEq)]
pub struct AqueousSystem {
    apparent_feed: Vec<(ComponentId, f64)>,
    species: Vec<AqueousSpecies>,
    reactions: Vec<AqueousReaction>,
    seed_moles: Vec<f64>,
    element_moles: [f64; 6],
    proton_condition_mol: f64,
    apparent_solute_molality: f64,
    water_index: usize,
    water_molar_mass: f64,
    basis: AqueousActivityBasis,
    domain: AqueousDomain,
    metadata: DataMetadata,
}

impl AqueousSystem {
    /// Conserved apparent amounts in mol, with aliases resolved and zero entries retained.
    pub fn apparent_feed(&self) -> &[(ComponentId, f64)] {
        &self.apparent_feed
    }

    pub fn species(&self) -> &[AqueousSpecies] {
        &self.species
    }

    pub fn reactions(&self) -> &[AqueousReaction] {
        &self.reactions
    }

    /// Apparent-to-true mapping before equilibration, in catalog species order.
    pub fn seed_moles(&self) -> &[f64] {
        &self.seed_moles
    }

    pub fn element_moles(&self, element: AqueousElement) -> f64 {
        self.element_moles[element as usize]
    }

    /// Feed inventory of H - 2 O + 4 C (mol), accumulated from each apparent
    /// component so large solvent or NaCl contributions do not hide traces.
    pub fn proton_condition_mol(&self) -> f64 {
        self.proton_condition_mol
    }

    pub fn apparent_solute_molality(&self) -> f64 {
        self.apparent_solute_molality
    }

    pub fn water_index(&self) -> usize {
        self.water_index
    }

    pub fn water_molar_mass_kg_per_mol(&self) -> f64 {
        self.water_molar_mass
    }

    pub fn feed_water_kg(&self) -> f64 {
        self.seed_moles[self.water_index] * self.water_molar_mass
    }

    pub fn activity_basis(&self) -> AqueousActivityBasis {
        self.basis
    }

    pub fn domain(&self) -> AqueousDomain {
        self.domain
    }

    pub fn metadata(&self) -> &DataMetadata {
        &self.metadata
    }
}

/// Explicit aqueous-path recognition. `Ok(None)` denotes a feed of known
/// non-triggering components. A positive authored electrolyte triggers
/// construction, which requires water and mappings for every positive
/// apparent component. Unknown positive IDs are missing data. Zero amounts
/// never trigger chemistry or introduce internal species.
pub fn recognize_aqueous_electrolyte(
    feed_moles: &[(ComponentId, f64)],
) -> Result<Option<AqueousSystem>, CalculationError> {
    catalog()?.assemble(feed_moles, Chemistry::DetectedReactive)
}

/// Assemble the explicitly selected reduced aqueous reaction network. Allows a
/// dissolved CO₂ feed without a salt trigger.
pub fn assemble_reactive_aqueous_system(
    feed_moles: &[(ComponentId, f64)],
) -> Result<AqueousSystem, CalculationError> {
    catalog()?
        .assemble(feed_moles, Chemistry::ExplicitReactive)?
        .ok_or_else(|| InputError::ComponentMismatch.into())
}

/// Detect a positive NaCl feed for the fully dissociated binary eNRTL model.
/// The water and salt mappings define all true species and their amounts.
/// The catalog's reactive recognition entry point applies water dissociation.
pub fn recognize_aqueous_enrtl_nacl(
    feed_moles: &[(ComponentId, f64)],
) -> Result<Option<AqueousSystem>, CalculationError> {
    catalog()?.assemble(feed_moles, Chemistry::EnrtlNacl)
}

fn catalog() -> Result<&'static Catalog, CalculationError> {
    static CATALOG: OnceLock<Result<Catalog, CalculationError>> = OnceLock::new();
    CATALOG
        .get_or_init(|| Catalog::load(EXTRACT))
        .as_ref()
        .map_err(Clone::clone)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Chemistry {
    DetectedReactive,
    ExplicitReactive,
    EnrtlNacl,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FeedMapping {
    id: String,
    aliases: Vec<String>,
    #[serde(default)]
    electrolyte: bool,
    elements: Atoms,
    species: BTreeMap<String, i16>,
    #[serde(default)]
    reactions: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Extract {
    schema: String,
    version: String,
    equilibrium_constant_basis: AqueousActivityBasis,
    temperature_k: f64,
    pressure_pa: f64,
    max_apparent_solute_mol_per_kg_water: f64,
    water_molar_mass_kg_per_mol: f64,
    source: String,
    source_url: String,
    source_notice: String,
    species: Vec<AqueousSpecies>,
    reactions: Vec<AqueousReaction>,
    feed_mappings: Vec<FeedMapping>,
}

struct Catalog {
    extract: Extract,
    species: BTreeMap<String, usize>,
    reactions: BTreeMap<String, usize>,
    feed_ids: BTreeMap<String, usize>,
    water_mapping: usize,
}

impl Catalog {
    fn load(text: &str) -> Result<Self, CalculationError> {
        let extract: Extract = serde_json::from_str(text)
            .map_err(|error| missing(format!("aqueous catalog: {error}")))?;
        if extract.schema != SCHEMA || extract.version != VERSION {
            return Err(missing("aqueous catalog schema or version"));
        }
        Self::from_extract(extract, false)
    }

    fn from_extract(extract: Extract, solvent_dataset: bool) -> Result<Self, CalculationError> {
        if [&extract.source, &extract.source_url, &extract.source_notice]
            .iter()
            .any(|value| value.trim().is_empty())
            || [
                extract.temperature_k,
                extract.pressure_pa,
                extract.max_apparent_solute_mol_per_kg_water,
                extract.water_molar_mass_kg_per_mol,
            ]
            .iter()
            .any(|value| !value.is_finite() || *value <= 0.0)
        {
            return Err(missing("aqueous catalog provenance or domain"));
        }
        let mut species = BTreeMap::new();
        let mut solvent = None;
        for (index, record) in extract.species.iter().enumerate() {
            register(&mut species, &record.id, index)?;
            let atoms = record.elements;
            if atoms.counts().iter().all(|count| *count == 0)
                || (!solvent_dataset
                    && atoms.proton_condition() + i32::from(atoms.sodium)
                        - i32::from(atoms.chlorine)
                        != i32::from(record.charge))
                || (!solvent_dataset && atoms.nitrogen != 0)
            {
                return Err(missing(format!(
                    "invalid element or charge record {}",
                    record.id
                )));
            }
            if record.solvent
                && (solvent.replace(record).is_some()
                    || atoms.counts() != [2, 1, 0, 0, 0, 0]
                    || record.charge != 0)
            {
                return Err(missing("aqueous catalog must declare one water solvent"));
            }
        }
        let solvent = solvent.ok_or_else(|| missing("water solvent species"))?;
        let mut reactions = BTreeMap::new();
        for (index, reaction) in extract.reactions.iter().enumerate() {
            register(&mut reactions, &reaction.id, index)?;
            if !reaction.log10_k.is_finite()
                || !reaction.stoichiometry.values().any(|&value| value < 0)
                || !reaction.stoichiometry.values().any(|&value| value > 0)
            {
                return Err(missing(format!("invalid aqueous reaction {}", reaction.id)));
            }
            validate_balance(
                &extract,
                &species,
                &reaction.id,
                &reaction.stoichiometry,
                [0; 6],
            )?;
        }
        let mut feed_ids = BTreeMap::new();
        for (index, mapping) in extract.feed_mappings.iter().enumerate() {
            register(&mut feed_ids, &mapping.id, index)?;
            for alias in &mapping.aliases {
                register(&mut feed_ids, alias, index)?;
            }
            if mapping.species.is_empty() || mapping.species.values().any(|&value| value < 1) {
                return Err(missing(format!("invalid apparent mapping {}", mapping.id)));
            }
            validate_balance(
                &extract,
                &species,
                &mapping.id,
                &mapping.species,
                mapping.elements.counts().map(i32::from),
            )?;
            for id in &mapping.reactions {
                if !reactions.contains_key(id) {
                    return Err(missing(format!("reaction {id} required by {}", mapping.id)));
                }
            }
            if mapping.id != "water" && mapping.species.contains_key(&solvent.id) {
                return Err(missing(format!(
                    "unexpected solvent in mapping {}",
                    mapping.id
                )));
            }
        }
        let water_mapping = *feed_ids
            .get("water")
            .ok_or_else(|| missing("apparent water mapping"))?;
        let water = &extract.feed_mappings[water_mapping];
        if water.id != "water"
            || water.electrolyte
            || water.species.len() != 1
            || water.species.get(&solvent.id) != Some(&1)
            || water.reactions.is_empty()
        {
            return Err(missing("invalid apparent water mapping"));
        }
        Ok(Self {
            extract,
            species,
            reactions,
            feed_ids,
            water_mapping,
        })
    }

    fn assemble(
        &self,
        feed_moles: &[(ComponentId, f64)],
        chemistry: Chemistry,
    ) -> Result<Option<AqueousSystem>, CalculationError> {
        if feed_moles.is_empty() {
            return Err(InputError::EmptyComposition.into());
        }
        let mut canonical = BTreeMap::new();
        for (id, amount) in feed_moles {
            if !amount.is_finite() {
                return Err(InputError::NonFinite("apparent moles").into());
            }
            if *amount < 0.0 {
                return Err(InputError::Negative("apparent moles").into());
            }
            let mapping = self.feed_ids.get(id.as_str()).copied();
            let canonical_id = match mapping {
                Some(i) => ComponentId::new(&self.extract.feed_mappings[i].id)?,
                None => id.clone(),
            };
            if canonical.insert(canonical_id, (*amount, mapping)).is_some() {
                return Err(InputError::DuplicateComponent.into());
            }
        }
        let mut positive = Vec::new();
        let mut triggered = false;
        let mut water_moles = 0.0;
        for (id, &(amount, mapping)) in &canonical {
            if amount == 0.0 {
                continue;
            }
            if let Some(i) = mapping {
                triggered |= self.extract.feed_mappings[i].electrolyte;
                if i == self.water_mapping {
                    water_moles = amount;
                }
            } else if self.species.contains_key(id.as_str()) {
                return Err(CalculationError::UnsupportedCapability(format!(
                    "true species {} cannot be an apparent input",
                    id.as_str()
                )));
            } else {
                ComponentDatabase::embedded()?.get(id.as_str())?;
            }
            positive.push((id, amount, mapping));
        }
        if positive.is_empty() {
            return Err(InputError::ZeroTotal.into());
        }
        if !triggered && chemistry == Chemistry::DetectedReactive {
            return Ok(None);
        }
        if chemistry == Chemistry::EnrtlNacl {
            if let Some((id, _, _)) = positive
                .iter()
                .find(|(id, _, _)| !matches!(id.as_str(), "water" | "sodium-chloride"))
            {
                return Err(CalculationError::UnsupportedCapability(format!(
                    "binary aqueous eNRTL has no interactions for apparent component {}",
                    id.as_str()
                )));
            }
            if !triggered {
                return Ok(None);
            }
        }
        if water_moles == 0.0 {
            return Err(CalculationError::UnsupportedCapability(
                "aqueous electrolyte requires positive apparent water".into(),
            ));
        }
        let water_mass = water_moles * self.extract.water_molar_mass_kg_per_mol;
        if water_mass == 0.0 {
            return Err(InputError::NumericalRange.into());
        }

        let mut seeds = BTreeMap::new();
        let mut reaction_ids = BTreeSet::new();
        let mut element_moles = [0.0; 6];
        let mut proton_condition_mol = 0.0;
        let mut apparent_solute_molality = 0.0;
        for (id, amount, mapping) in positive {
            let index = mapping.ok_or_else(|| {
                CalculationError::UnsupportedCapability(format!(
                    "no aqueous electrolyte mapping for component {}",
                    id.as_str()
                ))
            })?;
            let mapping = &self.extract.feed_mappings[index];
            for (id, &coefficient) in &mapping.species {
                *seeds.entry(id.as_str()).or_insert(0.0) += amount * f64::from(coefficient);
            }
            if chemistry != Chemistry::EnrtlNacl {
                reaction_ids.extend(mapping.reactions.iter().map(String::as_str));
            }
            for (total, count) in element_moles.iter_mut().zip(mapping.elements.counts()) {
                *total += amount * f64::from(count);
            }
            proton_condition_mol += amount * f64::from(mapping.elements.proton_condition());
            if index != self.water_mapping {
                let molality = amount / water_mass;
                if molality == 0.0 {
                    return Err(InputError::NumericalRange.into());
                }
                apparent_solute_molality += molality;
            }
        }
        if !apparent_solute_molality.is_finite()
            || element_moles.iter().any(|amount| !amount.is_finite())
        {
            return Err(InputError::NumericalRange.into());
        }
        let mut reactions = Vec::new();
        for id in reaction_ids {
            let reaction = &self.extract.reactions[self.reactions[id]];
            for species_id in reaction.stoichiometry.keys() {
                seeds.entry(species_id.as_str()).or_insert(0.0);
            }
            reactions.push(reaction.clone());
        }
        let (species, seed_moles): (Vec<_>, Vec<_>) = seeds
            .into_iter()
            .map(|(id, amount)| (self.extract.species[self.species[id]].clone(), amount))
            .unzip();
        let water_index = species
            .iter()
            .position(|record| record.solvent)
            .expect("validated solvent mapping");
        let (domain, metadata) = if chemistry == Chemistry::EnrtlNacl {
            let parameters = ENRTL_NACL_V1.metadata();
            (
                AqueousDomain {
                    temperature_k: ENRTL_NACL_V1.temperature_k,
                    pressure_pa: ENRTL_NACL_V1.pressure_pa,
                    max_apparent_solute_mol_per_kg_water: ENRTL_NACL_V1.max_salt_molality,
                },
                DataMetadata {
                    identifier: format!("aqueous-nacl-mapping+{}", parameters.identifier),
                    version: format!("{}+{}", self.extract.version, parameters.version),
                    source: format!(
                        "Authored water and NaCl mappings in data/source-extracts/aqueous-speciation-v1.json. {}",
                        parameters.source
                    ),
                },
            )
        } else {
            (
                AqueousDomain {
                    temperature_k: self.extract.temperature_k,
                    pressure_pa: self.extract.pressure_pa,
                    max_apparent_solute_mol_per_kg_water: self
                        .extract
                        .max_apparent_solute_mol_per_kg_water,
                },
                DataMetadata {
                    identifier: "aqueous-speciation".into(),
                    version: self.extract.version.clone(),
                    source: format!("{} ({})", self.extract.source, self.extract.source_url),
                },
            )
        };
        Ok(Some(AqueousSystem {
            apparent_feed: canonical
                .into_iter()
                .map(|(id, (amount, _))| (id, amount))
                .collect(),
            species,
            reactions,
            seed_moles,
            element_moles,
            proton_condition_mol,
            apparent_solute_molality,
            water_index,
            water_molar_mass: self.extract.water_molar_mass_kg_per_mol,
            basis: self.extract.equilibrium_constant_basis,
            domain,
            metadata,
        }))
    }
}

fn missing(message: impl Into<String>) -> CalculationError {
    CalculationError::MissingParameter(message.into())
}

fn register(
    index: &mut BTreeMap<String, usize>,
    id: &str,
    position: usize,
) -> Result<(), CalculationError> {
    ComponentId::new(id).map_err(|_| missing(format!("invalid aqueous catalog ID {id:?}")))?;
    if index.insert(id.into(), position).is_some() {
        return Err(missing(format!("duplicate aqueous catalog ID {id}")));
    }
    Ok(())
}

fn validate_balance(
    extract: &Extract,
    species: &BTreeMap<String, usize>,
    id: &str,
    stoichiometry: &BTreeMap<String, i16>,
    expected: [i32; 6],
) -> Result<(), CalculationError> {
    let mut elements = [0_i64; 6];
    let mut charge = 0_i64;
    for (species_id, &coefficient) in stoichiometry {
        let index = species
            .get(species_id)
            .ok_or_else(|| missing(format!("species {species_id} required by {id}")))?;
        if coefficient == 0 {
            return Err(missing(format!(
                "zero coefficient for {species_id} in {id}"
            )));
        }
        let record = &extract.species[*index];
        for (total, count) in elements.iter_mut().zip(record.elements.counts()) {
            *total += i64::from(count) * i64::from(coefficient);
        }
        charge += i64::from(record.charge) * i64::from(coefficient);
    }
    if elements != expected.map(i64::from) || charge != 0 {
        return Err(missing(format!(
            "{id} violates elemental or charge balance"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_requires_species_reactions_and_balanced_records() {
        let extract: serde_json::Value = serde_json::from_str(EXTRACT).unwrap();
        Catalog::load(EXTRACT).unwrap();

        let mut missing_species = extract.clone();
        missing_species["species"].as_array_mut().unwrap().remove(2);
        assert!(matches!(
            Catalog::load(&missing_species.to_string()),
            Err(CalculationError::MissingParameter(message)) if message.contains("aqueous:hydroxide")
        ));

        let mut missing_reaction = extract.clone();
        missing_reaction["reactions"]
            .as_array_mut()
            .unwrap()
            .remove(1);
        assert!(matches!(
            Catalog::load(&missing_reaction.to_string()),
            Err(CalculationError::MissingParameter(message)) if message.contains("bicarbonate-association")
        ));

        let mut bad_charge = extract.clone();
        bad_charge["species"][2]["charge"] = 0.into();
        assert!(matches!(
            Catalog::load(&bad_charge.to_string()),
            Err(CalculationError::MissingParameter(message)) if message.contains("invalid element or charge")
        ));

        let mut bad_reaction = extract.clone();
        bad_reaction["reactions"][0]["stoichiometry"]["aqueous:hydroxide"] = 2.into();
        assert!(matches!(
            Catalog::load(&bad_reaction.to_string()),
            Err(CalculationError::MissingParameter(message)) if message.contains("balance")
        ));

        let mut bad_mapping = extract;
        bad_mapping["feed_mappings"][1]["species"]["aqueous:sodium-ion"] = 2.into();
        assert!(matches!(
            Catalog::load(&bad_mapping.to_string()),
            Err(CalculationError::MissingParameter(message)) if message.contains("sodium-chloride violates")
        ));
    }
}
