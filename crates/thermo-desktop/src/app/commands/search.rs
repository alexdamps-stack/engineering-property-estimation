use std::borrow::Cow;

use eframe::egui::{
    self, Align, Button, Context, FocusDirection, Id, Key, Modal, Modifiers, Response, ScrollArea,
    Sense, TextEdit, Ui,
    accesskit::{Live, Role, Toggled},
};

use super::{Check, CommandId, FlowsheetApp};
use crate::{canvas, canvas_dialog::selection_items, editor::Selection, ui_style};

pub(in crate::app) struct SearchDialog {
    query: String,
    selected: usize,
    return_focus: Option<Id>,
    entering: bool,
    closing: Option<Outcome>,
}

#[derive(Clone, Copy)]
enum Outcome {
    Dismiss,
    Run(Target),
}

#[derive(Clone, Copy)]
enum Target {
    Command(CommandId),
    Existing(Selection),
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Group {
    Commands,
    UnitKinds,
    Existing,
}

impl Group {
    fn label(self) -> &'static str {
        match self {
            Self::Commands => "Commands",
            Self::UnitKinds => "Unit kinds",
            Self::Existing => "Existing tags and streams",
        }
    }
}

impl Target {
    fn group(self) -> Group {
        match self {
            Self::Command(CommandId::Insert(_)) => Group::UnitKinds,
            Self::Command(_) => Group::Commands,
            Self::Existing(_) => Group::Existing,
        }
    }
}

struct SearchResult {
    target: Target,
    label: Cow<'static, str>,
    disabled: Option<String>,
    shortcut: Option<String>,
    check: Check,
}

pub(in crate::app) fn show_search(app: &mut FlowsheetApp, ctx: &Context) {
    let Some(mut search) = app.search_dialog.take() else {
        return;
    };
    if let Some(outcome) = search.closing {
        // Restore focus after the first frame without the modal.
        ctx.memory_mut(|mem| {
            if let Some(id) = search.return_focus {
                mem.request_focus(id);
            } else if let Some(id) = mem.focused() {
                mem.surrender_focus(id);
            }
        });
        match outcome {
            Outcome::Dismiss => {}
            Outcome::Run(Target::Command(id)) => {
                let command = id.command();
                if command.disabled_reason(app).is_none() {
                    command.execute(app, ctx, search.return_focus);
                }
            }
            Outcome::Run(Target::Existing(target)) => app.reveal_selection(target),
        }
        ctx.request_repaint();
    } else {
        search.show(app, ctx);
        app.search_dialog = Some(search);
    }
}

impl SearchDialog {
    pub(super) fn new(return_focus: Option<Id>) -> Self {
        Self {
            query: String::new(),
            selected: 0,
            return_focus,
            entering: true,
            closing: None,
        }
    }

    pub(in crate::app) fn is_open(&self) -> bool {
        self.closing.is_none()
    }

    fn show(&mut self, app: &mut FlowsheetApp, ctx: &Context) {
        let id = Id::unique("command_search");
        let area = Modal::default_area(id)
            .role(Role::Dialog)
            .accessible_name("Command search");
        let dialog = Modal::new(id)
            .area(area)
            .show(ctx, |ui| self.content(app, ui));
        let rect = dialog.response.rect;
        ctx.accesskit_node_builder(id, |node| {
            node.set_modal();
            node.set_bounds(egui::accesskit::Rect::new(
                rect.left().into(),
                rect.top().into(),
                rect.right().into(),
                rect.bottom().into(),
            ));
        });
        self.closing = dialog
            .inner
            .or_else(|| dialog.should_close().then_some(Outcome::Dismiss));
        if self.closing.is_some() {
            ctx.request_repaint();
        }
    }

