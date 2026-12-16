//! Project reaction library and the chemistry fields of reactor inspectors.

use std::collections::{BTreeMap, BTreeSet};

use eframe::egui::{self, ComboBox, DragValue, RichText, Ui};
use engineering_desktop_style::{fields, semibold, theme::ValueRole, value_text};
use flowsheet_core::{
    Correlation, EquilibriumConstant, EquilibriumReaction, NamedReaction, ReactionDefinition,
    ReactionId, ReactionKind, ReactionLibrary, ReactionSetId,
};

mod catalog;
mod checks;
mod equation;
mod kinetics;
pub(super) use equation::Chemistry;
use equation::Notation;
use equation::{Balance, component_name};
pub(super) use kinetics::extent_form;

use super::ProjectAction;
use super::spec::choice;
use crate::app::commands::{Check, ReactionAction};
use crate::editor::{Editor, edit_field};
use crate::symbols::Theme;
use crate::units::{Quantity, UnitDisplay};
use crate::{menu_bar, ui_style};

#[derive(Default)]
pub(crate) struct ReactionEditor {
    open_sets: BTreeSet<Option<ReactionSetId>>,
    initialized: bool,
    linked_set: Option<ReactionSetId>,
    reaction: Option<ReactionTarget>,
    target: Option<ReactionTarget>,
    equation_drafts: BTreeMap<ReactionId, String>,
    kinetic_drafts: BTreeMap<ReactionId, kinetics::Draft>,
    checks: checks::CheckEditor,
    required_set_kind: Option<ReactionKind>,
    new_kind: Option<ReactionKind>,
    reveal: Option<Reveal>,
    pending: Option<PendingRemoval>,
    dialog: Option<ActionDialog>,
    catalog: catalog::Picker,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Reveal {
    Set(ReactionSetId),
    Reaction(ReactionTarget),
}

type ReactionTarget = (Option<ReactionSetId>, ReactionId);

struct ActionDialog {
    action: ReactionAction,
    id: ReactionId,
    trigger: egui::Id,
    name: String,
    focus: bool,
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
    project_reactors: Option<String>,
    focus: bool,
}

impl ReactionEditor {
    pub(crate) fn select(&mut self, set: Option<ReactionSetId>, reaction: Option<ReactionId>) {
        self.initialized = set.is_some();
        self.linked_set = set;
        self.open_sets.clear();
        if set.is_some() {
            self.open_sets.insert(set);
        }
        self.reaction = reaction.map(|id| (set, id));
        self.target = self.reaction;
        self.reveal = self
            .reaction
            .map(Reveal::Reaction)
            .or_else(|| set.map(Reveal::Set));
        self.new_kind = None;
        self.required_set_kind = None;
        self.catalog = catalog::Picker::default();
    }

    pub(crate) fn require_set_kind(&mut self, kind: Option<ReactionKind>) {
        self.required_set_kind = kind;
    }

    pub(crate) fn confirming(&self) -> bool {
        self.pending.is_some() || self.dialog.is_some() || self.catalog.is_open()
    }

    pub(crate) fn has_equation_drafts(&self, library: &ReactionLibrary) -> bool {
        self.equation_drafts
            .keys()
            .any(|id| library.reactions().contains_key(id))
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        ed: &mut Editor,
        reveal_section: bool,
    ) -> Option<ProjectAction> {
        let package = ed.package.as_ref()?;
        let components = package.components.clone();
        let chemistry = Chemistry::new(&components);
        let units = ed.display();
        let mut library = ed.fs.reactions().clone();
        self.equation_drafts
            .retain(|id, _| library.reactions().contains_key(id));
        self.kinetic_drafts
            .retain(|id, _| library.reactions().contains_key(id));
        let mut edit = "edit reaction";
        let mut remove = None;
        let mut action = None;
        let mut navigation = Vec::new();
        if !self.initialized && !ui.is_sizing_pass() {
            self.initialized = true;
            self.open_sets.insert(library.sets().keys().next().copied());
        }
        let missing_set = self
            .linked_set
            .is_some_and(|id| !library.sets().contains_key(&id));
        if missing_set {
            ui.label("The reactor’s reaction set is missing.");
        }

        let create = ui.button("New reaction set");
        if reveal_section && (self.reveal.is_none() || missing_set) {
            create.scroll_to_me(None);
            create.request_focus();
        }
        if create.clicked() {
            self.new_kind = Some(self.required_set_kind.unwrap_or(ReactionKind::Conversion));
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
                    && let Some(id) = library.add_set(next_set_name(&library), *kind)
                {
                    edit = "add reaction set";
                    self.open_sets.insert(Some(id));
                    self.reveal = Some(Reveal::Set(id));
                }
            });
            if edit == "add reaction set" {
                self.new_kind = None;
            }
        }
        catalog::show_availability(ui);

