//! Reactor chemistry editors: stoichiometric reactions of a conversion
//! reactor and mass yields of a yield reactor (#191, #192).
//!
//! Coefficients and yields are edited per package component; a zero entry is
//! not stored. Components named in the specification but missing from the
//! package (for example after the package changed) stay listed so they can be
//! removed; the engine reports them before solving.

use eframe::egui::{self, ComboBox, DragValue, RichText, Ui};
use flowsheet_core::{
    Arrhenius, ConcentrationBasis, Correlation, EquilibriumConstant, EquilibriumReaction,
    KineticReaction, LhhwTerm, NamedReaction, RateBasis, RateLaw, RateTerm, ReactingPhase,
    ReactionDefinition, ReactionExtent, ReactionId, ReactionKind, ReactionLibrary, ReactionSetId,
};
use thermo_data::{CatalogReaction, LocalCatalog};

use super::spec::{choice, opt_field};
use crate::editor::{Editor, edit_field};
use crate::symbols::Theme;
use crate::units::{Quantity, UnitDisplay};

#[derive(Default)]
pub(crate) struct ReactionEditor {
    set: Option<ReactionSetId>,
    reaction: Option<ReactionId>,
    new_kind: Option<ReactionKind>,
    reveal: bool,
    pending: Option<PendingRemoval>,
}

#[derive(Clone, Copy)]
enum Removal {
    Set(ReactionSetId),
    Reaction(ReactionId),
    Membership(ReactionSetId, ReactionId),
}

struct PendingRemoval {
    removal: Removal,
    trigger: egui::Id,
    name: String,
    reactors: String,
    focus: bool,
}

impl ReactionEditor {
    pub(crate) fn select(&mut self, set: Option<ReactionSetId>, reaction: Option<ReactionId>) {
        self.set = set;
        self.reaction = reaction;
        self.reveal = reaction.is_some();
        self.new_kind = None;
    }

