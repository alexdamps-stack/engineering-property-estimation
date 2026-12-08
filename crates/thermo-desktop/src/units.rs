//! Display unit sets (proposal section 4.3). The flowsheet model stores SI
//! values with absolute pressure; conversions here affect presentation and
//! editing only.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::OnceLock;

use eframe::egui::{Context, DragValue, Id, Ui, emath::Numeric};
use serde::{Deserialize, Serialize};

/// Selectable display unit set: the unit set stored with the project
/// (SI, or process metric — the default for process engineers). The
/// presentation behaviour lives in [`DisplayUnitsExt`].
pub use flowsheet_project::DisplayUnitSet as DisplayUnits;

/// Physical quantity of an editable field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Quantity {
    /// Temperature, stored in K.
    Temperature,
    /// Temperature difference, stored in K.
    TemperatureDifference,
    /// Absolute pressure, stored in Pa.
    Pressure,
    /// Pressure difference, stored in Pa.
    PressureDrop,
    /// Pressure drop per packed height, stored in Pa/m.
    PressureGradient,
    /// Molar flow, stored in mol/s.
    MolarFlow,
    /// Heat duty, stored in W, positive into the unit.
    Duty,
    /// Overall heat-transfer conductance, stored in W/K.
    ThermalConductance,
    /// Dimensionless fraction from 0 to 1 (split fraction, efficiency).
    Fraction,
    /// Dimensionless scale factor.
    Factor,
    /// Mass flow, stored in kg/s.
    MassFlow,
    /// Molar enthalpy, stored in J/mol.
    MolarEnthalpy,
    /// Activation energy, stored in J/mol.
    ActivationEnergy,
    /// Molar entropy, stored in J/(mol K).
    MolarEntropy,
    /// Mass density, stored in kg/m³.
    Density,
    /// Dust concentration, stored in kg/m³ and displayed in mg/m³.
    DustConcentration,
    /// Dynamic viscosity, stored in Pa·s and displayed in µPa·s.
    GasViscosity,
    /// Particle diameter, stored in m and displayed in µm.
    ParticleDiameter,
    /// Volume, stored in m³.
    Volume,
    /// Area, stored in m².
    Area,
    /// Volumetric flow, stored in m³/s.
    VolumeFlow,
    /// Velocity, stored in m/s.
    Velocity,
    /// Length, stored in m.
    Length,
    /// Signed elevation change, stored in m.
    ElevationChange,
    /// Time, stored in s.
    Time,
    /// Heat-transfer coefficient, stored in W/(m² K).
    HeatTransferCoefficient,
    /// Absorbed heat per exposed surface area, stored in W/m².
    AbsorbedHeatFlux,
    /// Fuel heating value per mass, stored in J/kg.
    FuelHeatingValue,
    /// Absorbed-to-fired heat ratio, stored as a fraction.
    FiredHeaterEfficiency,
    /// Nonnegative increase in absorbed duty, stored as a fraction.
    DutyMargin,
}

pub(crate) const STANDARD_ATMOSPHERE_PA: f64 = 101_325.0;
pub(crate) const DEFAULT_TABLE_FIGURES: u8 = 5;

// Only quantities with distinct display choices need an override control.
pub(crate) const OVERRIDABLE: [(Quantity, &str); 13] = [
    (Quantity::Temperature, "Temperature"),
    (Quantity::Pressure, "Pressure"),
    (Quantity::PressureDrop, "Pressure drop"),
    (Quantity::PressureGradient, "Pressure gradient"),
    (Quantity::MolarFlow, "Molar flow"),
    (Quantity::MassFlow, "Mass flow"),
    (Quantity::VolumeFlow, "Volumetric flow"),
    (Quantity::Duty, "Duty"),
    (Quantity::ThermalConductance, "Thermal conductance"),
    (Quantity::Fraction, "Fraction"),
    (Quantity::MolarEnthalpy, "Molar enthalpy"),
    (Quantity::ActivationEnergy, "Activation energy"),
    (Quantity::MolarEntropy, "Molar entropy"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum UnitOverride {
    Si,
    ProcessMetric,
    Kilopascal,
    BarGauge,
}

impl UnitOverride {
    pub(crate) fn choices(quantity: Quantity) -> &'static [Self] {
        match quantity {
            Quantity::Pressure => &[
                Self::Si,
                Self::Kilopascal,
                Self::ProcessMetric,
                Self::BarGauge,
            ],
            Quantity::PressureDrop => &[Self::Si, Self::Kilopascal, Self::ProcessMetric],
            _ => &[Self::Si, Self::ProcessMetric],
        }
    }

    pub(crate) fn symbol(self, quantity: Quantity) -> &'static str {
        match self {
            Self::Si => DisplayUnits::Si.symbol(quantity),
            Self::ProcessMetric => DisplayUnits::ProcessMetric.symbol(quantity),
            Self::Kilopascal if quantity == Quantity::Pressure => "kPa(a)",
            Self::Kilopascal => "kPa",
            Self::BarGauge => "bar(g)",
        }
    }
}

