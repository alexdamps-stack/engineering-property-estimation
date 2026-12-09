use std::collections::BTreeSet;

use eframe::egui::{
    self, Context, Id, Modal, ScrollArea, Ui,
    accesskit::{Live, Role},
};
use flowsheet_core::{ConnectError, PortDirection, PortMedium, PortRef};

use crate::dropdown::{dropdown, option_row, trigger_id};
use crate::editor::{Editor, Selection};
use crate::symbols::Theme;

pub(crate) struct CanvasDialog {
    content: Content,
    return_focus: Id,
    entering: bool,
    closing: bool,
}

enum Content {
    Select(SelectionForm),
    Connect(ConnectionForm),
}

pub(crate) enum CanvasDialogOutcome {
    Open,
    Closed,
    Reveal(Selection),
}

impl CanvasDialog {
    pub(crate) fn select(return_focus: Id) -> Self {
        Self {
            content: Content::Select(SelectionForm::default()),
            return_focus,
            entering: true,
            closing: false,
        }
    }

    pub(crate) fn connect(return_focus: Id, anchor: Option<(PortRef, PortDirection)>) -> Self {
        Self::connection(return_focus, anchor, None)
    }

    pub(crate) fn connect_energy(
        return_focus: Id,
        anchor: Option<(PortRef, PortDirection)>,
    ) -> Self {
        Self::connection(return_focus, anchor, Some(PortMedium::Energy))
    }

    fn connection(
        return_focus: Id,
        anchor: Option<(PortRef, PortDirection)>,
        medium: Option<PortMedium>,
    ) -> Self {
        let mut form = ConnectionForm {
            medium,
            ..ConnectionForm::default()
        };
        match anchor {
            Some((port, PortDirection::Outlet)) => form.source = Some(port),
            Some((port, PortDirection::Inlet)) => form.destination = Some(port),
            None => {}
        }
        Self {
            content: Content::Connect(form),
            return_focus,
            entering: true,
            closing: false,
        }
    }

    pub(crate) fn is_open(&self) -> bool {
        !self.closing
    }

    pub(crate) fn show(&mut self, ctx: &Context, ed: &mut Editor) -> CanvasDialogOutcome {
        if self.closing {
            // egui blocks the menu while the modal was present on the previous pass.
            // Restore focus after the menu has rendered on the first pass without it.
            ctx.memory_mut(|mem| mem.request_focus(self.return_focus));
            ctx.request_repaint();
            return CanvasDialogOutcome::Closed;
        }
        let title = match self.content {
            Content::Select(_) => "Equipment and streams",
            Content::Connect(ref form) if form.medium == Some(PortMedium::Energy) => {
                "Connect energy stream"
            }
            Content::Connect(_) => "Connect ports",
        };
        let id = Id::unique(title);
        let area = Modal::default_area(id)
            .role(Role::Dialog)
            .accessible_name(title);
        let dialog = Modal::new(id).area(area).show(ctx, |ui| {
            ui.set_width(360.0);
            ui.heading(title);
            let entering = !ui.is_sizing_pass() && std::mem::take(&mut self.entering);
            let mut selected = None;
            let completed = match &mut self.content {
                Content::Select(form) => {
                    let (applied, item) = form.show(ui, ed, entering);
                    selected = item;
                    applied
                }
                Content::Connect(form) => form.show(ui, ed, entering),
            };
            ui.add_space(4.0);
            let cancel = ui.button("Cancel");
            if entering
                && matches!(self.content, Content::Select(_))
                && ed.fs.units().next().is_none()
            {
                cancel.request_focus();
            }
            (completed || cancel.clicked(), selected)
        });
        ctx.accesskit_node_builder(id, |node| node.set_modal());
        let (completed, selected) = dialog.inner;
        if completed || dialog.should_close() {
            self.closing = true;
            ctx.request_repaint();
        }
        selected.map_or(CanvasDialogOutcome::Open, CanvasDialogOutcome::Reveal)
    }
}

pub(crate) fn selection_items(
    ed: &Editor,
) -> impl Iterator<Item = (Selection, &str, &'static str)> {
    let equipment = ed.fs.units().map(|unit| {
        (
            Selection::Unit(unit.id),
            unit.name.as_str(),
            unit.kind.label(),
        )
    });
    let streams = ed.fs.streams().map(|stream| {
        let kind = if ed.fs.stream_medium(stream.id) == Some(PortMedium::Energy) {
            "Energy stream"
        } else {
            "Material stream"
        };
        (Selection::Stream(stream.id), stream.name.as_str(), kind)
    });
    equipment.chain(streams)
}

#[derive(Default)]
struct SelectionForm {
    multiple: bool,
    members: BTreeSet<Selection>,
}

impl SelectionForm {
    fn show(&mut self, ui: &mut Ui, ed: &mut Editor, entering: bool) -> (bool, Option<Selection>) {
        if ed.fs.units().next().is_none() {
            ui.label("Place equipment on the flowsheet to get started.");
            return (false, None);
        }
        if ui
            .checkbox(&mut self.multiple, "Select multiple items")
            .changed()
            && self.multiple
        {
            self.members = ed.selected_items().collect();
        }
        if let Some(item) = self.choose_item(ui, ed, entering) {
            if !self.multiple {
                return (true, Some(item));
            }
            if !self.members.remove(&item) {
                self.members.insert(item);
            }
            ui.request_repaint();
        }
        if self.multiple {
            let summary = crate::canvas::selection_summary(ed, self.members.iter().copied());
            let status = ui.label(format!("{} selected", self.members.len()));
            ui.ctx().accesskit_node_builder(status.id, |node| {
                node.set_role(Role::Status);
                node.set_label(summary.as_str());
                node.clear_value();
                node.set_live(Live::Polite);
                node.set_live_atomic();
            });
            if ui.button("Apply selection").clicked() {
                ed.replace_selection(self.members.iter().copied());
                return (true, None);
            }
        }
        (false, None)
    }