        for (id, set) in library.sets().clone() {
            ui.push_id(id, |ui| {
                let group = Some(id);
                let open = self.open_sets.contains(&group);
                let header = disclosure(
                    ui,
                    open,
                    &format!("{} · {}", set_label(&library, id), set.kind),
                );
                navigation.push(header.clone());
                let reveal_set = self.reveal == Some(Reveal::Set(id)) && !ui.is_sizing_pass();
                let add_first = reveal_set
                    && self.linked_set == Some(id)
                    && self.required_set_kind == Some(set.kind)
                    && set.reactions.is_empty();
                if reveal_set {
                    self.reveal = None;
                    if !add_first {
                        header.scroll_to_me(None);
                        header.request_focus();
                    }
                }
                if header.clicked() {
                    self.toggle_group(group);
                }
                if !self.open_sets.contains(&group) {
                    return;
                }
                ui.indent("set", |ui| {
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
                        let button = ui.button("Delete set");
                        if button.clicked() {
                            remove = Some((Removal::Set(id), set_label(&library, id), header.id));
                        }
                    });

                    let mut ids = set.reactions.clone();
                    ui.horizontal_wrapped(|ui| {
                        let add = ui.button("Add reaction");
                        if add_first {
                            add.scroll_to_me(None);
                            add.request_focus();
                        }
                        if add.clicked()
                            && let Some(reaction) = library.add_reaction(NamedReaction {
                                name: format!("Reaction {}", library.reactions().len() + 1),
                                source: None,
                                definition: new_definition(set.kind, Vec::new()),
                            })
                        {
                            library.include(id, reaction);
                            ids.push(reaction);
                            self.open_row(Some(id), reaction);
                            edit = "add reaction";
                        }
                        self.catalog.button(ui, id, &components);
                        let existing: Vec<_> = library
                            .reactions()
                            .iter()
                            .filter(|(rid, reaction)| {
                                reaction.definition.kind() == set.kind && !ids.contains(rid)
                            })
                            .map(|(&id, reaction)| (id, reaction.name.clone()))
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
                                            ids.push(rid);
                                            self.open_row(Some(id), rid);
                                            edit = "add reaction to set";
                                        }
                                    }
                                })
                                .response
                                .accessible_name("Add existing reaction");
                        }
                    });
                    if ids.is_empty() {
                        ui.label("This set has no reactions.");
                    }
                    self.rows(
                        ui,
                        Some(id),
                        &ids,
                        &mut library,
                        &chemistry,
                        &components,
                        ed,
                        units,
                        &mut navigation,
                        &mut action,
                    );
                });
            });
        }

        let unassigned: Vec<_> = library
            .reactions()
            .keys()
            .copied()
            .filter(|id| {
                !library
                    .sets()
                    .values()
                    .any(|set| set.reactions.contains(id))
            })
            .collect();
        if !unassigned.is_empty() {
            let header = disclosure(ui, self.open_sets.contains(&None), "Unassigned reactions");
            navigation.push(header.clone());
            if header.clicked() {
                self.toggle_group(None);
            }
            if self.open_sets.contains(&None) {
                ui.indent("unassigned", |ui| {
                    self.rows(
                        ui,
                        None,
                        &unassigned,
                        &mut library,
                        &chemistry,
                        &components,
                        ed,
                        units,
                        &mut navigation,
                        &mut action,
                    );
                });
            }
        } else if library.sets().is_empty() && self.new_kind.is_none() {
            ui.label("Create a reaction set to add reactions.");
        }

        navigate_list(ui, &navigation);
        if let Some((removal, name, trigger)) = remove {
            self.remove(ed, removal, name, trigger);
        } else if &library != ed.fs.reactions() {
            ed.replace_reactions(library, edit, edit_field(ui.ctx()));
        }
        action
    }

    fn toggle_group(&mut self, group: Option<ReactionSetId>) {
        self.linked_set = None;
        self.reveal = None;
        if !self.open_sets.remove(&group) {
            self.open_sets.insert(group);
            return;
        }
        if self.reaction.is_some_and(|(set, _)| set == group) {
            self.reaction = None;
        }
        if self.target.is_some_and(|(set, _)| set == group) {
            self.target = None;
        }
    }

    fn open_row(&mut self, set: Option<ReactionSetId>, id: ReactionId) {
        let target = (set, id);
        self.reaction = Some(target);
        self.target = Some(target);
        self.reveal = Some(Reveal::Reaction(target));
    }

    #[allow(clippy::too_many_arguments)]
    fn rows(
        &mut self,
        ui: &mut Ui,
        set: Option<ReactionSetId>,
        ids: &[ReactionId],
        library: &mut ReactionLibrary,
        chemistry: &Chemistry,
        components: &[String],
        ed: &mut Editor,
        units: UnitDisplay,
        navigation: &mut Vec<egui::Response>,
        action: &mut Option<ProjectAction>,
    ) {
        for &id in ids {
            let Some(reaction) = library.reactions().get(&id) else {
                ui.label("Missing reaction");
                continue;
            };
            let target = (set, id);
            let name = reaction.name.clone();
            let definition = &reaction.definition;
            let open = self.reaction == Some(target);
            let draft = self.equation_drafts.get(&id);
            let pending = draft.is_some();
            let preview = draft.map(|text| chemistry.parse(text, |s| parse_number(units, s)));
            let parsed = preview.as_ref().and_then(|result| result.as_ref().ok());
            let coefficients =
                parsed.map_or(definition.coefficients(), |result| &result.coefficients);
            let reversible = parsed
                .filter(|_| definition.kind() == ReactionKind::Kinetic)
                .map_or(definition.is_reversible(), |result| result.reversible);
            let balance = chemistry.balance(coefficients);
            let status = match preview.as_ref() {
                Some(Err(_)) => "Equation error".into(),
                _ => balance.status(),
            };
            let equation = chemistry.format(coefficients, reversible, Notation::Formula);
            let names = chemistry.format(coefficients, reversible, Notation::Name);
            let pending_label = if pending { ", Unapplied equation" } else { "" };

            ui.push_id(id, |ui| {
                let button = ui
                    .horizontal_wrapped(|ui| {
                        let button = disclosure(ui, open, &name)
                            .accessible_name(format!("{name}, {equation}, {status}{pending_label}"))
                            .on_hover_text(RichText::new(&names).monospace());
                        ui.monospace(&equation)
                            .on_hover_text(RichText::new(&names).monospace());
                        let theme = Theme::for_ui(ui);
                        let color = if status == Balance::BALANCED {
                            theme.ok
                        } else {
                            theme.warning
                        };
                        egui::Frame::NONE
                            .corner_radius(5)
                            .inner_margin(egui::Margin::symmetric(5, 2))
                            .stroke(egui::Stroke::new(1.0, color.gamma_multiply(0.45)))
                            .show(ui, |ui| {
                                ui.label(RichText::new(&status).color(color).strong())
                            });
                        if pending {
                            ui.label("Unapplied equation");
                        }
                        let title = format!("Actions for {name}");
                        let menu = ui
                            .button(RichText::new("⋯").monospace())
                            .accessible_name(&title);
                        theme.focus_outline(ui, &menu, -1.0);
                        let selected = egui::Popup::menu(&menu)
                            .accessible_name(&title)
                            .style(ui_style::menu)
                            .show(|ui| reaction_menu(ui, library, target));
                        let expanded = egui::Popup::is_id_open(
                            ui.ctx(),
                            egui::Popup::default_response_id(&menu),
                        );
                        ui.ctx().accesskit_node_builder(menu.id, |node| {
                            node.set_has_popup(egui::accesskit::HasPopup::Menu);
                            node.set_expanded(expanded);
                        });
                        let context = egui::Popup::context_menu(&button)
                            .accessible_name("Reaction context menu")
                            .style(ui_style::menu)
                            .show(|ui| reaction_menu(ui, library, target));
                        let command = selected
                            .and_then(|out| out.inner)
                            .map(|id| (id, menu))
                            .or_else(|| {
                                context
                                    .and_then(|out| out.inner)
                                    .map(|id| (id, button.clone()))
                            });
                        if let Some((command, trigger)) = command {
                            self.target = Some(target);
                            *action = Some(ProjectAction::SelectionCommand(command, trigger));
                        }
                        button
                    })
                    .inner;
                navigation.push(button.clone());
                if self.reveal == Some(Reveal::Reaction(target)) && !ui.is_sizing_pass() {
                    self.reveal = None;
                    button.scroll_to_me(None);
                    button.request_focus();
                }
                if button.clicked() {
                    button.request_focus();
                    self.target = Some(target);
                    self.reaction = (!open).then_some(target);
                }
                if button.has_focus() && action.is_none() {
                    self.target = Some(target);
                }
                if self.reaction == Some(target) {
                    let reaction = library.reaction_mut(id).expect("listed reaction");
                    let definition = &mut reaction.definition;
                    ui.indent("definition", |ui| {
                        catalog::show_source(ui, reaction.source.as_deref());
                        let draft = self.equation_drafts.remove(&id);
                        let draft = equation_form(ui, draft, definition, chemistry, units);
                        let pending = draft.is_some();
                        if let Some(text) = draft {
                            self.equation_drafts.insert(id, text);
                        }
                        self.checks
                            .show(ui, ed, target, definition, chemistry, pending);
                        structured_form(ui, definition, components, units);
                        definition_form(
                            ui,
                            definition,
                            components,
                            units,
                            self.kinetic_drafts.entry(id).or_default(),
                        );
                    });
                }
            });
        }
    }

    pub(crate) fn command_reason(
        &self,
        action: ReactionAction,
        ed: &Editor,
    ) -> Option<&'static str> {
        self.target
            .map_or(Some("Select a reaction first."), |target| {
                action_reason(ed.fs.reactions(), target, action)
            })
    }

    pub(crate) fn execute(&mut self, action: ReactionAction, ed: &mut Editor, trigger: egui::Id) {
        let Some((set, id)) = self.target else { return };
        let mut library = ed.fs.reactions().clone();
        if action_reason(&library, (set, id), action).is_some() {
            return;
        }
        let reaction = &library.reactions()[&id];
        let name = reaction.name.clone();
        let edit = match action {
            ReactionAction::Rename | ReactionAction::AddToSet => {
                self.dialog = Some(ActionDialog {
                    action,
                    id,
                    trigger,
                    name,
                    focus: true,
                });
                return;
            }
            ReactionAction::Duplicate => {
                let mut copy = reaction.clone();
                copy.name.push_str(" copy");
                let Some(copy) = library.add_reaction(copy) else {
                    return;
                };
                if let Some(set) = set {
                    library.include(set, copy);
                }
                self.open_row(set, copy);
                "duplicate reaction"
            }
            ReactionAction::MoveUp | ReactionAction::MoveDown => {
                let offset = if action == ReactionAction::MoveUp {
                    -1
                } else {
                    1
                };
                library.move_reaction(set.expect("checked set"), id, offset);
                "move reaction"
            }
            ReactionAction::Remove => {
                let removal = set.map_or(Removal::Reaction(id), |set| Removal::Membership(set, id));
                self.remove(ed, removal, name, trigger);
                return;
            }
        };
        ed.replace_reactions(library, edit, None);
    }

    fn remove(&mut self, ed: &mut Editor, removal: Removal, name: String, trigger: egui::Id) {
        let reactors = removal.reactors(ed);
        let project_reactors = match removal {
            Removal::Membership(_, reaction) => Some(Removal::Reaction(reaction).reactors(ed)),
            _ => None,
        };
        if reactors.is_empty() && project_reactors.is_none() {
            let mut library = ed.fs.reactions().clone();
            let edit = removal.apply(&mut library);
            ed.replace_reactions(library, edit, None);
        } else {
            self.pending = Some(PendingRemoval {
                removal,
                trigger,
                name,
                reactors,
                project_reactors,
                focus: true,
            });
        }
    }

    fn show_action_dialog(&mut self, ctx: &egui::Context, ed: &mut Editor) {
        let Some(dialog) = &mut self.dialog else {
            return;
        };
        let mut library = ed.fs.reactions().clone();
        let mut edit = None;
        let mut cancel = false;
        let modal = egui::Modal::new(egui::Id::unique("reaction_action")).show(ctx, |ui| {
            let title = dialog.action.command().label;
            ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                node.set_role(egui::accesskit::Role::Dialog);
                node.set_label(title);
                node.set_modal();
            });
            ui.heading(title);
            let focus = !ui.is_sizing_pass() && std::mem::take(&mut dialog.focus);
            match dialog.action {
                ReactionAction::Rename => {
                    let label = ui.label("Reaction name");
                    let field = ui
                        .text_edit_singleline(&mut dialog.name)
                        .labelled_by(label.id);
                    if focus {
                        field.request_focus();
                    }
                    let enter =
                        field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
                    if (ui
                        .add_enabled(!dialog.name.trim().is_empty(), egui::Button::new("Rename"))
                        .clicked()
                        || enter)
                        && !dialog.name.trim().is_empty()
                        && let Some(reaction) = library.reaction_mut(dialog.id)
                    {
                        reaction.name = dialog.name.trim().to_owned();
                        edit = Some("rename reaction");
                    }
                }
                ReactionAction::AddToSet => {
                    ui.label(&dialog.name);
                    let targets = available_sets(&library, dialog.id);
                    for (i, (set, name)) in targets.into_iter().enumerate() {
                        let button = ui.push_id(set, |ui| ui.button(name)).inner;
                        if focus && i == 0 {
                            button.request_focus();
                        }
                        if button.clicked() && library.include(set, dialog.id) {
                            edit = Some("add reaction to set");
                        }
                    }
                }
                _ => unreachable!("only commands that need input open a dialog"),
            }
            cancel = ui.button("Cancel").clicked();
        });
        if edit.is_some() || cancel || modal.should_close() {
            ctx.memory_mut(|mem| mem.request_focus(dialog.trigger));
            self.dialog = None;
            if let Some(edit) = edit {
                ed.replace_reactions(library, edit, None);
            }
        }
    }

    pub(crate) fn show_confirmation(&mut self, ctx: &egui::Context, ed: &mut Editor) {
        if let Some((set, reaction)) = self.catalog.show(ctx, ed) {
            self.open_row(Some(set), reaction);
        }
        self.show_action_dialog(ctx, ed);
        let Some(pending) = &mut self.pending else {
            return;
        };
        let mut confirm = None;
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
            ui.label(&pending.name);
            if !pending.reactors.is_empty() {
                ui.label(format!("Used by {}.", pending.reactors));
            }
            if let Some(reactors) = &pending.project_reactors {
                let effect = if reactors.is_empty() || reactors == &pending.reactors {
                    "Deleting the reaction removes it from all sets.".to_owned()
                } else {
                    format!("Deleting the reaction removes it from all sets, affecting {reactors}.")
                };
                ui.label(effect);
            }
            ui.horizontal_wrapped(|ui| {
                let button = ui.button("Cancel");
                if !ui.is_sizing_pass() && std::mem::take(&mut pending.focus) {
                    button.request_focus();
                }
                cancel = button.clicked();
                if ui.button(label).clicked() {
                    confirm = Some(pending.removal);
                }
                if let Removal::Membership(_, id) = pending.removal
                    && ui.button("Delete reaction").clicked()
                {
                    confirm = Some(Removal::Reaction(id));
                }
            });
        });
        if confirm.is_some() || cancel || modal.should_close() {
            let pending = self.pending.take().expect("open reaction confirmation");
            ctx.memory_mut(|mem| mem.request_focus(pending.trigger));
            if let Some(removal) = confirm {
                let mut library = ed.fs.reactions().clone();
                let edit = removal.apply(&mut library);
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

fn disclosure(ui: &mut Ui, open: bool, label: &str) -> egui::Response {
    let glyph = if open { "▾" } else { "▸" };
    let response = ui
        .add(egui::Button::new((
            RichText::new(glyph).monospace(),
            ui_style::button_text(ui, label),
        )))
        .accessible_name(label);
    ui.ctx()
        .accesskit_node_builder(response.id, |node| node.set_expanded(open));
    Theme::for_ui(ui).focus_outline(ui, &response, -1.0);
    response
}

fn navigate_list(ui: &Ui, rows: &[egui::Response]) {
    let Some(index) = rows.iter().position(egui::Response::has_focus) else {
        return;
    };
    let offset = ui.input_mut(|input| {
        if input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) {
            1
        } else if input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) {
            -1
        } else {
            0
        }
    });
    if offset != 0 {
        ui.memory_mut(|mem| mem.move_focus(egui::FocusDirection::None));
        if let Some(next) = index.checked_add_signed(offset).and_then(|i| rows.get(i)) {
            next.request_focus();
            next.scroll_to_me(None);
            ui.ctx().request_repaint();
        }
    }
}

