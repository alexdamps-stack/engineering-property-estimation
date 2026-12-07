//! Project utility profile list and editor.

use eframe::egui::{self, RichText, Ui};
use flowsheet_core::UtilityService;
use flowsheet_project::{UtilityCatalog, UtilityProfile, UtilityProfileId, UtilityState};

use crate::app::commands::{CommandId, UtilityAction};
use crate::dropdown::dropdown;
use crate::editor::Editor;
use crate::symbols::Theme;
use crate::ui_style::section_heading;
use crate::units::{DecimalSeparator, Measurement, Quantity, UnitDisplay};

#[derive(Default)]
pub(crate) struct UtilityManager {
    generation: u64,
    draft: Option<Draft>,
    error: Option<String>,
    units: UnitDisplay,
}

impl UtilityManager {
    fn sync(&mut self, ed: &Editor) {
        if self.generation != ed.project_generation {
            *self = Self {
                generation: ed.project_generation,
                ..Self::default()
            };
        }
        let units = ed.display().absolute_pressure();
        if units != self.units {
            if let Some(draft) = &mut self.draft {
                draft.redisplay(self.units, units);
            }
            self.units = units;
        }
    }

    pub(crate) fn command_reason(&self, ed: &Editor, action: UtilityAction) -> Option<String> {
        use UtilityAction::*;
        if ed.package.is_none() {
            return Some("Create or open a project first.".into());
        }
        let editing = self.generation == ed.project_generation && self.draft.is_some();
        match action {
            New | Edit(_) | Delete(_) if editing => {
                Some("Save or cancel the profile you are editing first.".into())
            }
            Save | Cancel if !editing => Some("Open a utility profile for editing first.".into()),
            Edit(id) | Delete(id) if id.and_then(|id| ed.utilities.profile(id)).is_none() => {
                Some("Create a utility profile first.".into())
            }
            Delete(Some(id)) => ed
                .utilities
                .clone()
                .remove_profile(&ed.fs, id)
                .err()
                .map(|error| error.to_string()),
            _ => None,
        }
    }

    pub(crate) fn execute(&mut self, ed: &mut Editor, action: UtilityAction) {
        use UtilityAction::*;
        self.sync(ed);
        if self.command_reason(ed, action).is_some() {
            return;
        }
        self.error = None;
        match action {
            New => self.draft = Some(Draft::new()),
            Edit(Some(id)) => {
                self.draft = ed
                    .utilities
                    .profile(id)
                    .map(|p| Draft::edit(id, p, self.units));
            }
            Delete(Some(id)) => {
                self.error = ed
                    .edit(None, |inputs| {
                        let tag = &inputs.utilities.profile(id).expect("selected profile").name;
                        let label = format!("delete {tag} utility profile");
                        inputs.utilities.remove_profile(&inputs.flowsheet, id)?;
                        Ok::<_, flowsheet_project::ProjectError>(((), label))
                    })
                    .err()
                    .map(|e| e.to_string());
            }
            Save => {
                let Some(draft) = &self.draft else { return };
                match draft.profile(self.units.decimal()).and_then(|profile| {
                    ed.edit(None, |inputs| {
                        let label = format!("save {} utility profile", profile.name);
                        inputs.utilities.save_profile(draft.id, profile)?;
                        Ok::<_, flowsheet_project::ProjectError>(((), label))
                    })
                    .map_err(|error| error.to_string())
                }) {
                    Ok(_) => self.draft = None,
                    Err(error) => self.error = Some(error),
                }
            }
            Cancel => self.draft = None,
            Edit(None) | Delete(None) => {}
        }
    }

    pub(super) fn show(&mut self, ui: &mut Ui, ed: &mut Editor) {
        use UtilityAction::*;
        self.sync(ed);
        ui.label("Set supply and return conditions for your site's utilities. Assign profiles in an energy stream’s inspector.");
        let mut action = utility_button(ui, self, ed, New, "New profile")
            .clicked()
            .then_some(New);
        if ed.utilities.profiles().next().is_none() {
            ui.weak("No utility profiles configured.");
        }
        for (id, profile) in ed.utilities.profiles() {
            ui.push_id(id, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.strong(&profile.name);
                    ui.label(profile.service.label());
                    if profile.project_default {
                        ui.colored_label(Theme::for_ui(ui).operating_ink, "Project default");
                    }
                    for (candidate, label) in
                        [(Edit(Some(id)), "Edit"), (Delete(Some(id)), "Delete")]
                    {
                        if utility_button(ui, self, ed, candidate, label)
                            .accessible_name(format!("{label} {}", profile.name))
                            .clicked()
                        {
                            action = Some(candidate);
                        }
                    }
                });
            });
        }
        if let Some(draft) = &mut self.draft {
            ui.separator();
            draft.show(ui, &ed.utilities, self.units);
            ui.horizontal(|ui| {
                for (candidate, label) in [(Save, "Save profile"), (Cancel, "Cancel")] {
                    if utility_button(ui, self, ed, candidate, label).clicked() {
                        action = Some(candidate);
                    }
                }
            });
        }
        if let Some(action) = action {
            self.execute(ed, action);
            ui.request_repaint();
        }
        if let Some(error) = &self.error {
            ui.colored_label(Theme::for_ui(ui).error, error);
        }
        super::project::project_section(
            ui,
            "Utility package requirements",
            super::energy::package_requirements,
        );
    }
}

