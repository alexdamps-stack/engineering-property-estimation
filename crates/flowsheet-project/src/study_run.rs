//! Durable captures of explicitly started calculations in a revisioned project.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::revisions::{RevisionStore, sha256};
use crate::{
    ENGINE_REVISION, InventoryControlStudy, MAX_PROJECT_FILE_BYTES, PackageId, PreparedPackage,
    Project, Provenance, ResultSet, write_atomically,
};

const SCHEMA: u32 = 1;
const MAX_RECORD_BYTES: u64 = 128 * 1024;
static NEXT_ID: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunKind {
    Flowsheet,
    InventoryStudy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum RunOutcome {
    Completed { result_sha256: String },
    Failed { diagnostic: String },
    Cancelled { diagnostic: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunRecord {
    schema: u32,
    pub id: String,
    pub snapshot: String,
    pub engine: String,
    pub kind: RunKind,
    pub started_at_unix_s: u64,
    pub completed_at_unix_s: Option<u64>,
    pub package: Option<Provenance>,
    pub alternate_package: Option<Provenance>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub package_library: BTreeMap<PackageId, Provenance>,
    pub outcome: Option<RunOutcome>,
}

impl RunRecord {
    /// Checks the runtime that would replay these inputs. Historical inputs
    /// and results stay readable even when this check fails.
    pub fn check_replay(&self, baseline: &Project) -> Result<(), RunError> {
        if self.engine != ENGINE_REVISION {
            return Err(RunError(format!(
                "The run requires engine {}. This installation uses {ENGINE_REVISION}.",
                self.engine
            )));
        }
        match self.kind {
            RunKind::Flowsheet => {
                let package = baseline.package.prepare().map_err(|error| {
                    RunError(format!(
                        "The recorded property package is unavailable: {error}"
                    ))
                })?;
                let alternate = alternate_provenance(baseline, &package)?;
                if self.package.as_ref() != Some(package.provenance())
                    || self.alternate_package != alternate
                    || self.package_library != library_provenance(baseline)?
                {
                    return Err(RunError(
                        "The installed property model or data differ from the recorded run.".into(),
                    ));
                }
            }
            RunKind::InventoryStudy => {
                baseline.inventory_control.ok_or_else(|| {
                    RunError("The captured inventory study definition is missing.".into())
                })?;
            }
        }
        Ok(())
    }
}

#[derive(Debug)]
pub struct RunError(String);

impl std::fmt::Display for RunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RunError {}

/// Open run. Ownership gives each run exactly one terminal publication.
pub struct RunCapture {
    directory: PathBuf,
    record: RunRecord,
}

impl RunCapture {
    pub fn flowsheet(
        store: &RevisionStore,
        project: &Project,
        package: &PreparedPackage,
    ) -> Result<Self, RunError> {
        Self::start(
            store,
            project,
            RunKind::Flowsheet,
            Some(package.provenance().clone()),
            alternate_provenance(project, package).unwrap_or(None),
        )
    }

    pub fn inventory(store: &RevisionStore, project: &Project) -> Result<Self, RunError> {
        Self::start(store, project, RunKind::InventoryStudy, None, None)
    }

    fn start(
        store: &RevisionStore,
        project: &Project,
        kind: RunKind,
        package: Option<Provenance>,
        alternate_package: Option<Provenance>,
    ) -> Result<Self, RunError> {
        let snapshot = store
            .capture_snapshot(project)
            .map_err(|error| RunError(error.to_string()))?;
        let runs = store.directory().join("runs");
        match fs::create_dir(&runs) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                if !directory_exists(&runs)? {
                    return Err(io_error(&runs, error));
                }
            }
            Err(error) => return Err(io_error(&runs, error)),
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| RunError(error.to_string()))?;
        let (id, directory) = loop {
            let sequence = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let id = format!(
                "{:032x}-{:08x}-{sequence:016x}",
                now.as_nanos(),
                std::process::id()
            );
            let directory = runs.join(&id);
            match fs::create_dir(&directory) {
                Ok(()) => break (id, directory),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(io_error(&directory, error)),
            }
        };
        let capture = Self {
            directory,
            record: RunRecord {
                schema: SCHEMA,
                id,
                snapshot,
                engine: ENGINE_REVISION.into(),
                kind,
                started_at_unix_s: now.as_secs(),
                completed_at_unix_s: None,
                package,
                alternate_package,
                package_library: match kind {
                    RunKind::Flowsheet => library_provenance(project).unwrap_or_default(),
                    RunKind::InventoryStudy => BTreeMap::new(),
                },
                outcome: None,
            },
        };
        capture.publish()?;
        Ok(capture)
    }

    pub fn complete_flowsheet(self, results: &ResultSet) -> Result<(), RunError> {
        if self.record.kind != RunKind::Flowsheet {
            return Err(RunError(
                "Run does not contain a flowsheet calculation.".into(),
            ));
        }
        if let Some(field) = results.first_non_finite() {
            return self.fail(&format!("Nonfinite calculation result in {field}."));
        }
        self.complete(results)
    }

    pub fn complete_inventory(self, checkpoint: InventoryControlStudy) -> Result<(), RunError> {
        if self.record.kind != RunKind::InventoryStudy {
            return Err(RunError("Run does not contain an inventory study.".into()));
        }
        self.complete(&checkpoint)
    }

    fn complete(self, value: &impl Serialize) -> Result<(), RunError> {
        let data = serde_json::to_vec(value).map_err(|error| RunError(error.to_string()))?;
        if data.len() as u64 > MAX_PROJECT_FILE_BYTES {
            return self.fail("Calculation result exceeded the run artifact size limit.");
        }
        let path = self.directory.join("result.json");
        write_atomically(&path, &data).map_err(|error| RunError(error.to_string()))?;
        self.finish(RunOutcome::Completed {
            result_sha256: sha256(&data),
        })
    }

    pub fn fail(self, diagnostic: &str) -> Result<(), RunError> {
        self.finish(RunOutcome::Failed {
            diagnostic: diagnostic.chars().take(8192).collect(),
        })
    }

    pub fn cancel(self, diagnostic: &str) -> Result<(), RunError> {
        self.finish(RunOutcome::Cancelled {
            diagnostic: diagnostic.chars().take(8192).collect(),
        })
    }

    fn finish(mut self, outcome: RunOutcome) -> Result<(), RunError> {
        self.record.completed_at_unix_s = Some(crate::time::now_unix());
        self.record.outcome = Some(outcome);
        self.publish()
    }

    fn publish(&self) -> Result<(), RunError> {
        let data =
            serde_json::to_vec_pretty(&self.record).map_err(|error| RunError(error.to_string()))?;
        write_atomically(&self.directory.join("run.json"), &data)
            .map_err(|error| RunError(error.to_string()))
    }
}

fn alternate_provenance(
    project: &Project,
    package: &PreparedPackage,
) -> Result<Option<Provenance>, RunError> {
    crate::package_library::uses_legacy_cutter_packages(&project.flowsheet)
        .then(|| {
            package
                .cutter_alternate()
                .map(|value| value.provenance().clone())
        })
        .transpose()
        .map_err(|error| {
            RunError(format!(
                "The alternate property package is unavailable: {error}"
            ))
        })
}

fn library_provenance(project: &Project) -> Result<BTreeMap<PackageId, Provenance>, RunError> {
    crate::package_library::prepare_additional(&project.package_library)
        .map(|library| {
            library
                .into_iter()
                .map(|(id, package)| (id, package.provenance().clone()))
                .collect()
        })
        .map_err(|error| RunError(error.to_string()))
}

/// Lists recorded attempts. A run without an outcome may still be in progress.
pub fn list_runs(store: &RevisionStore) -> Result<Vec<RunRecord>, RunError> {
    let runs = store.directory().join("runs");
    if !directory_exists(&runs)? {
        return Ok(Vec::new());
    }
    let entries = match fs::read_dir(&runs) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(io_error(&runs, error)),
    };
    let mut records = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| io_error(&runs, error))?;
        let id = entry.file_name();
        let Some(id) = id.to_str().filter(|id| valid_id(id)) else {
            continue;
        };
        if !entry
            .file_type()
            .map_err(|error| io_error(&runs, error))?
            .is_dir()
        {
            continue;
        }
        let path = entry.path().join("run.json");
        if let Some(record) = read_record(&path, id)? {
            records.push(record);
        }
    }
    records.sort_by(|first, second| second.id.cmp(&first.id));
    Ok(records)
}

