use std::ops::RangeInclusive;

use eframe::egui::{Id, RichText, Ui, accesskit::Live};
use flowsheet_core::{PortRef, SpecChangeError, StreamId, Unit};

use crate::editor::Editor;
use crate::symbols::Theme;

fn form_id() -> Id {
    Id::unique("inspector port counts")
}

#[derive(Clone, Default)]
struct FormState {
    changed: Option<&'static str>,
    conflict: Option<Conflict>,
    open_stream: Option<StreamId>,
}

#[derive(Clone)]
struct Conflict {
    field: &'static str,
    port: PortRef,
    port_label: String,
    stream: StreamId,
    stream_tag: String,
}

fn storage(ui: &Ui, editor: &Editor, unit: &Unit) -> Id {
    ui.make_persistent_id(("port count conflict", editor.project_generation, unit.id))
}

pub(in crate::panels) fn begin(ui: &Ui, editor: &Editor, unit: &Unit) {
    let key = storage(ui, editor, unit);
    ui.data_mut(|data| {
        let conflict = data
            .remove_temp::<Option<Conflict>>(key)
            .flatten()
            .and_then(|mut conflict| {
                let stream = editor.fs.stream_at(conflict.port)?;
                if stream.id != conflict.stream {
                    return None;
                }
                conflict.stream_tag = crate::canvas::stream_full_label(&editor.fs, stream);
                Some(conflict)
            });
        data.insert_temp(
            form_id(),
            FormState {
                conflict,
                ..FormState::default()
            },
        );
    });
}

/// Use the actual topology rejection from the specification command. This
/// also covers ports whose indices would change when another count changes.
pub(in crate::panels) fn finish(
    ui: &Ui,
    editor: &Editor,
    unit: &Unit,
    result: Result<(), SpecChangeError>,
) -> Option<StreamId> {
    let mut state = ui.data_mut(|data| data.remove_temp::<FormState>(form_id()))?;
    if let Some(field) = state.changed {
        state.conflict = match result {
            Err(SpecChangeError::ConnectedPortRemoved(port)) => editor
                .fs
                .stream_at(port)
                .zip(unit.ports().get(port.port))
                .map(|(stream, spec)| Conflict {
                    field,
                    port,
                    port_label: spec.label(),
                    stream: stream.id,
                    stream_tag: crate::canvas::stream_full_label(&editor.fs, stream),
                }),
            _ => None,
        };
        ui.request_repaint();
    }
    if state.conflict.is_some() {
        let key = storage(ui, editor, unit);
        ui.data_mut(|data| data.insert_temp(key, state.conflict));
    }
    state.open_stream
}

pub(super) fn field(
    ui: &mut Ui,
    label: &'static str,
    count: &mut u16,
    range: RangeInclusive<u16>,
) -> bool {
    let (response, changed) = super::count_input(ui, label, count, range);
    let Some(mut state) = ui.data_mut(|data| data.remove_temp::<FormState>(form_id())) else {
        return changed;
    };
    if changed {
        state.changed = Some(label);
    }
    if let Some(conflict) = state
        .conflict
        .as_ref()
        .filter(|conflict| conflict.field == label)
    {
        let theme = Theme::for_ui(ui);
        ui.label("");
        ui.vertical(|ui| {
            let message = format!(
                "Port {} is connected to {}.",
                conflict.port_label, conflict.stream_tag
            );
            let notice = ui.label(RichText::new(&message).color(theme.error));
            ui.ctx()
                .accesskit_node_builder(notice.id, |node| node.set_live(Live::Polite));
            engineering_desktop_style::fields::describe(
                ui,
                &response,
                super::DefaultFields::role(ui, super::count_default_field(label)),
                Some(&message),
            );
            let link = ui.link(format!("Open stream {}", conflict.stream_tag));
            theme.focus_outline(ui, &link, -1.0);
            if link.gained_focus() {
                link.scroll_to_me(None);
            }
            if link.clicked() {
                state.open_stream = Some(conflict.stream);
            }
        });
        ui.end_row();
    }
    ui.data_mut(|data| data.insert_temp(form_id(), state));
    changed
}
