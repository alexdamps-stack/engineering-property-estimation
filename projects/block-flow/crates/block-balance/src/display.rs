use std::collections::BTreeMap;

use engineering_units::{
    DecimalSeparator, DisplayUnits, Quantity as Measure, STANDARD_ATMOSPHERE_PA, UnitOverride,
};
use serde::{Deserialize, Serialize};

use crate::Quantity;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProjectUnits {
    pub preset: DisplayUnits,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    overrides: BTreeMap<Measure, UnitOverride>,
}

impl ProjectUnits {
    pub const OVERRIDABLE: [(Measure, &'static str); 5] = [
        (Measure::MassFlow, "Mass flow"),
        (Measure::Duty, "Energy rate"),
        (Measure::Temperature, "Temperature"),
        (Measure::Pressure, "Absolute pressure"),
        (Measure::SpecificEnthalpy, "Specific enthalpy"),
    ];

    pub fn choices(quantity: Measure) -> &'static [UnitOverride] {
        use UnitOverride::*;
        match quantity {
            Measure::MassFlow => &[Si, ProcessMetric, TonnePerHour],
            Measure::Duty => &[Si, ProcessMetric, Megawatt],
            Measure::Pressure => &[Si, Kilopascal, ProcessMetric],
            _ => UnitOverride::choices(quantity),
        }
    }

    pub fn override_for(&self, quantity: Measure) -> Option<UnitOverride> {
        self.overrides.get(&quantity).copied()
    }

    pub fn set_override(&mut self, quantity: Measure, choice: Option<UnitOverride>) {
        if let Some(unit) = choice {
            if Self::is_compatible(quantity, unit) {
                self.overrides.insert(quantity, unit);
            }
        } else {
            self.overrides.remove(&quantity);
        }
    }

    pub(crate) fn is_default(&self) -> bool {
        self == &Self::default()
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        if self
            .overrides
            .iter()
            .all(|(&quantity, &unit)| Self::is_compatible(quantity, unit))
        {
            Ok(())
        } else {
            Err("The display units include an incompatible quantity or unit.".into())
        }
    }

    fn is_compatible(quantity: Measure, unit: UnitOverride) -> bool {
        Self::OVERRIDABLE.iter().any(|&(item, _)| item == quantity)
            && Self::choices(quantity).contains(&unit)
    }

    pub fn unit(&self, quantity: Measure) -> UnitOverride {
        self.override_for(quantity).unwrap_or(match self.preset {
            DisplayUnits::Si => UnitOverride::Si,
            DisplayUnits::ProcessMetric => UnitOverride::ProcessMetric,
        })
    }

