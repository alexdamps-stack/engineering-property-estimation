//! Independent utility-air packages. These use utility-specific mass bases
//! and never use the process mixture, caloric reference, or package selection.

use thermo_types::{
    CalculationError, CaloricReference, DataMetadata, ModelMetadata, Pressure, Temperature,
    ValidityStatus,
};

pub use thermo_data::lemmon_air::{DRY_AIR_COMPOSITION, DRY_AIR_MOLAR_MASS_KG_PER_MOL};
pub use thermo_models::{DRY_AIR_PRESSURE_RANGE_PA, DRY_AIR_TEMPERATURE_RANGE_K, DryAirProperties};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UtilityAirProvenance {
    pub model: ModelMetadata,
    pub data: DataMetadata,
    pub caloric_reference: CaloricReference,
    pub validity: ValidityStatus,
}

/// Fixed standard dry air for sensible heat balances.
#[derive(Debug, Clone, Copy, Default)]
pub struct DryAirPackage;

#[derive(Debug, Clone, PartialEq)]
pub struct DryAirState {
    pub properties: DryAirProperties,
    pub provenance: UtilityAirProvenance,
}

impl DryAirPackage {
    /// Evaluate dry-air gas properties at T (K) and absolute p (Pa).
    pub fn tp(
        self,
        temperature: Temperature,
        pressure: Pressure,
    ) -> Result<DryAirState, CalculationError> {
        Ok(DryAirState {
            properties: thermo_models::lemmon_dry_air(temperature, pressure)?,
            provenance: UtilityAirProvenance {
                model: ModelMetadata {
                    identifier: "lemmon-standard-dry-air".into(),
                    implementation_version: "1".into(),
                    formulation: "Fixed standard air, Helmholtz EOS (2000), Eqs. 24–34".into(),
                },
                data: DataMetadata {
                    identifier: "lemmon-standard-air-tables-3-9-12-13".into(),
                    version: "2000-v1".into(),
                    source: "https://doi.org/10.1063/1.1285884".into(),
                },
                caloric_reference: CaloricReference {
                    identifier: "lemmon-standard-air-native-v1".into(),
                    definition: "Lemmon Eq. (24) integration constants with ideal crystal zero at 0 K; enthalpy in J/kg dry air".into(),
                },
                validity: ValidityStatus::WithinDeclaredDomain,
            },
        })
    }
}
