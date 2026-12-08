use block_balance::ProjectUnits;
use eframe::egui::{Context, Grid, Id, Ui};
use engineering_desktop_style::dropdown::dropdown;
use engineering_desktop_style::{
    dialog::DialogFocus,
    preferences::{Appearance, preferences_dialog, show_appearance},
    theme::ThemePreset,
};
use engineering_units::{DEFAULT_TABLE_FIGURES, DecimalPreference, DisplayUnits, DisplayUnitsExt};

pub struct Preferences {
    pub theme: Option<ThemePreset>,
    pub appearance: Appearance,
    pub decimal: DecimalPreference,
    pub localized_csv: bool,
    pub table_figures: u8,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            theme: None,
            appearance: Appearance::default(),
            decimal: DecimalPreference::default(),
            localized_csv: false,
            table_figures: DEFAULT_TABLE_FIGURES,
        }
    }
}

impl Preferences {
    pub fn load(storage: Option<&dyn eframe::Storage>) -> Self {
        Self {
            theme: ThemePreset::load(storage),
            appearance: storage.map(Appearance::load).unwrap_or_default(),
            decimal: storage
                .and_then(|storage| eframe::get_value(storage, "block_flow_decimal"))
                .unwrap_or_default(),
            localized_csv: storage
                .and_then(|storage| eframe::get_value(storage, "block_flow_localized_csv"))
                .unwrap_or_default(),
            table_figures: storage
                .and_then(|storage| eframe::get_value::<u8>(storage, "block_flow_table_figures"))
                .filter(|figures| (3..=8).contains(figures))
                .unwrap_or(DEFAULT_TABLE_FIGURES),
        }
    }

    pub fn save(&self, storage: &mut dyn eframe::Storage) {
        ThemePreset::save(self.theme, storage);
        self.appearance.save(storage);
        eframe::set_value(storage, "block_flow_decimal", &self.decimal);
        eframe::set_value(storage, "block_flow_localized_csv", &self.localized_csv);
        eframe::set_value(storage, "block_flow_table_figures", &self.table_figures);
    }

    pub fn show(
        &mut self,
        ctx: &Context,
        focus: &mut DialogFocus,
        units: &mut ProjectUnits,
    ) -> bool {
        let before = self.appearance;
        let theme = self.theme;
        let id = Id::unique("preferences_window");
        let mut reset = false;
        let response = preferences_dialog(
            ctx,
            id,
            |ui| {
                ui.heading("Appearance");
                show_appearance(ui, &mut self.theme, &mut self.appearance);
                ui.separator();
                ui.heading("Units and numbers");
                self.show_numbers(ui, units);
            },
            |ui, ()| {
                ui.horizontal(|ui| {
                    reset = ui.button("Restore defaults").clicked();
                    let close = ui.button("Close");
                    focus.initial(ui, &close);
                    if close.clicked() {
                        ui.close();
                    }
                });
            },
        );
        if reset {
            *self = Self::default();
            *units = ProjectUnits::default();
        }
        if before.scale != self.appearance.scale {
            self.appearance.apply_scale(ctx);
        }
        if before != self.appearance || theme != self.theme {
            ctx.request_repaint();
        }
        response.should_close()
    }

    fn show_numbers(&mut self, ui: &mut Ui, units: &mut ProjectUnits) {
        Grid::new("block_flow_numbers")
            .num_columns(2)
            .show(ui, |ui| {
                if let Some(decimal) = dropdown(
                    ui,
                    "decimal_separator",
                    "Decimal separator",
                    self.decimal,
                    DecimalPreference::label,
                    DecimalPreference::ALL.map(|value| (value, None)),
                ) {
                    self.decimal = decimal;
                    ui.ctx().request_repaint();
                }
                ui.end_row();
                if let Some(figures) = dropdown(
                    ui,
                    "table_figures",
                    "Result table significant figures",
                    self.table_figures,
                    |figures| figures.to_string(),
                    (3..=8).map(|figures| (figures, None)),
                ) {
                    self.table_figures = figures;
                    ui.ctx().request_repaint();
                }
                ui.end_row();
                if let Some(localized) = dropdown(
                    ui,
                    "csv_format",
                    "CSV format",
                    self.localized_csv,
                    |localized| {
                        if localized {
                            "Match decimal preference"
                        } else {
                            "Machine-readable"
                        }
                    },
                    [(false, None), (true, None)],
                ) {
                    self.localized_csv = localized;
                }
                ui.end_row();
                if let Some(preset) = dropdown(
                    ui,
                    "unit_preset",
                    "Project unit set",
                    units.preset,
                    DisplayUnits::label,
                    DisplayUnits::ALL.map(|value| (value, None)),
                ) {
                    units.preset = preset;
                }
                ui.end_row();
                for (quantity, label) in ProjectUnits::OVERRIDABLE {
                    let name = |unit: Option<engineering_units::UnitOverride>| {
                        unit.map_or_else(
                            || format!("Use unit set ({})", units.preset.symbol(quantity)),
                            |unit| unit.symbol(quantity).to_owned(),
                        )
                    };
                    let choices = std::iter::once(None)
                        .chain(ProjectUnits::choices(quantity).iter().copied().map(Some))
                        .map(|unit| (unit, None));
                    if let Some(unit) = dropdown(
                        ui,
                        label,
                        label,
                        units.override_for(quantity),
                        name,
                        choices,
                    ) {
                        units.set_override(quantity, unit);
                    }
                    ui.end_row();
                }
            });
    }
}