    pub(crate) fn confirming(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn show(&mut self, ui: &mut Ui, ed: &mut Editor, reveal_section: bool) {
        let Some(package) = ed.package.as_ref() else {
            return;
        };
        let components = &package.components;
        let catalog_supported = package.variant.uses_kij()
            || package.variant == flowsheet_project::PackageChoice::NrtlIdealGas;
        let mut library = ed.fs.reactions().clone();
        let mut edit = "edit reaction";
        let mut remove = None;
        let set_picker = set_picker(
            ui,
            &library,
            &mut self.set,
            None,
            "Browse project reactions",
        );
        if set_picker.changed() {
            self.reaction = None;
            self.new_kind = None;
        }
        if reveal_section && !self.reveal {
            set_picker.scroll_to_me(None);
            set_picker.request_focus();
        }

        if ui.button("New reaction set").clicked() {
            self.new_kind = Some(ReactionKind::Conversion);
        }
        if let Some(kind) = &mut self.new_kind {
            ui.horizontal_wrapped(|ui| {
                for option in [
                    ReactionKind::Conversion,
                    ReactionKind::Equilibrium,
                    ReactionKind::Kinetic,
                ] {
                    ui.radio_value(kind, option, option.to_string());
                }
                if ui.button("Create set").clicked()
                    && let Some(id) =
                        library.add_set(format!("Reaction set {}", library.sets().len() + 1), *kind)
                {
                    edit = "add reaction set";
                    self.set = Some(id);
                    self.reaction = None;
                }
            });
            if edit == "add reaction set" {
                self.new_kind = None;
            }
        }
        let set = self
            .set
            .and_then(|id| library.sets().get(&id).cloned().map(|set| (id, set)));
        let mut ids = Vec::new();
        if let Some((id, set)) = &set {
            let id = *id;
            ui.push_id(id, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let label = ui.label("Set name");
                    let mut name = set.name.clone();
                    if ui
                        .text_edit_singleline(&mut name)
                        .labelled_by(label.id)
                        .changed()
                    {
                        library.rename_set(id, name);
                        edit = "rename reaction set";
                    }
                    ui.label(set.kind.to_string());
                    let button = ui.button("Delete set");
                    if button.clicked() {
                        remove = Some((Removal::Set(id), set.name.clone(), button.id));
                    }
                });
                let catalog = catalog_choice(ui, components, catalog_supported);
                if ui.button("Add reaction").clicked() || catalog.is_some() {
                    let name = catalog.map_or_else(
                        || format!("Reaction {}", library.reactions().len() + 1),
                        |r| r.name.clone(),
                    );
                    let coefficients = catalog.map_or_else(Vec::new, |r| r.coefficients.clone());
                    if let Some(reaction) = library.add_reaction(NamedReaction {
                        name,
                        definition: new_definition(set.kind, coefficients),
                    }) {
                        library.include(id, reaction);
                        self.reaction = Some(reaction);
                        edit = "add reaction";
                    }
                }
                let existing: Vec<_> = library
                    .reactions()
                    .iter()
                    .filter(|(rid, r)| {
                        r.definition.kind() == set.kind && !set.reactions.contains(rid)
                    })
                    .map(|(&id, r)| (id, r.name.clone()))
                    .collect();
                if !existing.is_empty() {
                    ComboBox::from_id_salt("include_reaction")
                        .selected_text("Add existing reaction")
                        .show_ui(ui, |ui| {
                            for (rid, name) in existing {
                                if ui
                                    .push_id(rid, |ui| ui.selectable_label(false, name))
                                    .inner
                                    .clicked()
                                    && library.include(id, rid)
                                {
                                    self.reaction = Some(rid);
                                    edit = "add reaction to set";
                                }
                            }
                        })
                        .response
                        .accessible_name("Add existing reaction");
                }
            });
            ids.clone_from(&library.sets()[&id].reactions);
        } else {
            if self.set.is_some() {
                ui.label("The selected reaction set is missing.");
            }
            ids.extend(library.reactions().keys().copied());
        }

        ids.retain(|id| library.reactions().contains_key(id));
        if self.reaction.is_none_or(|id| !ids.contains(&id)) {
            self.reaction = ids.first().copied();
        }
        if !ids.is_empty() {
            let label = ui.label("Reaction");
            let picker = ComboBox::from_id_salt("project_reaction")
                .selected_text(self.reaction.map_or("Choose a reaction", |id| {
                    library.reactions()[&id].name.as_str()
                }))
                .show_ui(ui, |ui| {
                    for id in ids {
                        ui.push_id(id, |ui| {
                            ui.selectable_value(
                                &mut self.reaction,
                                Some(id),
                                &library.reactions()[&id].name,
                            );
                        });
                    }
                })
                .response
                .labelled_by(label.id);
            if self.reveal && !ui.is_sizing_pass() {
                self.reveal = false;
                picker.scroll_to_me(None);
                picker.request_focus();
            }
        }
        if let Some(id) = self.reaction
            && let Some(reaction) = library.reaction_mut(id)
        {
            ui.push_id(id, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let label = ui.label("Reaction name");
                    ui.text_edit_singleline(&mut reaction.name)
                        .labelled_by(label.id);
                    let button = ui.button("Delete reaction");
                    if button.clicked() {
                        remove = Some((Removal::Reaction(id), reaction.name.clone(), button.id));
                    }
                    if let Some((set_id, _)) = set {
                        let button = ui.button("Remove from set");
                        if button.clicked() {
                            remove = Some((
                                Removal::Membership(set_id, id),
                                reaction.name.clone(),
                                button.id,
                            ));
                        }
                    }
                });
                definition_form(ui, &mut reaction.definition, components);
            });
        }
        if let Some((removal, name, trigger)) = remove {
            let reactors = removal.reactors(ed);
            if reactors.is_empty() {
                edit = removal.apply(&mut library);
            } else {
                self.pending = Some(PendingRemoval {
                    removal,
                    trigger,
                    name,
                    reactors,
                    focus: true,
                });
            }
        }
        if &library != ed.fs.reactions() {
            ed.replace_reactions(library, edit, edit_field(ui.ctx()));
        }
    }

    pub(crate) fn show_confirmation(&mut self, ctx: &egui::Context, ed: &mut Editor) {
        let Some(pending) = &mut self.pending else {
            return;
        };
        let mut confirm = false;
        let mut cancel = false;
        let modal = egui::Modal::new(egui::Id::unique("remove_shared_reaction")).show(ctx, |ui| {
            let (title, label) = match pending.removal {
                Removal::Set(_) => ("Delete reaction set?", "Delete set"),
                Removal::Reaction(_) => ("Delete reaction?", "Delete reaction"),
                Removal::Membership(..) => ("Remove reaction from set?", "Remove from set"),
            };
            ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                node.set_role(egui::accesskit::Role::Dialog);
                node.set_label(title);
                node.set_modal();
            });
            ui.heading(title);
            ui.label(format!("{} is used by {}.", pending.name, pending.reactors));
            ui.horizontal(|ui| {
                let button = ui.button("Cancel");
                if !ui.is_sizing_pass() && std::mem::take(&mut pending.focus) {
                    button.request_focus();
                }
                cancel = button.clicked();
                confirm = ui.button(label).clicked();
            });
        });
        if confirm || cancel || modal.should_close() {
            let pending = self.pending.take().expect("open reaction confirmation");
            ctx.memory_mut(|mem| mem.request_focus(pending.trigger));
            if confirm {
                let mut library = ed.fs.reactions().clone();
                let edit = pending.removal.apply(&mut library);
                ed.replace_reactions(library, edit, None);
            }
        }
    }
}

