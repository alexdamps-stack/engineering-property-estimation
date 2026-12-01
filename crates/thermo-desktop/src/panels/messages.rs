//! Message list of the bottom panel.

use eframe::egui::{RichText, ScrollArea, Ui};
use flowsheet_core::{CalculationStatus, DiagnosticKind, StreamId, UnitId};
use flowsheet_project::Currency;

use super::status_style;
use crate::editor::{Editor, ItemStatus};
use crate::symbols::Theme;

/// One message in the list.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Message {
    pub(crate) unit: Option<UnitId>,
    pub(crate) field: Option<&'static str>,
    pub(crate) status: ItemStatus,
    pub(crate) text: String,
}

pub(crate) fn messages_of(ed: &mut Editor) -> Vec<Message> {
    let mut out = Vec::new();
    let fps = ed.fingerprints();
    if let Some(results) = &ed.results
        && let Some(r) = &results.recycle
    {
        // An unrelated deleted unit can be ignored, but the tear streams
        // must still exist and have current results for closure to apply.
        let current = results
            .units
            .keys()
            .filter(|id| ed.fs.unit(**id).is_some())
            .all(|id| results.unit_currency(*id, &fps) == Currency::Current)
            && r.tears.iter().all(|(id, _)| {
                results.stream_currency(&ed.fs, StreamId(*id), &fps) == Currency::Current
            });
        out.push(Message {
            unit: None,
            field: None,
            status: if current {
                ItemStatus::Solved
            } else {
                ItemStatus::Stale
            },
            text: format!(
                "Recycle {}: {} iterations, max scaled residual {:.2e}; tears {:?}",
                if current { "converged" } else { "result" },
                r.iterations,
                r.max_scaled_residual,
                r.tears
                    .iter()
                    .map(|(id, _)| format!("S{id}"))
                    .collect::<Vec<_>>()
            ),
        });
    }
    if let Some(f) = &ed.failure {
        out.push(Message {
            unit: f.unit,
            field: f.field,
            status: ItemStatus::Failed,
            text: format!("Solve failed: {}", f.message),
        });
    }
    if let Some(reason) = ed.package_solve_blocker() {
        out.push(Message {
            unit: None,
            field: None,
            status: ItemStatus::Underspecified,
            text: reason,
        });
    }
    for d in ed.fs.recycle_diagnostics() {
        let unit = match &d.kind {
            DiagnosticKind::UnconnectedPort(p) => Some(p.unit),
            DiagnosticKind::MissingSpecification(u, _)
            | DiagnosticKind::InvalidSpecification(u, _)
            | DiagnosticKind::InvalidBalanceReference(u)
            | DiagnosticKind::InvalidSetLink(u)
            | DiagnosticKind::InvalidAdjustLink(u)
            | DiagnosticKind::InvalidBalanceSolve(u) => Some(*u),
            DiagnosticKind::RecycleUnsupported(c) | DiagnosticKind::SetCycle(c) => {
                c.first().copied()
            }
            DiagnosticKind::NoFeed => None,
            DiagnosticKind::EnergyStreamMissing(p) => Some(p.unit),
            DiagnosticKind::EnergyOverspecified(s)
            | DiagnosticKind::EnergyUnderspecified(s)
            | DiagnosticKind::EnergyAgainstFlow(s) => ed.fs.stream(*s).map(|s| s.to.unit),
        };
        let field = match &d.kind {
            DiagnosticKind::MissingSpecification(_, fields) if fields.len() == 1 => Some(fields[0]),
            DiagnosticKind::InvalidSpecification(_, issue) => Some(issue.field),
            _ => None,
        };
        out.push(Message {
            unit,
            field,
            status: ItemStatus::Underspecified,
            text: d.message,
        });
    }
    // Drawn-only units (A17 palette items without a calculation yet) are
    // named before a solve, which would stop at the first of them.
    for u in ed.fs.units() {
        if let CalculationStatus::DrawnOnly(reason) = u.kind.calculation_status() {
            let issue = u
                .kind
                .issue()
                .map_or_else(String::new, |n| format!(" (#{n})"));
            out.push(Message {
                unit: Some(u.id),
                field: None,
                status: ItemStatus::Warning,
                text: format!(
                    "{}: {} {reason}{issue}; the flowsheet cannot be solved while it is placed.",
                    u.name, u.kind
                ),
            });
        }
    }
    for i in ed.input_issues() {
        out.push(Message {
            unit: Some(i.unit),
            field: None,
            status: ItemStatus::Underspecified,
            text: i.message,
        });
    }
    if let Some(r) = &ed.results {
        for (id, u) in &r.units {
            if ed.fs.unit(*id).is_none() || u.warnings.is_empty() {
                continue;
            }
            let current = r.unit_currency(*id, &fps) == Currency::Current;
            for w in &u.warnings {
                out.push(Message {
                    unit: Some(*id),
                    field: None,
                    status: if current {
                        ItemStatus::Warning
                    } else {
                        ItemStatus::Stale
                    },
                    text: format!("{}: {w}", ed.fs.unit(*id).map_or("?", |u| u.name.as_str())),
                });
            }
        }
    }
    out
}