fn utility_button(
    ui: &mut Ui,
    manager: &UtilityManager,
    ed: &Editor,
    action: UtilityAction,
    label: &str,
) -> egui::Response {
    CommandId::Utility(action).command().button(
        ui,
        label,
        manager.command_reason(ed, action).as_deref(),
    )
}

struct Draft {
    id: Option<UtilityProfileId>,
    name: String,
    service: UtilityService,
    project_default: bool,
    glycol: String,
    supply: StateDraft,
    return_state: StateDraft,
}

impl Draft {
    fn new() -> Self {
        Self {
            id: None,
            name: String::new(),
            service: UtilityService::Water,
            project_default: false,
            glycol: String::new(),
            supply: StateDraft::new(StateKind::TemperaturePressure),
            return_state: StateDraft::new(StateKind::TemperaturePressure),
        }
    }

    fn edit(id: UtilityProfileId, profile: &UtilityProfile, units: UnitDisplay) -> Self {
        Self {
            id: Some(id),
            name: profile.name.clone(),
            service: profile.service,
            project_default: profile.project_default,
            glycol: profile
                .glycol_mass_fraction
                .map_or_else(String::new, |value| {
                    units.decimal().format(value.to_string())
                }),
            supply: StateDraft::from_state(profile.supply, units),
            return_state: StateDraft::from_state(profile.return_state, units),
        }
    }

    fn show(&mut self, ui: &mut Ui, utilities: &UtilityCatalog, units: UnitDisplay) {
        let theme = Theme::for_ui(ui);
        section_heading(ui, RichText::new("Profile inputs").color(theme.numeric_ink));
        text_field(ui, "Profile name", &mut self.name);
        if self.id.is_some() {
            ui.label(self.service.label());
        } else if let Some(service) = dropdown(
            ui,
            "profile_service",
            "Profile service",
            self.service,
            UtilityService::label,
            UtilityService::ALL
                .into_iter()
                .map(|service| (service, None)),
        ) && service != self.service
        {
            self.service = service;
            self.project_default = false;
            self.glycol.clear();
            self.supply = StateDraft::new(StateKind::choices(service, true)[0]);
            self.return_state = StateDraft::new(StateKind::choices(service, false)[0]);
        }
        if self.uses_glycol() {
            text_field(
                ui,
                "Glycol mass fraction (kg/kg solution)",
                &mut self.glycol,
            );
        }
        if self.service == UtilityService::DryAir {
            ui.weak("Composition basis · Standard dry air (Lemmon et al.)");
        }
        ui.checkbox(
            &mut self.project_default,
            RichText::new("Use as project default for this service").color(theme.operating_ink),
        );
        if self.project_default
            && let Some(previous) = utilities.default_for(self.service)
            && Some(previous) != self.id
            && let Some(profile) = utilities.profile(previous)
        {
            ui.label(format!(
                "Replaces {} as the project default for streams that inherit it.",
                profile.name
            ));
        }
        self.supply.show(ui, "Supply", self.service, true, units);
        self.return_state
            .show(ui, "Return", self.service, false, units);
    }

    fn uses_glycol(&self) -> bool {
        matches!(
            self.service,
            UtilityService::EthyleneGlycol | UtilityService::PropyleneGlycol
        )
    }

    fn redisplay(&mut self, previous: UnitDisplay, units: UnitDisplay) {
        for state in [&mut self.supply, &mut self.return_state] {
            state.pressure.redisplay(units, Quantity::Pressure);
            state.temperature.redisplay(units, Quantity::Temperature);
        }
        if previous.decimal() != units.decimal() {
            for field in [
                &mut self.glycol,
                &mut self.supply.extra,
                &mut self.return_state.extra,
            ] {
                if let Some(number) = previous.decimal().parse(field) {
                    *field = units.decimal().format(number.to_string());
                }
            }
        }
    }