impl Removal {
    fn reactors(self, ed: &Editor) -> String {
        ed.fs
            .units()
            .filter_map(|unit| {
                let (_, id) = unit.spec.reaction_set()?;
                let id = id?;
                let uses = match self {
                    Self::Set(set) | Self::Membership(set, _) => id == set,
                    Self::Reaction(reaction) => ed
                        .fs
                        .reactions()
                        .sets()
                        .get(&id)
                        .is_some_and(|set| set.reactions.contains(&reaction)),
                };
                uses.then_some(unit.name.as_str())
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn apply(self, library: &mut ReactionLibrary) -> &'static str {
        match self {
            Self::Set(id) => {
                library.remove_set(id);
                "delete reaction set"
            }
            Self::Reaction(id) => {
                library.remove_reaction(id);
                "delete reaction"
            }
            Self::Membership(set, reaction) => {
                library.exclude(set, reaction);
                "remove reaction from set"
            }
        }
    }
}

pub(super) fn set_picker(
    ui: &mut Ui,
    library: &ReactionLibrary,
    selected: &mut Option<ReactionSetId>,
    kind: Option<ReactionKind>,
    unselected: &str,
) -> egui::Response {
    let label = ui.label("Reaction set");
    let before = *selected;
    let mut response = ComboBox::from_id_salt("reaction_set_picker")
        .selected_text(match before {
            Some(id) => library
                .sets()
                .get(&id)
                .map_or("Missing reaction set", |s| s.name.as_str()),
            None => unselected,
        })
        .show_ui(ui, |ui| {
            ui.selectable_value(selected, None, unselected);
            for (&id, set) in library.sets() {
                if kind.is_none_or(|kind| kind == set.kind) {
                    ui.push_id(id, |ui| ui.selectable_value(selected, Some(id), &set.name));
                }
            }
        })
        .response
        .labelled_by(label.id);
    if *selected != before {
        response.mark_changed();
    }
    response
}

fn new_definition(kind: ReactionKind, coefficients: Vec<(String, f64)>) -> ReactionDefinition {
    match kind {
        ReactionKind::Conversion => ReactionDefinition::Conversion(coefficients),
        ReactionKind::Equilibrium => ReactionDefinition::Equilibrium(EquilibriumReaction {
            coefficients,
            constant: EquilibriumConstant::GibbsEnergy,
        }),
        ReactionKind::Kinetic => ReactionDefinition::Kinetic(KineticReaction {
            coefficients,
            phase: ReactingPhase::Vapor,
            basis: ConcentrationBasis::MolarConcentration,
            rate_basis: RateBasis::ReactorVolume,
            rate: RateLaw::PowerLaw {
                forward: RateTerm::default(),
                reverse: None,
            },
        }),
    }
}

fn catalog_choice(
    ui: &mut Ui,
    components: &[String],
    supported: bool,
) -> Option<&'static CatalogReaction> {
    if !supported {
        return None;
    }
    let mut choice = None;
    ComboBox::from_id_salt("catalog_reaction")
        .selected_text("Add from reaction database")
        .show_ui(ui, |ui| {
            let catalog = match LocalCatalog::load() {
                Ok(Some(catalog)) => catalog,
                Ok(None) => {
                    ui.label("No local reaction database is configured.");
                    return;
                }
                Err(error) => {
                    ui.label("Reaction database unavailable")
                        .on_hover_text(error.to_string());
                    return;
                }
            };
            let mut matching = catalog
                .reactions
                .iter()
                .filter(|reaction| reaction.matches(components))
                .peekable();
            if matching.peek().is_none() {
                ui.label("No database reactions match the selected components.");
            }
            for reaction in matching {
                let preview = equation(&reaction.coefficients).replace(" → ", " -> ");
                let caption = format!("{} · {preview}", reaction.name);
                if ui
                    .selectable_label(false, caption)
                    .on_hover_text(&reaction.source)
                    .clicked()
                {
                    choice = Some(reaction);
                }
            }
        })
        .response
        .accessible_name("Add from reaction database")
        .on_hover_text("Copies the balanced equation into the selected set.");
    choice
}

/// Package components followed by any other identifiers the entries name.
fn listed<'a>(
    components: &'a [String],
    named: impl Iterator<Item = &'a String>,
) -> Vec<&'a String> {
    let mut all: Vec<&String> = components.iter().collect();
    for id in named {
        if !all.contains(&id) {
            all.push(id);
        }
    }
    all
}