pub fn run_baseline(store: &RevisionStore, id: &str) -> Result<Project, RunError> {
    let record = get_run(store, id)?;
    store
        .load_snapshot(&record.snapshot)
        .map_err(|error| RunError(error.to_string()))
}

pub fn run_result(store: &RevisionStore, id: &str) -> Result<RunResult, RunError> {
    let record = get_run(store, id)?;
    let Some(RunOutcome::Completed { result_sha256 }) = record.outcome else {
        return Err(RunError("This run has no completed result.".into()));
    };
    let path = store.directory().join("runs").join(id).join("result.json");
    let data = read_limited(&path, MAX_PROJECT_FILE_BYTES)?
        .ok_or_else(|| RunError("Run result artifact is missing.".into()))?;
    if sha256(&data) != result_sha256 {
        return Err(RunError("Run result failed SHA-256 verification.".into()));
    }
    let invalid = |error: serde_json::Error| RunError(format!("Invalid run result: {error}"));
    match record.kind {
        RunKind::Flowsheet => serde_json::from_slice(&data)
            .map(|result| RunResult::Flowsheet(Box::new(result)))
            .map_err(invalid),
        RunKind::InventoryStudy => serde_json::from_slice(&data)
            .map(RunResult::InventoryStudy)
            .map_err(invalid),
    }
}

