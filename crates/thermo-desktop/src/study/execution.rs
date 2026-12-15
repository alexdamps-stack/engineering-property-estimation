use std::fs::{self, File};
use std::io::{self, Read};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use flowsheet_project::{
    Fingerprint, Fingerprints, MAX_PROJECT_FILE_BYTES, PreparedPackage, Project, RecycleStudySeed,
    ResultSet, solve_project, solve_project_with_recycle_seed, write_atomically,
};
use serde::de::DeserializeOwned;

use super::*;

pub(super) mod ordered;
mod throughput;

#[cfg(target_os = "linux")]
pub(super) mod process_tests;
#[cfg(test)]
mod tests;

pub(super) const MANIFEST: &str = "run.study.json";
const BASELINE: &str = "baseline.json";
const INDEPENDENT_PIN: &str = "independent-plan.json";
const REQUEST: &str = "attempt.json";
const REPLY: &str = "reply.json";
const CANCEL: &str = "cancel";
const LIMIT: u64 = 4 * 1024 * 1024;
const GRACE: Duration = Duration::from_millis(500);
const POLL: Duration = Duration::from_millis(25);

pub(super) fn write<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let data = serialize_record(value)?;
    write_atomically(path, &data).map_err(|error| error.to_string())
}

fn serialize_record<T: Serialize>(value: &T) -> Result<Vec<u8>, String> {
    let data = serde_json::to_vec(value).map_err(|error| error.to_string())?;
    if data.len() as u64 > LIMIT {
        return Err("Study record is too large.".into());
    }
    Ok(data)
}

pub(super) fn read<T: DeserializeOwned>(path: &Path) -> Result<T, String> {
    let bytes = read_bytes(path, LIMIT)?;
    decode(path, &bytes)
}

fn decode<T: DeserializeOwned>(path: &Path, bytes: &[u8]) -> Result<T, String> {
    serde_json::from_slice(bytes).map_err(|error| format!("{}: {error}", path.display()))
}

// Pin the actual captured bytes, including project settings outside the result fingerprint.
fn digest(bytes: &[u8]) -> Fingerprint {
    Fingerprint(bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    }))
}

fn verify_manifest(dir: &Path, selected: Fingerprint, pinned: Fingerprint) -> Result<(), String> {
    let captured = read_bytes(&dir.join(MANIFEST), LIMIT)?;
    if digest(&captured) != pinned || selected != pinned {
        return Err("The selected manifest does not match the captured study plan.".into());
    }
    Ok(())
}

