use block_balance::Id;
use eframe::egui::{
    self, Key, Modifiers, Pos2, Rect, Response, StrokeKind, Ui, Vec2, WidgetInfo,
    accesskit::{Action, Live, Role},
    vec2,
};

pub(crate) struct Item {
    pub id: Id,
    pub name: String,
    pub point: Pos2,
}

impl Item {
    fn widget(&self, canvas: egui::Id) -> egui::Id {
        canvas.with(self.id)
    }
}

pub(crate) struct MenuRequest {
    pub anchor: Pos2,
    pub keyboard: bool,
}

pub(crate) fn context_menu(
    ui: &Ui,
    response: &Response,
    items: &[Item],
    selected: &mut Option<Id>,
) -> Option<MenuRequest> {
    let ctx = ui.ctx();
    for id in std::iter::once(response.id).chain(items.iter().map(|item| item.widget(response.id)))
    {
        ctx.accesskit_node_builder(id, |node| {
            node.set_has_popup(egui::accesskit::HasPopup::Menu);
            node.add_action(Action::ShowContextMenu);
        });
    }
    if !keyboard_available(ui) {
        return None;
    }
    let focused = response.has_focus();
    if let Some(item) = items.iter().find(|item| {
        ui.input(|input| {
            input.has_accesskit_action_request(item.widget(response.id), Action::ShowContextMenu)
        })
    }) {
        *selected = Some(item.id);
    } else if !ui.input_mut(|input| {
        input.has_accesskit_action_request(response.id, Action::ShowContextMenu)
            || (focused
                && (input.consume_key(Modifiers::SHIFT, Key::F10)
                    || input.consume_key(Modifiers::NONE, Key::Menu)))
    }) {
        return None;
    }
    let visible = response.rect.intersect(ui.clip_rect()).shrink(4.0);
    Some(MenuRequest {
        anchor: items
            .iter()
            .find(|item| Some(item.id) == *selected)
            .map_or_else(|| visible.center(), |item| visible.clamp(item.point)),
        keyboard: true,
    })
}

pub(crate) fn keyboard_available(ui: &Ui) -> bool {
    !egui::Popup::is_any_open(ui.ctx()) && ui.memory(|mem| mem.is_above_modal_layer(ui.layer_id()))
}

pub(crate) fn navigate(
    ui: &Ui,
    canvas: egui::Id,
    items: &[Item],
    selected: &mut Option<Id>,
) -> bool {
    if !keyboard_available(ui) {
        return false;
    }
    if let Some(item) = items.iter().find(|item| {
        ui.input(|input| input.has_accesskit_action_request(item.widget(canvas), Action::Click))
    }) {
        ui.memory_mut(|mem| mem.request_focus(canvas));
        *selected = Some(item.id);
        return true;
    }
    // Handle travel before the canvas registers for egui's Tab navigation.
    // At either end, leave Tab available to move focus out of the canvas.
    if !ui.memory(|mem| mem.has_focus(canvas)) {
        return false;
    }
    let Some(reverse) = ui.input(|input| {
        input.events.iter().find_map(|event| match event {
            egui::Event::Key {
                key: Key::Tab,
                pressed: true,
                modifiers,
                ..
            } if !modifiers.any() || modifiers.shift_only() => Some(modifiers.shift),
            _ => None,
        })
    }) else {
        return false;
    };
    let next = match items.iter().position(|item| Some(item.id) == *selected) {
        Some(index) if reverse => index.checked_sub(1),
        Some(index) => Some(index + 1),
        None if reverse => items.len().checked_sub(1),
        None => Some(0),
    };
    let Some(item) = next.and_then(|index| items.get(index)) else {
        return false;
    };
    let modifiers = if reverse {
        Modifiers::SHIFT
    } else {
        Modifiers::NONE
    };
    ui.input_mut(|input| input.consume_key(modifiers, Key::Tab));
    ui.memory_mut(|mem| mem.move_focus(egui::FocusDirection::None));
    *selected = Some(item.id);
    ui.request_repaint();
    true
}

pub(crate) fn arrow_delta(ui: &Ui, step: f32, large_step: f32) -> Vec2 {
    let mut delta = Vec2::ZERO;
    for (key, direction) in [
        (Key::ArrowUp, vec2(0.0, -1.0)),
        (Key::ArrowDown, vec2(0.0, 1.0)),
        (Key::ArrowLeft, vec2(-1.0, 0.0)),
        (Key::ArrowRight, vec2(1.0, 0.0)),
    ] {
        for (modifiers, amount) in [(Modifiers::SHIFT, large_step), (Modifiers::NONE, step)] {
            let presses = ui.input_mut(|input| input.count_and_consume_key(modifiers, key));
            delta += direction * amount * presses as f32;
        }
    }
    if delta != Vec2::ZERO {
        ui.memory_mut(|mem| mem.move_focus(egui::FocusDirection::None));
    }
    delta
}

pub(crate) fn describe(
    ui: &mut Ui,
    canvas: &Response,
    name: &str,
    items: &[Item],
    selected: Option<Id>,
) {
    canvas.widget_info(|| WidgetInfo::labeled(Role::Canvas, true, name));
    let ctx = ui.ctx();
    let active = items.iter().find(|item| Some(item.id) == selected);
    let status = canvas.id.with("selection");
    ctx.accesskit_node_builder(canvas.id, |node| {
        if let Some(item) = active {
            node.set_description(item.name.clone());
        }
    });
    {
        let semantic = ui.new_child(egui::UiBuilder::new().accessibility_parent(canvas.id));
        for item in items {
            let rect = Rect::from_center_size(item.point, Vec2::splat(12.0));
            let response =
                semantic.interact(Rect::NOTHING, item.widget(canvas.id), egui::Sense::hover());
            response.widget_info(|| {
                WidgetInfo::selected(Role::Button, true, Some(item.id) == selected, &item.name)
            });
            semantic.ctx().accesskit_node_builder(response.id, |node| {
                node.add_action(Action::Click);
                node.set_bounds(egui::accesskit::Rect {
                    x0: rect.min.x.into(),
                    y0: rect.min.y.into(),
                    x1: rect.max.x.into(),
                    y1: rect.max.y.into(),
                });
            });
        }
        semantic.interact(Rect::NOTHING, status, egui::Sense::hover());
        semantic.ctx().accesskit_node_builder(status, |node| {
            node.set_role(Role::Status);
            node.set_live(Live::Polite);
            node.set_label(active.map_or("No canvas selection", |item| &item.name));
        });
    }
    if canvas.has_focus() {
        let outline = canvas.rect.intersect(ui.clip_rect()).shrink(2.0);
        ui.painter().rect_stroke(
            outline,
            3.0,
            ui.visuals().widgets.active.fg_stroke,
            StrokeKind::Inside,
        );
    }
}
