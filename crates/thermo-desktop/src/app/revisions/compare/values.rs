use engineering_units::format_edit_value;
use flowsheet_project::revision_diff::RevisionChange;
use serde_json::Value;

use crate::units::{Quantity, UnitDisplay};

pub(super) fn display(change: &RevisionChange, units: UnitDisplay) -> (String, [String; 2]) {
    let field = change.field_path.rsplit('/').next().unwrap_or_default();
    let values = change.structured_values();
    let [before, after] =
        values.map(|value| value.and_then(|value| display_value(field, value, units)));
    let name = if before.is_some() || after.is_some() {
        field_units(field).map_or(field, |(name, _)| name)
    } else {
        field
    };
    let label = change
        .field
        .trim_start_matches("Specification.")
        .split('.')
        .map(|part| readable(if part == field { name } else { part }))
        .collect::<Vec<_>>()
        .join(" · ");
    (
        label,
        [
            before.unwrap_or_else(|| change.before.clone()),
            after.unwrap_or_else(|| change.after.clone()),
        ],
    )
}

fn display_value(field: &str, value: &Value, units: UnitDisplay) -> Option<String> {
    match value {
        Value::Number(number) => {
            let (_, unit) = field_units(field)?;
            let si = number.as_f64()?;
            let (value, symbol) = match unit {
                FieldUnit::Project(quantity) => {
                    (units.si_to_display(quantity, si), units.symbol(quantity))
                }
                FieldUnit::Fixed(symbol) => (si, symbol),
                FieldUnit::MoleFraction => (
                    units.si_to_display(Quantity::Fraction, si),
                    units.mole_fraction_symbol(),
                ),
            };
            let number = units.decimal().format(format_edit_value(value));
            Some(format!("{number} {symbol}"))
        }
        Value::Object(object) => {
            // A whole record can be one change, for example when a sizing basis
            // was added or the selected heater specification changed.
            let mut converted = false;
            let fields = object
                .iter()
                .map(|(key, value)| {
                    if let Some(formatted) = display_value(key, value, units) {
                        converted = true;
                        let label = field_units(key).map_or(key.as_str(), |(name, _)| name);
                        format!("{}: {formatted}", readable(label))
                    } else {
                        format!("{}: {value}", readable(key))
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            converted.then(|| format!("{{{fields}}}"))
        }
        Value::Array(values) => {
            let mut converted = false;
            let entries = values
                .iter()
                .map(|value| {
                    display_value(field, value, units).map_or_else(
                        || value.to_string(),
                        |formatted| {
                            converted = true;
                            formatted
                        },
                    )
                })
                .collect::<Vec<_>>()
                .join(match units.decimal().csv_separator() {
                    ';' => "; ",
                    _ => ", ",
                });
            converted.then(|| format!("[{entries}]"))
        }
        _ => None,
    }
}

fn readable(key: &str) -> String {
    let mut chars = key.chars();
    chars.next().map_or_else(String::new, |first| {
        format!(
            "{}{}",
            first.to_uppercase(),
            chars.as_str().replace('_', " ")
        )
    })
}

enum FieldUnit {
    Project(Quantity),
    Fixed(&'static str),
    MoleFraction,
}

fn field_units(key: &str) -> Option<(&str, FieldUnit)> {
    use FieldUnit::{Fixed, Project};
    use Quantity::*;

    match key {
        "feed_mole_fractions" => return Some((key, FieldUnit::MoleFraction)),
        "specified_w" => return Some(("Specified duty", Project(Duty))),
        "specified_pa" => return Some(("Specified pressure", Project(Pressure))),
        "u_w_m2_k" => {
            return Some((
                "Heat transfer coefficient",
                Project(HeatTransferCoefficient),
            ));
        }
        "temperature_k" => return Some(("Temperature", Project(Temperature))),
        "pressure_pa" => return Some(("Pressure", Project(Pressure))),
        "volume_percent" => return Some(("Volume fraction", Fixed("%"))),
        "fraction" | "fraction_to_first" | "efficiency" | "heavy_key_recovery"
        | "light_key_recovery" => return Some((key, Project(Fraction))),
        "humidity_ratio_kg_kg_dry_air" => {
            return Some(("Humidity ratio", Fixed("kg/kg dry air")));
        }
        _ => {}
    }

    // The project records encode SI units in their field names. Check the
    // longer suffixes first and distinguish differences from absolute values.
    let unit_suffixes = [
        ("_approach_k", Project(TemperatureDifference)),
        ("_difference_k", Project(TemperatureDifference)),
        ("_temperature_k", Project(Temperature)),
        ("_pa_m", Project(PressureGradient)),
        ("_pa_s", Project(GasViscosity)),
        ("_drop_pa", Project(PressureDrop)),
        ("_increase_pa", Project(PressureDrop)),
        ("_margin_pa", Project(PressureDrop)),
        ("_pa", Project(Pressure)),
        ("_w_m2_k", Project(HeatTransferCoefficient)),
        ("_w_m2", Project(AbsorbedHeatFlux)),
        ("_w_k", Project(ThermalConductance)),
        ("_w", Project(Duty)),
        ("_j_mol_k", Project(MolarEntropy)),
        ("_j_mol", Project(MolarEnthalpy)),
        ("_j_kg_k", Project(SpecificHeatCapacity)),
        ("_j_kg", Project(SpecificEnthalpy)),
        ("_mol_s", Project(MolarFlow)),
        ("_kg_s", Project(MassFlow)),
        ("_kg_m3", Project(Density)),
        ("_m3_s", Project(VolumeFlow)),
        ("_m_s", Project(Velocity)),
        ("_m3", Project(Volume)),
        ("_m2", Project(Area)),
        ("_n_m", Fixed("N/m")),
        ("_m", Project(Length)),
        ("_per_s", Fixed("1/s")),
        ("_s", Project(Time)),
        ("_deg", Fixed("°")),
        ("_m3_per_mol_charged", Fixed("m³/mol")),
        ("_mol", Fixed("mol")),
    ];
    let exact = match key {
        "low_flow_total_pressure_pa" | "high_flow_total_pressure_pa" => {
            Some(("_pa", Project(PressureDrop)))
        }
        "approach_k" | "difference_k" => Some(("_k", Project(TemperatureDifference))),
        "activation_energy_j_mol" => Some(("_j_mol", Project(ActivationEnergy))),
        "fuel_heating_value_j_kg" => Some(("_j_kg", Project(FuelHeatingValue))),
        "seed_diameter_m" | "mesh_edges_m" | "product_mesh_edges_m" => {
            Some(("_m", Project(ParticleDiameter)))
        }
        "elevation_change_m" => Some(("_m", Project(ElevationChange))),
        _ => None,
    };
    if key.ends_with("_fraction") || key.ends_with("_efficiency") {
        return Some((key, Project(Fraction)));
    }
    let (suffix, unit) = exact.or_else(|| {
        unit_suffixes
            .into_iter()
            .find(|(suffix, _)| key.ends_with(suffix))
    })?;
    // Temperature, pressure and approach are part of the field's label.
    let name = match suffix {
        "_approach_k" | "_difference_k" | "_temperature_k" | "_drop_pa" | "_increase_pa"
        | "_margin_pa" => &key[..key.rfind('_')?],
        _ => key.strip_suffix(suffix)?,
    };
    Some((name, unit))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::DisplayUnits;
    use serde_json::json;

    #[test]
    fn fan_curve_rises_ignore_the_gauge_reference() {
        use crate::units::{DisplayOptions, UnitOverride};
        let curve = json!({
            "low_flow_total_pressure_pa": 500,
            "high_flow_total_pressure_pa": 250
        });
        for reference in [101_325.0, 98_000.0] {
            let units = UnitDisplay {
                set: DisplayUnits::ProcessMetric,
                options: DisplayOptions::new(
                    &[(Quantity::Pressure, UnitOverride::BarGauge)].into(),
                    reference,
                    Default::default(),
                    5,
                ),
            };
            for (key, expected) in [
                ("low_flow_total_pressure_pa", "0.005 bar"),
                ("high_flow_total_pressure_pa", "0.0025 bar"),
            ] {
                assert_eq!(
                    display_value(key, &curve[key], units).as_deref(),
                    Some(expected)
                );
                assert!(
                    display_value("curve", &curve, units)
                        .unwrap()
                        .contains(expected)
                );
            }
            assert_eq!(
                display_value("ambient_pressure_pa", &json!(reference), units).as_deref(),
                Some("0 bar(g)")
            );
        }
    }

    #[test]
    fn converts_quantities_inside_a_changed_record() {
        let value = json!({"hot_end_approach_k": 10.0, "temperature_k": 298.15, "passes": 2});
        let units = UnitDisplay::from(DisplayUnits::ProcessMetric);
        assert_eq!(
            display_value("thermal", &value, units).as_deref(),
            Some("{Hot end approach: 10 K, Passes: 2, Temperature: 25 °C}")
        );
    }
}
