//! Search and import the machine-local reaction catalog.

use std::collections::BTreeSet;

use eframe::egui::{self, Ui};
use flowsheet_core::{
    Arrhenius, ConcentrationBasis, Correlation, EquilibriumConstant, EquilibriumReaction,
    KineticReaction, NamedReaction, RateBasis, RateLaw, RateTerm, ReactingPhase,
    ReactionDefinition, ReactionId, ReactionKind, ReactionSet, ReactionSetId,
};
use thermo_data::{
    CatalogConcentrationBasis, CatalogRateBasis, CatalogRateTerm, CatalogReactingPhase,
    CatalogReaction, LocalCatalog, LocalCatalogHealth,
};

use super::equation::{Chemistry, Notation, ascii_formula, component_name};
use super::new_definition;
use crate::editor::Editor;
use crate::symbols::Theme;

const TITLE: &str = "Reaction catalog";
const BUTTON: &str = "Add from reaction catalog";
const STOICHIOMETRY_ONLY: &str = "Only stoichiometry will be copied into this conversion set.";
const CATALOG_GUIDE: &str = "https://github.com/alexdamps-stack/engineering-property-estimation/blob/main/data/README.md#local-aspen-catalog";

pub(super) fn show_availability(ui: &mut Ui) {
    let health = LocalCatalog::health();
    match health {
        LocalCatalogHealth::NotConfigured => {
            ui.horizontal_wrapped(|ui| {
                ui.label("No local reaction catalog configured. Import one from an Aspen export.");
                ui.hyperlink_to("Catalog setup", CATALOG_GUIDE);
            });
        }
        LocalCatalogHealth::Unavailable(_) => {
            ui.label(format!(
                "Local reaction catalog could not be loaded. {health}"
            ));
        }
        LocalCatalogHealth::Loaded { .. } => {}
    }
}

pub(super) fn show_source(ui: &mut Ui, source: Option<&str>) {
    if let Some(source) = source {
        ui.label(format!("Source · {source}"));
    }
}

#[derive(Default)]
pub(super) struct Picker {
    dialog: Option<Dialog>,
    return_focus: Option<ReactionSetId>,
}

impl Picker {
    pub(super) fn is_open(&self) -> bool {
        self.dialog.is_some()
    }

    pub(super) fn button(&mut self, ui: &mut Ui, set: ReactionSetId, components: &[String]) {
        let catalog = LocalCatalog::load().ok().flatten();
        let button = ui.add_enabled(catalog.is_some(), egui::Button::new(BUTTON));
        if self.return_focus == Some(set) && !ui.is_sizing_pass() {
            button.request_focus();
            self.return_focus = None;
        }
        Theme::for_ui(ui).focus_outline(ui, &button, -1.0);
        ui.ctx().accesskit_node_builder(button.id, |node| {
            node.set_has_popup(egui::accesskit::HasPopup::Dialog);
        });
        if button.clicked()
            && let Some(catalog) = catalog
        {
            self.dialog = Some(Dialog::new(catalog, components, set));
        }
    }

    pub(super) fn show(
        &mut self,
        ctx: &egui::Context,
        ed: &mut Editor,
    ) -> Option<(ReactionSetId, ReactionId)> {
        let dialog = self.dialog.as_mut()?;
        let set = dialog.set;
        let (Some(pack), Some(target)) = (ed.package.as_ref(), ed.fs.reactions().sets().get(&set))
        else {
            self.dialog = None;
            return None;
        };
        let modal = dialog.show(ctx, target, &super::set_label(ed.fs.reactions(), set));
        let (selected, cancel) = modal.inner;
        if selected.is_none() && !cancel && !modal.should_close() {
            return None;
        }
        let kind = target.kind;
        self.dialog = None;
        ctx.request_repaint();
        if let Some(entry) = selected.filter(|entry| entry.matches(&pack.components))
            && let Ok(reaction) = copy_reaction(entry, kind)
        {
            let mut library = ed.fs.reactions().clone();
            if let Some(id) = library.add_reaction(reaction)
                && library.include(set, id)
            {
                ed.replace_reactions(library, "add catalog reaction", None);
                if copies_only_stoichiometry(entry, kind) {
                    ed.status = Some("Added stoichiometry only to the conversion set.".into());
                }
                return Some((set, id));
            }
        }
        self.return_focus = Some(set);
        None
    }
}

struct Row {
    entry: &'static CatalogReaction,
    equation: String,
    names: String,
    search: String,
    missing: Option<String>,
}

