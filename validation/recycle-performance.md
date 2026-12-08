# Recycle pass reuse and final stream transport

The [solver baseline for #251](solver-performance.md) reuses both cases
below and adds the A8 thermal train and two standalone columns. It records
the work exposed by `Calculation::performance`.

The comparison uses baseline `8082643782fc75181c6ba2d5c7946fd17c8d7c16` and the
`flowsheet-project` example `recycle_benchmark`. The benchmark uses
the PR-BM A10 mixer/heater/50% splitter loop. Four heaters condition the
fresh feed and three heaters process a separate feed. The acyclic control sends
the tear outlet to a product and connects a zero-flow feed to the vacated mixer
inlet. Both cases use the default solve settings.
[#255](https://github.com/alexdamps-stack/engineering-property-estimation/issues/255)
[#256](https://github.com/alexdamps-stack/engineering-property-estimation/issues/256)

## Dependency and result audit

- Each physical tear inlet reads the prior guess. The current computed tear
  outlet is available to Set and spreadsheet bindings through the producer
  edges in the validated link plan. Every tear inlet seeds the reachability
  search. Every other material and energy connection is followed, including
  all ports of virtual blocks and multi-sided equipment. An unselected
  Virtual Stream inlet can still affect material exchange and balance.
- Logical edges cover the Set stream or unit-duty source, transitive
  spreadsheet formula sources, and the Set or Calculator write target.
  Spreadsheet energy bindings use the determining end of the energy stream.
  Spreadsheet specification cells read the saved inputs. Missing or invalid
  bindings keep their normal validation and error paths. A link plan with
  diagnostics disables reuse.
- All units run on the first pass. Later passes move invariant material
  outlets and full unit reports into the new pass in their original order.
  Energy ports replay the previously calculated port values so a calculated
  source still leaves its write to the connected receiver. Specification
  writes repeat in order, preserving validation and the final linked
  specifications even when several fields of one unit have separate writers.
  Progress callbacks still visit reused units and can cancel the solve.
- Every Adjust and Balance solve trial owns a fresh cache. Seed passes are
  independent. Final connected-stream closure, balance audits and report
  cells use the current pass before the public solve returns a report.
- Stream annotation fields are read by result conversion and presentation.
  Unit balances, tear mismatch, Set and spreadsheet values, and outer trial
  measurements use equilibrium and extensive values. Rate-based packing
  obtains phase transport on demand through `CalcContext::transport`.
  Transport annotation runs on the accepted report, including each state at
  zero flow and each present phase. It uses the producing unit's package
  region, so a cutter outlet uses its destination package. Error and
  cancellation paths return before report-side annotation.

## Reproduce

Use the existing target on WSL with the shared benchmark lock. From the
candidate checkout, set `BASELINE_SRC` to an extracted `git archive` of the
baseline commit with the candidate's `recycle_benchmark.rs` copied into
`crates/flowsheet-project/examples/`.

```bash
export CARGO_TARGET_DIR=/home/alexander_damps/targets/a17-easy-performance
export CARGO_BUILD_JOBS=4
df -h / /mnt/c
(
  flock 9
  set -e
  target="$CARGO_TARGET_DIR"
  baseline="$target/recycle-255-256-baseline"
  candidate="$target/recycle-255-256-candidate"
  example=crates/flowsheet-project/examples/recycle_benchmark.rs
  # Update source mtimes on each checkout so the shared Cargo target
  # rechecks worktree-local sources even when package fingerprints match.
  for tree in "$BASELINE_SRC" "$PWD"; do
    (
      cd "$tree"
      touch crates/{thermo-types,thermo-data,thermo-models,thermo-solvers,property-packages,flowsheet-core,flowsheet-project}/src/lib.rs "$example"
      cargo build --locked --release -p flowsheet-project --example recycle_benchmark
    )
    if [[ $tree == "$BASELINE_SRC" ]]; then out=$baseline; else out=$candidate; fi
    cp "$target/release/examples/recycle_benchmark" "$out"
    for kind in recycle acyclic; do
      "$out" "$kind" work
      "$out" "$kind" report > "$out-$kind.json"
    done
  done
  for kind in recycle acyclic; do
    cmp "$baseline-$kind.json" "$candidate-$kind.json"
    runs=20
    if [[ $kind == acyclic ]]; then runs=150; fi
    for sample in {1..7}; do
      if (( sample % 2 )); then order=("$baseline" "$candidate"); else order=("$candidate" "$baseline"); fi
      for binary in "${order[@]}"; do
        printf '%s %s %s ' "$kind" "$sample" "${binary##*/}"
        taskset -c 4 "$binary" "$kind" time "$runs"
      done
    done
  done
) 9>/tmp/a17-easy-performance-benchmark.lock
```

`work` counts public TP, PH and phase transport requests and progress
visits. The recycle case has 14 process units, of which four are downstream
of the tear. Unit executions are calculated from the pass count and these
dependencies. Progress retains the same count in both binaries, including one
tear initialization callback. `time` prepares the package and warms up once
per batch before measuring complete `solve_project` calls, including result
conversion. It excludes JSON serialization.

## Results

The full project reports matched byte for byte with the solve timestamp fixed
at zero. The recycle converged in 34 passes with a maximum scaled tear
residual of `5.820766091685555e-11`. Its worst scaled component residual
was `2.5611370802671e-11` and its worst absolute scaled energy residual
was `2.9587442064523e-13`. The acyclic control had zero component residual
and a worst absolute scaled energy residual of `2.38298889268056e-12`.

| Case | Work per solve | Baseline | Candidate |
| --- | --- | ---: | ---: |
| Recycle | Unit executions | 476 | 146 |
| Recycle | TP / PH requests | 340 / 34 | 43 / 34 |
| Recycle | Phase transport requests | 442 | 13 |
| Acyclic | Unit executions | 16 | 16 |
| Acyclic | TP / PH requests | 11 / 1 | 11 / 1 |
| Acyclic | Phase transport requests | 14 | 14 |

Release timing on WSL with Rust 1.99.1 and logical CPU 4 of an AMD Ryzen 7
PRO 4750U, in milliseconds per solve. Ranges span the seven batch averages.

| Case | Baseline median [min, max] | Candidate median [min, max] |
| --- | ---: | ---: |
| Recycle | 193.805 [180.557, 206.304] | 163.150 [146.517, 174.277] |
| Acyclic | 6.640 [5.827, 7.589] | 7.472 [5.874, 7.941] |

The acyclic batches show overlapping ranges and a median paired increase of
0.352 ms. These measurements establish the observed timing cost for this
run. A longer repeat stayed queued behind the other worker's cubic benchmark
and Julia reference check and was withdrawn.

## Checks

The selected Rust checks passed 250 tests, including the independent package
references, interacting recycles, linked initialization, Adjust and Balance
trials, and rate-based transport. Formatting and Clippy passed.

```bash
cargo fmt -p flowsheet-core -p flowsheet-project -- --check
cargo test --locked -p flowsheet-core -p flowsheet-project \
  --lib --test engine --test recycle --test energy --test adjust \
  --test balance_audit --test balance_solve --test set_links --test spreadsheet \
  --test user_unit --test logical_streams --test stream_cutter --test transport \
  --test rate_based_absorber --test package_references
cargo clippy --locked -p flowsheet-core -p flowsheet-project --all-targets -- -D warnings
```
