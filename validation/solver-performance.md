# Flowsheet solver performance baseline (#251)

The release benchmark covers the following fixed cases.

| Case | Inputs |
| --- | --- |
| `recycle` | PR-BM A10 mixer, heater and 50% splitter loop with the feed and side heaters from the [recycle comparison](recycle-performance.md). |
| `acyclic` | The control from the same comparison, with the torn outlet routed to a product and a zero-flow feed at the mixer inlet. |
| `a8` | PR-BM A8 natural-gas process. Its outlet-temperature cooler and isenthalpic valve exercise the same TP and PH operations as a heater/valve train. The cooler changes the direction of heat duty and takes the mixture into a two-phase region before throttling. |
| `distillation` | PR-BM ethane/propane column at 2 MPa with six trays, a total condenser, 95 mol% ethane in the distillate and a boilup ratio of 2.0. Inputs follow `purity-boilup-PR-BM` in [the column reference](columns/specs-v1.json). |
| `rate-based` | PR nitrogen/CO₂ gas washed with water at 300 kPa, in a 2 m packed bed with four segments and 50 mm metal Pall rings. Inputs follow the [rate-based limiting behavior test](../crates/flowsheet-project/tests/rate_based_absorber.rs). |

## Reproduce in WSL

Build with the pinned Rust toolchain from the repository root.

```bash
cargo build --locked --release -p flowsheet-project --example recycle_benchmark
bench="${CARGO_TARGET_DIR:-target}/release/examples/recycle_benchmark"
for case in recycle acyclic a8 distillation rate-based; do
  "$bench" "$case" performance
  for sample in {1..7}; do
    "$bench" "$case" time 10
  done
done
```

`time` runs one warmup solve before each batch and prints seconds per solve.
It times the project solve through result conversion. `performance` prints
the engine's counters, total wall time, cumulative unit timings and
individual recycle pass timings. `report` emits the numerical project report
with a fixed solve timestamp for comparison between revisions.

## Counter definitions

- `Calculation::performance.work` covers the full solve, including exploratory
  Adjust and Balance trials. Recycle passes count convergence-loop executions
  across those trials. The timings count actual unit executions, including
  tear-seeding passes, and record no execution for a reused unit result.
- `tp_requests`, `ph_requests` and `ps_requests` count calls to the built-in
  flash operations. `tp_samples` counts actual fixed-T/P flash evaluations,
  including endpoints, fallbacks and acceptance reflashes inside PH and PS.
  The single-phase caloric branches count their fixed-T/P state samples.
  Saturation searches and pure-fluid lever rules have their own algorithms.
- `fugacity_evaluations` counts nonideal coefficient vectors. A cubic
  minimum-Gibbs calculation counts each root evaluated, and NRTL counts
  each liquid activity-coefficient vector. Ideal-gas coefficients are
  constant. `tpd_trials` and `tpd_iterations` count starts and iterations,
  including attempted work in a failed trial if the parent solve recovers.
- `column_newton_iterations` counts attempted iterations in the profile,
  rate-based and outer specification solves. `column_jacobian_builds`
  counts actual builds, including rebuilds.

For a standalone synchronous model or flash benchmark, wrap the call in
`thermo_types::performance::measure_work` to get its result and counters.
The scope is thread-local and a nested scope has its own counters. The
flowsheet diagnostics live in memory outside the saved project result.
