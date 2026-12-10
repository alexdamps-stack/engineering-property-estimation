//! Project utility profile list and editor.

use eframe::egui::{self, RichText, Ui, accesskit::Invalid};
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
    show_validation: bool,
    focus_invalid: bool,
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
                let (Some(profile), _) = draft.validate(&ed.utilities, self.units.decimal()) else {
                    self.show_validation = true;
                    self.focus_invalid = true;
                    return;
                };
                match ed.edit(None, |inputs| {
                    let label = format!("save {} utility profile", profile.name);
                    inputs.utilities.save_profile(draft.id, profile)?;
                    Ok::<_, flowsheet_project::ProjectError>(((), label))
                }) {
                    Ok(_) => self.draft = None,
                    Err(error) => self.error = Some(error.to_string()),
                }
            }
            Cancel => self.draft = None,
            Edit(None) | Delete(None) => {}
        }
        self.show_validation = false;
        self.focus_invalid = false;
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
            let issues = if self.show_validation {
                draft.validate(&ed.utilities, self.units.decimal()).1
            } else {
                Issues::default()
            };
            let focus = (!ui.is_sizing_pass() && std::mem::take(&mut self.focus_invalid))
                .then(|| issues.0.first().map(|(field, _)| *field))
                .flatten();
            draft.show(
                ui,
                &ed.utilities,
                &FieldView {
                    units: self.units,
                    issues: &issues,
                    focus,
                },
            );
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Endpoint {
    Supply,
    Return,
}