    fn choose_item(&self, ui: &mut Ui, ed: &Editor, entering: bool) -> Option<Selection> {
        ScrollArea::vertical()
            .max_height(280.0)
            .show(ui, |ui| {
                ui.spacing_mut().interact_size.x = ui.available_width();
                ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                    node.set_role(Role::ListBox);
                    node.set_label("Equipment and streams");
                    if self.multiple {
                        node.set_multiselectable();
                    }
                });
                let mut initial_focus = None;
                let mut chosen = None;
                for (item, name, kind) in selection_items(ed) {
                    let label = format!("{name} ({kind})");
                    let selected = if self.multiple {
                        self.members.contains(&item)
                    } else {
                        ed.selection == Some(item)
                    };
                    let row = option_row(ui, &label, selected, None);
                    if row.clicked() {
                        chosen = Some(item);
                    }
                    if entering && (initial_focus.is_none() || selected) {
                        initial_focus = Some(row);
                    }
                }
                if let Some(row) = initial_focus {
                    row.request_focus();
                    row.scroll_to_me(None);
                    ui.request_repaint();
                }
                chosen
            })
            .inner
    }
}

#[derive(Default)]
struct ConnectionForm {
    source: Option<PortRef>,
    destination: Option<PortRef>,
    medium: Option<PortMedium>,
    error: Option<String>,
}

impl ConnectionForm {
    fn show(&mut self, ui: &mut Ui, ed: &mut Editor, entering: bool) -> bool {
        const SOURCE_ID: &str = "source_outlet";
        const DESTINATION_ID: &str = "destination_inlet";
        ui.spacing_mut().combo_width = 270.0;
        let source = port_selector(
            ui,
            ed,
            SOURCE_ID,
            PortDirection::Outlet,
            self.source,
            self.medium,
            self.destination,
        );
        let destination = port_selector(
            ui,
            ed,
            DESTINATION_ID,
            PortDirection::Inlet,
            self.destination,
            self.medium,
            self.source,
        );
        if let Some(source) = source {
            self.source = source;
            self.error = None;
        }
        if let Some(destination) = destination {
            self.destination = destination;
            self.error = None;
        }
        let pair = self.source.zip(self.destination);
        let rejection =
            pair.and_then(|(source, destination)| ed.connection_rejection(source, destination));
        let connect = ui.add_enabled(
            pair.is_some() && rejection.is_none(),
            egui::Button::new("Connect"),
        );
        if entering {
            let first_open_port = if self.source.is_some() && self.destination.is_none() {
                DESTINATION_ID
            } else {
                SOURCE_ID
            };
            ui.memory_mut(|mem| mem.request_focus(trigger_id(ui, first_open_port)));
            ui.request_repaint();
        }
        if connect.clicked()
            && let Some((source, destination)) = pair
        {
            if ed.connect(source, destination).is_some() {
                return true;
            }
            self.error.clone_from(&ed.status);
        }
        if let Some(error) = rejection.as_ref().or(self.error.as_ref()) {
            let message = ui.colored_label(Theme::for_ui(ui).error, error);
            ui.ctx().accesskit_node_builder(message.id, |node| {
                node.set_role(Role::Alert);
                node.set_label(error.as_str());
                node.clear_value();
                node.set_live(Live::Assertive);
            });
        }
        false
    }
}

fn port_selector(
    ui: &mut Ui,
    ed: &Editor,
    id: &str,
    direction: PortDirection,
    selected: Option<PortRef>,
    medium: Option<PortMedium>,
    opposite: Option<PortRef>,
) -> Option<Option<PortRef>> {
    let fs = &ed.fs;
    let (label, placeholder) = match direction {
        PortDirection::Outlet => ("Source outlet", "Choose an outlet"),
        PortDirection::Inlet => ("Destination inlet", "Choose an inlet"),
    };
    let ports = fs.units().flat_map(|unit| {
        unit.ports()
            .into_iter()
            .enumerate()
            .filter(move |(_, spec)| {
                spec.direction == direction && medium.is_none_or(|medium| spec.medium == medium)
            })
            .map(move |(index, spec)| {
                let port = PortRef::new(unit.id, index);
                let refusal = if let Some(reason) = spec.unavailable_reason {
                    Some(ed.connection_reason(ConnectError::PortUnavailable(port, reason)))
                } else if fs.stream_at(port).is_some() {
                    Some(ed.connection_reason(ConnectError::PortOccupied(port)))
                } else {
                    opposite.and_then(|other| ed.connection_rejection(port, other))
                };
                (Some(port), refusal)
            })
    });
    let (available, unavailable): (Vec<_>, Vec<_>) =
        ports.partition(|(_, refusal)| refusal.is_none());
    dropdown(
        ui,
        id,
        label,
        selected,
        |port| {
            let Some(port) = port else {
                return placeholder.to_owned();
            };
            let (Some(unit), Some(spec)) = (fs.unit(port.unit), fs.port_spec(port)) else {
                return placeholder.to_owned();
            };
            let medium = match spec.medium {
                PortMedium::Material => "material",
                PortMedium::Energy => "energy",
            };
            let label = format!("{} {} ({medium})", unit.name, spec.label());
            if let Some(stream) = fs.stream_at(port) {
                format!("{label} · Connected to {}", stream.name)
            } else {
                label
            }
        },
        std::iter::once((None, None))
            .chain(available)
            .chain(unavailable),
    )
}