    pub fn symbol(&self, quantity: Measure) -> &'static str {
        self.unit(quantity).symbol(quantity)
    }

    pub fn rate_symbol(&self, quantity: Quantity) -> &'static str {
        self.symbol(quantity.measure())
    }

    pub fn display_value(&self, quantity: Measure, si: f64) -> f64 {
        self.unit(quantity)
            .to_display(quantity, si, STANDARD_ATMOSPHERE_PA)
    }

    pub fn format_measure(&self, quantity: Measure, si: f64, decimal: DecimalSeparator) -> String {
        decimal.format(format_engineering(self.display_value(quantity, si)))
    }

    pub fn format_value(&self, quantity: Quantity, si: f64, decimal: DecimalSeparator) -> String {
        self.format_rate_value(quantity, si, decimal, Some(DISPLAY_DECIMALS))
    }

    /// Gets the decimal count for comparable readings supplied in SI units.
    pub fn grid_decimals(
        &self,
        quantity: Quantity,
        values: impl Iterator<Item = f64>,
        figures: u8,
    ) -> i32 {
        engineering_units::table_decimals(
            values.map(|si| self.display_value(quantity.measure(), si)),
            figures,
        )
    }

    /// Formats a grid value with the decimal count for its group of comparable readings.
    pub fn format_grid_value(
        &self,
        quantity: Quantity,
        si: f64,
        decimal: DecimalSeparator,
        decimals: i32,
        figures: u8,
    ) -> String {
        decimal.format(self.rate_number(quantity, si, |shown| {
            engineering_units::format_table_value(shown, decimals, figures)
        }))
    }

    pub fn format_rate(&self, quantity: Quantity, si: f64, decimal: DecimalSeparator) -> String {
        format!(
            "{} {}",
            self.format_value(quantity, si, decimal),
            self.rate_symbol(quantity)
        )
    }

    pub fn format_residual(
        &self,
        quantity: Quantity,
        si: f64,
        decimal: DecimalSeparator,
    ) -> String {
        format!(
            "{} {}",
            self.format_rate_value(quantity, si, decimal, None),
            self.rate_symbol(quantity)
        )
    }

    pub(crate) fn csv_value(
        &self,
        quantity: Quantity,
        si: f64,
        decimal: DecimalSeparator,
    ) -> String {
        decimal.format(self.rate_number(quantity, si, |shown| shown.to_string()))
    }

    fn format_rate_value(
        &self,
        quantity: Quantity,
        si: f64,
        decimal: DecimalSeparator,
        decimals: Option<usize>,
    ) -> String {
        decimal.format(self.rate_number(quantity, si, |shown| format_value(shown, decimals)))
    }

    fn rate_number(
        &self,
        quantity: Quantity,
        si: f64,
        format: impl FnOnce(f64) -> String,
    ) -> String {
        let displayed = self.display_value(quantity.measure(), si);
        if displayed != 0.0 || si == 0.0 {
            return format(displayed);
        }
        let adjustment = match self.unit(quantity.measure()) {
            UnitOverride::ProcessMetric if quantity == Quantity::Energy => 3,
            UnitOverride::Megawatt => 6,
            _ => return format(displayed),
        };
        // Represent subnormal power values that underflow in the display unit.
        let scientific = format!("{si:e}");
        let (mantissa, exponent) = scientific.split_once('e').expect("finite energy");
        let exponent: i32 = exponent.parse().expect("scientific exponent");
        format!("{mantissa}e{}", exponent - adjustment)
    }
}

const DISPLAY_DECIMALS: usize = 5;

/// Formats a human-readable value already converted to its display units.
pub fn format_engineering(value: f64) -> String {
    format_value(value, Some(DISPLAY_DECIMALS))
}

fn format_value(value: f64, decimal_places: Option<usize>) -> String {
    if value == 0.0 {
        return "0".into();
    }
    if !(0.001..1e9).contains(&value.abs()) {
        return format!("{value:e}");
    }
    let Some(decimal_places) = decimal_places else {
        return value.to_string();
    };
    format!("{value:.decimal_places$}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_owned()
}

impl Quantity {
    pub fn format_value(self, value: f64) -> String {
        ProjectUnits::default().format_value(self, value, DecimalSeparator::default())
    }

    pub fn format_rate(self, value: f64) -> String {
        ProjectUnits::default().format_rate(self, value, DecimalSeparator::default())
    }

    pub fn format_residual(self, value: f64) -> String {
        ProjectUnits::default().format_residual(self, value, DecimalSeparator::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engineering_units::DecimalPreference;

    #[test]
    fn balance_grid_uses_display_units_and_keeps_nonzero_rates_visible() {
        let mut units = ProjectUnits::default();
        units.set_override(Measure::Duty, Some(UnitOverride::Megawatt));
        let rates = [1_234_567.89, 8.75, 0.0];
        let quantity = Quantity::Energy;
        let decimal = DecimalPreference::Comma.resolve();
        let places = units.grid_decimals(quantity, rates.into_iter(), 3);
        assert_eq!(
            rates.map(|rate| units.format_grid_value(quantity, rate, decimal, places, 3)),
            ["1,23", "8,75e-6", "0,00"]
        );
        assert_eq!(units.csv_value(quantity, rates[0], decimal), "1,23456789");
        assert_eq!(units.format_residual(quantity, 0.001, decimal), "1e-9 MW");
        assert_ne!(
            units.format_grid_value(quantity, f64::from_bits(1), decimal, places, 3),
            "0,00"
        );
    }
}
