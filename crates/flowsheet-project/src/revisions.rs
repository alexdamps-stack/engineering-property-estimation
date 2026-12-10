//! File-backed revision history for a single flowsheet.
//!
//! The adjacent `<project filename>.revisions` directory holds a manifest and
//! immutable objects addressed by SHA-256. A stable lock file serializes all
//! writers. The manifest is the commit point, so an unreferenced object from
//! an interrupted write can be reused by the next writer.

use std::ffi::OsString;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use flowsheet_core::MAX_IDENTIFIER;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{MAX_PROJECT_FILE_BYTES, Project, ProjectError, time::now_unix, write_atomically};

const FORMAT_VERSION: u64 = 1;
const MAX_MANIFEST_BYTES: u64 = 16 * 1024 * 1024;
const MANIFEST: &str = "manifest.json";
const LOCK_FILE: &str = "write.lock";
const OBJECTS: &str = "objects";

#[derive(Debug)]
pub enum RevisionError {
    Io {
        path: PathBuf,
        source: io::Error,
    },
    Project(ProjectError),
    Invalid(String),
    RevisionNotFound(u64),
    StaleHead {
        expected: Option<u64>,
        actual: Option<u64>,
    },
    DraftChanged {
        expected: String,
        actual: Option<String>,
    },
}

impl fmt::Display for RevisionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => write!(f, "{}: {source}", path.display()),
            Self::Project(error) => error.fmt(f),
            Self::Invalid(message) => write!(f, "invalid revision repository: {message}"),
            Self::RevisionNotFound(number) => write!(f, "revision {number} does not exist"),
            Self::StaleHead { expected, actual } => write!(
                f,
                "revision head changed from {} to {}",
                expected.map_or_else(|| "empty".into(), |number| number.to_string()),
                actual.map_or_else(|| "empty".into(), |number| number.to_string())
            ),
            Self::DraftChanged { .. } => f.write_str("the project file changed on disk"),
        }
    }
}

impl std::error::Error for RevisionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Project(source) => Some(source),
            _ => None,
        }
    }
}