/// Sets `id` to `value` in an ordered `(id, value)` list; zero removes it.
fn set_entry(entries: &mut Vec<(String, f64)>, id: &str, value: f64) {
    match entries.iter().position(|(c, _)| c == id) {
        Some(i) if value == 0.0 => {
            entries.remove(i);
        }
        Some(i) => entries[i].1 = value,
        None if value != 0.0 => entries.push((id.to_owned(), value)),
        None => {}
    }
}

/// One grid row per package component (plus any unknown names) editing a
/// sparse `(component, value)` list; zero removes the entry.
fn entry_rows(
    ui: &mut Ui,
    entries: &mut Vec<(String, f64)>,
    components: &[String],
    theme: &Theme,
    hover: &str,
) {
    let named: Vec<String> = entries.iter().map(|(c, _)| c.clone()).collect();
    for id in listed(components, named.iter()) {
        let label = if components.contains(id) {
            ui.label(id.as_str())
        } else {
            ui.colored_label(theme.warning, format!("{id} (not in package)"))
        };
        let mut v = entries
            .iter()
            .find(|(c, _)| c == id)
            .map_or(0.0, |(_, v)| *v);
        if ui
            .add(
                crate::units::decimal_drag(ui, &mut v)
                    .speed(0.1)
                    .max_decimals(6),
            )
            .labelled_by(label.id)
            .on_hover_text(hover)
            .changed()
        {
            set_entry(entries, id, v);
        }
        ui.end_row();
    }
}

/// `2 methane + oxygen → …` with unit coefficients omitted.
pub(crate) fn equation(coefficients: &[(String, f64)]) -> String {
    let side = |sign: f64| {
        coefficients
            .iter()
            .filter(|(_, v)| v.is_finite() && *v * sign > 0.0)
            .map(|(id, v)| {
                let v = v.abs();
                if v == 1.0 {
                    id.clone()
                } else {
                    format!("{} {id}", trim(v))
                }
            })
            .collect::<Vec<_>>()
            .join(" + ")
    };
    format!("{} → {}", side(-1.0), side(1.0))
}

