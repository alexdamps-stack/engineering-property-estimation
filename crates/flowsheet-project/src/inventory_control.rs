//! A versioned, isolated PI study of an isothermal single-component inventory.

use std::ops::ControlFlow;

use flowsheet_core::dynamics::{AdvanceError, FixedStepRun, PiController, PiError, RunProgress};
use serde::{Deserialize, Serialize};

/// Bounds trajectory storage, checkpoint replay and desktop work per study.
pub const MAX_INVENTORY_CONTROL_STEPS: u32 = 1_000;

/// Inventory measurement or setpoint in mol.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct InventoryMol(f64);

impl InventoryMol {
    pub fn new(mol: f64) -> Result<Self, &'static str> {
        if mol.is_finite() && mol >= 0.0 {
            Ok(Self(mol))
        } else {
            Err("Inventory must be finite and nonnegative in mol.")
        }
    }

    pub fn mol(self) -> f64 {
        self.0
    }
}

/// The controller output to the inlet actuator, as a fraction of full flow.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InletCommand(f64);

impl InletCommand {
    pub fn fraction(self) -> f64 {
        self.0
    }
}

/// PI inputs and model parameters. The normalized plant gain is one.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InventoryPiSpec {
    pub step_s: f64,
    pub steps: u32,
    pub residence_time_s: f64,
    pub full_scale_inventory_mol: InventoryMol,
    pub initial_inventory_mol: InventoryMol,
    pub setpoint_mol: InventoryMol,
    pub proportional_gain: f64,
    pub integral_gain_per_s: f64,
    pub bias: f64,
    pub minimum_output: f64,
    pub maximum_output: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum InventoryModel {
    InventoryPiV1,
}

/// Saved configuration and committed step count for the versioned model.
/// Resume reconstructs the state and history by deterministic replay.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InventoryControlStudy {
    model: InventoryModel,
    spec: InventoryPiSpec,
    completed_steps: u32,
}

impl InventoryControlStudy {
    pub fn new(spec: InventoryPiSpec) -> Result<Self, String> {
        let study = Self {
            model: InventoryModel::InventoryPiV1,
            spec,
            completed_steps: 0,
        };
        study.initial_run()?;
        Ok(study)
    }

    /// One-second samples from a plant whose unforced inventory halves in one second.
    pub fn example() -> Self {
        Self {
            model: InventoryModel::InventoryPiV1,
            spec: InventoryPiSpec {
                step_s: 1.0,
                steps: 20,
                residence_time_s: 1.0 / std::f64::consts::LN_2,
                full_scale_inventory_mol: InventoryMol(100.0),
                initial_inventory_mol: InventoryMol(0.0),
                setpoint_mol: InventoryMol(50.0),
                proportional_gain: 0.5,
                integral_gain_per_s: 0.25,
                bias: 0.125,
                minimum_output: 0.0,
                maximum_output: 1.0,
            },
            completed_steps: 0,
        }
    }

    pub fn spec(self) -> InventoryPiSpec {
        self.spec
    }

    pub fn completed_steps(self) -> u32 {
        self.completed_steps
    }

    /// Returns the same configuration at the initial time.
    pub fn reset(self) -> Self {
        Self {
            completed_steps: 0,
            ..self
        }
    }

    pub fn resume(self) -> Result<InventoryControlRun, String> {
        let mut run = self.initial_run()?;
        run.advance(self.completed_steps, |_| ControlFlow::Continue(()))
            .map_err(|e| e.to_string())?;
        Ok(run)
    }

