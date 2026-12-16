//! Display unit sets (proposal section 4.3). The flowsheet model stores SI
//! values with absolute pressure; conversions here affect presentation and
//! editing only.

use std::collections::BTreeMap;
use thermo_types::CompositionBasis;

pub(crate) use engineering_desktop_style::numbers::{decimal_drag, decimal_for_context};
pub(crate) use engineering_units::{
    DecimalPreference, DecimalSeparator, STANDARD_ATMOSPHERE_PA, UnitOverride,
};
pub use engineering_units::{DisplayUnits, DisplayUnitsExt, Quantity};

pub use engineering_units::format_value;
pub(crate) use engineering_units::{DEFAULT_TABLE_FIGURES, format_table_value, table_decimals};

// Only quantities with distinct display choices need an override control.
pub(crate) const OVERRIDABLE: [(Quantity, &str); 14] = [
    (Quantity::Temperature, "Temperature"),
    (Quantity::Pressure, "Pressure"),
    (Quantity::PressureDrop, "Pressure drop"),
    (Quantity::PressureGradient, "Pressure gradient"),
    (Quantity::MolarFlow, "Molar flow"),
    (Quantity::MassFlow, "Mass flow"),
    (Quantity::ParticleDiameter, "Particle diameter"),
    (Quantity::VolumeFlow, "Volumetric flow"),
    (Quantity::Duty, "Duty"),
    (Quantity::ThermalConductance, "Thermal conductance"),
    (Quantity::Fraction, "Fraction"),
    (Quantity::MolarEnthalpy, "Molar enthalpy"),
    (Quantity::ActivationEnergy, "Activation energy"),
    (Quantity::MolarEntropy, "Molar entropy"),
];

/// Desktop-wide presentation options, independent of any loaded project.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DisplayOptions {
    overrides: [Option<UnitOverride>; OVERRIDABLE.len()],
    atmospheric_pressure_pa: f64,
    pub(crate) decimal: DecimalSeparator,
    pub(crate) table_figures: u8,
}

impl Default for DisplayOptions {
    fn default() -> Self {
        Self {
            overrides: [None; OVERRIDABLE.len()],
            atmospheric_pressure_pa: STANDARD_ATMOSPHERE_PA,
            decimal: DecimalSeparator::default(),
            table_figures: DEFAULT_TABLE_FIGURES,
        }
    }
}

impl DisplayOptions {
    pub(crate) fn active_overrides(
        self,
    ) -> impl Iterator<Item = (Quantity, &'static str, UnitOverride)> {
        OVERRIDABLE
            .into_iter()
            .zip(self.overrides)
            .filter_map(|((quantity, label), choice)| Some((quantity, label, choice?)))
    }

    pub(crate) fn new(
        overrides: &BTreeMap<Quantity, UnitOverride>,
        atmospheric_pressure_pa: f64,
        decimal: DecimalSeparator,
        table_figures: u8,
    ) -> Self {
        Self {
            overrides: OVERRIDABLE.map(|(quantity, _)| {
                overrides
                    .get(&quantity)
                    .copied()
                    .filter(|choice| UnitOverride::choices(quantity).contains(choice))
            }),
            atmospheric_pressure_pa,
            decimal,
            table_figures,
        }
    }
}

/// Effective unit and number formatting for the active project.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct UnitDisplay {
    pub(crate) set: DisplayUnits,
    pub(crate) options: DisplayOptions,
}

impl From<DisplayUnits> for UnitDisplay {
    fn from(set: DisplayUnits) -> Self {
        Self {
            set,
            ..Self::default()
        }
    }
}

/// Keep the SI value from the last edit so formatting on a display-unit
/// switch cannot change the physical input. Invalid text remains invalid.
#[derive(Default)]
pub(crate) struct Measurement {
    pub(crate) text: String,
    pub(crate) si: Option<f64>,
}

impl Measurement {
    pub(crate) fn from_si(si: Option<f64>, units: UnitDisplay, quantity: Quantity) -> Self {
        let mut measurement = Self {
            si,
            ..Self::default()
        };
        measurement.redisplay(units, quantity);
        measurement
    }

    pub(crate) fn parse(&mut self, units: UnitDisplay, quantity: Quantity) {
        self.si = units.parse_quantity_si(quantity, &self.text);
    }