fn baseline_bytes(dir: &Path, expected: Fingerprint) -> Result<Vec<u8>, String> {
    let bytes = read_bytes(&dir.join(BASELINE), MAX_PROJECT_FILE_BYTES)?;
    if digest(&bytes) != expected {
        return Err("The captured flowsheet snapshot changed.".into());
    }
    Ok(bytes)
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct IndependentPlan {
    manifest: Fingerprint,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    baseline: Option<Fingerprint>,
}

impl IndependentPlan {
    fn read(dir: &Path) -> Result<Option<Self>, String> {
        let path = dir.join(INDEPENDENT_PIN);
        path.try_exists()
            .map_err(|error| error.to_string())?
            .then(|| read(&path))
            .transpose()
    }

    fn verify(self, dir: &Path, manifest: &Manifest, selected: Fingerprint) -> Result<(), String> {
        verify_manifest(dir, selected, self.manifest)?;
        match (&manifest.baseline, self.baseline) {
            (Baseline::Flowsheet { .. }, Some(expected)) => {
                baseline_bytes(dir, expected)?;
            }
            (Baseline::Property { .. }, None) => {}
            _ => {
                return Err(
                    "The independent study baseline does not match the pinned plan.".into(),
                );
            }
        }
        Ok(())
    }
}

fn pin_independent(
    dir: &Path,
    manifest: &[u8],
    baseline: Option<Fingerprint>,
) -> Result<(), String> {
    write(
        &dir.join(INDEPENDENT_PIN),
        &IndependentPlan {
            manifest: digest(manifest),
            baseline,
        },
    )
}

#[derive(Serialize, Deserialize)]
struct IndependentPoint {
    index: usize,
    plan: IndependentPlan,
    #[serde(flatten)]
    point: Point,
}

pub(super) struct SavedRun {
    pub(super) manifest: Manifest,
    pub(super) points: Vec<Option<Point>>,
    pub(super) summary: RunSummary,
    pub(super) legacy: bool,
}

pub(super) fn inspect(path: &Path, dir: &Path) -> Result<SavedRun, String> {
    let bytes = read_bytes(path, LIMIT)?;
    let manifest = decode(path, &bytes)?;
    validate(&manifest)?;
    let selected = digest(&bytes);
    let summary = load_summary(dir)?.unwrap_or(RunSummary {
        status: RunStatus::Interrupted,
        elapsed_ms: None,
        committed_points: None,
    });
    let independent = IndependentPlan::read(dir)?;
    let ordered_pin = dir
        .join(ordered::PIN)
        .try_exists()
        .map_err(|error| error.to_string())?;
    let (points, legacy) = if manifest.mode.is_independent() {
        if ordered_pin {
            return Err("The selected manifest does not match the ordered study plan.".into());
        }
        if let Some(plan) = independent {
            plan.verify(dir, &manifest, selected)?;
        } else {
            // Legacy independent files have no pin. Their original manifest still
            // provides a check against opening a differently labeled copy.
            verify_manifest(dir, selected, selected)?;
        }
        (
            load_independent_points(dir, &manifest, independent)?,
            independent.is_none(),
        )
    } else {
        if independent.is_some() {
            return Err("The selected manifest does not match the independent study plan.".into());
        }
        let prefix = ordered::load_points(dir, &manifest, selected)?;
        if summary.status == RunStatus::StoppedOnFailure
            && prefix
                .last()
                .is_none_or(|point| point.status() == Status::Solved)
        {
            return Err("The stopped run is missing its failed point checkpoint.".into());
        }
        let mut points: Vec<_> = prefix.into_iter().map(Some).collect();
        points.resize_with(manifest.rows.len(), || None);
        (points, false)
    };
    if matches!(
        summary.status,
        RunStatus::Completed | RunStatus::CompletedWithFailures
    ) && let Some(index) = points.iter().position(Option::is_none)
    {
        return Err(format!(
            "The completed run is missing the checkpoint for point {}.",
            index + 1
        ));
    }
    if let Some(expected) = summary.committed_points {
        let actual = points.iter().flatten().count();
        if actual < expected {
            return Err(format!(
                "The saved run records {expected} committed points. Only {actual} checkpoint files were found."
            ));
        }
    }
    Ok(SavedRun {
        manifest,
        points,
        summary,
        legacy,
    })
}

fn load_independent_points(
    dir: &Path,
    manifest: &Manifest,
    plan: Option<IndependentPlan>,
) -> Result<Vec<Option<Point>>, String> {
    (0..manifest.rows.len())
        .map(|index| {
            let path = point_path(dir, index);
            if !path.try_exists().map_err(|error| error.to_string())? {
                return Ok(None);
            }
            let point = if let Some(plan) = plan {
                let record: IndependentPoint = read(&path)?;
                if record.index != index || record.plan != plan {
                    return Err(format!(
                        "Checkpoint for point {} belongs to a different study plan or point.",
                        index + 1
                    ));
                }
                record.point
            } else {
                let record: serde_json::Value = read(&path)?;
                if record.get("plan").is_some() || record.get("index").is_some() {
                    return Err("The independent study plan pin is missing.".into());
                }
                serde_json::from_value(record)
                    .map_err(|error| format!("{}: {error}", path.display()))?
            };
            if !point.matches_plan(manifest, index) {
                return Err(format!(
                    "Checkpoint for point {} does not match the study plan.",
                    index + 1
                ));
            }
            Ok(Some(point))
        })
        .collect()
}

fn read_bytes(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(limit + 1).read_to_end(&mut bytes))
        .map_err(|error| format!("{}: {error}", path.display()))?;
    if bytes.len() as u64 > limit {
        return Err("Study record is too large.".into());
    }
    Ok(bytes)
}

