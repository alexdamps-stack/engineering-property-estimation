//! Shared typography and control sizing for Engineering Tools desktop apps.

use egui::{FontId, Style, TextStyle, vec2};

const CONTROL_HEIGHT: f32 = 22.0;
const BODY_SIZE: f32 = 13.0;

pub fn apply(style: &mut Style) {
    for (role, font) in [
        (TextStyle::Small, FontId::proportional(11.0)),
        (TextStyle::Body, FontId::proportional(BODY_SIZE)),
        (TextStyle::Button, FontId::proportional(BODY_SIZE)),
        (TextStyle::Monospace, FontId::monospace(BODY_SIZE)),
        (TextStyle::Heading, FontId::proportional(16.0)),
    ] {
        style.text_styles.insert(role, font);
    }
    style.drag_value_text_style = TextStyle::Monospace;
    style.spacing.item_spacing = vec2(6.0, 4.0);
    style.spacing.button_padding = vec2(6.0, 2.0);
    style.spacing.interact_size = vec2(64.0, CONTROL_HEIGHT);
}

pub mod commands;
pub mod dialog;
