use std::collections::BTreeSet;

use block_balance::{Document, Evaluation, Id, Quantity, Rate, Role, Status};
use eframe::egui::{self, Context, ScrollArea, Ui};
use engineering_desktop_style::dialog::{DialogFocus, name_dialog};

use super::{App, Command, View, show_balance};

pub(super) struct StageDialog {
    name: String,
    members: BTreeSet<Id>,
    focus: DialogFocus,
    error: Option<String>,
}

fn available_blocks(document: &Document) -> impl Iterator<Item = &block_balance::Block> {
    document.blocks.iter().filter(|block| {
        block.role == Role::Process
            && !document
                .stages()
                .iter()
                .any(|stage| stage.members.contains(&block.id))
    })
}

impl App {
    pub(super) fn can_add_stage(&self) -> bool {
        available_blocks(&self.document).nth(1).is_some()
    }

    pub(super) fn open_stage_dialog(&mut self, opener: Option<egui::Id>) {
        let members = available_blocks(&self.document)
            .filter(|block| self.selected == Some(block.id))
            .map(|block| block.id)
            .collect();
        let number = (1..)
            .find(|number| {
                !self
                    .document
                    .stages()
                    .iter()
                    .any(|stage| stage.name == format!("Stage {number}"))
            })
            .expect("a free stage name");
        self.stage_dialog = Some(StageDialog {
            name: format!("Stage {number}"),
            members,
            focus: DialogFocus::new(opener),
            error: None,
        });
    }

    pub(super) fn show_stage_dialog(&mut self, ctx: &Context) {
        let Some(mut draft) = self.stage_dialog.take() else {
            return;
        };
        let id = egui::Id::unique("create_stage");
        let dialog = egui::Modal::new(id)
            .area(
                egui::Modal::default_area(id)
                    .role(egui::Role::Dialog)
                    .accessible_name("Group blocks into stage"),
            )
            .show(ctx, |ui| {
                ui.heading("Group blocks into stage");
                let label = ui.label("Stage name");
                let name = ui
                    .text_edit_singleline(&mut draft.name)
                    .labelled_by(label.id);
                draft.focus.initial(ui, &name);
                ui.label("Choose at least two connected process blocks.");
                ScrollArea::vertical().max_height(280.0).show(ui, |ui| {
                    for block in available_blocks(&self.document) {
                        let mut included = draft.members.contains(&block.id);
                        if ui
                            .checkbox(&mut included, format!("{} · #{}", block.name, block.id))
                            .changed()
                        {
                            if included {
                                draft.members.insert(block.id);
                            } else {
                                draft.members.remove(&block.id);
                            }
                            draft.error = None;
                        }
                    }
                });
                if let Some(error) = &draft.error {
                    ui.label(error);
                }
                ui.horizontal(|ui| {
                    let create = ui
                        .add_enabled(
                            draft.members.len() >= 2 && !draft.name.trim().is_empty(),
                            egui::Button::new("Create stage"),
                        )
                        .clicked();
                    (create, ui.button("Cancel").clicked())
                })
                .inner
            });
        name_dialog(ctx, id, "Group blocks into stage", true);
        let (create, cancel) = dialog.inner;
        if cancel || dialog.should_close() {
            self.restore_focus = Some(draft.focus);
        } else if create {
            match self
                .document
                .add_stage(draft.name.clone(), draft.members.clone())
            {
                Ok(id) => {
                    self.selected = Some(id);
                    self.diagram.cancel_tool();
                    self.sankey.document_changed();
                    self.feedback = None;
                    self.record_edit("Group blocks into stage", None);
                    self.restore_focus = Some(draft.focus);
                }
                Err(error) => {
                    draft.error = Some(error);
                    self.stage_dialog = Some(draft);
                }
            }
        } else {
            self.stage_dialog = Some(draft);
            return;
        }
        ctx.request_repaint();
    }

    pub(super) fn stages_menu(&mut self, ui: &mut Ui) {
        if self.document.stages().is_empty() {
            return;
        }
        ui.menu_button("Stages", |ui| {
            ScrollArea::vertical().max_height(280.0).show(ui, |ui| {
                for stage in self.document.stages() {
                    let label = format!("{} · {} · #{}", stage.name, stage.state_label(), stage.id);
                    if ui
                        .selectable_label(self.selected == Some(stage.id), label)
                        .clicked()
                    {
                        self.selected = Some(stage.id);
                        if self.view == View::Diagram {
                            self.layout.inspector = true;
                        }
                        ui.close();
                    }
                }
            });
        });
    }

    pub(super) fn stage_details(&mut self, ui: &mut Ui, evaluation: &Evaluation, id: Id) {
        let Some(stage) = self.document.stage(id) else {
            return;
        };
        ui.heading(&stage.name);
        ui.strong(format!("Stage · {}", stage.state_label()));
        let toggle = if stage.collapsed {
            Command::ExpandStage
        } else {
            Command::CollapseStage
        };
        let mut inspect = None;
        for quantity in [Quantity::Mass, Quantity::Energy] {
            if let Some(balance) = evaluation.stage(quantity, id) {
                show_balance(ui, quantity, balance, None);
            }
        }
        ui.separator();
        ui.strong("Member blocks");
        for block in self
            .document
            .blocks
            .iter()
            .filter(|block| stage.members.contains(&block.id))
        {
            let status = |quantity| {
                evaluation
                    .block(quantity, block.id)
                    .map_or(Status::Empty, |balance| balance.status)
                    .label()
            };
            if stage_link(ui, format!("{} · #{}", block.name, block.id)) {
                inspect = Some(block.id);
            }
            ui.label(format!(
                "Mass · {} | Energy · {}",
                status(Quantity::Mass),
                status(Quantity::Energy)
            ));
            for quantity in [Quantity::Mass, Quantity::Energy] {
                for (direction, port) in evaluation.missing_ports(quantity, block.id) {
                    ui.label(format!(
                        "{} · Connect {} {port}",
                        quantity.label(),
                        direction.label().to_lowercase()
                    ));
                }
            }
        }
        for flow in
            self.document.flows.iter().filter(|flow| {
                stage.members.contains(&flow.from) && stage.members.contains(&flow.to)
            })
        {
            let unresolved: Vec<_> = [Quantity::Mass, Quantity::Energy]
                .into_iter()
                .filter(|&quantity| {
                    !matches!(
                        evaluation.rate(quantity, flow.id),
                        Rate::Value(_) | Rate::NotApplicable
                    )
                })
                .collect();
            if unresolved.is_empty() {
                continue;
            }
            if stage_link(ui, format!("{} · #{}", flow.name, flow.id)) {
                inspect = Some(flow.id);
            }
            for quantity in unresolved {
                ui.label(format!(
                    "{} · {}",
                    quantity.label(),
                    evaluation.rate_diagnostic(quantity, flow.id)
                ));
            }
        }
        ui.separator();
        for command in [toggle, Command::UngroupStage] {
            let response = self.command_button(ui, command, false);
            if response.gained_focus() {
                response.scroll_to_me(None);
            }
        }
        if let Some(item) = inspect {
            self.reveal_item(item);
        }
    }
}

fn stage_link(ui: &mut Ui, label: String) -> bool {
    let response = ui.link(label);
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    response.clicked()
}