fn next_set_name(library: &ReactionLibrary) -> String {
    let used: BTreeSet<_> = library.sets().values().map(|set| set.name.trim()).collect();
    (1..)
        .map(|n| format!("Reaction set {n}"))
        .find(|name| !used.contains(name.as_str()))
        .expect("finite reaction library")
}

fn set_label(library: &ReactionLibrary, id: ReactionSetId) -> String {
    let Some(set) = library.sets().get(&id) else {
        return "Missing reaction set".into();
    };
    let name = set.name.trim();
    if name.is_empty() {
        format!("Unnamed set (ID {})", id.0)
    } else if library
        .sets()
        .iter()
        .any(|(&other, s)| other != id && s.name.trim() == name)
    {
        format!("{name} (ID {})", id.0)
    } else {
        name.to_owned()
    }
}

fn available_sets(library: &ReactionLibrary, id: ReactionId) -> Vec<(ReactionSetId, String)> {
    let Some(reaction) = library.reactions().get(&id) else {
        return Vec::new();
    };
    library
        .sets()
        .iter()
        .filter(|(_, set)| set.kind == reaction.definition.kind() && !set.reactions.contains(&id))
        .map(|(&id, _)| (id, set_label(library, id)))
        .collect()
}

fn action_reason(
    library: &ReactionLibrary,
    (set, id): ReactionTarget,
    action: ReactionAction,
) -> Option<&'static str> {
    let members = set
        .and_then(|set| library.sets().get(&set))
        .map(|set| &set.reactions);
    let position = members.and_then(|ids| ids.iter().position(|&member| member == id));
    if !library.reactions().contains_key(&id) || (set.is_some() && position.is_none()) {
        return Some("Select a reaction first.");
    }
    match action {
        ReactionAction::MoveUp if position.is_none_or(|i| i == 0) => {
            Some("There is no reaction above this one.")
        }
        ReactionAction::MoveDown
            if position
                .zip(members)
                .is_none_or(|(i, ids)| i + 1 == ids.len()) =>
        {
            Some("There is no reaction below this one.")
        }
        ReactionAction::AddToSet if available_sets(library, id).is_empty() => {
            Some("No other compatible reaction sets are available.")
        }
        _ => None,
    }
}