/// Desktop-wide presentation options, independent of any loaded project.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DisplayOptions {
    overrides: [Option<UnitOverride>; OVERRIDABLE.len()],
    atmospheric_pressure_pa: f64,
    pub(crate) decimal: DecimalSeparator,
    pub(crate) table_figures: u8,
}

impl Default for DisplayOptions {
    fn default() -> Self {
        Self {
            overrides: [None; OVERRIDABLE.len()],
            atmospheric_pressure_pa: STANDARD_ATMOSPHERE_PA,
            decimal: DecimalSeparator::default(),
            table_figures: DEFAULT_TABLE_FIGURES,
        }
    }
}

impl DisplayOptions {
    pub(crate) fn new(
        overrides: &BTreeMap<Quantity, UnitOverride>,
        atmospheric_pressure_pa: f64,
        decimal: DecimalSeparator,
        table_figures: u8,
    ) -> Self {
        Self {
            overrides: OVERRIDABLE.map(|(quantity, _)| {
                overrides
                    .get(&quantity)
                    .copied()
                    .filter(|choice| UnitOverride::choices(quantity).contains(choice))
            }),
            atmospheric_pressure_pa,
            decimal,
            table_figures,
        }
    }
}

/// Effective unit and number formatting for the active project.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct UnitDisplay {
    pub(crate) set: DisplayUnits,
    pub(crate) options: DisplayOptions,
}

impl From<DisplayUnits> for UnitDisplay {
    fn from(set: DisplayUnits) -> Self {
        Self {
            set,
            ..Self::default()
        }
    }
}

/// Keep the SI value from the last edit so formatting on a display-unit
/// switch cannot change the physical input. Invalid text remains invalid.
#[derive(Default)]
pub(crate) struct Measurement {
    pub(crate) text: String,
    pub(crate) si: Option<f64>,
}

impl Measurement {
    pub(crate) fn from_si(si: Option<f64>, units: UnitDisplay, quantity: Quantity) -> Self {
        let mut measurement = Self {
            si,
            ..Self::default()
        };
        measurement.redisplay(units, quantity);
        measurement
    }

    pub(crate) fn parse(&mut self, units: UnitDisplay, quantity: Quantity) {
        self.si = units.parse_quantity_si(quantity, &self.text);
    }

    pub(crate) fn redisplay(&mut self, units: UnitDisplay, quantity: Quantity) {
        if let Some(value) = self.si {
            self.text = units
                .decimal()
                .format(units.si_to_display(quantity, value).to_string());
        }
    }

    pub(crate) fn positive(&self, field: &str, unit: &str) -> Result<f64, String> {
        self.si
            .filter(|&value| value > 0.0)
            .ok_or_else(|| format!("{field} must be finite and above 0 {unit}."))
    }
}

impl UnitDisplay {
    pub(crate) fn decimal(self) -> DecimalSeparator {
        self.options.decimal
    }

    pub(crate) fn value(self, value: f64) -> String {
        self.decimal().format(format_value(value))
    }

    pub(crate) fn table_decimals(self, values: impl Iterator<Item = f64>) -> i32 {
        table_decimals(values, self.options.table_figures)
    }

    pub(crate) fn table_value(self, value: f64, decimals: i32) -> String {
        self.decimal().format(format_table_value(
            value,
            decimals,
            self.options.table_figures,
        ))
    }

    pub(crate) fn table_scalar(self, value: f64) -> String {
        self.table_value(value, self.table_decimals(std::iter::once(value)))
    }

    fn unit(self, quantity: Quantity) -> UnitOverride {
        let quantity = match quantity {
            Quantity::FiredHeaterEfficiency | Quantity::DutyMargin => Quantity::Fraction,
            _ => quantity,
        };
        OVERRIDABLE
            .iter()
            .position(|&(q, _)| q == quantity)
            .and_then(|index| self.options.overrides[index])
            .unwrap_or(match self.set {
                DisplayUnits::Si => UnitOverride::Si,
                DisplayUnits::ProcessMetric => UnitOverride::ProcessMetric,
            })
    }

