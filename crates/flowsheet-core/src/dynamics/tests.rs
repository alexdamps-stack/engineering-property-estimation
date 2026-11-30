use std::{convert::Infallible, ops::ControlFlow};

use super::*;

#[test]
fn fixed_schedule_reports_committed_boundaries_and_exact_indexed_times() {
    let mut run = FixedStepRun::new(0, 0.1, 10).unwrap();
    let mut steps = Vec::new();
    let mut progress = Vec::new();
    let mut calculate = |interval, &state: &i32| {
        steps.push(interval);
        Ok::<_, Infallible>(state + 1)
    };
    let mut observe = |event| {
        progress.push(event);
        ControlFlow::Continue(())
    };
    let first = run.advance(3, &mut calculate, &mut observe).unwrap();
    assert_eq!(first.completed_steps, 3);
    assert!(!first.is_complete());
    let last = run.advance(u32::MAX, calculate, observe).unwrap();
    assert!(last.is_complete());
    assert_eq!(last.time_s, 1.0);
    assert_eq!(*run.state(), 10);

    for (index, (interval, event)) in (0..10).zip(steps.into_iter().zip(progress)) {
        assert_eq!(interval.index, index);
        assert_eq!(interval.step_s, 0.1);
        assert_eq!(event.completed_steps, index);
        assert_eq!(event.total_steps, 10);
        assert_eq!(event.time_s, f64::from(index) * 0.1);
        assert_eq!(interval.start_time_s, event.time_s);
        assert_eq!(interval.end_time_s, f64::from(index + 1) * 0.1);
    }
}

#[test]
fn cancel_and_failure_retain_only_previously_committed_steps() {
    let mut run = FixedStepRun::new(0, 0.5, 3).unwrap();
    let mut cancel_before_second = |progress: RunProgress| {
        if progress.completed_steps == 1 {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    };
    let first_step = |interval: FixedStep, &state: &u32| {
        assert_eq!(interval.index, 0);
        Ok::<_, &str>(state + 1)
    };
    assert_eq!(
        run.advance(3, first_step, &mut cancel_before_second),
        Err(AdvanceError::Cancelled)
    );
    let checkpoint = run.progress();
    assert_eq!(checkpoint.completed_steps, 1);
    assert_eq!(checkpoint.time_s, 0.5);
    assert_eq!(*run.state(), 1);

    let failing_step = |interval: FixedStep, &state: &u32| {
        assert_eq!(interval.index, 1);
        assert_eq!(interval.start_time_s, 0.5);
        assert_eq!(state, 1);
        Err("missing sample")
    };
    let proceed = |_| ControlFlow::Continue(());
    assert_eq!(
        run.advance(3, failing_step, proceed),
        Err(AdvanceError::Step("missing sample"))
    );
    assert_eq!(run.progress(), checkpoint);
    assert_eq!(*run.state(), 1);

    let increment = |interval: FixedStep, &state: &u32| {
        assert_eq!(interval.index, state);
        Ok::<_, Infallible>(state + 1)
    };
    let resumed = run.advance(3, increment, proceed).unwrap();
    let mut single_batch = FixedStepRun::new(0, 0.5, 3).unwrap();
    assert_eq!(
        resumed,
        single_batch.advance(3, increment, proceed).unwrap()
    );
    assert_eq!(run.state(), single_batch.state());
}

#[test]
fn schedule_rejects_bad_time_and_skips_callbacks_for_empty_batches() {
    for bad_step in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(
            FixedStepRun::new((), bad_step, 1).unwrap_err(),
            ScheduleError::InvalidStepLength
        );
    }
    assert_eq!(
        FixedStepRun::new((), f64::MAX, 2).unwrap_err(),
        ScheduleError::NonFiniteEndTime
    );

    let never_calculate = |_, _: &()| -> Result<(), Infallible> { panic!("unexpected step") };
    let never_observe = |_| panic!("unexpected progress callback");
    let mut empty = FixedStepRun::new((), 1.0, 0).unwrap();
    assert!(
        empty
            .advance(1, never_calculate, never_observe)
            .unwrap()
            .is_complete()
    );
    let mut pending = FixedStepRun::new((), 1.0, 1).unwrap();
    assert_eq!(
        pending.advance(0, never_calculate, never_observe).unwrap(),
        pending.progress()
    );
}

