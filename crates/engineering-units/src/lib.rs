//! Engineering display quantities and localized numbers. Calculations use SI.

mod decimal;
mod result_grid;

pub use DisplayUnitSet as DisplayUnits;
pub use decimal::{DecimalPreference, DecimalSeparator};
pub use result_grid::{
    DEFAULT_TABLE_FIGURES, format_edit_value, format_table_value, format_value, table_decimals,
};
use serde::{Deserialize, Serialize};

/// Display unit set stored with the project. Calculations are always SI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisplayUnitSet {
    /// °C, bar(a), kmol/h, kW.
    #[default]
    ProcessMetric,
    /// K, Pa(a), mol/s, W.
    Si,
}

/// Physical quantity of an editable field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Quantity {
    /// Temperature, stored in K.
    Temperature,
    /// Temperature difference, stored in K.
    TemperatureDifference,
    /// Absolute pressure, stored in Pa.
    Pressure,
    /// Pressure difference, stored in Pa.
    PressureDrop,
    /// Pressure drop per packed height, stored in Pa/m.
    PressureGradient,
    /// Molar flow, stored in mol/s.
    MolarFlow,
    /// Heat duty, stored in W, positive into the unit.
    Duty,
    /// Overall heat-transfer conductance, stored in W/K.
    ThermalConductance,
    /// Dimensionless fraction from 0 to 1 (split fraction, efficiency).
    Fraction,
    /// Dimensionless scale factor.
    Factor,
    /// Mass flow, stored in kg/s.
    MassFlow,
    /// Molar enthalpy, stored in J/mol.
    MolarEnthalpy,
    /// Specific enthalpy, stored in J/kg.
    SpecificEnthalpy,
    /// Specific heat capacity, stored in J/(kg K).
    SpecificHeatCapacity,
    /// Activation energy, stored in J/mol.
    ActivationEnergy,
    /// Molar entropy, stored in J/(mol K).
    MolarEntropy,
    /// Mass density, stored in kg/m³.
    Density,
    /// Dust concentration, stored in kg/m³ and displayed in mg/m³.
    DustConcentration,
    /// Dynamic viscosity, stored in Pa·s and displayed in µPa·s.
    GasViscosity,
    /// Particle diameter, stored in m and displayed in µm.
    ParticleDiameter,
    /// Volume, stored in m³.
    Volume,
    /// Area, stored in m².
    Area,
    /// Volumetric flow, stored in m³/s.
    VolumeFlow,
    /// Velocity, stored in m/s.
    Velocity,
    /// Length, stored in m.
    Length,
    /// Signed elevation change, stored in m.
    ElevationChange,
    /// Time, stored in s.
    Time,
    /// Heat-transfer coefficient, stored in W/(m² K).
    HeatTransferCoefficient,
    /// Absorbed heat per exposed surface area, stored in W/m².
    AbsorbedHeatFlux,
    /// Fuel heating value per mass, stored in J/kg.
    FuelHeatingValue,
    /// Absorbed-to-fired heat ratio, stored as a fraction.
    FiredHeaterEfficiency,
    /// Nonnegative increase in absorbed duty, stored as a fraction.
    DutyMargin,
}

pub const STANDARD_ATMOSPHERE_PA: f64 = 101_325.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnitOverride {
    Si,
    ProcessMetric,
    Kilopascal,
    BarGauge,
    TonnePerHour,
    Megawatt,
    Millimetre,
    Metre,
}

impl UnitOverride {
    pub fn choices(quantity: Quantity) -> &'static [Self] {
        match quantity {
            Quantity::Pressure => &[
                Self::Si,
                Self::Kilopascal,
                Self::ProcessMetric,
                Self::BarGauge,
            ],
            Quantity::PressureDrop => &[Self::Si, Self::Kilopascal, Self::ProcessMetric],
            Quantity::ParticleDiameter => &[Self::ProcessMetric, Self::Millimetre, Self::Metre],
            _ => &[Self::Si, Self::ProcessMetric],
        }
    }

    pub fn symbol(self, quantity: Quantity) -> &'static str {
        match self {
            Self::Si => DisplayUnits::Si.symbol(quantity),
            Self::ProcessMetric => DisplayUnits::ProcessMetric.symbol(quantity),
            Self::Kilopascal if quantity == Quantity::Pressure => "kPa(a)",
            Self::Kilopascal => "kPa",
            Self::BarGauge => "bar(g)",
            Self::TonnePerHour => "t/h",
            Self::Megawatt => "MW",
            Self::Millimetre => "mm",
            Self::Metre => "m",
        }
    }
}

