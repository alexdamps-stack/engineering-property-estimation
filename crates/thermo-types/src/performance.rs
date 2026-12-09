//! Work counters shared by the property models, flash solvers and flowsheet.

use std::cell::RefCell;

/// Work performed in one measurement scope. Parallel evaluations merge
/// worker counters in serial order. Work beyond an ordered stop, such as a
/// TPD duplicate or the first rejected grid point, is omitted.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct WorkCounters {
    /// Calls to instrumented property packages, including VLLE TP.
    pub tp_requests: u64,
    /// Calls to instrumented property packages, including VLLE PH.
    pub ph_requests: u64,
    /// Calls to instrumented property packages for PS equilibrium.
    pub ps_requests: u64,
    /// Actual fixed-T/P equilibrium evaluations, including the samples taken
    /// within caloric flashes and any attempted fallback or final reflash.
    pub tp_samples: u64,
    /// Nonideal coefficient vectors evaluated (per EOS root or NRTL composition).
    pub fugacity_evaluations: u64,
    /// Newton iterations attempted for the fixed-T/p flash split.
    pub flash_newton_iterations: u64,
    /// Tangent-plane minimizations started.
    pub tpd_trials: u64,
    /// Iterations attempted across all tangent-plane trials.
    pub tpd_iterations: u64,
    /// Newton iterations attempted for column profiles, rate-based stages and specs.
    pub column_newton_iterations: u64,
    /// Column Jacobian builds started, including rebuilds.
    pub column_jacobian_builds: u64,
    /// Recycle convergence passes, summed across all flowsheet trials.
    pub recycle_passes: u64,
}

thread_local! {
    static ACTIVE: RefCell<Option<WorkCounters>> = const { RefCell::new(None) };
}

struct Restore(Option<WorkCounters>);

impl Drop for Restore {
    fn drop(&mut self) {
        ACTIVE.replace(self.0);
    }
}

/// Run a synchronous calculation and return its counters alongside its result.
/// A nested measurement has its own counters and restores the caller's scope,
/// even if it unwinds. Concurrent measurements on different threads are independent.
pub fn measure_work<T>(calculate: impl FnOnce() -> T) -> (T, WorkCounters) {
    let _restore = Restore(ACTIVE.replace(Some(WorkCounters::default())));
    let result = calculate();
    (result, ACTIVE.take().expect("active work counters"))
}

/// Run a client callback outside the active measurement scope.
#[doc(hidden)]
pub fn without_work<T>(call: impl FnOnce() -> T) -> T {
    let _restore = Restore(ACTIVE.replace(None));
    call()
}

#[doc(hidden)]
pub fn add_work(work: WorkCounters) {
    ACTIVE.with(|active| {
        if let Some(total) = active.borrow_mut().as_mut() {
            total.tp_requests += work.tp_requests;
            total.ph_requests += work.ph_requests;
            total.ps_requests += work.ps_requests;
            total.tp_samples += work.tp_samples;
            total.fugacity_evaluations += work.fugacity_evaluations;
            total.flash_newton_iterations += work.flash_newton_iterations;
            total.tpd_trials += work.tpd_trials;
            total.tpd_iterations += work.tpd_iterations;
            total.column_newton_iterations += work.column_newton_iterations;
            total.column_jacobian_builds += work.column_jacobian_builds;
            total.recycle_passes += work.recycle_passes;
        }
    });
}

#[doc(hidden)]
pub fn work_so_far() -> WorkCounters {
    ACTIVE.with(|active| active.borrow().unwrap_or_default())
}

pub(crate) fn measuring_work() -> bool {
    ACTIVE.with(|active| active.borrow().is_some())
}

/// Internal measurement hooks. Each event updates a plain solve-local counter.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub enum Work {
    TpRequest,
    PhRequest,
    PsRequest,
    TpSample,
    FugacityEvaluation,
    FlashNewtonIteration,
    TpdTrial,
    TpdIteration,
    ColumnNewtonIteration,
    ColumnJacobianBuild,
    RecyclePass,
}

impl Work {
    #[inline]
    pub fn record(self) {
        ACTIVE.with(|active| {
            if let Some(work) = active.borrow_mut().as_mut() {
                let counter = match self {
                    Self::TpRequest => &mut work.tp_requests,
                    Self::PhRequest => &mut work.ph_requests,
                    Self::PsRequest => &mut work.ps_requests,
                    Self::TpSample => &mut work.tp_samples,
                    Self::FugacityEvaluation => &mut work.fugacity_evaluations,
                    Self::FlashNewtonIteration => &mut work.flash_newton_iterations,
                    Self::TpdTrial => &mut work.tpd_trials,
                    Self::TpdIteration => &mut work.tpd_iterations,
                    Self::ColumnNewtonIteration => &mut work.column_newton_iterations,
                    Self::ColumnJacobianBuild => &mut work.column_jacobian_builds,
                    Self::RecyclePass => &mut work.recycle_passes,
                };
                *counter += 1;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_is_local_to_each_measurement() {
        Work::TpSample.record();
        let (_, outer) = measure_work(|| {
            Work::TpSample.record();
            let (_, inner) = measure_work(|| Work::PhRequest.record());
            assert_eq!(inner.ph_requests, 1);
            assert_eq!(inner.tp_samples, 0);
            without_work(|| Work::TpSample.record());
            let panic = std::panic::catch_unwind(|| measure_work(|| panic!("cancel scope")));
            assert!(panic.is_err());
            Work::TpSample.record();
        });
        assert_eq!(outer.tp_samples, 2);
        assert_eq!(outer.ph_requests, 0);
        assert_eq!(measure_work(|| ()).1, WorkCounters::default());
    }
}