    pub(crate) fn redisplay(&mut self, units: UnitDisplay, quantity: Quantity) {
        if let Some(value) = self.si {
            self.text = units
                .decimal()
                .format(units.si_to_display(quantity, value).to_string());
        }
    }

    pub(crate) fn positive(&self, field: &str, unit: &str) -> Result<f64, String> {
        self.si
            .filter(|&value| value > 0.0)
            .ok_or_else(|| format!("{field} must be finite and above 0 {unit}."))
    }
}

impl UnitDisplay {
    pub(crate) fn decimal(self) -> DecimalSeparator {
        self.options.decimal
    }

    pub(crate) fn value(self, value: f64) -> String {
        self.decimal().format(format_value(value))
    }

    pub(crate) fn compact_value(self, value: f64) -> String {
        let text = format_value(value);
        let number = if text.contains('.') && !text.contains('e') {
            text.trim_end_matches('0').trim_end_matches('.').to_owned()
        } else {
            text
        };
        self.decimal().format(number)
    }

    pub(crate) fn table_decimals(self, values: impl Iterator<Item = f64>) -> i32 {
        table_decimals(values, self.options.table_figures)
    }

    pub(crate) fn table_value(self, value: f64, decimals: i32) -> String {
        self.decimal().format(format_table_value(
            value,
            decimals,
            self.options.table_figures,
        ))
    }

    pub(crate) fn table_scalar(self, value: f64) -> String {
        self.table_value(value, self.table_decimals(std::iter::once(value)))
    }

    pub(crate) fn unit(self, quantity: Quantity) -> UnitOverride {
        let quantity = match quantity {
            Quantity::FiredHeaterEfficiency | Quantity::DutyMargin => Quantity::Fraction,
            _ => quantity,
        };
        OVERRIDABLE
            .iter()
            .position(|&(q, _)| q == quantity)
            .and_then(|index| self.options.overrides[index])
            .unwrap_or(match self.set {
                DisplayUnits::Si => UnitOverride::Si,
                DisplayUnits::ProcessMetric => UnitOverride::ProcessMetric,
            })
    }

