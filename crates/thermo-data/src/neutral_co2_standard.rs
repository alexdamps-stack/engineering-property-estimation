//! Pinned data for the neutral CO₂–water standard-state candidate.

use serde::Deserialize;
use std::sync::OnceLock;
use thermo_types::{CalculationError, DataMetadata};

const SCHEMA: &str = "neutral-co2-standard-v1";
const SOURCE: &str = include_str!("../../../data/source-extracts/neutral-co2-standard-v1.json");

#[derive(Debug, Deserialize)]
pub struct NeutralCo2Coefficients {
    schema: String,
    version: String,
    pub henry: SaturationHenryCoefficients,
    pub volume: NeutralCo2VolumeCoefficients,
}

#[derive(Debug, Deserialize)]
pub struct SaturationHenryCoefficients {
    source: String,
    url: String,
    pub temperature_range_k: [f64; 2],
    pub water_critical_temperature_k: f64,
    pub water_critical_pressure_pa: f64,
    pub water_saturation_terms_coefficient_exponent: [[f64; 2]; 6],
    pub co2_in_water_abc: [f64; 3],
}

#[derive(Debug, Deserialize)]
pub struct NeutralCo2VolumeCoefficients {
    source: String,
    url: String,
    pub coefficients: [[f64; 3]; 2],
}

impl NeutralCo2Coefficients {
    pub fn metadata(&self) -> DataMetadata {
        DataMetadata {
            identifier: SCHEMA.into(),
            version: self.version.clone(),
            source: format!(
                "{} ({}). {} ({}).",
                self.henry.source, self.henry.url, self.volume.source, self.volume.url
            ),
        }
    }
}

pub fn neutral_co2_coefficients() -> Result<&'static NeutralCo2Coefficients, CalculationError> {
    static DATA: OnceLock<Result<NeutralCo2Coefficients, CalculationError>> = OnceLock::new();
    DATA.get_or_init(|| {
        let data: NeutralCo2Coefficients = serde_json::from_str(SOURCE)
            .map_err(|error| CalculationError::MissingParameter(format!("{SCHEMA}: {error}")))?;
        if data.schema != SCHEMA || data.version != "1.0.0" {
            return Err(CalculationError::MissingParameter(format!(
                "{SCHEMA}: invalid coefficient extract schema or version"
            )));
        }
        Ok(data)
    })
    .as_ref()
    .map_err(Clone::clone)
}