impl From<ProjectError> for RevisionError {
    fn from(error: ProjectError) -> Self {
        Self::Project(error)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RevisionRecord {
    pub number: u64,
    pub parent: Option<u64>,
    pub snapshot: String,
    pub author: String,
    pub note: String,
    pub timestamp_unix_s: u64,
    pub restored_from: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IssueRecord {
    pub revision: u64,
    pub author: String,
    pub reason: String,
    pub timestamp_unix_s: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cited_run: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RevisionHistory {
    /// Assigned when the first revision is published.
    pub lineage: Option<RevisionLineage>,
    /// Highest IDs allocated for units, streams, reactions and reaction sets.
    pub allocation_floors: [u64; 4],
    /// Oldest revision first.
    pub revisions: Vec<RevisionRecord>,
    /// Issues in publication order.
    pub issues: Vec<IssueRecord>,
    /// Scope of a selective package opened for feedback.
    pub review_scope: Option<ReviewScope>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewScope {
    pub subject_revision: u64,
    pub source_current_issue: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RevisionLineage {
    pub id: String,
    /// Digest of the raw project file when this history began, if it existed.
    /// The file alone does not establish any earlier revision history.
    pub source_sha256: Option<String>,
}

impl RevisionHistory {
    fn require_writable(&self) -> Result<(), RevisionError> {
        if self.review_scope.is_some() {
            return Err(RevisionError::Invalid(
                "this review copy accepts feedback only; open the source project to write revisions".into(),
            ));
        }
        Ok(())
    }

    pub fn head(&self) -> Option<u64> {
        self.revisions.last().map(|revision| revision.number)
    }

    pub fn current_issue_revision(&self) -> Option<u64> {
        self.review_scope.as_ref().map_or_else(
            || self.issues.last().map(|issue| issue.revision),
            |scope| scope.source_current_issue,
        )
    }

    fn revision(&self, number: u64) -> Result<&RevisionRecord, RevisionError> {
        self.revisions
            .binary_search_by_key(&number, |record| record.number)
            .map(|index| &self.revisions[index])
            .map_err(|_| RevisionError::RevisionNotFound(number))
    }

    fn reserve_allocations(&mut self, project: &Project) -> bool {
        let captured = project.flowsheet.allocation_floors();
        let merged =
            std::array::from_fn(|index| self.allocation_floors[index].max(captured[index]));
        let increased = merged != self.allocation_floors;
        self.allocation_floors = merged;
        increased
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format_version: u64,
    head: Option<u64>,
    lineage: RevisionLineage,
    allocation_floors: [u64; 4],
    revisions: Vec<RevisionRecord>,
    issues: Vec<IssueRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    review_scope: Option<ReviewScope>,
}

impl Manifest {
    fn into_history(self) -> Result<RevisionHistory, RevisionError> {
        if self.format_version != FORMAT_VERSION {
            return Err(RevisionError::Invalid(format!(
                "manifest version {} is unsupported",
                self.format_version
            )));
        }

        validate_digest(&self.lineage.id)?;
        if let Some(source) = &self.lineage.source_sha256 {
            validate_digest(source)?;
        }
        if self
            .allocation_floors
            .iter()
            .any(|&floor| floor > MAX_IDENTIFIER)
        {
            return Err(RevisionError::Invalid(format!(
                "allocation floors exceed {MAX_IDENTIFIER}"
            )));
        }
        let history = RevisionHistory {
            lineage: Some(self.lineage),
            allocation_floors: self.allocation_floors,
            revisions: self.revisions,
            issues: self.issues,
            review_scope: self.review_scope,
        };
        let mut parent = None;
        for (index, record) in history.revisions.iter().enumerate() {
            let parent_is_valid = if history.review_scope.is_some() {
                record.number > parent.unwrap_or(0)
                    && record.parent == record.number.checked_sub(1).filter(|parent| *parent != 0)
            } else {
                record.number == index as u64 + 1 && record.parent == parent
            };
            if !parent_is_valid {
                return Err(RevisionError::Invalid(format!(
                    "invalid revision number or parent at position {}",
                    index + 1
                )));
            }
            validate_digest(&record.snapshot)?;
            require_text("revision author", &record.author)?;
            if let Some(source) = record.restored_from
                && (source == 0 || source >= record.number)
            {
                return Err(RevisionError::Invalid(format!(
                    "revision {} has an invalid restore source",
                    record.number
                )));
            }
            parent = Some(record.number);
        }
        if self.head.is_none() || self.head != history.head() {
            return Err(RevisionError::Invalid(
                "manifest head does not match history".into(),
            ));
        }
        for issue in &history.issues {
            history.revision(issue.revision)?;
            require_text("issue author", &issue.author)?;
            require_text("issue reason", &issue.reason)?;
            if let Some(run) = &issue.cited_run {
                require_text("cited run", run)?;
            }
        }
        if let Some(scope) = &history.review_scope {
            history.revision(scope.subject_revision)?;
            if scope.source_current_issue == Some(0) || history.revisions.len() > 2 {
                return Err(RevisionError::Invalid(
                    "invalid review package scope".into(),
                ));
            }
        }

        Ok(history)
    }
}

/// A revision repository associated with one canonical project file path.
#[derive(Debug, Clone)]
pub struct RevisionStore {
    project_path: PathBuf,
    directory: PathBuf,
}

impl RevisionStore {
    /// Opens a repository handle without creating any files. For a new project,
    /// resolves the existing parent directory and retains the project filename.
    pub fn for_project(path: &Path) -> Result<Self, RevisionError> {
        let project_path = canonical_project_path(path)?;
        let name = project_path.file_name().ok_or_else(|| {
            RevisionError::Invalid(format!("{} is not a project file path", path.display()))
        })?;
        let mut sidecar = OsString::from(name);
        sidecar.push(".revisions");
        let directory = project_path.with_file_name(sidecar);
        Ok(Self {
            project_path,
            directory,
        })
    }

    /// Canonical file path used to derive this repository's directory.
    pub fn project_path(&self) -> &Path {
        &self.project_path
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    /// Checks for a published manifest. Use [Self::history] to validate it.
    pub fn is_enabled(&self) -> Result<bool, RevisionError> {
        Ok(directory_exists(&self.directory)?
            && regular_file_exists(&self.directory.join(MANIFEST))?)
    }

    pub fn history(&self) -> Result<RevisionHistory, RevisionError> {
        if !directory_exists(&self.directory)? {
            return Ok(RevisionHistory::default());
        }
        let path = self.directory.join(MANIFEST);
        let Some(bytes) = read_bounded(&path, MAX_MANIFEST_BYTES)? else {
            return Ok(RevisionHistory::default());
        };
        let manifest: Manifest = serde_json::from_slice(&bytes)
            .map_err(|error| RevisionError::Invalid(format!("{}: {error}", path.display())))?;
        manifest.into_history()
    }

    pub fn is_review_copy(&self) -> Result<bool, RevisionError> {
        Ok(self.history()?.review_scope.is_some())
    }

    /// Builds the bounded manifest used by a full backup or a selective
    /// review package. The first selected revision is the review subject.
    pub fn package_history_artifact(
        &self,
        selected: Option<&[u64]>,
    ) -> Result<Vec<u8>, RevisionError> {
        let mut history = self.history()?;
        if history.head().is_none() && selected.is_none() {
            return Ok(Vec::new());
        }
        history.require_writable()?;
        if let Some(numbers) = selected {
            let [subject, ..] = numbers else {
                return Err(RevisionError::Invalid("select a revision to review".into()));
            };
            if numbers.len() > 2 {
                return Err(RevisionError::Invalid(
                    "select at most one comparison revision".into(),
                ));
            }
            for number in numbers {
                history.revision(*number)?;
            }
            history.review_scope = Some(ReviewScope {
                subject_revision: *subject,
                source_current_issue: history.current_issue_revision(),
            });
            history
                .revisions
                .retain(|record| numbers.contains(&record.number));
            history.issues.retain(|issue| issue.revision == *subject);
        }
        self.encode_manifest(history)
    }

    pub fn save_revision(
        &self,
        expected_head: Option<u64>,
        project: &Project,
        author: &str,
        note: &str,
        restored_from: Option<u64>,
    ) -> Result<RevisionRecord, RevisionError> {
        let _lock = self.lock()?;
        let mut history = self.history_at(expected_head)?;
        if history.lineage.is_none() {
            history.lineage = Some(self.new_lineage(self.draft_digest()?)?);
        }
        self.save_locked(history, project, author, note, restored_from)
    }

    pub fn save_revision_checked(
        &self,
        expected_head: Option<u64>,
        expected_draft_sha256: &str,
        project: &Project,
        author: &str,
        note: &str,
        restored_from: Option<u64>,
    ) -> Result<RevisionRecord, RevisionError> {
        let _lock = self.lock()?;
        let mut history = self.history_at(expected_head)?;
        self.check_draft(expected_draft_sha256)?;
        if history.lineage.is_none() {
            history.lineage = Some(self.new_lineage(Some(expected_draft_sha256.into()))?);
        }
        self.save_locked(history, project, author, note, restored_from)
    }

    fn save_locked(
        &self,
        mut history: RevisionHistory,
        project: &Project,
        author: &str,
        note: &str,
        restored_from: Option<u64>,
    ) -> Result<RevisionRecord, RevisionError> {
        require_text("revision author", author)?;
        let bytes = snapshot_bytes(project)?;
        let snapshot = sha256(&bytes);
        if let Some(source) = restored_from {
            let mut original = self.load_snapshot(&history.revision(source)?.snapshot)?;
            // Restores carry forward allocation floors so newer IDs cannot
            // be reassigned to unrelated objects after restoring old inputs.
            original.preserve_allocations_from(project);
            if snapshot_bytes(&original)? != bytes {
                return Err(RevisionError::Invalid(
                    "the restored project differs from the source revision".into(),
                ));
            }
        }
        self.write_snapshot(&snapshot, &bytes)?;
        let record = RevisionRecord {
            // The bounded, validated manifest holds consecutive revisions starting at 1.
            number: history.revisions.len() as u64 + 1,
            parent: history.head(),
            snapshot,
            author: author.into(),
            note: note.into(),
            timestamp_unix_s: now_unix(),
            restored_from,
        };
        history.revisions.push(record.clone());
        history.reserve_allocations(project);
        self.publish(history)?;
        Ok(record)
    }

    pub fn load_revision(&self, number: u64) -> Result<Project, RevisionError> {
        let history = self.history()?;
        self.load_snapshot(&history.revision(number)?.snapshot)
    }

    pub fn issue_revision(
        &self,
        expected_head: Option<u64>,
        number: u64,
        author: &str,
        reason: &str,
    ) -> Result<IssueRecord, RevisionError> {
        self.issue_revision_with_run(expected_head, number, author, reason, None)
    }

    pub fn issue_revision_with_run(
        &self,
        expected_head: Option<u64>,
        number: u64,
        author: &str,
        reason: &str,
        cited_run: Option<&str>,
    ) -> Result<IssueRecord, RevisionError> {
        let _lock = self.lock()?;
        let mut history = self.history_at(expected_head)?;
        require_text("issue author", author)?;
        require_text("issue reason", reason)?;
        let snapshot = &history.revision(number)?.snapshot;
        self.load_snapshot(snapshot)?;
        if let Some(run_id) = cited_run {
            let run = crate::study_run::get_run(self, run_id)
                .map_err(|error| RevisionError::Invalid(error.to_string()))?;
            if &run.snapshot != snapshot
                || !matches!(
                    run.outcome,
                    Some(crate::study_run::RunOutcome::Completed { .. })
                )
            {
                return Err(RevisionError::Invalid(
                    "the cited run must have completed against this exact snapshot".into(),
                ));
            }
            crate::study_run::run_result(self, run_id)
                .map_err(|error| RevisionError::Invalid(error.to_string()))?;
        }
        let issue = IssueRecord {
            revision: number,
            author: author.into(),
            reason: reason.into(),
            timestamp_unix_s: now_unix(),
            cited_run: cited_run.map(str::to_owned),
        };
        history.issues.push(issue.clone());
        self.publish(history)?;
        Ok(issue)
    }

    /// Captures the same project bytes as a revision, without moving the head.
    pub fn capture_snapshot(&self, project: &Project) -> Result<String, RevisionError> {
        let bytes = snapshot_bytes(project)?;
        let digest = sha256(&bytes);
        let _lock = self.lock()?;
        let mut history = self.history()?;
        history.require_writable()?;
        self.write_snapshot(&digest, &bytes)?;
        if history.head().is_some() && history.reserve_allocations(project) {
            self.publish(history)?;
        }
        Ok(digest)
    }

    pub fn load_snapshot(&self, digest: &str) -> Result<Project, RevisionError> {
        decode_snapshot(&self.snapshot_artifact(digest)?)
    }

    /// Returns the original snapshot bytes after verifying their SHA-256.
    pub fn snapshot_artifact(&self, digest: &str) -> Result<Vec<u8>, RevisionError> {
        validate_digest(digest)?;
        let objects = self.directory.join(OBJECTS);
        let path = objects.join(digest);
        let bytes = if directory_exists(&self.directory)? && directory_exists(&objects)? {
            read_bounded(&path, MAX_PROJECT_FILE_BYTES)?
        } else {
            None
        };
        let bytes =
            bytes.ok_or_else(|| RevisionError::Invalid(format!("missing snapshot {digest}")))?;
        verify_digest(digest, &bytes)?;
        Ok(bytes)
    }

    /// Replaces the editable project only if the raw file still has the
    /// expected digest. Cooperating draft and history writers share the lock.
    pub fn write_draft(&self, expected_sha256: &str, contents: &[u8]) -> Result<(), RevisionError> {
        check_size(
            &self.project_path,
            contents.len() as u64,
            MAX_PROJECT_FILE_BYTES,
        )?;
        let _lock = self.lock()?;
        self.history()?.require_writable()?;
        self.check_draft(expected_sha256)?;
        Ok(write_atomically(&self.project_path, contents)?)
    }

    pub(crate) fn lock(&self) -> Result<File, RevisionError> {
        ensure_directory(&self.directory)?;
        let path = self.directory.join(LOCK_FILE);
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

    fn history_at(&self, expected_head: Option<u64>) -> Result<RevisionHistory, RevisionError> {
        let history = self.history()?;
        history.require_writable()?;
        let actual = history.head();
        if actual != expected_head {
            return Err(RevisionError::StaleHead {
                expected: expected_head,
                actual,
            });
        }
        Ok(history)
    }

    fn publish(&self, history: RevisionHistory) -> Result<(), RevisionError> {
        let bytes = self.encode_manifest(history)?;
        Ok(write_atomically(&self.directory.join(MANIFEST), &bytes)?)
    }

    fn encode_manifest(&self, history: RevisionHistory) -> Result<Vec<u8>, RevisionError> {
        let manifest = Manifest {
            format_version: FORMAT_VERSION,
            head: history.head(),
            lineage: history
                .lineage
                .ok_or_else(|| RevisionError::Invalid("manifest is missing a lineage ID".into()))?,
            allocation_floors: history.allocation_floors,
            revisions: history.revisions,
            issues: history.issues,
            review_scope: history.review_scope,
        };
        let path = self.directory.join(MANIFEST);
        let mut bytes = serde_json::to_vec_pretty(&manifest)
            .map_err(|error| RevisionError::Invalid(format!("{}: {error}", path.display())))?;
        bytes.push(b'\n');
        check_size(&path, bytes.len() as u64, MAX_MANIFEST_BYTES)?;
        Ok(bytes)
    }

    fn check_draft(&self, expected: &str) -> Result<(), RevisionError> {
        validate_digest(expected)?;
        let actual = self.draft_digest()?;
        if actual.as_deref() != Some(expected) {
            return Err(RevisionError::DraftChanged {
                expected: expected.into(),
                actual,
            });
        }
        Ok(())
    }

    fn draft_digest(&self) -> Result<Option<String>, RevisionError> {
        Ok(read_bounded(&self.project_path, MAX_PROJECT_FILE_BYTES)?.map(|bytes| sha256(&bytes)))
    }

    fn new_lineage(&self, source_sha256: Option<String>) -> Result<RevisionLineage, RevisionError> {
        let mut entropy = [0; 32];
        getrandom::fill(&mut entropy)
            .map_err(|error| io_error(&self.directory, io::Error::other(error.to_string())))?;
        Ok(RevisionLineage {
            id: sha256(&entropy),
            source_sha256,
        })
    }

    fn write_snapshot(&self, digest: &str, bytes: &[u8]) -> Result<(), RevisionError> {
        // A project may serialize while still violating the reader's schema,
        // such as a feed with an incorrect number of mole fractions.
        decode_snapshot(bytes)?;
        let objects = self.directory.join(OBJECTS);
        ensure_directory(&objects)?;
        let path = objects.join(digest);
        if let Some(existing) = read_bounded(&path, MAX_PROJECT_FILE_BYTES)? {
            verify_digest(digest, &existing)?;
            if existing != bytes {
                return Err(RevisionError::Invalid(format!(
                    "snapshot {digest} has different contents"
                )));
            }
            return Ok(());
        }
        Ok(write_atomically(&path, bytes)?)
    }
}

/// Lowercase hexadecimal SHA-256 of exactly the supplied bytes.
pub fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// Deterministic project file bytes shared by revisions and study runs.
pub fn snapshot_bytes(project: &Project) -> Result<Vec<u8>, RevisionError> {
    Ok(project.snapshot_json()?.into_bytes())
}

fn decode_snapshot(bytes: &[u8]) -> Result<Project, RevisionError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|error| RevisionError::Invalid(format!("snapshot is not UTF-8: {error}")))?;
    let project = Project::from_json(text)?;
    if project.results.is_some() {
        return Err(RevisionError::Invalid(
            "snapshot contains cached results".into(),
        ));
    }
    Ok(project)
}

fn verify_digest(expected: &str, bytes: &[u8]) -> Result<(), RevisionError> {
    if sha256(bytes) != expected {
        return Err(RevisionError::Invalid(format!(
            "snapshot {expected} failed SHA-256 verification"
        )));
    }
    Ok(())
}

fn validate_digest(digest: &str) -> Result<(), RevisionError> {
    if digest.len() != 64
        || !digest
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(RevisionError::Invalid(
            "expected a lowercase hexadecimal SHA-256 digest".into(),
        ));
    }
    Ok(())
}

fn require_text(field: &str, text: &str) -> Result<(), RevisionError> {
    if text.trim().is_empty() {
        return Err(RevisionError::Invalid(format!("{field} is required")));
    }
    Ok(())
}

fn canonical_project_path(path: &Path) -> Result<PathBuf, RevisionError> {
    match fs::canonicalize(path) {
        Ok(resolved) => {
            if !regular_file_exists(&resolved)? {
                return Err(io_error(&resolved, io::ErrorKind::NotFound.into()));
            }
            Ok(resolved)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            // A dangling link is an invalid project path. Treating it as a new
            // file would put its history next to the link and later lose the association.
            match fs::symlink_metadata(path) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                _ => return Err(io_error(path, error)),
            }
            let name = path.file_name().ok_or_else(|| io_error(path, error))?;
            let parent = path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            Ok(fs::canonicalize(parent)
                .map_err(|error| io_error(parent, error))?
                .join(name))
        }
        Err(error) => Err(io_error(path, error)),
    }
}

fn ensure_directory(path: &Path) -> Result<(), RevisionError> {
    match fs::create_dir(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            if directory_exists(path)? {
                Ok(())
            } else {
                Err(io_error(path, error))
            }
        }
        Err(error) => Err(io_error(path, error)),
    }
}

fn directory_exists(path: &Path) -> Result<bool, RevisionError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => Ok(true),
        Ok(_) => Err(RevisionError::Invalid(format!(
            "{} is not a directory",
            path.display()
        ))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(io_error(path, error)),
    }
}

fn regular_file_exists(path: &Path) -> Result<bool, RevisionError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => Ok(true),
        Ok(_) => Err(RevisionError::Invalid(format!(
            "{} is not a regular file",
            path.display()
        ))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(io_error(path, error)),
    }
}

fn read_bounded(path: &Path, limit: u64) -> Result<Option<Vec<u8>>, RevisionError> {
    if !regular_file_exists(path)? {
        return Ok(None);
    }
    let file = File::open(path).map_err(|error| io_error(path, error))?;
    let len = file
        .metadata()
        .map_err(|error| io_error(path, error))?
        .len();
    check_size(path, len, limit)?;
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| io_error(path, error))?;
    check_size(path, bytes.len() as u64, limit)?;
    Ok(Some(bytes))
}

fn check_size(path: &Path, len: u64, limit: u64) -> Result<(), RevisionError> {
    if len > limit {
        return Err(RevisionError::Invalid(format!(
            "{} exceeds the {limit}-byte limit",
            path.display()
        )));
    }
    Ok(())
}

fn io_error(path: &Path, source: io::Error) -> RevisionError {
    RevisionError::Io {
        path: path.into(),
        source,
    }
}

#[cfg(test)]
mod tests {
    use std::ops::ControlFlow;
    use std::sync::Barrier;
    use std::thread;

