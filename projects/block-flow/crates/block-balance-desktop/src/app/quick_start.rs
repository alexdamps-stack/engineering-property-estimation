use eframe::egui::{self, Key, Modifiers, ScrollArea};
use engineering_desktop_style::dialog::{modal, tab_edges};

use super::App;

const GUIDE: &str = include_str!("../../../../docs/quick-start.md");

impl App {
    pub(super) fn show_quick_start(&mut self, ctx: &egui::Context) {
        let Some(mut focus) = self.quick_start_focus.take() else {
            return;
        };
        let size = ctx.content_rect().size();
        let dialog = modal(ctx, egui::Id::unique("quick_start"), "Quick start", |ui| {
            ui.set_width((size.x - 48.0).clamp(120.0, 560.0));
            ui.heading("Quick start");
            let height = (size.y - 100.0).clamp(60.0, 420.0);
            ScrollArea::vertical().max_height(height).show(ui, |ui| {
                let scroll = ui.input_mut(|input| {
                    if input.consume_key(Modifiers::NONE, Key::PageDown) {
                        -height
                    } else if input.consume_key(Modifiers::NONE, Key::PageUp) {
                        height
                    } else {
                        0.0
                    }
                });
                if scroll != 0.0 {
                    ui.scroll_with_delta(egui::vec2(0.0, scroll));
                }
                for line in GUIDE.lines().skip(1).filter(|line| !line.is_empty()) {
                    if let Some(heading) = line.strip_prefix("## ") {
                        ui.heading(heading);
                    } else {
                        ui.label(line);
                    }
                }
            });
            let close = ui.button("Close guide");
            focus.initial(ui, &close);
            tab_edges(ui, &close, &close);
            close.clicked()
        });
        if dialog.inner || dialog.should_close() {
            self.restore_focus = Some(focus);
            ctx.request_repaint();
        } else {
            self.quick_start_focus = Some(focus);
        }
    }
}
