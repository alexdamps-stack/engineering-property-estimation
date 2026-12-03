# Cubic PH and PS temperature solves (#252)

The cubic two-phase PH and PS solvers use Illinois interpolation with the
retained-endpoint weighting used by gamma–phi PH. They bisect when the proposal
falls outside the open bracket or the bracket has failed to halve at the
periodic progress check. The sampled caloric residual still determines
convergence. A PH sample that needs VLLE can bound the search. If that sample
satisfies the target, the additional-phase error directs callers to VLLE PH.
Pure fluids at coexistence use the saturation temperature and lever rule.

## Reproduce the comparison

The [benchmark](../crates/thermo-solvers/examples/cubic_caloric_benchmark.rs)
uses the same exact composition, interaction matrix, pressure, and enthalpy
and entropy targets from `validation/rotating/ps-v1.json` in both builds.
Before timing, each result is checked against the fixture's existing budgets
for temperature, enthalpy, entropy, phase fractions and compositions. The
phase count and the solver's default `1e-10` scaled residual criterion are
also checked. For these ordinary PH and PS results, the TP sample count is
two endpoint flashes plus one TP flash per reported outer iteration.

Build in WSL from the repository root with the pinned Rust 1.99.1 toolchain.
Use the benchmark source from this change for both builds. For the baseline,
copy just that example file into a checkout of
`8082643782fc75181c6ba2d5c7946fd17c8d7c16`. Confirm free space on Windows C:
and WSL before building. Run the following in the baseline checkout with
`label=8082643`, then in the candidate checkout with `label=candidate`.

```sh
df -h / /mnt/c
export CARGO_TARGET_DIR=/home/alexander_damps/targets/a17-easy-performance
export CARGO_BUILD_JOBS=4
label=8082643
(
    set -eo pipefail
    flock 9
    # Refresh the solver inputs after acquiring the shared-target lock.
    touch crates/thermo-solvers/src/ph.rs crates/thermo-solvers/src/ps.rs
    cargo build -vv --locked -p thermo-solvers --release --example cubic_caloric_benchmark
    cp "$CARGO_TARGET_DIR/release/examples/cubic_caloric_benchmark" \
       "$CARGO_TARGET_DIR/cubic-caloric-$label"
    taskset -c 4 "$CARGO_TARGET_DIR/cubic-caloric-$label" |
        tee "$CARGO_TARGET_DIR/cubic-caloric-$label.log"
) 9>/tmp/a17-easy-performance-benchmark.lock
```

The release harness warms up each operation and reports the median and range
of seven samples of 2,000 calls. Model setup and fixture comparisons are
outside the timed section. The host is an AMD Ryzen 7 PRO 4750U running WSL2.
Check the verbose build log for a `thermo_solvers` library compilation.
Two checkouts shared the Cargo target, and a first candidate attempt reused
the other checkout's library. Refreshing the solver source timestamps
under the lock made Cargo rebuild the library from the candidate checkout.

## Release results

| A14 fixture and flash | TP samples, baseline → candidate | Baseline µs/call, median [min, max] | Candidate µs/call, median [min, max] | Baseline time / candidate time |
|---|---:|---:|---:|---:|
| PR-BM binary vapor, PH | 38 → 9 | 1604.205 [1579.655, 1629.549] | 706.912 [645.730, 786.249] | 2.27× |
| PR-BM binary vapor, PS | 36 → 10 | 1515.583 [1512.763, 1610.336] | 702.345 [622.601, 730.165] | 2.16× |
| PR binary liquid, PH | 5 → 12 | 143.043 [138.775, 159.058] | 571.863 [509.008, 626.520] | 0.25× |
| PR binary liquid, PS | 5 → 7 | 142.574 [140.648, 145.997] | 311.576 [303.120, 359.062] | 0.46× |
| PR-BM natural gas split, PH | 36 → 10 | 12035.668 [11923.982, 16165.556] | 5641.309 [4534.826, 7379.846] | 2.13× |
| PR-BM natural gas split, PS | 36 → 9 | 12102.543 [11971.308, 17343.037] | 2848.100 [2703.937, 3060.949] | 4.25× |
| PR narrow-boiling split, PH | 46 → 17 | 3940.993 [3888.887, 4115.893] | 1505.803 [1362.190, 1577.700] | 2.62× |
| PR narrow-boiling split, PS | 46 → 23 | 4089.793 [3985.700, 4166.038] | 1456.911 [1276.881, 1541.350] | 2.81× |

Both builds satisfied the reference comparisons for all eight rows. The
250 K liquid target coincides with the baseline's third bisection point, so
the candidate took more samples and more time on that case. Unrelated WSL
jobs were active during parts of the timing runs. The table includes the
full sample ranges.

## Verification

`cargo test --locked -p thermo-solvers --lib --test ph --test ps --test vlle`
passed all 40 tests. These cover the #243 nitrogen/methanol/water bracket
with a three-phase cold endpoint, the #240 propane-rich invariant
temperature, the #274 bubble and dew boundary, pure coexistence, and
the independent A5 PH and A14 PS comparisons. The added tests cover a
stalled bracket and its floating-point limit, regular PS endpoints, and PS
propagation of an inner stability configuration error.

The full `julia --project=validation/julia validation/julia/check.jl` command
passed with Julia 1.11.7. All six regenerated fixture sets matched their
committed references within the existing budgets. Across the 28 live cubic
PH comparisons, the maximum absolute deviations were 4.11e-10 K in
temperature, 2.81e-12 in phase fraction and 8.86e-9 J/mol in enthalpy. The
standard suite reported one ignored DECHEMA model-to-experiment comparison,
as configured in `vlle_clapeyron.rs`.

The standalone #243 check confirmed three phases at 200 K and two at
300 K for both PR and PR-BM. The standalone #240 check reproduced the
329.801879107 K propane/water invariant at 20 bar for PR.

```sh
julia --project=validation/julia validation/julia/check_ph_nitrogen_methanol_water.jl
julia --project=validation/julia validation/julia/check_vlle_propane_rich.jl
```

The rotating-equipment reference tests, cancellation regression, formatting
check and focused Clippy check also passed.

```sh
cargo test --locked -p flowsheet-core --test rotating
cargo test --locked -p flowsheet-core --test engine progress_reports_every_unit_in_order_and_cancellation_returns_nothing
cargo fmt -p thermo-solvers -- --check
cargo clippy --locked -p thermo-solvers --lib --test ph --test ps --test vlle \
    --example cubic_caloric_benchmark -- -D warnings
```

The locked candidate run started with 93 GiB free on Windows C: and 881 GiB
free on the WSL filesystem. It reused the shared WSL target with four Cargo
build jobs.
