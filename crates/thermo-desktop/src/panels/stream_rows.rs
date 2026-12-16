use eframe::egui::{
    self, ComboBox, Context, Id, Key, Modifiers, Popup, PopupCloseBehavior, ScrollArea, Ui,
};
use serde::{Deserialize, Serialize};

use super::presentation::{StreamProperty, component_names};
use crate::component_display::{ComponentDisplay, species_label};
use crate::editor::Editor;

#[derive(Clone, Debug, Hash, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum StreamRowKey {
    From,
    To,
    Status,
    Property(StreamProperty),
    Fraction(String),
    LiquidPh,
    LiquidLoading,
    LiquidIonicStrength,
    SpeciesAmount(String),
    SpeciesMolality(String),
}

impl StreamRowKey {
    pub(super) fn label(&self) -> String {
        match self {
            Self::From => "From".into(),
            Self::To => "To".into(),
            Self::Status => "Status".into(),
            Self::Property(property) => property.table_label().into(),
            Self::Fraction(id) => format!("x {}", ComponentDisplay::new(id).name),
            Self::LiquidPh => "pH".into(),
            Self::LiquidLoading => "CO₂ loading".into(),
            Self::LiquidIonicStrength => "Ionic strength".into(),
            Self::SpeciesAmount(id) => format!("{} amount", species_label(id)),
            Self::SpeciesMolality(id) => format!("{} molality", species_label(id)),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct RowChoice {
    key: StreamRowKey,
    visible: bool,
}

/// Desktop preference. Existing project readers reject new display fields.
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct StreamTableRows(Vec<RowChoice>);

impl StreamTableRows {
    const STORAGE_KEY: &str = "stream_table_rows";

    pub(crate) fn load(storage: Option<&dyn eframe::Storage>) -> Self {
        storage
            .and_then(|storage| eframe::get_value(storage, Self::STORAGE_KEY))
            .unwrap_or_default()
    }

    pub(crate) fn save(&self, storage: &mut dyn eframe::Storage) {
        if !self.0.is_empty() {
            eframe::set_value(storage, Self::STORAGE_KEY, self);
        }
    }

    pub(super) fn visible<'a>(
        &'a self,
        components: &'a [String],
    ) -> impl Iterator<Item = StreamRowKey> + 'a {
        let defaults = Self::defaults(components);
        self.0
            .iter()
            .filter(move |choice| choice.visible && Self::includes(&choice.key, components))
            .map(|choice| choice.key.clone())
            .chain(defaults.filter(|key| !self.0.iter().any(|choice| choice.key == *key)))
    }

    fn includes(key: &StreamRowKey, components: &[String]) -> bool {
        match key {
            StreamRowKey::Fraction(name) => components.contains(name),
            _ => true,
        }
    }

    fn defaults(components: &[String]) -> impl Iterator<Item = StreamRowKey> + '_ {
        [StreamRowKey::From, StreamRowKey::To, StreamRowKey::Status]
            .into_iter()
            .chain(StreamProperty::TABLE.map(StreamRowKey::Property))
            .chain(components.iter().cloned().map(StreamRowKey::Fraction))
    }
}

pub(crate) fn open_stream_rows(ctx: &Context) {
    ctx.data_mut(|data| data.insert_temp(Id::unique("open_stream_rows"), true));
    ctx.request_repaint();
}

pub(super) fn rows_menu(ui: &mut Ui, ed: &mut Editor) {
    let open_request = Id::unique("open_stream_rows");
    let mut focus_first = !ui.is_sizing_pass()
        && ui
            .data_mut(|data| data.remove_temp::<bool>(open_request))
            .unwrap_or(false);
    let id = "stream_rows_menu";
    let trigger_id = crate::dropdown::trigger_id(ui, id);
    if focus_first {
        Popup::open_id(ui.ctx(), trigger_id.with("popup"));
    }
    let combo = ComboBox::from_id_salt(id)
        .selected_text("Rows")
        .width(52.0)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            let moved_id = trigger_id.with("moved_row");
            let moved = if ui.is_sizing_pass() {
                None
            } else {
                ui.data_mut(|data| data.remove_temp::<Option<Id>>(moved_id))
                    .flatten()
            };
            if ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape)) {
                focus_first = false;
                ui.close();
                ui.memory_mut(|mem| mem.request_focus(trigger_id));
                return;
            }
            let components = component_names(ed);
            let preferences = &mut ed.stream_table_rows;
            let rows = StreamTableRows::defaults(&components)
                .map(|key| (key, true))
                .chain(
                    StreamProperty::PARTICLE_MASS_ROWS
                        .map(|property| (StreamRowKey::Property(property), false)),
                );
            for (key, visible) in rows {
                if !preferences.0.iter().any(|choice| choice.key == key) {
                    preferences.0.push(RowChoice { key, visible });
                }
            }
            let positions = preferences
                .0
                .iter()
                .enumerate()
                .filter(|(_, row)| StreamTableRows::includes(&row.key, &components))
                .map(|(index, _)| index)
                .collect::<Vec<_>>();
            let mut swap = None;
            let popup_height = (ui.ctx().content_rect().height() * 0.6).min(280.0);
            ScrollArea::vertical()
                .max_height(popup_height)
                .show(ui, |ui| {
                    egui::Grid::new("stream_rows").show(ui, |ui| {
                        for (position, &index) in positions.iter().enumerate() {
                            let row = &mut preferences.0[index];
                            let label = row.key.label();
                            let checkbox_id = ui.make_persistent_id((&row.key, "visible"));
                            let checkbox = ui
                                .scope_builder(egui::UiBuilder::new().scope_id(checkbox_id), |ui| {
                                    ui.checkbox(&mut row.visible, &label)
                                })
                                .inner;
                            crate::dialog_focus::initial(ui, &checkbox, &mut focus_first);
                            if checkbox.gained_focus() {
                                checkbox.scroll_to_me(None);
                            }
                            for (button, direction, neighbor) in [
                                ("Up", "up", position.checked_sub(1)),
                                ("Down", "down", Some(position + 1)),
                            ] {
                                let neighbor =
                                    neighbor.and_then(|position| positions.get(position));
                                let button_id = ui.make_persistent_id((&row.key, direction));
                                let response = ui
                                    .scope_builder(
                                        egui::UiBuilder::new().scope_id(button_id),
                                        |ui| {
                                            ui.add_enabled(
                                                neighbor.is_some(),
                                                egui::Button::new(button),
                                            )
                                            .accessible_name(format!("Move {label} {direction}"))
                                        },
                                    )
                                    .inner;
                                if moved == Some(response.id) {
                                    let target = if neighbor.is_some() {
                                        &response
                                    } else {
                                        &checkbox
                                    };
                                    target.request_focus();
                                    target.scroll_to_me(None);
                                } else if response.gained_focus() {
                                    response.scroll_to_me(None);
                                }
                                if response.clicked() {
                                    swap = neighbor.map(|other| (index, *other, response.id));
                                }
                            }
                            ui.end_row();
                        }
                    });
                });
            if let Some((index, neighbor, button)) = swap {
                preferences.0.swap(index, neighbor);
                ui.data_mut(|data| data.insert_temp(moved_id, Some(button)));
                ui.request_repaint();
            }
        });
    if focus_first {
        ui.data_mut(|data| data.insert_temp(open_request, true));
    }
    let trigger = combo.response.accessible_name("Rows");
    ui.ctx().accesskit_node_builder(trigger.id, |node| {
        node.set_has_popup(egui::accesskit::HasPopup::Listbox);
        node.set_expanded(combo.inner.is_some());
    });
}

