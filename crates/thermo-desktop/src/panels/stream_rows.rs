use eframe::egui::{self, ComboBox, PopupCloseBehavior, ScrollArea, Ui};
use serde::{Deserialize, Serialize};

use super::presentation::{StreamProperty, component_names};
use crate::editor::Editor;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum StreamRowKey {
    From,
    To,
    Status,
    Property(StreamProperty),
    Fraction(String),
}

impl StreamRowKey {
    pub(super) fn label(&self) -> String {
        match self {
            Self::From => "From".into(),
            Self::To => "To".into(),
            Self::Status => "Status".into(),
            Self::Property(property) => property.label().into(),
            Self::Fraction(name) => format!("x {name}"),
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

pub(super) fn rows_menu(ui: &mut Ui, ed: &mut Editor) {
    ComboBox::from_id_salt("stream_rows_menu")
        .selected_text("Rows")
        .width(52.0)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            let components = component_names(ed);
            let preferences = &mut ed.stream_table_rows;
            for key in StreamTableRows::defaults(&components) {
                if !preferences.0.iter().any(|choice| choice.key == key) {
                    preferences.0.push(RowChoice { key, visible: true });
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
                            ui.checkbox(&mut row.visible, &label);
                            for (button, direction, neighbor) in [
                                ("Up", "up", position.checked_sub(1)),
                                ("Down", "down", Some(position + 1)),
                            ] {
                                let neighbor =
                                    neighbor.and_then(|position| positions.get(position));
                                if ui
                                    .add_enabled(neighbor.is_some(), egui::Button::new(button))
                                    .accessible_name(format!("Move {label} {direction}"))
                                    .clicked()
                                {
                                    swap = neighbor.map(|other| (index, *other));
                                }
                            }
                            ui.end_row();
                        }
                    });
                });
            if let Some((index, neighbor)) = swap {
                preferences.0.swap(index, neighbor);
            }
        })
        .response
        .accessible_name("Rows");
}
