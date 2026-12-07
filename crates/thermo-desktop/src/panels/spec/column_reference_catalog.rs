//! Machine-local packing, tray and method references.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use eframe::egui::{self, Ui};
use serde::Deserialize;
use serde_json::Value;

const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_ENTRIES: usize = 10_000;

#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Packing,
    Tray,
    Method,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    id: String,
    kind: Kind,
    name: String,
    #[serde(default)]
    data: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Catalog {
    version: u16,
    entries: Vec<Entry>,
}

fn decode(bytes: &[u8]) -> Result<Vec<Entry>, String> {
    let catalog: Catalog = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    if catalog.version != 1 {
        return Err(format!("Unsupported catalog version {}.", catalog.version));
    }
    if !(1..=MAX_ENTRIES).contains(&catalog.entries.len()) {
        return Err(format!("Catalog must contain 1 to {MAX_ENTRIES} entries."));
    }
    let mut ids = BTreeSet::new();
    for entry in &catalog.entries {
        if entry.id.trim().is_empty()
            || entry.name.trim().is_empty()
            || !ids.insert(entry.id.as_str())
        {
            return Err("Each entry needs a unique ID and a name.".into());
        }
    }
    Ok(catalog.entries)
}

fn load(path: &Path) -> Result<Vec<Entry>, String> {
    let file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err("Catalog is larger than 4 MiB.".into());
    }
    decode(&bytes)
}

#[derive(Clone)]
struct Browser {
    filter: Kind,
    search: String,
    selected: Option<usize>,
    error: Option<String>,
    entering: bool,
}

impl Browser {
    fn new(filter: Kind) -> Self {
        Self {
            filter,
            search: String::new(),
            selected: None,
            error: None,
            entering: true,
        }
    }
}

pub(super) fn browse(ui: &mut Ui, trayed: bool, open: bool) {
    let id = ui.make_persistent_id("local column reference browser");
    let catalog_id = egui::Id::unique("machine local column reference data");
    let mut browser = ui.data_mut(|data| data.get_temp::<Browser>(id));

    ui.label("Internals references");
    use crate::app::commands::{ColumnCatalogAction, CommandId};
    let command = CommandId::ColumnCatalog(ColumnCatalogAction::Local).command();
    let opener = command.button(ui, command.label, None);
    if open || opener.clicked() {
        browser = Some(Browser::new(if trayed {
            Kind::Tray
        } else {
            Kind::Packing
        }));
    }
    ui.end_row();

    if let Some(state) = &mut browser {
        let dialog = crate::dialog_focus::modal(ui.ctx(), id, "Local internals catalog", |ui| {
            ui.set_min_width(440.0);
            ui.heading("Local internals catalog");
            let mut catalog = ui.data_mut(|data| data.get_temp::<Arc<Vec<Entry>>>(catalog_id));
            let load_button = ui.button("Load catalog JSON");
            crate::dialog_focus::initial(ui, &load_button, &mut state.entering);
            if load_button.clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("JSON", &["json"])
                    .pick_file()
            {
                match load(&path) {
                    Ok(entries) => {
                        let entries = Arc::new(entries);
                        ui.data_mut(|data| data.insert_temp(catalog_id, entries.clone()));
                        catalog = Some(entries);
                        state.selected = None;
                        state.error = None;
                    }
                    Err(error) => state.error = Some(error),
                }
            }
            if let Some(error) = &state.error {
                ui.label(error);
            }
            if let Some(catalog) = catalog {
                entries_view(ui, state, &catalog);
                ui.weak(
                    "Local reference data. Loaded entries cannot change the active calculation.",
                );
            }
            let close = ui.button("Close");
            crate::dialog_focus::tab_edges(ui, &load_button, &close);
            close.clicked()
        });
        if dialog.inner || dialog.should_close() {
            browser = None;
            crate::dialog_focus::restore(ui.ctx(), Some(opener.id));
        }
    }
    ui.data_mut(|data| {
        if let Some(browser) = browser {
            data.insert_temp(id, browser);
        } else {
            data.remove::<Browser>(id);
        }
    });
}

fn entries_view(ui: &mut Ui, state: &mut Browser, entries: &[Entry]) {
    ui.horizontal(|ui| {
        ui.selectable_value(&mut state.filter, Kind::Packing, "Packings");
        ui.selectable_value(&mut state.filter, Kind::Tray, "Trays");
        ui.selectable_value(&mut state.filter, Kind::Method, "Methods");
    });
    let label = ui.label("Filter by name or ID");
    ui.text_edit_singleline(&mut state.search)
        .labelled_by(label.id);
    let query = state.search.trim().to_lowercase();
    let matching = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            entry.kind == state.filter
                && (query.is_empty()
                    || entry.name.to_lowercase().contains(&query)
                    || entry.id.to_lowercase().contains(&query))
        })
        .collect::<Vec<_>>();
    if !matching
        .iter()
        .any(|(index, _)| Some(*index) == state.selected)
    {
        state.selected = matching.first().map(|(index, _)| *index);
    }
    ui.label(format!("{} matching entries", matching.len()));
    let row_height = ui.spacing().interact_size.y;
    egui::ScrollArea::vertical()
        .id_salt("local catalog list")
        .max_height(180.0)
        .show_rows(ui, row_height, matching.len(), |ui, rows| {
            for &(index, entry) in &matching[rows] {
                if ui
                    .selectable_label(state.selected == Some(index), &entry.name)
                    .clicked()
                {
                    state.selected = Some(index);
                }
            }
        });
    if let Some(entry) = state.selected.map(|index| &entries[index]) {
        ui.separator();
        ui.label(&entry.id);
        egui::ScrollArea::vertical()
            .id_salt("local catalog values")
            .max_height(130.0)
            .show(ui, |ui| {
                if entry.data.is_empty() {
                    ui.label("This reference has no numeric data.");
                }
                for (key, value) in &entry.data {
                    ui.horizontal_wrapped(|ui| {
                        ui.strong(key);
                        ui.monospace(value.to_string());
                    });
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_local_packing_tray_and_method_references() {
        let catalog = br#"{"version":1,"entries":[
          {"id":"p1","kind":"packing","name":"Example packing","data":{"area_m2_m3":205}},
          {"id":"t1","kind":"tray","name":"Example tray"},
          {"id":"m1","kind":"method","name":"Example method"}
        ]}"#;
        let entries = decode(catalog).unwrap();
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].data["area_m2_m3"], 205);
        assert!(entries[1].kind == Kind::Tray && entries[2].kind == Kind::Method);
        assert!(decode(br#"{"version":2,"entries":[]}"#).is_err());
        assert!(
            decode(
                br#"{"version":1,"entries":[
          {"id":"x","kind":"packing","name":"One"},
          {"id":"x","kind":"tray","name":"Two"}
        ]}"#
            )
            .is_err()
        );
    }
}
