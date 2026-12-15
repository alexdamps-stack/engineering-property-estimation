use flowsheet_project::recycle_study_support;

use super::*;

#[cfg(test)]
mod tests;

pub(super) const PIN: &str = "ordered-plan.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct PlanIdentity {
    manifest: Fingerprint,
    baseline: Fingerprint,
}

impl PlanIdentity {
    fn checked(dir: &Path, manifest: &Manifest) -> Result<Self, String> {
        let identity: Self = read(&dir.join(PIN))?;
        identity.check_manifest(dir, manifest)?;
        let (project, _) = identity.load_project(dir, manifest)?;
        recycle_study_support(&project)?;
        Ok(identity)
    }

    fn check_manifest(self, dir: &Path, manifest: &Manifest) -> Result<(), String> {
        let captured = read_bytes(&dir.join(MANIFEST), LIMIT)?;
        let current = serialize_record(manifest)?;
        if digest(&captured) != self.manifest || digest(&current) != self.manifest {
            return Err("The captured study plan changed.".into());
        }
        Ok(())
    }

    fn load_project(
        self,
        dir: &Path,
        manifest: &Manifest,
    ) -> Result<(Project, PreparedPackage), String> {
        let bytes = baseline_bytes(dir, self.baseline)?;
        let text = std::str::from_utf8(&bytes).map_err(|error| error.to_string())?;
        let project = Project::from_json(text).map_err(|error| error.to_string())?;
        load_flowsheet(manifest, project)
    }
}

pub(super) fn pin(dir: &Path, manifest: &[u8]) -> Result<(), String> {
    let baseline = read_bytes(&dir.join(BASELINE), MAX_PROJECT_FILE_BYTES)?;
    let identity = PlanIdentity {
        manifest: digest(manifest),
        baseline: digest(&baseline),
    };
    write(&dir.join(PIN), &identity)
}

#[derive(Serialize, Deserialize)]
pub(super) struct RequestContext {
    identity: PlanIdentity,
    pub(super) seed: Option<RecycleStudySeed>,
}

impl RequestContext {
    pub(super) fn project(
        &self,
        dir: &Path,
        manifest: &Manifest,
    ) -> Result<(Project, PreparedPackage), String> {
        self.identity.check_manifest(dir, manifest)?;
        self.identity.load_project(dir, manifest)
    }
}

/// One atomic point file commits both the result and any seed it produced.
#[derive(Serialize, Deserialize)]
struct CommittedPoint {
    index: usize,
    plan: PlanIdentity,
    // Keep the seed's numeric tear IDs on serde_json's map-key deserializer.
    evaluation: Evaluation,
}

#[derive(Default)]
struct Progress {
    points: Vec<Point>,
    accepted: Option<(usize, RecycleStudySeed)>,
}

impl Progress {
    fn read(dir: &Path, manifest: &Manifest, plan: PlanIdentity) -> Result<Self, String> {
        let mut progress = Self::default();
        // Find the last committed point first so points appended during inspection
        // cannot make an earlier lookup look like a hole in the checkpoint.
        let mut count = 0;
        for index in (0..manifest.rows.len()).rev() {
            if point_path(dir, index)
                .try_exists()
                .map_err(|error| error.to_string())?
            {
                count = index + 1;
                break;
            }
        }
        for index in 0..count {
            let path = point_path(dir, index);
            if !path.try_exists().map_err(|error| error.to_string())? {
                return Err(format!(
                    "Missing ordered checkpoint for point {}.",
                    index + 1
                ));
            }
            let record: CommittedPoint = read(&path)?;
            let point = &record.evaluation.point;
            let expected = progress.start();
            if record.index != index
                || record.plan != plan
                || progress.stopped(manifest.mode)
                || !point.matches_plan(manifest, index)
                || point.attempts[0].start != Some(expected)
                || point.attempts.iter().any(|attempt| {
                    attempt.status == Status::Cancelled
                        || !matches!(attempt.start, Some(AttemptStart::Baseline))
                            && attempt.start != Some(expected)
                })
                || record.evaluation.seed.is_some() && !point.converged()
            {
                return Err(format!(
                    "Ordered checkpoint for point {} is inconsistent.",
                    index + 1
                ));
            }
            if let Some(seed) = record.evaluation.seed {
                progress.accepted = Some((index, seed));
            }
            progress.points.push(record.evaluation.point);
        }
        Ok(progress)
    }