    pub(crate) fn symbol(self, quantity: Quantity) -> &'static str {
        self.unit(quantity).symbol(quantity)
    }

    pub(crate) fn absolute_pressure(mut self) -> Self {
        if self.unit(Quantity::Pressure) == UnitOverride::BarGauge {
            self.options.overrides[OVERRIDABLE
                .iter()
                .position(|&(q, _)| q == Quantity::Pressure)
                .expect("pressure override")] = Some(UnitOverride::ProcessMetric);
        }
        self
    }

    pub(crate) fn fraction_symbol(self, basis: &'static str) -> &'static str {
        if self.symbol(Quantity::Fraction) == "%" {
            "%"
        } else {
            basis
        }
    }

    pub(crate) fn pressure_label(self) -> &'static str {
        if self.unit(Quantity::Pressure) == UnitOverride::BarGauge {
            "Gauge pressure"
        } else {
            "Absolute pressure"
        }
    }

    pub(crate) fn si_to_display(self, quantity: Quantity, si: f64) -> f64 {
        match self.unit(quantity) {
            UnitOverride::Si => si,
            UnitOverride::ProcessMetric => DisplayUnits::ProcessMetric.si_to_display(quantity, si),
            UnitOverride::Kilopascal => si / 1_000.0,
            UnitOverride::BarGauge => (si - self.options.atmospheric_pressure_pa) / 100_000.0,
        }
    }

    pub(crate) fn display_to_si(self, quantity: Quantity, shown: f64) -> f64 {
        self.input_to_si(self.unit(quantity), quantity, shown)
    }

    fn input_to_si(self, units: UnitOverride, quantity: Quantity, shown: f64) -> f64 {
        match units {
            UnitOverride::Si => shown,
            UnitOverride::ProcessMetric => {
                DisplayUnits::ProcessMetric.display_to_si(quantity, shown)
            }
            UnitOverride::Kilopascal => shown * 1_000.0,
            UnitOverride::BarGauge => {
                shown.mul_add(100_000.0, self.options.atmospheric_pressure_pa)
            }
        }
    }

    pub(crate) fn parse_quantity(self, quantity: Quantity, text: &str) -> Option<f64> {
        let text = text.trim();
        let decimal = self.decimal();
        if let Some(value) = decimal.parse(text) {
            return Some(value);
        }
        let si = self.parse_typed_quantity_si(quantity, text)?;
        let shown = self.si_to_display(quantity, si);
        shown.is_finite().then_some(shown)
    }

    fn parse_quantity_si(self, quantity: Quantity, text: &str) -> Option<f64> {
        self.decimal()
            .parse(text)
            .map(|shown| self.display_to_si(quantity, shown))
            .or_else(|| self.parse_typed_quantity_si(quantity, text.trim()))
            .filter(|value| value.is_finite())
    }

    fn parse_typed_quantity_si(self, quantity: Quantity, text: &str) -> Option<f64> {
        let convert = |unit, number| {
            let si = self.input_to_si(unit, quantity, self.decimal().parse(number)?);
            si.is_finite().then_some(si)
        };
        let aliases: &[(&str, UnitOverride)] = match quantity {
            Quantity::Pressure => &[
                ("Pa", UnitOverride::Si),
                ("kPa", UnitOverride::Kilopascal),
                ("barg", UnitOverride::BarGauge),
                ("bara", UnitOverride::ProcessMetric),
            ],
            Quantity::Temperature => &[("C", UnitOverride::ProcessMetric)],
            _ => &[],
        };
        UnitOverride::choices(quantity)
            .iter()
            .copied()
            .map(|unit| (unit.symbol(quantity), unit))
            .chain(aliases.iter().copied())
            .find_map(|(suffix, unit)| convert(unit, text.strip_suffix(suffix)?))
    }

    pub(crate) fn drag_speed(self, quantity: Quantity) -> f64 {
        match self.unit(quantity) {
            UnitOverride::Si => DisplayUnits::Si.drag_speed(quantity),
            UnitOverride::ProcessMetric => DisplayUnits::ProcessMetric.drag_speed(quantity),
            UnitOverride::Kilopascal => 1.0,
            UnitOverride::BarGauge => 0.1,
        }
    }

    pub(crate) fn display_min(self, quantity: Quantity) -> f64 {
        match quantity {
            Quantity::Duty
            | Quantity::TemperatureDifference
            | Quantity::ElevationChange
            | Quantity::ActivationEnergy => f64::NEG_INFINITY,
            _ => self.si_to_display(quantity, 0.0),
        }
    }

    pub(crate) fn display_max(self, quantity: Quantity) -> f64 {
        match quantity {
            Quantity::Fraction | Quantity::FiredHeaterEfficiency => {
                self.si_to_display(quantity, 1.0)
            }
            _ => f64::INFINITY,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum DecimalPreference {
    #[default]
    System,
    Dot,
    Comma,
}

impl DecimalPreference {
    pub(crate) fn resolve(self) -> DecimalSeparator {
        match self {
            Self::System => *SYSTEM_DECIMAL.get_or_init(system_decimal),
            Self::Dot => DecimalSeparator('.'),
            Self::Comma => DecimalSeparator(','),
        }
    }
}

static SYSTEM_DECIMAL: OnceLock<DecimalSeparator> = OnceLock::new();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DecimalSeparator(char);

impl Default for DecimalSeparator {
    fn default() -> Self {
        Self('.')
    }
}

impl DecimalSeparator {
    pub(crate) fn format(self, text: String) -> String {
        if self.0 == '.' {
            text
        } else {
            text.replace('.', self.0.encode_utf8(&mut [0; 4]))
        }
    }

    pub(crate) fn parse(self, text: &str) -> Option<f64> {
        let text = text.trim();
        let normalized = if self.0 == '.' {
            Cow::Borrowed(text)
        } else if text.contains('.') {
            return None;
        } else {
            Cow::Owned(text.replace(self.0, "."))
        };
        let value = normalized.replace('−', "-").parse::<f64>().ok()?;
        value.is_finite().then_some(value)
    }

    pub(crate) fn csv_separator(self) -> char {
        if self.0 == ',' { ';' } else { ',' }
    }

    fn context_id() -> Id {
        Id::unique("desktop_decimal_separator")
    }

    pub(crate) fn for_context(ctx: &Context) -> Self {
        ctx.data(|data| data.get_temp(Self::context_id()))
            .unwrap_or_default()
    }

    pub(crate) fn install(self, ctx: &Context) {
        use eframe::egui::{emath, style::NumberFormatter};
        let id = Self::context_id();
        if ctx.data(|data| data.get_temp(id)) != Some(self) {
            ctx.all_styles_mut(|style| {
                style.number_formatter = NumberFormatter::new(move |value, decimals| {
                    self.format(emath::format_with_decimals_in_range(value, decimals))
                });
            });
            ctx.data_mut(|data| data.insert_temp(id, self));
        }
    }
}

pub(crate) fn decimal_drag<'a>(ui: &Ui, value: &'a mut impl Numeric) -> DragValue<'a> {
    let decimal = DecimalSeparator::for_context(ui.ctx());
    DragValue::new(value).custom_parser(move |text| decimal.parse(text))
}

