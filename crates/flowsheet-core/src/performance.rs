//! In-memory diagnostics for a flowsheet calculation.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

pub use thermo_types::performance::WorkCounters;
use thermo_types::performance::{Work, measure_work};

use crate::UnitId;

/// Performance of a successful solve, including exploratory Adjust and
/// Balance trials. This is separate from calculated stream and unit results.
#[derive(Debug, Default, Clone)]
#[non_exhaustive]
pub struct SolvePerformance {
    /// Wall time of the flowsheet solve through final transport annotation.
    pub elapsed: Duration,
    /// Cumulative wall time and execution count for each calculated unit.
    /// Reused unit results do not count as executions. Outer Adjust and
    /// Balance timings include their trials, so unit times may overlap.
    pub units: BTreeMap<UnitId, UnitTiming>,
    /// Convergence passes in execution order. Each outer trial restarts the
    /// iteration numbering. Pass time includes tear checks and updates.
    /// Tear initialization is included in total time.
    pub recycle_passes: Vec<RecyclePassTiming>,
    /// Simultaneous separator predictions, before full flowsheet verification.
    pub separator_predictions: Vec<SeparatorPrediction>,
    /// Work from the property packages, equilibrium solvers and column solvers.
    pub work: WorkCounters,
}

#[derive(Debug, Default, Clone, Copy)]
#[non_exhaustive]
pub struct SeparatorPrediction {
    /// Total cost including assembly and the independent equilibrium check.
    pub elapsed: Duration,
    pub assembly: Duration,
    pub newton_steps: usize,
    pub rejected_trials: usize,
    /// True if the prediction supplied a seed for full flowsheet verification.
    pub supplied_seed: bool,
}

impl SeparatorPrediction {
    pub(crate) fn record(self) {
        ACTIVE.with(|active| {
            if let Some(performance) = active.borrow_mut().as_mut() {
                performance.separator_predictions.push(self);
            }
        });
    }
}

#[derive(Debug, Default, Clone, Copy)]
#[non_exhaustive]
pub struct UnitTiming {
    pub executions: u64,
    pub elapsed: Duration,
}

#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct RecyclePassTiming {
    pub iteration: usize,
    pub elapsed: Duration,
}

thread_local! {
    static ACTIVE: RefCell<Option<SolvePerformance>> = const { RefCell::new(None) };
}

pub(crate) fn measure_solve<T>(solve: impl FnOnce() -> T) -> (T, SolvePerformance) {
    struct Restore(Option<SolvePerformance>);
    impl Drop for Restore {
        fn drop(&mut self) {
            ACTIVE.replace(self.0.take());
        }
    }

    let start = Instant::now();
    let _restore = Restore(ACTIVE.replace(Some(SolvePerformance::default())));
    let (result, work) = measure_work(solve);
    let mut performance = ACTIVE.take().expect("active solve performance");
    performance.elapsed = start.elapsed();
    performance.work = work;
    (result, performance)
}

pub(crate) fn unit_finished(id: UnitId, start: Instant) {
    let elapsed = start.elapsed();
    ACTIVE.with(|active| {
        if let Some(performance) = active.borrow_mut().as_mut() {
            let unit = performance.units.entry(id).or_default();
            unit.executions += 1;
            unit.elapsed += elapsed;
        }
    });
}

pub(crate) struct RecyclePassTimer {
    iteration: usize,
    start: Instant,
}

impl RecyclePassTimer {
    pub(crate) fn start(iteration: usize) -> Self {
        Work::RecyclePass.record();
        Self {
            iteration,
            start: Instant::now(),
        }
    }
}

impl Drop for RecyclePassTimer {
    fn drop(&mut self) {
        let timing = RecyclePassTiming {
            iteration: self.iteration,
            elapsed: self.start.elapsed(),
        };
        ACTIVE.with(|active| {
            if let Some(performance) = active.borrow_mut().as_mut() {
                performance.recycle_passes.push(timing);
            }
        });
    }
}
