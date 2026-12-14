//! Canvas overlays for stream results and directly specified inputs.

use std::collections::{HashMap, HashSet};

use eframe::egui::{
    self, Align2, Color32, FontId, Painter, Pos2, Rect, Sense, Stroke, StrokeKind, TextStyle, Ui,
    vec2,
};
use engineering_desktop_style::theme::ValueRole;
use flowsheet_core::{
    DefaultSpecField, EnergySourceDuty, ExchangerSpec, MixerPressure, PressureRise, PressureSpec,
    SeparatorThermal, StreamId, ThermalSpec, Unit, UnitId, UnitSpec,
};
use flowsheet_project::StateResult;

use crate::canvas::stream_tag_name;
use crate::editor::{Editor, ItemStatus, Selection};
use crate::panels::status_style;
use crate::symbols::Theme;
use crate::units::{Quantity, UnitDisplay, format_quantity};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum StreamOverlay {
    #[default]
    Drafting,
    Temperature,
    Pressure,
    Phase,
}

impl StreamOverlay {
    pub(crate) const ALL: [Self; 4] = [
        Self::Drafting,
        Self::Temperature,
        Self::Phase,
        Self::Pressure,
    ];

    pub(crate) fn menu_label(self) -> &'static str {
        match self {
            Self::Drafting => "Drafting view",
            Self::Temperature => "Temperature overlay",
            Self::Phase => "Phase overlay",
            Self::Pressure => "Pressure overlay",
        }
    }

    pub(crate) fn data(self, ed: &mut Editor, show_specified: bool) -> Option<OverlayData> {
        let specified = show_specified.then(|| {
            ed.fs
                .units()
                .filter(|unit| has_specified_inputs(ed, unit))
                .map(|unit| unit.id)
                .collect()
        });
        if self == Self::Drafting {
            return specified.map(|specified| OverlayData {
                mode: self,
                readings: HashMap::new(),
                range: None,
                solve_failed: false,
                specified: Some(specified),
            });
        }
        let fps = ed.fingerprints();
        let solve_failed = ed
            .failure
            .as_ref()
            .is_some_and(|f| f.inputs == fps.combined());
        let mut range: Option<ScalarRange> = None;
        let readings = ed
            .fs
            .material_streams()
            .map(|stream| {
                let id = stream.id;
                let result = ed.stream_presentation(id, &fps);
                let reading = match result.status {
                    Some(status @ (ItemStatus::Solved | ItemStatus::Warning)) => {
                        let value = result
                            .material
                            .and_then(|r| r.state.as_ref())
                            .and_then(|s| self.value(s));
                        Reading::Current(value, status)
                    }
                    Some(ItemStatus::Failed) => Reading::Missing(Marker::Failed),
                    Some(ItemStatus::Stale) => Reading::Missing(Marker::Stale),
                    _ => Reading::Missing(Marker::Unavailable),
                };
                if let Reading::Current(Some(Value::Scalar(_, value)), _) = reading {
                    let range = range.get_or_insert(ScalarRange {
                        low: value,
                        high: value,
                    });
                    range.low = range.low.min(value);
                    range.high = range.high.max(value);
                }
                (id, reading)
            })
            .collect();
        Some(OverlayData {
            mode: self,
            readings,
            range,
            solve_failed,
            specified,
        })
    }

    fn value(self, state: &StateResult) -> Option<Value> {
        match self {
            Self::Drafting => None,
            Self::Temperature => scalar_value(Quantity::Temperature, state.temperature_k),
            Self::Pressure => scalar_value(Quantity::Pressure, state.pressure_pa),
            Self::Phase => {
                StreamPhase::of(state.phases.iter().map(|p| (p.label.as_str(), p.fraction)))
                    .map(Value::Phase)
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StreamPhase {
    Vapor,
    Liquid,
    Mixed,
    Supercritical,
}

impl StreamPhase {
    const ALL: [Self; 4] = [Self::Vapor, Self::Liquid, Self::Mixed, Self::Supercritical];

    fn of<'a>(phases: impl IntoIterator<Item = (&'a str, f64)>) -> Option<Self> {
        let mut phase = None;
        for (label, fraction) in phases {
            if !fraction.is_finite() || fraction < 0.0 {
                return None;
            }
            if fraction == 0.0 {
                continue;
            }
            // These are the persisted PhaseResult labels. The list can contain
            // multiple liquid phases. Bulk vapor fraction cannot identify them.
            let next = match label {
                "vapor" => Self::Vapor,
                "liquid" => Self::Liquid,
                "supercritical" => Self::Supercritical,
                _ => return None,
            };
            phase = Some(match phase {
                None => next,
                Some(Self::Supercritical) => return None,
                Some(_) if next == Self::Supercritical => return None,
                Some(_) => Self::Mixed,
            });
        }
        phase
    }

    fn label(self) -> &'static str {
        match self {
            Self::Vapor => "Vapor",
            Self::Liquid => "Liquid",
            Self::Mixed => "Mixed phase",
            Self::Supercritical => "Supercritical",
        }
    }

    fn glyph(self) -> &'static str {
        match self {
            Self::Vapor => "V",
            Self::Liquid => "L",
            Self::Mixed => "M",
            Self::Supercritical => "SC",
        }
    }

    fn color(self, theme: &Theme) -> Color32 {
        theme.phase_ink[self as usize]
    }
}