    fn start(&self) -> AttemptStart {
        self.accepted
            .as_ref()
            .map_or(AttemptStart::Baseline, |(index, _)| {
                AttemptStart::Point(*index)
            })
    }

    fn stopped(&self, mode: StudyMode) -> bool {
        matches!(
            mode,
            StudyMode::OrderedContinuation {
                on_failure: OnFailure::Stop
            }
        ) && self.points.last().is_some_and(|point| !point.converged())
    }
}

pub(super) fn load_points(
    dir: &Path,
    manifest: &Manifest,
    selected: Fingerprint,
) -> Result<Vec<Point>, String> {
    let identity: PlanIdentity = read(&dir.join(PIN))?;
    verify_manifest(dir, selected, identity.manifest)?;
    baseline_bytes(dir, identity.baseline)?;
    Ok(Progress::read(dir, manifest, identity)?.points)
}

pub(super) fn check_resume(dir: &Path, manifest: &Manifest) -> Result<(), String> {
    if let Some(summary) = load_summary(dir)?
        && !matches!(
            summary.status,
            RunStatus::Cancelled | RunStatus::Interrupted
        )
    {
        return Err(format!(
            "The saved run is {}.",
            summary.status.label().to_lowercase()
        ));
    }
    let lock_path = dir.join("ordered.lock");
    match File::options().write(true).open(&lock_path) {
        Ok(file) => {
            file.try_lock()
                .map_err(|error| format!("Could not lock the ordered run. {error}"))?;
            file.unlock().map_err(|error| error.to_string())?;
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("Could not open the ordered run lock. {error}")),
    }
    PlanIdentity::checked(dir, manifest).map(|_| ())
}

pub(super) fn coordinate(
    executable: &Path,
    dir: &Path,
    manifest: &Manifest,
    cancel: &AtomicBool,
    notify: &dyn Fn(Event),
    resume: bool,
) -> Result<RunSummary, String> {
    coordinate_with_worker(dir, manifest, cancel, notify, resume, |request, number| {
        run_worker_attempt(
            executable,
            dir,
            &request,
            number,
            manifest.timeout_seconds,
            cancel,
        )
    })
}

fn coordinate_with_worker(
    dir: &Path,
    manifest: &Manifest,
    cancel: &AtomicBool,
    notify: &dyn Fn(Event),
    resume: bool,
    attempt: impl Fn(Request, usize) -> Result<Evaluation, String>,
) -> Result<RunSummary, String> {
    validate(manifest)?;
    if manifest.mode.is_independent() {
        return Err("Only ordered continuation runs can be resumed.".into());
    }
    // The OS releases this lock if the coordinator exits unexpectedly.
    let lock = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("ordered.lock"))
        .map_err(|error| error.to_string())?;
    lock.try_lock()
        .map_err(|error| format!("Could not lock the ordered run. {error}"))?;

    let prior = load_summary(dir)?;
    let can_start = match prior {
        None => true,
        Some(summary) => {
            resume
                && matches!(
                    summary.status,
                    RunStatus::Cancelled | RunStatus::Interrupted
                )
        }
    };
    if !can_start {
        return Err("Only interrupted or cancelled ordered runs can be resumed.".into());
    }
    let identity = PlanIdentity::checked(dir, manifest)?;
    let progress = Progress::read(dir, manifest, identity)?;
    if let Some(expected) = prior.and_then(|summary| summary.committed_points)
        && progress.points.len() < expected
    {
        return Err(format!(
            "Missing ordered checkpoint for point {}.",
            progress.points.len() + 1
        ));
    }
    let mut run = OrderedRun {
        dir,
        manifest,
        identity,
        progress,
    };
    if resume {
        for (index, point) in run.progress.points.iter().enumerate() {
            notify(Event::Point(index, point.clone()));
        }
    }
    run.schedule(
        prior
            .and_then(|summary| summary.elapsed_ms)
            .unwrap_or_default(),
        cancel,
        notify,
        &|index, number, seed| {
            let request = Request {
                index,
                independent: None,
                ordered: Some(RequestContext {
                    identity,
                    seed: seed.cloned(),
                }),
            };
            attempt(request, number)
        },
    )
}