    pub(crate) fn symbol(self, quantity: Quantity) -> &'static str {
        self.unit(quantity).symbol(quantity)
    }

    pub(crate) fn absolute_pressure(mut self) -> Self {
        if self.unit(Quantity::Pressure) == UnitOverride::BarGauge {
            self.options.overrides[OVERRIDABLE
                .iter()
                .position(|&(q, _)| q == Quantity::Pressure)
                .expect("pressure override")] = Some(UnitOverride::ProcessMetric);
        }
        self
    }

    pub(crate) fn fraction_symbol(self, basis: &'static str) -> &'static str {
        if self.symbol(Quantity::Fraction) == "%" {
            "%"
        } else {
            basis
        }
    }

    pub(crate) fn mole_fraction_symbol(self) -> &'static str {
        if self.symbol(Quantity::Fraction) == "%" {
            "mol%"
        } else {
            "mol/mol"
        }
    }

    pub(crate) fn mole_fraction_value(self, value: Option<f64>) -> String {
        self.composition_fraction_value(value, CompositionBasis::Mole)
    }

    pub(crate) fn composition_fraction_symbol(self, basis: CompositionBasis) -> &'static str {
        match basis {
            CompositionBasis::Mole => self.mole_fraction_symbol(),
            CompositionBasis::Mass if self.symbol(Quantity::Fraction) == "%" => "wt%",
            CompositionBasis::Mass => "kg/kg",
        }
    }

    pub(crate) fn composition_fraction_value(
        self,
        value: Option<f64>,
        basis: CompositionBasis,
    ) -> String {
        let value = value.map_or_else(
            || "–".to_owned(),
            |value| {
                let shown = self.si_to_display(Quantity::Fraction, value);
                let text = format!("{shown:.12}");
                self.decimal()
                    .format(text.trim_end_matches('0').trim_end_matches('.').to_owned())
            },
        );
        format!("{value} {}", self.composition_fraction_symbol(basis))
    }

    pub(crate) fn validate_mass_fraction(self, text: &str) -> Result<f64, String> {
        let text = text.trim();
        let value = if let Some(number) = text.strip_suffix("wt%") {
            self.decimal()
                .parse(number.trim())
                .map(|value| value / 100.0)
        } else if let Some(number) = text.strip_suffix("kg/kg") {
            self.decimal().parse(number.trim())
        } else {
            self.parse_quantity_si(Quantity::Fraction, text)
        };
        value
            .filter(|value| (0.0..=1.0).contains(value))
            .ok_or_else(|| {
                let max = self.si_to_display(Quantity::Fraction, 1.0);
                format!(
                    "Enter a mass fraction from 0 to {max} {}.",
                    self.composition_fraction_symbol(CompositionBasis::Mass)
                )
            })
    }

    pub(crate) fn validate_mole_fraction(self, text: &str) -> Result<f64, String> {
        let decimal = self.decimal();
        let text = text.trim();
        let value = if let Some(number) = text.strip_suffix("mol%") {
            decimal.parse(number.trim()).map(|value| value / 100.0)
        } else if let Some(number) = text.strip_suffix("mol/mol") {
            decimal.parse(number.trim())
        } else {
            self.parse_quantity_si(Quantity::Fraction, text)
        };
        value
            .filter(|value| (0.0..=1.0).contains(value))
            .ok_or_else(|| {
                let max = self.si_to_display(Quantity::Fraction, 1.0);
                format!(
                    "Enter a mole fraction from 0 to {max} {}.",
                    self.mole_fraction_symbol()
                )
            })
    }

    pub(crate) fn pressure_label(self) -> &'static str {
        if self.unit(Quantity::Pressure) == UnitOverride::BarGauge {
            "Gauge pressure"
        } else {
            "Absolute pressure"
        }
    }

    pub(crate) fn si_to_display(self, quantity: Quantity, si: f64) -> f64 {
        self.unit(quantity)
            .to_display(quantity, si, self.options.atmospheric_pressure_pa)
    }

    pub(crate) fn display_to_si(self, quantity: Quantity, shown: f64) -> f64 {
        self.unit(quantity)
            .to_si(quantity, shown, self.options.atmospheric_pressure_pa)
    }

    pub(crate) fn parse_quantity(self, quantity: Quantity, text: &str) -> Option<f64> {
        if let Some(value) = self.decimal().parse(text) {
            return Some(value);
        }
        let si = self.parse_quantity_si(quantity, text)?;
        let shown = self.si_to_display(quantity, si);
        shown.is_finite().then_some(shown)
    }

    pub(crate) fn validate_quantity(self, quantity: Quantity, text: &str) -> Result<f64, String> {
        self.validate_bounded(
            quantity,
            text,
            self.display_min(quantity)..=self.display_max(quantity),
            None,
        )
    }

    pub(crate) fn validate_bounded(
        self,
        quantity: Quantity,
        text: &str,
        bounds: std::ops::RangeInclusive<f64>,
        fixed_symbol: Option<&str>,
    ) -> Result<f64, String> {
        let symbol = fixed_symbol.unwrap_or_else(|| self.symbol(quantity));
        let expected = match quantity {
            Quantity::Fraction | Quantity::FiredHeaterEfficiency | Quantity::DutyMargin => {
                "Enter a fraction or percentage.".to_owned()
            }
            _ if symbol == "–" => "Enter a number without a unit.".to_owned(),
            _ => format!("Enter a number in {symbol} or a compatible unit."),
        };
        let si = if let Some(unit) = fixed_symbol {
            self.decimal()
                .parse(text.trim().strip_suffix(unit).unwrap_or(text))
        } else {
            self.parse_quantity_si(quantity, text)
        }
        .ok_or(expected)?;
        let shown = self.si_to_display(quantity, si);
        if !shown.is_finite() {
            return Err("Enter a smaller value.".into());
        }
        let (min, max) = bounds.into_inner();
        let bound = |value: f64| {
            let value = self.decimal().format(value.to_string());
            if symbol == "–" {
                value
            } else {
                format!("{value} {symbol}")
            }
        };
        if max.is_finite() && !(min..=max).contains(&shown) {
            return Err(format!(
                "Enter a value from {} to {}.",
                bound(min),
                bound(max)
            ));
        }
        if shown < min {
            return Err(format!("Enter {} or more.", bound(min)));
        }
        Ok(si)
    }

    fn parse_quantity_si(self, quantity: Quantity, text: &str) -> Option<f64> {
        self.unit(quantity).parse_si(
            quantity,
            text,
            self.decimal(),
            UnitOverride::choices(quantity),
            self.options.atmospheric_pressure_pa,
        )
    }

    pub(crate) fn drag_speed(self, quantity: Quantity) -> f64 {
        self.unit(quantity).drag_speed(quantity)
    }

    pub(crate) fn display_min(self, quantity: Quantity) -> f64 {
        match quantity {
            Quantity::Duty
            | Quantity::TemperatureDifference
            | Quantity::ElevationChange
            | Quantity::SpecificEnthalpy
            | Quantity::ActivationEnergy => f64::NEG_INFINITY,
            _ => self.si_to_display(quantity, 0.0),
        }
    }

    pub(crate) fn display_max(self, quantity: Quantity) -> f64 {
        match quantity {
            Quantity::Fraction | Quantity::FiredHeaterEfficiency => {
                self.si_to_display(quantity, 1.0)
            }
            _ => f64::INFINITY,
        }
    }
}