impl Row {
    fn new(entry: &'static CatalogReaction, chemistry: &Chemistry, components: &[String]) -> Self {
        let reversible = entry.equilibrium.is_some()
            || entry
                .kinetics
                .as_ref()
                .is_some_and(|kinetics| kinetics.reverse.is_some());
        let equation = chemistry.format(&entry.coefficients, reversible, Notation::Formula);
        let names = chemistry.format(&entry.coefficients, reversible, Notation::Name);
        let search = search_text(&format!(
            "{} {equation} {names} {}",
            entry.name, entry.source
        ));
        let missing: BTreeSet<_> = entry
            .component_ids()
            .filter(|id| !components.iter().any(|component| component == id))
            .map(component_name)
            .collect();
        let missing = (!missing.is_empty()).then(|| {
            format!(
                "Missing project components · {}",
                missing.into_iter().collect::<Vec<_>>().join(", ")
            )
        });
        Self {
            entry,
            equation,
            names,
            search,
            missing,
        }
    }

    fn matches(&self, query: &str) -> bool {
        query
            .split_whitespace()
            .all(|word| self.search.contains(word))
    }
}

fn search_text(text: &str) -> String {
    ascii_formula(text)
        .to_lowercase()
        .replace(['←', '→', '⇌', '=', '<', '>', '+', '-', '–', '—'], " ")
}

struct Dialog {
    set: ReactionSetId,
    focus_search: bool,
    query: String,
    selected: Option<usize>,
    show_missing: bool,
    rows: Vec<Row>,
}

impl Dialog {
    fn new(catalog: &'static LocalCatalog, components: &[String], set: ReactionSetId) -> Self {
        let ids = catalog
            .reactions
            .iter()
            .flat_map(CatalogReaction::component_ids)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let chemistry = Chemistry::new(&ids);
        Self {
            set,
            focus_search: true,
            query: String::new(),
            selected: None,
            show_missing: false,
            rows: catalog
                .reactions
                .iter()
                .map(|entry| Row::new(entry, &chemistry, components))
                .collect(),
        }
    }

    fn show(
        &mut self,
        ctx: &egui::Context,
        set: &ReactionSet,
        label: &str,
    ) -> egui::containers::modal::ModalResponse<(Option<&'static CatalogReaction>, bool)> {
        egui::Modal::new(egui::Id::unique("reaction_catalog")).show(ctx, |ui| {
            ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                node.set_role(egui::accesskit::Role::Dialog);
                node.set_label(TITLE);
                node.set_modal();
            });
            let content = ctx.content_rect();
            ui.set_width((content.width() - 32.0).clamp(0.0, 490.0));
            ui.heading(TITLE);
            ui.label(format!("Add to {label} · {}", set.kind));

            let label = ui.label("Search reactions");
            let field = ui
                .add(
                    egui::TextEdit::singleline(&mut self.query)
                        .hint_text("Name, equation or source")
                        .desired_width(f32::INFINITY),
                )
                .labelled_by(label.id);
            if !ui.is_sizing_pass() && std::mem::take(&mut self.focus_search) {
                field.request_focus();
            }
            if field.changed() {
                self.selected = None;
            }

            let query = search_text(&self.query);
            let matching: Vec<_> = self
                .rows
                .iter()
                .enumerate()
                .filter(|(_, row)| row.matches(&query))
                .collect();
            let hidden = matching
                .iter()
                .filter(|(_, row)| row.missing.is_some())
                .count();
            if hidden > 0 {
                let caption = if hidden == 1 {
                    "Show 1 entry with missing components".into()
                } else {
                    format!("Show {hidden} entries with missing components")
                };
                ui.checkbox(&mut self.show_missing, caption);
            }

            ui.separator();
            if self.rows.is_empty() {
                ui.label("The local catalog has no reactions.");
            } else if matching.is_empty() {
                ui.label("No reactions match the search.");
            } else if hidden == matching.len() && !self.show_missing {
                ui.label("No matching reactions use only project components.");
            } else {
                egui::ScrollArea::vertical()
                    .max_height(content.height() * 0.45)
                    .show(ui, |ui| {
                        for (index, row) in matching {
                            if row.missing.is_some() && !self.show_missing {
                                continue;
                            }
                            ui.push_id(index, |ui| {
                                let button = ui.add_enabled(
                                    row.missing.is_none(),
                                    egui::RadioButton::new(
                                        self.selected == Some(index),
                                        &row.entry.name,
                                    ),
                                );
                                Theme::for_ui(ui).focus_outline(ui, &button, -1.0);
                                if button.clicked() {
                                    self.selected = Some(index);
                                }
                                if button.gained_focus() {
                                    button.scroll_to_me(None);
                                }
                                ui.monospace(&row.equation).on_hover_text(&row.names);
                                ui.label(&row.entry.source);
                                if let Some(reason) = &row.missing {
                                    ui.label(reason);
                                }
                                ui.separator();
                            });
                        }
                    });
            }

            let entry = self.selected.map(|index| self.rows[index].entry);
            let mismatch = entry.and_then(|entry| mismatch(entry, set.kind));
            if let Some(reason) = mismatch {
                ui.label(reason);
            } else if entry.is_some_and(|entry| copies_only_stoichiometry(entry, set.kind)) {
                ui.label(STOICHIOMETRY_ONLY);
            }
            ui.horizontal(|ui| {
                let add = ui.add_enabled(
                    entry.is_some() && mismatch.is_none(),
                    egui::Button::new("Add"),
                );
                let cancel = ui.button("Cancel");
                (entry.filter(|_| add.clicked()), cancel.clicked())
            })
            .inner
        })
    }
}

