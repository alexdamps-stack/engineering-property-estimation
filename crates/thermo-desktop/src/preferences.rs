//! Application-wide preferences and their keyboard-accessible dialog.

use std::collections::BTreeMap;

use eframe::egui::{self, Context, Id, Key, Modifiers, Ui, accesskit::Role};
use serde::{Deserialize, Serialize};

use crate::appearance::ThemePreset;
use crate::dropdown::{dropdown, trigger_id};
use crate::symbols::Theme;
use crate::units::{
    DEFAULT_TABLE_FIGURES, DecimalPreference, DisplayOptions, DisplayUnits, DisplayUnitsExt,
    OVERRIDABLE, Quantity, STANDARD_ATMOSPHERE_PA, UnitOverride,
};
use engineering_desktop_style::preferences::{Appearance, preferences_dialog, show_appearance};
pub(crate) use engineering_desktop_style::preferences::{
    Density, SCALES, scale_label, theme_label, theme_options,
};

const BEHAVIOUR_KEY: &str = "desktop_behaviour_v1";
const YOUR_NAME_KEY: &str = "desktop_your_name_v1";
const MINIMAP_KEY: &str = "desktop_minimap_v1";
const SPECIFIED_INPUTS_KEY: &str = "desktop_specified_inputs_v1";
const UNITS_KEY: &str = "desktop_units_and_numbers_v1";

#[derive(Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct UnitsAndNumbers {
    pub(crate) default_set: DisplayUnits,
    overrides: BTreeMap<Quantity, UnitOverride>,
    atmospheric_pressure_pa: f64,
    table_figures: u8,
    decimal: DecimalPreference,
}

impl Default for UnitsAndNumbers {
    fn default() -> Self {
        Self {
            default_set: DisplayUnits::default(),
            overrides: BTreeMap::new(),
            atmospheric_pressure_pa: STANDARD_ATMOSPHERE_PA,
            table_figures: DEFAULT_TABLE_FIGURES,
            decimal: DecimalPreference::System,
        }
    }
}

impl UnitsAndNumbers {
    pub(crate) fn display_options(&self) -> DisplayOptions {
        DisplayOptions::new(
            &self.overrides,
            self.atmospheric_pressure_pa,
            self.decimal.resolve(),
            self.table_figures,
        )
    }
}

#[derive(Default)]
pub(crate) struct Preferences {
    pub(crate) theme: Option<ThemePreset>,
    pub(crate) appearance: Appearance,
    pub(crate) auto_solve: bool,
    pub(crate) minimap: Option<bool>,
    pub(crate) specified_inputs: bool,
    pub(crate) units: UnitsAndNumbers,
    your_name: Option<String>,
}

impl Preferences {
    pub(crate) fn load(storage: Option<&dyn eframe::Storage>) -> Self {
        let Some(storage) = storage else {
            return Self::default();
        };
        let mut units: UnitsAndNumbers = eframe::get_value(storage, UNITS_KEY).unwrap_or_default();
        if !units.atmospheric_pressure_pa.is_finite() || units.atmospheric_pressure_pa <= 0.0 {
            units.atmospheric_pressure_pa = STANDARD_ATMOSPHERE_PA;
        }
        if !(3..=8).contains(&units.table_figures) {
            units.table_figures = DEFAULT_TABLE_FIGURES;
        }
        Self {
            theme: ThemePreset::load(Some(storage)),
            appearance: Appearance::load(storage),
            auto_solve: eframe::get_value(storage, BEHAVIOUR_KEY).unwrap_or_default(),
            minimap: eframe::get_value(storage, MINIMAP_KEY).unwrap_or_default(),
            specified_inputs: eframe::get_value(storage, SPECIFIED_INPUTS_KEY).unwrap_or_default(),
            units,
            your_name: eframe::get_value(storage, YOUR_NAME_KEY),
        }
    }