fn trim(v: f64) -> String {
    let s = format!("{v:.6}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

pub(super) fn extent_form(
    ui: &mut Ui,
    extent: &mut ReactionExtent,
    coefficients: &[(String, f64)],
    u: UnitDisplay,
) {
    let current = matches!(extent, ReactionExtent::MolarExtent(_)) as usize;
    match choice(ui, "Extent", current, &["Conversion", "Molar extent"]) {
        Some(0) => {
            *extent = ReactionExtent::Conversion {
                key: None,
                fraction: None,
            }
        }
        Some(_) => *extent = ReactionExtent::MolarExtent(None),
        None => {}
    }
    match extent {
        ReactionExtent::Conversion { key, fraction } => {
            let label = ui.label("Key reactant");
            let reactants: Vec<&String> = coefficients
                .iter()
                .filter(|(_, v)| *v < 0.0)
                .map(|(c, _)| c)
                .collect();
            // The id is scoped by the enclosing per-reaction grid.
            ComboBox::from_id_salt("key")
                .selected_text(key.as_deref().unwrap_or("choose"))
                .show_ui(ui, |ui| {
                    for id in reactants {
                        ui.selectable_value(key, Some(id.clone()), id.as_str());
                    }
                })
                .response
                .labelled_by(label.id);
            ui.end_row();
            opt_field(ui, "Conversion", fraction, Quantity::Fraction, u);
        }
        ReactionExtent::MolarExtent(e) => opt_field(ui, "Extent", e, Quantity::MolarFlow, u),
    }
}

pub(super) fn yields_form(
    ui: &mut Ui,
    yields: &mut Vec<(String, f64)>,
    inerts: &mut Vec<String>,
    components: &[String],
) {
    ui.add_space(8.0);
    ui.label(
        RichText::new(
            "Relative weights of the outlet mass from the non-inert feed; normalized so mass is conserved. Inert components pass through.",
        )
        .small()
        .weak(),
    );
    let theme = Theme::for_ui(ui);
    let named: Vec<String> = yields
        .iter()
        .map(|(c, _)| c.clone())
        .chain(inerts.iter().cloned())
        .collect();
    let total: f64 = yields.iter().map(|(_, y)| y.max(0.0)).sum();
    egui::Grid::new("yields")
        .num_columns(4)
        .spacing([8.0, 4.0])
        .show(ui, |ui| {
            ui.label("");
            ui.label(RichText::new("weight").weak());
            ui.label(RichText::new("share").weak());
            ui.label(RichText::new("inert").weak());
            ui.end_row();
            for id in listed(components, named.iter()) {
                let known = components.contains(id);
                if known {
                    ui.label(id.as_str());
                } else {
                    ui.colored_label(theme.warning, format!("{id} (not in package)"));
                }
                let mut inert = inerts.contains(id);
                let mut y = yields
                    .iter()
                    .find(|(c, _)| c == id)
                    .map_or(0.0, |(_, y)| *y);
                let edited = ui
                    .add_enabled(
                        !inert,
                        crate::units::decimal_drag(ui, &mut y)
                            .speed(0.05)
                            .range(0.0..=f64::MAX)
                            .clamp_existing_to_range(false)
                            .max_decimals(6),
                    )
                    .accessible_name(format!("{id} yield weight"))
                    .changed();
                if edited {
                    set_entry(yields, id, y);
                }
                ui.label(if total > 0.0 && !inert {
                    format!("{:.1} %", 100.0 * y.max(0.0) / total)
                } else {
                    String::new()
                });
                if ui
                    .checkbox(&mut inert, "")
                    .accessible_name(format!("{id} inert"))
                    .changed()
                {
                    inerts.retain(|c| c != id);
                    if inert {
                        inerts.push(id.clone());
                        set_entry(yields, id, 0.0);
                    }
                }
                ui.end_row();
            }
        });
}

/// A drag value shown and typed in scientific notation, for constants that
/// span many orders of magnitude.
fn scientific<'a>(ui: &Ui, v: &'a mut f64) -> DragValue<'a> {
    let decimal = crate::units::DecimalSeparator::for_context(ui.ctx());
    let speed = (v.abs() * 0.01).max(1e-12);
    crate::units::decimal_drag(ui, v)
        .speed(speed)
        .custom_formatter(move |x, _| decimal.format(format!("{x:.6e}")))
}

