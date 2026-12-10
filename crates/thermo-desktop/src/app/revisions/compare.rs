use std::collections::HashMap;

use eframe::egui::{self, RichText, ScrollArea, TextEdit, Ui};
use flowsheet_project::revision_diff::{RevisionChange, RevisionChangeKind, compare_projects};

mod values;

use super::{Action, FlowsheetApp, RevisionDialog, Screen};
use crate::{symbols::Theme, units::UnitDisplay};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Endpoint {
    Revision(u64),
    // The draft sorts after every saved revision.
    Draft,
}

impl Endpoint {
    fn label(self) -> String {
        match self {
            Self::Revision(number) => format!("Revision {number}"),
            Self::Draft => "Current draft".into(),
        }
    }

    fn in_sentence(self) -> String {
        match self {
            Self::Revision(number) => format!("revision {number}"),
            Self::Draft => "the current draft".into(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Comparison {
    from: Endpoint,
    to: Endpoint,
}

impl Comparison {
    fn chronological(first: Endpoint, second: Endpoint) -> Self {
        Self {
            from: first.min(second),
            to: first.max(second),
        }
    }

    pub(super) fn saved(first: u64, second: u64) -> Self {
        Self::chronological(Endpoint::Revision(first), Endpoint::Revision(second))
    }

    pub(super) fn draft(number: u64) -> Self {
        Self::chronological(Endpoint::Revision(number), Endpoint::Draft)
    }

    pub(super) fn title(self) -> &'static str {
        if [self.from, self.to].contains(&Endpoint::Draft) {
            "Compare with current draft"
        } else {
            "Compare saved revisions"
        }
    }
}

impl FlowsheetApp {
    pub(super) fn set_comparison(
        &self,
        view: &mut RevisionDialog,
        comparison: Comparison,
    ) -> Result<(), String> {
        let load = |endpoint| match endpoint {
            Endpoint::Revision(number) => self
                .revision_store()?
                .load_revision(number)
                .map_err(|error| error.to_string()),
            Endpoint::Draft => self
                .editor
                .to_project()
                .ok_or_else(|| "The current draft has no property package.".into()),
        };
        let changes = compare_projects(&load(comparison.from)?, &load(comparison.to)?);
        view.switch_to(Screen::Compare(comparison));
        view.changes = changes;
        Ok(())
    }
}

impl RevisionDialog {
    pub(super) fn compare(
        &mut self,
        ui: &mut Ui,
        app: &FlowsheetApp,
        pair: Comparison,
    ) -> Option<Action> {
        let history = app.observed_history().ok()?;
        let choices = std::iter::once(Endpoint::Draft).chain(
            history
                .revisions
                .iter()
                .rev()
                .map(|record| Endpoint::Revision(record.number)),
        );
        let mut selected = pair;
        let swap = ui
            .horizontal_wrapped(|ui| {
                picker(ui, "From", &mut selected.from, pair.to, choices.clone());
                picker(ui, "To", &mut selected.to, pair.from, choices);
                ui.button("Swap direction").clicked()
            })
            .inner;
        ui.label(format!(
            "Changes from {} to {}",
            pair.from.in_sentence(),
            pair.to.in_sentence()
        ));
        ui.horizontal(|ui| {
            let label = ui.label("Filter changes");
            ui.add(TextEdit::singleline(&mut self.change_filter).desired_width(200.0))
                .labelled_by(label.id);
        });
        grouped_changes(ui, &self.changes, &self.change_filter, app.editor.display());
        if swap {
            Some(Action::SetComparison(Comparison {
                from: pair.to,
                to: pair.from,
            }))
        } else {
            (selected != pair).then(|| {
                Action::SetComparison(Comparison::chronological(selected.from, selected.to))
            })
        }
    }
}

fn picker(
    ui: &mut Ui,
    label: &str,
    selected: &mut Endpoint,
    opposite: Endpoint,
    choices: impl Iterator<Item = Endpoint>,
) {
    ui.horizontal(|ui| {
        let label_text = ui.label(label);
        egui::ComboBox::from_id_salt(("comparison endpoint", label))
            .selected_text(selected.label())
            .width(130.0)
            .show_ui(ui, |ui| {
                for choice in choices.filter(|choice| *choice != opposite) {
                    ui.selectable_value(selected, choice, choice.label());
                }
            })
            .response
            .labelled_by(label_text.id);
    });
}

struct ChangeRow {
    label: String,
    values: Option<[String; 2]>,
    kind: RevisionChangeKind,
}

impl ChangeRow {
    fn new(change: &RevisionChange, units: UnitDisplay) -> Self {
        let kind = change.kind;
        if let Some(label) = change.presence_label() {
            return Self {
                label,
                values: None,
                kind,
            };
        }
        let (field, values) = values::display(change, units);
        Self {
            label: format!("{}: {field}", kind.label()),
            values: Some(values),
            kind,
        }
    }

    fn matches(&self, filter: &str) -> bool {
        self.label.to_lowercase().contains(filter)
            || self
                .values
                .iter()
                .flatten()
                .any(|value| value.to_lowercase().contains(filter))
    }

    fn show(&self, ui: &mut Ui, theme: &Theme) {
        let color = match self.kind {
            RevisionChangeKind::Added => theme.ok,
            RevisionChangeKind::Removed => theme.error,
            RevisionChangeKind::Changed => theme.warning,
        };
        ui.label(RichText::new(&self.label).color(color).strong());
        if let Some([before, after]) = &self.values {
            change_values(ui, "From", "To", before, after);
        }
    }
}

fn change_count(count: usize) -> String {
    if count == 1 {
        "1 change".to_owned()
    } else {
        format!("{count} changes")
    }
}

fn grouped_changes(ui: &mut Ui, changes: &[RevisionChange], filter: &str, units: UnitDisplay) {
    if changes.is_empty() {
        ui.label("No differences.");
        return;
    }

    let filter = filter.trim().to_lowercase();
    let mut groups = Vec::<(&str, Vec<ChangeRow>)>::new();
    let mut group_index = HashMap::new();
    for change in changes {
        let row = ChangeRow::new(change, units);
        if filter.is_empty()
            || change.object.to_lowercase().contains(&filter)
            || change.field.to_lowercase().contains(&filter)
            || row.matches(&filter)
        {
            let index = *group_index.entry(change.identity).or_insert_with(|| {
                groups.push((&change.object, Vec::new()));
                groups.len() - 1
            });
            groups[index].1.push(row);
        }
    }

    let visible_count: usize = groups.iter().map(|(_, rows)| rows.len()).sum();
    if visible_count == 0 {
        ui.label("No changes match the filter.");
        return;
    }
    let count = if visible_count == changes.len() {
        change_count(visible_count)
    } else {
        format!("Showing {visible_count} of {} changes", changes.len())
    };
    ui.label(count);
    let theme = Theme::for_ui(ui);
    let height = (ui.ctx().content_rect().height() * 0.43).min(390.0);
    ScrollArea::vertical()
        .id_salt("grouped revision changes")
        .max_height(height)
        .show(ui, |ui| {
            for (index, (heading, rows)) in groups.iter().enumerate() {
                if index > 0 {
                    ui.separator();
                }
                if rows.len() == 1 && rows[0].values.is_none() {
                    ui.horizontal_wrapped(|ui| {
                        rows[0].show(ui, &theme);
                        ui.weak("(1 change)");
                    });
                    continue;
                }
                ui.horizontal_wrapped(|ui| {
                    ui.heading(*heading);
                    ui.weak(format!("({})", change_count(rows.len())));
                });
                for row in rows {
                    row.show(ui, &theme);
                    ui.add_space(4.0);
                }
            }
        });
}

fn change_values(ui: &mut Ui, from: &str, to: &str, before: &str, after: &str) {
    let value = |ui: &mut Ui, label, value: &str| {
        ui.small(label);
        ui.label(value);
    };
    if ui.available_width() >= 480.0 {
        ui.columns(2, |columns| {
            value(&mut columns[0], from, before);
            value(&mut columns[1], to, after);
        });
    } else {
        value(ui, from, before);
        value(ui, to, after);
    }
}

pub(super) fn changes(ui: &mut Ui, changes: &[RevisionChange]) {
    if changes.is_empty() {
        ui.label("No differences.");
        return;
    }
    ui.label(change_count(changes.len()));
    let height = (ui.ctx().content_rect().height() * 0.33).min(290.0);
    ScrollArea::vertical()
        .id_salt("revision changes")
        .max_height(height)
        .show(ui, |ui| {
            for change in changes {
                ui.label(RichText::new(format!("{} · {}", change.object, change.field)).strong());
                change_values(ui, "Before", "After", &change.before, &change.after);
                ui.separator();
            }
        });
}