    use flowsheet_core::UnitKind;

    use super::*;
    use crate::{CubicVariantChoice, demonstration, solve_project};

    fn new_store() -> (tempfile::TempDir, RevisionStore, Project) {
        let dir = tempfile::tempdir().unwrap();
        let store = RevisionStore::for_project(&dir.path().join("Plant.flowsheet.json")).unwrap();
        let project = demonstration(CubicVariantChoice::PengRobinson);
        (dir, store, project)
    }

    #[test]
    fn competing_writers_can_publish_one_revision_from_an_expected_head() {
        let (_dir, store, project) = new_store();
        let barrier = Barrier::new(2);
        let results = thread::scope(|scope| {
            let save = || {
                barrier.wait();
                store.save_revision(None, &project, "Engineer", "", None)
            };
            let first = scope.spawn(save);
            let second = scope.spawn(save);
            [first.join().unwrap(), second.join().unwrap()]
        });
        assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
        assert!(results.iter().any(|result| matches!(
            result,
            Err(RevisionError::StaleHead {
                expected: None,
                actual: Some(1)
            })
        )));
        assert_eq!(
            store
                .save_revision(Some(1), &project, "Engineer", "next", None)
                .unwrap()
                .number,
            2
        );
        assert!(matches!(
            store.issue_revision(Some(1), 1, "Reviewer", "release"),
            Err(RevisionError::StaleHead {
                expected: Some(1),
                actual: Some(2)
            })
        ));
    }

