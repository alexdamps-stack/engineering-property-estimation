use egui::{Context, Id, Key, LayerId, Modifiers, Order, Popup, Response, Ui, accesskit::Role};

/// Initial and return focus for a dialog opened from an egui control.
#[derive(Clone, Copy, Default)]
pub struct DialogFocus {
    opener: Option<Id>,
    entering: bool,
}

impl DialogFocus {
    pub fn new(opener: Option<Id>) -> Self {
        Self {
            opener,
            entering: true,
        }
    }

    pub fn opener(self) -> Option<Id> {
        self.opener
    }

    pub fn initial(&mut self, ui: &Ui, response: &Response) {
        if self.entering && !ui.is_sizing_pass() {
            response.request_focus();
            self.entering = false;
        }
    }

    pub fn restore(self, ctx: &Context, fallback: Option<Id>) {
        let target = self
            .opener
            .filter(|&id| {
                ctx.read_response(id)
                    .is_some_and(|r| r.enabled() && r.sense.is_focusable())
            })
            .or(fallback);
        ctx.memory_mut(|mem| {
            if let Some(id) = target {
                mem.request_focus(id);
            } else if let Some(id) = mem.focused() {
                mem.surrender_focus(id);
            }
        });
        ctx.request_repaint();
    }
}

pub fn name_dialog(ctx: &Context, id: Id, title: &str, modal: bool) {
    ctx.accesskit_node_builder(id, |node| {
        node.set_role(Role::Dialog);
        node.set_label(title);
        if modal {
            node.set_modal();
        }
    });
}

/// Escape closes only the foremost tool window, after nested popups and modals.
pub fn escape_window(ctx: &Context, id: Id) -> bool {
    ctx.top_layer_id() == Some(LayerId::new(Order::Middle, id))
        && ctx.memory(|mem| mem.top_modal_layer().is_none())
        && !Popup::is_any_open(ctx)
        && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape))
}
