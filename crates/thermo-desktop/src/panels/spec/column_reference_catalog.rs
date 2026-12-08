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
            let load_button = crate::ui_style::catalog_dialog_body(ui, "Local internals catalog")
                .show(ui, |ui| catalog_contents(ui, state, catalog_id))
                .inner;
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

fn catalog_contents(ui: &mut Ui, state: &mut Browser, catalog_id: egui::Id) -> egui::Response {
    let mut catalog = ui.data_mut(|data| data.get_temp::<Arc<Vec<Entry>>>(catalog_id));
    let load_button = ui.button("Load catalog JSON");
    crate::dialog_focus::initial(ui, &load_button, &mut state.entering);
    if load_button.gained_focus() {
        load_button.scroll_to_me(None);
    }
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
        ui.weak("Local reference data. Loaded entries cannot change the active calculation.");
    }
    load_button
}

fn entries_view(ui: &mut Ui, state: &mut Browser, entries: &[Entry]) {
    ui.horizontal_wrapped(|ui| {
        for (kind, label) in [
            (Kind::Packing, "Packings"),
            (Kind::Tray, "Trays"),
            (Kind::Method, "Methods"),
        ] {
            let filter = ui.selectable_value(&mut state.filter, kind, label);
            if filter.gained_focus() {
                filter.scroll_to_me(None);
            }
        }
    });
    let label = ui.label("Filter by name or ID");
    let search = ui
        .add(egui::TextEdit::singleline(&mut state.search).desired_width(f32::INFINITY))
        .labelled_by(label.id);
    if search.gained_focus() {
        search.scroll_to_me(None);
    }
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
    let list_height = (ui.ctx().content_rect().height() * 0.3).min(180.0);
    egui::ScrollArea::vertical()
        .id_salt("local catalog list")
        .max_height(list_height)
        .show_rows(ui, row_height, matching.len(), |ui, rows| {
            for &(index, entry) in &matching[rows] {
                let row = ui
                    .add(
                        egui::Button::selectable(state.selected == Some(index), &entry.name)
                            .truncate(),
                    )
                    .on_hover_text(&entry.name);
                if row.gained_focus() {
                    row.scroll_to_me(None);
                }
                if row.clicked() {
                    state.selected = Some(index);
                }
            }
        });
    if let Some(entry) = state.selected.map(|index| &entries[index]) {
        ui.separator();
        ui.strong(&entry.name);
        ui.label(&entry.id);
        if entry.data.is_empty() {
            ui.label("This reference has no numeric data.");
        }
        for (key, value) in &entry.data {
            ui.strong(key);
            ui.monospace(value.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::accesskit::Role;
    use egui_kittest::{Harness, kittest::Queryable};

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

    #[test]
    fn loaded_catalog_fits_filters_and_long_entries_at_high_scale() {
        let name = "Long catalog reference for a first-stage structured column packing";
        let id = "unusually-long-packing-catalog-id-with-a-vendor-model-and-revision-number";
        let catalog = Arc::new(vec![Entry {
            id: id.into(),
            kind: Kind::Packing,
            name: name.into(),
            data: BTreeMap::from([("Packing notes".into(), Value::String(name.repeat(4)))]),
        }]);
        let mut h = Harness::builder()
            .with_size(egui::vec2(400.0, 250.0))
            .with_pixels_per_point(2.0)
            .build_ui(|ui| {
                ui.ctx().all_styles_mut(|style| {
                    style.spacing.interact_size.y = 28.0;
                    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
                });
                ui.data_mut(|data| {
                    data.insert_temp(
                        egui::Id::unique("machine local column reference data"),
                        Arc::clone(&catalog),
                    )
                });
                egui::Grid::new("reference test").show(ui, |ui| browse(ui, false, false));
            });
        h.get_by_label("Browse local catalog").click();
        h.run();
        let viewport = h.ctx.content_rect();
        let dialog = h.get_by_role_and_label(Role::Dialog, "Local internals catalog");
        for label in [
            "Packings",
            "Trays",
            "Methods",
            "Filter by name or ID",
            "Close",
        ] {
            assert!(
                viewport.contains_rect(dialog.get_by_label(label).rect()),
                "{label}"
            );
        }
        let option = dialog.get_by_role_and_label(Role::Button, name);
        assert!(option.rect().right() <= viewport.right());
        option.click();
        h.run();
        let details = h.get_by_role_and_label(Role::Label, id).rect();
        assert!(details.right() <= viewport.right());
        assert!(viewport.contains_rect(h.get_by_label("Close").rect()));
    }
}
