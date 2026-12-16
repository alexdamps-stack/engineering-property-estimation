//! Message list of the bottom panel.

use eframe::egui::{Color32, RichText, ScrollArea, TextFormat, TextStyle, Ui, text::LayoutJob};
use flowsheet_core::units::simple_logical::module_assembly::ModuleTarget;
use flowsheet_core::{
    CalculationStatus, Diagnostic, DiagnosticKind, ParticleField, PortMedium, PortRef,
    RecycleSolver, SpecProblem, StreamId, UnitId,
};
use flowsheet_project::{Currency, InputTarget};

use super::stream_table::write_delimited_row;
use super::{BottomPanelAction, status_style};
use crate::canvas::stream_full_label;
use crate::component_display::diagnostic_component_names;
use crate::editor::{Editor, ItemStatus};
use crate::solve::plain_diagnostic;
use crate::subflowsheet_solve;
use crate::symbols::Theme;

/// One message in the list.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Message {
    pub(crate) unit: Option<UnitId>,
    pub(crate) target: Option<MessageTarget>,
    pub(crate) module_target: Option<ModuleTarget>,
    status: ItemStatus,
    currency: Option<Currency>,
    pub(crate) text: String,
    recovery: Option<&'static str>,
    residual_history: Vec<String>,
    tears: Vec<(StreamId, String, bool)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum MessageTarget {
    Specification(&'static str),
    ParticlePopulation(usize, ParticleField),
    FeedComposition,
}

impl Message {
    fn earlier_failure(&self) -> bool {
        self.status == ItemStatus::Failed && self.currency == Some(Currency::Stale)
    }

    pub(crate) fn display_status(&self) -> ItemStatus {
        if self.currency == Some(Currency::Stale) {
            ItemStatus::Stale
        } else {
            self.status
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum MessageSeverity {
    Error,
    Warning,
    MissingInput,
    Information,
}

impl MessageSeverity {
    fn of(status: ItemStatus) -> Self {
        match status {
            ItemStatus::Failed => Self::Error,
            ItemStatus::Warning => Self::Warning,
            ItemStatus::Underspecified => Self::MissingInput,
            _ => Self::Information,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Error => "Error",
            Self::Warning => "Warning",
            Self::MissingInput => "Missing input",
            Self::Information => "Information",
        }
    }

    pub(crate) fn style(self, theme: &Theme) -> (&'static str, Color32) {
        let status = match self {
            Self::Error => ItemStatus::Failed,
            Self::Warning => ItemStatus::Warning,
            Self::MissingInput => ItemStatus::Underspecified,
            Self::Information => ItemStatus::Ready,
        };
        let (glyph, _, color) = status_style(status, theme);
        (glyph, color)
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct MessageCounts {
    errors: usize,
    warnings: usize,
    missing: usize,
}

impl MessageCounts {
    pub(crate) fn of(items: &[Message]) -> Self {
        let mut counts = Self::default();
        for item in items {
            match MessageSeverity::of(item.display_status()) {
                MessageSeverity::Error => counts.errors += 1,
                MessageSeverity::Warning => counts.warnings += 1,
                MessageSeverity::MissingInput => counts.missing += 1,
                MessageSeverity::Information => {}
            }
        }
        counts
    }

    fn error_label(self) -> String {
        format!(
            "{} error{}",
            self.errors,
            if self.errors == 1 { "" } else { "s" }
        )
    }

    fn warning_label(self) -> String {
        format!(
            "{} warning{}",
            self.warnings,
            if self.warnings == 1 { "" } else { "s" }
        )
    }

    fn missing_label(self) -> String {
        format!(
            "{} missing input{}",
            self.missing,
            if self.missing == 1 { "" } else { "s" }
        )
    }

    pub(crate) fn groups(self) -> [(MessageSeverity, String, String); 3] {
        let errors = self.error_label();
        let warnings = self.warning_label();
        [
            (MessageSeverity::Error, errors.clone(), errors),
            (MessageSeverity::Warning, warnings.clone(), warnings),
            (
                MessageSeverity::MissingInput,
                format!("{} to specify", self.missing),
                self.missing_label(),
            ),
        ]
    }

    pub(crate) fn tab_name(self) -> String {
        format!(
            "Messages, {}, {}, {}",
            self.error_label(),
            self.warning_label(),
            self.missing_label()
        )
    }

    pub(super) fn tab_text(self, ui: &Ui) -> LayoutJob {
        let mut job = LayoutJob::default();
        let theme = Theme::for_ui(ui);
        let font = TextStyle::Button.resolve(ui.style());
        job.append(
            "Messages",
            0.0,
            TextFormat::simple(font.clone(), Color32::PLACEHOLDER),
        );
        for (severity, count) in [
            (MessageSeverity::Error, self.errors),
            (MessageSeverity::Warning, self.warnings),
            (MessageSeverity::MissingInput, self.missing),
        ] {
            let (glyph, color) = severity.style(&theme);
            job.append(
                &format!("  {glyph} {count}"),
                0.0,
                TextFormat::simple(font.clone(), color),
            );
        }
        job
    }
}

#[derive(Clone, Copy)]
pub(crate) struct MessageFilter {
    errors: bool,
    warnings: bool,
    missing: bool,
}

impl Default for MessageFilter {
    fn default() -> Self {
        Self {
            errors: true,
            warnings: true,
            missing: true,
        }
    }
}

impl MessageFilter {
    pub(crate) fn only(severity: MessageSeverity) -> Self {
        Self {
            errors: matches!(severity, MessageSeverity::Error),
            warnings: matches!(severity, MessageSeverity::Warning),
            missing: matches!(severity, MessageSeverity::MissingInput),
        }
    }

    fn includes(self, message: &Message) -> bool {
        if message.earlier_failure() {
            return self.errors;
        }
        match MessageSeverity::of(message.display_status()) {
            MessageSeverity::Error => self.errors,
            MessageSeverity::Warning => self.warnings,
            MessageSeverity::MissingInput => self.missing,
            MessageSeverity::Information => self.errors && self.warnings && self.missing,
        }
    }
}

pub(crate) fn messages_tsv(items: &[Message], filter: MessageFilter) -> String {
    let mut out = String::new();
    write_delimited_row(&mut out, '\t', ["Severity", "Status", "Message"]);
    for item in items.iter().filter(|item| filter.includes(item)) {
        let status = match item.currency {
            Some(Currency::Current) => "Current",
            Some(Currency::Stale) if item.earlier_failure() => "Earlier attempt",
            Some(Currency::Stale) => "Stale (recalculate)",
            _ => "",
        };
        let mut text = if item.tears.is_empty() {
            item.text.clone()
        } else {
            let tags: Vec<_> = item.tears.iter().map(|(_, tag, _)| tag.as_str()).collect();
            format!("{} Tear streams: {}", item.text, tags.join(", "))
        };
        if let Some(detail) = item.recovery {
            text.push_str(" Automatic solver recovery. ");
            text.push_str(detail);
        }
        if !item.residual_history.is_empty() {
            text.push_str(" Residual history. ");
            text.push_str(&item.residual_history.join(" | "));
        }
        write_delimited_row(
            &mut out,
            '\t',
            [MessageSeverity::of(item.status).label(), status, &text],
        );
    }
    out
}

fn recycle_methods(
    requested: Option<RecycleSolver>,
    final_solver: Option<RecycleSolver>,
    fallbacks: &[RecycleSolver],
    before_acceleration: bool,
) -> String {
    let label = |solver: Option<RecycleSolver>| solver.map_or("Unavailable", RecycleSolver::label);
    let mut text = format!(
        " Requested {}. Final method {}.",
        label(requested),
        label(final_solver)
    );
    if before_acceleration {
        text.push_str(" Closed before acceleration.");
    }
    if !fallbacks.is_empty() {
        let labels: Vec<_> = fallbacks.iter().map(|solver| solver.label()).collect();
        text.push_str(&format!(" Fallbacks to {}.", labels.join(", then ")));
    }
    text
}

fn tear_links(ed: &Editor, ids: impl Iterator<Item = StreamId>) -> Vec<(StreamId, String, bool)> {
    ids.map(|id| {
        let stream = ed.fs.stream(id);
        (
            id,
            stream.map_or_else(
                || id.to_string(),
                |stream| stream_full_label(&ed.fs, stream),
            ),
            stream.is_some(),
        )
    })
    .collect()
}

fn diagnostic_text(ed: &Editor, diagnostic: &Diagnostic) -> String {
    let stream = match diagnostic.kind {
        DiagnosticKind::EnergyOverspecified(id)
        | DiagnosticKind::EnergyUnderspecified(id)
        | DiagnosticKind::EnergyAgainstFlow(id) => ed.fs.stream(id).map(|stream| (stream, false)),
        DiagnosticKind::InvalidSpecification(id, issue)
            if issue.problem == SpecProblem::NotAvailableForKind =>
        {
            ed.fs.unit(id).and_then(|unit| {
                unit.ports().iter().enumerate().find_map(|(index, port)| {
                    if port.medium == PortMedium::Energy
                        && port.name == issue.field
                        && port.unavailable_reason.is_some()
                    {
                        ed.fs
                            .stream_at(PortRef::new(id, index))
                            .map(|stream| (stream, true))
                    } else {
                        None
                    }
                })
            })
        }
        _ => None,
    };
    let Some((stream, disconnect)) = stream else {
        return diagnostic.message.clone();
    };
    let label = stream_full_label(&ed.fs, stream);
    if disconnect {
        diagnostic.message.replacen(
            &format!("Disconnect energy stream {} from the ", stream.name),
            &format!("Disconnect energy stream {label} from the "),
            1,
        )
    } else {
        diagnostic
            .message
            .strip_prefix(&format!("Energy stream {}:", stream.name))
            .map_or_else(
                || diagnostic.message.clone(),
                |detail| format!("Energy stream {label}:{detail}"),
            )
    }
}

pub(crate) fn messages_of(ed: &mut Editor) -> Vec<Message> {
    let mut out = Vec::new();
    let fps = ed.fingerprints();
    let diagnostics = ed.fs.recycle_diagnostics();
    if ed
        .failure
        .as_ref()
        .is_none_or(|failure| failure.recycle.is_none())
        && let Some(results) = &ed.results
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
        let methods = if r.reduced_start {
            " Material balance prediction verified before Wegstein updates.".to_owned()
        } else {
            recycle_methods(r.requested, r.solver, &r.fallbacks, r.before_acceleration)
        };
        out.push(Message {
            unit: None,
            target: None,
            module_target: None,
            status: ItemStatus::Solved,
            currency: Some(if current {
                Currency::Current
            } else {
                Currency::Stale
            }),
            text: format!(
                "Recycle {} in {} iterations. Max scaled residual {:.2e}.{methods}",
                if current { "converged" } else { "result" },
                r.iterations,
                r.max_scaled_residual,
            ),
            residual_history: Vec::new(),
            recovery: (current && ed.failure.is_none() && r.separator_recovery).then_some(
                if r.reduced_start {
                    "The combined recycle and phase equilibrium solve could not provide a verified starting point. The standard flash calculation supplied one. Recycle closure and balance checks passed."
                } else {
                    "The combined recycle and phase equilibrium solve could not provide a verified starting point. Ordinary recycle iterations converged and balance checks passed."
                },
            ),
            tears: tear_links(ed, r.tears.iter().map(|(id, _)| StreamId(*id))),
        });
    }
    if let Some(results) = &ed.results {
        let tree = flowsheet_project::SubflowsheetTree::new(&ed.subflowsheets);
        for (&tag, report) in &results.block_recycles {
            let Some(index) = tree.by_tag(tag) else {
                continue;
            };
            if ed.subflowsheets[index].solve_as_block.is_none() {
                continue;
            }
            out.push(Message {
                unit: None,
                target: None,
                module_target: None,
                status: ItemStatus::Solved,
                currency: Some(subflowsheet_solve::report_currency(ed, &fps, tag, report)),
                text: format!(
                    "{} \u{b7} {}",
                    tree.path(index),
                    subflowsheet_solve::report_summary(report)
                ),
                recovery: None,
                residual_history: subflowsheet_solve::residual_lines(report),
                tears: tear_links(ed, report.tears.iter().map(|(id, _)| StreamId(*id))),
            });
        }
    }
    if let Some(f) = &ed.failure {
        let currency = f.currency(&fps);
        let prefix = f
            .unit
            .and_then(|id| ed.fs.unit(id))
            .map_or_else(String::new, |unit| format!("{}: ", unit.name));
        let detail = f
            .message
            .split('\n')
            .map(|line| {
                diagnostics
                    .iter()
                    .find(|diagnostic| diagnostic.message == line)
                    .map_or_else(
                        || line.to_owned(),
                        |diagnostic| diagnostic_text(ed, diagnostic),
                    )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let mut text = match detail.strip_prefix(&prefix) {
            Some(detail) => format!("Solve failed: {prefix}{}", plain_diagnostic(detail)),
            None => format!("Solve failed: {}", plain_diagnostic(&detail)),
        };
        let mut tears = Vec::new();
        if let Some(recycle) = &f.recycle {
            text.push_str(&recycle_methods(
                Some(recycle.requested),
                Some(recycle.solver),
                &recycle.fallbacks,
                false,
            ));
            tears = tear_links(ed, recycle.tears.iter().copied());
        }
        out.push(Message {
            unit: f.unit,
            target: f.field.map(MessageTarget::Specification),
            module_target: f.module_target,
            status: ItemStatus::Failed,
            currency: Some(currency),
            text,
            recovery: None,
            residual_history: Vec::new(),
            tears,
        });
    }
    if let Some(blocker) = ed.package_solve_blocker() {
        out.push(Message {
            unit: None,
            target: None,
            module_target: None,
            recovery: None,
            residual_history: Vec::new(),
            tears: Vec::new(),
            status: ItemStatus::Underspecified,
            currency: None,
            text: blocker.reason(),
        });
    }
    let checks = ed.unit_checks(ed.package.as_ref());
    for unit in ed.fs.units() {
        if let Some(reason) = checks.warnings.get(&unit.id) {
            out.push(Message {
                unit: Some(unit.id),
                target: None,
                module_target: None,
                status: ItemStatus::Warning,
                currency: None,
                text: format!("{} · {reason}", unit.name),
                recovery: None,
                residual_history: Vec::new(),
                tears: Vec::new(),
            });
        }
    }
    for d in diagnostics {
        let text = diagnostic_component_names(&diagnostic_text(ed, &d));
        if let DiagnosticKind::MissingSpecification(unit, fields) = &d.kind
            && fields.len() > 1
            && let Some(source) = ed.fs.unit(*unit).filter(|unit| {
                matches!(
                    unit.kind,
                    flowsheet_core::UnitKind::MultiStreamExchanger
                        | flowsheet_core::UnitKind::DistillationColumn
                        | flowsheet_core::UnitKind::PetroleumFractionator
                )
            })
        {
            let name = &source.name;
            out.extend(fields.iter().map(|field| Message {
                unit: Some(*unit),
                target: Some(MessageTarget::Specification(field)),
                module_target: None,
                recovery: None,
                residual_history: Vec::new(),
                tears: Vec::new(),
                status: ItemStatus::Underspecified,
                currency: None,
                text: format!("{name}: missing {field}."),
            }));
            continue;
        }
        let unit = match &d.kind {
            DiagnosticKind::UnconnectedPort(p) => Some(p.unit),
            DiagnosticKind::MissingSpecification(u, _)
            | DiagnosticKind::InvalidSpecification(u, _)
            | DiagnosticKind::ModuleAssembly(u, _)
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
        let target = match &d.kind {
            DiagnosticKind::MissingSpecification(_, fields) if fields.len() == 1 => {
                Some(MessageTarget::Specification(fields[0]))
            }
            DiagnosticKind::InvalidSpecification(_, issue) => Some(match issue.problem {
                SpecProblem::ParticlePopulation(issue) => {
                    MessageTarget::ParticlePopulation(issue.population, issue.field)
                }
                _ => MessageTarget::Specification(issue.field),
            }),
            _ => None,
        };
        out.push(Message {
            unit,
            target,
            module_target: match d.kind {
                DiagnosticKind::InvalidSpecification(unit, issue)
                    if issue.problem == flowsheet_core::SpecProblem::IncompleteModuleAssembly =>
                {
                    ed.module_assembly(unit)
                        .and_then(|assembly| assembly.diagnostic())
                        .and_then(|diagnostic| diagnostic.target)
                }
                DiagnosticKind::ModuleAssembly(_, target) => Some(target),
                _ => None,
            },
            recovery: None,
            residual_history: Vec::new(),
            tears: Vec::new(),
            status: ItemStatus::Underspecified,
            currency: None,
            text,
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
                target: None,
                module_target: None,
                recovery: None,
                residual_history: Vec::new(),
                tears: Vec::new(),
                status: ItemStatus::Warning,
                currency: None,
                text: format!(
                    "{}: {} {reason}{issue}; the flowsheet cannot be solved while it is placed.",
                    u.name, u.kind
                ),
            });
        }
    }
    for i in checks.issues {
        out.push(Message {
            unit: Some(i.unit),
            target: (i.target == InputTarget::FeedComposition)
                .then_some(MessageTarget::FeedComposition),
            module_target: None,
            recovery: None,
            residual_history: Vec::new(),
            tears: Vec::new(),
            status: ItemStatus::Underspecified,
            currency: None,
            text: i.message,
        });
    }
    for unit in ed.fs.units() {
        for field in super::spec::vessel_sizing::missing_fields(&unit.spec) {
            out.push(Message {
                unit: Some(unit.id),
                target: Some(MessageTarget::Specification(field)),
                module_target: None,
                recovery: None,
                residual_history: Vec::new(),
                tears: Vec::new(),
                status: ItemStatus::Underspecified,
                currency: None,
                text: format!("{}: FEL sizing needs {field}.", unit.name),
            });
        }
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
                    target: None,
                    module_target: None,
                    recovery: None,
                    residual_history: Vec::new(),
                    tears: Vec::new(),
                    status: ItemStatus::Warning,
                    currency: Some(if current {
                        Currency::Current
                    } else {
                        Currency::Stale
                    }),
                    text: format!(
                        "{}: {}",
                        ed.fs.unit(*id).map_or("?", |u| u.name.as_str()),
                        plain_diagnostic(w)
                    ),
                });
            }
        }
    }
    out
}

pub(super) fn messages(
    ui: &mut Ui,
    items: &[Message],
    filter: &mut MessageFilter,
) -> Option<BottomPanelAction> {
    let theme = Theme::for_ui(ui);
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut filter.errors, "Errors");
        ui.checkbox(&mut filter.warnings, "Warnings");
        ui.checkbox(&mut filter.missing, "Missing inputs");
    });
    ScrollArea::vertical()
        .min_scrolled_height(0.0)
        .auto_shrink(false)
        .show(ui, |ui| {
            let mut activated = None;
            let mut shown = items.iter().filter(|item| filter.includes(item)).peekable();
            if items.is_empty() {
                ui.label(
                    RichText::new("No open items: topology and specifications are complete.")
                        .weak(),
                );
            } else if shown.peek().is_none() {
                ui.weak("No messages match the selected severities.");
            }
            // Leave room for an outline above the first focusable message.
            ui.add_space(2.0);
            for m in shown {
                let status = m.display_status();
                let (glyph, label, color) = status_style(status, &theme);
                let text = match status {
                    ItemStatus::Stale if m.earlier_failure() => {
                        format!("{glyph} Earlier attempt · {}", m.text)
                    }
                    ItemStatus::Solved | ItemStatus::Warning | ItemStatus::Stale => {
                        format!("{glyph} {label} · {}", m.text)
                    }
                    _ => format!("{glyph} {}", m.text),
                };
                let text = RichText::new(text).color(color);
                if m.unit.is_some() {
                    let link = ui.link(text);
                    theme.focus_outline(ui, &link, -2.0);
                    if link.gained_focus() {
                        link.scroll_to_me(None);
                    }
                    if link.clicked() {
                        activated = Some(BottomPanelAction::Message(m.clone()));
                    }
                } else {
                    ui.label(text);
                }
                if let Some(detail) = m.recovery {
                    ui.collapsing("Automatic solver recovery", |ui| {
                        ui.label(detail);
                    });
                }
                if !m.residual_history.is_empty() {
                    ui.push_id(&m.text, |ui| {
                        subflowsheet_solve::residual_history(ui, &m.residual_history)
                    });
                }
                if !m.tears.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Tear streams");
                        for (id, tag, exists) in &m.tears {
                            if *exists {
                                let link = ui.link(tag);
                                ui.ctx().accesskit_node_builder(link.id, |node| {
                                    node.set_label(format!("Locate tear stream {tag}"));
                                });
                                theme.focus_outline(ui, &link, -2.0);
                                if link.gained_focus() {
                                    link.scroll_to_me(None);
                                }
                                if link.clicked() {
                                    activated = Some(BottomPanelAction::Tear(*id));
                                }
                            } else {
                                ui.label(tag);
                            }
                        }
                    });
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
                .map(|m| m.display_status())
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
