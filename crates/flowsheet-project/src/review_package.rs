//! Portable, versioned archives of a project's referenced artifacts.
//!
//! The file starts with a magic value and a length-prefixed JSON header.
//! Each following frame has a length-prefixed JSON descriptor and its raw
//! payload. A zero descriptor length marks the end, followed by a SHA-256 of
//! the header and the ordered, length-prefixed descriptors.
//! Version 2 identifies reply-linked run records without carrying the replies.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::review::{ReviewAction, ReviewError, ReviewStore};
use crate::revisions::{RevisionError, RevisionHistory, RevisionStore, sha256};
use crate::study_run::{RunError, RunOutcome, RunRecord, get_run, list_runs, run_result};
use crate::{MAX_PROJECT_FILE_BYTES, Project, ProjectError};

const MAGIC: &[u8] = b"FLOWSHEET-ARCHIVE\n";
const VERSION: u32 = 2;
const PROJECT: &str = "project.flowsheet.json";
const MANIFEST: &str = "manifest.json";
const OBJECTS: &str = "objects";
const RUNS: &str = "runs";
const RUN_RECORD: &str = "run.json";
const RUN_RESULT: &str = "result.json";
const MAX_DESCRIPTOR_BYTES: usize = 4096;
const MAX_ARTIFACTS: usize = 100_000;
const MAX_PAYLOAD_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_MANIFEST_BYTES: u64 = 16 * 1024 * 1024;
const MAX_RUN_RECORD_BYTES: u64 = 128 * 1024;

#[derive(Debug)]
pub enum PackageError {
    Io { path: PathBuf, source: io::Error },
    Invalid(String),
    DestinationExists(PathBuf),
    Project(ProjectError),
    Revision(RevisionError),
    Run(RunError),
    Review(ReviewError),
}

impl fmt::Display for PackageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => write!(f, "{}: {source}", path.display()),
            Self::Invalid(message) => write!(f, "invalid flowsheet package: {message}"),
            Self::DestinationExists(path) => write!(f, "{} already exists", path.display()),
            Self::Project(error) => error.fmt(f),
            Self::Revision(error) => error.fmt(f),
            Self::Run(error) => error.fmt(f),
            Self::Review(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for PackageError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Project(error) => Some(error),
            Self::Revision(error) => Some(error),
            Self::Run(error) => Some(error),
            Self::Review(error) => Some(error),
            Self::Invalid(_) | Self::DestinationExists(_) => None,
        }
    }
}

impl From<ProjectError> for PackageError {
    fn from(error: ProjectError) -> Self {
        Self::Project(error)
    }
}

impl From<RevisionError> for PackageError {
    fn from(error: RevisionError) -> Self {
        Self::Revision(error)
    }
}

impl From<RunError> for PackageError {
    fn from(error: RunError) -> Self {
        Self::Run(error)
    }
}