pub(super) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub(super) fn validate(manifest: &Manifest) -> Result<(), String> {
    let input_count = manifest.inputs.len();
    let supported = match manifest.mode {
        StudyMode::Independent => manifest.version == 1,
        StudyMode::OrderedContinuation { .. } => {
            manifest.version == 2
                && matches!(manifest.baseline, Baseline::Flowsheet { .. })
                && manifest.workers == 1
        }
    };
    if !supported
        || !(1..=MAX_INPUTS).contains(&input_count)
        || !(1..=MAX_OUTPUTS).contains(&manifest.outputs.len())
        || !(1..=MAX_POINTS).contains(&manifest.rows.len())
        || !(1..=MAX_WORKERS).contains(&manifest.workers)
        || !(1..=3600).contains(&manifest.timeout_seconds)
        || manifest.rows.iter().any(|row| row.len() != input_count)
        || manifest.inputs.iter().enumerate().any(|(i, binding)| {
            manifest.inputs[..i]
                .iter()
                .any(|prior| prior.key == binding.key)
        })
    {
        return Err("Invalid or unsupported study plan.".into());
    }
    Ok(())
}

pub(super) fn prepare(
    selection: &PackageSelection,
    property: bool,
) -> Result<PreparedPackage, String> {
    check_selection(selection, property)?;
    let package = selection.prepare().map_err(|error| error.to_string())?;
    if !property {
        package
            .package()
            .require_flowsheet_equilibrium()
            .map_err(|error| error.to_string())?;
    }
    Ok(package)
}

pub(super) fn check_selection(selection: &PackageSelection, property: bool) -> Result<(), String> {
    if selection
        .components
        .iter()
        .any(|id| id.starts_with("aspen:"))
    {
        return Err("Studies currently require embedded component data. Local Aspen component data cannot yet be pinned.".into());
    }
    let capabilities = selection.variant.descriptor().capabilities;
    if property && (!capabilities.tp || capabilities.gas_branch_only) {
        return Err("Select a property package that supports TP equilibrium in Properties.".into());
    }
    Ok(())
}

pub(super) fn fingerprint(project: &Project, package: &PreparedPackage) -> String {
    Fingerprints::compute_prepared(&project.flowsheet, &project.feeds, Some(package))
        .with_recycle_solver(project.recycle_solver)
        .combined()
        .to_string()
}

