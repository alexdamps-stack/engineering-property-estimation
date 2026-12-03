//! Independent utility-air packages. These use utility-specific mass bases
//! and never use the process mixture, caloric reference, or package selection.

use thermo_types::{
    CalculationError, CaloricReference, DataMetadata, ModelMetadata, Pressure, Temperature,
    ValidityStatus,
};

pub use thermo_data::lemmon_air::{DRY_AIR_COMPOSITION, DRY_AIR_MOLAR_MASS_KG_PER_MOL};
pub use thermo_data::rp1485::MOIST_AIR_DRY_MOLAR_MASS_KG_PER_MOL;
pub use thermo_models::{DRY_AIR_PRESSURE_RANGE_PA, DRY_AIR_TEMPERATURE_RANGE_K, DryAirProperties};
pub use thermo_models::{
    HUMID_AIR_PRESSURE_RANGE_PA, HUMID_AIR_TEMPERATURE_RANGE_K, HumidAirDewPoint,
    HumidAirProperties, MoistureSpec,
};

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

/// Ambient psychrometrics on the ASHRAE dry-air mass basis.
#[derive(Debug, Clone, Copy, Default)]
pub struct HumidAirPackage;

#[derive(Debug, Clone, PartialEq)]
pub struct HumidAirState {
    pub properties: HumidAirProperties,
    pub provenance: UtilityAirProvenance,
}

/// Equilibrium cooling with a separate drain at the outlet temperature and
/// pressure. Dry carrier air is conserved and liquid condensate drains without
/// droplet entrainment. Quantities are per unit inlet dry-air mass.
#[derive(Debug, Clone, PartialEq)]
pub struct HumidAirCooling {
    pub inlet: HumidAirState,
    pub outlet: HumidAirState,
    pub condensate: Option<AirCoolingCondensate>,
    /// Energy transfer out of the air and drain together, J/kg dry air.
    pub heat_removed_j_per_kg_dry_air: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AirCoolingCondensate {
    pub temperature: Temperature,
    pub pressure: Pressure,
    pub mass_kg_per_kg_dry_air: f64,
    /// IAPWS-IF97 Region 1 liquid enthalpy, J/kg water.
    pub enthalpy_j_per_kg_water: f64,
}

impl HumidAirPackage {
    /// Evaluate dry-bulb temperature in K, absolute pressure in Pa and exactly
    /// one moisture input.
    pub fn state(
        self,
        dry_bulb: Temperature,
        pressure: Pressure,
        moisture: MoistureSpec,
    ) -> Result<HumidAirState, CalculationError> {
        Ok(HumidAirState {
            properties: thermo_models::rp1485_humid_air(dry_bulb, pressure, moisture)?,
            provenance: UtilityAirProvenance {
                model: ModelMetadata {
                    identifier: "ashrae-rp1485-ambient-humid-air".into(),
                    implementation_version: "1".into(),
                    formulation: "RP-1485 air/water virial gas and liquid-water enhancement; IF97 liquid drain".into(),
                },
                data: DataMetadata {
                    identifier: "rp1485-lemmon-iapws-air-water".into(),
                    version: "v1".into(),
                    source: "https://doi.org/10.1080/10789669.2009.10390874; https://iapws.org/documents/release".into(),
                },
                caloric_reference: CaloricReference {
                    identifier: "ashrae-273.15K-dry-air-iapws-water-v1".into(),
                    definition: "Dry air h=0 at 273.15 K and 101325 Pa in the virial EOS; H2O on the IAPWS triple-point liquid u=0 datum. Humid-air h in J/kg dry air, condensate h in J/kg water".into(),
                },
                validity: ValidityStatus::WithinDeclaredDomain,
            },
        })
    }

    /// Imposed-temperature cooling at common absolute pressure. If cooling
    /// passes the dew point, the outlet gas is saturated and the remaining
    /// water exits through the liquid drain.
    pub fn cool_at_constant_pressure(
        self,
        inlet_temperature: Temperature,
        pressure: Pressure,
        inlet_moisture: MoistureSpec,
        outlet_temperature: Temperature,
    ) -> Result<HumidAirCooling, CalculationError> {
        if outlet_temperature > inlet_temperature {
            return Err(CalculationError::OutsideValidityDomain(
                "humid-air cooling requires an outlet at or below inlet temperature".into(),
            ));
        }
        let inlet = self.state(inlet_temperature, pressure, inlet_moisture)?;
        if outlet_temperature == inlet_temperature {
            return Ok(HumidAirCooling {
                outlet: inlet.clone(),
                inlet,
                condensate: None,
                heat_removed_j_per_kg_dry_air: 0.0,
            });
        }
        let w_in = inlet.properties.humidity_ratio_kg_per_kg_dry_air;
        let saturated = self.state(
            outlet_temperature,
            pressure,
            MoistureSpec::RelativeHumidity(1.0),
        )?;
        let w_sat = saturated.properties.humidity_ratio_kg_per_kg_dry_air;
        let (outlet, condensate) = if w_in > w_sat {
            let condensate = AirCoolingCondensate {
                temperature: outlet_temperature,
                pressure,
                mass_kg_per_kg_dry_air: w_in - w_sat,
                enthalpy_j_per_kg_water: thermo_models::rp1485_condensate_enthalpy(
                    outlet_temperature,
                    pressure,
                )?,
            };
            (saturated, Some(condensate))
        } else {
            let outlet = self.state(
                outlet_temperature,
                pressure,
                MoistureSpec::HumidityRatio(w_in),
            )?;
            (outlet, None)
        };
        let drain_enthalpy = condensate.map_or(0.0, |drain| {
            drain.mass_kg_per_kg_dry_air * drain.enthalpy_j_per_kg_water
        });
        Ok(HumidAirCooling {
            heat_removed_j_per_kg_dry_air: inlet.properties.enthalpy_j_per_kg_dry_air
                - outlet.properties.enthalpy_j_per_kg_dry_air
                - drain_enthalpy,
            inlet,
            outlet,
            condensate,
        })
    }
}
