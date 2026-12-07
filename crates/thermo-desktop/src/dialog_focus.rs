//! Accessible names and focus handoff for dialogs and auxiliary windows.

use eframe::egui::{
    Context, Event, FocusDirection, Id, Key, LayerId, Modal, ModalResponse, Modifiers, Popup,
    Response, Ui,
};
use engineering_desktop_style::dialog::{DialogFocus, name_dialog};

pub(crate) fn modal<T>(
    ctx: &Context,
    id: Id,
    name: &str,
    content: impl FnOnce(&mut Ui) -> T,
) -> ModalResponse<T> {
    let dialog = Modal::new(id).show(ctx, |ui| {
        if !Popup::is_any_open(ctx) {
            wrap_tab(ui);
        }
        content(ui)
    });
    name_dialog(ctx, id, name, true);
    dialog
}

fn tab_edges_id(ui: &Ui) -> Id {
    ui.layer_id().id.with("dialog tab edges")
}

pub(crate) fn tab_edges(ui: &Ui, first: &Response, last: &Response) {
    let id = tab_edges_id(ui);
    ui.data_mut(|data| data.insert_temp(id, (first.id, last.id)));
}

fn wrap_tab(ui: &Ui) {
    let Some((first, last)) = ui.data(|data| data.get_temp::<(Id, Id)>(tab_edges_id(ui))) else {
        return;
    };
    let Some(focused) = ui.memory(|mem| mem.focused()) else {
        return;
    };
    let target = ui.input_mut(|input| {
        let (index, target) = input.events.iter().enumerate().find_map(|(index, event)| {
            let Event::Key {
                key: Key::Tab,
                pressed: true,
                modifiers,
                ..
            } = event
            else {
                return None;
            };
            if focused == first && modifiers.shift_only() {
                Some((index, last))
            } else if focused == last && modifiers.is_none() {
                Some((index, first))
            } else {
                None
            }
        })?;
        input.events.remove(index);
        Some(target)
    });
    if let Some(target) = target {
        ui.memory_mut(|mem| {
            mem.move_focus(FocusDirection::None);
            mem.request_focus(target);
        });
    }
}

pub(crate) fn name_window(ctx: &Context, id: Id, name: &str) {
    name_dialog(ctx, id, name, false);
}

pub(crate) fn initial(ui: &Ui, response: &Response, entering: &mut bool) {
    if ui.is_enabled() && !ui.is_sizing_pass() && std::mem::take(entering) {
        response.request_focus();
        ui.request_repaint();
    }
}

const RETURN_FOCUS: &str = "desktop_dialog_focus_return";
const LAST_FOCUS: &str = "desktop_last_keyboard_focus";

pub(crate) fn restore(ctx: &Context, opener: Option<Id>) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|data| data.insert_temp(Id::unique(RETURN_FOCUS), (pass, opener)));
    ctx.request_repaint();
}

pub(crate) fn finish_frame(ctx: &Context, fallback: Option<Id>, blocked: bool) {
    let restore_id = Id::unique(RETURN_FOCUS);
    if !blocked
        && let Some((closed_pass, opener)) =
            ctx.data(|data| data.get_temp::<(u64, Option<Id>)>(restore_id))
        && closed_pass < ctx.cumulative_pass_nr()
    {
        ctx.data_mut(|data| data.remove::<(u64, Option<Id>)>(restore_id));
        let opener = opener.filter(|&id| {
            ctx.has_accesskit_node(id)
                || fallback.is_none_or(|fallback| !ctx.has_accesskit_node(fallback))
        });
        DialogFocus::new(opener).restore(ctx, fallback);
    }
    let focused = ctx.memory(|mem| mem.focused());
    ctx.data_mut(|data| data.insert_temp(Id::unique(LAST_FOCUS), focused));
}

pub(crate) fn previous_focus(ctx: &Context) -> Option<Id> {
    ctx.data(|data| data.get_temp::<Option<Id>>(Id::unique(LAST_FOCUS)))
        .flatten()
}

pub(crate) fn window_escape(ctx: &Context, layer: LayerId, popup_was_open: bool) -> bool {
    !popup_was_open
        && !Popup::is_any_open(ctx)
        && previous_focus(ctx)
            .and_then(|id| ctx.read_response(id))
            .is_some_and(|response| response.layer_id == layer)
        && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape))
}
