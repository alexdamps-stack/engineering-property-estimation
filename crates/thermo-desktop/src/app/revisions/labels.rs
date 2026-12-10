use flowsheet_project::revisions::RevisionHistory;
use flowsheet_project::study_run::{RunKind, RunOutcome, RunRecord};

pub(super) use flowsheet_project::format_utc;

pub(super) fn revision_status(
    history: &RevisionHistory,
    number: u64,
    current_issue: Option<u64>,
) -> (&'static str, &'static str) {
    let status = if history
        .review_scope
        .as_ref()
        .is_some_and(|scope| scope.subject_revision != number)
    {
        "Comparison snapshot"
    } else if current_issue == Some(number) {
        "Issued · Current"
    } else if history.issues.iter().any(|issue| issue.revision == number) {
        "Issued · Superseded"
    } else {
        "Unissued"
    };
    let head = if history.review_scope.is_none() && Some(number) == history.head() {
        " · Head"
    } else {
        ""
    };
    (status, head)
}

pub(super) fn run_label(number: usize, run: &RunRecord) -> String {
    let (kind, outcome) = run_status(run);
    let time = format_utc(run.started_at_unix_s);
    format!("Run {number} · {time} · {kind} · {outcome}")
}

pub(super) fn run_summary(run: &RunRecord) -> String {
    let (kind, outcome) = run_status(run);
    format!("{kind} · {outcome} · {}", format_utc(run.started_at_unix_s))
}

fn run_status(run: &RunRecord) -> (&'static str, &'static str) {
    let kind = match run.kind {
        RunKind::Flowsheet => "Flowsheet solve",
        RunKind::InventoryStudy => "Inventory control study",
    };
    let outcome = match run.outcome {
        Some(RunOutcome::Completed { .. }) => "Completed",
        Some(RunOutcome::Failed { .. }) => "Failed",
        Some(RunOutcome::Cancelled { .. }) => "Cancelled",
        None => "No recorded outcome",
    };
    (kind, outcome)
}
