use eframe::egui::{self, PointerButton, ScrollArea, TextEdit, Ui};
use flowsheet_project::{PackageChoice, PackageSelection, ProjectError};
use thermo_data::{ComponentDatabase, LocalCatalog};

const CATALOG_GUIDE: &str = "https://github.com/alexdamps-stack/engineering-property-estimation/blob/main/data/README.md#local-aspen-catalog";

/// Include entries from each model's component data in the shared catalog.
pub(crate) fn component_database() -> Result<Vec<String>, ProjectError> {
    let mut ids = PackageSelection::available_components()?;
    for model in PackageChoice::ALL
        .into_iter()
        .filter(|model| !model.uses_kij())
    {
        for id in PackageSelection::available_components_for(model)? {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    Ok(ids)
}

#[derive(Debug, Default)]
pub(crate) struct ComponentPicker {
    database: Vec<CatalogEntry>,
    pub(crate) selected: Vec<String>,
    filter: String,
}

#[derive(Debug)]
struct CatalogEntry {
    id: String,
    name: String,
    formula: String,
    source: &'static str,
    search: String,
}

impl CatalogEntry {
    fn new(id: String, database: &ComponentDatabase) -> Self {
        let component = database.get(&id).ok();
        let (source, slug) = if let Some(slug) = id.strip_prefix("aspen:") {
            ("Local Aspen catalog", slug)
        } else if let Some(slug) = id.strip_prefix("pseudo:") {
            ("Project pseudo-component", slug)
        } else {
            ("Built-in", id.as_str())
        };
        let source_name = component.and_then(|component| component.source_name());
        let name = match (id.starts_with("aspen:"), source_name, slug) {
            (true, Some(name), _) => name.into(),
            (_, _, "1-3-butadiene") => "1,3-butadiene".into(),
            (_, _, "r114") => "R-114".into(),
            (_, _, slug)
                if slug.starts_with(|c: char| c.is_ascii_digit())
                    || ["n-", "cis-", "trans-"]
                        .iter()
                        .any(|prefix| slug.starts_with(prefix)) =>
            {
                slug.into()
            }
            _ => slug.replace('-', " "),
        };
        let formula = component
            .map_or_else(
                // These are in the built-in model rosters without a shared cubic record.
                || match id.as_str() {
                    "ammonia" => "NH3",
                    "chlorine" => "Cl2",
                    "hydrogen-sulfide" => "H2S",
                    "monoethanolamine" => "C2H7NO",
                    "diethanolamine" => "C4H11NO2",
                    "methyldiethanolamine" => "C5H13NO2",
                    _ => "",
                },
                |component| component.formula(),
            )
            .to_owned();
        let alias = source_name.unwrap_or_default();
        let refrigerant = match id.as_str() {
            "carbon-dioxide" => "r744 r-744 co₂",
            "ammonia" => "r717 r-717 nh₃",
            _ => "",
        };
        let search = format!("{name} {formula} {id} {source} {alias} {refrigerant}").to_lowercase();
        Self {
            id,
            name,
            formula,
            source,
            search,
        }
    }

    fn metadata(&self) -> String {
        if self.formula.is_empty() {
            format!("{} · {}", self.id, self.source)
        } else {
            format!("{} · {} · {}", self.formula, self.id, self.source)
        }
    }
}

pub(crate) fn unsupported_reason(model: PackageChoice) -> String {
    match model {
        PackageChoice::Refrigerant => {
            property_packages::RefrigerantPackage::ROSTER_REQUIREMENT.into()
        }
        PackageChoice::Amine => property_packages::AminePackage::ROSTER_REQUIREMENT.into(),
        PackageChoice::EosCg2021Water => {
            property_packages::EosCgKnockoutPackage::ROSTER_REQUIREMENT.into()
        }
        PackageChoice::ReactiveMea => {
            property_packages::ReactiveMeaPackage::ROSTER_REQUIREMENT.into()
        }
        PackageChoice::NrtlIdealGas => "NRTL-IG has mixture data for methanol and water.".into(),
        PackageChoice::AqueousHenryIdealGas => {
            "Aqueous-Henry-IG has no qualified solubility data for this component.".into()
        }
        model if model.uses_kij() => format!(
            "{} has no cubic and ideal-gas data for this component.",
            model.label(),
        ),
        model => format!(
            "{} has no qualified flowsheet data for this component.",
            model.label(),
        ),
    }
}

impl ComponentPicker {
    pub(crate) fn new(selected: Vec<String>) -> Result<Self, ProjectError> {
        let mut ids = component_database()?;
        for id in &selected {
            if !ids.contains(id) {
                ids.push(id.clone());
            }
        }
        let components = ComponentDatabase::simulation()
            .map_err(|error| ProjectError::Package(error.to_string()))?;
        Ok(Self {
            database: ids
                .into_iter()
                .map(|id| CatalogEntry::new(id, &components))
                .collect(),
            selected,
            filter: String::new(),
        })
    }

    pub(crate) fn database_ids(&self) -> impl Iterator<Item = &String> {
        self.database.iter().map(|entry| &entry.id)
    }

    pub(crate) fn show(
        &mut self,
        ui: &mut Ui,
        model_support: Option<(PackageChoice, &[String])>,
        focus_filter: bool,
    ) -> bool {
        ui.horizontal_wrapped(|ui| {
            ui.label(LocalCatalog::health().to_string());
            ui.hyperlink_to("Configure local catalog", CATALOG_GUIDE);
        });
        let filter = ui
            .horizontal_wrapped(|ui| {
                let label = ui.label("Filter components");
                ui.add(
                    TextEdit::singleline(&mut self.filter)
                        .desired_width(200.0)
                        .hint_text("Name, formula, ID or source"),
                )
                .labelled_by(label.id)
            })
            .inner;
        if focus_filter {
            filter.request_focus();
        }
        let query = self.filter.to_lowercase();
        let height = (ui.ctx().content_rect().height() * 0.43).min(300.0);
        let mut add = None;
        let mut remove = None;
        ui.columns(2, |columns| {
            columns[0].strong("Component database");
            ScrollArea::vertical()
                .id_salt("component_database")
                .max_height(height)
                .show(&mut columns[0], |ui| {
                    let mut matches = self
                        .database
                        .iter()
                        .filter(|entry| {
                            !self.selected.contains(&entry.id)
                                && query
                                    .split_whitespace()
                                    .all(|word| entry.search.contains(word))
                        })
                        .peekable();
                    if matches.peek().is_none() {
                        ui.label("No matching components.");
                    }
                    for entry in matches {
                        let reason = model_support
                            .filter(|(_, ids)| !ids.contains(&entry.id))
                            .map(|(model, _)| unsupported_reason(model));
                        let mut text = format!("{}\n{}", entry.name, entry.metadata());
                        if let Some(reason) = &reason {
                            text.push('\n');
                            text.push_str(reason);
                        }
                        let row = ui
                            .add_enabled(reason.is_none(), egui::Button::new(&text).wrap())
                            .accessible_name(&entry.id);
                        ui.ctx()
                            .accesskit_node_builder(row.id, |node| node.set_description(text));
                        if row.gained_focus() {
                            row.scroll_to_me(None);
                        }
                        if row.clicked() {
                            add = Some((entry.id.clone(), row.clicked_by(PointerButton::Primary)));
                        }
                    }
                });
            columns[1].strong(format!("Mixture · {} selected", self.selected.len()));
            ScrollArea::vertical()
                .id_salt("component_mixture")
                .max_height(height)
                .show(&mut columns[1], |ui| {
                    if self.selected.is_empty() {
                        ui.label("Choose from the database.");
                    }
                    for id in &self.selected {
                        let text = self
                            .database
                            .iter()
                            .find(|entry| &entry.id == id)
                            .map_or_else(
                                || format!("Remove {id}"),
                                |entry| format!("Remove {}\n{}", entry.name, entry.metadata()),
                            );
                        let row = ui
                            .add(egui::Button::new(&text).wrap())
                            .accessible_name(format!("Remove {id}"));
                        ui.ctx()
                            .accesskit_node_builder(row.id, |node| node.set_description(text));
                        if row.gained_focus() {
                            row.scroll_to_me(None);
                        }
                        if row.clicked() {
                            remove = Some((id.clone(), row.clicked_by(PointerButton::Primary)));
                        }
                    }
                });
        });
        if let Some((id, pointer)) = add {
            self.selected.push(id);
            if !pointer {
                filter.request_focus();
            }
            true
        } else if let Some((id, pointer)) = remove {
            self.selected.retain(|component| component != &id);
            if !pointer {
                filter.request_focus();
            }
            true
        } else {
            false
        }
    }
}

#[test]
fn refrigerant_designations_find_the_builtin_fluids() {
    let picker = ComponentPicker::new(Vec::new()).unwrap();
    for (id, names) in [
        ("carbon-dioxide", ["r744", "r-744", "co₂"]),
        ("ammonia", ["r717", "r-717", "nh₃"]),
    ] {
        let entry = picker.database.iter().find(|row| row.id == id).unwrap();
        for name in names {
            assert!(entry.search.contains(name));
        }
    }
}
