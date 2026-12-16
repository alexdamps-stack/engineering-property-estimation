//! Append-only review threads attached to revision snapshots and recorded runs.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::revisions::{RevisionHistory, RevisionStore, sha256};
use crate::study_run::get_run;
use crate::{time::now_unix, write_atomically};

pub const REVIEW_FILE: &str = "review-events.json";
pub const MAX_EVENT_BYTES: u64 = 8 * 1024 * 1024;
const LOCK_FILE: &str = ".review.lock";
const SCHEMA: u32 = 1;
const MAX_ACTOR_BYTES: usize = 512;
const MAX_MESSAGE_BYTES: usize = 16 * 1024;
const MAX_ANCHOR_BYTES: usize = 4096;

/// Persistent IDs scoped to the project's revision lineage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewObject {
    Project,
    Unit(u64),
    Stream(u64),
    Reaction(u64),
    ReactionSet(u64),
    Subflowsheet(u64),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ReviewAnchor {
    Revision,
    Change {
        object: ReviewObject,
        /// A stable field path from a revision comparison.
        field: String,
    },
    Run {
        run_id: String,
        output: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ReviewAction {
    Request {
        revision: u64,
        snapshot: String,
        message: String,
    },
    Comment {
        request_id: String,
        anchor: ReviewAnchor,
        message: String,
    },
    Reply {
        comment_id: String,
        message: String,
        addressed_revision: Option<u64>,
        addressed_run: Option<String>,
    },
    Resolve {
        comment_id: String,
        resolved: bool,
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewEvent {
    pub id: String,
    pub actor: String,
    pub timestamp_unix_s: u64,
    pub action: ReviewAction,
}

#[derive(Debug)]
pub struct ReviewError(String);

impl fmt::Display for ReviewError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ReviewError {}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Artifact {
    schema: u32,
    lineage: String,
    events: Vec<ReviewEvent>,
}

impl Artifact {
    fn new(lineage: &str) -> Self {
        Self {
            schema: SCHEMA,
            lineage: lineage.into(),
            events: Vec::new(),
        }
    }

    fn check_lineage(&self, expected: &str) -> Result<(), ReviewError> {
        if self.schema != SCHEMA {
            return Err(ReviewError("Unsupported review artifact schema.".into()));
        }
        if self.lineage != expected {
            return Err(ReviewError(
                "Review comments belong to a different project lineage.".into(),
            ));
        }
        Ok(())
    }

    fn bytes(&self) -> Result<Vec<u8>, ReviewError> {
        let bytes = serde_json::to_vec(self).map_err(|error| ReviewError(error.to_string()))?;
        if bytes.len() as u64 > MAX_EVENT_BYTES {
            return Err(ReviewError(
                "Review artifact exceeds the size limit.".into(),
            ));
        }
        Ok(bytes)
    }
}

/// Review history uses its own stable lock file. The published JSON is
/// atomically replaced and contains all previously accepted events in order.
pub struct ReviewStore<'a> {
    store: &'a RevisionStore,
}

impl<'a> ReviewStore<'a> {
    pub fn new(store: &'a RevisionStore) -> Self {
        Self { store }
    }

    pub fn events(&self) -> Result<Vec<ReviewEvent>, ReviewError> {
        let (_, artifact) = self.validated()?;
        Ok(artifact.map_or_else(Vec::new, |artifact| artifact.events))
    }

    pub fn append(&self, actor: &str, action: ReviewAction) -> Result<ReviewEvent, ReviewError> {
        let _lock = self.lock()?;
        let history = self.history()?;
        let mut entropy = [0; 32];
        getrandom::fill(&mut entropy).map_err(|error| ReviewError(error.to_string()))?;
        let event = ReviewEvent {
            id: sha256(&entropy),
            actor: actor.into(),
            timestamp_unix_s: now_unix(),
            action,
        };
        self.merge(&history, std::slice::from_ref(&event))?;
        Ok(event)
    }

    pub fn export_feedback(&self, path: &Path) -> Result<(), ReviewError> {
        let (history, artifact) = self.validated()?;
        let lineage = require_lineage(&history)?;
        let artifact = artifact.unwrap_or_else(|| Artifact::new(lineage));
        self.write_feedback(path, &artifact.bytes()?)
    }

    /// Exports the whole conversation for one revision, including references
    /// the recipient must be able to verify in their project.
    pub fn export_revision_feedback(&self, revision: u64, path: &Path) -> Result<(), ReviewError> {
        let bytes = self
            .filtered_artifact(Some(revision), true, true)?
            .ok_or_else(|| ReviewError("This revision has no review comments to export.".into()))?;
        self.write_feedback(path, &bytes)
    }

    fn write_feedback(&self, path: &Path, bytes: &[u8]) -> Result<(), ReviewError> {
        let parent = path
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let parent = parent
            .canonicalize()
            .map_err(|error| io_error(parent, error))?;
        if parent.starts_with(self.store.directory())
            || path
                .file_name()
                .is_some_and(|name| parent.join(name) == self.store.project_path())
            || path.canonicalize().is_ok_and(|target| {
                target == self.store.project_path() || target.starts_with(self.store.directory())
            })
        {
            return Err(ReviewError(
                "Choose a review comments file outside the project history and draft.".into(),
            ));
        }
        write_atomically(path, bytes).map_err(|error| ReviewError(error.to_string()))
    }

    /// Merges the incoming events in publication order. An identical event ID
    /// is idempotent. A conflict or invalid reference aborts the whole import.
    pub fn import_feedback(&self, path: &Path) -> Result<usize, ReviewError> {
        let incoming = read_artifact(path)?.ok_or_else(|| {
            ReviewError(format!(
                "Review comments file is missing: {}.",
                path.display()
            ))
        })?;
        let _lock = self.lock()?;
        let history = self.history()?;
        incoming.check_lineage(require_lineage(&history)?)?;
        self.merge(&history, &incoming.events)
    }

    /// Complete backup, or the requests for exactly one revision and their
    /// feedback. The filtered log omits replies citing revisions or run
    /// snapshots outside the selected revision. Resolutions depend directly
    /// on their comments and remain in publication order.
    pub fn event_artifact(
        &self,
        selected_revision: Option<u64>,
    ) -> Result<Option<Vec<u8>>, ReviewError> {
        self.filtered_artifact(selected_revision, true, false)
    }

    /// Selective packages carry review requests so recipients can respond
    /// without receiving other reviewers' feedback.
    pub fn request_artifact(&self, revision: u64) -> Result<Option<Vec<u8>>, ReviewError> {
        self.filtered_artifact(Some(revision), false, false)
    }

    fn filtered_artifact(
        &self,
        selected: Option<u64>,
        include_feedback: bool,
        include_response_links: bool,
    ) -> Result<Option<Vec<u8>>, ReviewError> {
        let (history, artifact) = self.validated()?;
        let Some(mut artifact) = artifact else {
            return Ok(None);
        };
        if let Some(selected) = selected {
            let mut context = Validation::new(self.store, &history);
            let snapshot = context.revision_snapshot(selected)?;
            let mut requests = HashSet::new();
            let mut comments = HashSet::new();
            let mut retained = Vec::new();
            for event in artifact.events {
                let include = match &event.action {
                    ReviewAction::Request { revision, .. } => {
                        if *revision == selected {
                            requests.insert(event.id.clone());
                        }
                        *revision == selected
                    }
                    ReviewAction::Comment { request_id, .. } => {
                        let include = include_feedback && requests.contains(request_id);
                        if include {
                            comments.insert(event.id.clone());
                        }
                        include
                    }
                    ReviewAction::Reply {
                        comment_id,
                        addressed_revision,
                        addressed_run,
                        ..
                    } => {
                        comments.contains(comment_id)
                            && (include_response_links
                                || (addressed_revision.is_none_or(|revision| revision == selected)
                                    && match addressed_run {
                                        Some(run) => context.run_snapshot(run)? == snapshot,
                                        None => true,
                                    }))
                    }
                    ReviewAction::Resolve { comment_id, .. } => comments.contains(comment_id),
                };
                if include {
                    retained.push(event);
                }
            }
            artifact.events = retained;
        }
        if artifact.events.is_empty() {
            return Ok(None);
        }
        artifact.bytes().map(Some)
    }

    fn merge(
        &self,
        history: &RevisionHistory,
        incoming: &[ReviewEvent],
    ) -> Result<usize, ReviewError> {
        let lineage = require_lineage(history)?;
        let mut artifact = self
            .read_local(history)?
            .unwrap_or_else(|| Artifact::new(lineage));
        let mut validation = Validation::new(self.store, history);
        validation.read_existing(&artifact.events)?;
        let mut accepted = Vec::new();
        for event in incoming {
            if let Some(existing) = validation.events.get(event.id.as_str()) {
                if *existing != event {
                    return Err(ReviewError(format!(
                        "Conflicting review event ID {}.",
                        event.id
                    )));
                }
            } else {
                validation.accept(event)?;
                accepted.push(event.clone());
            }
        }
        let count = accepted.len();
        if count != 0 {
            artifact.events.extend(accepted);
            write_atomically(&self.path(), &artifact.bytes()?)
                .map_err(|error| ReviewError(error.to_string()))?;
        }
        Ok(count)
    }

    fn validated(&self) -> Result<(RevisionHistory, Option<Artifact>), ReviewError> {
        self.store
            .is_enabled()
            .map_err(|error| ReviewError(error.to_string()))?;
        let artifact = read_artifact(&self.path())?;
        // A newly published event may reference a newly published revision.
        // Load the manifest after the event log to see those dependencies.
        let history = self.history()?;
        if let Some(artifact) = &artifact {
            artifact.check_lineage(require_lineage(&history)?)?;
            Validation::new(self.store, &history).read_existing(&artifact.events)?;
        }
        Ok((history, artifact))
    }

    fn read_local(&self, history: &RevisionHistory) -> Result<Option<Artifact>, ReviewError> {
        let artifact = read_artifact(&self.path())?;
        if let Some(artifact) = &artifact {
            artifact.check_lineage(require_lineage(history)?)?;
        }
        Ok(artifact)
    }

    fn path(&self) -> PathBuf {
        self.store.directory().join(REVIEW_FILE)
    }

    fn history(&self) -> Result<RevisionHistory, ReviewError> {
        self.store
            .history()
            .map_err(|error| ReviewError(error.to_string()))
    }

    fn lock(&self) -> Result<File, ReviewError> {
        if !self
            .store
            .is_enabled()
            .map_err(|error| ReviewError(error.to_string()))?
        {
            return Err(ReviewError(
                "Save a revision before managing review comments.".into(),
            ));
        }
        let path = self.store.directory().join(LOCK_FILE);
        regular_file_exists(&path)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(|error| io_error(&path, error))?;
        file.lock().map_err(|error| io_error(&path, error))?;
        Ok(file)
    }
}

struct Validation<'store, 'events> {
    store: &'store RevisionStore,
    history: &'store RevisionHistory,
    events: HashMap<&'events str, &'events ReviewEvent>,
    snapshots: HashSet<String>,
    runs: HashMap<String, String>,
}

impl<'store, 'events> Validation<'store, 'events> {
    fn new(store: &'store RevisionStore, history: &'store RevisionHistory) -> Self {
        Self {
            store,
            history,
            events: HashMap::new(),
            snapshots: HashSet::new(),
            runs: HashMap::new(),
        }
    }

    fn read_existing(&mut self, events: &'events [ReviewEvent]) -> Result<(), ReviewError> {
        for event in events {
            if self.events.contains_key(event.id.as_str()) {
                return Err(ReviewError(format!(
                    "Duplicate stored review event ID {}.",
                    event.id
                )));
            }
            self.accept(event)?;
        }
        Ok(())
    }

    fn accept(&mut self, event: &'events ReviewEvent) -> Result<(), ReviewError> {
        if event.id.len() != 64
            || !event
                .id
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(ReviewError("Invalid review event ID.".into()));
        }
        check_text("actor", &event.actor, MAX_ACTOR_BYTES, true)?;
        let message = match &event.action {
            ReviewAction::Request {
                revision,
                snapshot,
                message,
            } => {
                if self
                    .history
                    .review_scope
                    .as_ref()
                    .is_some_and(|scope| scope.subject_revision != *revision)
                {
                    return Err(ReviewError(
                        "The request is outside this review copy's subject revision.".into(),
                    ));
                }
                if self.revision_snapshot(*revision)? != *snapshot {
                    return Err(ReviewError(format!(
                        "Review request does not match revision {revision}'s snapshot digest."
                    )));
                }
                message
            }
            ReviewAction::Comment {
                request_id,
                anchor,
                message,
            } => {
                let Some(ReviewAction::Request { snapshot, .. }) = self.action(request_id) else {
                    return Err(ReviewError(format!("Missing review request {request_id}.")));
                };
                match anchor {
                    ReviewAnchor::Revision => {}
                    ReviewAnchor::Change { field, .. } => {
                        check_text("change field", field, MAX_ANCHOR_BYTES, true)?;
                    }
                    ReviewAnchor::Run { run_id, output } => {
                        check_text("run output", output, MAX_ANCHOR_BYTES, true)?;
                        if self.run_snapshot(run_id)? != *snapshot {
                            return Err(ReviewError(
                                "Review run does not match the requested snapshot.".into(),
                            ));
                        }
                    }
                }
                message
            }
            ReviewAction::Reply {
                comment_id,
                addressed_revision,
                addressed_run,
                message,
            } => {
                self.require_comment(comment_id)?;
                let revision = addressed_revision
                    .map(|number| self.revision_snapshot(number))
                    .transpose()?;
                if let Some(id) = addressed_run {
                    let run = self.run_snapshot(id)?;
                    if revision.is_some_and(|snapshot| snapshot != run) {
                        return Err(ReviewError(
                            "Addressed run does not match the addressed revision's snapshot."
                                .into(),
                        ));
                    }
                }
                message
            }
            ReviewAction::Resolve {
                comment_id,
                message,
                ..
            } => {
                self.require_comment(comment_id)?;
                message
            }
        };
        check_text("message", message, MAX_MESSAGE_BYTES, false)?;
        self.events.insert(event.id.as_str(), event);
        Ok(())
    }

    fn action(&self, id: &str) -> Option<&'events ReviewAction> {
        self.events.get(id).map(|event| &event.action)
    }

    fn require_comment(&self, id: &str) -> Result<(), ReviewError> {
        if matches!(self.action(id), Some(ReviewAction::Comment { .. })) {
            Ok(())
        } else {
            Err(ReviewError(format!("Missing review comment {id}.")))
        }
    }

    fn revision_snapshot(&mut self, number: u64) -> Result<&'store str, ReviewError> {
        let index = self
            .history
            .revisions
            .binary_search_by_key(&number, |record| record.number)
            .map_err(|_| ReviewError(format!("Missing review revision {number}.")))?;
        let digest = &self.history.revisions[index].snapshot;
        self.verify_snapshot(digest)?;
        Ok(digest)
    }

    fn run_snapshot(&mut self, id: &str) -> Result<&str, ReviewError> {
        if !self.runs.contains_key(id) {
            let run = get_run(self.store, id).map_err(|error| ReviewError(error.to_string()))?;
            self.verify_snapshot(&run.snapshot)?;
            self.runs.insert(run.id, run.snapshot);
        }
        Ok(&self.runs[id])
    }

    fn verify_snapshot(&mut self, digest: &str) -> Result<(), ReviewError> {
        if !self.snapshots.contains(digest) {
            self.store
                .snapshot_artifact(digest)
                .map_err(|error| ReviewError(error.to_string()))?;
            self.snapshots.insert(digest.into());
        }
        Ok(())
    }
}