pub enum RunResult {
    Flowsheet(Box<ResultSet>),
    InventoryStudy(InventoryControlStudy),
}

pub fn get_run(store: &RevisionStore, id: &str) -> Result<RunRecord, RunError> {
    if !valid_id(id) {
        return Err(RunError("Invalid run ID.".into()));
    }
    let runs = store.directory().join("runs");
    let directory = runs.join(id);
    if !directory_exists(&runs)? || !directory_exists(&directory)? {
        return Err(RunError("Run record is missing.".into()));
    }
    let path = directory.join("run.json");
    read_record(&path, id)?.ok_or_else(|| RunError("Run record is missing.".into()))
}

fn valid_id(id: &str) -> bool {
    let parts: Vec<_> = id.split('-').collect();
    parts.len() == 3
        && parts.iter().zip([32, 8, 16]).all(|(part, size)| {
            part.len() == size && part.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
}

fn read_record(path: &Path, id: &str) -> Result<Option<RunRecord>, RunError> {
    let Some(data) = read_limited(path, MAX_RECORD_BYTES)? else {
        return Ok(None);
    };
    let record: RunRecord = serde_json::from_slice(&data)
        .map_err(|error| RunError(format!("Invalid run record {}: {error}", path.display())))?;
    if record.schema != SCHEMA
        || record.id != id
        || record.completed_at_unix_s.is_some() != record.outcome.is_some()
    {
        return Err(RunError(format!(
            "Inconsistent run record {}.",
            path.display()
        )));
    }
    Ok(Some(record))
}

fn read_limited(path: &Path, max: u64) -> Result<Option<Vec<u8>>, RunError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => {
            return Err(RunError(format!(
                "Invalid run artifact: {}.",
                path.display()
            )));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_error(path, error)),
    }
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_error(path, error)),
    };
    let mut data = Vec::new();
    file.take(max + 1)
        .read_to_end(&mut data)
        .map_err(|error| io_error(path, error))?;
    if data.len() as u64 > max {
        return Err(RunError(format!(
            "Run artifact is too large: {}.",
            path.display()
        )));
    }
    Ok(Some(data))
}

fn directory_exists(path: &Path) -> Result<bool, RunError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => Ok(true),
        Ok(_) => Err(RunError(format!(
            "Invalid run directory: {}.",
            path.display()
        ))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(io_error(path, error)),
    }
}

fn io_error(path: &Path, error: std::io::Error) -> RunError {
    RunError(format!("{}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_and_cancelled_studies_keep_their_baselines() {
        let directory = tempfile::tempdir().unwrap();
        let store =
            RevisionStore::for_project(&directory.path().join("draft.flowsheet.json")).unwrap();
        let mut project = crate::demonstration(crate::PackageChoice::PengRobinson);
        project.inventory_control = Some(InventoryControlStudy::example());
        let interrupted = RunCapture::inventory(&store, &project).unwrap();
        let id = interrupted.record.id.clone();
        drop(interrupted);
        let cancelled = RunCapture::inventory(&store, &project).unwrap();
        let cancelled_id = cancelled.record.id.clone();
        cancelled.cancel("Paused by engineer").unwrap();

        let runs = list_runs(&store).unwrap();
        assert_eq!(runs.len(), 2);
        assert!(runs.iter().any(|run| run.id == id && run.outcome.is_none()));
        assert!(runs.iter().any(|run| {
            run.id == cancelled_id && matches!(run.outcome, Some(RunOutcome::Cancelled { .. }))
        }));
        assert_eq!(
            run_baseline(&store, &id).unwrap().inventory_control,
            project.inventory_control
        );
        assert!(run_result(&store, &cancelled_id).is_err());
    }

    #[test]
    fn completed_study_result_must_match_its_digest() {
        let directory = tempfile::tempdir().unwrap();
        let store =
            RevisionStore::for_project(&directory.path().join("draft.flowsheet.json")).unwrap();
        let mut project = crate::demonstration(crate::PackageChoice::PengRobinson);
        let study = InventoryControlStudy::example();
        project.inventory_control = Some(study);
        let capture = RunCapture::inventory(&store, &project).unwrap();
        let id = capture.record.id.clone();
        let path = capture.directory.join("result.json");
        capture.complete_inventory(study).unwrap();
        let RunResult::InventoryStudy(result) = run_result(&store, &id).unwrap() else {
            panic!("expected an inventory study");
        };
        assert_eq!(result, study);
        fs::write(path, b"{}").unwrap();
        assert!(
            run_result(&store, &id)
                .err()
                .unwrap()
                .to_string()
                .contains("SHA-256")
        );
    }
}