pub(super) enum Event {
    Started(PathBuf),
    Dispatched(usize),
    Point(usize, Point),
    End(Result<RunSummary, String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum RunStatus {
    Completed,
    CompletedWithFailures,
    Cancelled,
    Interrupted,
    StoppedOnFailure,
    Failed,
}

impl RunStatus {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Completed => "Completed",
            Self::CompletedWithFailures => "Completed with failures",
            Self::Cancelled => "Cancelled",
            Self::Interrupted => "Interrupted",
            Self::StoppedOnFailure => "Stopped on point failure",
            Self::Failed => "Failed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct RunSummary {
    pub status: RunStatus,
    pub elapsed_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) committed_points: Option<usize>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum SavedSummary {
    Current(RunSummary),
    Legacy(RunStatus),
}

pub(super) fn load_summary(dir: &Path) -> Result<Option<RunSummary>, String> {
    let path = terminal_path(dir);
    if !path.try_exists().map_err(|error| error.to_string())? {
        return Ok(None);
    }
    let summary = match read(&path)? {
        SavedSummary::Current(summary) => summary,
        SavedSummary::Legacy(status) => RunSummary {
            status,
            elapsed_ms: None,
            committed_points: None,
        },
    };
    Ok(Some(summary))
}

pub(super) fn worker_limit() -> usize {
    std::thread::available_parallelism()
        .map_or(1, |cpu| cpu.get().saturating_sub(1).max(1))
        .min(MAX_WORKERS)
}

pub(super) struct Job {
    pub receiver: mpsc::Receiver<Event>,
    pub cancel: Arc<AtomicBool>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub(super) fn launch(
    root: PathBuf,
    manifest: Arc<Manifest>,
    project: Option<Project>,
    repaint: egui::Context,
) -> Result<Job, String> {
    spawn_job(repaint, move |executable, token, notify| {
        let dir = create_run(&root, &manifest, project.as_ref())?;
        notify(Event::Started(dir.clone()));
        let result = coordinate(executable, &dir, &manifest, token, notify);
        if manifest.mode.is_independent() && result.is_err() {
            let _ = write(
                &terminal_path(&dir),
                &RunSummary {
                    status: RunStatus::Failed,
                    elapsed_ms: None,
                    committed_points: None,
                },
            );
        }
        result
    })
}

pub(super) fn resume(
    dir: PathBuf,
    manifest: Arc<Manifest>,
    repaint: egui::Context,
) -> Result<Job, String> {
    spawn_job(repaint, move |executable, token, notify| {
        ordered::coordinate(executable, &dir, &manifest, token, notify, true)
    })
}

pub(super) fn check_resume(dir: &Path, manifest: &Manifest) -> Result<(), String> {
    ordered::check_resume(dir, manifest)
}

fn spawn_job(
    repaint: egui::Context,
    run: impl FnOnce(&Path, &AtomicBool, &dyn Fn(Event)) -> Result<RunSummary, String> + Send + 'static,
) -> Result<Job, String> {
    let (sender, receiver) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let token = cancel.clone();
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    std::thread::Builder::new()
        .name("study-coordinator".into())
        .spawn(move || {
            let notify = |event| {
                let _ = sender.send(event);
                repaint.request_repaint();
            };
            let result = run(&executable, &token, &notify);
            notify(Event::End(result));
        })
        .map_err(|error| error.to_string())?;
    Ok(Job { receiver, cancel })
}

fn create_run(
    root: &Path,
    manifest: &Manifest,
    project: Option<&Project>,
) -> Result<PathBuf, String> {
    validate(manifest)?;
    if !manifest.mode.is_independent() {
        flowsheet_project::recycle_study_support(project.ok_or("No flowsheet was captured.")?)?;
    }
    let plan = serialize_record(manifest)?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = root.join(format!("{stamp}-{}", std::process::id()));
    fs::create_dir_all(root)
        .and_then(|()| fs::create_dir(&dir))
        .map_err(|e| e.to_string())?;
    let baseline = if let Some(project) = project {
        let snapshot = project.to_json().map_err(|e| e.to_string())?;
        if snapshot.len() as u64 > flowsheet_project::MAX_PROJECT_FILE_BYTES {
            return Err("The captured project exceeds the supported project size.".into());
        }
        write_atomically(&dir.join(BASELINE), snapshot.as_bytes()).map_err(|e| e.to_string())?;
        Some(digest(snapshot.as_bytes()))
    } else {
        None
    };
    if !manifest.mode.is_independent() {
        ordered::pin(&dir, &plan)?;
    } else {
        pin_independent(&dir, &plan, baseline)?;
    }
    write_atomically(&dir.join(MANIFEST), &plan).map_err(|error| error.to_string())?;
    Ok(dir)
}

pub(super) fn point_path(dir: &Path, index: usize) -> PathBuf {
    dir.join(format!("point-{:03}.json", index + 1))
}

pub(super) fn terminal_path(dir: &Path) -> PathBuf {
    dir.join("status.json")
}

fn coordinate(
    executable: &Path,
    dir: &Path,
    manifest: &Manifest,
    cancel: &AtomicBool,
    notify: &dyn Fn(Event),
) -> Result<RunSummary, String> {
    if !manifest.mode.is_independent() {
        return ordered::coordinate(executable, dir, manifest, cancel, notify, false);
    }
    let plan = IndependentPlan::read(dir)?.ok_or("The independent study plan pin is missing.")?;
    throughput::run(dir, manifest, cancel, notify, &|index, attempt| {
        run_attempt(
            executable,
            dir,
            plan,
            index,
            attempt,
            manifest.timeout_seconds,
            cancel,
        )
    })
}

fn schedule(
    dir: &Path,
    manifest: &Manifest,
    cancel: &AtomicBool,
    notify: &dyn Fn(Event),
    attempt: &(impl Fn(usize, usize) -> Result<Point, String> + Sync + std::panic::RefUnwindSafe),
) -> Result<RunSummary, String> {
    let plan = IndependentPlan::read(dir)?.ok_or("The independent study plan pin is missing.")?;
    plan.verify(dir, manifest, digest(&serialize_record(manifest)?))?;
    let started = Instant::now();
    let planned = manifest.rows.len();
    let (sender, receiver) = mpsc::channel();
    let (status, recorded) = std::thread::scope(|scope| {
        let mut next = 0;
        let mut active = 0;
        let mut recorded = 0;
        let mut failed = false;
        let mut cancelled_point = false;
        let mut error = None;
        loop {
            // Give a proportional sweep one chance to qualify before launching
            // more workers. Other studies retain their normal parallelism.
            let limit = if recorded == 0 && throughput::candidate(manifest) {
                1
            } else {
                manifest.workers
            };
            while next < planned && active < limit && !cancel.load(Ordering::Acquire) {
                let index = next;
                let sender = sender.clone();
                let launched = std::thread::Builder::new()
                    .name("study-point".into())
                    .spawn_scoped(scope, move || {
                        let result =
                            std::panic::catch_unwind(|| solve_point(attempt, index, cancel))
                                .unwrap_or_else(|_| {
                                    Err(format!(
                                        "Study point {} could not be supervised.",
                                        index + 1
                                    ))
                                });
                        let _ = sender.send((index, result));
                    });
                if let Err(failure) = launched {
                    error = Some(failure.to_string());
                    cancel.store(true, Ordering::Release);
                    break;
                }
                next += 1;
                active += 1;
                notify(Event::Dispatched(index));
            }
            if active == 0 {
                break;
            }
            let (index, result) = receiver.recv().map_err(|failure| failure.to_string())?;
            active -= 1;
            if error.is_some() {
                continue;
            }
            let saved = result.and_then(|mut point| {
                if cancel.load(Ordering::Acquire) && point.status() != Status::Cancelled {
                    point.attempts.push(Attempt {
                        status: Status::Cancelled,
                        elapsed_ms: 0,
                        detail: "Cancelled before the result was committed.".into(),
                        start: None,
                    });
                    point.outputs.clear();
                }
                let record = IndependentPoint { index, plan, point };
                write(&point_path(dir, index), &record)?;
                recorded += 1;
                failed |= !record.point.converged();
                cancelled_point |= record.point.status() == Status::Cancelled;
                notify(Event::Point(index, record.point));
                Ok(())
            });
            if let Err(failure) = saved {
                error = Some(failure);
                cancel.store(true, Ordering::Release);
            }
        }
        if let Some(error) = error {
            return Err(error);
        }
        Ok((
            if cancel.load(Ordering::Acquire) && (cancelled_point || recorded < planned) {
                RunStatus::Cancelled
            } else if failed {
                RunStatus::CompletedWithFailures
            } else {
                RunStatus::Completed
            },
            recorded,
        ))
    })?;
    let summary = RunSummary {
        status,
        elapsed_ms: Some(started.elapsed().as_millis().try_into().unwrap_or(u64::MAX)),
        committed_points: Some(recorded),
    };
    write(&terminal_path(dir), &summary)?;
    Ok(summary)
}

fn solve_point(
    attempt: &impl Fn(usize, usize) -> Result<Point, String>,
    index: usize,
    cancel: &AtomicBool,
) -> Result<Point, String> {
    if cancel.load(Ordering::Acquire) {
        return Ok(point(
            Status::Cancelled,
            String::new(),
            vec![],
            vec![],
            Instant::now(),
        ));
    }
    let mut point = attempt(index, 1)?;
    if point.status() == Status::WorkerError && !cancel.load(Ordering::Acquire) {
        let mut retry = attempt(index, 2)?;
        point.attempts.append(&mut retry.attempts);
        retry.attempts = point.attempts;
        point = retry;
    }
    Ok(point)
}

#[derive(Serialize, Deserialize)]
struct Request {
    index: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ordered: Option<ordered::RequestContext>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    independent: Option<IndependentPlan>,
}

#[derive(Serialize, Deserialize)]
struct Evaluation {
    #[serde(flatten)]
    point: Point,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    seed: Option<RecycleStudySeed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    throughput: Option<throughput::Range>,
}

impl From<Point> for Evaluation {
    fn from(point: Point) -> Self {
        Self {
            point,
            seed: None,
            throughput: None,
        }
    }
}

fn run_attempt(
    executable: &Path,
    dir: &Path,
    plan: IndependentPlan,
    index: usize,
    number: usize,
    timeout: u64,
    cancel: &AtomicBool,
) -> Result<Evaluation, String> {
    let request = Request {
        index,
        ordered: None,
        independent: Some(plan),
    };
    run_worker_attempt(executable, dir, &request, number, timeout, cancel)
}

fn run_worker_attempt(
    executable: &Path,
    dir: &Path,
    request: &Request,
    number: usize,
    timeout: u64,
    cancel: &AtomicBool,
) -> Result<Evaluation, String> {
    let name = format!("attempt-{}-{number}", request.index + 1);
    let mut scratch = dir.join(&name);
    // An interrupted coordinator may leave an attempt directory behind.
    // Give each retry its own files so old workers and replies cannot be reused.
    for suffix in 1.. {
        match fs::create_dir(&scratch) {
            Ok(()) => break,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                scratch = dir.join(format!("{name}-{suffix}"));
            }
            Err(error) => return Err(error.to_string()),
        }
    }
    let result = child_attempt(executable, &scratch, request, timeout, cancel);
    let _ = fs::remove_dir_all(&scratch);
    result
}

fn child_attempt(
    executable: &Path,
    scratch: &Path,
    request: &Request,
    timeout: u64,
    cancel: &AtomicBool,
) -> Result<Evaluation, String> {
    write(&scratch.join(REQUEST), request)?;
    let start = Instant::now();
    let failure = |status, detail| Evaluation::from(point(status, detail, vec![], vec![], start));
    let mut command = Command::new(executable);
    command
        .arg("--study-worker")
        .current_dir(scratch)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => return Ok(failure(Status::WorkerError, error.to_string())),
    };
    // Keep the pipe open until the attempt exits. EOF makes a worker exit if its parent dies.
    let _parent_lifetime = child.stdin.take();
    let mut stopping = None;
    loop {
        match child.try_wait() {
            Ok(Some(exit)) => {
                if let Some((status, _)) = stopping {
                    return Ok(failure(status, status.label().into()));
                }
                return Ok(if exit.success() {
                    read(&scratch.join(REPLY))
                        .unwrap_or_else(|error| failure(Status::WorkerError, error))
                } else {
                    let error = read::<String>(&scratch.join(REPLY))
                        .unwrap_or_else(|_| format!("Worker exited with {exit}."));
                    failure(Status::WorkerError, error)
                });
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Ok(failure(Status::WorkerError, error.to_string()));
            }
            Ok(None) => {}
        }
        if let Some((status, since)) = stopping {
            if Instant::now().duration_since(since) >= GRACE {
                let _ = child.kill();
                let _ = child.wait();
                return Ok(failure(
                    status,
                    format!("{}; the worker was terminated.", status.label()),
                ));
            }
        } else {
            let status = if cancel.load(Ordering::Relaxed) {
                Some(Status::Cancelled)
            } else if start.elapsed() >= Duration::from_secs(timeout) {
                Some(Status::TimedOut)
            } else {
                None
            };
            if let Some(status) = status {
                let _ = File::create(scratch.join(CANCEL));
                stopping = Some((status, Instant::now()));
            }
        }
        std::thread::sleep(POLL);
    }
}

/// Entry point for the desktop's private subprocess protocol.
pub fn worker() -> bool {
    let Ok(scratch) = std::env::current_dir() else {
        return false;
    };
    let Ok(request) = read::<Request>(&scratch.join(REQUEST)) else {
        return false;
    };
    let result = (|| {
        let dir = scratch.parent().ok_or("Worker has no run directory.")?;
        let path = dir.join(MANIFEST);
        let bytes = read_bytes(&path, LIMIT)?;
        let manifest: Manifest = decode(&path, &bytes)?;
        validate(&manifest)?;
        std::thread::spawn(|| {
            let _ = io::stdin().read(&mut [0]);
            std::process::exit(1);
        });
        let row = manifest
            .rows
            .get(request.index)
            .ok_or("Unknown study point.")?;
        if manifest.mode.is_independent() != request.ordered.is_none() {
            return Err("The worker request does not match the study mode.".into());
        }
        if let Some(plan) = request.independent {
            plan.verify(dir, &manifest, digest(&bytes))?;
        }
        let evaluation = evaluate_attempt(&manifest, row, dir, request.ordered, &|| {
            scratch.join(CANCEL).exists()
        })?;
        write(&scratch.join(REPLY), &evaluation)
    })();
    if let Err(error) = &result {
        let _ = write(Path::new(REPLY), error);
    }
    result.is_ok()
}

#[cfg(test)]
fn evaluate(
    manifest: &Manifest,
    row: &[Option<f64>],
    dir: &Path,
    cancel: &impl Fn() -> bool,
) -> Result<Point, String> {
    Ok(evaluate_attempt(manifest, row, dir, None, cancel)?.point)
}

fn load_flowsheet(
    manifest: &Manifest,
    project: Project,
) -> Result<(Project, PreparedPackage), String> {
    let Baseline::Flowsheet {
        fingerprint: captured,
        ..
    } = &manifest.baseline
    else {
        return Err("Expected a captured flowsheet.".into());
    };
    let package = prepare(&project.package, false)?;
    if package.provenance() != &manifest.provenance || fingerprint(&project, &package) != *captured
    {
        return Err("The captured flowsheet or its property data changed.".into());
    }
    Ok((project, package))
}

fn evaluate_attempt(
    manifest: &Manifest,
    row: &[Option<f64>],
    dir: &Path,
    ordered: Option<ordered::RequestContext>,
    cancel: &impl Fn() -> bool,
) -> Result<Evaluation, String> {
    let start = Instant::now();
    let invalid =
        |error| Evaluation::from(point(Status::InvalidInput, error, vec![], vec![], start));
    let mut accepted_seed = None;
    let mut throughput = None;
    let (applied, outputs, detail) = match &manifest.baseline {
        Baseline::Flowsheet { .. } => {
            let continuation = ordered.is_some();
            let ((mut project, package), seed) = match ordered {
                Some(context) => (context.project(dir, manifest)?, context.seed),
                None => {
                    let project = Project::load(&dir.join(BASELINE)).map_err(|e| e.to_string())?;
                    (load_flowsheet(manifest, project)?, None)
                }
            };
            let baseline = throughput::baseline(manifest, &project);
            let applied = match apply_row(&mut project.flowsheet, &manifest.inputs, row) {
                Ok(applied) => applied,
                Err(error) => return Ok(invalid(error)),
            };
            let progress = |_| {
                if cancel() {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                }
            };
            let results = if continuation {
                solve_project_with_recycle_seed(&project, &package, seed.as_ref(), progress, now())
            } else {
                solve_project(&project, &package, progress, now()).map(|result| (result, None))
            };
            match results {
                Ok((results, seed)) => {
                    accepted_seed = seed;
                    throughput =
                        baseline.and_then(|inputs| throughput::qualify(&project, &results, inputs));
                    (
                        applied,
                        manifest
                            .outputs
                            .iter()
                            .map(|binding| flow_output(&binding.key, &project, &results))
                            .collect(),
                        flow_warnings(&manifest.outputs, &results),
                    )
                }
                Err(error) => {
                    return Ok(point(
                        if error.cancelled {
                            Status::Cancelled
                        } else if error.field.is_some() {
                            Status::InvalidInput
                        } else {
                            Status::SolveFailed
                        },
                        error.message,
                        applied,
                        vec![],
                        start,
                    )
                    .into());
                }
            }
        }
        Baseline::Property {
            package,
            fractions,
            temperature_k,
            pressure_pa,
        } => {
            let mut temperature = *temperature_k;
            let mut pressure = *pressure_pa;
            let mut applied = Vec::new();
            for (binding, value) in manifest.inputs.iter().zip(row) {
                let target = match binding.key {
                    Input::Property(Field::Temperature) => &mut temperature,
                    Input::Property(Field::Pressure) => &mut pressure,
                    _ => return Err("Unknown property study input.".into()),
                };
                *target = value.unwrap_or(*target);
                applied.push(*target);
            }
            if temperature <= 0.0 || pressure <= 0.0 {
                return Ok(invalid(
                    "Temperature and absolute pressure must be positive.".into(),
                ));
            }
            let package = prepare(package, true)?;
            if package.provenance() != &manifest.provenance {
                return Err("The captured property data changed.".into());
            }
            if cancel() {
                return Ok(point(Status::Cancelled, String::new(), applied, vec![], start).into());
            }
            match package.package().tp(fractions, temperature, pressure) {
                Ok(state) => {
                    let outputs: Vec<_> = manifest
                        .outputs
                        .iter()
                        .map(|binding| match binding.key {
                            Output::Enthalpy if !state.phases.is_empty() => Some(state.enthalpy()),
                            Output::Entropy if !state.phases.is_empty() => Some(state.entropy()),
                            Output::VaporFraction => state.vapor_fraction(),
                            _ => None,
                        })
                        .collect();
                    let detail = state
                        .diagnostics
                        .iter()
                        .take(12)
                        .map(|d| d.message.as_str())
                        .collect::<Vec<_>>()
                        .join("\n");
                    (applied, outputs, detail)
                }
                Err(error) => {
                    return Ok(point(
                        Status::SolveFailed,
                        error.to_string(),
                        applied,
                        vec![],
                        start,
                    )
                    .into());
                }
            }
        }
    };
    let outputs: Vec<_> = outputs
        .into_iter()
        .map(|value| value.filter(|v| v.is_finite()))
        .collect();
    let status = if outputs.iter().all(Option::is_some) {
        Status::Solved
    } else {
        Status::IncompleteOutput
    };
    Ok(Evaluation {
        point: point(status, detail, applied, outputs, start),
        seed: accepted_seed,
        throughput,
    })
}

fn point(
    status: Status,
    mut detail: String,
    applied: Vec<f64>,
    outputs: Vec<Option<f64>>,
    start: Instant,
) -> Point {
    if let Some((limit, _)) = detail.char_indices().nth(4096) {
        detail.truncate(limit);
    }
    Point {
        applied,
        outputs,
        attempts: vec![Attempt {
            status,
            elapsed_ms: start.elapsed().as_millis().try_into().unwrap_or(u64::MAX),
            detail,
            start: None,
        }],
    }
}

fn flow_output(output: &Output, project: &Project, result: &ResultSet) -> Option<f64> {
    let material = |id| result.streams.get(&stream(id));
    match output {
        Output::StreamFlow(id) => Some(material(*id)?.molar_flow_mol_s),
        Output::StreamTemperature(id) => Some(material(*id)?.state.as_ref()?.temperature_k),
        Output::StreamPressure(id) => Some(material(*id)?.state.as_ref()?.pressure_pa),
        Output::StreamFraction(id, component) => {
            let index = project
                .package
                .components
                .iter()
                .position(|id| id == component)?;
            material(*id)?
                .state
                .as_ref()?
                .mole_fractions
                .get(index)
                .copied()
        }
        Output::Duty(id) => Some(result.units.get(&UnitId(*id))?.duty_w),
        Output::ReactionExtent(id, reaction) => {
            let (_, set) = project.flowsheet.unit(UnitId(*id))?.spec.reaction_set()?;
            let set = project.flowsheet.reactions().sets().get(&set?)?;
            let index = set.reactions.iter().position(|id| id.0 == *reaction)?;
            let report = result.units.get(&UnitId(*id))?.reaction.as_ref()?;
            report.extents_mol_s.get(index).copied()
        }
        Output::RecycleResidual => Some(result.recycle.as_ref()?.max_scaled_residual),
        _ => None,
    }
}

fn flow_warnings(outputs: &[Binding<Output>], result: &ResultSet) -> String {
    let mut warnings = Vec::new();
    for output in outputs {
        let id = match output.key {
            Output::StreamFlow(id)
            | Output::StreamTemperature(id)
            | Output::StreamPressure(id)
            | Output::StreamFraction(id, _) => id,
            _ => continue,
        };
        if let Some(stream) = result.streams.get(&stream(id)) {
            for warning in &stream.warnings {
                if !warnings.contains(&warning.as_str()) && warnings.len() < 12 {
                    warnings.push(warning.as_str());
                }
            }
        }
    }
    warnings.join("\n")
}