    pub(crate) fn save(&self, storage: &mut dyn eframe::Storage) {
        ThemePreset::save(self.theme, storage);
        self.appearance.save(storage);
        eframe::set_value(storage, BEHAVIOUR_KEY, &self.auto_solve);
        eframe::set_value(storage, MINIMAP_KEY, &self.minimap);
        eframe::set_value(storage, SPECIFIED_INPUTS_KEY, &self.specified_inputs);
        eframe::set_value(storage, UNITS_KEY, &self.units);
        if let Some(name) = &self.your_name {
            eframe::set_value(storage, YOUR_NAME_KEY, name);
        } else {
            storage.remove_string(YOUR_NAME_KEY);
        }
    }

    pub(crate) fn your_name(&self) -> String {
        self.your_name.clone().unwrap_or_else(os_user_name)
    }

    pub(crate) fn apply_scale(&self, ctx: &Context) {
        self.appearance.apply_scale(ctx);
    }

    pub(crate) fn set_scale(&mut self, ctx: &Context, scale: u16) {
        self.appearance.scale = scale;
        self.apply_scale(ctx);
    }
}

fn os_user_name() -> String {
    let variable = if cfg!(windows) { "USERNAME" } else { "USER" };
    std::env::var(variable)
        .unwrap_or_default()
        .trim()
        .to_owned()
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Page {
    #[default]
    Appearance,
    Units,
    Canvas,
    Behaviour,
    Keyboard,
}

impl Page {
    const ALL: [Self; 5] = [
        Self::Appearance,
        Self::Units,
        Self::Canvas,
        Self::Behaviour,
        Self::Keyboard,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance",
            Self::Units => "Units and numbers",
            Self::Canvas => "Canvas",
            Self::Behaviour => "Behaviour",
            Self::Keyboard => "Keyboard",
        }
    }
}

pub(crate) struct PreferencesWindow {
    page: Page,
    override_quantity: Quantity,
    focus_on_open: bool,
    return_focus: Option<Id>,
    closing: bool,
}

impl PreferencesWindow {
    pub(crate) fn new(return_focus: Option<Id>) -> Self {
        Self {
            page: Page::default(),
            override_quantity: Quantity::Pressure,
            focus_on_open: true,
            return_focus,
            closing: false,
        }
    }

    pub(crate) fn is_open(&self) -> bool {
        !self.closing
    }

    pub(crate) fn show(
        &mut self,
        ctx: &Context,
        preferences: &mut Preferences,
        active_set: DisplayUnits,
    ) -> bool {
        if self.closing {
            // Wait until the background controls are enabled to restore focus.
            if let Some(id) = self.return_focus {
                ctx.memory_mut(|mem| mem.request_focus(id));
            }
            ctx.request_repaint();
            return true;
        }
        let before = preferences.appearance;
        let theme = preferences.theme;
        let id = Id::unique("preferences_window");
        let previous_area = ctx.memory(|memory| memory.area_rect(id));
        let dialog = preferences_dialog(
            ctx,
            id,
            |ui| {
                self.tabs(ui);
                ui.separator();
                ui.scope(|ui| self.page_contents(ui, preferences, active_set));
                self.page
            },
            |ui, page| {
                ui.horizontal(|ui| {
                    let can_restore =
                        matches!(page, Page::Appearance | Page::Units | Page::Behaviour);
                    let restore = ui
                        .add_enabled(can_restore, egui::Button::new("Restore defaults"))
                        .clicked();
                    if ui.button("Close").clicked() {
                        ui.close();
                    }
                    restore
                })
                .inner
            },
        );
        if previous_area != Some(dialog.response.rect) {
            // The centered area uses the previous pass's size to position its controls.
            ctx.request_repaint();
        }
        if dialog.inner {
            match self.page {
                Page::Appearance => {
                    preferences.theme = None;
                    preferences.appearance = Appearance::default();
                }
                Page::Behaviour => {
                    preferences.auto_solve = false;
                    preferences.your_name = None;
                }
                Page::Units => preferences.units = UnitsAndNumbers::default(),
                _ => {}
            }
            ctx.request_repaint();
        }
        if preferences.appearance.scale != before.scale {
            preferences.apply_scale(ctx);
        }
        if before != preferences.appearance || theme != preferences.theme {
            ctx.request_repaint();
        }
        if dialog.should_close() {
            self.closing = true;
            ctx.request_repaint();
        }
        false
    }