    fn initial_run(self) -> Result<InventoryControlRun, String> {
        let InventoryModel::InventoryPiV1 = self.model;
        let spec = self.spec;
        if !(1..=MAX_INVENTORY_CONTROL_STEPS).contains(&spec.steps) {
            return Err(format!(
                "Set the number of steps between 1 and {MAX_INVENTORY_CONTROL_STEPS}."
            ));
        }
        if self.completed_steps > spec.steps {
            return Err("The committed step count exceeds the run length.".into());
        }
        let scale = spec.full_scale_inventory_mol.mol();
        let full_flow = scale / spec.residence_time_s;
        if !(scale.is_finite()
            && scale > 0.0
            && spec.residence_time_s.is_finite()
            && spec.residence_time_s > 0.0
            && full_flow.is_finite()
            && full_flow > 0.0)
        {
            return Err("Full-scale inventory, residence time and resulting inlet flow must be positive and finite.".into());
        }
        if !(0.0..=scale).contains(&spec.initial_inventory_mol.mol())
            || !(0.0..=scale).contains(&spec.setpoint_mol.mol())
        {
            return Err(
                "Initial inventory and setpoint must be within the full-scale inventory range."
                    .into(),
            );
        }
        let controller = PiController::new(
            spec.proportional_gain,
            spec.integral_gain_per_s,
            spec.bias,
            spec.minimum_output..=spec.maximum_output,
        )
        .map_err(|e| e.to_string())?;
        let initial = InventorySample {
            time_s: 0.0,
            inventory: spec.initial_inventory_mol,
            inlet_command: None,
            integral: 0.0,
        };
        let scheduler =
            FixedStepRun::new(initial, spec.step_s, spec.steps).map_err(|e| e.to_string())?;
        let response_fraction = -(-spec.step_s / spec.residence_time_s).exp_m1();
        Ok(InventoryControlRun {
            study: self.reset(),
            scheduler,
            controller,
            response_fraction,
            history: vec![initial],
        })
    }
}

/// State at one committed time boundary.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InventorySample {
    pub time_s: f64,
    pub inventory: InventoryMol,
    /// The command held over the interval ending at `time_s`, absent at zero.
    pub inlet_command: Option<InletCommand>,
    /// Integral contribution in actuator fraction units.
    pub integral: f64,
}

/// Runtime state owned by a single study, including committed trajectory samples.
pub struct InventoryControlRun {
    study: InventoryControlStudy,
    scheduler: FixedStepRun<InventorySample>,
    controller: PiController,
    response_fraction: f64,
    history: Vec<InventorySample>,
}

impl InventoryControlRun {
    pub fn progress(&self) -> RunProgress {
        self.scheduler.progress()
    }

    pub fn history(&self) -> &[InventorySample] {
        &self.history
    }

    pub fn checkpoint(&self) -> InventoryControlStudy {
        InventoryControlStudy {
            completed_steps: self.progress().completed_steps,
            ..self.study
        }
    }

    /// Advance up to `budget` steps. The checkpoint and history only include
    /// successful intervals, even when a later interval fails or is cancelled.
    pub fn advance(
        &mut self,
        budget: u32,
        mut before_step: impl FnMut(RunProgress) -> ControlFlow<()>,
    ) -> Result<RunProgress, AdvanceError<PiError>> {
        let progress = self.progress();
        let spec = self.study.spec;
        let scale = spec.full_scale_inventory_mol.mol();
        let setpoint = spec.setpoint_mol.mol() / scale;
        let controller = &self.controller;
        let response_fraction = self.response_fraction;
        for _ in 0..budget.min(progress.total_steps - progress.completed_steps) {
            self.scheduler.advance(
                1,
                |step, state| {
                    let measurement = state.inventory.mol() / scale;
                    let sample =
                        controller.step(state.integral, setpoint, measurement, step.step_s)?;
                    let command = InletCommand(sample.output);
                    // Exact held-input response as a convex combination, clipped
                    // to the physical range for rounding at the endpoints.
                    let normalized = (command.fraction() - measurement)
                        .mul_add(response_fraction, measurement)
                        .clamp(0.0, 1.0);
                    Ok::<_, PiError>(InventorySample {
                        time_s: step.end_time_s,
                        inventory: InventoryMol(scale * normalized),
                        inlet_command: Some(command),
                        integral: sample.integral,
                    })
                },
                &mut before_step,
            )?;
            self.history.push(*self.scheduler.state());
        }
        Ok(self.progress())
    }
}