#[cfg(test)]
mod tests {
    use flowsheet_core::{PortRef, PressureSpec, UnitKind, UnitSpec};

    use super::*;
    use crate::panels::stream_table_export;
    use crate::units::{DecimalPreference, DisplayUnits};

    #[test]
    fn csv_preserves_validity_precision_and_visible_order_with_status_hidden() {
        let mut ed = Editor::default();
        ed.load_demonstration();
        ed.units = DisplayUnits::Si;
        ed.display_options.decimal = DecimalPreference::Comma.resolve();
        ed.start_solve(None);
        ed.wait_for_solve();
        let valve = ed
            .fs
            .units()
            .find(|unit| unit.kind == UnitKind::Valve)
            .unwrap()
            .id;
        ed.fs.set_spec(
            valve,
            UnitSpec::Valve {
                pressure: PressureSpec::OutletPressure(Some(2.0e6)),
            },
        );
        let feed = ed.fs.add_unit(UnitKind::Feed);
        let product = ed.fs.add_unit(UnitKind::Product);
        let unsolved = ed
            .fs
            .connect(PortRef::new(feed, 0), PortRef::new(product, 0))
            .unwrap();
        ed.fs.rename_stream(unsolved, "Unsolved");
        let mut values = ed.results.as_mut().unwrap().streams.values_mut();
        values.next().unwrap().state.as_mut().unwrap().temperature_k = 321.123_456_789_012_3;
        ed.stream_table_rows = StreamTableRows(vec![
            RowChoice {
                key: StreamRowKey::Status,
                visible: false,
            },
            RowChoice {
                key: StreamRowKey::Property(StreamProperty::Pressure),
                visible: true,
            },
            RowChoice {
                key: StreamRowKey::Property(StreamProperty::Temperature),
                visible: true,
            },
            RowChoice {
                key: StreamRowKey::Property(StreamProperty::FreeCarrierMassFlow),
                visible: true,
            },
        ]);
        let separator = ed.display().decimal().csv_separator();
        assert_eq!(separator, ';');
        let csv = stream_table_export(&mut ed, separator, false);
        let rows: Vec<_> = csv
            .strip_prefix('\u{feff}')
            .unwrap()
            .lines()
            .map(|line| line.split(separator).collect::<Vec<_>>())
            .collect();
        assert_eq!(
            rows[0],
            [
                "Quantity",
                "Units",
                "A",
                "B",
                "mix",
                "cool",
                "S5 · expand",
                "S6 · separator_vapor",
                "S7 · separator_liquid",
                "S8 · Unsolved"
            ]
        );
        assert_eq!(
            rows[1],
            [
                "Status",
                "",
                "Solved",
                "Solved",
                "Solved",
                "Solved",
                "Stale (recalculate)",
                "Stale (recalculate)",
                "Stale (recalculate)",
                "Unavailable"
            ]
        );
        assert_eq!(rows[2][0], "Pressure");
        assert_eq!(rows[3][0], "Temperature");
        assert_eq!(rows[3][2], "321,1234567890123");
        assert!(rows[3][6].replace(',', ".").parse::<f64>().is_ok());
        assert_eq!(rows[3][9], "");
        assert_eq!(&rows[4][..2], &["Free-carrier mass flow", "kg/s"]);
        assert!(rows[4][6].replace(',', ".").parse::<f64>().is_ok());
        assert_eq!(rows[4][9], "");
    }
}