impl Endpoint {
    fn label(self) -> &'static str {
        match self {
            Self::Supply => "Supply",
            Self::Return => "Return",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Field {
    Name,
    Glycol,
    Pressure(Endpoint),
    Temperature(Endpoint),
    Extra(Endpoint),
}

#[derive(Default)]
struct Issues(Vec<(Field, String)>);

impl Issues {
    fn check<T>(&mut self, field: Field, result: Result<T, String>) -> Option<T> {
        match result {
            Ok(value) => Some(value),
            Err(error) => {
                self.0.push((field, error));
                None
            }
        }
    }
}

struct FieldView<'a> {
    units: UnitDisplay,
    issues: &'a Issues,
    focus: Option<Field>,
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

    fn show(&mut self, ui: &mut Ui, utilities: &UtilityCatalog, fields: &FieldView) {
        let theme = Theme::for_ui(ui);
        section_heading(ui, RichText::new("Profile inputs").color(theme.numeric_ink));
        fields.text(ui, Field::Name, "Profile name", &mut self.name);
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
            fields.text(
                ui,
                Field::Glycol,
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
        self.supply.show(ui, Endpoint::Supply, self.service, fields);
        self.return_state
            .show(ui, Endpoint::Return, self.service, fields);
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

    fn validate(
        &self,
        utilities: &UtilityCatalog,
        decimal: DecimalSeparator,
    ) -> (Option<UtilityProfile>, Issues) {
        let mut issues = Issues::default();
        let name = self.name.trim();
        if name.is_empty() {
            issues.0.push((Field::Name, "Enter a profile name.".into()));
        } else if utilities
            .profiles()
            .any(|(id, profile)| Some(id) != self.id && profile.name.trim() == name)
        {
            issues.0.push((
                Field::Name,
                "This profile name is already in use. Enter a different name.".into(),
            ));
        }
        let glycol_mass_fraction = self
            .uses_glycol()
            .then(|| {
                issues.check(
                    Field::Glycol,
                    fraction(decimal, &self.glycol, "Glycol mass fraction"),
                )
            })
            .flatten();
        let supply = self.supply.state(Endpoint::Supply, decimal, &mut issues);
        let return_state = self
            .return_state
            .state(Endpoint::Return, decimal, &mut issues);
        let profile = supply
            .zip(return_state)
            .filter(|_| issues.0.is_empty())
            .map(|(supply, return_state)| UtilityProfile {
                name: name.into(),
                service: self.service,
                project_default: self.project_default,
                glycol_mass_fraction,
                supply,
                return_state,
            });
        (profile, issues)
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

    fn show(&mut self, ui: &mut Ui, side: Endpoint, service: UtilityService, fields: &FieldView) {
        let endpoint = side.label();
        ui.push_id(endpoint, |ui| {
            ui.add_space(8.0);
            ui.label(
                RichText::new(format!("{endpoint} state"))
                    .strong()
                    .color(Theme::for_ui(ui).numeric_ink),
            );
            let choices = StateKind::choices(service, side == Endpoint::Supply);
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
                fields.measurement(
                    ui,
                    Field::Pressure(side),
                    &format!("{endpoint} absolute pressure"),
                    &mut self.pressure,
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
                fields.measurement(
                    ui,
                    Field::Temperature(side),
                    &format!("{endpoint} {temperature}"),
                    &mut self.temperature,
                    Quantity::Temperature,
                );
            }
            match self.kind {
                StateKind::WetSteam => {
                    fields.text(
                        ui,
                        Field::Extra(side),
                        &format!("{endpoint} quality (kg vapor/kg steam)"),
                        &mut self.extra,
                    );
                    ui.weak("Saturation temperature is calculated from absolute pressure.");
                }
                StateKind::HumidAir => {
                    fields.text(
                        ui,
                        Field::Extra(side),
                        &format!("{endpoint} humidity ratio (kg water/kg dry air)"),
                        &mut self.extra,
                    );
                }
                StateKind::HumidAirCoolingReturn => {
                    ui.weak(
                        "Return pressure comes from the supply. Return humidity and any condensate are calculated.",
                    );
                }
                StateKind::SaturatedSteam | StateKind::SaturatedCondensate => {
                    ui.weak("Saturation temperature is calculated from absolute pressure.");
                }
                _ => {}
            }
        });
    }

    fn state(
        &self,
        side: Endpoint,
        decimal: DecimalSeparator,
        issues: &mut Issues,
    ) -> Option<UtilityState> {
        let endpoint = side.label();
        let pressure = if self.kind != StateKind::HumidAirCoolingReturn {
            let pressure = required_measurement(
                &self.pressure,
                &format!("{endpoint} absolute pressure"),
                "Pa(a)",
            )
            .and_then(|pressure| {
                if matches!(
                    self.kind,
                    StateKind::SaturatedSteam
                        | StateKind::SaturatedCondensate
                        | StateKind::WetSteam
                ) {
                    property_packages::utility::saturation_pressure(pressure)
                        .map_err(|error| format!("{endpoint} {error}."))?;
                }
                Ok(pressure)
            });
            issues.check(Field::Pressure(side), pressure)
        } else {
            None
        };
        let temperature = if self.kind.uses_temperature() {
            issues.check(
                Field::Temperature(side),
                required_measurement(&self.temperature, &format!("{endpoint} temperature"), "K"),
            )
        } else {
            None
        };
        let extra = match self.kind {
            StateKind::WetSteam => issues.check(
                Field::Extra(side),
                fraction(decimal, &self.extra, &format!("{endpoint} quality")),
            ),
            StateKind::HumidAir => {
                let field = format!("{endpoint} humidity ratio");
                issues.check(
                    Field::Extra(side),
                    number(decimal, &self.extra, &field).and_then(|value| {
                        if value >= 0.0 {
                            Ok(value)
                        } else {
                            Err(format!("{field} must be 0 or greater."))
                        }
                    }),
                )
            }
            _ => None,
        };
        Some(match self.kind {
            StateKind::TemperaturePressure => UtilityState::TemperaturePressure {
                temperature_k: temperature?,
                pressure_pa: pressure?,
            },
            StateKind::SaturatedSteam => UtilityState::SaturatedSteam {
                pressure_pa: pressure?,
            },
            StateKind::WetSteam => UtilityState::WetSteam {
                pressure_pa: pressure?,
                quality_mass_fraction: extra?,
            },
            StateKind::SuperheatedSteam => UtilityState::SuperheatedSteam {
                temperature_k: temperature?,
                pressure_pa: pressure?,
            },
            StateKind::SaturatedCondensate => UtilityState::SaturatedCondensate {
                pressure_pa: pressure?,
            },
            StateKind::HumidAir => UtilityState::HumidAir {
                temperature_k: temperature?,
                pressure_pa: pressure?,
                humidity_ratio_kg_kg_dry_air: extra?,
            },
            StateKind::HumidAirCoolingReturn => UtilityState::HumidAirCoolingReturn {
                temperature_k: temperature?,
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

impl FieldView<'_> {
    fn measurement(
        &self,
        ui: &mut Ui,
        field: Field,
        label: &str,
        value: &mut Measurement,
        quantity: Quantity,
    ) {
        if self.text(
            ui,
            field,
            &format!("{label} ({})", self.units.symbol(quantity)),
            &mut value.text,
        ) {
            value.parse(self.units, quantity);
        }
    }

    fn text(&self, ui: &mut Ui, field: Field, label: &str, text: &mut String) -> bool {
        let error = self
            .issues
            .0
            .iter()
            .find(|(candidate, _)| *candidate == field);
        let id = ui.make_persistent_id(("utility_profile_field", field));
        let response = ui
            .horizontal_wrapped(|ui| {
                let caption = ui.label(label);
                let blank = text.trim().is_empty();
                super::draft_value(
                    ui,
                    egui::TextEdit::singleline(text).id(id).desired_width(120.0),
                    blank,
                    true,
                )
                .labelled_by(caption.id)
            })
            .inner;
        if self.focus == Some(field) {
            response.request_focus();
        }
        if self.focus == Some(field) || response.gained_focus() {
            response.scroll_to_me(None);
        }
        ui.ctx().accesskit_node_builder(response.id, |node| {
            node.set_required();
            if let Some((_, message)) = error {
                node.set_invalid(Invalid::True);
                node.set_description(message);
            }
        });
        if let Some((_, error)) = error {
            ui.colored_label(Theme::for_ui(ui).error, error);
        }
        response.changed()
    }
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

fn fraction(decimal: DecimalSeparator, text: &str, field: &str) -> Result<f64, String> {
    let value = number(decimal, text, field)?;
    if value > 0.0 && value < 1.0 {
        Ok(value)
    } else {
        Err(format!("{field} must be greater than 0 and less than 1."))
    }
}