fn system_decimal() -> DecimalSeparator {
    #[cfg(target_os = "windows")]
    fn read_symbol() -> Option<String> {
        use std::{os::windows::process::CommandExt, process::Command};

        // The user can customize the decimal symbol independently of the Windows locale.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let output = Command::new("reg.exe")
            .args([
                "query",
                r"HKCU\Control Panel\International",
                "/v",
                "sDecimal",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .ok()?;
        let output = String::from_utf8_lossy(&output.stdout);
        output.lines().find_map(|line| {
            let (name, value) = line.trim().split_once("REG_SZ")?;
            (name.trim() == "sDecimal").then(|| value.trim().to_owned())
        })
    }

    #[cfg(not(target_os = "windows"))]
    fn read_symbol() -> Option<String> {
        let output = std::process::Command::new("locale")
            .arg("decimal_point")
            .output()
            .ok()?;
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    read_symbol()
        .and_then(|symbol| {
            let mut chars = symbol.chars();
            let first = chars.next()?;
            chars.next().is_none().then_some(DecimalSeparator(first))
        })
        .unwrap_or_default()
}

/// Labels, unit symbols and conversions of a [`DisplayUnits`] set.
pub trait DisplayUnitsExt: Copy {
    /// All unit sets, in menu order.
    const ALL: [DisplayUnits; 2];

    /// Menu label.
    fn label(self) -> &'static str;

    /// Unit symbol for a quantity. Absolute pressures are always marked `(a)`.
    fn symbol(self, q: Quantity) -> &'static str;

    /// Converts a stored SI value to this display set.
    fn si_to_display(self, q: Quantity, si: f64) -> f64;

    /// Converts a displayed value back to SI.
    fn display_to_si(self, q: Quantity, shown: f64) -> f64;

    /// Drag speed for editing a displayed value.
    fn drag_speed(self, q: Quantity) -> f64;

    /// Lowest displayed value the editor allows. Duty may be negative (heat
    /// removed); all other quantities are non-negative in SI. Strict
    /// positivity is reported by the flowsheet diagnostics, not clamped away.
    fn display_min(self, q: Quantity) -> f64;

    /// Highest displayed value the editor allows (fractions are capped at 1).
    fn display_max(self, q: Quantity) -> f64;
}

impl DisplayUnitsExt for DisplayUnits {
    const ALL: [DisplayUnits; 2] = [DisplayUnits::ProcessMetric, DisplayUnits::Si];

    fn label(self) -> &'static str {
        match self {
            DisplayUnits::Si => "SI",
            DisplayUnits::ProcessMetric => "Process metric",
        }
    }

    fn symbol(self, q: Quantity) -> &'static str {
        match (self, q) {
            (DisplayUnits::Si, Quantity::Temperature) => "K",
            (DisplayUnits::Si, Quantity::Pressure) => "Pa(a)",
            (DisplayUnits::Si, Quantity::PressureDrop) => "Pa",
            (DisplayUnits::Si, Quantity::PressureGradient) => "Pa/m",
            (DisplayUnits::Si, Quantity::MolarFlow) => "mol/s",
            (DisplayUnits::Si, Quantity::Duty) => "W",
            (DisplayUnits::Si, Quantity::ThermalConductance) => "W/K",
            (DisplayUnits::Si, Quantity::Fraction) => "–",
            (_, Quantity::Factor) => "×",
            (DisplayUnits::Si, Quantity::MassFlow) => "kg/s",
            (DisplayUnits::Si, Quantity::MolarEnthalpy | Quantity::ActivationEnergy) => "J/mol",
            (DisplayUnits::Si, Quantity::MolarEntropy) => "J/(mol K)",
            (_, Quantity::Density) => "kg/m³",
            (_, Quantity::DustConcentration) => "mg/m³",
            (_, Quantity::GasViscosity) => "µPa·s",
            (_, Quantity::ParticleDiameter) => "µm",
            (_, Quantity::Volume) => "m³",
            (_, Quantity::Area) => "m²",
            (DisplayUnits::Si, Quantity::VolumeFlow) => "m³/s",
            (DisplayUnits::ProcessMetric, Quantity::VolumeFlow) => "m³/h",
            (_, Quantity::Length | Quantity::ElevationChange) => "m",
            (_, Quantity::Velocity) => "m/s",
            (_, Quantity::Time) => "s",
            (_, Quantity::TemperatureDifference) => "K",
            (_, Quantity::HeatTransferCoefficient) => "W/(m² K)",
            (DisplayUnits::Si, Quantity::AbsorbedHeatFlux) => "W/m²",
            (DisplayUnits::ProcessMetric, Quantity::AbsorbedHeatFlux) => "kW/m²",
            (DisplayUnits::Si, Quantity::FuelHeatingValue) => "J/kg",
            (DisplayUnits::ProcessMetric, Quantity::FuelHeatingValue) => "MJ/kg",
            (DisplayUnits::ProcessMetric, Quantity::Temperature) => "°C",
            (DisplayUnits::ProcessMetric, Quantity::Pressure) => "bar(a)",
            (DisplayUnits::ProcessMetric, Quantity::PressureDrop) => "bar",
            (DisplayUnits::ProcessMetric, Quantity::PressureGradient) => "mbar/m",
            (DisplayUnits::ProcessMetric, Quantity::MolarFlow) => "kmol/h",
            (DisplayUnits::ProcessMetric, Quantity::Duty) => "kW",
            (DisplayUnits::ProcessMetric, Quantity::ThermalConductance) => "kW/K",
            (DisplayUnits::ProcessMetric, Quantity::Fraction) => "%",
            (DisplayUnits::Si, Quantity::FiredHeaterEfficiency | Quantity::DutyMargin) => "–",
            (
                DisplayUnits::ProcessMetric,
                Quantity::FiredHeaterEfficiency | Quantity::DutyMargin,
            ) => "%",
            (DisplayUnits::ProcessMetric, Quantity::MassFlow) => "kg/h",
            (DisplayUnits::ProcessMetric, Quantity::MolarEnthalpy) => "kJ/kmol",
            (DisplayUnits::ProcessMetric, Quantity::ActivationEnergy) => "kJ/mol",
            (DisplayUnits::ProcessMetric, Quantity::MolarEntropy) => "kJ/(kmol K)",
        }
    }

    fn si_to_display(self, q: Quantity, si: f64) -> f64 {
        match (self, q) {
            (
                _,
                Quantity::DustConcentration | Quantity::GasViscosity | Quantity::ParticleDiameter,
            ) => si * 1.0e6,
            (DisplayUnits::Si, _) => si,
            (DisplayUnits::ProcessMetric, Quantity::Temperature) => si - 273.15,
            (DisplayUnits::ProcessMetric, Quantity::Pressure | Quantity::PressureDrop) => {
                si / 1.0e5
            }
            (DisplayUnits::ProcessMetric, Quantity::MolarFlow) => si * 3.6,
            (
                DisplayUnits::ProcessMetric,
                Quantity::Duty
                | Quantity::ThermalConductance
                | Quantity::ActivationEnergy
                | Quantity::AbsorbedHeatFlux,
            ) => si / 1.0e3,
            (DisplayUnits::ProcessMetric, Quantity::FuelHeatingValue) => si / 1.0e6,
            (
                DisplayUnits::ProcessMetric,
                Quantity::Fraction | Quantity::FiredHeaterEfficiency | Quantity::DutyMargin,
            ) => si * 100.0,
            (DisplayUnits::ProcessMetric, Quantity::PressureGradient) => si / 100.0,
            (DisplayUnits::ProcessMetric, Quantity::MassFlow | Quantity::VolumeFlow) => si * 3600.0,
            // kJ/kmol and kJ/(kmol K) equal J/mol and J/(mol K) numerically.
            (
                DisplayUnits::ProcessMetric,
                Quantity::MolarEnthalpy
                | Quantity::MolarEntropy
                | Quantity::Density
                | Quantity::TemperatureDifference
                | Quantity::Factor,
            ) => si,
            (
                DisplayUnits::ProcessMetric,
                Quantity::Volume
                | Quantity::Area
                | Quantity::Velocity
                | Quantity::Length
                | Quantity::ElevationChange
                | Quantity::Time
                | Quantity::HeatTransferCoefficient,
            ) => si,
        }
    }

    fn display_to_si(self, q: Quantity, shown: f64) -> f64 {
        match (self, q) {
            (
                _,
                Quantity::DustConcentration | Quantity::GasViscosity | Quantity::ParticleDiameter,
            ) => shown / 1.0e6,
            (DisplayUnits::Si, _) => shown,
            (DisplayUnits::ProcessMetric, Quantity::Temperature) => shown + 273.15,
            (DisplayUnits::ProcessMetric, Quantity::Pressure | Quantity::PressureDrop) => {
                shown * 1.0e5
            }
            (DisplayUnits::ProcessMetric, Quantity::MolarFlow) => shown / 3.6,
            (
                DisplayUnits::ProcessMetric,
                Quantity::Duty
                | Quantity::ThermalConductance
                | Quantity::ActivationEnergy
                | Quantity::AbsorbedHeatFlux,
            ) => shown * 1.0e3,
            (DisplayUnits::ProcessMetric, Quantity::FuelHeatingValue) => shown * 1.0e6,
            (
                DisplayUnits::ProcessMetric,
                Quantity::Fraction | Quantity::FiredHeaterEfficiency | Quantity::DutyMargin,
            ) => shown / 100.0,
            (DisplayUnits::ProcessMetric, Quantity::PressureGradient) => shown * 100.0,
            (DisplayUnits::ProcessMetric, Quantity::MassFlow | Quantity::VolumeFlow) => {
                shown / 3600.0
            }
            (
                DisplayUnits::ProcessMetric,
                Quantity::MolarEnthalpy
                | Quantity::MolarEntropy
                | Quantity::Density
                | Quantity::TemperatureDifference
                | Quantity::Factor,
            ) => shown,
            (
                DisplayUnits::ProcessMetric,
                Quantity::Volume
                | Quantity::Area
                | Quantity::Velocity
                | Quantity::Length
                | Quantity::ElevationChange
                | Quantity::Time
                | Quantity::HeatTransferCoefficient,
            ) => shown,
        }
    }

    fn drag_speed(self, q: Quantity) -> f64 {
        match (self, q) {
            (
                DisplayUnits::Si,
                Quantity::Fraction | Quantity::FiredHeaterEfficiency | Quantity::DutyMargin,
            ) => 0.001,
            (
                DisplayUnits::Si,
                Quantity::Pressure
                | Quantity::PressureDrop
                | Quantity::Duty
                | Quantity::ActivationEnergy
                | Quantity::ThermalConductance,
            ) => 100.0,
            (_, Quantity::MolarFlow) | (DisplayUnits::ProcessMetric, Quantity::PressureDrop) => {
                0.01
            }
            _ => 0.1,
        }
    }

    fn display_min(self, q: Quantity) -> f64 {
        match q {
            Quantity::Duty
            | Quantity::TemperatureDifference
            | Quantity::ElevationChange
            | Quantity::ActivationEnergy => f64::NEG_INFINITY,
            _ => self.si_to_display(q, 0.0),
        }
    }

    fn display_max(self, q: Quantity) -> f64 {
        match q {
            Quantity::Fraction | Quantity::FiredHeaterEfficiency => self.si_to_display(q, 1.0),
            _ => f64::INFINITY,
        }
    }
}

/// Initial SI value when the user chooses to specify a previously unset
/// field: 298.15 K, 101 325 Pa, 1 mol/s, and zero for differences and duty.
/// These are editing starting points, not defaults applied to calculations.
pub fn starting_value(q: Quantity) -> f64 {
    match q {
        Quantity::Temperature => 298.15,
        Quantity::Pressure => 101_325.0,
        Quantity::MolarFlow => 1.0,
        Quantity::TemperatureDifference
        | Quantity::PressureDrop
        | Quantity::Duty
        | Quantity::DutyMargin
        | Quantity::FiredHeaterEfficiency
        | Quantity::AbsorbedHeatFlux
        | Quantity::FuelHeatingValue
        | Quantity::ElevationChange => 0.0,
        Quantity::Fraction => 0.5,
        Quantity::PressureGradient => 100.0,
        Quantity::Factor | Quantity::Velocity => 1.0,
        Quantity::MassFlow => 1.0,
        Quantity::VolumeFlow => 1e-3,
        Quantity::MolarEnthalpy
        | Quantity::ActivationEnergy
        | Quantity::MolarEntropy
        | Quantity::Density => 0.0,
        Quantity::DustConcentration => 0.0,
        Quantity::GasViscosity => 1.81e-5,
        Quantity::ParticleDiameter => 1e-6,
        Quantity::Volume | Quantity::Area | Quantity::Length => 1.0,
        Quantity::Time => 60.0,
        Quantity::HeatTransferCoefficient => 100.0,
        Quantity::ThermalConductance => 1_000.0,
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
pub(crate) fn table_decimals(values: impl Iterator<Item = f64>, significant_figures: u8) -> i32 {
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

/// Apply the row precision in fixed notation and retain the inspector's
/// scientific notation for very small and very large nonzero values.
pub(crate) fn format_table_value(value: f64, decimals: i32, significant_figures: u8) -> String {
    if !value.is_finite() {
        return format_value(value);
    }
    if value != 0.0 && uses_exponent(value.abs().log10().floor() as i32) {
        let places = usize::from(significant_figures.saturating_sub(1));
        return format!("{value:.places$e}");
    }
    let value = if decimals < 0 {
        let scale = 10_f64.powi(-decimals);
        (value / scale).round() * scale
    } else {
        value
    };
    let value = if value == 0.0 { 0.0 } else { value };
    let places = decimals.max(0) as usize;
    format!("{value:.places$}")
}

/// Scaled residuals at or below this size are round-off and shown as a bound.
pub const RESIDUAL_DISPLAY_FLOOR: f64 = 1e-12;

/// Formats a dimensionless scaled balance residual with two significant
/// digits. Values at or below [`RESIDUAL_DISPLAY_FLOOR`] are shown as
/// `< 1e-12` regardless of sign: their digits are floating-point round-off
/// that changes with solver numerics and carries no information.
pub fn format_residual(v: f64) -> String {
    if !v.is_finite() {
        return "—".into();
    }
    if v.abs() <= RESIDUAL_DISPLAY_FLOOR {
        return format!("< {RESIDUAL_DISPLAY_FLOOR:.0e}");
    }
    format!("{v:.1e}")
}

/// Formats a value of quantity `q` in the display set, with its unit.
pub fn format_quantity(u: impl Into<UnitDisplay>, q: Quantity, si: f64) -> String {
    let u = u.into();
    format!("{} {}", u.value(u.si_to_display(q, si)), u.symbol(q))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_Q: [Quantity; 13] = [
        Quantity::MassFlow,
        Quantity::MolarEnthalpy,
        Quantity::ActivationEnergy,
        Quantity::MolarEntropy,
        Quantity::Density,
        Quantity::Fraction,
        Quantity::Temperature,
        Quantity::TemperatureDifference,
        Quantity::Pressure,
        Quantity::PressureDrop,
        Quantity::MolarFlow,
        Quantity::Duty,
        Quantity::ThermalConductance,
    ];

    #[test]
    fn conversions_round_trip() {
        for units in DisplayUnits::ALL {
            for q in ALL_Q {
                let si = 1234.5;
                let back = units.display_to_si(q, units.si_to_display(q, si));
                assert!((back - si).abs() <= 1e-9 * si, "{units:?} {q:?}");
            }
        }
    }

    #[test]
    fn process_metric_matches_definitions() {
        let m = DisplayUnits::ProcessMetric;
        assert_eq!(DisplayUnits::default(), m);
        assert!(m.si_to_display(Quantity::Temperature, 273.15).abs() < 1e-12);
        assert_eq!(m.si_to_display(Quantity::TemperatureDifference, 5.0), 5.0);
        assert!((m.si_to_display(Quantity::Pressure, 101_325.0) - 1.01325).abs() < 1e-12);
        assert!((m.si_to_display(Quantity::MolarFlow, 1.0) - 3.6).abs() < 1e-12);
        assert!((m.si_to_display(Quantity::Duty, -2500.0) + 2.5).abs() < 1e-12);
        assert_eq!(m.si_to_display(Quantity::ThermalConductance, 2_500.0), 2.5);
        assert_eq!(m.symbol(Quantity::ThermalConductance), "kW/K");
        assert_eq!(DisplayUnits::Si.symbol(Quantity::ThermalConductance), "W/K");
        // A pressure difference has no offset and no absolute marker.
        assert_eq!(m.si_to_display(Quantity::PressureDrop, 0.0), 0.0);
        assert_eq!(m.symbol(Quantity::PressureDrop), "bar");
        assert_eq!(m.symbol(Quantity::Pressure), "bar(a)");
        assert!((m.display_min(Quantity::Temperature) + 273.15).abs() < 1e-12);
        assert_eq!(m.display_min(Quantity::Duty), f64::NEG_INFINITY);
        assert!((m.si_to_display(Quantity::MassFlow, 1.0) - 3600.0).abs() < 1e-9);
    }

    #[test]
    fn activation_energy_parses_both_unit_suffixes() {
        let q = Quantity::ActivationEnergy;
        let metric = UnitDisplay::from(DisplayUnits::ProcessMetric);
        let si = UnitDisplay::from(DisplayUnits::Si);
        assert_eq!(metric.symbol(q), "kJ/mol");
        assert_eq!(si.symbol(q), "J/mol");
        assert_eq!(metric.parse_quantity(q, "-45000 J/mol"), Some(-45.0));
        assert_eq!(si.parse_quantity(q, "-45 kJ/mol"), Some(-45_000.0));
        assert_eq!(metric.display_min(q), f64::NEG_INFINITY);
    }

    #[test]
    fn overrides_read_and_write_si_with_the_chosen_gauge_reference() {
        let mut overrides = BTreeMap::from([
            (Quantity::Pressure, UnitOverride::BarGauge),
            (Quantity::MolarFlow, UnitOverride::Si),
        ]);
        let display = |overrides: &BTreeMap<Quantity, UnitOverride>| UnitDisplay {
            set: DisplayUnits::ProcessMetric,
            options: DisplayOptions::new(overrides, 98_000.0, DecimalSeparator('.'), 5),
        };
        let gauge = display(&overrides);
        assert_eq!(gauge.symbol(Quantity::Pressure), "bar(g)");
        assert_eq!(gauge.si_to_display(Quantity::Pressure, 98_000.0), 0.0);
        assert_eq!(gauge.si_to_display(Quantity::Pressure, 48_000.0), -0.5);
        assert_eq!(gauge.display_to_si(Quantity::Pressure, -0.5), 48_000.0);
        assert_eq!(gauge.display_min(Quantity::Pressure), -0.98);
        assert_eq!(gauge.si_to_display(Quantity::PressureDrop, 98_000.0), 0.98);
        assert_eq!(gauge.si_to_display(Quantity::MolarFlow, 7.0), 7.0);
        assert_eq!(gauge.symbol(Quantity::Temperature), "°C");

        overrides.insert(Quantity::Pressure, UnitOverride::Kilopascal);
        let absolute = display(&overrides);
        assert_eq!(absolute.symbol(Quantity::Pressure), "kPa(a)");
        assert_eq!(absolute.si_to_display(Quantity::Pressure, 98_000.0), 98.0);
        assert_eq!(absolute.display_to_si(Quantity::Pressure, 98.0), 98_000.0);
        assert_eq!(
            absolute.parse_quantity(Quantity::Pressure, "-0.5 barg"),
            Some(48.0)
        );
        assert_eq!(
            gauge.parse_quantity(Quantity::Pressure, "48 kPa(a)"),
            Some(-0.5)
        );
        assert_eq!(
            gauge.parse_quantity(Quantity::PressureDrop, "0.5 barg"),
            None
        );
        assert_eq!(
            gauge.parse_quantity(Quantity::Temperature, "-10 C"),
            Some(-10.0)
        );
    }

    #[test]
    fn decimal_separator_parses_finite_numbers_and_localizes_exports() {
        let comma = DecimalPreference::Comma.resolve();
        let dot = DecimalPreference::Dot.resolve();
        assert_eq!(comma.parse(" −0,5e2 "), Some(-50.0));
        assert_eq!(dot.parse(" -0.5e2 "), Some(-50.0));
        for invalid in ["NaN", "inf", "1e999", "1.234,5", "1,234.5", "3 5"] {
            assert_eq!(comma.parse(invalid), None);
            assert_eq!(dot.parse(invalid), None);
        }
        assert_eq!(comma.parse("1.5"), None);
        assert_eq!(dot.parse("1,5"), None);
        assert_eq!(comma.format("1.25e-4".to_owned()), "1,25e-4");
        assert_eq!(comma.csv_separator(), ';');
        assert_eq!(dot.csv_separator(), ',');
    }

    #[test]
    fn result_precision_respects_decimal_comma_and_display_overrides() {
        for (figures, expected) in [(3, ["123", "1,23e-7"]), (8, ["123,45679", "1,2345679e-7"])] {
            let options = DisplayOptions::new(
                &BTreeMap::from([(Quantity::Pressure, UnitOverride::Kilopascal)]),
                101_325.0,
                DecimalPreference::Comma.resolve(),
                figures,
            );
            let units = UnitDisplay {
                options,
                ..UnitDisplay::default()
            };
            let shown = units.si_to_display(Quantity::Pressure, 123_456.789);
            let decimals = units.table_decimals([shown].into_iter());
            assert_eq!(units.table_value(shown, decimals), expected[0]);
            assert_eq!(units.table_value(1.23456789e-7, decimals), expected[1]);
        }
    }

    #[test]
    fn values_are_formatted_without_nan() {
        assert_eq!(format_value(f64::NAN), "—");
        assert_eq!(format_value(f64::INFINITY), "—");
        assert_eq!(format_value(0.0), "0");
        assert_eq!(format_value(-58.9655), "-58.9655");
        assert_eq!(format_value(15.0), "15.0000");
        assert_eq!(format_value(0.964993), "0.964993");
        assert_eq!(format_value(-555838.418), "-555838");
        assert_eq!(format_value(2.5e6), "2.5000e6");
        assert_eq!(format_value(1.2e-7), "1.2000e-7");
        assert_eq!(
            format_quantity(DisplayUnits::ProcessMetric, Quantity::Pressure, 1.5e6),
            "15.0000 bar(a)"
        );
    }

    #[test]
    fn round_off_residuals_are_shown_as_a_bound() {
        for v in [0.0, 1.8e-16, 9.9e-17, -2.9e-17, -1e-12, 1e-12] {
            assert_eq!(format_residual(v), "< 1e-12", "{v:e}");
        }
        assert_eq!(format_residual(3.4e-9), "3.4e-9");
        assert_eq!(format_residual(-2.5e-6), "-2.5e-6");
        assert_eq!(format_residual(f64::NAN), "—");
    }
}