fn mismatch(entry: &CatalogReaction, kind: ReactionKind) -> Option<&'static str> {
    match kind {
        ReactionKind::Equilibrium if entry.equilibrium.is_none() && entry.kinetics.is_some() => {
            Some("This entry carries kinetics. Choose a kinetic or conversion set.")
        }
        ReactionKind::Kinetic if entry.kinetics.is_none() && entry.equilibrium.is_some() => Some(
            "This entry carries an equilibrium correlation. Choose an equilibrium or conversion set.",
        ),
        _ => None,
    }
}

fn copies_only_stoichiometry(entry: &CatalogReaction, kind: ReactionKind) -> bool {
    kind == ReactionKind::Conversion && (entry.kinetics.is_some() || entry.equilibrium.is_some())
}

fn copy_reaction(
    entry: &CatalogReaction,
    kind: ReactionKind,
) -> Result<NamedReaction, &'static str> {
    if let Some(reason) = mismatch(entry, kind) {
        return Err(reason);
    }
    let coefficients = entry.coefficients.clone();
    let definition = match (kind, &entry.kinetics, &entry.equilibrium) {
        (ReactionKind::Kinetic, Some(data), _) => ReactionDefinition::Kinetic(KineticReaction {
            coefficients,
            orders_from_stoichiometry: false,
            phase: match data.phase {
                CatalogReactingPhase::Vapor => ReactingPhase::Vapor,
                CatalogReactingPhase::Liquid => ReactingPhase::Liquid,
            },
            basis: match data.basis {
                CatalogConcentrationBasis::MolarConcentration => {
                    ConcentrationBasis::MolarConcentration
                }
                CatalogConcentrationBasis::MassConcentration => {
                    ConcentrationBasis::MassConcentration
                }
                CatalogConcentrationBasis::MoleFraction => ConcentrationBasis::MoleFraction,
                CatalogConcentrationBasis::MassFraction => ConcentrationBasis::MassFraction,
                CatalogConcentrationBasis::PartialPressure => ConcentrationBasis::PartialPressure,
                CatalogConcentrationBasis::Fugacity => ConcentrationBasis::Fugacity,
            },
            rate_basis: match data.rate_basis {
                CatalogRateBasis::ReactorVolume => RateBasis::ReactorVolume,
                CatalogRateBasis::CatalystMass => RateBasis::CatalystMass,
            },
            rate: RateLaw::PowerLaw {
                forward: rate_term(&data.forward),
                reverse: data.reverse.as_ref().map(rate_term),
            },
        }),
        (ReactionKind::Equilibrium, _, Some(data)) => {
            ReactionDefinition::Equilibrium(EquilibriumReaction {
                coefficients,
                constant: EquilibriumConstant::Correlation(Correlation {
                    a: data.a,
                    b: data.b,
                    c: data.c,
                    d: data.d,
                }),
            })
        }
        _ => new_definition(kind, coefficients),
    };
    Ok(NamedReaction {
        name: entry.name.clone(),
        source: Some(entry.source.clone()),
        definition,
    })
}

fn rate_term(term: &CatalogRateTerm) -> RateTerm {
    RateTerm {
        constant: Arrhenius {
            pre_exponential: Some(term.pre_exponential),
            activation_energy_j_mol: term.activation_energy_j_mol,
            temperature_exponent: term.temperature_exponent,
            reference_temperature_k: term.reference_temperature_k,
        },
        orders: term.orders.clone(),
    }
}