fn require_lineage(history: &RevisionHistory) -> Result<&str, ReviewError> {
    history
        .lineage
        .as_ref()
        .map(|lineage| lineage.id.as_str())
        .ok_or_else(|| ReviewError("Save a revision before managing review comments.".into()))
}

fn check_text(name: &str, value: &str, limit: usize, required: bool) -> Result<(), ReviewError> {
    if value.len() > limit {
        return Err(ReviewError(format!("Review {name} exceeds {limit} bytes.")));
    }
    if required && value.trim().is_empty() {
        return Err(ReviewError(format!("Review {name} is required.")));
    }
    Ok(())
}

fn read_artifact(path: &Path) -> Result<Option<Artifact>, ReviewError> {
    if !regular_file_exists(path)? {
        return Ok(None);
    }
    let file = File::open(path).map_err(|error| io_error(path, error))?;
    let mut bytes = Vec::new();
    file.take(MAX_EVENT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| io_error(path, error))?;
    if bytes.len() as u64 > MAX_EVENT_BYTES {
        return Err(ReviewError(format!(
            "Review artifact exceeds the size limit: {}.",
            path.display()
        )));
    }
    serde_json::from_slice(&bytes).map(Some).map_err(|error| {
        ReviewError(format!(
            "Invalid review artifact {}: {error}",
            path.display()
        ))
    })
}