    fn tabs(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                node.set_role(Role::TabList);
                node.set_label("Preferences pages");
            });
            let tabs = Page::ALL.map(|page| ui.selectable_label(self.page == page, page.label()));
            for (index, (page, response)) in Page::ALL.into_iter().zip(&tabs).enumerate() {
                if response.clicked() && self.page != page {
                    self.page = page;
                    ui.ctx().request_repaint();
                }
                if response.has_focus() {
                    let offset = ui.input_mut(|input| {
                        if input.consume_key(Modifiers::NONE, Key::ArrowLeft) {
                            Some(tabs.len() - 1)
                        } else {
                            input
                                .consume_key(Modifiers::NONE, Key::ArrowRight)
                                .then_some(1)
                        }
                    });
                    if let Some(offset) = offset {
                        let next = (index + offset) % tabs.len();
                        self.page = Page::ALL[next];
                        ui.memory_mut(|mem| mem.move_focus(egui::FocusDirection::None));
                        tabs[next].request_focus();
                    }
                }
            }
            for (page, response) in Page::ALL.into_iter().zip(tabs) {
                let selected = page == self.page;
                ui.ctx().accesskit_node_builder(response.id, |node| {
                    node.set_role(Role::Tab);
                    node.clear_toggled();
                    node.set_selected(selected);
                });
                if selected && self.focus_on_open && !ui.is_sizing_pass() {
                    response.request_focus();
                    self.focus_on_open = false;
                }
            }
        });
    }

    fn page_contents(
        &mut self,
        ui: &mut Ui,
        preferences: &mut Preferences,
        active_set: DisplayUnits,
    ) {
        ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
            node.set_role(Role::TabPanel);
            node.set_label(self.page.label());
        });
        match self.page {
            Page::Appearance => {
                show_appearance(ui, &mut preferences.theme, &mut preferences.appearance)
            }
            Page::Units => show_units(
                ui,
                &mut preferences.units,
                active_set,
                &mut self.override_quantity,
            ),
            Page::Canvas => {
                ui.label("Canvas and drawing defaults will be set here.");
            }
            Page::Behaviour => {
                let mut name = preferences.your_name();
                ui.horizontal(|ui| {
                    let caption = ui.label("Your name");
                    if engineering_desktop_style::fields::field(
                        ui,
                        engineering_desktop_style::theme::ValueRole::Specified,
                        |ui| ui.text_edit_singleline(&mut name),
                    )
                    .labelled_by(caption.id)
                    .changed()
                    {
                        preferences.your_name = Some(name);
                    }
                });
                ui.checkbox(
                    &mut preferences.auto_solve,
                    "Auto-solve after edits in new projects",
                );
                crate::ui_style::section_heading(ui, "Parallel property sweeps");
                ui.label(
                    "Property analysis and phase envelopes evaluate samples serially by default.",
                );
                ui.label("To run sample evaluations in parallel, set THERMO_EVALUATION_THREADS before launching the app. Use a thread count from 1 to 8, including the calling thread, or auto to leave one logical CPU free where available, up to 8 threads.");
                ui.label("The study setting Concurrent workers controls how many independent study points can run at once.");
            }
            Page::Keyboard => crate::app::commands::show_shortcuts(ui),
        }
    }
}