impl UnitOverride {
    pub fn to_display(self, quantity: Quantity, si: f64, atmospheric_pressure_pa: f64) -> f64 {
        match self {
            Self::Si if quantity == Quantity::ParticleDiameter => {
                DisplayUnits::Si.si_to_display(quantity, si)
            }
            Self::Si => si,
            Self::ProcessMetric => DisplayUnits::ProcessMetric.si_to_display(quantity, si),
            Self::Kilopascal => si / 1_000.0,
            Self::BarGauge => (si - atmospheric_pressure_pa) / 100_000.0,
            Self::TonnePerHour => si * 3.6,
            Self::Megawatt => si / 1_000_000.0,
            Self::Millimetre => si * 1_000.0,
            Self::Metre => si,
        }
    }

    pub fn to_si(self, quantity: Quantity, value: f64, atmospheric_pressure_pa: f64) -> f64 {
        match self {
            Self::Si if quantity == Quantity::ParticleDiameter => {
                DisplayUnits::Si.display_to_si(quantity, value)
            }
            Self::Si => value,
            Self::ProcessMetric => DisplayUnits::ProcessMetric.display_to_si(quantity, value),
            Self::Kilopascal => value * 1_000.0,
            Self::BarGauge => value.mul_add(100_000.0, atmospheric_pressure_pa),
            Self::TonnePerHour => value / 3.6,
            Self::Megawatt => value * 1_000_000.0,
            Self::Millimetre => value / 1_000.0,
            Self::Metre => value,
        }
    }

    /// Parse a localized value in the displayed unit, or use its typed unit.
    pub fn parse_si(
        self,
        quantity: Quantity,
        text: &str,
        decimal: DecimalSeparator,
        compatible_units: &[Self],
        atmospheric_pressure_pa: f64,
    ) -> Option<f64> {
        let convert = |unit: Self, number| {
            let si = unit.to_si(quantity, decimal.parse(number)?, atmospheric_pressure_pa);
            si.is_finite().then_some(si)
        };
        let aliases: &[(&str, Self)] = match quantity {
            Quantity::Pressure => &[
                ("Pa", Self::Si),
                ("kPa", Self::Kilopascal),
                ("barg", Self::BarGauge),
                ("bara", Self::ProcessMetric),
            ],
            Quantity::Temperature => &[("C", Self::ProcessMetric)],
            Quantity::ParticleDiameter => &[("um", Self::ProcessMetric)],
            _ => &[],
        };
        convert(self, text).or_else(|| {
            let text = text.trim();
            if quantity == Quantity::Time {
                for (suffix, seconds) in [("min", 60.0), ("h", 3600.0)] {
                    if let Some(number) = text.strip_suffix(suffix) {
                        let si = decimal.parse(number)? * seconds;
                        return si.is_finite().then_some(si);
                    }
                }
            }
            compatible_units
                .iter()
                .copied()
                .map(|unit| (unit.symbol(quantity), unit))
                .chain(
                    aliases
                        .iter()
                        .copied()
                        .filter(|(_, unit)| compatible_units.contains(unit)),
                )
                .find_map(|(suffix, unit)| convert(unit, text.strip_suffix(suffix)?))
        })
    }

    pub fn drag_speed(self, quantity: Quantity) -> f64 {
        match self {
            Self::Si => DisplayUnits::Si.drag_speed(quantity),
            Self::ProcessMetric => DisplayUnits::ProcessMetric.drag_speed(quantity),
            Self::Kilopascal => 1.0,
            Self::BarGauge | Self::TonnePerHour | Self::Megawatt => 0.1,
            Self::Millimetre => 0.001,
            Self::Metre => 1e-6,
        }
    }
}

/// Labels, unit symbols and conversions of a [`DisplayUnits`] set.
pub trait DisplayUnitsExt: Copy {
    /// All unit sets, in menu order.
    const ALL: [DisplayUnits; 2];

    /// Menu label.
    fn label(self) -> &'static str;

