//! Portable evidence record for an issued project revision.

use serde::Serialize;

use crate::revisions::{
    IssueRecord, RevisionError, RevisionLineage, RevisionRecord, RevisionStore,
};
use crate::study_run::{RunOutcome, RunRecord, list_runs};

#[derive(Serialize)]
struct IssuedRecord<'a> {
    format_version: u32,
    lineage: &'a RevisionLineage,
    revision: &'a RevisionRecord,
    issues: Vec<&'a IssueRecord>,
    is_current_issue: bool,
    completed_runs: Vec<RunRecord>,
    snapshot_json: String,
}

/// Exports issue events and the original, digest-verified snapshot bytes as a
/// UTF-8 string. A consumer can hash the extracted string to check the snapshot.
pub fn issued_record_json(store: &RevisionStore, number: u64) -> Result<String, RevisionError> {
    let history = store.history()?;
    let revision = history
        .revisions
        .iter()
        .find(|revision| revision.number == number)
        .ok_or(RevisionError::RevisionNotFound(number))?;
    let issues: Vec<_> = history
        .issues
        .iter()
        .filter(|issue| issue.revision == number)
        .collect();
    if issues.is_empty() {
        return Err(RevisionError::Invalid(format!(
            "Revision {number} has not been issued."
        )));
    }
    let lineage = history.lineage.as_ref().ok_or_else(|| {
        RevisionError::Invalid("Issued revision is missing its project lineage.".into())
    })?;
    let bytes = store.snapshot_artifact(&revision.snapshot)?;
    let snapshot_json = String::from_utf8(bytes)
        .map_err(|error| RevisionError::Invalid(format!("Invalid snapshot text: {error}")))?;
    let completed_runs = list_runs(store)
        .map_err(|error| RevisionError::Invalid(error.to_string()))?
        .into_iter()
        .filter(|record| {
            record.snapshot == revision.snapshot
                && matches!(record.outcome, Some(RunOutcome::Completed { .. }))
        })
        .collect();
    let record = IssuedRecord {
        format_version: 1,
        lineage,
        revision,
        issues,
        is_current_issue: history.current_issue_revision() == Some(number),
        completed_runs,
        snapshot_json,
    };
    serde_json::to_string_pretty(&record)
        .map_err(|error| RevisionError::Invalid(format!("Cannot encode issued record: {error}")))
}
