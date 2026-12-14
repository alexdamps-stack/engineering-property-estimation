use eframe::egui::{
    self, Id, Key, Modifiers, Panel, Response, Sense, Stroke, StrokeKind, TextStyle, Ui,
    accesskit::Role, vec2,
};
use engineering_desktop_style::theme::Theme;

pub(super) fn show(ui: &mut Ui, labels: &[&str], selected: usize, enabled: bool) -> (usize, Id) {
    let frame = egui::Frame::new()
        .fill(ui.visuals().extreme_bg_color)
        .inner_margin(egui::Margin {
            left: 8,
            right: 8,
            top: 4,
            bottom: 0,
        });
    Panel::top("workspace tabs")
        .show_separator_line(false)
        .frame(frame)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                    node.set_role(Role::TabList);
                    node.set_label("Workspace");
                });
                if !enabled {
                    ui.disable();
                }

                let visuals = ui.visuals();
                let ink = visuals.text_color();
                let surface = visuals.panel_fill;
                let inactive = visuals.widgets.inactive.bg_fill;
                let border = visuals.widgets.noninteractive.bg_stroke;
                let outline = Stroke::new(1.0, visuals.weak_text_color());
                let theme = Theme::for_ui(ui);
                let heading = TextStyle::Heading.resolve(ui.style());
                let mut regular = TextStyle::Body.resolve(ui.style());
                regular.size = heading.size;
                let text: Vec<_> = labels
                    .iter()
                    .map(|&label| {
                        let semibold =
                            ui.painter()
                                .layout_no_wrap(label.into(), heading.clone(), ink);
                        let regular =
                            ui.painter()
                                .layout_no_wrap(label.into(), regular.clone(), ink);
                        // Keep the tab bounds steady when the label changes weight.
                        let size = semibold.size().max(regular.size());
                        (semibold, regular, size)
                    })
                    .collect();
                let text_width = text.iter().map(|(_, _, size)| size.x).sum::<f32>();
                let gaps = ui.spacing().item_spacing.x * (labels.len() - 1) as f32;
                let padding = ((ui.available_width() - text_width - gaps) / labels.len() as f32)
                    .clamp(8.0, 28.0);
                let responses: Vec<_> = labels
                    .iter()
                    .zip(&text)
                    .map(|(&label, &(_, _, size))| {
                        let size = (size + vec2(padding, 8.0)).max(vec2(0.0, 28.0));
                        let (_, response) = ui.allocate_exact_size(size, Sense::click());
                        response.widget_info(|| {
                            egui::WidgetInfo::labeled(Role::Tab, ui.is_enabled(), label)
                        });
                        response
                    })
                    .collect();
                let selected = navigate(ui, &responses, selected);
                let active = &responses[selected];

                let painter = ui.painter();
                let strip = ui.clip_rect();
                let baseline = active.rect.bottom() - border.width / 2.0;
                painter.hline(strip.left()..=active.rect.left(), baseline, border);
                painter.hline(active.rect.right()..=strip.right(), baseline, border);
                for (index, (response, (semibold, regular, _))) in
                    responses.iter().zip(text).enumerate()
                {
                    let is_active = index == selected;
                    let rect = response.rect;
                    let galley = if is_active { semibold } else { regular };
                    if is_active {
                        painter.rect_filled(rect, 0, surface);
                        painter.vline(rect.left() + border.width / 2.0, rect.y_range(), border);
                        painter.vline(rect.right() - border.width / 2.0, rect.y_range(), border);
                        painter.hline(
                            rect.x_range(),
                            rect.top() + 1.5,
                            Stroke::new(3.0, theme.select),
                        );
                    } else {
                        let fill = if response.hovered() {
                            theme.hover_fill
                        } else {
                            inactive
                        };
                        painter.rect(rect, 0, fill, outline, StrokeKind::Inside);
                    }
                    painter.galley(rect.center() - galley.size() / 2.0, galley, ink);
                    theme.focus_outline(ui, response, 3.0);
                    ui.ctx().accesskit_node_builder(response.id, |node| {
                        node.set_selected(is_active);
                    });
                }
                (selected, active.id)
            })
            .inner
        })
        .inner
}

fn navigate(ui: &Ui, responses: &[Response], selected: usize) -> usize {
    if ui.is_enabled()
        && let Some(index) = responses.iter().position(Response::has_focus)
    {
        let len = responses.len();
        let neighbor = ui.input_mut(|input| {
            if input.consume_key(Modifiers::NONE, Key::ArrowLeft) {
                Some((index + len - 1) % len)
            } else if input.consume_key(Modifiers::NONE, Key::ArrowRight) {
                Some((index + 1) % len)
            } else {
                None
            }
        });
        if let Some(neighbor) = neighbor {
            ui.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
            responses[neighbor].request_focus();
            return neighbor;
        }
    }
    responses
        .iter()
        .position(Response::clicked)
        .unwrap_or(selected)
}

pub(super) fn describe_panel(ui: &Ui, label: &str) {
    ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
        node.set_role(Role::TabPanel);
        node.set_label(label);
    });
}

#[cfg(test)]
mod tests {
    use engineering_desktop_style::theme::{
        MARK_CONTRAST, TEXT_CONTRAST, ThemePreset, contrast_ratio,
    };

    #[test]
    fn tab_labels_and_marks_have_contrast_in_every_theme() {
        for preset in ThemePreset::ALL {
            let mut visuals = preset.base().default_visuals();
            let theme = preset.style(&mut visuals);
            for fill in [
                visuals.panel_fill,
                visuals.widgets.inactive.bg_fill,
                theme.hover_fill,
            ] {
                assert!(
                    contrast_ratio(visuals.text_color(), fill) >= TEXT_CONTRAST,
                    "{preset:?}: label"
                );
                assert!(
                    contrast_ratio(theme.focus, fill) >= MARK_CONTRAST,
                    "{preset:?}: focus"
                );
            }
            assert!(
                contrast_ratio(theme.select, visuals.panel_fill) >= MARK_CONTRAST,
                "{preset:?}: selected"
            );
            assert!(
                contrast_ratio(visuals.weak_text_color(), visuals.extreme_bg_color)
                    >= MARK_CONTRAST,
                "{preset:?}: outline"
            );
        }
    }
}
