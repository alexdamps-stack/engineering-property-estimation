//! Fixed-step execution and sampled controllers for standalone dynamic models.
//!
//! See `docs/a17-dynamic-controls.md` for the time, state and progress contract.

mod pi;

pub use pi::{PiController, PiError, PiStep};

use std::{error::Error, fmt, ops::ControlFlow};

/// The interval being calculated. Signals sampled at `start_time_s` are
/// available to the model advancing the state to `end_time_s`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FixedStep {
    /// Zero-based step index.
    pub index: u32,
    pub start_time_s: f64,
    pub end_time_s: f64,
    /// Nominal interval length in seconds, before rounding the timestamps.
    pub step_s: f64,
}

/// The last committed step boundary, including the initial state at zero.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RunProgress {
    pub completed_steps: u32,
    pub total_steps: u32,
    pub time_s: f64,
}

impl RunProgress {
    pub fn is_complete(self) -> bool {
        self.completed_steps == self.total_steps
    }
}

/// Invalid fixed-step schedule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScheduleError {
    InvalidStepLength,
    NonFiniteEndTime,
}

impl fmt::Display for ScheduleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidStepLength => "step length must be positive and finite in seconds",
            Self::NonFiniteEndTime => "step length times total steps must be finite in seconds",
        })
    }
}

impl Error for ScheduleError {}

/// The run stopped at its last committed boundary. It may be resumed there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdvanceError<E> {
    Cancelled,
    Step(E),
}

impl<E: fmt::Display> fmt::Display for AdvanceError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("dynamic run cancelled before the next step"),
            Self::Step(error) => write!(f, "dynamic step failed: {error}"),
        }
    }
}

impl<E: Error + 'static> Error for AdvanceError<E> {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Cancelled => None,
            Self::Step(error) => Some(error),
        }
    }
}

/// A bounded fixed-step run starting at time zero with caller-supplied model
/// state. The runner retains the latest committed state.
#[derive(Debug)]
pub struct FixedStepRun<S> {
    step_s: f64,
    total_steps: u32,
    completed_steps: u32,
    state: S,
}

impl<S> FixedStepRun<S> {
    /// Creates a run with a positive finite step length and finite end time.
    /// Zero steps describes an already complete run at its initial state.
    pub fn new(initial_state: S, step_s: f64, total_steps: u32) -> Result<Self, ScheduleError> {
        if !valid_step_length(step_s) {
            return Err(ScheduleError::InvalidStepLength);
        }
        if !(f64::from(total_steps) * step_s).is_finite() {
            return Err(ScheduleError::NonFiniteEndTime);
        }
        Ok(Self {
            step_s,
            total_steps,
            completed_steps: 0,
            state: initial_state,
        })
    }

    pub fn state(&self) -> &S {
        &self.state
    }

    pub fn progress(&self) -> RunProgress {
        RunProgress {
            completed_steps: self.completed_steps,
            total_steps: self.total_steps,
            time_s: f64::from(self.completed_steps) * self.step_s,
        }
    }

    /// Advances by at most `step_budget` intervals and returns committed progress.
    /// A zero budget or a complete run calls neither callback. Before each
    /// interval, `before_step` observes committed progress and can cancel
    /// without invoking `calculate` for that interval.
    ///
    /// The model returns a candidate state from the committed state. Only
    /// success commits the candidate and increments time. A failed or cancelled
    /// step can be retried with the same index and start time. For reproducible
    /// retries, keep all mutable model data in `S` and avoid mutating shared
    /// data or using external side effects in `calculate`.
    pub fn advance<E>(
        &mut self,
        step_budget: u32,
        mut calculate: impl FnMut(FixedStep, &S) -> Result<S, E>,
        mut before_step: impl FnMut(RunProgress) -> ControlFlow<()>,
    ) -> Result<RunProgress, AdvanceError<E>> {
        let stop = self
            .completed_steps
            .saturating_add(step_budget)
            .min(self.total_steps);
        while self.completed_steps < stop {
            let progress = self.progress();
            if before_step(progress).is_break() {
                return Err(AdvanceError::Cancelled);
            }
            let next = self.completed_steps + 1;
            let interval = FixedStep {
                index: self.completed_steps,
                start_time_s: progress.time_s,
                end_time_s: f64::from(next) * self.step_s,
                step_s: self.step_s,
            };
            self.state = calculate(interval, &self.state).map_err(AdvanceError::Step)?;
            self.completed_steps = next;
        }
        Ok(self.progress())
    }
}

fn valid_step_length(step_s: f64) -> bool {
    step_s.is_finite() && step_s > 0.0
}

#[cfg(test)]
mod tests;
