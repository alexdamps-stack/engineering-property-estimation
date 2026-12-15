use eframe::egui::Ui;
use property_packages::PackageDescriptor;
use property_packages::reactive_analysis::ReactiveModel;

use super::{Calculation, Report};
use crate::component_display::ComponentDisplay;
use crate::dropdown::dropdown;
use crate::panels::project_section;
use crate::symbols::Theme;
use crate::units::{Quantity, UnitDisplay, format_quantity};

impl Report {
    pub(super) fn show_reactive(&self, ui: &mut Ui, units: UnitDisplay, current: bool) {
        let selection = self.package.selection();
        let descriptor = PackageDescriptor::reactive_analysis(&selection.components)
            .expect("reactive calculation has a supported roster");
        let mode = if self.input.calculation == Calculation::ReactivePh {
            "PH"
        } else {
            "TP"
        };
        let pressure = format_quantity(
            units.absolute_pressure(),
            Quantity::Pressure,
            self.input.pressure_pa,
        );
        ui.colored_label(
            Theme::for_ui(ui).warning,
            format!(
                "Experimental result · {} · {mode} · {pressure}",
                descriptor.display_name
            ),
        );
        let points = self
            .reactive
            .as_ref()
            .map_or(&[][..], |result| result.points.as_slice());
        ui.label(format!(
            "Completed {} of {} requested points.",
            points.len(),
            self.input.values.len()
        ));
        if let Some(failure) = &self.failure {
            ui.colored_label(
                Theme::for_ui(ui).error,
                format!(
                    "Stopped at point {}. {}",
                    points.len() + 1,
                    crate::solve::plain_diagnostic(&failure.error)
                ),
            );
        }
        if let Some(result) = &self.reactive {
            project_section(ui, "Run inputs and provenance", |ui| {
                ui.label(format!(
                    "Model · {} ({})",
                    result.analysis.model.identifier, result.analysis.model.implementation_version
                ));
                ui.label(&result.analysis.model.formulation);
                for data in &result.analysis.data {
                    ui.label(format!("Data · {} ({})", data.identifier, data.version))
                        .on_hover_text(&data.source);
                }
                ui.label(format!("Engine · {}", self.package.provenance().engine));
                ui.label(format!(
                    "Caloric reference · {}",
                    descriptor.caloric_reference
                ));
                if let Some([lo, hi]) = self.input.bracket_k {
                    ui.label(format!(
                        "Temperature bracket · {}–{}",
                        format_quantity(units, Quantity::Temperature, lo),
                        format_quantity(units, Quantity::Temperature, hi)
                    ));
                }
                if let Some(flow) = self.input.total_flow {
                    ui.label(format!(
                        "Total molar flow · {}",
                        format_quantity(units, Quantity::MolarFlow, flow)
                    ));
                }
                ui.strong(format!(
                    "Input mole fractions ({})",
                    units.mole_fraction_symbol()
                ));
                for (id, fraction) in selection.components.iter().zip(&self.input.fractions) {
                    ui.label(format!(
                        "{} · {}",
                        ComponentDisplay::new(id).label(),
                        units.value(units.si_to_display(Quantity::Fraction, *fraction))
                    ));
                }
            });
        }
        if points.is_empty() {
            return;
        }
        let mea = matches!(descriptor.model, ReactiveModel::Mea);
        if mea {
            ui.label("pH is unavailable because the reduced MEA model omits hydrogen ions.");
        }
        let mut headers = vec![
            format!("Temperature ({})", units.symbol(Quantity::Temperature)),
            format!("Liquid ({})", units.mole_fraction_symbol()),
            format!("Vapor ({})", units.mole_fraction_symbol()),
            format!("Molar enthalpy ({})", units.symbol(Quantity::MolarEnthalpy)),
            "pH".into(),
        ];
        if mea {
            headers.push("Liquid loading (mol CO₂/mol MEA)".into());
        }
        let display = |quantity, value| Some(units.si_to_display(quantity, value));
        let readings: Vec<_> = points
            .iter()
            .map(|point| {
                let total: f64 = point.phase_amounts.iter().sum();
                let [liquid, vapor] = point
                    .phase_amounts
                    .map(|amount| display(Quantity::Fraction, amount / total));
                [
                    display(Quantity::Temperature, point.temperature_k),
                    liquid,
                    vapor,
                    display(Quantity::MolarEnthalpy, point.enthalpy_j_mol),
                    point.ph,
                    point.loading,
                ]
            })
            .collect();
        let mut rows = format_readings(units, &readings);
        for row in &mut rows {
            row.truncate(headers.len());
        }
        super::tables::named_table(
            ui,
            "Reactive phase split",
            &headers,
            &rows,
            current,
            |_, _| None,
        );

        let mut sample = 0;
        if points.len() > 1 {
            let id = ui.make_persistent_id(("reactive_sample", self.revision));
            sample = ui
                .data_mut(|data| data.get_temp::<usize>(id))
                .unwrap_or(0)
                .min(points.len() - 1);
            if let Some(selected) = dropdown(
                ui,
                "reactive_sample",
                "Speciation and verification at",
                sample,
                |index| format_quantity(units, Quantity::Temperature, points[index].temperature_k),
                (0..points.len()).map(|index| (index, None)),
            ) {
                sample = selected;
                ui.data_mut(|data| data.insert_temp(id, sample));
            }
        }
        let point = &points[sample];
        ui.strong("Liquid speciation");
        if point.species.is_empty() {
            ui.label("No liquid phase at this point.");
        } else {
            ui.label(descriptor.activity_basis);
            let (amount_symbol, scale) = match self.input.total_flow {
                Some(flow) => (
                    units.symbol(Quantity::MolarFlow),
                    units.si_to_display(Quantity::MolarFlow, flow),
                ),
                None => ("mol/mol feed", 1.0),
            };
            let readings: Vec<_> = point
                .species
                .iter()
                .map(|species| {
                    [
                        Some(species.amount * scale),
                        species.molality,
                        Some(species.activity),
                    ]
                })
                .collect();
            let mut rows = format_readings(units, &readings);
            for (row, species) in rows.iter_mut().zip(&point.species) {
                if species.molality.is_none() {
                    row[1] = "—".into();
                }
                row.insert(0, species_label(&species.id).into());
            }
            super::tables::named_table(
                ui,
                "Liquid speciation",
                &[
                    "True species".into(),
                    format!("Amount ({amount_symbol})"),
                    "Molality (mol/kg water)".into(),
                    "Activity".into(),
                ],
                &rows,
                current,
                |row, column| {
                    (column == 2 && point.species[row].molality.is_none())
                        .then_some("Molality is undefined for the solvent")
                },
            );
        }
        project_section(ui, "Verification", |ui| {
            let v = &point.verification;
            let (liquid_balance_units, charge_units, phase_units) = if mea {
                ("mol/mol feed", "mol/kg liquid water", "ln fugacity ratio")
            } else {
                ("scaled", "mol/kg apparent liquid water", "Pa")
            };
            for (name, value, unit) in [
                (
                    "Maximum mass-action residual",
                    v.mass_action,
                    "ln activity ratio",
                ),
                (
                    "Maximum apparent feed balance residual",
                    Some(v.phase_balance),
                    "mol/mol feed",
                ),
                (
                    "Maximum liquid balance residual",
                    v.liquid_balance,
                    liquid_balance_units,
                ),
                ("Charge residual", v.charge, charge_units),
                (
                    "Maximum phase equilibrium residual",
                    v.phase_equilibrium,
                    phase_units,
                ),
                ("Enthalpy residual", v.energy, "J/mol feed"),
            ] {
                let value = value.map_or_else(
                    || "Unavailable".into(),
                    |value| format!("{} {unit}", units.decimal().format(format!("{value:.3e}"))),
                );
                ui.label(format!("{name} · {value}"));
            }
        });
    }
}