fn reaction_menu(
    ui: &mut Ui,
    library: &ReactionLibrary,
    target: ReactionTarget,
) -> Option<crate::app::commands::CommandId> {
    for action in ReactionAction::ALL {
        let command = action.command();
        if menu_bar::command(
            ui,
            &command,
            action.menu_label(),
            action_reason(library, target, action),
            Check::None,
        ) {
            return Some(command.id);
        }
    }
    None
}

fn parse_number(units: UnitDisplay, text: &str) -> Option<f64> {
    // The canonical equation uses a period, even with localized input.
    units
        .parse_quantity(Quantity::Factor, text)
        .or_else(|| text.parse::<f64>().ok().filter(|value| value.is_finite()))
}

fn input(chemistry: &Chemistry, definition: &ReactionDefinition) -> String {
    if definition.coefficients().is_empty() {
        return String::new();
    }
    chemistry.format(
        definition.coefficients(),
        definition.is_reversible(),
        Notation::Input,
    )
}

fn equation_form(
    ui: &mut Ui,
    draft: Option<String>,
    definition: &mut ReactionDefinition,
    chemistry: &Chemistry,
    units: UnitDisplay,
) -> Option<String> {
    let source = input(chemistry, definition);
    let mut text = draft.unwrap_or_else(|| source.clone());
    let label = ui.label("Equation");
    let field = ui
        .add(
            egui::TextEdit::singleline(&mut text)
                .font(egui::TextStyle::Monospace)
                .desired_width(360.0)
                .hint_text("CO + H2O = CO2 + H2"),
        )
        .labelled_by(label.id)
        .on_hover_text("Use component names, IDs or formulas.");
    if field.changed() {
        ui.ctx().request_repaint();
    }
    let parsed = chemistry.parse(&text, |s| parse_number(units, s));
    let pending = text != source;
    let enter = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
    if pending && let Err(error) = &parsed {
        ui.colored_label(Theme::for_ui(ui).warning, error);
    }
    ui.label(match definition.kind() {
        ReactionKind::Kinetic => "Use = for a reverse rate or -> for a forward-only rate.",
        ReactionKind::Conversion => "Conversion reactions always use the forward direction.",
        ReactionKind::Equilibrium => "Equilibrium reactions are always reversible.",
    });
    let balance = match (&parsed, pending) {
        (Ok(parsed), true) => chemistry.balance(&parsed.coefficients),
        (Err(_), true) => Balance::Problem("Check the equation.".into()),
        (_, false) => chemistry.balance(definition.coefficients()),
    };
    ui.strong(format!("Element balance · {}", balance.line()));
    let apply = ui.add_enabled(
        pending && parsed.is_ok(),
        egui::Button::new("Apply equation"),
    );
    if pending && ui.button("Discard equation draft").clicked() {
        field.request_focus();
        ui.ctx().request_repaint();
        return None;
    }
    if (apply.clicked() || enter)
        && pending
        && let Ok(parsed) = parsed
    {
        *definition.coefficients_mut() = parsed.coefficients;
        definition.set_kinetic_reversible(parsed.reversible);
        return None;
    }
    pending.then_some(text)
}

