//! Background calculation with progress and cancellation, and the cached
//! property package of the current project.

use std::ops::ControlFlow;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use eframe::egui::Context;
use flowsheet_project::study_run::RunCapture;
use flowsheet_project::{
    Fingerprints, PackageSelection, PreparedPackage, Project, Provenance, ResultSet, SolveFailure,
    solve_project,
};

/// The built package for one selection, rebuilt only when the selection changes.
#[derive(Default)]
pub(crate) struct PackageCache {
    entry: Option<(PackageSelection, CachedPackage)>,
}

pub(crate) struct CachedPackage {
    pub built: Result<PreparedPackage, String>,
    pub provenance: Option<Provenance>,
}

/// Project and unit failures carry formatted diagnostics. Remove the engine's
/// kind prefixes at the display boundary, including after a diagnostic's context.
pub(crate) fn plain_diagnostic(message: &str) -> String {
    let simplified: String = message
        .split_inclusive(['\n', '('])
        .flat_map(|line| line.split_inclusive(": "))
        .filter(|part| {
            !matches!(
                *part,
                "invalid calculation input: "
                    | "missing parameter: "
                    | "unsupported: "
                    | "outside validity domain: "
                    | "did not converge: "
                    | "numerical failure: "
            )
        })
        .collect();
    crate::component_display::diagnostic_component_names(&simplified)
}

impl PackageCache {
    pub(crate) fn get(&mut self, selection: &PackageSelection) -> &CachedPackage {
        if self.entry.as_ref().is_none_or(|(s, _)| s != selection) {
            // Prepared packages cache model construction and provenance.
            let built = selection.prepare().map_err(|e| e.to_string());
            let cached = CachedPackage {
                provenance: built.as_ref().ok().map(|p| p.provenance().clone()),
                built,
            };
            self.entry = Some((selection.clone(), cached));
        }
        &self.entry.as_ref().expect("filled above").1
    }
}

pub(crate) enum SolveOutcome {
    Solved(Box<ResultSet>),
    Failed(SolveFailure, Option<u64>),
}

type SolveDelivery = (SolveOutcome, Option<String>);

/// A solve running on a worker thread. Dropping or cancelling the job
/// discards its outcome; the worker stops at the next unit boundary.
pub(crate) struct SolveJob {
    receiver: Receiver<SolveDelivery>,
    cancel: Arc<AtomicBool>,
    completed: Arc<AtomicUsize>,
    total: Arc<AtomicUsize>,
    iteration: Arc<AtomicUsize>,
    /// Fingerprints of the solved inputs.
    pub inputs: Fingerprints,
}

impl SolveJob {
    pub(crate) fn spawn(
        project: Project,
        package: PreparedPackage,
        inputs: Fingerprints,
        repaint: Option<Context>,
        capture: Option<RunCapture>,
    ) -> Self {
        let (sender, receiver) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let completed = Arc::new(AtomicUsize::new(0));
        let total = Arc::new(AtomicUsize::new(project.flowsheet.units().count()));
        let iteration = Arc::new(AtomicUsize::new(0));
        let pass = iteration.clone();
        let (c, done, all) = (cancel.clone(), completed.clone(), total.clone());
        std::thread::Builder::new()
            .name("flowsheet-solve".into())
            .spawn(move || {
                let progress = |p: flowsheet_core::SolveProgress| {
                    pass.store(p.iteration, Ordering::Relaxed);
                    done.store(p.completed, Ordering::Relaxed);
                    all.store(p.total, Ordering::Relaxed);
                    if let Some(ctx) = &repaint {
                        ctx.request_repaint();
                    }
                    if c.load(Ordering::Relaxed) {
                        ControlFlow::Break(())
                    } else {
                        ControlFlow::Continue(())
                    }
                };
                let result = solve_project(&project, &package, progress, 0);
                let completed_at = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .ok()
                    .map(|d| d.as_secs());
                let outcome = match result {
                    Ok(mut r) => {
                        r.solved_at_unix_s = completed_at.unwrap_or(0);
                        SolveOutcome::Solved(Box::new(r))
                    }
                    Err(f) => SolveOutcome::Failed(f, completed_at),
                };
                let record_error = capture.and_then(|capture| {
                    let result = if c.load(Ordering::Relaxed) {
                        capture.cancel("Calculation cancelled before its result was accepted.")
                    } else {
                        match &outcome {
                            SolveOutcome::Solved(results) => capture.complete_flowsheet(results),
                            SolveOutcome::Failed(failure, _) if failure.cancelled => {
                                capture.cancel(&failure.message)
                            }
                            SolveOutcome::Failed(failure, _) => capture.fail(&failure.message),
                        }
                    };
                    result.err().map(|error| error.to_string())
                });
                // A cancelled or superseded editor can discard the delivery.
                let _ = sender.send((outcome, record_error));
                if let Some(ctx) = &repaint {
                    ctx.request_repaint();
                }
            })
            .expect("spawn solver thread");
        Self {
            receiver,
            cancel,
            completed,
            total,
            iteration,
            inputs,
        }
    }

    pub(crate) fn cancel(self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub(crate) fn progress(&self) -> (usize, usize, usize) {
        (
            self.completed.load(Ordering::Relaxed),
            self.total.load(Ordering::Relaxed),
            self.iteration.load(Ordering::Relaxed),
        )
    }

    pub(crate) fn try_take(&self) -> Option<SolveDelivery> {
        match self.receiver.try_recv() {
            Ok(outcome) => Some(outcome),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some((SolveOutcome::Failed(SolveFailure {
                unit: None,
                field: None,
                module_target: None,
                message:
                    "The calculation stopped unexpectedly (worker thread ended without a result)."
                        .into(),
                recycle: None,
                cancelled: false,
            }, None), None)),
        }
    }
}

impl Drop for SolveJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::plain_diagnostic;
    use thermo_types::{CalculationError, InputError};

    #[test]
    fn engine_error_kinds_keep_the_detail_without_the_internal_prefix() {
        let detail = "Check the property data for water.";
        for (error, expected) in [
            (
                CalculationError::InvalidInput(InputError::NotPositive("Temperature")),
                "Temperature must be strictly positive",
            ),
            (CalculationError::MissingParameter(detail.into()), detail),
            (
                CalculationError::UnsupportedCapability(detail.into()),
                detail,
            ),
            (
                CalculationError::OutsideValidityDomain(detail.into()),
                detail,
            ),
            (CalculationError::NonConvergence(detail.into()), detail),
            (CalculationError::NumericalFailure(detail.into()), detail),
        ] {
            let diagnostic = format!("{error}\nF-100: TP flash failed ({error})");
            assert_eq!(
                plain_diagnostic(&diagnostic),
                format!("{expected}\nF-100: TP flash failed ({expected})")
            );
        }
        assert_eq!(
            plain_diagnostic("Standard report: inspect the inputs"),
            "Standard report: inspect the inputs"
        );
    }
}
