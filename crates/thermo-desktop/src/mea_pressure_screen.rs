//! Session-only experimental MEA screening tool.

use eframe::egui::{self, TextEdit, Ui};
use thermo_models::mea_pressure_screen::{
    LOADING_RANGE, MeaPressureEstimate, SCREENING_FACTOR, TEMPERATURE_RANGE_K,
    estimate_co2_pressure,
};

use crate::symbols::Theme;

const TITLE: &str = "MEA CO₂ pressure — Experimental";
pub(crate) const MENU_LABEL: &str = "MEA CO₂ pressure — Experimental…";

#[derive(Default)]
pub(crate) struct MeaPressureScreen {
    open: bool,
    temperature: String,
    loading: String,
    result: Option<Result<MeaPressureEstimate, String>>,
}

impl MeaPressureScreen {
    pub(crate) fn open(&mut self) {
        self.open = true;
    }

    pub(crate) fn show(&mut self, ctx: &egui::Context) {
        if !self.open {
            return;
        }
        let mut open = self.open;
        egui::Window::new(TITLE)
            .open(&mut open)
            .collapsible(false)
            .default_width(420.0)
            .show(ctx, |ui| self.contents(ui));
        self.open = open;
    }

    fn contents(&mut self, ui: &mut Ui) {
        let theme = Theme::for_ui(ui);
        ui.colored_label(theme.warning, "Experimental screening");
        ui.label("Nominal 30 wt% MEA on a CO₂-free water/MEA basis.");
        let [low_t, high_t] = TEMPERATURE_RANGE_K;
        let [low_a, high_a] = LOADING_RANGE;
        ui.label(format!(
            "Enter {low_t:.2}–{high_t:.2} K and {low_a:.2}–{high_a:.2} mol CO₂/mol MEA."
        ));
        let changed = egui::Grid::new("mea_pressure_inputs")
            .show(ui, |ui| {
                let temperature = input_row(ui, "Temperature (K)", &mut self.temperature);
                let loading = input_row(
                    ui,
                    "Apparent CO₂ loading (mol CO₂/mol MEA)",
                    &mut self.loading,
                );
                temperature || loading
            })
            .inner;
        if changed {
            self.result = None;
        }
        if ui.button("Estimate CO₂ partial pressure").clicked() {
            self.result = Some(self.calculate());
        }
        match &self.result {
            Some(Ok(result)) => {
                ui.separator();
                ui.colored_label(theme.warning, "Experimental result");
                ui.strong(format!(
                    "Equilibrium CO₂ partial pressure: {:.3} kPa",
                    result.pressure_pa / 1_000.0
                ));
                ui.label(format!(
                    "{SCREENING_FACTOR}× engineering screening bounds: {:.3}–{:.3} kPa",
                    result.screening_lower_pa / 1_000.0,
                    result.screening_upper_pa / 1_000.0
                ));
            }
            Some(Err(message)) => {
                ui.colored_label(theme.error, message);
            }
            None => {}
        }
        ui.label("Simulator-based pressure screening only. Do not use for equipment sizing.");
    }

    fn calculate(&self) -> Result<MeaPressureEstimate, String> {
        let temperature = self
            .temperature
            .trim()
            .parse()
            .map_err(|_| "Enter a numeric temperature in K.")?;
        let loading = self
            .loading
            .trim()
            .parse()
            .map_err(|_| "Enter a numeric apparent CO₂ loading.")?;
        estimate_co2_pressure(temperature, loading).map_err(|error| error.to_string())
    }
}

fn input_row(ui: &mut Ui, name: &str, value: &mut String) -> bool {
    let label = ui.label(name);
    let response = ui
        .add(
            TextEdit::singleline(value)
                .id_salt(name)
                .desired_width(90.0),
        )
        .labelled_by(label.id)
        .accessible_name(name);
    ui.end_row();
    response.changed()
}
