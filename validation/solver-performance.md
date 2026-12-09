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
    taskset -c 4 "$bench" "$case" time 10
  done
done
```

`time` runs one warmup solve before each batch and prints seconds per solve.
It times the project solve through result conversion. `performance` prints
the engine's counters, total wall time, cumulative unit timings and
individual recycle pass timings. `report` emits the numerical project report
with a fixed solve timestamp for comparison between revisions.

## Work per solve

| Case | Unit executions | Recycle passes | TP / PH / PS requests | TP samples | Fugacity evaluations | TPD trials / iterations | Column Newton iterations / Jacobian builds |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Recycle | 146 | 34 | 43 / 34 / 0 | 349 | 33,203 | 2,715 / 29,717 | 0 / 0 |
| Acyclic | 16 | 0 | 11 / 1 / 0 | 20 | 1,476 | 148 / 1,354 | 0 / 0 |
| A8 | 8 | 0 | 3 / 2 / 0 | 20 | 2,337 | 203 / 1,863 | 0 / 0 |
| Specified distillation | 6 | 0 | 17 / 0 / 0 | 17 | 28,968 | 318 / 2,080 | 44 / 44 |
| Rate-based absorber | 5 | 0 | 10 / 1 / 0 | 22 | 7,654 | 220 / 1,070 | 7 / 7 |

## Release wall time

WSL2 Ubuntu, Rust 1.99.1, AMD Ryzen 7 PRO 4750U, logical CPU 4. Each
number is a median of seven batches of ten solves, in ms per solve. Ranges
show the minimum and maximum batch averages. The uninstrumented build uses
main at `a6a5aca3` with the same case inputs and benchmark driver. Each pair
ran in alternating build order. To build the uninstrumented driver, copy
`recycle_benchmark.rs` and `solver_cases/` to that revision and omit the
`performance` command, which uses the new report field.

| Case | Uninstrumented median [min, max] | Instrumented median [min, max] | Median paired change |
| --- | ---: | ---: | ---: |
| Recycle | 92.146 [86.882, 99.528] | 95.879 [93.280, 100.558] | +6.001 |
| Acyclic | 4.347 [4.037, 6.517] | 4.337 [4.199, 6.683] | +0.030 |
| A8 | 6.335 [6.135, 10.129] | 7.887 [6.063, 9.639] | −0.072 |
| Specified distillation | 95.550 [89.565, 106.062] | 94.371 [89.789, 99.920] | −2.885 |
| Rate-based absorber | 34.837 [26.961, 39.809] | 32.905 [28.535, 39.416] | −3.087 |

Other WSL workers shared the machine. All timing ranges overlap, and paired
differences include both positive and negative samples for every case.
The numerical project reports matched byte for byte for all five cases.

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

## Independent evaluations (#272)

Serial execution is the default. Set `THERMO_EVALUATION_THREADS=auto` before
launch to opt in with one logical CPU reserved when available. An integer
from 1 through 8 selects a fixed limit, including the calling thread.
Programmatic callers can use `thermo_types::parallel::with_threads` to apply
a limit to one synchronous calculation. Nested work within a parallel batch
runs serially. The startup option applies to both the solver and Property
analysis jobs and requires no project file setting.

Finite-difference probes, TPD starts, table and phase-envelope samples, and
Property analysis grids are consumed in their original order. TPD trials
retain the first duplicate checkpoint or the first proving trial in that
order. In a flowsheet pass, ready units of equal rank can evaluate together
using the same material, energy, specification and spreadsheet dependencies
as the serial order. Progress, linked writes and results are published in
that order. Module assembly callbacks still run on the solving thread.

Worker counters are merged for the evaluations the serial calculation would
have consumed, including failed probes used to select a fallback. The count
ends at the same first failure, duplicate, or proving trial. Parallel wall
time includes any speculative evaluations that finish past that point.

The table compares one and four evaluation threads in the same Rust 1.99.1
release binary on a shared WSL2 host with a Ryzen 7 PRO 4750U. Each median
uses seven alternating batches after warmup. A batch contains eight solves
or grids, except for the recycle and 100-tray cases, which use two solves.
The intervals give the minimum and maximum batch averages in milliseconds.

| Case | Serial ms [min, max] | Four threads ms [min, max] |
| --- | ---: | ---: |
| Recycle | 2.857 [2.821, 3.000] | 15.408 [14.041, 16.598] |
| Acyclic | 1.370 [1.322, 1.485] | 6.129 [6.077, 6.547] |
| A8 | 2.247 [2.176, 2.358] | 12.112 [11.912, 12.503] |
| Specified distillation, 6 trays | 9.366 [9.148, 9.802] | 56.579 [54.920, 96.443] |
| Rate-based absorber | 13.175 [13.029, 13.707] | 31.671 [31.230, 32.971] |
| Specified distillation, 100 trays | 2202.388 [2169.392, 2277.762] | 2965.914 [2818.202, 3170.465] |
| Property analysis TP grid, 41 samples | 3.895 [3.795, 3.988] | 3.359 [3.104, 3.469] |

The Property analysis TP kernel took 14% less time with four threads.
All six flowsheets took longer, including the 100-tray solve at 35% more
wall time. The short flowsheets have many small TPD and probe batches, for
which thread startup and ordered dispatch can exceed the cost of the
evaluations.

Serial and parallel reports matched byte for byte and work counters matched
in every case. The counts below are identical for both modes.

| Case | Unit executions / recycle passes | TP / PH / PS requests | TP samples | Fugacity evaluations | Flash Newton iterations | TPD trials / iterations | Column Newton iterations / Jacobian builds |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Recycle | 26 / 4 | 13 / 5 / 0 | 27 | 1188 | 0 | 189 / 1134 | 0 / 0 |
| Acyclic | 16 / 0 | 11 / 1 / 0 | 12 | 528 | 0 | 84 / 504 | 0 / 0 |
| A8 | 8 / 0 | 3 / 2 / 0 | 19 | 1111 | 11 | 136 / 857 | 0 / 0 |
| Specified distillation, 6 trays | 6 / 0 | 17 / 0 / 0 | 17 | 8883 | 15 | 318 / 1867 | 16 / 7 |
| Rate-based absorber | 5 / 0 | 10 / 1 / 0 | 14 | 4706 | 9 | 134 / 646 | 11 / 5 |
| Specified distillation, 100 trays | 6 / 0 | 205 / 0 / 0 | 205 | 207868 | 196 | 1927 / 11286 | 161 / 132 |
| Property analysis TP grid | 0 / 0 | 41 / 0 / 0 | 41 | 3411 | 123 | 369 / 2331 | 0 / 0 |

Run the release benchmark on a CPU set with at least four logical CPUs.
Use `THERMO_EVALUATION_THREADS=1` and `THERMO_EVALUATION_THREADS=4` in
alternating order. Run `report` and
`performance` in each mode to compare the report and counters. The
`property-grid` case uses 41 TP samples of a 50:50 methane/propane mixture
from 250 to 270 K at 3 MPa. For the #269 100-tray study, set
`MAX_COLUMN_STAGES` to 100 in a disposable benchmark build and select
`distillation-long`. The shipped stage limit stays at 24.