struct OrderedRun<'a> {
    dir: &'a Path,
    manifest: &'a Manifest,
    identity: PlanIdentity,
    progress: Progress,
}

impl OrderedRun<'_> {
    fn schedule(
        &mut self,
        elapsed: u64,
        cancel: &AtomicBool,
        notify: &dyn Fn(Event),
        attempt: &impl Fn(usize, usize, Option<&RecycleStudySeed>) -> Result<Evaluation, String>,
    ) -> Result<RunSummary, String> {
        let started = Instant::now();
        let status_path = terminal_path(self.dir);
        write(
            &status_path,
            &RunSummary {
                status: RunStatus::Interrupted,
                elapsed_ms: Some(elapsed),
                committed_points: None,
            },
        )?;
        let status = loop {
            if self.progress.stopped(self.manifest.mode) {
                break RunStatus::StoppedOnFailure;
            }
            let index = self.progress.points.len();
            if index == self.manifest.rows.len() {
                break if self.progress.points.iter().any(|point| !point.converged()) {
                    RunStatus::CompletedWithFailures
                } else {
                    RunStatus::Completed
                };
            }
            if cancel.load(Ordering::Acquire) {
                break RunStatus::Cancelled;
            }
            notify(Event::Dispatched(index));
            if cancel.load(Ordering::Acquire) {
                break RunStatus::Cancelled;
            }
            let origin = self.progress.start();
            let seed = self.progress.accepted.as_ref().map(|(_, seed)| seed);
            let evaluation = solve_ordered_point(index, origin, seed, cancel, attempt)?;
            if cancel.load(Ordering::Acquire) || evaluation.point.status() == Status::Cancelled {
                break RunStatus::Cancelled;
            }
            let record = CommittedPoint {
                index,
                plan: self.identity,
                evaluation,
            };
            write(&point_path(self.dir, index), &record)?;
            let Evaluation { point, seed, .. } = record.evaluation;
            if let Some(seed) = seed {
                self.progress.accepted = Some((index, seed));
            }
            notify(Event::Point(index, point.clone()));
            self.progress.points.push(point);
        };
        let elapsed_ms = started.elapsed().as_millis().try_into().unwrap_or(u64::MAX);
        let summary = RunSummary {
            status,
            elapsed_ms: Some(elapsed.saturating_add(elapsed_ms)),
            committed_points: Some(self.progress.points.len()),
        };
        write(&status_path, &summary)?;
        Ok(summary)
    }
}

fn solve_ordered_point(
    index: usize,
    origin: AttemptStart,
    seed: Option<&RecycleStudySeed>,
    cancel: &AtomicBool,
    attempt: &impl Fn(usize, usize, Option<&RecycleStudySeed>) -> Result<Evaluation, String>,
) -> Result<Evaluation, String> {
    let mut number = 0;
    let mut attempts = Vec::new();
    let mut run = |start, seed| {
        let mut retry = true;
        loop {
            number += 1;
            let mut evaluation = attempt(index, number, seed)?;
            for attempt in &mut evaluation.point.attempts {
                attempt.start = Some(start);
            }
            let status = evaluation.point.status();
            attempts.append(&mut evaluation.point.attempts);
            // Retry an unavailable worker once for this start.
            if status != Status::WorkerError || !retry || cancel.load(Ordering::Acquire) {
                return Ok::<_, String>((evaluation, status));
            }
            retry = false;
        }
    };
    let (mut evaluation, status) = run(origin, seed)?;
    if seed.is_some()
        && (matches!(status, Status::SolveFailed | Status::TimedOut)
            || status == Status::InvalidInput && !evaluation.point.applied.is_empty())
        && !cancel.load(Ordering::Acquire)
    {
        (evaluation, _) = run(AttemptStart::Baseline, None)?;
    }
    evaluation.point.attempts = attempts;
    if !evaluation.point.converged() {
        evaluation.seed = None;
    }
    Ok(evaluation)
}
