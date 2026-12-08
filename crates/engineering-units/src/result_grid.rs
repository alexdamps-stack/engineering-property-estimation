pub const DEFAULT_TABLE_FIGURES: u8 = 5;

/// Formats a calculated value for display with about six significant
/// digits. Nonfinite values are never shown as numbers.
pub fn format_value(v: f64) -> String {
    if !v.is_finite() {
        return "—".into();
    }
    if v == 0.0 {
        return "0".into();
    }
    let magnitude = v.abs().log10().floor() as i32;
    if uses_exponent(magnitude) {
        return format!("{v:.4e}");
    }
    let decimals = (5 - magnitude).clamp(0, 6) as usize;
    format!("{v:.decimals$}")
}

fn uses_exponent(magnitude: i32) -> bool {
    !(-3..6).contains(&magnitude)
}

/// Use one decimal count per group of comparable fixed-notation readings.
/// The largest magnitude in that group sets the requested significant figures.
/// A row with only zeros or missing values uses zero decimals.
pub fn table_decimals(values: impl Iterator<Item = f64>, significant_figures: u8) -> i32 {
    let largest = values
        .filter(|value| value.is_finite())
        .map(f64::abs)
        .filter(|value| *value != 0.0 && !uses_exponent(value.log10().floor() as i32))
        .fold(0.0, f64::max);
    if largest == 0.0 {
        return 0;
    }
    let magnitude = largest.log10().floor() as i32;
    i32::from(significant_figures) - 1 - magnitude
}

/// Apply the row precision in fixed notation. Use scientific notation for
/// outlying values and for nonzero readings that would round to zero.
pub fn format_table_value(value: f64, decimals: i32, significant_figures: u8) -> String {
    if !value.is_finite() {
        return format_value(value);
    }
    let scientific = || {
        let places = usize::from(significant_figures.saturating_sub(1));
        format!("{value:.places$e}")
    };
    if value != 0.0 && uses_exponent(value.abs().log10().floor() as i32) {
        return scientific();
    }
    let rounded = if decimals < 0 {
        let scale = 10_f64.powi(-decimals);
        (value / scale).round() * scale
    } else {
        value
    };
    let rounded = if rounded == 0.0 { 0.0 } else { rounded };
    let places = decimals.max(0) as usize;
    let fixed = format!("{rounded:.places$}");
    if value != 0.0 && fixed.bytes().all(|byte| matches!(byte, b'-' | b'.' | b'0')) {
        scientific()
    } else {
        fixed
    }
}
