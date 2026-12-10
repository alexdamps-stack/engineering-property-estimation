use chrono::{DateTime, Local, Utc};
use flowsheet_project::study_run::{RunKind, RunOutcome, RunRecord};

pub(super) use flowsheet_project::format_utc;

pub(super) fn format_local(unix_s: u64) -> String {
    let Some(utc) = i64::try_from(unix_s)
        .ok()
        .and_then(DateTime::<Utc>::from_timestamp_secs)
    else {
        return format_utc(unix_s);
    };
    let local = utc.with_timezone(&Local);
    if local.date_naive() == Local::now().date_naive() {
        local.format("Today %H:%M").to_string()
    } else {
        local.format("%-d %b %Y %H:%M").to_string()
    }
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
