//! IAPWS R7-97(2012) coefficients for Regions 1, 2 and 4.

use serde::Deserialize;
use std::sync::OnceLock;
use thermo_types::{CalculationError, DataMetadata};

const SOURCE: &str = include_str!("../../../data/source-extracts/iapws-if97-water-v1.json");

#[derive(Debug, Deserialize)]
pub struct If97Parameters {
    schema: String,
    version: String,
    source: String,
    pub specific_gas_constant_j_kg_k: f64,
    pub region1: Vec<(i32, i32, f64)>,
    pub region2_ideal: Vec<(i32, f64)>,
    pub region2_residual: Vec<(i32, i32, f64)>,
    pub region4: [f64; 10],
}

impl If97Parameters {
    pub fn metadata(&self) -> DataMetadata {
        DataMetadata {
            identifier: "iapws-if97-water".into(),
            version: self.version.clone(),
            source: self.source.clone(),
        }
    }
}

pub fn if97_parameters() -> Result<&'static If97Parameters, CalculationError> {
    static PARAMETERS: OnceLock<Result<If97Parameters, CalculationError>> = OnceLock::new();
    PARAMETERS
        .get_or_init(|| {
            let data: If97Parameters = serde_json::from_str(SOURCE).map_err(|error| {
                CalculationError::MissingParameter(format!(
                    "IAPWS-IF97 water coefficients: {error}"
                ))
            })?;
            if data.schema != "iapws-if97-water-v1"
                || data.version != "1.0.0"
                || data.region1.len() != 34
                || data.region2_ideal.len() != 9
                || data.region2_residual.len() != 43
            {
                return Err(CalculationError::MissingParameter(
                    "IAPWS-IF97 water coefficient schema, version or term count".into(),
                ));
            }
            Ok(data)
        })
        .as_ref()
        .map_err(Clone::clone)
}