/// `a + b/T + c ln T + d T` coefficients in one row.
fn correlation_row(ui: &mut Ui, label: &str, c: &mut Correlation) {
    ui.label(label)
        .on_hover_text("ln K = a + b/T + c ln T + d T, T in K");
    ui.horizontal(|ui| {
        for (name, v) in [
            ("a", &mut c.a),
            ("b", &mut c.b),
            ("c", &mut c.c),
            ("d", &mut c.d),
        ] {
            ui.add(scientific(ui, v).prefix(format!("{name} ")))
                .accessible_name(format!("{label} coefficient {name}"));
        }
    });
    ui.end_row();
}

pub(super) fn inerts_form(ui: &mut Ui, inerts: &mut Vec<String>, components: &[String]) {
    ui.add_space(8.0);
    ui.label(
        RichText::new("All other components may form or react; elements are conserved.")
            .small()
            .weak(),
    );
    let named = inerts.clone();
    for id in listed(components, named.iter()) {
        let mut inert = inerts.contains(id);
        let label = if components.contains(id) {
            id.clone()
        } else {
            format!("{id} (not in package)")
        };
        if ui.checkbox(&mut inert, label).changed() {
            inerts.retain(|c| c != id);
            if inert {
                inerts.push(id.clone());
            }
        }
    }
}

/// Arrhenius parameters as grid rows.
fn arrhenius_rows(ui: &mut Ui, k: &mut Arrhenius) {
    let k0 = ui.label("k0").on_hover_text(
        "Pre-exponential factor in the units implied by the basis, the orders and the rate basis",
    );
    ui.horizontal(|ui| match &mut k.pre_exponential {
        Some(v) => {
            ui.add(scientific(ui, v)).labelled_by(k0.id);
            if ui.small_button("×").on_hover_text("Clear").clicked() {
                k.pre_exponential = None;
            }
        }
        None => {
            let warning = Theme::for_ui(ui).warning;
            ui.label(RichText::new("required").italics().color(warning));
            if ui.small_button("Enter value").clicked() {
                k.pre_exponential = Some(1.0);
            }
        }
    });
    ui.end_row();
    let e = ui.label("E");
    ui.add(
        crate::units::decimal_drag(ui, &mut k.activation_energy_j_mol)
            .speed(100.0)
            .suffix(" J/mol"),
    )
    .labelled_by(e.id);
    ui.end_row();
    let n = ui.label("n").on_hover_text("Temperature exponent");
    ui.add(crate::units::decimal_drag(ui, &mut k.temperature_exponent).speed(0.01))
        .labelled_by(n.id);
    ui.end_row();
    let mut referenced = k.reference_temperature_k.is_some();
    let t_ref = ui.label("T ref");
    ui.horizontal(|ui| {
        if ui
            .checkbox(&mut referenced, "")
            .labelled_by(t_ref.id)
            .on_hover_text(
                "k0 at a reference temperature: k = k0 (T/Tref)^n exp(-E/R (1/T - 1/Tref))",
            )
            .changed()
        {
            k.reference_temperature_k = referenced.then_some(298.15);
        }
        if let Some(t) = &mut k.reference_temperature_k {
            ui.add(crate::units::decimal_drag(ui, t).speed(1.0).suffix(" K"))
                .labelled_by(t_ref.id);
        } else {
            ui.label(RichText::new("k = k0 T^n exp(-E/RT)").small().weak());
        }
    });
    ui.end_row();
}