pub(super) fn messages(ui: &mut Ui, items: &[Message]) -> Option<Message> {
    let theme = Theme::from_visuals(ui.visuals());
    ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            let mut activated = None;
            if items.is_empty() {
                ui.label(
                    RichText::new("No open items: topology and specifications are complete.")
                        .weak(),
                );
            }
            // Leave room for an outline above the first focusable message.
            ui.add_space(2.0);
            for m in items {
                let (glyph, label, color) = status_style(m.status, &theme);
                let text = match m.status {
                    ItemStatus::Solved | ItemStatus::Warning | ItemStatus::Stale => {
                        format!("{glyph} {label} · {}", m.text)
                    }
                    _ => format!("{glyph} {}", m.text),
                };
                let text = RichText::new(text).color(color);
                match m.unit {
                    Some(_) => {
                        let link = ui.link(text);
                        theme.focus_outline(ui, &link, -2.0);
                        if link.clicked() {
                            activated = Some(m.clone());
                        }
                    }
                    None => {
                        ui.label(text);
                    }
                }
            }
            activated
        })
        .inner
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::Selection;
    use flowsheet_core::UnitKind;
    use flowsheet_project::CubicVariantChoice;

    #[test]
    fn recycle_message_ignores_results_of_deleted_units() {
        let mut ed = Editor::default();
        ed.load_project(flowsheet_project::recycle_demonstration(
            CubicVariantChoice::PengRobinsonBostonMathias,
        ));
        ed.start_solve(None);
        ed.wait_for_solve();
        assert!(ed.failure.is_none(), "{:?}", ed.failure);
        let recycle = |ed: &mut Editor| {
            messages_of(ed)
                .into_iter()
                .find(|m| m.text.starts_with("Recycle"))
                .map(|m| m.status)
        };
        assert_eq!(recycle(&mut ed), Some(ItemStatus::Solved));
        // Delete a product sink: no remaining unit's inputs change.
        let product = ed
            .fs
            .units()
            .find(|u| u.kind == UnitKind::Product)
            .unwrap()
            .id;
        ed.selection = Some(Selection::Unit(product));
        ed.delete_selection();
        assert_eq!(recycle(&mut ed), Some(ItemStatus::Solved));

        // Removing all units leaves no unit result to mark stale, but
        // the recorded closure still refers to a deleted tear stream.
        let units: Vec<_> = ed.fs.units().map(|u| u.id).collect();
        for id in units {
            ed.selection = Some(Selection::Unit(id));
            ed.delete_selection();
        }
        assert_eq!(recycle(&mut ed), Some(ItemStatus::Stale));
    }
}