    #[test]
    fn unpublished_objects_and_partial_manifest_temps_do_not_change_history() {
        let (_dir, store, mut project) = new_store();
        assert_eq!(store.history().unwrap(), RevisionHistory::default());
        assert!(!store.is_enabled().unwrap());
        assert!(!store.directory().exists());
        let original = store
            .save_revision(None, &project, "Engineer", "initial", None)
            .unwrap();
        assert!(store.is_enabled().unwrap());
        project.layout.first_entry().unwrap().insert([45.0, 90.0]);
        let orphan = store.capture_snapshot(&project).unwrap();
        assert_ne!(orphan, original.snapshot);
        fs::write(
            store.directory().join(".manifest.json.interrupted.tmp"),
            b"{",
        )
        .unwrap();

        assert_eq!(store.history().unwrap().revisions, vec![original]);
        assert!(matches!(
            store.load_revision(2),
            Err(RevisionError::RevisionNotFound(2))
        ));
        let next = store
            .save_revision(Some(1), &project, "Engineer", "retry", None)
            .unwrap();
        assert_eq!(next.snapshot, orphan);
        assert_eq!(store.history().unwrap().head(), Some(2));
    }

    #[test]
    fn snapshots_deduplicate_bytes_without_cached_results_and_keep_layout() {
        let (_dir, store, mut project) = new_store();
        assert_eq!(
            sha256(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let bytes = snapshot_bytes(&project).unwrap();
        let first = store
            .save_revision(None, &project, "Engineer", "", None)
            .unwrap();
        let package = project.package.prepare().unwrap();
        project.results =
            Some(solve_project(&project, &package, |_| ControlFlow::Continue(()), 1).unwrap());

        let second = store
            .save_revision(Some(1), &project, "Engineer", "", None)
            .unwrap();
        assert_eq!(first.snapshot, second.snapshot);
        assert_eq!(store.capture_snapshot(&project).unwrap(), first.snapshot);
        let objects = store.directory().join(OBJECTS);
        assert_eq!(fs::read_dir(&objects).unwrap().count(), 1);
        assert_eq!(fs::read(objects.join(&first.snapshot)).unwrap(), bytes);
        assert_eq!(store.snapshot_artifact(&first.snapshot).unwrap(), bytes);
        let saved = store.load_revision(2).unwrap();
        assert!(saved.results.is_none());
        assert_eq!(saved.layout, project.layout);
    }

    #[test]
    fn unreadable_projects_do_not_advance_the_head() {
        let (_dir, store, mut project) = new_store();
        project.feeds.first_entry().unwrap().get_mut().clear();
        assert!(
            store
                .save_revision(None, &project, "Engineer", "", None)
                .is_err()
        );
        assert!(store.capture_snapshot(&project).is_err());
        assert_eq!(store.history().unwrap(), RevisionHistory::default());
    }

    #[cfg(unix)]
    #[test]
    fn project_aliases_share_history_and_symlinked_objects_are_rejected() {
        let (dir, store, project) = new_store();
        project.save(store.project_path()).unwrap();
        let alias = dir.path().join("Alias.flowsheet.json");
        std::os::unix::fs::symlink(store.project_path(), &alias).unwrap();
        let aliased = RevisionStore::for_project(&alias).unwrap();
        assert_eq!(aliased.directory(), store.directory());
        let record = aliased
            .save_revision(None, &project, "Engineer", "", None)
            .unwrap();
        assert_eq!(store.history().unwrap().head(), Some(1));

        let object = store.directory().join(OBJECTS).join(record.snapshot);
        let outside = dir.path().join("outside");
        fs::rename(&object, &outside).unwrap();
        std::os::unix::fs::symlink(&outside, &object).unwrap();
        assert!(store.load_revision(1).is_err());
    }

    #[test]
    fn restore_keeps_later_allocation_history_and_issue_leaves_the_head() {
        let (_dir, store, mut project) = new_store();
        let original = store
            .save_revision(None, &project, "Engineer", "original", None)
            .unwrap();
        let later_id = project.flowsheet.add_unit(UnitKind::Product);
        store
            .save_revision(Some(1), &project, "Engineer", "draft", None)
            .unwrap();

        let mut restored = store.load_revision(1).unwrap();
        restored.preserve_allocations_from(&project);
        let revision = store
            .save_revision(Some(2), &restored, "Engineer", "restore", Some(1))
            .unwrap();
        assert_eq!(revision.parent, Some(2));
        assert_eq!(revision.restored_from, Some(1));
        assert_ne!(revision.snapshot, original.snapshot);
        let mut saved = store.load_revision(3).unwrap();
        assert_eq!(
            saved.flowsheet.units().count(),
            restored.flowsheet.units().count()
        );
        assert_ne!(saved.flowsheet.add_unit(UnitKind::Product), later_id);
        assert!(
            store
                .save_revision(Some(3), &project, "Engineer", "wrong project", Some(1))
                .is_err()
        );
        assert!(
            store
                .issue_revision(Some(3), 4, "Reviewer", "missing")
                .is_err()
        );
        assert!(store.issue_revision(Some(3), 1, "Reviewer", " ").is_err());
        let issue = store
            .issue_revision(Some(3), 1, "Reviewer", "approved")
            .unwrap();
        let history = store.history().unwrap();
        assert_eq!(history.issues, vec![issue]);
        assert_eq!(history.head(), Some(3));
    }

    #[test]
    fn lineage_keeps_ids_from_revisions_and_runs_when_the_draft_is_older() {
        let (_dir, store, project) = new_store();
        project.save(store.project_path()).unwrap();
        let digest = sha256(&fs::read(store.project_path()).unwrap());
        store
            .save_revision_checked(None, &digest, &project, "Engineer", "", None)
            .unwrap();
        let mut newer = project.clone();
        let retired = newer.flowsheet.add_unit(UnitKind::Product);
        store
            .save_revision_checked(Some(1), &digest, &newer, "Engineer", "", None)
            .unwrap();

        let mut reopened = Project::load(store.project_path()).unwrap();
        reopened
            .flowsheet
            .reserve_identifiers(store.history().unwrap().allocation_floors);
        assert_ne!(reopened.flowsheet.add_unit(UnitKind::Product), retired);

        let mut run = project.clone();
        let high_water = [1000, 2000, 3000, 4000];
        run.flowsheet.reserve_identifiers(high_water);
        store.capture_snapshot(&run).unwrap();
        assert_eq!(store.history().unwrap().head(), Some(2));
        assert_eq!(store.history().unwrap().allocation_floors, high_water);

        let original = store.load_revision(1).unwrap();
        store
            .save_revision(Some(2), &original, "Engineer", "restore", Some(1))
            .unwrap();
        assert_eq!(store.history().unwrap().allocation_floors, high_water);
    }

    #[test]
    fn tampered_objects_and_invalid_digest_paths_are_rejected() {
        let (_dir, store, project) = new_store();
        let first = store
            .save_revision(None, &project, "Engineer", "", None)
            .unwrap();
        let object = store.directory().join(OBJECTS).join(first.snapshot);
        fs::write(&object, b"tampered").unwrap();
        for error in [
            store.load_revision(1).unwrap_err(),
            store.capture_snapshot(&project).unwrap_err(),
            store
                .issue_revision(Some(1), 1, "Reviewer", "release")
                .unwrap_err(),
        ] {
            assert!(error.to_string().contains("failed SHA-256 verification"));
        }
        assert!(store.load_snapshot("../manifest.json").is_err());
        assert!(store.history().unwrap().issues.is_empty());
        assert_eq!(fs::read(object).unwrap(), b"tampered");
    }

    #[test]
    fn manifest_rejects_bad_schema_references_and_oversize() {
        let (_dir, store, project) = new_store();
        store
            .save_revision(None, &project, "Engineer", "", None)
            .unwrap();
        store
            .issue_revision(Some(1), 1, "Reviewer", "release")
            .unwrap();
        let path = store.directory().join(MANIFEST);
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();

        for (pointer, value) in [
            ("/format_version", serde_json::json!(999)),
            ("/head", serde_json::json!(2)),
            ("/revisions/0/number", serde_json::json!(2)),
            ("/revisions/0/parent", serde_json::json!(1)),
            ("/revisions/0/restored_from", serde_json::json!(1)),
            (
                "/revisions/0/snapshot",
                serde_json::json!("../manifest.json"),
            ),
            ("/issues/0/revision", serde_json::json!(2)),
            ("/lineage/id", serde_json::json!("unrecognized ID")),
            (
                "/allocation_floors/0",
                serde_json::json!(MAX_IDENTIFIER + 1),
            ),
        ] {
            let mut invalid = manifest.clone();
            *invalid.pointer_mut(pointer).unwrap() = value;
            fs::write(&path, serde_json::to_vec(&invalid).unwrap()).unwrap();
            assert!(store.history().is_err(), "{pointer}");
        }
        let mut invalid = manifest;
        invalid["unrecognized"] = serde_json::json!(true);
        fs::write(&path, serde_json::to_vec(&invalid).unwrap()).unwrap();
        assert!(store.history().is_err());
        File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_len(MAX_MANIFEST_BYTES + 1)
            .unwrap();
        assert!(store.history().unwrap_err().to_string().contains("exceeds"));
    }

    #[test]
    fn checked_actions_detect_draft_changes_and_lineage_preserves_original_digest() {
        let (dir, store, mut project) = new_store();
        project.save(store.project_path()).unwrap();
        let reopened = RevisionStore::for_project(store.project_path()).unwrap();
        assert_eq!(reopened.directory(), store.directory());
        let digest = sha256(&fs::read(store.project_path()).unwrap());
        let first = store
            .save_revision_checked(None, &digest, &project, "Engineer", "", None)
            .unwrap();
        let lineage = store.history().unwrap().lineage.unwrap();
        assert_eq!(lineage.source_sha256.as_deref(), Some(digest.as_str()));

        project.layout.first_entry().unwrap().insert([45.0, 90.0]);
        let changed = project.to_json().unwrap();
        store.write_draft(&digest, changed.as_bytes()).unwrap();
        assert!(matches!(
            store.save_revision_checked(
                Some(first.number),
                &digest,
                &project,
                "Engineer",
                "",
                None
            ),
            Err(RevisionError::DraftChanged { .. })
        ));
        assert!(matches!(
            store.write_draft(&digest, b"stale"),
            Err(RevisionError::DraftChanged { .. })
        ));
        assert_eq!(fs::read_to_string(store.project_path()).unwrap(), changed);
        let digest = sha256(changed.as_bytes());
        store
            .save_revision_checked(Some(1), &digest, &project, "Engineer", "", None)
            .unwrap();
        assert_eq!(reopened.history().unwrap().lineage, Some(lineage.clone()));

        let other_path = dir.path().join("Other.flowsheet.json");
        project.save(&other_path).unwrap();
        let other = RevisionStore::for_project(&other_path).unwrap();
        assert!(other.history().unwrap().revisions.is_empty());
        other
            .save_revision(None, &project, "Engineer", "", None)
            .unwrap();
        assert_ne!(other.history().unwrap().lineage.unwrap().id, lineage.id);
    }
}