/// Suggested starting value for an unset field, expressed in SI.
pub fn starting_value(q: Quantity) -> f64 {
    match q {
        Quantity::Temperature => 298.15,
        Quantity::Pressure => 101_325.0,
        Quantity::MolarFlow => 1.0,
        Quantity::TemperatureDifference
        | Quantity::PressureDrop
        | Quantity::Duty
        | Quantity::DutyMargin
        | Quantity::FiredHeaterEfficiency
        | Quantity::AbsorbedHeatFlux
        | Quantity::FuelHeatingValue
        | Quantity::ElevationChange => 0.0,
        Quantity::Fraction => 0.5,
        Quantity::PressureGradient => 100.0,
        Quantity::Factor | Quantity::Velocity => 1.0,
        Quantity::MassFlow => 1.0,
        Quantity::VolumeFlow => 1e-3,
        Quantity::MolarEnthalpy
        | Quantity::ActivationEnergy
        | Quantity::MolarEntropy
        | Quantity::SpecificEnthalpy
        | Quantity::SpecificHeatCapacity
        | Quantity::Density
        | Quantity::DustConcentration => 0.0,
        Quantity::GasViscosity => 1.81e-5,
        Quantity::ParticleDiameter => 1e-6,
        Quantity::Volume | Quantity::Area | Quantity::Length => 1.0,
        Quantity::Time => 60.0,
        Quantity::HeatTransferCoefficient => 100.0,
        Quantity::ThermalConductance => 1_000.0,
    }
}

/// Scaled residuals at or below this size are round-off and shown as a bound.
pub const RESIDUAL_DISPLAY_FLOOR: f64 = 1e-12;

/// Formats a dimensionless scaled balance residual with two significant
/// digits. Values at or below [`RESIDUAL_DISPLAY_FLOOR`] are shown as
/// `< 1e-12` regardless of sign: their digits are floating-point round-off
/// that changes with solver numerics and carries no information.
pub fn format_residual(v: f64) -> String {
    if !v.is_finite() {
        return "—".into();
    }
    if v.abs() <= RESIDUAL_DISPLAY_FLOOR {
        return format!("< {RESIDUAL_DISPLAY_FLOOR:.0e}");
    }
    format!("{v:.1e}")
}

/// Formats a value of quantity `q` in the display set, with its unit.
pub fn format_quantity(u: impl Into<UnitDisplay>, q: Quantity, si: f64) -> String {
    let u = u.into();
    format!("{} {}", u.value(u.si_to_display(q, si)), u.symbol(q))
}