fn structured_form(
    ui: &mut Ui,
    definition: &mut ReactionDefinition,
    components: &[String],
    units: UnitDisplay,
) {
    egui::CollapsingHeader::new("Edit components and coefficients")
        .default_open(true)
        .show(ui, |ui| {
            ui.set_max_width(ui.available_width().min(560.0));
            let entries = definition.coefficients_mut();
            if ui.available_width() >= 440.0 {
                ui.columns(2, |columns| {
                    coefficient_side(
                        &mut columns[0],
                        entries,
                        components,
                        units,
                        -1.0,
                        "Reactants",
                    );
                    coefficient_side(&mut columns[1], entries, components, units, 1.0, "Products");
                });
            } else {
                coefficient_side(ui, entries, components, units, -1.0, "Reactants");
                coefficient_side(ui, entries, components, units, 1.0, "Products");
            }
        });
}

fn coefficient_side(
    ui: &mut Ui,
    entries: &mut Vec<(String, f64)>,
    components: &[String],
    units: UnitDisplay,
    sign: f64,
    side: &str,
) {
    ui.push_id(side, |ui| {
        ui.strong(side);
        let mut invalid_input = false;
        egui::Grid::new("coefficients")
            .num_columns(3)
            .max_col_width(144.0)
            .show(ui, |ui| {
                for (id, value) in entries
                    .clone()
                    .into_iter()
                    .filter(|(_, value)| *value * sign > 0.0)
                {
                    let name = component_name(&id);
                    let label = ui.label(&name);
                    let field_id = ui.make_persistent_id(("coefficient", &id));
                    let initial = units.decimal().format(value.abs().to_string());
                    let mut text = ui
                        .ctx()
                        .data_mut(|data| data.remove_temp::<String>(field_id))
                        .unwrap_or(initial);
                    let response = ui
                        .add(
                            egui::TextEdit::singleline(&mut text)
                                .id(field_id)
                                .desired_width(56.0),
                        )
                        .labelled_by(label.id);
                    let parsed = parse_number(units, &text).filter(|v| *v > 0.0);
                    if response.changed()
                        && let Some(value) = parsed
                    {
                        set_entry(entries, &id, value * sign);
                        ui.ctx().request_repaint();
                    }
                    if response.has_focus() {
                        invalid_input = parsed.is_none();
                        ui.ctx().data_mut(|data| data.insert_temp(field_id, text));
                    }
                    if ui
                        .push_id(&id, |ui| {
                            ui.small_button("×")
                                .accessible_name(format!("Remove {name}"))
                        })
                        .inner
                        .clicked()
                    {
                        set_entry(entries, &id, 0.0);
                        ui.ctx().request_repaint();
                    }
                    ui.end_row();
                }
            });
        if invalid_input {
            ui.colored_label(Theme::for_ui(ui).warning, "Enter a positive coefficient.");
        }
        let available: Vec<_> = components
            .iter()
            .filter(|id| {
                !entries
                    .iter()
                    .any(|(member, value)| member == *id && *value != 0.0)
            })
            .collect();
        ui.add_enabled_ui(!available.is_empty(), |ui| {
            ComboBox::from_id_salt("add_component")
                .width(132.0)
                .selected_text("Add component")
                .show_ui(ui, |ui| {
                    for id in available {
                        if ui
                            .push_id(id, |ui| ui.selectable_label(false, component_name(id)))
                            .inner
                            .clicked()
                        {
                            set_entry(entries, id, sign);
                            ui.ctx().request_repaint();
                        }
                    }
                })
                .response
                .accessible_name(format!("Add component to {}", side.to_ascii_lowercase()));
        });
    });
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
    let (role, current) = match before {
        Some(id) => (ValueRole::Specified, set_label(library, id)),
        None => (ValueRole::Required, "Required".to_owned()),
    };
    let mut response = fields::field(ui, role, |ui| {
        ComboBox::from_id_salt("reaction_set_picker")
            .selected_text(if role == ValueRole::Required {
                fields::required_text(ui)
            } else {
                semibold(ui, current)
            })
            .show_ui(ui, |ui| {
                ui.selectable_value(selected, None, unselected);
                for (&id, set) in library.sets() {
                    if kind.is_none_or(|kind| kind == set.kind) {
                        ui.push_id(id, |ui| {
                            ui.selectable_value(selected, Some(id), set_label(library, id))
                        });
                    }
                }
            })
            .response
    })
    .labelled_by(label.id);
    if before.is_none() {
        response = response.on_hover_text(unselected);
        fields::describe(ui, &response, role, Some(unselected));
    }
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
        ReactionKind::Kinetic => ReactionDefinition::Kinetic(kinetics::new_reaction(coefficients)),
    }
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
                let specified = yields.iter().find(|(c, _)| c == id);
                let mut y = specified.map_or(0.0, |(_, y)| *y);
                let role = if inert {
                    ValueRole::Plain
                } else if specified.is_some() {
                    ValueRole::Specified
                } else {
                    ValueRole::Default
                };
                let edited = ui
                    .vertical(|ui| {
                        let response = fields::field(ui, role, |ui| {
                            ui.add_enabled(
                                !inert,
                                crate::units::decimal_drag(ui, &mut y)
                                    .speed(0.05)
                                    .range(0.0..=f64::MAX)
                                    .clamp_existing_to_range(false)
                                    .max_decimals(6),
                            )
                        })
                        .accessible_name(format!("{id} yield weight"));
                        if role == ValueRole::Default {
                            fields::default_tag(ui);
                        }
                        response.changed()
                    })
                    .inner;
                if edited {
                    set_entry(yields, id, y);
                }
                if total > 0.0 && !inert {
                    ui.label(value_text(
                        ui,
                        format!("{:.1} %", 100.0 * y.max(0.0) / total),
                        ValueRole::Calculated,
                    ));
                } else {
                    ui.label("");
                }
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
    let decimal = crate::units::decimal_for_context(ui.ctx());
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

fn definition_form(
    ui: &mut Ui,
    definition: &mut ReactionDefinition,
    components: &[String],
    units: UnitDisplay,
    draft: &mut kinetics::Draft,
) {
    if matches!(definition, ReactionDefinition::Conversion(_)) {
        return;
    }
    egui::Grid::new("reaction_definition")
        .num_columns(2)
        .spacing([8.0, 4.0])
        .show(ui, |ui| match definition {
            ReactionDefinition::Conversion(_) => (),
            ReactionDefinition::Equilibrium(r) => {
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
            ReactionDefinition::Kinetic(r) => kinetics::show(ui, r, components, units, draft),
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_entries_are_not_stored() {
        let mut e = vec![("a".to_string(), 1.0)];
        set_entry(&mut e, "b", 0.0);
        set_entry(&mut e, "c", 2.0);
        set_entry(&mut e, "a", 0.0);
        assert_eq!(e, [("c".to_string(), 2.0)]);
    }
}
