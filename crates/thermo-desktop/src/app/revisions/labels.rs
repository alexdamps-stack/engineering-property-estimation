use chrono::{DateTime, FixedOffset, Local, NaiveDate, Utc};
use eframe::egui::{Context, Id};
use flowsheet_project::study_run::{RunKind, RunOutcome, RunRecord};

use super::FlowsheetApp;

pub(super) use flowsheet_project::format_utc;

const REVISION_DISPLAY_TIME: &str = "revision display time";

impl FlowsheetApp {
    /// Fix the display clock and offset for revision UI snapshots in this context.
    #[doc(hidden)]
    pub fn set_revision_display_time(ctx: &Context, now: DateTime<FixedOffset>) {
        ctx.data_mut(|data| data.insert_temp(Id::unique(REVISION_DISPLAY_TIME), now));
    }
}

pub(super) fn format_local(ctx: &Context, unix_s: u64) -> String {
    let Some(utc) = i64::try_from(unix_s)
        .ok()
        .and_then(DateTime::<Utc>::from_timestamp_secs)
    else {
        return format_utc(unix_s);
    };
    if let Some(now) =
        ctx.data(|data| data.get_temp::<DateTime<FixedOffset>>(Id::unique(REVISION_DISPLAY_TIME)))
    {
        format_date(utc.with_timezone(now.offset()), now.date_naive())
    } else {
        format_date(
            utc.with_timezone(&Local).fixed_offset(),
            Local::now().date_naive(),
        )
    }
}

fn format_date(local: DateTime<FixedOffset>, today: NaiveDate) -> String {
    if local.date_naive() == today {
        local.format("Today %H:%M").to_string()
    } else {
        local.format("%-d %b %Y %H:%M").to_string()
    }
}

pub(super) fn run_label(ctx: &Context, number: usize, run: &RunRecord) -> String {
    let (kind, outcome) = run_status(run);
    let time = format_local(ctx, run.started_at_unix_s);
    format!("Run {number} · {time} · {kind} · {outcome}")
}

// The store lists newest first. Number before filtering to keep one label per run.
pub(super) fn run_number(runs: &[RunRecord], index: usize) -> usize {
    runs.len() - index
}

pub(super) fn run_by_id<'a>(runs: &'a [RunRecord], id: &str) -> Option<(usize, &'a RunRecord)> {
    runs.iter()
        .enumerate()
        .find(|(_, run)| run.id == id)
        .map(|(index, run)| (run_number(runs, index), run))
}

pub(super) fn run_status(run: &RunRecord) -> (&'static str, &'static str) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn revision_dates_follow_the_display_offset_and_day() {
        let ctx = Context::default();
        let offset = FixedOffset::east_opt(3600).unwrap();
        let now = offset.with_ymd_and_hms(2026, 1, 16, 8, 0, 0).unwrap();
        FlowsheetApp::set_revision_display_time(&ctx, now);
        let timestamp = |hour| {
            Utc.with_ymd_and_hms(2026, 1, 15, hour, 30, 0)
                .unwrap()
                .timestamp()
                .try_into()
                .unwrap()
        };
        assert_eq!(format_local(&ctx, timestamp(23)), "Today 00:30");
        assert_eq!(format_local(&ctx, timestamp(22)), "15 Jan 2026 23:30");
    }
}