#[test]
fn pi_loop_matches_hand_calculated_sample_and_hold_trajectory() {
    let controller = PiController::new(0.5, 0.25, 0.125, 0.0..=1.0).unwrap();
    let mut run = FixedStepRun::new((0.0, 0.0), 1.0, 3).unwrap();
    // The analytic plant response over one second retains half the distance
    // from the current measurement to the held actuator command.
    let advance_loop = |step: FixedStep, &(measurement, integral): &(f64, f64)| {
        let sample = controller.step(integral, 0.5, measurement, step.step_s)?;
        Ok::<_, PiError>(((measurement + sample.output) / 2.0, sample.integral))
    };
    for expected in [(0.25, 0.125), (0.34375, 0.1875), (0.38671875, 0.2265625)] {
        run.advance(1, advance_loop, |_| ControlFlow::Continue(()))
            .unwrap();
        assert_eq!(*run.state(), expected);
    }
}

#[test]
fn pi_caps_integral_at_demand_limit_and_allows_unwinding() {
    let controller = PiController::new(0.5, 1.0, 0.25, 0.0..=1.0).unwrap();
    let upper = controller.step(0.0, 1.0, 0.0, 1.0).unwrap();
    assert_eq!(
        upper,
        PiStep {
            output: 1.0,
            integral: 0.25
        }
    );
    assert_eq!(
        controller.step(upper.integral, 1.0, 0.0, 1.0).unwrap(),
        upper
    );
    assert_eq!(
        controller.step(1.5, 0.0, 0.125, 1.0).unwrap(),
        PiStep {
            output: 1.0,
            integral: 1.375
        }
    );
    assert_eq!(
        controller.step(0.0, 0.0, 0.25, 1.0).unwrap(),
        PiStep {
            output: 0.0,
            integral: -0.125
        }
    );

    let reverse = PiController::new(-0.5, -0.25, 0.5, 0.25..=0.75).unwrap();
    assert_eq!(
        reverse.step(0.0, 0.25, 0.0, 2.0).unwrap(),
        PiStep {
            output: 0.25,
            integral: -0.125
        }
    );
}

#[test]
fn pi_rejects_invalid_settings_samples_and_overflow() {
    assert_eq!(
        PiController::new(-1.0, 1.0, 0.5, 0.0..=1.0).unwrap_err(),
        PiError::InvalidGains
    );
    assert_eq!(
        PiController::new(0.0, f64::INFINITY, 0.5, 0.0..=1.0).unwrap_err(),
        PiError::InvalidGains
    );
    assert_eq!(
        PiController::new(1.0, 0.0, 0.5, 0.5..=0.5).unwrap_err(),
        PiError::InvalidOutputLimits
    );
    assert_eq!(
        PiController::new(1.0, 0.0, 0.5, 0.0..=1.5).unwrap_err(),
        PiError::InvalidOutputLimits
    );
    assert_eq!(
        PiController::new(1.0, 0.0, f64::NAN, 0.0..=1.0).unwrap_err(),
        PiError::InvalidBias
    );

    let controller = PiController::new(1.0, 2.0, 0.5, 0.0..=1.0).unwrap();
    assert_eq!(
        controller.step(0.0, 1.0, 0.5, 0.0),
        Err(PiError::InvalidSample)
    );
    assert_eq!(
        controller.step(0.0, 1.0, f64::NAN, 1.0),
        Err(PiError::InvalidSample)
    );
    assert_eq!(
        controller.step(f64::INFINITY, 1.0, 0.5, 1.0),
        Err(PiError::InvalidSample)
    );
    assert_eq!(
        controller.step(0.0, f64::MAX, -f64::MAX, 1.0),
        Err(PiError::NonFiniteResult)
    );
    assert_eq!(
        controller.step(0.0, 1.0, 0.0, f64::MAX),
        Err(PiError::NonFiniteResult)
    );
}
