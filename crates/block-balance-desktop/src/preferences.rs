use eframe::egui::{Context, Id};
use engineering_desktop_style::{
    dialog::DialogFocus,
    preferences::{Appearance, preferences_dialog, show_appearance},
    theme::ThemePreset,
};

#[derive(Default)]
pub struct Preferences {
    pub theme: Option<ThemePreset>,
    pub appearance: Appearance,
}

impl Preferences {
    pub fn load(storage: Option<&dyn eframe::Storage>) -> Self {
        Self {
            theme: ThemePreset::load(storage),
            appearance: storage.map(Appearance::load).unwrap_or_default(),
        }
    }

    pub fn save(&self, storage: &mut dyn eframe::Storage) {
        ThemePreset::save(self.theme, storage);
        self.appearance.save(storage);
    }

    pub fn show(&mut self, ctx: &Context, focus: &mut DialogFocus) -> bool {
        let before = self.appearance;
        let theme = self.theme;
        let id = Id::unique("preferences_window");
        let mut reset = false;
        let response = preferences_dialog(
            ctx,
            id,
            |ui| show_appearance(ui, &mut self.theme, &mut self.appearance),
            |ui, ()| {
                ui.horizontal(|ui| {
                    reset = ui.button("Restore defaults").clicked();
                    let close = ui.button("Close");
                    focus.initial(ui, &close);
                    if close.clicked() {
                        ui.close();
                    }
                });
            },
        );
        if reset {
            *self = Self::default();
        }
        if before.scale != self.appearance.scale {
            self.appearance.apply_scale(ctx);
        }
        if before != self.appearance || theme != self.theme {
            ctx.request_repaint();
        }
        response.should_close()
    }
}
