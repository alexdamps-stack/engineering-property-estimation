//! Selected freshwater solubility constants from Sander (2023).

use std::{collections::BTreeMap, sync::OnceLock};

use serde::Deserialize;
use thermo_types::{CalculationError as Error, DataMetadata, Temperature};

use crate::{ComponentDatabase, REFERENCE_TEMPERATURE};

const VERSION: &str = "2026-12-02.1";

#[derive(Debug, Clone, Deserialize)]
pub struct AqueousHenryRecord {
    id: String,
    cas: String,
    hcp0: f64,
    #[serde(rename = "slope_K")]
    slope: Option<f64>,
    reference: String,
    reference_key: String,
    #[serde(rename = "type")]
    source_type: String,
    phase_equilibrium: bool,
}

impl AqueousHenryRecord {
    pub fn component_id(&self) -> &str {
        &self.id
    }

    pub fn reference(&self) -> &str {
        &self.reference
    }

    pub fn reference_key(&self) -> &str {
        &self.reference_key
    }

    pub fn source_type(&self) -> &str {
        &self.source_type
    }

    pub fn phase_equilibrium(&self) -> bool {
        self.phase_equilibrium
    }

    pub fn slope_kelvin(&self) -> Option<f64> {
        self.slope
    }

    /// Solubility convention c/p in mol/(m³ Pa). Inferred local evaluation
    /// window for the constant-slope approximation is 278.15–323.15 K.
    /// A datum without a slope is available at 298.15 K only.
    pub fn solubility(&self, temperature: Temperature) -> Result<f64, Error> {
        let t = temperature.value();
        match self.slope {
            Some(slope) if (278.15..=323.15).contains(&t) => {
                Ok(self.hcp0 * (slope * (1.0 / t - 1.0 / REFERENCE_TEMPERATURE)).exp())
            }
            None if t == REFERENCE_TEMPERATURE => Ok(self.hcp0),
            _ => Err(Error::OutsideValidityDomain(format!(
                "{} aqueous Henry data cover {}",
                self.id,
                if self.slope.is_some() {
                    "278.15–323.15 K (local van 't Hoff approximation)"
                } else {
                    "298.15 K only"
                }
            ))),
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct AqueousHenryDatabase {
    version: String,
    solvent: String,
    records: Vec<AqueousHenryRecord>,
    unavailable: BTreeMap<String, String>,
}

impl AqueousHenryDatabase {
    pub fn embedded() -> Result<&'static Self, Error> {
        static DATA: OnceLock<Result<AqueousHenryDatabase, Error>> = OnceLock::new();
        DATA.get_or_init(|| {
            let db: Self = serde_json::from_str(include_str!(
                "../../../data/source-extracts/aqueous-henry-flue-gas-v1.json"
            ))
            .map_err(|error| Error::MissingParameter(error.to_string()))?;
            if db.version != VERSION || db.solvent != "water" {
                return Err(Error::MissingParameter(
                    "invalid aqueous Henry extract header".into(),
                ));
            }
            let components = ComponentDatabase::embedded()?;
            for (i, record) in db.records.iter().enumerate() {
                let component = components.get(&record.id)?;
                if record.cas != component.cas()
                    || !record.hcp0.is_finite()
                    || record.hcp0 <= 0.0
                    || record.slope.is_some_and(|slope| !slope.is_finite())
                    || (record.phase_equilibrium && record.slope.is_none())
                    || db.records[..i].iter().any(|other| other.id == record.id)
                    || db.unavailable.contains_key(&record.id)
                {
                    return Err(Error::MissingParameter(format!(
                        "invalid aqueous Henry record {}",
                        record.id
                    )));
                }
            }
            for id in db.unavailable.keys() {
                components.get(id)?;
            }
            Ok(db)
        })
        .as_ref()
        .map_err(Clone::clone)
    }

    pub fn get(&self, id: &str) -> Result<&AqueousHenryRecord, Error> {
        if let Some(reason) = self.unavailable.get(id) {
            return Err(Error::UnsupportedCapability(format!(
                "{id} aqueous molecular Henry coefficient: {reason}"
            )));
        }
        self.records.iter().find(|row| row.id == id).ok_or_else(|| {
            Error::MissingParameter(format!("freshwater Henry coefficient for {id}"))
        })
    }

    pub fn phase_equilibrium_ids(&self) -> impl Iterator<Item = &str> {
        self.records
            .iter()
            .filter(|row| row.phase_equilibrium)
            .map(|row| row.id.as_str())
    }

    pub fn metadata(&self) -> DataMetadata {
        DataMetadata {
            identifier: "sander-aqueous-henry-flue-gas".into(),
            version: format!("5.0.0+{}", self.version),
            source: "Sander (2023), doi:10.5194/acp-23-10901-2023; curated freshwater rows".into(),
        }
    }
}