    /// Unit symbol for a quantity. Absolute pressures are always marked `(a)`.
    fn symbol(self, q: Quantity) -> &'static str;

    /// Converts a stored SI value to this display set.
    fn si_to_display(self, q: Quantity, si: f64) -> f64;

    /// Converts a displayed value back to SI.
    fn display_to_si(self, q: Quantity, shown: f64) -> f64;

    /// Drag speed for editing a displayed value.
    fn drag_speed(self, q: Quantity) -> f64;

    /// Lowest displayed value the editor allows. Duty may be negative (heat
    /// removed); all other quantities are non-negative in SI. Strict
    /// positivity is reported by the flowsheet diagnostics, not clamped away.
    fn display_min(self, q: Quantity) -> f64;

    /// Highest displayed value the editor allows (fractions are capped at 1).
    fn display_max(self, q: Quantity) -> f64;
}

impl DisplayUnitsExt for DisplayUnits {
    const ALL: [DisplayUnits; 2] = [DisplayUnits::ProcessMetric, DisplayUnits::Si];

    fn label(self) -> &'static str {
        match self {
            DisplayUnits::Si => "SI",
            DisplayUnits::ProcessMetric => "Process metric",
        }
    }

    fn symbol(self, q: Quantity) -> &'static str {
        match (self, q) {
            (DisplayUnits::Si, Quantity::Temperature) => "K",
            (DisplayUnits::Si, Quantity::Pressure) => "Pa(a)",
            (DisplayUnits::Si, Quantity::PressureDrop) => "Pa",
            (DisplayUnits::Si, Quantity::PressureGradient) => "Pa/m",
            (DisplayUnits::Si, Quantity::MolarFlow) => "mol/s",
            (DisplayUnits::Si, Quantity::Duty) => "W",
            (DisplayUnits::Si, Quantity::ThermalConductance) => "W/K",
            (DisplayUnits::Si, Quantity::Fraction) => "–",
            (_, Quantity::Factor) => "×",
            (DisplayUnits::Si, Quantity::MassFlow) => "kg/s",
            (DisplayUnits::Si, Quantity::MolarEnthalpy | Quantity::ActivationEnergy) => "J/mol",
            (DisplayUnits::Si, Quantity::SpecificEnthalpy) => "J/kg",
            (DisplayUnits::ProcessMetric, Quantity::SpecificEnthalpy) => "kJ/kg",
            (_, Quantity::SpecificHeatCapacity) => "J/(kg K)",
            (DisplayUnits::Si, Quantity::MolarEntropy) => "J/(mol K)",
            (_, Quantity::Density) => "kg/m³",
            (_, Quantity::DustConcentration) => "mg/m³",
            (_, Quantity::GasViscosity) => "µPa·s",
            (_, Quantity::ParticleDiameter) => "µm",
            (_, Quantity::Volume) => "m³",
            (_, Quantity::Area) => "m²",
            (DisplayUnits::Si, Quantity::VolumeFlow) => "m³/s",
            (DisplayUnits::ProcessMetric, Quantity::VolumeFlow) => "m³/h",
            (_, Quantity::Length | Quantity::ElevationChange) => "m",
            (_, Quantity::Velocity) => "m/s",
            (_, Quantity::Time) => "s",
            (_, Quantity::TemperatureDifference) => "K",
            (_, Quantity::HeatTransferCoefficient) => "W/(m² K)",
            (DisplayUnits::Si, Quantity::AbsorbedHeatFlux) => "W/m²",
            (DisplayUnits::ProcessMetric, Quantity::AbsorbedHeatFlux) => "kW/m²",
            (DisplayUnits::Si, Quantity::FuelHeatingValue) => "J/kg",
            (DisplayUnits::ProcessMetric, Quantity::FuelHeatingValue) => "MJ/kg",
            (DisplayUnits::ProcessMetric, Quantity::Temperature) => "°C",
            (DisplayUnits::ProcessMetric, Quantity::Pressure) => "bar(a)",
            (DisplayUnits::ProcessMetric, Quantity::PressureDrop) => "bar",
            (DisplayUnits::ProcessMetric, Quantity::PressureGradient) => "mbar/m",
            (DisplayUnits::ProcessMetric, Quantity::MolarFlow) => "kmol/h",
            (DisplayUnits::ProcessMetric, Quantity::Duty) => "kW",
            (DisplayUnits::ProcessMetric, Quantity::ThermalConductance) => "kW/K",
            (DisplayUnits::ProcessMetric, Quantity::Fraction) => "%",
            (DisplayUnits::Si, Quantity::FiredHeaterEfficiency | Quantity::DutyMargin) => "–",
            (
                DisplayUnits::ProcessMetric,
                Quantity::FiredHeaterEfficiency | Quantity::DutyMargin,
            ) => "%",
            (DisplayUnits::ProcessMetric, Quantity::MassFlow) => "kg/h",
            (DisplayUnits::ProcessMetric, Quantity::MolarEnthalpy) => "kJ/kmol",
            (DisplayUnits::ProcessMetric, Quantity::ActivationEnergy) => "kJ/mol",
            (DisplayUnits::ProcessMetric, Quantity::MolarEntropy) => "kJ/(kmol K)",
        }
    }

    fn si_to_display(self, q: Quantity, si: f64) -> f64 {
        match (self, q) {
            (
                _,
                Quantity::DustConcentration | Quantity::GasViscosity | Quantity::ParticleDiameter,
            ) => si * 1.0e6,
            (DisplayUnits::Si, _) => si,
            (DisplayUnits::ProcessMetric, Quantity::Temperature) => si - 273.15,
            (DisplayUnits::ProcessMetric, Quantity::Pressure | Quantity::PressureDrop) => {
                si / 1.0e5
            }
            (DisplayUnits::ProcessMetric, Quantity::MolarFlow) => si * 3.6,
            (
                DisplayUnits::ProcessMetric,
                Quantity::Duty
                | Quantity::ThermalConductance
                | Quantity::ActivationEnergy
                | Quantity::AbsorbedHeatFlux
                | Quantity::SpecificEnthalpy,
            ) => si / 1.0e3,
            (DisplayUnits::ProcessMetric, Quantity::FuelHeatingValue) => si / 1.0e6,
            (
                DisplayUnits::ProcessMetric,
                Quantity::Fraction | Quantity::FiredHeaterEfficiency | Quantity::DutyMargin,
            ) => si * 100.0,
            (DisplayUnits::ProcessMetric, Quantity::PressureGradient) => si / 100.0,
            (DisplayUnits::ProcessMetric, Quantity::MassFlow | Quantity::VolumeFlow) => si * 3600.0,
            // kJ/kmol and kJ/(kmol K) equal J/mol and J/(mol K) numerically.
            (
                DisplayUnits::ProcessMetric,
                Quantity::MolarEnthalpy
                | Quantity::MolarEntropy
                | Quantity::Density
                | Quantity::TemperatureDifference
                | Quantity::SpecificHeatCapacity
                | Quantity::Factor,
            ) => si,
            (
                DisplayUnits::ProcessMetric,
                Quantity::Volume
                | Quantity::Area
                | Quantity::Velocity
                | Quantity::Length
                | Quantity::ElevationChange
                | Quantity::Time
                | Quantity::HeatTransferCoefficient,
            ) => si,
        }
    }

    fn display_to_si(self, q: Quantity, shown: f64) -> f64 {
        match (self, q) {
            (
                _,
                Quantity::DustConcentration | Quantity::GasViscosity | Quantity::ParticleDiameter,
            ) => shown / 1.0e6,
            (DisplayUnits::Si, _) => shown,
            (DisplayUnits::ProcessMetric, Quantity::Temperature) => shown + 273.15,
            (DisplayUnits::ProcessMetric, Quantity::Pressure | Quantity::PressureDrop) => {
                shown * 1.0e5
            }
            (DisplayUnits::ProcessMetric, Quantity::MolarFlow) => shown / 3.6,
            (
                DisplayUnits::ProcessMetric,
                Quantity::Duty
                | Quantity::ThermalConductance
                | Quantity::ActivationEnergy
                | Quantity::AbsorbedHeatFlux
                | Quantity::SpecificEnthalpy,
            ) => shown * 1.0e3,
            (DisplayUnits::ProcessMetric, Quantity::FuelHeatingValue) => shown * 1.0e6,
            (
                DisplayUnits::ProcessMetric,
                Quantity::Fraction | Quantity::FiredHeaterEfficiency | Quantity::DutyMargin,
            ) => shown / 100.0,
            (DisplayUnits::ProcessMetric, Quantity::PressureGradient) => shown * 100.0,
            (DisplayUnits::ProcessMetric, Quantity::MassFlow | Quantity::VolumeFlow) => {
                shown / 3600.0
            }
            (
                DisplayUnits::ProcessMetric,
                Quantity::MolarEnthalpy
                | Quantity::MolarEntropy
                | Quantity::Density
                | Quantity::TemperatureDifference
                | Quantity::SpecificHeatCapacity
                | Quantity::Factor,
            ) => shown,
            (
                DisplayUnits::ProcessMetric,
                Quantity::Volume
                | Quantity::Area
                | Quantity::Velocity
                | Quantity::Length
                | Quantity::ElevationChange
                | Quantity::Time
                | Quantity::HeatTransferCoefficient,
            ) => shown,
        }
    }

    fn drag_speed(self, q: Quantity) -> f64 {
        match (self, q) {
            (
                DisplayUnits::Si,
                Quantity::Fraction | Quantity::FiredHeaterEfficiency | Quantity::DutyMargin,
            ) => 0.001,
            (
                DisplayUnits::Si,
                Quantity::Pressure
                | Quantity::PressureDrop
                | Quantity::Duty
                | Quantity::ActivationEnergy
                | Quantity::ThermalConductance,
            ) => 100.0,
            (_, Quantity::MolarFlow) | (DisplayUnits::ProcessMetric, Quantity::PressureDrop) => {
                0.01
            }
            _ => 0.1,
        }
    }

    fn display_min(self, q: Quantity) -> f64 {
        match q {
            Quantity::Duty
            | Quantity::TemperatureDifference
            | Quantity::ElevationChange
            | Quantity::SpecificEnthalpy
            | Quantity::ActivationEnergy => f64::NEG_INFINITY,
            _ => self.si_to_display(q, 0.0),
        }
    }

    fn display_max(self, q: Quantity) -> f64 {
        match q {
            Quantity::Fraction | Quantity::FiredHeaterEfficiency => self.si_to_display(q, 1.0),
            _ => f64::INFINITY,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn particulate_quantities_keep_their_scale_in_both_display_sets() {
        for units in [DisplayUnits::Si, DisplayUnits::ProcessMetric] {
            for (quantity, symbol) in [
                (Quantity::DustConcentration, "mg/m³"),
                (Quantity::GasViscosity, "µPa·s"),
                (Quantity::ParticleDiameter, "µm"),
            ] {
                assert_eq!(units.symbol(quantity), symbol);
                assert_eq!(units.si_to_display(quantity, 2.5e-6), 2.5);
                assert_eq!(units.display_to_si(quantity, 2.5), 2.5e-6);
            }
        }
    }

    #[test]
    fn particle_diameter_accepts_explicit_units_in_every_display_basis() {
        let quantity = Quantity::ParticleDiameter;
        let choices = UnitOverride::choices(quantity);
        for display in [UnitOverride::Si, choices[0], choices[1], choices[2]] {
            for text in ["200 µm", "200 um", "0,2 mm", "0,0002 m"] {
                assert_eq!(
                    display.parse_si(
                        quantity,
                        text,
                        DecimalPreference::Comma.resolve(),
                        choices,
                        STANDARD_ATMOSPHERE_PA,
                    ),
                    Some(0.0002),
                    "{display:?}: {text}",
                );
            }
        }
    }

    #[test]
    fn typed_units_convert_the_localized_value_directly_to_si() {
        let comma = DecimalPreference::Comma.resolve();
        let units = [
            UnitOverride::Si,
            UnitOverride::ProcessMetric,
            UnitOverride::Megawatt,
        ];
        let parse = |text| {
            UnitOverride::Si.parse_si(Quantity::Duty, text, comma, &units, STANDARD_ATMOSPHERE_PA)
        };
        assert_eq!(parse(" 1,25 MW "), Some(1_250_000.0));
        assert_eq!(parse("1,25 kW"), Some(1_250.0));
        assert_eq!(parse("1,25"), Some(1.25));
        assert_eq!(parse("1,25 kg/h"), None);
        assert_eq!(parse("1.25 MW"), None);
        assert_eq!(parse("1e308 MW"), None);
    }
}