fn show_units(
    ui: &mut Ui,
    settings: &mut UnitsAndNumbers,
    active_set: DisplayUnits,
    override_quantity: &mut Quantity,
) {
    let decimal = settings.decimal.resolve();
    egui::Grid::new("unit_and_number_settings")
        .num_columns(2)
        .show(ui, |ui| {
            if let Some(set) = dropdown(
                ui,
                "default_unit_set",
                "Default unit set for new projects",
                settings.default_set,
                DisplayUnits::label,
                DisplayUnits::ALL.map(|set| (set, None)),
            ) {
                settings.default_set = set;
            }
            ui.end_row();

            let caption = ui.label("Atmospheric pressure");
            let mut kpa = settings.atmospheric_pressure_pa / 1_000.0;
            let changed = ui
                .horizontal(|ui| {
                    let field = ui
                        .add(
                            egui::DragValue::new(&mut kpa)
                                .speed(0.1)
                                .range(0.001..=f64::MAX / 1_000.0)
                                .max_decimals(6)
                                .custom_parser(move |text| {
                                    decimal.parse(text).filter(|value| *value > 0.0)
                                }),
                        )
                        .labelled_by(caption.id)
                        .on_hover_text("Reference pressure for bar(g)");
                    ui.ctx().accesskit_node_builder(field.id, |node| {
                        node.set_description("Reference pressure for bar(g), in kPa(a).");
                    });
                    ui.label("kPa(a)");
                    field.changed()
                })
                .inner;
            if changed {
                settings.atmospheric_pressure_pa = kpa * 1_000.0;
            }
            ui.end_row();

            if let Some(figures) = dropdown(
                ui,
                "table_figures",
                "Result table significant figures",
                settings.table_figures,
                |figures| figures.to_string(),
                (3..=8).map(|figures| (figures, None)),
            ) {
                settings.table_figures = figures;
            }
            ui.end_row();

            if let Some(separator) = dropdown(
                ui,
                "decimal_separator",
                "Decimal separator",
                settings.decimal,
                DecimalPreference::label,
                DecimalPreference::ALL.map(|separator| (separator, None)),
            ) {
                settings.decimal = separator;
            }
            ui.end_row();
        });

    crate::ui_style::section_heading(ui, "Unit overrides");
    ui.label(format!(
        "Overrides apply to all projects. Active set is {}.",
        active_set.label()
    ));
    let quantity_picker = egui::Grid::new("unit_overrides")
        .num_columns(2)
        .show(ui, |ui| {
            if let Some(quantity) = dropdown(
                ui,
                "override_quantity",
                "Quantity",
                *override_quantity,
                |quantity| {
                    OVERRIDABLE
                        .iter()
                        .find(|&(q, _)| *q == quantity)
                        .map_or("", |&(_, label)| label)
                },
                OVERRIDABLE.map(|(quantity, _)| (quantity, None)),
            ) {
                *override_quantity = quantity;
            }
            ui.end_row();
            let quantity = *override_quantity;
            if let Some(choice) = dropdown(
                ui,
                "override_unit",
                "Display unit",
                settings.overrides.get(&quantity).copied(),
                |choice| {
                    choice.map_or_else(
                        || format!("Use unit set ({})", active_set.symbol(quantity)),
                        |choice| choice.symbol(quantity).to_owned(),
                    )
                },
                std::iter::once(None)
                    .chain(UnitOverride::choices(quantity).iter().copied().map(Some))
                    .map(|choice| (choice, None)),
            ) {
                if let Some(choice) = choice {
                    settings.overrides.insert(quantity, choice);
                } else {
                    settings.overrides.remove(&quantity);
                }
            }
            ui.end_row();
            trigger_id(ui, "override_quantity")
        })
        .inner;

    let mut overrides = settings.display_options().active_overrides().peekable();
    if overrides.peek().is_none() {
        ui.label("No active overrides.");
        return;
    }
    let theme = Theme::for_ui(ui);
    let mut clear = None;
    egui::Grid::new("active_unit_overrides")
        .num_columns(2)
        .show(ui, |ui| {
            for (quantity, label, choice) in overrides {
                let unit = choice.symbol(quantity);
                ui.label(format!("{label} ({unit})"));
                let button = ui
                    .push_id(label, |ui| ui.small_button("Clear"))
                    .inner
                    .accessible_name(format!("Clear {label} override ({unit})"));
                theme.focus_outline(ui, &button, -2.0);
                if button.gained_focus() {
                    button.scroll_to_me(None);
                }
                if button.clicked() {
                    clear = Some(quantity);
                }
                ui.end_row();
            }
        });
    let clear_all = ui.button("Clear all overrides");
    theme.focus_outline(ui, &clear_all, -2.0);
    if clear_all.gained_focus() {
        clear_all.scroll_to_me(None);
    }
    if clear_all.clicked() {
        settings.overrides.clear();
    } else if let Some(quantity) = clear {
        settings.overrides.remove(&quantity);
    } else {
        return;
    }
    if let Some(picker) = ui.ctx().read_response(quantity_picker) {
        picker.request_focus();
        picker.scroll_to_me(None);
    }
    ui.request_repaint();
}
