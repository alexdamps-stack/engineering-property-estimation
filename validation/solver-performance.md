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

## Property sweeps (#272)

Serial execution is the default. Set `THERMO_EVALUATION_THREADS=auto` before
launch to reserve one logical CPU when available, or choose a fixed limit
from 1 through 8 including the calling thread. Programmatic callers can
apply a limit to one synchronous sweep with
`thermo_types::parallel::with_threads`.

Phase-envelope samples, Gibbs-table qualification and nodes, and the desktop
Property analysis grid can evaluate independent samples concurrently. The
consumer keeps the original sample order and selects the first failure in
that order. Worker counters are merged through the serial stopping point.
Parallel wall time includes any speculative evaluations that finish beyond
that point.

### Flowsheet experiment

Every flowsheet took longer in the initial four-thread experiment. Jacobian
probes, TPD starts and ready-unit evaluation therefore run serially. The
release measurements below are from seven alternating batches on a shared
WSL2 Ryzen 7 PRO 4750U host with Rust 1.99.1. All numerical reports and work
counters matched in the experiment.

| Case | Serial median ms | Experimental four-thread median ms |
| --- | ---: | ---: |
| Recycle | 2.857 | 15.408 |
| Acyclic | 1.370 | 6.129 |
| A8 | 2.247 | 12.112 |
| Specified distillation, 6 trays | 9.366 | 56.579 |
| Rate-based absorber | 13.175 | 31.671 |
| Specified distillation, 100 trays | 2202.388 | 2965.914 |

The long column took 35% more wall time. The short flowsheets have many
small TPD and probe batches whose evaluations can cost less than thread
startup and ordered dispatch. For the #269 100-tray case, set
`MAX_COLUMN_STAGES` to 100 in a disposable benchmark build and select
`distillation-long`. The shipped stage limit is 24.

### Sweep benchmarks

Build the release example as shown above and use a CPU set with at least
four logical CPUs. Alternate `THERMO_EVALUATION_THREADS=1` and
`THERMO_EVALUATION_THREADS=4` after warmup. Use `report` and `performance`
to compare complete results and work counts.

- `property-grid` evaluates 41 TP samples of a 50:50 methane/propane
  mixture from 250 to 270 K at 3 MPa.
- `phase-envelope` evaluates 21 bubble-pressure samples of the same
  mixture from 250 to 290 K.

The initial WSL2 Property analysis measurement took 3.895 ms with one
thread and 3.359 ms with four threads, a 14% wall-time reduction.

The sweep-only implementation was remeasured in a Rust 1.99.1 release
build on a GitHub Ubuntu runner with four vCPUs on an AMD EPYC 9V74. Each
median uses seven alternating batches. Each batch starts with a warmup
and times 40 grids or four envelopes. Brackets give the minimum and
maximum batch averages.

| Sweep | Serial ms [min, max] | Four threads ms [min, max] | Median wall-time reduction |
| --- | ---: | ---: | ---: |
| Property analysis TP grid | 3.529 [3.516, 3.538] | 1.631 [1.553, 1.820] | 54% |
| Bubble-pressure envelope | 43.624 [43.506, 44.047] | 16.920 [16.865, 17.530] | 61% |

Both sweeps produced byte-identical reports and identical work counters.
The grid used 41 TP samples, 3,411 fugacity evaluations and 369 TPD trials.
The envelope used 47,803 fugacity evaluations and 2,152 TPD trials. All
six flowsheet cases matched the serial `main` build byte for byte and
agreed on work counters and unit execution counts with either sweep
setting. Recycle and acyclic progress visit counts also matched.
[Hosted release measurements](https://github.com/alexdamps-stack/engineering-property-estimation/actions/runs/48291538761/job/148259989042)