fn regular_file_exists(path: &Path) -> Result<bool, ReviewError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => Ok(true),
        Ok(_) => Err(ReviewError(format!(
            "{} is not a regular file.",
            path.display()
        ))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(io_error(path, error)),
    }
}

fn io_error(path: &Path, error: io::Error) -> ReviewError {
    ReviewError(format!("{}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::revisions::RevisionRecord;
    use crate::study_run::{RunCapture, list_runs};
    use crate::{PackageChoice, Project, demonstration};
    use engineering_units::DisplayUnitSet;

    fn project_store(path: &Path, name: &str) -> (RevisionStore, Project, RevisionRecord) {
        let project = demonstration(PackageChoice::PengRobinson);
        let store = RevisionStore::for_project(&path.join(name)).unwrap();
        let revision = store
            .save_revision(None, &project, "Engineer", "", None)
            .unwrap();
        (store, project, revision)
    }

    fn request(revision: &RevisionRecord) -> ReviewAction {
        ReviewAction::Request {
            revision: revision.number,
            snapshot: revision.snapshot.clone(),
            message: "Check feed conditions".into(),
        }
    }

    fn comment(request: &ReviewEvent, anchor: ReviewAnchor) -> ReviewAction {
        ReviewAction::Comment {
            request_id: request.id.clone(),
            anchor,
            message: "Please confirm the inlet basis.".into(),
        }
    }

    #[test]
    fn feedback_import_is_idempotent_and_rejects_an_entire_invalid_batch() {
        let dir = tempfile::tempdir().unwrap();
        let (source, _, revision) = project_store(dir.path(), "source.flowsheet.json");
        let reviews = ReviewStore::new(&source);
        let request = reviews.append("Engineer", request(&revision)).unwrap();
        let feedback = dir.path().join("feedback.json");
        reviews.export_feedback(&feedback).unwrap();
        assert_eq!(reviews.import_feedback(&feedback).unwrap(), 0);

        let mut batch = read_artifact(&feedback).unwrap().unwrap();
        let new_comment = ReviewEvent {
            id: "1".repeat(64),
            actor: "External reviewer".into(),
            timestamp_unix_s: request.timestamp_unix_s,
            action: comment(&request, ReviewAnchor::Revision),
        };
        batch.events.push(new_comment.clone());
        let mut conflicting = request.clone();
        conflicting.actor = "Another author".into();
        batch.events.push(conflicting);
        fs::write(&feedback, batch.bytes().unwrap()).unwrap();
        assert!(
            reviews
                .import_feedback(&feedback)
                .unwrap_err()
                .to_string()
                .contains("Conflicting")
        );
        assert_eq!(reviews.events().unwrap(), std::slice::from_ref(&request));

        batch.events.pop();
        let missing_parent = ReviewEvent {
            id: "2".repeat(64),
            action: ReviewAction::Resolve {
                comment_id: request.id.clone(),
                resolved: true,
                message: String::new(),
            },
            ..new_comment.clone()
        };
        batch.events.push(missing_parent);
        fs::write(&feedback, batch.bytes().unwrap()).unwrap();
        assert!(
            reviews
                .import_feedback(&feedback)
                .unwrap_err()
                .to_string()
                .contains("Missing review comment")
        );
        assert_eq!(reviews.events().unwrap(), std::slice::from_ref(&request));

        batch.events.pop();
        fs::write(&feedback, batch.bytes().unwrap()).unwrap();
        let (other, _, _) = project_store(dir.path(), "other.flowsheet.json");
        let other_reviews = ReviewStore::new(&other);
        assert!(
            other_reviews
                .import_feedback(&feedback)
                .unwrap_err()
                .to_string()
                .contains("lineage")
        );
        assert!(other_reviews.events().unwrap().is_empty());
        assert_eq!(reviews.import_feedback(&feedback).unwrap(), 1);
        assert_eq!(reviews.import_feedback(&feedback).unwrap(), 0);
        assert_eq!(reviews.events().unwrap(), [request, new_comment]);
        assert!(
            reviews
                .export_feedback(&source.directory().join(REVIEW_FILE))
                .is_err()
        );
    }

    #[test]
    fn selective_artifacts_preserve_requests_and_filter_external_successors() {
        let dir = tempfile::tempdir().unwrap();
        let (source, mut project, revision) = project_store(dir.path(), "source.flowsheet.json");
        let reviews = ReviewStore::new(&source);
        let request_event = reviews.append("Engineer", request(&revision)).unwrap();
        project.display_units = DisplayUnitSet::Si;
        let successor = source
            .save_revision(Some(revision.number), &project, "Engineer", "", None)
            .unwrap();
        reviews.append("Engineer", request(&successor)).unwrap();
        let capture = RunCapture::inventory(&source, &project).unwrap();
        capture.cancel("Cancelled").unwrap();
        let run = list_runs(&source).unwrap().remove(0);
        assert_ne!(run.snapshot, revision.snapshot);
        let wrong_anchor = ReviewAnchor::Run {
            run_id: run.id.clone(),
            output: "Status".into(),
        };
        assert!(
            reviews
                .append("Reviewer", comment(&request_event, wrong_anchor))
                .is_err()
        );
        let comment = reviews
            .append("Reviewer", comment(&request_event, ReviewAnchor::Revision))
            .unwrap();
        let reply = |addressed_revision, addressed_run| ReviewAction::Reply {
            comment_id: comment.id.clone(),
            message: "See the next revision".into(),
            addressed_revision,
            addressed_run,
        };
        assert!(
            reviews
                .append(
                    "Engineer",
                    reply(Some(revision.number), Some(run.id.clone()))
                )
                .is_err()
        );
        reviews
            .append("Engineer", reply(Some(successor.number), Some(run.id)))
            .unwrap();
        let resolution = reviews
            .append(
                "Reviewer",
                ReviewAction::Resolve {
                    comment_id: comment.id.clone(),
                    resolved: true,
                    message: String::new(),
                },
            )
            .unwrap();
        let request_only: Artifact =
            serde_json::from_slice(&reviews.request_artifact(revision.number).unwrap().unwrap())
                .unwrap();
        assert_eq!(request_only.events, std::slice::from_ref(&request_event));
        let selected: Artifact = serde_json::from_slice(
            &reviews
                .event_artifact(Some(revision.number))
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(selected.events, [request_event, comment, resolution]);
        let complete: Artifact =
            serde_json::from_slice(&reviews.event_artifact(None).unwrap().unwrap()).unwrap();
        assert_eq!(complete.events, reviews.events().unwrap());
        assert_eq!(complete.events.len(), 5);
    }

    #[test]
    fn competing_writers_keep_every_comment() {
        let dir = tempfile::tempdir().unwrap();
        let (source, _, revision) = project_store(dir.path(), "source.flowsheet.json");
        let reviews = ReviewStore::new(&source);
        let request = reviews.append("Engineer", request(&revision)).unwrap();
        let barrier = std::sync::Barrier::new(4);
        std::thread::scope(|scope| {
            let handles: Vec<_> = (0..4)
                .map(|id| {
                    let barrier = &barrier;
                    let reviews = &reviews;
                    let request = &request;
                    scope.spawn(move || {
                        barrier.wait();
                        reviews
                            .append(
                                &format!("Reviewer {id}"),
                                comment(request, ReviewAnchor::Revision),
                            )
                            .unwrap()
                    })
                })
                .collect();
            let events: Vec<_> = handles
                .into_iter()
                .map(|handle| handle.join().unwrap())
                .collect();
            let stored = reviews.events().unwrap();
            assert_eq!(stored.len(), 5);
            for event in events {
                assert!(stored.contains(&event));
            }
        });
    }

    #[test]
    fn requests_verify_the_snapshot_and_respect_artifact_size_limits() {
        let dir = tempfile::tempdir().unwrap();
        let (source, _, mut revision) = project_store(dir.path(), "source.flowsheet.json");
        let reviews = ReviewStore::new(&source);
        revision.snapshot = "0".repeat(64);
        assert!(
            reviews
                .append("Engineer", request(&revision))
                .unwrap_err()
                .to_string()
                .contains("digest")
        );
        assert!(reviews.events().unwrap().is_empty());
        let path = dir.path().join("oversized.json");
        File::create(&path)
            .unwrap()
            .set_len(MAX_EVENT_BYTES + 1)
            .unwrap();
        assert!(
            reviews
                .import_feedback(&path)
                .unwrap_err()
                .to_string()
                .contains("size limit")
        );
        assert!(reviews.events().unwrap().is_empty());
    }
}