    fn content(&mut self, app: &mut FlowsheetApp, ui: &mut Ui) -> Option<Outcome> {
        let viewport = ui.ctx().content_rect();
        ui.set_width((viewport.width() - 32.0).clamp(120.0, 440.0));
        ui.heading("Command search");
        let field_id = ui.make_persistent_id("query");
        let (up, down, enter) = if ui.memory(|mem| mem.has_focus(field_id)) {
            let keys = ui.input_mut(|input| {
                (
                    input.count_and_consume_key(Modifiers::NONE, Key::ArrowUp),
                    input.count_and_consume_key(Modifiers::NONE, Key::ArrowDown),
                    input.consume_key(Modifiers::NONE, Key::Enter),
                )
            });
            if keys.0 + keys.1 > 0 {
                ui.memory_mut(|mem| mem.move_focus(FocusDirection::None));
            }
            keys
        } else {
            (0, 0, false)
        };
        let hint = "Search commands, unit kinds, and tags";
        let field = ui.add(
            TextEdit::singleline(&mut self.query)
                .id(field_id)
                .hint_text(hint)
                .desired_width(f32::INFINITY)
                .return_key(None),
        );
        let entering = !ui.is_sizing_pass() && std::mem::take(&mut self.entering);
        if entering {
            field.request_focus();
        }

        let matches = results(app, ui.ctx(), &self.query);
        if field.changed() {
            self.selected = 0;
        }
        self.selected = self
            .selected
            .saturating_add(down)
            .saturating_sub(up)
            .min(matches.len().saturating_sub(1));
        let scroll = entering || field.changed() || up + down > 0;
        let (clicked, active) = ScrollArea::vertical()
            .max_height((viewport.height() - 140.0).clamp(54.0, 310.0))
            .auto_shrink([false, false])
            .show(ui, |ui| self.list(ui, &matches, scroll))
            .inner;
        ui.ctx().accesskit_node_builder(field.id, |node| {
            node.set_label(hint);
            if let Some(active) = active {
                node.set_active_descendant(active.accesskit_id());
            }
        });

        let count = matches.len();
        let noun = if count == 1 { "result" } else { "results" };
        let close = ui
            .horizontal(|ui| {
                let count = format!("{count} {noun}");
                let status = ui.label(&count);
                ui.ctx().accesskit_node_builder(status.id, |node| {
                    node.set_role(Role::Status);
                    node.set_live(Live::Polite);
                    node.set_label(count);
                    node.clear_value();
                });
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    ui.button("Close").clicked()
                })
                .inner
            })
            .inner;
        let chosen = clicked.or_else(|| {
            matches
                .get(self.selected)
                .filter(|result| enter && result.disabled.is_none())
                .map(|result| result.target)
        });
        if close {
            Some(Outcome::Dismiss)
        } else {
            chosen.map(Outcome::Run)
        }
    }

    fn list(
        &self,
        ui: &mut Ui,
        matches: &[SearchResult],
        scroll: bool,
    ) -> (Option<Target>, Option<Id>) {
        ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
            node.set_role(Role::List);
            node.set_label("Search results");
        });
        let mut group = None;
        let mut clicked = None;
        let mut active = None;
        for (index, result) in matches.iter().enumerate() {
            let next_group = result.target.group();
            if group != Some(next_group) {
                if group.is_some() {
                    ui.add_space(6.0);
                }
                ui.strong(next_group.label());
                group = Some(next_group);
            }
            let selected = self.selected == index;
            let row = result.show(ui, selected);
            if selected {
                active = Some(row.id);
                if scroll {
                    row.scroll_to_me(None);
                }
            }
            if row.clicked() {
                clicked = Some(result.target);
            }
        }
        (clicked, active)
    }
}