impl From<ReviewError> for PackageError {
    fn from(error: ReviewError) -> Self {
        Self::Review(error)
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Scope {
    Backup,
    Review {
        revision: u64,
        comparison: Option<u64>,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    version: u32,
    scope: Scope,
}

impl Header {
    fn current(scope: Scope) -> Self {
        Self {
            version: VERSION,
            scope,
        }
    }
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Artifact {
    Draft,
    History,
    Snapshot { digest: String },
    RunRecord { id: String },
    ReplyRunRecord { id: String },
    RunResult { id: String },
    Feedback,
}

impl Artifact {
    fn path(&self, store: &RevisionStore) -> PathBuf {
        let directory = store.directory();
        match self {
            Self::Draft => store.project_path().into(),
            Self::History => directory.join(MANIFEST),
            Self::Snapshot { digest } => directory.join(OBJECTS).join(digest),
            Self::RunRecord { id } | Self::ReplyRunRecord { id } => {
                directory.join(RUNS).join(id).join(RUN_RECORD)
            }
            Self::RunResult { id } => directory.join(RUNS).join(id).join(RUN_RESULT),
            Self::Feedback => directory.join(crate::review::REVIEW_FILE),
        }
    }

    fn limit(&self) -> u64 {
        match self {
            Self::History => MAX_MANIFEST_BYTES,
            Self::RunRecord { .. } | Self::ReplyRunRecord { .. } => MAX_RUN_RECORD_BYTES,
            Self::Feedback => crate::review::MAX_EVENT_BYTES,
            Self::Draft | Self::Snapshot { .. } | Self::RunResult { .. } => MAX_PROJECT_FILE_BYTES,
        }
    }

    fn validate(&self) -> Result<(), PackageError> {
        let valid = match self {
            Self::Snapshot { digest } => lowercase_hex(digest, 64),
            Self::RunRecord { id } | Self::ReplyRunRecord { id } | Self::RunResult { id } => {
                valid_run_id(id)
            }
            Self::Draft | Self::History | Self::Feedback => true,
        };
        if valid {
            Ok(())
        } else {
            Err(invalid(format!("invalid artifact identifier for {self:?}")))
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Descriptor {
    artifact: Artifact,
    length: u64,
    sha256: String,
}

#[derive(Default)]
struct Inventory {
    artifacts: BTreeSet<Artifact>,
    bytes: u64,
}

impl Inventory {
    fn register(&mut self, descriptor: &Descriptor) -> Result<(), PackageError> {
        descriptor.artifact.validate()?;
        if !lowercase_hex(&descriptor.sha256, 64) {
            return Err(invalid("invalid artifact SHA-256"));
        }
        if descriptor.length > descriptor.artifact.limit()
            || descriptor.length > MAX_PAYLOAD_BYTES - self.bytes
            || self.artifacts.len() >= MAX_ARTIFACTS
        {
            return Err(invalid(
                "package exceeds its artifact or payload size limit",
            ));
        }
        if !self.artifacts.insert(descriptor.artifact.clone()) {
            return Err(invalid(format!(
                "duplicate artifact {:?}",
                descriptor.artifact
            )));
        }
        self.bytes += descriptor.length;
        Ok(())
    }
}

impl Descriptor {
    fn verify(&self, bytes: &[u8]) -> Result<(), PackageError> {
        let digest = sha256(bytes);
        if digest != self.sha256 {
            return Err(invalid(format!(
                "{:?} failed package SHA-256 verification",
                self.artifact
            )));
        }
        if let Artifact::Snapshot { digest: expected } = &self.artifact
            && expected != &digest
        {
            return Err(invalid(format!(
                "snapshot {expected} has a different SHA-256"
            )));
        }
        Ok(())
    }
}

struct ArchiveWriter<'a> {
    path: &'a Path,
    file: BufWriter<File>,
    metadata_hash: Sha256,
    inventory: Inventory,
}

impl<'a> ArchiveWriter<'a> {
    fn new(path: &'a Path, header: Header) -> Result<Self, PackageError> {
        let file = new_file(path)?;
        let mut writer = Self {
            path,
            file: BufWriter::new(file),
            metadata_hash: Sha256::new(),
            inventory: Inventory::default(),
        };
        writer.write(MAGIC)?;
        writer.frame(&header)?;
        Ok(writer)
    }

    fn write(&mut self, data: &[u8]) -> Result<(), PackageError> {
        self.file
            .write_all(data)
            .map_err(|error| io_error(self.path, error))
    }

    fn frame(&mut self, value: &impl Serialize) -> Result<(), PackageError> {
        let bytes = serde_json::to_vec(value).map_err(invalid)?;
        if bytes.len() > MAX_DESCRIPTOR_BYTES {
            return Err(invalid("archive descriptor is too large"));
        }
        let length = (bytes.len() as u32).to_le_bytes();
        self.metadata_hash.update(length);
        self.metadata_hash.update(&bytes);
        self.write(&length)?;
        self.write(&bytes)
    }

    fn add(&mut self, artifact: Artifact, data: &[u8]) -> Result<(), PackageError> {
        let descriptor = Descriptor {
            artifact,
            length: data.len() as u64,
            sha256: sha256(data),
        };
        self.inventory.register(&descriptor)?;
        self.frame(&descriptor)?;
        self.write(data)
    }

    fn finish(mut self) -> Result<(), PackageError> {
        let digest = std::mem::take(&mut self.metadata_hash).finalize();
        self.write(&0u32.to_le_bytes())?;
        self.write(&digest)?;
        self.file
            .flush()
            .and_then(|()| self.file.get_ref().sync_all())
            .map_err(|error| io_error(self.path, error))
    }
}

struct ArchiveReader<'a> {
    path: &'a Path,
    file: BufReader<File>,
    metadata_hash: Sha256,
    inventory: Inventory,
}

impl<'a> ArchiveReader<'a> {
    fn open(path: &'a Path) -> Result<Self, PackageError> {
        require_type(path, false)?;
        let mut reader = Self {
            path,
            file: BufReader::new(File::open(path).map_err(|error| io_error(path, error))?),
            metadata_hash: Sha256::new(),
            inventory: Inventory::default(),
        };
        let mut magic = [0; MAGIC.len()];
        reader.read(&mut magic)?;
        if magic != MAGIC {
            return Err(invalid("unrecognized archive signature"));
        }
        Ok(reader)
    }

    fn read(&mut self, data: &mut [u8]) -> Result<(), PackageError> {
        self.file
            .read_exact(data)
            .map_err(|error| io_error(self.path, error))
    }

    fn frame<T: serde::de::DeserializeOwned>(&mut self) -> Result<Option<T>, PackageError> {
        let mut frame = [0; 4];
        self.read(&mut frame)?;
        let length = u32::from_le_bytes(frame) as usize;
        if length == 0 {
            return Ok(None);
        }
        if length > MAX_DESCRIPTOR_BYTES {
            return Err(invalid("archive descriptor is too large"));
        }
        let mut bytes = vec![0; length];
        self.read(&mut bytes)?;
        self.metadata_hash.update(frame);
        self.metadata_hash.update(&bytes);
        serde_json::from_slice(&bytes).map(Some).map_err(invalid)
    }

    fn extract(
        mut self,
        store: &RevisionStore,
    ) -> Result<(Header, BTreeSet<Artifact>), PackageError> {
        let header: Header = self
            .frame()?
            .ok_or_else(|| invalid("missing archive header"))?;
        if !(1..=VERSION).contains(&header.version) {
            return Err(invalid(format!(
                "unsupported archive version {}",
                header.version
            )));
        }
        while let Some(descriptor) = self.frame::<Descriptor>()? {
            self.inventory.register(&descriptor)?;
            let mut bytes = vec![0; descriptor.length as usize];
            self.read(&mut bytes)?;
            descriptor.verify(&bytes)?;
            write_new(&descriptor.artifact.path(store), &bytes)?;
        }
        let mut digest = [0; 32];
        self.read(&mut digest)?;
        let expected: [u8; 32] = self.metadata_hash.finalize().into();
        if digest != expected {
            return Err(invalid("archive metadata failed SHA-256 verification"));
        }
        let trailing = self
            .file
            .read(&mut [0])
            .map_err(|error| io_error(self.path, error))?;
        if trailing != 0 {
            return Err(invalid("trailing data after the archive"));
        }
        Ok((header, self.inventory.artifacts))
    }
}

/// Exports the selected revision, optional comparison and applicable review evidence.
pub fn write_review_package(
    store: &RevisionStore,
    revision: u64,
    comparison: Option<u64>,
    destination: &Path,
) -> Result<(), PackageError> {
    write_package(
        store,
        Scope::Review {
            revision,
            comparison,
        },
        destination,
    )
}

/// Exports the on-disk project and all referenced artifacts for recovery.
pub fn write_project_backup(store: &RevisionStore, destination: &Path) -> Result<(), PackageError> {
    write_package(store, Scope::Backup, destination)
}

/// Restores into a new directory and returns the project file's absolute path.
pub fn restore_package(archive: &Path, destination: &Path) -> Result<PathBuf, PackageError> {
    let destination = new_destination(destination)?;
    let reader = ArchiveReader::open(archive)?;
    let stage = Stage::beside(&destination)?;
    let store = RevisionStore::for_project(&stage.path.join(PROJECT))?;
    let (header, artifacts) = reader.extract(&store)?;
    validate_restoration(&store, header, &artifacts)?;
    stage.publish(&destination)?;
    Ok(destination.join(PROJECT))
}

fn write_package(
    store: &RevisionStore,
    scope: Scope,
    destination: &Path,
) -> Result<(), PackageError> {
    let destination = new_destination(destination)?;
    if destination.starts_with(store.directory()) {
        return Err(invalid(
            "choose an archive destination outside the revision repository",
        ));
    }
    let stage = Stage::beside(&destination)?;
    let staged_archive = stage.path.join("archive");
    let mut archive = ArchiveWriter::new(&staged_archive, Header::current(scope))?;

    check_type(store.directory(), true)?;
    let manifest = Artifact::History.path(store);
    check_type(&manifest, false)?;
    let history = store.history()?;
    let revisions = revisions_in_scope(&history, scope)?;
    let feedback = feedback_artifact(store, scope)?;
    let reply_runs = match scope {
        Scope::Backup => BTreeSet::new(),
        Scope::Review { revision, .. } => addressed_runs(store, &history, revision, &revisions)?,
    };
    let records = runs_in_scope(store, &history, scope, &revisions, &reply_runs, VERSION)?;
    let manifest_bytes = match scope {
        Scope::Backup => {
            let bytes = read_optional(&manifest, MAX_MANIFEST_BYTES)?;
            let draft = read_artifact(&Artifact::Draft, store)?;
            Project::from_json(std::str::from_utf8(&draft).map_err(invalid)?)?;
            archive.add(Artifact::Draft, &draft)?;
            bytes
        }
        Scope::Review { .. } => Some(store.package_history_artifact(Some(&revisions))?),
    };
    if let Some(bytes) = manifest_bytes {
        archive.add(Artifact::History, &bytes)?;
    }

    for digest in required_snapshots(&history, &revisions, &records) {
        check_type(&store.directory().join(OBJECTS), true)?;
        let artifact = Artifact::Snapshot {
            digest: digest.clone(),
        };
        check_type(&artifact.path(store), false)?;
        store.load_snapshot(&digest)?;
        archive.add(artifact, &store.snapshot_artifact(&digest)?)?;
    }
    for record in records.values() {
        let artifact = run_artifact(record.id.clone(), &reply_runs);
        let bytes = read_artifact(&artifact, store)?;
        let captured: RunRecord = serde_json::from_slice(&bytes).map_err(invalid)?;
        if &captured != record {
            return Err(invalid(format!("run {} changed during export", record.id)));
        }
        archive.add(artifact, &bytes)?;
        if let Some(RunOutcome::Completed { result_sha256 }) = &record.outcome {
            let artifact = Artifact::RunResult {
                id: record.id.clone(),
            };
            let bytes = read_artifact(&artifact, store)?;
            if sha256(&bytes) != *result_sha256 {
                return Err(invalid(format!(
                    "run {} result failed SHA-256 verification",
                    record.id
                )));
            }
            run_result(store, &record.id)?;
            archive.add(artifact, &bytes)?;
        }
    }
    if let Some(bytes) = feedback {
        archive.add(Artifact::Feedback, &bytes)?;
    }
    if store.history()? != history {
        return Err(invalid("revision history changed during export"));
    }
    archive.finish()?;
    // A hard link publishes the fully written local file only if the
    // destination is still absent. The staging link is removed on drop.
    fs::hard_link(&staged_archive, &destination)
        .map_err(|error| publication_error(&destination, error))
}

fn revisions_in_scope(history: &RevisionHistory, scope: Scope) -> Result<Vec<u64>, PackageError> {
    let revisions = match scope {
        Scope::Backup => history
            .revisions
            .iter()
            .map(|record| record.number)
            .collect(),
        Scope::Review {
            revision,
            comparison,
        } => {
            let mut selected = vec![revision];
            selected.extend(comparison.filter(|number| *number != revision));
            for number in &selected {
                if !history
                    .revisions
                    .iter()
                    .any(|record| record.number == *number)
                {
                    return Err(RevisionError::RevisionNotFound(*number).into());
                }
            }
            selected
        }
    };
    Ok(revisions)
}

fn all_runs(store: &RevisionStore) -> Result<Vec<RunRecord>, PackageError> {
    // Interrupted staging and transient files have no committed record.
    // An ID-shaped directory must still be a real directory, including
    // directories the normal listing would skip because they are symlinks.
    let root = store.directory().join(RUNS);
    if check_type(&root, true)? {
        for entry in fs::read_dir(&root).map_err(|error| io_error(&root, error))? {
            let entry = entry.map_err(|error| io_error(&root, error))?;
            if entry.file_name().to_str().is_some_and(valid_run_id) {
                require_type(&entry.path(), true)?;
                check_type(&entry.path().join(RUN_RECORD), false)?;
            }
        }
    }
    Ok(list_runs(store)?)
}

fn checked_run(store: &RevisionStore, id: &str) -> Result<RunRecord, PackageError> {
    if !valid_run_id(id) {
        return Err(invalid("invalid referenced run ID"));
    }
    let root = store.directory().join(RUNS);
    require_type(&root, true)?;
    require_type(&root.join(id), true)?;
    require_type(&root.join(id).join(RUN_RECORD), false)?;
    Ok(get_run(store, id)?)
}

fn addressed_runs(
    store: &RevisionStore,
    history: &RevisionHistory,
    subject: u64,
    revisions: &[u64],
) -> Result<BTreeSet<String>, PackageError> {
    let events = ReviewStore::new(store).events()?;
    let requests: BTreeSet<_> = events
        .iter()
        .filter_map(|event| match event.action {
            ReviewAction::Request { revision, .. } if revision == subject => Some(&event.id),
            _ => None,
        })
        .collect();
    let comments: BTreeSet<_> = events
        .iter()
        .filter_map(|event| match &event.action {
            ReviewAction::Comment { request_id, .. } if requests.contains(request_id) => {
                Some(&event.id)
            }
            _ => None,
        })
        .collect();
    let cited: BTreeSet<_> = events
        .iter()
        .filter_map(|event| match &event.action {
            ReviewAction::Reply {
                comment_id,
                addressed_run: Some(id),
                ..
            } if comments.contains(comment_id) => Some(id),
            _ => None,
        })
        .collect();

    let selected_snapshots = required_snapshots(history, revisions, &BTreeMap::new());
    let mut addressed = BTreeSet::new();
    for id in cited {
        let run = checked_run(store, id)?;
        if selected_snapshots.contains(&run.snapshot)
            && matches!(run.outcome, Some(RunOutcome::Completed { .. }))
        {
            addressed.insert(run.id);
        }
    }
    Ok(addressed)
}

fn run_artifact(id: String, reply_runs: &BTreeSet<String>) -> Artifact {
    if reply_runs.contains(&id) {
        Artifact::ReplyRunRecord { id }
    } else {
        Artifact::RunRecord { id }
    }
}

fn runs_in_scope(
    store: &RevisionStore,
    history: &RevisionHistory,
    scope: Scope,
    revisions: &[u64],
    reply_runs: &BTreeSet<String>,
    archive_version: u32,
) -> Result<BTreeMap<String, RunRecord>, PackageError> {
    let citations: Vec<_> = history
        .issues
        .iter()
        .filter(|issue| match scope {
            Scope::Backup => true,
            Scope::Review { revision, .. } => issue.revision == revision,
        })
        .filter_map(|issue| issue.cited_run.as_deref().map(|id| (issue.revision, id)))
        .collect();
    let candidates = if matches!(scope, Scope::Review { .. }) && !citations.is_empty() {
        let ids: BTreeSet<_> = citations
            .iter()
            .map(|(_, id)| *id)
            .chain(reply_runs.iter().map(String::as_str))
            .collect();
        ids.into_iter()
            .map(|id| checked_run(store, id))
            .collect::<Result<Vec<_>, _>>()?
    } else {
        all_runs(store)?
    };
    let selected_snapshots = required_snapshots(history, revisions, &BTreeMap::new());
    let subject_snapshot = match scope {
        Scope::Backup => None,
        Scope::Review { revision, .. } => history
            .revisions
            .iter()
            .find(|record| record.number == revision)
            .map(|record| &record.snapshot),
    };
    let records: BTreeMap<_, _> = candidates
        .into_iter()
        .filter(|record| {
            matches!(scope, Scope::Backup)
                || matches!(record.outcome, Some(RunOutcome::Completed { .. }))
                    && selected_snapshots.contains(&record.snapshot)
                    && (archive_version == 1
                        || subject_snapshot == Some(&record.snapshot)
                        || reply_runs.contains(&record.id))
        })
        .map(|record| (record.id.clone(), record))
        .collect();
    for (revision, id) in citations {
        let snapshot = history
            .revisions
            .iter()
            .find(|record| record.number == revision)
            .map(|record| &record.snapshot);
        let valid = records.get(id).is_some_and(|record| {
            snapshot == Some(&record.snapshot)
                && matches!(record.outcome, Some(RunOutcome::Completed { .. }))
        });
        if !valid {
            return Err(invalid(format!(
                "revision {revision} cites a missing or incompatible run {id}"
            )));
        }
    }
    for id in reply_runs {
        if !records.contains_key(id) {
            return Err(invalid(format!(
                "reply references a missing or incompatible run {id}"
            )));
        }
    }
    Ok(records)
}

fn required_snapshots(
    history: &RevisionHistory,
    revisions: &[u64],
    runs: &BTreeMap<String, RunRecord>,
) -> BTreeSet<String> {
    let selected: BTreeSet<_> = revisions.iter().copied().collect();
    history
        .revisions
        .iter()
        .filter(|record| selected.contains(&record.number))
        .map(|record| record.snapshot.clone())
        .chain(runs.values().map(|record| record.snapshot.clone()))
        .collect()
}

fn feedback_artifact(store: &RevisionStore, scope: Scope) -> Result<Option<Vec<u8>>, PackageError> {
    let path = Artifact::Feedback.path(store);
    if !check_type(&path, false)? {
        return Ok(None);
    }
    let review = ReviewStore::new(store);
    match scope {
        Scope::Backup => Ok(review.event_artifact(None)?),
        Scope::Review { revision, .. } => Ok(review.request_artifact(revision)?),
    }
}

fn validate_restoration(
    store: &RevisionStore,
    header: Header,
    artifacts: &BTreeSet<Artifact>,
) -> Result<(), PackageError> {
    let Header { version, scope } = header;
    let history = store.history()?;
    let revisions = revisions_in_scope(&history, scope)?;
    let mut expected = BTreeSet::new();
    if history.head().is_some() {
        expected.insert(Artifact::History);
    }
    if let Scope::Review { revision, .. } = scope {
        if history
            .review_scope
            .as_ref()
            .map(|scope| scope.subject_revision)
            != Some(revision)
            || history.revisions.len() != revisions.len()
            || history
                .issues
                .iter()
                .any(|issue| issue.revision != revision)
        {
            return Err(invalid("archive header and selective history scope differ"));
        }
    } else {
        expected.insert(Artifact::Draft);
    }

    let reply_runs: BTreeSet<_> = artifacts
        .iter()
        .filter_map(|artifact| match artifact {
            Artifact::ReplyRunRecord { id } => Some(id.clone()),
            _ => None,
        })
        .collect();
    if !reply_runs.is_empty() && (version == 1 || matches!(scope, Scope::Backup)) {
        return Err(invalid(
            "reply run records require a selective review archive",
        ));
    }
    let runs = runs_in_scope(store, &history, scope, &revisions, &reply_runs, version)?;
    for digest in required_snapshots(&history, &revisions, &runs) {
        store.load_snapshot(&digest)?;
        expected.insert(Artifact::Snapshot { digest });
    }
    for record in runs.into_values() {
        if matches!(record.outcome, Some(RunOutcome::Completed { .. })) {
            run_result(store, &record.id)?;
            expected.insert(Artifact::RunResult {
                id: record.id.clone(),
            });
        }
        expected.insert(run_artifact(record.id, &reply_runs));
    }
    if let Some(feedback) = feedback_artifact(store, scope)? {
        if matches!(scope, Scope::Review { .. })
            && Some(feedback) != feedback_artifact(store, Scope::Backup)?
        {
            return Err(invalid(
                "review copy contains feedback outside the selected request",
            ));
        }
        expected.insert(Artifact::Feedback);
    }
    if &expected != artifacts {
        return Err(invalid(
            "archive artifacts do not match referenced project files",
        ));
    }

    if let Scope::Review { revision, .. } = scope {
        let subject = history
            .revisions
            .iter()
            .find(|record| record.number == revision)
            .ok_or(RevisionError::RevisionNotFound(revision))?;
        write_new(
            store.project_path(),
            &store.snapshot_artifact(&subject.snapshot)?,
        )?;
    }
    Project::load(store.project_path())?;
    Ok(())
}

fn valid_run_id(id: &str) -> bool {
    let mut parts = id.split('-');
    [32, 8, 16]
        .into_iter()
        .all(|length| parts.next().is_some_and(|part| lowercase_hex(part, length)))
        && parts.next().is_none()
}

fn lowercase_hex(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn invalid(message: impl fmt::Display) -> PackageError {
    PackageError::Invalid(message.to_string())
}

fn io_error(path: &Path, source: io::Error) -> PackageError {
    PackageError::Io {
        path: path.into(),
        source,
    }
}

fn check_type(path: &Path, directory: bool) -> Result<bool, PackageError> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(io_error(path, error)),
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const REPARSE_POINT: u32 = 0x400;
        if metadata.file_attributes() & REPARSE_POINT != 0 {
            return Err(invalid(format!("{} is a reparse point", path.display())));
        }
    }
    if (directory && metadata.is_dir()) || (!directory && metadata.is_file()) {
        Ok(true)
    } else {
        Err(invalid(format!(
            "{} has an unexpected file type",
            path.display()
        )))
    }
}

fn require_type(path: &Path, directory: bool) -> Result<(), PackageError> {
    if check_type(path, directory)? {
        Ok(())
    } else {
        Err(invalid(format!("{} is missing", path.display())))
    }
}

fn read_optional(path: &Path, limit: u64) -> Result<Option<Vec<u8>>, PackageError> {
    if !check_type(path, false)? {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(limit + 1).read_to_end(&mut bytes))
        .map_err(|error| io_error(path, error))?;
    if bytes.len() as u64 > limit {
        return Err(invalid(format!(
            "{} exceeds its size limit",
            path.display()
        )));
    }
    Ok(Some(bytes))
}

fn read_artifact(artifact: &Artifact, store: &RevisionStore) -> Result<Vec<u8>, PackageError> {
    let path = artifact.path(store);
    read_optional(&path, artifact.limit())?
        .ok_or_else(|| invalid(format!("{} is missing", path.display())))
}

fn new_file(path: &Path) -> Result<File, PackageError> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| io_error(path, error))
}

fn write_new(path: &Path, data: &[u8]) -> Result<(), PackageError> {
    let parent = path.parent().expect("artifact paths have a parent");
    fs::create_dir_all(parent).map_err(|error| io_error(parent, error))?;
    let mut file = new_file(path)?;
    file.write_all(data)
        .and_then(|()| file.sync_all())
        .map_err(|error| io_error(path, error))
}

fn new_destination(path: &Path) -> Result<PathBuf, PackageError> {
    let name = path
        .file_name()
        .ok_or_else(|| invalid("destination has no filename"))?;
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let destination = parent
        .canonicalize()
        .map_err(|error| io_error(parent, error))?
        .join(name);
    match fs::symlink_metadata(&destination) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(destination),
        Err(error) => Err(io_error(&destination, error)),
        Ok(_) => Err(PackageError::DestinationExists(destination)),
    }
}

fn publication_error(destination: &Path, error: io::Error) -> PackageError {
    if error.kind() == io::ErrorKind::AlreadyExists || fs::symlink_metadata(destination).is_ok() {
        PackageError::DestinationExists(destination.into())
    } else {
        io_error(destination, error)
    }
}

struct Stage {
    path: PathBuf,
    published: bool,
}

impl Stage {
    fn beside(destination: &Path) -> Result<Self, PackageError> {
        let parent = destination
            .parent()
            .expect("destination has a canonical parent");
        loop {
            let mut nonce = [0; 16];
            getrandom::fill(&mut nonce)
                .map_err(|error| io_error(parent, io::Error::other(error.to_string())))?;
            let path = parent.join(format!(
                ".flowsheet-package-{:032x}",
                u128::from_le_bytes(nonce)
            ));
            match create_private_directory(&path) {
                Ok(()) => {
                    return Ok(Self {
                        path,
                        published: false,
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(io_error(&path, error)),
            }
        }
    }

    fn publish(mut self, destination: &Path) -> Result<(), PackageError> {
        let result = match publish_directory(&self.path, destination) {
            Ok(()) => {
                self.published = true;
                Ok(())
            }
            #[cfg(target_os = "linux")]
            Err(error) if error.kind() == io::ErrorKind::Unsupported => {
                publish_with_links(&self.path, destination)
            }
            Err(error) => Err(error),
        };
        result.map_err(|error| publication_error(destination, error))
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        if !self.published {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

fn create_private_directory(path: &Path) -> io::Result<()> {
    let builder = DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = builder;
        builder.mode(0o700);
        builder
    };
    builder.create(path)
}

#[cfg(target_os = "linux")]
fn publish_directory(source: &Path, destination: &Path) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    renameat_with(CWD, source, CWD, destination, RenameFlags::NOREPLACE).map_err(|error| {
        if matches!(error, rustix::io::Errno::INVAL | rustix::io::Errno::NOTSUP | rustix::io::Errno::NOSYS) {
            io::Error::new(io::ErrorKind::Unsupported, "destination filesystem does not support atomic directory publication without replacement")
        } else {
            error.into()
        }
    })
}

#[cfg(target_os = "linux")]
fn publish_with_links(source: &Path, destination: &Path) -> io::Result<()> {
    // Filesystems such as WSL's Windows mount lack no-replace directory
    // rename. Claim a fresh directory, then link the validated sidecar.
    // Publishing the draft last makes the restored project discoverable.
    let mut claims = DirectoryClaims::default();
    claims.create_directory(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        if entry.file_name() != PROJECT {
            claims.publish_tree(&entry.path(), &destination.join(entry.file_name()))?;
        }
    }
    fs::hard_link(source.join(PROJECT), destination.join(PROJECT))?;
    claims.committed = true;
    Ok(())
}

#[cfg(target_os = "linux")]
#[derive(Default)]
struct DirectoryClaims {
    paths: Vec<(PathBuf, fs::Metadata)>,
    committed: bool,
}

#[cfg(target_os = "linux")]
impl DirectoryClaims {
    fn create_directory(&mut self, path: &Path) -> io::Result<()> {
        create_private_directory(path)?;
        self.paths.push((path.into(), fs::symlink_metadata(path)?));
        Ok(())
    }

    fn publish_tree(&mut self, source: &Path, destination: &Path) -> io::Result<()> {
        let metadata = fs::symlink_metadata(source)?;
        if metadata.is_dir() {
            self.create_directory(destination)?;
            for entry in fs::read_dir(source)? {
                let entry = entry?;
                self.publish_tree(&entry.path(), &destination.join(entry.file_name()))?;
            }
        } else if metadata.is_file() {
            fs::hard_link(source, destination)?;
            self.paths.push((destination.into(), metadata));
        } else {
            return Err(io::Error::other("unexpected staged artifact type"));
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
impl Drop for DirectoryClaims {
    fn drop(&mut self) {
        use std::os::unix::fs::MetadataExt;

        if self.committed {
            return;
        }
        // An unrelated entry may have appeared since we claimed this
        // directory. Only remove the particular entries we published.
        for (path, created) in self.paths.iter().rev() {
            if let Ok(actual) = fs::symlink_metadata(path)
                && (actual.dev(), actual.ino()) == (created.dev(), created.ino())
            {
                let _ = if created.is_dir() {
                    fs::remove_dir(path)
                } else {
                    fs::remove_file(path)
                };
            }
        }
    }
}

#[cfg(windows)]
fn publish_directory(source: &Path, destination: &Path) -> io::Result<()> {
    // Use MoveFileExW without replacement so a directory created during
    // restore stays intact, even when it is empty.
    atomicwrites::move_atomic(source, destination)
}

#[cfg(not(any(windows, target_os = "linux")))]
fn publish_directory(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "atomic directory publication is unavailable",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review::{ReviewAnchor, ReviewEvent};
    use crate::revisions::RevisionRecord;
    use crate::study_run::{RunCapture, run_baseline};
    use crate::{InventoryControlStudy, PackageChoice, demonstration};

    fn project(tag: &str) -> Project {
        let mut project = demonstration(PackageChoice::PengRobinson);
        project.inventory_control = Some(InventoryControlStudy::example());
        let id = project.flowsheet.units().next().unwrap().id;
        assert!(project.flowsheet.rename_unit(id, tag));
        project
    }

    fn source(root: &Path) -> RevisionStore {
        let path = root.join("source.flowsheet.json");
        project("UnpublishedDraftTag").save(&path).unwrap();
        RevisionStore::for_project(&path).unwrap()
    }

    fn revision(store: &RevisionStore, tag: &str) -> RevisionRecord {
        store
            .save_revision(
                store.history().unwrap().head(),
                &project(tag),
                "Author",
                tag,
                None,
            )
            .unwrap()
    }

    fn completed_run(store: &RevisionStore, project: &Project) -> String {
        let capture = RunCapture::inventory(store, project).unwrap();
        let id = list_runs(store)
            .unwrap()
            .into_iter()
            .find(|record| record.outcome.is_none())
            .unwrap()
            .id;
        capture
            .complete_inventory(project.inventory_control.unwrap())
            .unwrap();
        id
    }

    fn request(store: &RevisionStore, revision: &RevisionRecord, message: &str) -> ReviewEvent {
        ReviewStore::new(store)
            .append(
                "Engineer",
                ReviewAction::Request {
                    revision: revision.number,
                    snapshot: revision.snapshot.clone(),
                    message: message.into(),
                },
            )
            .unwrap()
    }

    fn comment(store: &RevisionStore, request: &ReviewEvent, anchor: ReviewAnchor) -> ReviewEvent {
        ReviewStore::new(store)
            .append(
                "Reviewer",
                ReviewAction::Comment {
                    request_id: request.id.clone(),
                    anchor,
                    message: "PrivateReviewerComment".into(),
                },
            )
            .unwrap()
    }

    fn assert_clean(root: &Path) {
        assert!(fs::read_dir(root).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".flowsheet-package-")
        }));
    }

    #[test]
    fn backup_relocates_draft_history_runs_and_feedback() {
        let origin = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        let store = source(origin.path());
        let first = revision(&store, "ReferenceFeed");
        revision(&store, "EditedFeed");
        let captured = project("OnlyInRunBaseline");
        let run = completed_run(&store, &captured);
        let cancelled = RunCapture::inventory(&store, &captured).unwrap();
        cancelled.cancel("Stopped by operator").unwrap();
        let interrupted = RunCapture::inventory(&store, &captured).unwrap();
        let records = list_runs(&store).unwrap();
        let pending = records
            .iter()
            .find(|record| record.outcome.is_none())
            .unwrap();
        let uncommitted = Artifact::RunResult {
            id: pending.id.clone(),
        };
        fs::write(uncommitted.path(&store), b"uncommitted").unwrap();

        let orphan = store.capture_snapshot(&project("OrphanSnapshot")).unwrap();
        fs::write(store.directory().join(".manifest.previous.tmp"), b"temp").unwrap();
        let feedback = request(&store, &first, "Review requested");
        comment(&store, &feedback, ReviewAnchor::Revision);
        let feedback = ReviewStore::new(&store).events().unwrap();
        let draft = fs::read(store.project_path()).unwrap();
        let history = store.history().unwrap();
        let baseline = run_baseline(&store, &run).unwrap();
        let archive = origin.path().join("backup.package");
        write_project_backup(&store, &archive).unwrap();
        let relocated_archive = target.path().join("backup.package");
        fs::rename(archive, &relocated_archive).unwrap();
        drop(interrupted);
        drop(origin);

        let path = restore_package(&relocated_archive, &target.path().join("restored")).unwrap();
        let restored = RevisionStore::for_project(&path).unwrap();
        assert_eq!(fs::read(path).unwrap(), draft);
        assert_eq!(restored.history().unwrap(), history);
        assert_eq!(list_runs(&restored).unwrap(), records);
        assert_eq!(run_baseline(&restored, &run).unwrap(), baseline);
        run_result(&restored, &run).unwrap();
        assert_eq!(ReviewStore::new(&restored).events().unwrap(), feedback);
        assert!(!restored.directory().join(OBJECTS).join(orphan).exists());
        assert!(!uncommitted.path(&restored).exists());
        for excluded in ["write.lock", ".review.lock", ".manifest.previous.tmp"] {
            assert!(!restored.directory().join(excluded).exists());
        }
        assert_clean(target.path());
    }

    #[test]
    fn selective_review_preserves_lineage_and_only_subject_issue_citations_and_request() {
        let directory = tempfile::tempdir().unwrap();
        let store = source(directory.path());
        let comparison = revision(&store, "ComparisonFeed");
        let unrelated = revision(&store, "ConfidentialRevision");
        let subject = revision(&store, "SubjectFeed");
        let current = revision(&store, "ConfidentialCurrentRevision");
        let comparison_run =
            completed_run(&store, &store.load_revision(comparison.number).unwrap());
        let cited_run = completed_run(&store, &store.load_revision(subject.number).unwrap());
        let uncited_run = completed_run(&store, &store.load_revision(subject.number).unwrap());
        let head = Some(current.number);
        store
            .issue_revision_with_run(
                head,
                comparison.number,
                "Author",
                "PrivateComparisonIssue",
                Some(&comparison_run),
            )
            .unwrap();
        store
            .issue_revision(head, subject.number, "Author", "SubjectIssue")
            .unwrap();
        store
            .issue_revision_with_run(
                head,
                subject.number,
                "Author",
                "SubjectEvidence",
                Some(&cited_run),
            )
            .unwrap();
        store
            .issue_revision(head, current.number, "Author", "PrivateCurrentIssue")
            .unwrap();
        request(&store, &comparison, "PrivateComparisonRequest");
        let request = request(&store, &subject, "SubjectRequest");
        comment(&store, &request, ReviewAnchor::Revision);

        let archive = directory.path().join("review.package");
        write_review_package(&store, subject.number, Some(comparison.number), &archive).unwrap();
        let bytes = fs::read(&archive).unwrap();
        let contents = String::from_utf8_lossy(&bytes);
        for private in [
            "UnpublishedDraftTag",
            "ConfidentialRevision",
            "ConfidentialCurrentRevision",
            "PrivateComparisonIssue",
            "PrivateCurrentIssue",
            "PrivateComparisonRequest",
            "PrivateReviewerComment",
            &comparison_run,
            &uncited_run,
        ] {
            assert!(!contents.contains(private), "{private}");
        }
        let copied = restore_package(&archive, &directory.path().join("review")).unwrap();
        let restored = RevisionStore::for_project(&copied).unwrap();
        let history = restored.history().unwrap();
        assert!(restored.is_review_copy().unwrap());
        assert_eq!(history.lineage, store.history().unwrap().lineage);
        assert_eq!(history.current_issue_revision(), Some(current.number));
        assert_eq!(history.revisions, vec![comparison, subject.clone()]);
        assert_eq!(history.issues.len(), 2);
        assert!(
            history
                .issues
                .iter()
                .all(|issue| issue.revision == subject.number)
        );
        assert_eq!(
            fs::read(copied).unwrap(),
            store.snapshot_artifact(&subject.snapshot).unwrap()
        );
        assert!(restored.load_revision(unrelated.number).is_err());
        assert_eq!(
            list_runs(&restored)
                .unwrap()
                .into_iter()
                .map(|record| record.id)
                .collect::<Vec<_>>(),
            vec![cited_run.clone()]
        );
        run_result(&restored, &cited_run).unwrap();
        assert_eq!(
            ReviewStore::new(&restored).events().unwrap(),
            vec![request.clone()]
        );
        assert!(
            restored
                .save_revision(Some(subject.number), &project("Edit"), "Reviewer", "", None)
                .is_err()
        );

        let new_feedback = comment(
            &restored,
            &request,
            ReviewAnchor::Run {
                run_id: cited_run,
                output: "inventory".into(),
            },
        );
        let feedback_file = directory.path().join("returned-feedback.json");
        ReviewStore::new(&restored)
            .export_feedback(&feedback_file)
            .unwrap();
        assert_eq!(
            ReviewStore::new(&store)
                .import_feedback(&feedback_file)
                .unwrap(),
            1
        );
        assert!(
            ReviewStore::new(&store)
                .events()
                .unwrap()
                .contains(&new_feedback)
        );
    }

    #[test]
    fn review_without_citations_includes_only_automatic_subject_matches() {
        let directory = tempfile::tempdir().unwrap();
        let store = source(directory.path());
        let subject = revision(&store, "SubjectFeed");
        let comparison = revision(&store, "ComparisonFeed");
        let wanted = completed_run(&store, &store.load_revision(subject.number).unwrap());
        let unreferenced = completed_run(&store, &store.load_revision(comparison.number).unwrap());
        let unrelated = completed_run(&store, &project("PrivateRunBaseline"));
        RunCapture::inventory(&store, &store.load_revision(subject.number).unwrap())
            .unwrap()
            .fail("No completed result")
            .unwrap();
        let archive = directory.path().join("review.package");
        write_review_package(&store, subject.number, Some(comparison.number), &archive).unwrap();
        let path = restore_package(&archive, &directory.path().join("review")).unwrap();
        assert_eq!(
            fs::read(&path).unwrap(),
            store.snapshot_artifact(&subject.snapshot).unwrap()
        );
        let restored = RevisionStore::for_project(&path).unwrap();
        assert!(get_run(&restored, &unrelated).is_err());
        assert!(get_run(&restored, &unreferenced).is_err());
        assert_eq!(list_runs(&restored).unwrap().len(), 1);
        run_result(&restored, &wanted).unwrap();
    }

    #[test]
    fn fresh_review_imports_separate_feedback_linking_a_successor_run() {
        let directory = tempfile::tempdir().unwrap();
        let store = source(directory.path());
        let subject = revision(&store, "SubjectFeed");
        let subject_run = completed_run(&store, &store.load_revision(subject.number).unwrap());
        store
            .issue_revision_with_run(
                Some(subject.number),
                subject.number,
                "Author",
                "Issued",
                Some(&subject_run),
            )
            .unwrap();
        let original_request = request(&store, &subject, "Check original model");
        let first = directory.path().join("initial.package");
        write_review_package(&store, subject.number, None, &first).unwrap();
        let reviewer_path =
            restore_package(&first, &directory.path().join("first-review")).unwrap();
        let reviewer = RevisionStore::for_project(&reviewer_path).unwrap();
        let finding = comment(&reviewer, &original_request, ReviewAnchor::Revision);
        let findings = directory.path().join("finding.json");
        ReviewStore::new(&reviewer)
            .export_revision_feedback(subject.number, &findings)
            .unwrap();
        let source_review = ReviewStore::new(&store);
        assert_eq!(source_review.import_feedback(&findings).unwrap(), 1);

        let comparison = revision(&store, "SuccessorFeed");
        let baseline = store.load_revision(comparison.number).unwrap();
        let addressed = completed_run(&store, &baseline);
        let unrelated_comparison_run = completed_run(&store, &baseline);
        let reply = source_review
            .append(
                "Engineer",
                ReviewAction::Reply {
                    comment_id: finding.id.clone(),
                    message: "SuccessorReplyText".into(),
                    addressed_revision: Some(comparison.number),
                    addressed_run: Some(addressed.clone()),
                },
            )
            .unwrap();
        let unrelated_request = request(&store, &comparison, "UnrelatedComparisonRequest");
        let unrelated_finding = comment(&store, &unrelated_request, ReviewAnchor::Revision);
        source_review
            .append(
                "Engineer",
                ReviewAction::Reply {
                    comment_id: unrelated_finding.id,
                    message: "UnrelatedComparisonReply".into(),
                    addressed_revision: Some(comparison.number),
                    addressed_run: Some(unrelated_comparison_run.clone()),
                },
            )
            .unwrap();
        let scoped_feedback = directory.path().join("reply.json");
        source_review
            .export_revision_feedback(subject.number, &scoped_feedback)
            .unwrap();

        let refreshed = directory.path().join("refreshed.package");
        write_review_package(&store, subject.number, Some(comparison.number), &refreshed).unwrap();
        let bytes = fs::read(&refreshed).unwrap();
        let contents = String::from_utf8_lossy(&bytes);
        for excluded in [
            "UnpublishedDraftTag",
            "PrivateReviewerComment",
            "SuccessorReplyText",
            "UnrelatedComparisonRequest",
            "UnrelatedComparisonReply",
            &unrelated_comparison_run,
        ] {
            assert!(!contents.contains(excluded), "{excluded}");
        }
        let restored = restore_package(&refreshed, &directory.path().join("fresh-review")).unwrap();
        assert_eq!(
            fs::read(&restored).unwrap(),
            store.snapshot_artifact(&subject.snapshot).unwrap()
        );
        let fresh = RevisionStore::for_project(&restored).unwrap();
        assert_eq!(list_runs(&fresh).unwrap().len(), 2);
        run_result(&fresh, &subject_run).unwrap();
        run_result(&fresh, &addressed).unwrap();
        assert!(get_run(&fresh, &unrelated_comparison_run).is_err());

        let review = ReviewStore::new(&fresh);
        assert_eq!(review.events().unwrap(), vec![original_request.clone()]);
        assert_eq!(review.import_feedback(&scoped_feedback).unwrap(), 2);
        assert_eq!(
            review.events().unwrap(),
            vec![original_request, finding, reply]
        );
    }

    #[test]
    fn restores_legacy_review_with_automatic_comparison_evidence() {
        let directory = tempfile::tempdir().unwrap();
        let store = source(directory.path());
        let subject = revision(&store, "SubjectFeed");
        let comparison = revision(&store, "ComparisonFeed");
        let id = completed_run(&store, &store.load_revision(comparison.number).unwrap());
        let history = store
            .package_history_artifact(Some(&[subject.number, comparison.number]))
            .unwrap();
        let scope = Scope::Review {
            revision: subject.number,
            comparison: Some(comparison.number),
        };
        let archive = directory.path().join("legacy.package");
        let mut writer = ArchiveWriter::new(&archive, Header { version: 1, scope }).unwrap();
        writer.add(Artifact::History, &history).unwrap();
        for digest in [subject.snapshot, comparison.snapshot] {
            let bytes = store.snapshot_artifact(&digest).unwrap();
            writer.add(Artifact::Snapshot { digest }, &bytes).unwrap();
        }
        for artifact in [
            Artifact::RunRecord { id: id.clone() },
            Artifact::RunResult { id: id.clone() },
        ] {
            let bytes = read_artifact(&artifact, &store).unwrap();
            writer.add(artifact, &bytes).unwrap();
        }
        writer.finish().unwrap();

        let project = restore_package(&archive, &directory.path().join("legacy")).unwrap();
        let restored = RevisionStore::for_project(&project).unwrap();
        run_result(&restored, &id).unwrap();
    }

    #[test]
    fn backup_restore_and_publication_keep_existing_destinations() {
        let directory = tempfile::tempdir().unwrap();
        let store = source(directory.path());
        let archive = directory.path().join("backup.package");
        write_project_backup(&store, &archive).unwrap();
        let original_archive = fs::read(&archive).unwrap();
        assert!(matches!(
            write_project_backup(&store, &archive),
            Err(PackageError::DestinationExists(_))
        ));
        assert_eq!(fs::read(&archive).unwrap(), original_archive);
        let destination = directory.path().join("existing");
        fs::create_dir(&destination).unwrap();
        let existing = destination.join(PROJECT);
        fs::write(&existing, b"ExistingProject").unwrap();
        assert!(matches!(
            restore_package(&archive, &destination),
            Err(PackageError::DestinationExists(_))
        ));
        assert_eq!(fs::read(&existing).unwrap(), b"ExistingProject");
        assert!(restore_package(&archive, &directory.path().join("missing/child")).is_err());

        let race = directory.path().join("created-during-restore");
        let stage = Stage::beside(&race).unwrap();
        write_new(&stage.path.join(PROJECT), b"ready").unwrap();
        fs::create_dir(&race).unwrap();
        assert!(matches!(
            stage.publish(&race),
            Err(PackageError::DestinationExists(_))
        ));
        assert_eq!(fs::read_dir(race).unwrap().count(), 0);

        let restored = restore_package(&archive, &directory.path().join("fresh")).unwrap();
        let restored = RevisionStore::for_project(&restored).unwrap();
        assert!(!restored.is_enabled().unwrap());
        assert_clean(directory.path());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn link_fallback_commits_last_and_cleans_only_claimed_entries() {
        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("restore");
        let stage = Stage::beside(&destination).unwrap();
        let sidecar = stage.path.join("sidecar/object");
        write_new(&sidecar, b"validated object").unwrap();

        assert!(publish_with_links(&stage.path, &destination).is_err());
        assert!(!destination.exists());
        write_new(&stage.path.join(PROJECT), b"validated project").unwrap();
        publish_with_links(&stage.path, &destination).unwrap();
        assert_eq!(
            fs::read(destination.join(PROJECT)).unwrap(),
            b"validated project"
        );
        assert_eq!(
            fs::read(destination.join("sidecar/object")).unwrap(),
            b"validated object"
        );
        assert!(publish_with_links(&stage.path, &destination).is_err());

        let partial = directory.path().join("partial");
        let mut claims = DirectoryClaims::default();
        claims.create_directory(&partial).unwrap();
        claims
            .publish_tree(&sidecar, &partial.join("owned"))
            .unwrap();
        write_new(&partial.join("foreign"), b"foreign").unwrap();
        drop(claims);
        assert!(!partial.join("owned").exists());
        assert_eq!(fs::read(partial.join("foreign")).unwrap(), b"foreign");
    }

    #[test]
    fn rejects_tampered_payload_and_cleans_staging() {
        let directory = tempfile::tempdir().unwrap();
        let store = source(directory.path());
        let archive = directory.path().join("backup.package");
        write_project_backup(&store, &archive).unwrap();
        let mut bytes = fs::read(&archive).unwrap();
        let marker = b"UnpublishedDraftTag";
        let index = bytes
            .windows(marker.len())
            .position(|window| window == marker)
            .unwrap();
        bytes[index] = b'X';
        fs::write(&archive, bytes).unwrap();
        let destination = directory.path().join("restore");
        let error = restore_package(&archive, &destination).unwrap_err();
        assert!(error.to_string().contains("SHA-256"), "{error}");
        assert!(!destination.exists());
        assert_clean(directory.path());
    }

    #[test]
    fn independently_checks_snapshot_identity_and_archive_footer() {
        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("restore");
        let wrong_object = directory.path().join("wrong-object.package");
        let mut writer = ArchiveWriter::new(&wrong_object, Header::current(Scope::Backup)).unwrap();
        writer
            .add(
                Artifact::Snapshot {
                    digest: sha256(b"expected snapshot"),
                },
                b"different snapshot",
            )
            .unwrap();
        writer.finish().unwrap();
        let error = restore_package(&wrong_object, &destination).unwrap_err();
        assert!(
            error.to_string().contains("has a different SHA-256"),
            "{error}"
        );

        let store = source(directory.path());
        let archive = directory.path().join("backup.package");
        write_project_backup(&store, &archive).unwrap();
        let mut bytes = fs::read(&archive).unwrap();
        bytes.push(0);
        fs::write(&archive, &bytes).unwrap();
        let error = restore_package(&archive, &destination).unwrap_err();
        assert!(error.to_string().contains("trailing data"), "{error}");
        bytes.pop();
        *bytes.last_mut().unwrap() ^= 1;
        fs::write(&archive, bytes).unwrap();
        let error = restore_package(&archive, &destination).unwrap_err();
        assert!(
            error.to_string().contains("metadata failed SHA-256"),
            "{error}"
        );
        assert!(!destination.exists());
        assert_clean(directory.path());
    }

    #[test]
    fn rejects_missing_or_inconsistent_referenced_artifacts() {
        let directory = tempfile::tempdir().unwrap();
        let store = source(directory.path());
        let revision = revision(&store, "RequiredSnapshot");
        let run = completed_run(&store, &store.load_revision(revision.number).unwrap());
        let archive = directory.path().join("missing-object.package");
        let mut writer = ArchiveWriter::new(&archive, Header::current(Scope::Backup)).unwrap();
        writer
            .add(Artifact::Draft, &fs::read(store.project_path()).unwrap())
            .unwrap();
        writer
            .add(
                Artifact::History,
                &fs::read(store.directory().join(MANIFEST)).unwrap(),
            )
            .unwrap();
        writer.finish().unwrap();
        let target = directory.path().join("target");
        assert!(
            restore_package(&archive, &target)
                .unwrap_err()
                .to_string()
                .contains("missing snapshot")
        );
        assert!(!target.exists());

        let invalid = directory.path().join("failed-export.package");
        let path = Artifact::RunResult { id: run }.path(&store);
        fs::write(&path, b"wrong bytes").unwrap();
        assert!(
            write_project_backup(&store, &invalid)
                .unwrap_err()
                .to_string()
                .contains("SHA-256")
        );
        fs::remove_file(path).unwrap();
        assert!(
            write_project_backup(&store, &invalid)
                .unwrap_err()
                .to_string()
                .contains("missing")
        );
        assert!(!invalid.exists());
        assert_clean(directory.path());
    }

    #[test]
    fn rejects_traversal_duplicates_versions_and_unbounded_frames() {
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("target");
        let outside = directory.path().join("escape");
        let malicious = [
            Artifact::Snapshot {
                digest: "../escape".into(),
            },
            Artifact::RunRecord {
                id: "..\\escape".into(),
            },
            Artifact::Snapshot {
                digest: "/absolute/escape".into(),
            },
            Artifact::RunRecord {
                id: "C:\\escape".into(),
            },
        ];
        for (index, artifact) in malicious.into_iter().enumerate() {
            let archive = directory.path().join(format!("path-{index}.package"));
            let mut writer = ArchiveWriter::new(&archive, Header::current(Scope::Backup)).unwrap();
            writer
                .frame(&Descriptor {
                    artifact,
                    length: 1,
                    sha256: sha256(b"x"),
                })
                .unwrap();
            writer.write(b"x").unwrap();
            writer.finish().unwrap();
            let error = restore_package(&archive, &target).unwrap_err();
            assert!(error.to_string().contains("artifact identifier"), "{error}");
            assert!(!outside.exists());
        }
        let duplicate = directory.path().join("duplicate.package");
        let mut writer = ArchiveWriter::new(&duplicate, Header::current(Scope::Backup)).unwrap();
        writer.add(Artifact::Draft, b"x").unwrap();
        writer
            .frame(&Descriptor {
                artifact: Artifact::Draft,
                length: 1,
                sha256: sha256(b"x"),
            })
            .unwrap();
        writer.write(b"x").unwrap();
        writer.finish().unwrap();
        assert!(
            restore_package(&duplicate, &target)
                .unwrap_err()
                .to_string()
                .contains("duplicate")
        );

        let version = directory.path().join("unknown-version.package");
        let header = serde_json::to_vec(&Header {
            version: VERSION + 1,
            scope: Scope::Backup,
        })
        .unwrap();
        let mut bytes = MAGIC.to_vec();
        bytes.extend((header.len() as u32).to_le_bytes());
        bytes.extend(header);
        fs::write(&version, bytes).unwrap();
        assert!(
            restore_package(&version, &target)
                .unwrap_err()
                .to_string()
                .contains("unsupported archive version")
        );

        let too_large = directory.path().join("oversized.package");
        let mut writer = ArchiveWriter::new(&too_large, Header::current(Scope::Backup)).unwrap();
        writer
            .frame(&Descriptor {
                artifact: Artifact::Draft,
                length: u64::MAX,
                sha256: sha256(b"x"),
            })
            .unwrap();
        writer.finish().unwrap();
        assert!(
            restore_package(&too_large, &target)
                .unwrap_err()
                .to_string()
                .contains("size limit")
        );
        assert!(!target.exists());
        assert_clean(directory.path());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_linked_referenced_objects_and_archive_paths() {
        use std::os::unix::fs::symlink;

        let directory = tempfile::tempdir().unwrap();
        let store = source(directory.path());
        let revision = revision(&store, "ReferencedSnapshot");
        let archive = directory.path().join("backup.package");
        write_project_backup(&store, &archive).unwrap();
        let alias = directory.path().join("linked.package");
        symlink(&archive, &alias).unwrap();
        let target = directory.path().join("target");
        assert!(restore_package(&alias, &target).is_err());
        assert!(!target.exists());

        let artifact = Artifact::Snapshot {
            digest: revision.snapshot,
        }
        .path(&store);
        let external = directory.path().join("external.json");
        fs::rename(&artifact, &external).unwrap();
        symlink(&external, &artifact).unwrap();
        let second_archive = directory.path().join("backup-2.package");
        assert!(write_project_backup(&store, &second_archive).is_err());
        assert!(!second_archive.exists());
        assert_clean(directory.path());
    }
}