fn lhhw_term(ui: &mut Ui, label: &str, term: &mut LhhwTerm, components: &[String], theme: &Theme) {
    correlation_row(ui, label, &mut term.constant);
    entry_rows(
        ui,
        &mut term.orders,
        components,
        theme,
        "Order; 0 = not in this term",
    );
}

const BASES: [(ConcentrationBasis, &str); 6] = [
    (
        ConcentrationBasis::MolarConcentration,
        "Molar concentration (mol/m³)",
    ),
    (
        ConcentrationBasis::MassConcentration,
        "Mass concentration (kg/m³)",
    ),
    (ConcentrationBasis::MoleFraction, "Mole fraction"),
    (ConcentrationBasis::MassFraction, "Mass fraction"),
    (ConcentrationBasis::PartialPressure, "Partial pressure (Pa)"),
    (ConcentrationBasis::Fugacity, "Fugacity (Pa)"),
];

fn kinetic_rows(ui: &mut Ui, r: &mut KineticReaction, components: &[String], theme: &Theme) {
    entry_rows(
        ui,
        &mut r.coefficients,
        components,
        theme,
        "Stoichiometric coefficient; 0 = not taking part",
    );
    let phase = matches!(r.phase, ReactingPhase::Liquid) as usize;
    match choice(ui, "Phase", phase, &["Vapor", "Liquid"]) {
        Some(0) => r.phase = ReactingPhase::Vapor,
        Some(_) => r.phase = ReactingPhase::Liquid,
        None => {}
    }
    let label = ui.label("Basis");
    ComboBox::from_id_salt("basis")
        .selected_text(
            BASES
                .iter()
                .find(|(b, _)| *b == r.basis)
                .map_or("", |(_, l)| l),
        )
        .show_ui(ui, |ui| {
            for (b, l) in BASES {
                ui.selectable_value(&mut r.basis, b, l);
            }
        })
        .response
        .labelled_by(label.id);
    ui.end_row();
    let per = matches!(r.rate_basis, RateBasis::CatalystMass) as usize;
    match choice(ui, "Rate per", per, &["Reactor volume", "Catalyst mass"]) {
        Some(0) => r.rate_basis = RateBasis::ReactorVolume,
        Some(_) => r.rate_basis = RateBasis::CatalystMass,
        None => {}
    }
    let law = matches!(r.rate, RateLaw::Lhhw { .. }) as usize;
    match choice(ui, "Rate law", law, &["Power law", "LHHW"]) {
        Some(0) => {
            r.rate = RateLaw::PowerLaw {
                forward: RateTerm::default(),
                reverse: None,
            }
        }
        Some(_) => {
            r.rate = RateLaw::Lhhw {
                kinetic: Arrhenius::default(),
                driving_forward: LhhwTerm::default(),
                driving_reverse: None,
                adsorption: Vec::new(),
                exponent: 1.0,
            }
        }
        None => {}
    }
    match &mut r.rate {
        RateLaw::PowerLaw { forward, reverse } => {
            ui.label(RichText::new("Forward").strong());
            ui.end_row();
            arrhenius_rows(ui, &mut forward.constant);
            entry_rows(
                ui,
                &mut forward.orders,
                components,
                theme,
                "Order; 0 = not in the rate",
            );
            let mut reversible = reverse.is_some();
            ui.label("");
            if ui.checkbox(&mut reversible, "Reversible").changed() {
                *reverse = reversible.then(RateTerm::default);
            }
            ui.end_row();
            if let Some(rev) = reverse {
                ui.label(RichText::new("Reverse").strong());
                ui.end_row();
                arrhenius_rows(ui, &mut rev.constant);
                entry_rows(
                    ui,
                    &mut rev.orders,
                    components,
                    theme,
                    "Order; 0 = not in the rate",
                );
            }
        }
        RateLaw::Lhhw {
            kinetic,
            driving_forward,
            driving_reverse,
            adsorption,
            exponent,
        } => {
            ui.label(RichText::new("Kinetic factor").strong());
            ui.end_row();
            arrhenius_rows(ui, kinetic);
            ui.label(RichText::new("Driving force").strong());
            ui.end_row();
            lhhw_term(ui, "Forward K", driving_forward, components, theme);
            let mut reversible = driving_reverse.is_some();
            ui.label("");
            if ui.checkbox(&mut reversible, "Reverse term").changed() {
                *driving_reverse = reversible.then(LhhwTerm::default);
            }
            ui.end_row();
            if let Some(rev) = driving_reverse {
                lhhw_term(ui, "Reverse K", rev, components, theme);
            }
            ui.label(RichText::new("Adsorption").strong());
            ui.end_row();
            let mut remove = None;
            for (i, term) in adsorption.iter_mut().enumerate() {
                ui.label(format!("Term {}", i + 1));
                if ui.small_button("Remove term").clicked() {
                    remove = Some(i);
                }
                ui.end_row();
                lhhw_term(ui, "K", term, components, theme);
            }
            if let Some(i) = remove {
                adsorption.remove(i);
            }
            ui.label("");
            if ui.small_button("Add adsorption term").clicked() {
                adsorption.push(LhhwTerm::default());
            }
            ui.end_row();
            let label = ui.label("Exponent m");
            ui.add(
                crate::units::decimal_drag(ui, exponent)
                    .speed(0.1)
                    .range(0.0..=f64::MAX)
                    .clamp_existing_to_range(false),
            )
            .labelled_by(label.id);
            ui.end_row();
        }
    }
}

