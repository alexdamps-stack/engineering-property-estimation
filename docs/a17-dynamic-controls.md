# Dynamic control study for A17

`flowsheet_core::dynamics` provides fixed-step execution for caller-supplied
models and a sampled proportional-integral (PI) controller. The desktop PI
inventory study uses both to run an isolated single-component material balance.
[Issue #217](https://github.com/alexdamps-stack/engineering-property-estimation/issues/217)

## Run and save the study

Open a project or the [demonstration example](../examples/demonstration.flowsheet.json).
Choose **Tools → PI inventory study…**, then **Add PI inventory example**.
**Step once** commits one sample.
**Run study** advances in batches of up to four steps. **Pause study** or closing
the study window stops advancement at a committed boundary. The table shows
time, inventory and the percentage of full inlet flow held over the interval
ending at that time. Changing the setpoint or choosing **Reset study** starts
the trajectory again at time zero.

The study shares the flowsheet's undo history. Adding the study, changing its
setpoint, resetting it, and stepping once are separate edits. Each uninterrupted
**Run study** is one edit across all its batches. Pausing, closing the window,
finishing the run, or making another project edit ends that entry. Undo and redo
restore the recorded checkpoint with the study paused. Select **Run study** to
resume from that point.

Save the project normally to keep the study configuration and the committed
step count. Reopen the study window after loading the project to view the
reconstructed trajectory and resume from that step. The optional format-4
`inventory_control` record uses the model identifier `inventory_pi_v1`. The
loader validates the configuration and replays at most 1,000 steps to the
saved boundary. The record stores the definition and integer cursor for
replay, which can differ at rounding level across platforms. Project files
without a study load with the study dialog empty. Files carrying the new
record require a build with PI study support.

F5 and auto-solve use the existing steady-state calculation. The study reads
and writes its own state and cursor. Changes to the study leave steady-state
result fingerprints current.

## Existing execution seams

| Seam | Current behavior and relevance |
|---|---|
| `Flowsheet::solve_with_progress` and `solve_network_with_progress` | Calculate an operating point in deterministic dependency order. Network passes iterate material tears toward the same operating point. `SolveProgress` reports units and recycle passes, and cancellation returns no calculation. These entry points can supply a future initialization solve. |
| `Set`, `Spreadsheet` and `Balance` | `Set` validates a typed scalar link and adds same-pass dependencies. Spreadsheet cells read results after the solve. Balance audits reconcile solved flows. These are useful precedents for signal typing, readout and accounting. |
| Tank and batch reactor | The tank solves with zero accumulation. The batch unit integrates its local reaction state over the specified reaction time inside a single unit calculation, then returns an ordinary steady-state outlet. The reactor integrator is local to that unit calculation. |
| Project and desktop | `solve_project` calls the steady-state network solver. `SolveJob` publishes its progress and result in the background. Version 4 stores an empty control-block specification. Its placeholder has no ports and steady-state preflight rejects it as drawn only. |

## Fixed-step contract

- `FixedStepRun::new` takes an initial model state at `t = 0`, a finite
  `dt > 0` in seconds and a `u32` step count `N`. It requires `N * dt` to be
  finite. Boundaries use `t[k] = k * dt` in floating point, with no repeated
  addition or shortened last step. The model receives the nominal `dt` and the
  interval endpoints. A zero-step run is already complete at `t = 0`.
- `advance` takes a step budget. Each interval begins with the progress callback,
  which sees the committed count, total and time. On continue, the step callback
  receives the interval and a shared reference to the committed state. Callers
  put plant state, controller state and any mutable input cursor in that state.
  A model samples inputs at `t[k]`, holds the computed commands over the
  interval, and returns the candidate state at `t[k+1]`.
- Only a successful step commits its candidate and advances time. Cancellation
  is cooperative at the next step boundary. A model failure returns its error
  and retains the last committed state and progress, including previous steps
  from the same call. A retry sees the same index and committed inputs. Models
  must avoid mutating shared data or using side effects in the step callback for
  that guarantee to cover their state. The runner does not bound the work
  performed inside a callback.
- `state()` and `progress()` expose the in-memory checkpoint. `advance` returns
  the final committed progress on success, and calls neither callback for zero
  budget or a completed run. The runner holds only the latest state. Identical
  initial state, inputs and model arithmetic give the same steps regardless of
  how the budget is partitioned across calls.

## Sampled PI domain

Setpoint and measurement are finite scalars on the same normalized,
dimensionless scale. Their normalization is supplied by the model. `Kp` is
dimensionless and `Ki` is in `s⁻¹`. Positive gains increase the demand for a
positive error (`e = setpoint - measurement`). Negative gains reverse that
action. Two nonzero gains must have the same sign. Bias `b`, limits `L < H`
and command `u` are actuator fractions with `0 ≤ L ≤ b ≤ H ≤ 1`. The caller
supplies the finite initial integral contribution `I`, typically zero.

For one sample, let `v = b + Kp * e + I` and `dI = Ki * e * dt`. Limit `dI`
to `[min(0, L - v), max(0, H - v)]` before adding it to `I`. This prevents
further integration toward a saturated limit while permitting recovery. The
held command is `clamp(b + Kp * e + I_next, L, H)`. Nonfinite inputs and
arithmetic overflow return errors. The caller chooses the step size for its
plant and tuning.

The unit tests use the closed-form response of a first-order plant with
time constant `1 / ln(2)` seconds, so the measurement after one second is
`(measurement + command) / 2`. With `Kp = 0.5`, `Ki = 0.25 s⁻¹`, bias `0.125`,
setpoint `0.5`, and initially zero measurement and integral, the first three
samples give the following values.

| Interval (s) | Held command | End measurement | End integral |
|---|---:|---:|---:|
| 0–1 | 0.5 | 0.25 | 0.125 |
| 1–2 | 0.4375 | 0.34375 | 0.1875 |
| 2–3 | 0.4296875 | 0.38671875 | 0.2265625 |

## Inventory model and reference cases

The fixed signal bindings carry `InventoryMol` for the measurement and setpoint
and `InletCommand` for the bounded actuator fraction. A configured full-scale
inventory `N_scale` in mol defines normalization. The initial inventory and
setpoint must be between zero and `N_scale`. The controller starts with zero
integral. With residence time `τ > 0` seconds, the inlet is `u * N_scale / τ`
and the linear drain is `N / τ`, both in mol/s. The local material balance is
`dN/dt = (u * N_scale - N) / τ`. The model assumes constant temperature and
one well-mixed inventory.

Solving that balance with `u` held constant over a step gives
`N_next = N_scale * u + (N - N_scale * u) * exp(-dt / τ)`. The default study
uses `N_scale = 100 mol`, `τ = 1 / ln(2) s`, `dt = 1 s` and a `50 mol`
setpoint. Its first three calculated inventories are the fraction-scale
reference values above multiplied by `100 mol`, yielding `25`, `34.375`
and `38.671875 mol`. The held inlet fractions are `0.5`, `0.4375` and
`0.4296875`. For a second case with `80 mol` initially, zero setpoint and
zero actuator bias, the controller saturates at zero with zero integral.
The unforced balance then gives `80 * 2^(-t)` mol, or `40`, `20` and `10 mol`
at the end of the first three steps.

## Prerequisites for flowsheet integration

1. Define project-wide references for measurements, setpoints and actuator
   writes, including units, normalization and direction. Keep signal routing
   distinct from material flow and energy duty. Validate actuator bounds,
   missing inputs and competing writers, including conflicts with `Set`.
   Define sample and hold ordering for multiple blocks and reject instantaneous
   feedback cycles unless an algebraic solver closes them.
2. Define dynamic state per supported unit and an initialization procedure from
   specified or steady-state conditions. Transient equipment needs component
   inventories (mol), energy inventory (J), flow and pressure closure, and
   accumulation-aware mass and energy residuals. Validate phase, inventory and
   actuator feasibility at initialization and after each accepted step.
3. Define versioned specifications, initialization, checkpoints and result
   provenance for dynamic flowsheets with stream and package dependencies.
   Resolve graph-wide signals and multi-unit failure attribution before
   wiring palette controls into a dynamic run. The legacy Control block stays
   drawn only. The isolated inventory study uses the Flowsheet menu.

| Block | Additional work before enabling it |
|---|---|
| PID | Define derivative-on-measurement convention, filter and initial derivative state. Specify manual/automatic tracking, bumpless transfer, and response to actuator rate and range limits. Validate reference step and disturbance responses across saturation and mode transitions. |
| Ratio | Define leader and follower, mass versus molar or volumetric basis, and feasible setpoint bounds. Specify behavior near zero reference flow, for reversed flow, and when the follower actuator saturates. |
| Surge controller | Qualify the compressor map and surge line in a documented corrected flow, head and speed basis. Define operating margin and map domain, recycle-valve response and compressible inventory dynamics. Validate excursions, out-of-map handling, and recycle response against reference cases. |
| Transfer function | Start with a documented first-order response under held input, including gain units, a positive time constant and an initial state. Specify discretization, direct feedthrough, and delay history before supporting broader forms. Verify step responses and repeatability at restart. |