fn format_readings<const N: usize>(
    units: UnitDisplay,
    rows: &[[Option<f64>; N]],
) -> Vec<Vec<String>> {
    let decimals: [i32; N] = std::array::from_fn(|column| {
        units.table_decimals(rows.iter().filter_map(|row| row[column]))
    });
    rows.iter()
        .map(|row| {
            row.iter()
                .zip(decimals)
                .map(|(&value, decimals)| {
                    value.map_or_else(
                        || "Unavailable".into(),
                        |value| units.table_value(value, decimals),
                    )
                })
                .collect()
        })
        .collect()
}

fn species_label(id: &str) -> &str {
    match id {
        "aqueous:water" => "Water (H₂O)",
        "aqueous:carbon-dioxide" => "Dissolved CO₂",
        "aqueous:hydrogen-ion" => "Hydrogen ion (H⁺)",
        "aqueous:hydroxide" => "Hydroxide (OH⁻)",
        "aqueous:bicarbonate" => "Bicarbonate (HCO₃⁻)",
        "aqueous:carbonate" => "Carbonate (CO₃²⁻)",
        "aqueous:monoethanolamine" => "Monoethanolamine (MEA)",
        "aqueous:monoethanolammonium" => "Protonated MEA (MEAH⁺)",
        "aqueous:mea-carbamate" => "MEA carbamate (MEACOO⁻)",
        _ => id,
    }
}