fn definition_form(ui: &mut Ui, definition: &mut ReactionDefinition, components: &[String]) {
    let theme = Theme::for_ui(ui);
    ui.label(RichText::new(equation(definition.coefficients())).monospace());
    ui.label("Use negative coefficients for reactants and positive coefficients for products.");
    egui::Grid::new("reaction_definition")
        .num_columns(2)
        .spacing([8.0, 4.0])
        .show(ui, |ui| match definition {
            ReactionDefinition::Conversion(c) => entry_rows(
                ui,
                c,
                components,
                &theme,
                "Stoichiometric coefficient; 0 = not taking part",
            ),
            ReactionDefinition::Equilibrium(r) => {
                entry_rows(
                    ui,
                    &mut r.coefficients,
                    components,
                    &theme,
                    "Stoichiometric coefficient; 0 = not taking part",
                );
                let current = matches!(r.constant, EquilibriumConstant::Correlation(_)) as usize;
                match choice(ui, "K from", current, &["Gibbs energies", "Correlation"]) {
                    Some(0) => r.constant = EquilibriumConstant::GibbsEnergy,
                    Some(_) => {
                        r.constant = EquilibriumConstant::Correlation(Correlation::default())
                    }
                    None => {}
                }
                if let EquilibriumConstant::Correlation(c) = &mut r.constant {
                    correlation_row(ui, "ln K", c);
                }
            }
            ReactionDefinition::Kinetic(r) => kinetic_rows(ui, r, components, &theme),
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use flowsheet_core::Reaction;

    #[test]
    fn equations_omit_unit_coefficients() {
        let r = Reaction {
            coefficients: vec![
                ("methane".into(), -1.0),
                ("oxygen".into(), -2.0),
                ("carbon-dioxide".into(), 1.0),
                ("water".into(), 2.0),
            ],
            extent: ReactionExtent::MolarExtent(None),
        };
        assert_eq!(
            equation(&r.coefficients),
            "methane + 2 oxygen → carbon-dioxide + 2 water"
        );
        let half = Reaction {
            coefficients: vec![("ethane".into(), -1.0), ("oxygen".into(), -3.5)],
            ..r
        };
        assert_eq!(equation(&half.coefficients), "ethane + 3.5 oxygen → ");
    }

    #[test]
    fn zero_entries_are_not_stored() {
        let mut e = vec![("a".to_string(), 1.0)];
        set_entry(&mut e, "b", 0.0);
        set_entry(&mut e, "c", 2.0);
        set_entry(&mut e, "a", 0.0);
        assert_eq!(e, [("c".to_string(), 2.0)]);
    }
}