#[derive(Clone, Copy)]
enum Value {
    Scalar(Quantity, f64),
    Phase(StreamPhase),
}

#[derive(Clone, Copy)]
enum Reading {
    Current(Option<Value>, ItemStatus),
    Missing(Marker),
}

impl Reading {
    fn marker(self) -> Option<Marker> {
        match self {
            Self::Current(Some(Value::Scalar(_, _)), _) => None,
            Self::Current(Some(Value::Phase(phase)), _) => Some(Marker::Phase(phase)),
            Self::Current(None, _) => Some(Marker::Unavailable),
            Self::Missing(marker) => Some(marker),
        }
    }

    fn description(self, units: UnitDisplay, theme: &Theme) -> String {
        match self {
            Self::Current(value, status) => {
                let value = match value {
                    Some(Value::Scalar(quantity, value)) => format_quantity(units, quantity, value),
                    Some(Value::Phase(phase)) => phase.label().into(),
                    None => Marker::Unavailable.style(theme).1.into(),
                };
                let (_, label, _) = status_style(status, theme);
                format!("{value} · {label}")
            }
            Self::Missing(marker) => marker.style(theme).1.into(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Marker {
    Phase(StreamPhase),
    Stale,
    Failed,
    Unavailable,
}

impl Marker {
    pub(crate) fn style(self, theme: &Theme) -> (&'static str, &'static str, Color32) {
        match self {
            Self::Phase(phase) => (phase.glyph(), phase.label(), phase.color(theme)),
            Self::Stale => status_style(ItemStatus::Stale, theme),
            Self::Failed => status_style(ItemStatus::Failed, theme),
            Self::Unavailable => ("?", "Unavailable", theme.stale),
        }
    }

    pub(crate) fn half_size(self) -> egui::Vec2 {
        vec2(
            if self == Self::Phase(StreamPhase::Supercritical) {
                9.0
            } else {
                7.0
            },
            7.0,
        )
    }

    pub(crate) fn draw(self, painter: &Painter, center: Pos2, theme: &Theme) {
        let (glyph, _, color) = self.style(theme);
        painter.rect(
            Rect::from_center_size(center, self.half_size() * 2.0),
            3.0,
            theme.background,
            Stroke::new(1.0, color),
            egui::StrokeKind::Inside,
        );
        painter.text(
            center,
            Align2::CENTER_CENTER,
            glyph,
            FontId::monospace(10.0),
            color,
        );
    }
}

#[derive(Clone, Copy)]
struct ScalarRange {
    low: f64,
    high: f64,
}

impl ScalarRange {
    fn position(self, value: f64) -> f32 {
        if self.low == self.high {
            0.5
        } else {
            ((value - self.low) / (self.high - self.low)) as f32
        }
    }
}

fn scalar_value(quantity: Quantity, value: f64) -> Option<Value> {
    (value.is_finite() && value > 0.0).then_some(Value::Scalar(quantity, value))
}

fn scalar_color([low, high]: [Color32; 2], fraction: f32) -> Color32 {
    low.lerp_to_gamma(high, fraction)
}

pub(crate) struct OverlayData {
    mode: StreamOverlay,
    readings: HashMap<StreamId, Reading>,
    range: Option<ScalarRange>,
    solve_failed: bool,
    specified: Option<HashSet<UnitId>>,
}

fn has_specified_inputs(ed: &Editor, unit: &Unit) -> bool {
    let has_specified_composition = || {
        !unit
            .default_spec_fields
            .contains(&DefaultSpecField::FeedComposition)
            && ed.feeds.get(&unit.id).is_some_and(|z| !z.is_empty())
    };
    unit.has_specified_seeded_field()
        || match &unit.spec {
            UnitSpec::Feed {
                temperature_k,
                pressure_pa,
                molar_flow_mol_s,
            } => {
                temperature_k.is_some()
                    || pressure_pa.is_some()
                    || molar_flow_mol_s.is_some()
                    || has_specified_composition()
            }
            UnitSpec::ParticleFeed(feed) => {
                feed.carrier_temperature_k.is_some()
                    || feed.pressure_pa.is_some()
                    || feed.carrier_molar_flow_mol_s != 0.0
                    || !feed.populations.is_empty()
                    || has_specified_composition()
            }
            UnitSpec::EnergySource { duty } => matches!(duty, EnergySourceDuty::Specified(Some(_))),
            UnitSpec::Mixer { outlet_pressure } => {
                matches!(outlet_pressure, MixerPressure::Specified(Some(_)))
            }
            UnitSpec::HeatExchange { thermal, .. } => matches!(
                thermal,
                ThermalSpec::OutletTemperature(Some(_)) | ThermalSpec::Duty(Some(_))
            ),
            UnitSpec::Valve { pressure } => specified_pressure(*pressure),
            UnitSpec::Separator {
                thermal, sizing, ..
            } => specified_thermal(*thermal) || sizing.is_some(),
            UnitSpec::Splitter { fraction_to_first } => fraction_to_first.is_some(),
            UnitSpec::HeatExchanger {
                thermal, sizing, ..
            } => {
                matches!(
                    thermal,
                    ExchangerSpec::HotOutletTemperature(Some(_))
                        | ExchangerSpec::ColdOutletTemperature(Some(_))
                        | ExchangerSpec::Duty(Some(_))
                        | ExchangerSpec::HotEndApproach(Some(_))
                        | ExchangerSpec::ColdEndApproach(Some(_))
                ) || sizing.is_some()
            }
            UnitSpec::Pressurize { pressure, .. } => matches!(
                pressure,
                PressureRise::OutletPressure(Some(_)) | PressureRise::PressureIncrease(Some(_))
            ),
            UnitSpec::Expand {
                pressure, sizing, ..
            } => specified_pressure(*pressure) || sizing.is_some(),
            // Group-specific forms also store choices and collections that
            // have no per-field provenance. Compare them with their seeds.
            UnitSpec::Rotating(_)
            | UnitSpec::HeatTransport(_)
            | UnitSpec::SimpleLogical(_)
            | UnitSpec::Columns(_)
            | UnitSpec::Multiphase(_)
            | UnitSpec::Solids(_)
            | UnitSpec::ConversionReactor { .. }
            | UnitSpec::YieldReactor { .. }
            | UnitSpec::EquilibriumReactor { .. }
            | UnitSpec::GibbsReactor { .. }
            | UnitSpec::Cstr { .. }
            | UnitSpec::PlugFlow { .. }
            | UnitSpec::Batch { .. } => unit.spec != unit.kind.default_spec(),
            UnitSpec::Product | UnitSpec::EnergySink => false,
        }
}

fn specified_pressure(pressure: PressureSpec) -> bool {
    matches!(
        pressure,
        PressureSpec::OutletPressure(Some(_)) | PressureSpec::PressureDrop(Some(_))
    )
}

fn specified_thermal(thermal: SeparatorThermal) -> bool {
    matches!(
        thermal,
        SeparatorThermal::OutletTemperature(Some(_)) | SeparatorThermal::Duty(Some(_))
    )
}

pub(crate) const SPECIFIED_READOUT: &str = "Has specified inputs";

impl OverlayData {
    pub(crate) fn has_specified_inputs(&self, item: Selection) -> bool {
        if let Selection::Unit(id) = item {
            self.specified
                .as_ref()
                .is_some_and(|units| units.contains(&id))
        } else {
            false
        }
    }

    pub(crate) fn reading_label(
        &self,
        tag: &str,
        id: StreamId,
        units: UnitDisplay,
        theme: &Theme,
    ) -> Option<String> {
        let quantity = match self.mode {
            StreamOverlay::Temperature => "Temperature",
            StreamOverlay::Pressure => "Pressure",
            StreamOverlay::Phase => "Phase",
            StreamOverlay::Drafting => return None,
        };
        let reading = self.description(id, units, theme)?;
        Some(format!("{tag}. {quantity}. {reading}"))
    }

    pub(crate) fn route_ink(&self, id: StreamId, theme: &Theme) -> Option<Color32> {
        match self.readings.get(&id)? {
            Reading::Current(Some(Value::Scalar(quantity, value)), _) => {
                let ink = match quantity {
                    Quantity::Temperature => theme.temperature_ink,
                    Quantity::Pressure => theme.pressure_ink,
                    _ => return None,
                };
                self.range
                    .map(|range| scalar_color(ink, range.position(*value)))
            }
            Reading::Current(Some(Value::Phase(phase)), _) => Some(phase.color(theme)),
            Reading::Current(None, _) | Reading::Missing(_) => None,
        }
    }

    pub(crate) fn marker(&self, id: StreamId) -> Option<Marker> {
        self.readings.get(&id)?.marker()
    }

    pub(crate) fn description(
        &self,
        id: StreamId,
        units: UnitDisplay,
        theme: &Theme,
    ) -> Option<String> {
        Some(self.readings.get(&id)?.description(units, theme))
    }

    /// Returns true when the user asks to close the overlay.
    pub(crate) fn legend(&self, ui: &mut Ui, ed: &Editor, dialog_open: bool) -> bool {
        let theme = Theme::for_ui(ui);
        let reset = ui
            .horizontal_wrapped(|ui| {
                let reset = self.mode != StreamOverlay::Drafting
                    && ui
                        .add_enabled(!dialog_open, egui::Button::new("Drafting view"))
                        .clicked();
                if self.mode != StreamOverlay::Drafting {
                    ui.strong(self.mode.menu_label())
                        .on_hover_text("Focus the canvas and press Tab to read each stream.");
                }
                match self.mode {
                    StreamOverlay::Phase => {
                        for phase in StreamPhase::ALL {
                            legend_marker(ui, Marker::Phase(phase), &theme);
                        }
                    }
                    StreamOverlay::Temperature => self.scalar_key(
                        ui,
                        ed.display(),
                        Quantity::Temperature,
                        "temperatures",
                        theme.temperature_ink,
                    ),
                    StreamOverlay::Pressure => self.scalar_key(
                        ui,
                        ed.display(),
                        Quantity::Pressure,
                        "pressures",
                        theme.pressure_ink,
                    ),
                    StreamOverlay::Drafting => {}
                }
                for marker in [Marker::Stale, Marker::Failed, Marker::Unavailable] {
                    if self.readings.values().any(|r| r.marker() == Some(marker)) {
                        legend_marker(ui, marker, &theme);
                    }
                }
                if self.specified.is_some() {
                    let label = "Outline marks feeds and units with specified inputs";
                    inline_group(ui, 18.0, &[label], |ui| {
                        let (rect, _) = ui.allocate_exact_size(vec2(18.0, 12.0), Sense::hover());
                        ui.painter().rect_stroke(
                            rect,
                            2,
                            Stroke::new(1.5, theme.value_colors(ValueRole::Specified).border),
                            StrokeKind::Inside,
                        );
                        ui.label(label);
                    });
                }
                if let Some(Selection::Stream(id)) = ed.selection
                    && let Some(stream) = ed.fs.stream(id)
                    && let Some(description) = self.description(id, ed.display(), &theme)
                {
                    let tag = stream_tag_name(&ed.fs, stream);
                    ui.separator();
                    ui.label(format!("{tag} · {description}"));
                }
                reset
            })
            .inner;
        if self.solve_failed {
            let (glyph, _, color) = status_style(ItemStatus::Failed, &theme);
            ui.colored_label(
                color,
                format!("{glyph} Latest flowsheet solve failed. See Messages."),
            );
        }
        reset
    }

    fn scalar_key(
        &self,
        ui: &mut Ui,
        units: UnitDisplay,
        quantity: Quantity,
        quantity_plural: &str,
        ink: [Color32; 2],
    ) {
        match self.range {
            None => {
                ui.label(format!(
                    "No current {quantity_plural} ({})",
                    units.symbol(quantity)
                ));
            }
            Some(range) if range.low == range.high => {
                let label = format!(
                    "All current streams at {}",
                    format_quantity(units, quantity, range.low)
                );
                inline_group(ui, 16.0, &[&label], |ui| {
                    scalar_swatch(ui, ink, false);
                    ui.label(&label);
                });
            }
            Some(range) => {
                let low = format_quantity(units, quantity, range.low);
                let high = format_quantity(units, quantity, range.high);
                inline_group(ui, 60.0, &[&low, &high], |ui| {
                    ui.label(&low);
                    scalar_swatch(ui, ink, true);
                    ui.label(&high);
                });
            }
        }
    }
}

fn legend_marker(ui: &mut Ui, marker: Marker, theme: &Theme) {
    let size = marker.half_size() * 2.0;
    let label = marker.style(theme).1;
    inline_group(ui, size.x, &[label], |ui| {
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        marker.draw(ui.painter(), rect.center(), theme);
        ui.label(label);
    });
}

/// Reserve the whole legend entry so the wrapping row moves its swatch and
/// text together, including when both side panels are open.
fn inline_group(ui: &mut Ui, swatch_width: f32, labels: &[&str], contents: impl FnOnce(&mut Ui)) {
    let font = TextStyle::Body.resolve(ui.style());
    let text_width: f32 = ui.fonts_mut(|fonts| {
        labels
            .iter()
            .map(|label| {
                fonts
                    .layout_no_wrap((*label).into(), font.clone(), Color32::PLACEHOLDER)
                    .size()
                    .x
                    .ceil()
            })
            .sum()
    });
    let spacing = ui.spacing();
    let width = swatch_width + text_width + spacing.item_spacing.x * labels.len() as f32;
    ui.allocate_ui_with_layout(
        vec2(width, spacing.interact_size.y),
        egui::Layout::left_to_right(egui::Align::Center),
        contents,
    );
}

fn scalar_swatch(ui: &mut Ui, ink: [Color32; 2], gradient: bool) {
    let (n, width) = if gradient { (24, 60.0) } else { (1, 16.0) };
    let (rect, _) = ui.allocate_exact_size(vec2(width, 10.0), Sense::hover());
    for i in 0..n {
        let x = |i| rect.left() + width * i as f32 / n as f32;
        let fraction = if gradient {
            i as f32 / (n - 1) as f32
        } else {
            0.5
        };
        ui.painter().rect_filled(
            Rect::from_x_y_ranges(x(i)..=x(i + 1), rect.y_range()),
            0.0,
            scalar_color(ink, fraction),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flowsheet_core::{PortRef, UnitKind};

    #[test]
    fn specified_overlay_tracks_user_inputs_and_ignores_seeded_values() {
        let mut ed = Editor::default();
        let feed = ed.fs.add_unit(UnitKind::Feed);
        let product = ed.fs.add_unit(UnitKind::Product);
        let stream = ed
            .fs
            .connect(PortRef::new(feed, 0), PortRef::new(product, 0))
            .unwrap();
        let source = ed.fs.add_unit(UnitKind::EnergySource);
        let separator = ed.fs.add_unit(UnitKind::Separator);
        ed.fs.record_seeded_spec_fields(separator);
        let marked = |ed: &mut Editor, item| {
            StreamOverlay::Drafting
                .data(ed, true)
                .unwrap()
                .has_specified_inputs(item)
        };
        assert!(!marked(&mut ed, Selection::Unit(feed)));
        assert!(!marked(&mut ed, Selection::Stream(stream)));
        assert!(!marked(&mut ed, Selection::Unit(source)));
        assert!(!marked(&mut ed, Selection::Unit(separator)));

        ed.feeds.insert(feed, vec![1.0]);
        ed.fs
            .set_default_spec_fields(feed, &[DefaultSpecField::FeedComposition]);
        assert!(!marked(&mut ed, Selection::Unit(feed)));
        ed.fs.set_default_spec_fields(feed, &[]);
        ed.fs.set_spec(
            source,
            UnitSpec::EnergySource {
                duty: EnergySourceDuty::Specified(Some(0.0)),
            },
        );
        assert!(marked(&mut ed, Selection::Unit(feed)));
        assert!(!marked(&mut ed, Selection::Stream(stream)));
        assert!(marked(&mut ed, Selection::Unit(source)));
        assert!(!marked(&mut ed, Selection::Unit(product)));
        ed.feeds.remove(&feed);
        assert!(!marked(&mut ed, Selection::Unit(feed)));

        for (temperature, expected) in [(None, false), (Some(300.0), true), (None, false)] {
            ed.fs.set_spec(
                separator,
                UnitSpec::Separator {
                    thermal: SeparatorThermal::OutletTemperature(temperature),
                    pressure_drop_pa: 0.0,
                    sizing: None,
                },
            );
            assert_eq!(marked(&mut ed, Selection::Unit(separator)), expected);
        }
        ed.fs.set_default_spec_fields(separator, &[]);
        assert!(marked(&mut ed, Selection::Unit(separator)));
    }

    #[test]
    fn phase_uses_reported_nonzero_phases() {
        use StreamPhase::*;

        assert_eq!(
            StreamPhase::of([("vapor", 1.0), ("liquid", 0.0)]),
            Some(Vapor)
        );
        assert_eq!(StreamPhase::of([("liquid", 1.0)]), Some(Liquid));
        assert_eq!(
            StreamPhase::of([("supercritical", 1.0)]),
            Some(Supercritical)
        );
        assert_eq!(
            StreamPhase::of([("vapor", 0.9), ("liquid", 0.1)]),
            Some(Mixed)
        );
        assert_eq!(
            StreamPhase::of([("liquid", 0.8), ("liquid", 0.2)]),
            Some(Mixed)
        );
        assert_eq!(StreamPhase::of([]), None);
        assert_eq!(StreamPhase::of([("solid", 1.0)]), None);
        assert_eq!(StreamPhase::of([("liquid", 0.5), ("unknown", 0.5)]), None);
        assert_eq!(StreamPhase::of([("vapor", f64::NAN)]), None);
    }

    #[test]
    fn temperature_range_uses_only_current_finite_states() {
        let mut ed = Editor::default();
        ed.load_demonstration();
        let data = StreamOverlay::Temperature.data(&mut ed, false).unwrap();
        assert!(data.range.is_none());
        ed.start_solve(None);
        ed.wait_for_solve();
        for result in ed.results.as_mut().unwrap().streams.values_mut() {
            result.state.as_mut().unwrap().temperature_k = 330.0;
        }
        let results = &mut ed.results.as_mut().unwrap().streams;
        results.get_mut(&StreamId(2)).unwrap().state = None;
        results
            .get_mut(&StreamId(3))
            .unwrap()
            .state
            .as_mut()
            .unwrap()
            .temperature_k = f64::NAN;
        let data = StreamOverlay::Temperature.data(&mut ed, false).unwrap();
        let range = data.range.unwrap();
        assert_eq!(
            (range.low, range.high, range.position(330.0)),
            (330.0, 330.0, 0.5)
        );
        assert!(data.marker(StreamId(1)).is_none());
        for id in [StreamId(2), StreamId(3)] {
            assert!(data.marker(id) == Some(Marker::Unavailable));
        }
        assert_eq!(
            format_quantity(
                crate::units::DisplayUnits::Si,
                Quantity::Temperature,
                range.low
            ),
            "330.000 K"
        );
        assert_eq!(
            format_quantity(
                crate::units::DisplayUnits::ProcessMetric,
                Quantity::Temperature,
                range.low
            ),
            "56.8500 °C"
        );
    }
}