    fn profile(&self, decimal: DecimalSeparator) -> Result<UtilityProfile, String> {
        if self.name.trim().is_empty() {
            return Err("Enter a profile name.".into());
        }
        Ok(UtilityProfile {
            name: self.name.clone(),
            service: self.service,
            project_default: self.project_default,
            glycol_mass_fraction: self
                .uses_glycol()
                .then(|| number(decimal, &self.glycol, "Glycol mass fraction"))
                .transpose()?,
            supply: self.supply.state("Supply", decimal)?,
            return_state: self.return_state.state("Return", decimal)?,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StateKind {
    TemperaturePressure,
    SaturatedSteam,
    WetSteam,
    SuperheatedSteam,
    SaturatedCondensate,
    HumidAir,
    HumidAirCoolingReturn,
}

impl StateKind {
    fn choices(service: UtilityService, is_supply: bool) -> &'static [Self] {
        match service {
            UtilityService::SteamLp | UtilityService::SteamMp | UtilityService::SteamHp
                if is_supply =>
            {
                &[Self::SaturatedSteam, Self::WetSteam, Self::SuperheatedSteam]
            }
            UtilityService::SteamLp | UtilityService::SteamMp | UtilityService::SteamHp => &[
                Self::SaturatedCondensate,
                Self::TemperaturePressure,
                Self::SaturatedSteam,
                Self::WetSteam,
                Self::SuperheatedSteam,
            ],
            UtilityService::HumidAir if is_supply => &[Self::HumidAir],
            UtilityService::HumidAir => &[Self::HumidAir, Self::HumidAirCoolingReturn],
            UtilityService::Water => &[Self::TemperaturePressure, Self::SaturatedCondensate],
            _ => &[Self::TemperaturePressure],
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::TemperaturePressure => "Liquid at specified temperature",
            Self::SaturatedSteam => "Saturated steam (quality = 1)",
            Self::WetSteam => "Wet steam (specified quality)",
            Self::SuperheatedSteam => "Superheated steam",
            Self::SaturatedCondensate => "Saturated condensate (quality = 0)",
            Self::HumidAir => "Specified humidity ratio",
            Self::HumidAirCoolingReturn => "Equilibrium cooling at supply pressure",
        }
    }

    fn uses_temperature(self) -> bool {
        matches!(
            self,
            Self::TemperaturePressure
                | Self::SuperheatedSteam
                | Self::HumidAir
                | Self::HumidAirCoolingReturn
        )
    }
}

struct StateDraft {
    kind: StateKind,
    pressure: Measurement,
    temperature: Measurement,
    extra: String,
}

impl StateDraft {
    fn new(kind: StateKind) -> Self {
        Self {
            kind,
            pressure: Measurement::default(),
            temperature: Measurement::default(),
            extra: String::new(),
        }
    }

    fn from_state(state: UtilityState, units: UnitDisplay) -> Self {
        use UtilityState::*;

        let (kind, pressure, temperature, extra) = match state {
            TemperaturePressure {
                pressure_pa,
                temperature_k,
            } => (
                StateKind::TemperaturePressure,
                pressure_pa,
                Some(temperature_k),
                None,
            ),
            SaturatedSteam { pressure_pa } => (StateKind::SaturatedSteam, pressure_pa, None, None),
            WetSteam {
                pressure_pa,
                quality_mass_fraction,
            } => (
                StateKind::WetSteam,
                pressure_pa,
                None,
                Some(quality_mass_fraction),
            ),
            SuperheatedSteam {
                pressure_pa,
                temperature_k,
            } => (
                StateKind::SuperheatedSteam,
                pressure_pa,
                Some(temperature_k),
                None,
            ),
            SaturatedCondensate { pressure_pa } => {
                (StateKind::SaturatedCondensate, pressure_pa, None, None)
            }
            HumidAir {
                pressure_pa,
                temperature_k,
                humidity_ratio_kg_kg_dry_air,
            } => (
                StateKind::HumidAir,
                pressure_pa,
                Some(temperature_k),
                Some(humidity_ratio_kg_kg_dry_air),
            ),
            HumidAirCoolingReturn { temperature_k } => {
                let mut draft = Self::new(StateKind::HumidAirCoolingReturn);
                draft.temperature =
                    Measurement::from_si(Some(temperature_k), units, Quantity::Temperature);
                return draft;
            }
        };
        Self {
            kind,
            pressure: Measurement::from_si(Some(pressure), units, Quantity::Pressure),
            temperature: Measurement::from_si(temperature, units, Quantity::Temperature),
            extra: extra.map_or_else(String::new, |value| {
                units.decimal().format(value.to_string())
            }),
        }
    }

    fn show(
        &mut self,
        ui: &mut Ui,
        endpoint: &str,
        service: UtilityService,
        is_supply: bool,
        units: UnitDisplay,
    ) {
        ui.push_id(endpoint, |ui| {
            ui.add_space(8.0);
            ui.label(
                RichText::new(format!("{endpoint} state"))
                    .strong()
                    .color(Theme::for_ui(ui).numeric_ink),
            );
            let choices = StateKind::choices(service, is_supply);
            if choices.len() > 1
                && let Some(kind) = dropdown(
                    ui,
                    "state_kind",
                    &format!("{endpoint} condition"),
                    self.kind,
                    StateKind::label,
                    choices.iter().copied().map(|kind| (kind, None)),
                )
            {
                self.kind = kind;
            }
            if self.kind != StateKind::HumidAirCoolingReturn {
                measurement_field(
                    ui,
                    &format!("{endpoint} absolute pressure"),
                    &mut self.pressure,
                    units,
                    Quantity::Pressure,
                );
            }
            if self.kind.uses_temperature() {
                let temperature = if matches!(
                    self.kind,
                    StateKind::HumidAir | StateKind::HumidAirCoolingReturn
                ) {
                    "dry-bulb temperature"
                } else {
                    "temperature"
                };
                measurement_field(
                    ui,
                    &format!("{endpoint} {temperature}"),
                    &mut self.temperature,
                    units,
                    Quantity::Temperature,
                );
            }
            match self.kind {
                StateKind::WetSteam => {
                    text_field(
                        ui,
                        &format!("{endpoint} quality (kg vapor/kg steam)"),
                        &mut self.extra,
                    );
                }
                StateKind::HumidAir => {
                    text_field(
                        ui,
                        &format!("{endpoint} humidity ratio (kg water/kg dry air)"),
                        &mut self.extra,
                    );
                }
                StateKind::HumidAirCoolingReturn => {
                    ui.weak(
                        "Return humidity and any condensate are calculated from the supply state.",
                    );
                }
                _ => {}
            }
        });
    }

    fn state(&self, endpoint: &str, decimal: DecimalSeparator) -> Result<UtilityState, String> {
        let pressure = || {
            required_measurement(
                &self.pressure,
                &format!("{endpoint} absolute pressure"),
                "Pa(a)",
            )
        };
        let temperature =
            || required_measurement(&self.temperature, &format!("{endpoint} temperature"), "K");
        Ok(match self.kind {
            StateKind::TemperaturePressure => UtilityState::TemperaturePressure {
                temperature_k: temperature()?,
                pressure_pa: pressure()?,
            },
            StateKind::SaturatedSteam => UtilityState::SaturatedSteam {
                pressure_pa: pressure()?,
            },
            StateKind::WetSteam => UtilityState::WetSteam {
                pressure_pa: pressure()?,
                quality_mass_fraction: number(
                    decimal,
                    &self.extra,
                    &format!("{endpoint} quality"),
                )?,
            },
            StateKind::SuperheatedSteam => UtilityState::SuperheatedSteam {
                temperature_k: temperature()?,
                pressure_pa: pressure()?,
            },
            StateKind::SaturatedCondensate => UtilityState::SaturatedCondensate {
                pressure_pa: pressure()?,
            },
            StateKind::HumidAir => UtilityState::HumidAir {
                temperature_k: temperature()?,
                pressure_pa: pressure()?,
                humidity_ratio_kg_kg_dry_air: number(
                    decimal,
                    &self.extra,
                    &format!("{endpoint} humidity ratio"),
                )?,
            },
            StateKind::HumidAirCoolingReturn => UtilityState::HumidAirCoolingReturn {
                temperature_k: temperature()?,
            },
        })
    }
}

fn required_measurement(value: &Measurement, field: &str, unit: &str) -> Result<f64, String> {
    if value.text.trim().is_empty() {
        return Err(format!("{field} is required."));
    }
    value.positive(field, unit)
}

fn measurement_field(
    ui: &mut Ui,
    label: &str,
    value: &mut Measurement,
    units: UnitDisplay,
    quantity: Quantity,
) {
    if text_field(
        ui,
        &format!("{label} ({})", units.symbol(quantity)),
        &mut value.text,
    ) {
        value.parse(units, quantity);
    }
}

fn text_field(ui: &mut Ui, label: &str, text: &mut String) -> bool {
    ui.horizontal_wrapped(|ui| {
        let label = ui.label(label);
        let response = ui
            .add(egui::TextEdit::singleline(text).desired_width(120.0))
            .labelled_by(label.id);
        if response.gained_focus() {
            response.scroll_to_me(None);
        }
        response.changed()
    })
    .inner
}

fn number(decimal: DecimalSeparator, text: &str, field: &str) -> Result<f64, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err(format!("{field} is required."));
    }
    decimal
        .parse(text)
        .ok_or_else(|| format!("{field} must be a finite number."))
}