pub(crate) fn particle_bounds(units: UnitDisplay, lower: f64, upper: f64) -> String {
    let diameter = Quantity::ParticleDiameter;
    format!(
        "{}–{} {}",
        units.compact_value(units.si_to_display(diameter, lower)),
        units.compact_value(units.si_to_display(diameter, upper)),
        units.symbol(diameter),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_Q: [Quantity; 13] = [
        Quantity::MassFlow,
        Quantity::MolarEnthalpy,
        Quantity::ActivationEnergy,
        Quantity::MolarEntropy,
        Quantity::Density,
        Quantity::Fraction,
        Quantity::Temperature,
        Quantity::TemperatureDifference,
        Quantity::Pressure,
        Quantity::PressureDrop,
        Quantity::MolarFlow,
        Quantity::Duty,
        Quantity::ThermalConductance,
    ];

    #[test]
    fn conversions_round_trip() {
        for units in DisplayUnits::ALL {
            for q in ALL_Q {
                let si = 1234.5;
                let back = units.display_to_si(q, units.si_to_display(q, si));
                assert!((back - si).abs() <= 1e-9 * si, "{units:?} {q:?}");
            }
        }
    }

    #[test]
    fn process_metric_matches_definitions() {
        let m = DisplayUnits::ProcessMetric;
        assert_eq!(DisplayUnits::default(), m);
        assert!(m.si_to_display(Quantity::Temperature, 273.15).abs() < 1e-12);
        assert_eq!(m.si_to_display(Quantity::TemperatureDifference, 5.0), 5.0);
        assert!((m.si_to_display(Quantity::Pressure, 101_325.0) - 1.01325).abs() < 1e-12);
        assert!((m.si_to_display(Quantity::MolarFlow, 1.0) - 3.6).abs() < 1e-12);
        assert!((m.si_to_display(Quantity::Duty, -2500.0) + 2.5).abs() < 1e-12);
        assert_eq!(m.si_to_display(Quantity::ThermalConductance, 2_500.0), 2.5);
        assert_eq!(m.symbol(Quantity::ThermalConductance), "kW/K");
        assert_eq!(DisplayUnits::Si.symbol(Quantity::ThermalConductance), "W/K");
        // A pressure difference has no offset and no absolute marker.
        assert_eq!(m.si_to_display(Quantity::PressureDrop, 0.0), 0.0);
        assert_eq!(m.symbol(Quantity::PressureDrop), "bar");
        assert_eq!(m.symbol(Quantity::Pressure), "bar(a)");
        assert!((m.display_min(Quantity::Temperature) + 273.15).abs() < 1e-12);
        assert_eq!(m.display_min(Quantity::Duty), f64::NEG_INFINITY);
        assert!((m.si_to_display(Quantity::MassFlow, 1.0) - 3600.0).abs() < 1e-9);
    }

    #[test]
    fn activation_energy_parses_both_unit_suffixes() {
        let q = Quantity::ActivationEnergy;
        let metric = UnitDisplay::from(DisplayUnits::ProcessMetric);
        let si = UnitDisplay::from(DisplayUnits::Si);
        assert_eq!(metric.symbol(q), "kJ/mol");
        assert_eq!(si.symbol(q), "J/mol");
        assert_eq!(metric.parse_quantity(q, "-45000 J/mol"), Some(-45.0));
        assert_eq!(si.parse_quantity(q, "-45 kJ/mol"), Some(-45_000.0));
        assert_eq!(metric.display_min(q), f64::NEG_INFINITY);
    }

    #[test]
    fn quantity_drafts_validate_the_range_after_converting_suffixes() {
        let metric = UnitDisplay::from(DisplayUnits::ProcessMetric);
        let mut si = UnitDisplay::from(DisplayUnits::Si);
        assert!(
            metric
                .validate_quantity(Quantity::Fraction, "120%")
                .is_err()
        );
        assert!(si.validate_quantity(Quantity::Fraction, "1.2").is_err());
        assert_eq!(
            si.validate_quantity(Quantity::Fraction, "23 Pa"),
            Err("Enter a fraction or percentage.".into())
        );
        si.options.decimal = DecimalPreference::Comma.resolve();
        assert_eq!(
            si.validate_quantity(Quantity::Fraction, "62,5 %"),
            Ok(0.625)
        );
        assert_eq!(
            si.validate_quantity(Quantity::Pressure, "101,325 kPa"),
            Ok(101_325.0)
        );
    }

    #[test]
    fn overrides_read_and_write_si_with_the_chosen_gauge_reference() {
        let mut overrides = BTreeMap::from([
            (Quantity::Pressure, UnitOverride::BarGauge),
            (Quantity::MolarFlow, UnitOverride::Si),
        ]);
        let display = |overrides: &BTreeMap<Quantity, UnitOverride>| UnitDisplay {
            set: DisplayUnits::ProcessMetric,
            options: DisplayOptions::new(overrides, 98_000.0, DecimalSeparator::default(), 5),
        };
        let gauge = display(&overrides);
        assert_eq!(gauge.symbol(Quantity::Pressure), "bar(g)");
        assert_eq!(gauge.si_to_display(Quantity::Pressure, 98_000.0), 0.0);
        assert_eq!(gauge.si_to_display(Quantity::Pressure, 48_000.0), -0.5);
        assert_eq!(gauge.display_to_si(Quantity::Pressure, -0.5), 48_000.0);
        assert_eq!(gauge.display_min(Quantity::Pressure), -0.98);
        assert_eq!(gauge.si_to_display(Quantity::PressureDrop, 98_000.0), 0.98);
        assert_eq!(gauge.si_to_display(Quantity::MolarFlow, 7.0), 7.0);
        assert_eq!(gauge.symbol(Quantity::Temperature), "°C");

        overrides.insert(Quantity::Pressure, UnitOverride::Kilopascal);
        let absolute = display(&overrides);
        assert_eq!(absolute.symbol(Quantity::Pressure), "kPa(a)");
        assert_eq!(absolute.si_to_display(Quantity::Pressure, 98_000.0), 98.0);
        assert_eq!(absolute.display_to_si(Quantity::Pressure, 98.0), 98_000.0);
        assert_eq!(
            absolute.parse_quantity(Quantity::Pressure, "-0.5 barg"),
            Some(48.0)
        );
        assert_eq!(
            gauge.parse_quantity(Quantity::Pressure, "48 kPa(a)"),
            Some(-0.5)
        );
        assert_eq!(
            gauge.parse_quantity(Quantity::PressureDrop, "0.5 barg"),
            None
        );
        assert_eq!(
            gauge.parse_quantity(Quantity::Temperature, "-10 C"),
            Some(-10.0)
        );
    }

    #[test]
    fn decimal_separator_parses_finite_numbers_and_localizes_exports() {
        let comma = DecimalPreference::Comma.resolve();
        let dot = DecimalPreference::Dot.resolve();
        assert_eq!(comma.parse(" −0,5e2 "), Some(-50.0));
        assert_eq!(dot.parse(" -0.5e2 "), Some(-50.0));
        for invalid in ["NaN", "inf", "1e999", "1.234,5", "1,234.5", "3 5"] {
            assert_eq!(comma.parse(invalid), None);
            assert_eq!(dot.parse(invalid), None);
        }
        assert_eq!(comma.parse("1.5"), None);
        assert_eq!(dot.parse("1,5"), None);
        assert_eq!(comma.format("1.25e-4".to_owned()), "1,25e-4");
        assert_eq!(comma.csv_separator(), ';');
        assert_eq!(dot.csv_separator(), ',');
    }

    #[test]
    fn result_precision_respects_decimal_comma_and_display_overrides() {
        for (figures, expected) in [(3, ["123", "1,23e-7"]), (8, ["123,45679", "1,2345679e-7"])] {
            let options = DisplayOptions::new(
                &BTreeMap::from([(Quantity::Pressure, UnitOverride::Kilopascal)]),
                101_325.0,
                DecimalPreference::Comma.resolve(),
                figures,
            );
            let units = UnitDisplay {
                options,
                ..UnitDisplay::default()
            };
            let shown = units.si_to_display(Quantity::Pressure, 123_456.789);
            let decimals = units.table_decimals([shown].into_iter());
            assert_eq!(units.table_value(shown, decimals), expected[0]);
            assert_eq!(units.table_value(1.23456789e-7, decimals), expected[1]);
        }
    }

    #[test]
    fn values_are_formatted_without_nan() {
        assert_eq!(format_value(f64::NAN), "—");
        assert_eq!(format_value(f64::INFINITY), "—");
        assert_eq!(format_value(0.0), "0");
        assert_eq!(format_value(-58.9655), "-58.9655");
        assert_eq!(format_value(15.0), "15.0000");
        assert_eq!(format_value(0.964993), "0.964993");
        assert_eq!(format_value(-555838.418), "-555838");
        assert_eq!(format_value(2.5e6), "2.5000e6");
        assert_eq!(format_value(1.2e-7), "1.2000e-7");
        assert_eq!(
            format_quantity(DisplayUnits::ProcessMetric, Quantity::Pressure, 1.5e6),
            "15.0000 bar(a)"
        );
    }

    #[test]
    fn round_off_residuals_are_shown_as_a_bound() {
        for v in [0.0, 1.8e-16, 9.9e-17, -2.9e-17, -1e-12, 1e-12] {
            assert_eq!(format_residual(v), "< 1e-12", "{v:e}");
        }
        assert_eq!(format_residual(3.4e-9), "3.4e-9");
        assert_eq!(format_residual(-2.5e-6), "-2.5e-6");
        assert_eq!(format_residual(f64::NAN), "—");
    }
}