impl SearchResult {
    fn show(&self, ui: &mut Ui, selected: bool) -> Response {
        let state = match self.check {
            Check::None => None,
            Check::Checkbox(true) => Some((true, "Checked")),
            Check::Checkbox(false) => Some((false, "Unchecked")),
            Check::Radio(true) => Some((true, "On")),
            Check::Radio(false) => Some((false, "Off")),
        };
        let mut label = self.label.to_string();
        let mut description = self.target.group().label().to_owned();
        if let Some((_, state)) = state {
            label.push_str(" · ");
            label.push_str(state);
            description.push_str(". ");
            description.push_str(state);
        }
        if let Some(reason) = &self.disabled {
            label.push('\n');
            label.push_str(reason);
            description.push_str(". ");
            description.push_str(reason);
        }
        let mut button = Button::selectable(selected, ui_style::button_text(ui, &label))
            .min_size(egui::vec2(
                ui.available_width(),
                ui.spacing().interact_size.y,
            ))
            .sense(Sense::CLICK)
            .wrap();
        if let Some(shortcut) = &self.shortcut {
            button = button.shortcut_text(shortcut);
        }
        if selected && self.disabled.is_some() {
            button = button.stroke(ui.visuals().selection.stroke);
        }
        let row = ui.add_enabled(self.disabled.is_none(), button);
        ui.ctx().accesskit_node_builder(row.id, |node| {
            node.set_role(Role::ListItem);
            node.set_label(self.label.as_ref());
            node.set_description(description);
            node.set_selected(selected);
            if let Some((checked, _)) = state {
                node.set_toggled(if checked {
                    Toggled::True
                } else {
                    Toggled::False
                });
            }
            if let Some(shortcut) = &self.shortcut {
                node.set_keyboard_shortcut(shortcut.as_str());
            }
        });
        row
    }
}

fn results(app: &mut FlowsheetApp, ctx: &Context, query: &str) -> Vec<SearchResult> {
    let query = query.to_lowercase();
    let terms: Vec<_> = words(&query).collect();
    let mut ranked = Vec::new();
    for id in CommandId::all()
        .into_iter()
        .chain(super::utility_profile_commands(&app.editor))
    {
        let command = id.command();
        let label = command.menu_label(&app.editor);
        let key = label.to_lowercase();
        let rank = match_rank(&terms, &key).or_else(|| {
            let aliases = id.specialist_search_terms();
            if aliases.is_empty() {
                return None;
            }
            match_rank(&terms, aliases)
                .or_else(|| match_rank(&terms, &format!("{key} {aliases}")))
                .map(|rank| rank + 2)
        });
        if let Some(rank) = rank {
            ranked.push((
                rank,
                key,
                SearchResult {
                    target: Target::Command(id),
                    label,
                    disabled: command.disabled_reason(app),
                    shortcut: command.shortcut_labels(ctx),
                    check: command.check(app),
                },
            ));
        }
    }

    let stream_tags = canvas::stream_tag_names(&app.editor.fs);
    for (item, name, kind) in selection_items(&app.editor) {
        let extra = match item {
            Selection::Stream(id) if stream_tags[&id] != name => {
                format!("{} · {kind}", stream_tags[&id])
            }
            _ => kind.to_owned(),
        };
        let label = format!("{name} ({extra})");
        let key = label.to_lowercase();
        if let Some(rank) = match_rank(&terms, &key) {
            ranked.push((
                rank,
                key,
                SearchResult {
                    target: Target::Existing(item),
                    label: label.into(),
                    disabled: None,
                    shortcut: None,
                    check: Check::None,
                },
            ));
        }
    }
    ranked.sort_by(|(a_rank, a_key, a), (b_rank, b_key, b)| {
        (a.target.group(), a_rank, a_key).cmp(&(b.target.group(), b_rank, b_key))
    });
    ranked.into_iter().map(|(_, _, result)| result).collect()
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
}

fn match_rank(terms: &[&str], label: &str) -> Option<u8> {
    if terms.is_empty() {
        return Some(0);
    }
    let mut rank = 0;
    for term in terms {
        if words(label).any(|word| word.starts_with(term)) {
            continue;
        }
        if !words(label).any(|word| word.contains(term)) {
            return None;
        }
        rank = 2;
    }
    if rank == 0
        && !words(label)
            .zip(terms)
            .all(|(word, term)| word.starts_with(term))
    {
        rank = 1;
    }
    Some(rank)
}

#[cfg(test)]
mod tests {
    use super::{match_rank, words};

    #[test]
    fn word_matches_rank_leading_prefixes_before_other_prefixes_and_substrings() {
        let terms: Vec<_> = words("stream tab").collect();
        assert_eq!(match_rank(&terms, "stream table"), Some(0));
        assert_eq!(match_rank(&terms, "show in stream table"), Some(1));
        assert_eq!(match_rank(&terms, "downstream table"), Some(2));
        assert_eq!(match_rank(&terms, "stream phase"), None);
    }
}
