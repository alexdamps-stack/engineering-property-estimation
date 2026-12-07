use crate::Quantity;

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
        self.format_with_precision(value, Some(DISPLAY_DECIMALS))
    }

    pub fn format_rate(self, value: f64) -> String {
        format!("{} {}", self.format_value(value), self.unit())
    }

    pub fn format_residual(self, value: f64) -> String {
        // Rounding near the closure tolerance can hide which side the residual is on.
        format!(
            "{} {}",
            self.format_with_precision(value, None),
            self.unit()
        )
    }

    fn format_with_precision(self, value: f64, decimal_places: Option<usize>) -> String {
        let displayed = self.to_display(value);
        if self == Self::Energy && displayed == 0.0 && value != 0.0 {
            // Shift the decimal exponent even when kW is below the f64 range.
            let scientific = format!("{value:e}");
            let (mantissa, exponent) = scientific.split_once('e').expect("finite energy");
            let exponent: i32 = exponent.parse().expect("scientific exponent");
            return format!("{mantissa}e{}", exponent - 3);
        }
        format_value(displayed, decimal_places)
    }
}
