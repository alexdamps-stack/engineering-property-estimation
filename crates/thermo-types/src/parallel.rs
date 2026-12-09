//! Ordered, opt-in concurrency for independent numerical evaluations.

use crate::performance::{WorkCounters, add_work, measure_work, measuring_work};
use std::cell::Cell;
use std::ops::ControlFlow;
use std::sync::OnceLock;
use std::sync::mpsc::sync_channel;
use std::thread;

const MAX_THREADS: usize = 8;

thread_local! {
    static THREADS: Cell<Option<usize>> = const { Cell::new(None) };
}

fn default_threads() -> usize {
    static THREADS: OnceLock<usize> = OnceLock::new();
    *THREADS.get_or_init(
        || match std::env::var("THERMO_EVALUATION_THREADS").as_deref() {
            Ok("auto") => thread::available_parallelism()
                .map_or(1, usize::from)
                .saturating_sub(1)
                .clamp(1, MAX_THREADS),
            Ok(value) => value.parse::<usize>().unwrap_or(1).clamp(1, MAX_THREADS),
            Err(_) => 1,
        },
    )
}

/// Run calculations with a thread limit for this synchronous scope. A limit of
/// one selects serial execution. Independent evaluations are capped at eight
/// threads including the caller. By default execution is serial. Applications
/// can opt in at startup with `THERMO_EVALUATION_THREADS=auto` (reserve one
/// logical CPU, where available), or set an explicit thread limit.
pub fn with_threads<T>(limit: usize, calculate: impl FnOnce() -> T) -> T {
    struct Restore(Option<usize>);
    impl Drop for Restore {
        fn drop(&mut self) {
            THREADS.set(self.0);
        }
    }

    let _restore = Restore(THREADS.replace(Some(limit.clamp(1, MAX_THREADS))));
    calculate()
}

#[doc(hidden)]
pub fn threads() -> usize {
    THREADS.get().unwrap_or_else(default_threads)
}

/// Evaluate in bounded batches and consume the serial prefix in index order.
/// Only consumed work contributes to counters, so that early termination has
/// the same counters as serial execution. Nested evaluations run serially.
#[doc(hidden)]
pub fn ordered<T: Send, B>(
    len: usize,
    evaluate: impl Fn(usize) -> T + Sync,
    mut consume: impl FnMut(usize, T) -> ControlFlow<B>,
) -> ControlFlow<B> {
    let width = threads().min(len.max(1));
    if width == 1 {
        for i in 0..len {
            consume(i, evaluate(i))?;
        }
        return ControlFlow::Continue(());
    }
    evaluate_batches(len, width, evaluate, |i, outcome| {
        let (result, work) = outcome.into_parts();
        add_work(work);
        consume(i, result)
    })
}

/// One evaluation and its uncommitted measurement.
#[doc(hidden)]
pub struct Evaluation<T>(thread::Result<(T, WorkCounters)>);

impl<T> Evaluation<T> {
    pub fn into_parts(self) -> (T, WorkCounters) {
        self.0
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    }
}

/// Evaluate one bounded batch against shared inputs. The caller publishes
/// results and merges counters only after releasing the shared input borrow.
#[doc(hidden)]
pub fn batch<T: Send>(len: usize, evaluate: impl Fn(usize) -> T + Sync) -> Vec<Evaluation<T>> {
    assert!((1..=threads()).contains(&len));
    let mut results = Vec::with_capacity(len);
    let _: ControlFlow<()> = evaluate_batches(len, len, evaluate, |_, result| {
        results.push(result);
        ControlFlow::Continue(())
    });
    results
}

fn evaluate_batches<T: Send, B>(
    len: usize,
    width: usize,
    evaluate: impl Fn(usize) -> T + Sync,
    mut consume: impl FnMut(usize, Evaluation<T>) -> ControlFlow<B>,
) -> ControlFlow<B> {
    let measured = measuring_work();
    let run = |i| {
        Evaluation(std::panic::catch_unwind(std::panic::AssertUnwindSafe(
            || {
                if measured {
                    measure_work(|| evaluate(i))
                } else {
                    (evaluate(i), WorkCounters::default())
                }
            },
        )))
    };
    thread::scope(|scope| {
        // Reuse a worker for one position in each batch. A one-slot result
        // channel lets it finish the current probe if the consumer stops.
        let workers: Vec<_> = (1..len)
            .take(width - 1)
            .map(|_| {
                let (send_job, jobs) = sync_channel(1);
                let (results, receive_result) = sync_channel(1);
                thread::Builder::new()
                    .spawn_scoped(scope, move || {
                        with_threads(1, || {
                            while let Ok(i) = jobs.recv() {
                                if results.send(run(i)).is_err() {
                                    break;
                                }
                            }
                        })
                    })
                    .ok()
                    .map(|_| (send_job, receive_result))
            })
            .collect();
        for start in (0..len).step_by(width) {
            let end = (start + width).min(len);
            let jobs = (start + 1..end).zip(&workers);
            for (i, worker) in jobs.clone() {
                if let Some((send, _)) = worker {
                    send.send(i).expect("scoped worker accepts jobs");
                }
            }
            let first = with_threads(1, || run(start));
            consume(start, first)?;
            for (i, worker) in jobs {
                let result = match worker {
                    Some((_, receive)) => receive.recv().expect("scoped worker returns a result"),
                    None => with_threads(1, || run(i)),
                };
                consume(i, result)?;
            }
        }
        ControlFlow::Continue(())
    })
}

/// Collect an ordered, fallible batch, keeping the first error in index order.
#[doc(hidden)]
pub fn try_collect<T: Send, E: Send>(
    len: usize,
    evaluate: impl Fn(usize) -> Result<T, E> + Sync,
) -> Result<Vec<T>, E> {
    let mut values = Vec::with_capacity(len);
    match ordered(len, evaluate, |_, result| match result {
        Ok(value) => {
            values.push(value);
            ControlFlow::Continue(())
        }
        Err(error) => ControlFlow::Break(error),
    }) {
        ControlFlow::Continue(()) => Ok(values),
        ControlFlow::Break(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::performance::Work;

    #[test]
    fn scoped_workers_are_reused_and_inner_batches_run_serially() {
        let run = |width| {
            with_threads(width, || {
                try_collect(12, |_| Ok::<_, ()>((thread::current().id(), threads()))).unwrap()
            })
        };
        let serial = run(1);
        let parallel = run(4);
        assert!(
            serial
                .iter()
                .all(|&(id, count)| id == serial[0].0 && count == 1)
        );
        assert!(parallel.iter().all(|&(_, count)| count == 1));
        let workers: std::collections::HashSet<_> = parallel.iter().map(|&(id, _)| id).collect();
        assert_eq!(workers.len(), 4);
        assert_eq!(parallel[..4], parallel[4..8]);
        assert_eq!(parallel[..4], parallel[8..]);
    }

    #[test]
    fn consumes_the_first_error_and_counts_the_same_prefix() {
        let evaluate = |i| {
            Work::TpSample.record();
            if i >= 3 { Err(i) } else { Ok(i) }
        };
        let run = |n| measure_work(|| with_threads(n, || try_collect(8, evaluate)));
        assert_eq!(run(1), run(4));
        assert_eq!(run(4).0, Err(3));
        assert_eq!(run(4).1.tp_samples, 4);
    }
}
