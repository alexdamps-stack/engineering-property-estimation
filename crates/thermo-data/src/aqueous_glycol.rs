//! Pinned CoolProp MEG and MPG coefficient extracts from Melinder (2010).

use std::sync::OnceLock;

use serde::Deserialize;
use thermo_types::{CalculationError, DataMetadata};

#[derive(Debug, Deserialize)]
pub struct GlycolCoefficients {
    name: String,
    source: String,
    pub temperature_base_k: f64,
    pub mass_fraction_base: f64,
    /// Each row is a mass-fraction polynomial, in ascending temperature powers.
    pub density: [[f64; 6]; 4],
    pub specific_heat: [[f64; 6]; 4],
    pub log_dynamic_viscosity: [[f64; 6]; 4],
    pub thermal_conductivity: [[f64; 6]; 4],
    pub freezing_temperature: [f64; 6],
}

impl GlycolCoefficients {
    pub fn metadata(&self) -> DataMetadata {
        DataMetadata {
            identifier: format!("coolprop-incomp-{}", self.name),
            version: "7.2.0-extract-v1".into(),
            source: self.source.clone(),
        }
    }
}

#[derive(Deserialize)]
pub struct GlycolDataset {
    pub ethylene_glycol: GlycolCoefficients,
    pub propylene_glycol: GlycolCoefficients,
}

pub fn glycol_dataset() -> Result<&'static GlycolDataset, CalculationError> {
    static DATA: OnceLock<Result<GlycolDataset, CalculationError>> = OnceLock::new();
    DATA.get_or_init(|| {
        serde_json::from_str(include_str!(
            "../../../data/source-extracts/aqueous-glycol-v1.json"
        ))
        .map_err(|error| {
            CalculationError::MissingParameter(format!("aqueous glycol coefficients: {error}"))
        })
    })
    .as_ref()
    .map_err(Clone::clone)
}
