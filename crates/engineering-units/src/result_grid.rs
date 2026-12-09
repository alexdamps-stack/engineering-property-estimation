pub const DEFAULT_TABLE_FIGURES: u8 = 5;

/// Format an editable reading with 15 significant digits. Round away typical
/// binary conversion noise and retain trace values in scientific notation.
/// Callers keep the original value until the user changes the text.
pub fn format_edit_value(value: f64) -> String {
    if !value.is_finite() || value == 0.0 {
        return format_value(value);
    }
    let trim = |number: &str| {
        number
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    };
    let magnitude = value.abs().log10().floor() as i32;
    if uses_exponent(magnitude) {
        let scientific = format!("{value:.14e}");
        let (mantissa, exponent) = scientific.split_once('e').expect("scientific notation");
        format!("{}e{exponent}", trim(mantissa))
    } else {
        let decimals = (14 - magnitude) as usize;
        trim(&format!("{value:.decimals$}"))
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editable_values_hide_conversion_noise_and_keep_trace_readings() {
        assert_eq!(format_edit_value(0.25425 * 100.0), "25.425");
        assert_eq!(format_edit_value(100.0), "100");
        assert_eq!(
            format_edit_value(0.123_456_789_012_345),
            "0.123456789012345"
        );
        assert_eq!(format_edit_value(1e-20), "1e-20");
    }
}
