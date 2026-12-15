# Automatic recycle acceleration

The default Wegstein setting in new and existing projects uses
`RecycleMethod::Automatic`. Direct substitution and Broyden selections
remain intact. Core callers can select `RecycleMethod::BOUNDED_WEGSTEIN`
to run the previous schedule without prediction.

On a cold start the first pass measures the return with empty tears.
For linear component transfers the solver solves (I − A)x = b, where b is
that first return and A maps changes in tear rates to changes in the
return. Independent components can use xᵢ = bᵢ/(1 − aᵢ). Fixed conversions
can couple components. Eligible two-phase vapor returns use at most 64
reduced flash iterations with a contraction-dependent stopping test.
Selective splits use component-specific return fractions.

Prediction is limited to 96 tear-component unknowns and requires an
eligible material path, a single package region and a budget of at least
three passes. Unsupported operations, particles on the path, explicit
nonempty seeds and invalid predictions skip the prediction. When the
dependency graph allows it, the solver postpones units outside the tear
producers' dependencies until the tears close. Set dependencies and outer
specifications disable this scheduling shortcut.

A candidate must pass the full flowsheet closure and balance checks.
A rejected verification consumes a pass and resumes from the saved direct
iterate with the remaining budget. Cancellation propagates. On success
the desktop Messages panel reports “Material balance prediction verified
before Wegstein updates.” The result records `reduced_start`. No project
migration or user action is required.

The shared cubic model also reuses pure-component terms at identical
temperature bits for the same mixture and model variant on one thread.
Composition-dependent terms are recomputed. Both timing paths below use
this cache, so the timings isolate the recycle changes.

## Stress comparison

Each train has an active reaction and a flowing recycle. Both standard and
tight purity recipes run at three fresh-feed rates and with a composition
upset at nominal flow. Train rows and feed rows regroup the same 24 cases.
Times are sums of per-case median solver times in milliseconds.

| Group | Passes | Unit executions | Bounded Wegstein ms | Automatic ms | Speedup |
|---|---:|---:|---:|---:|---:|
| condensate | 56 → 16 | 440 → 184 | 126.539 | 63.876 | 1.98× |
| hydrogen | 48 → 16 | 552 → 168 | 57.413 | 35.845 | 1.60× |
| methanol | 69 → 16 | 1112 → 176 | 176.949 | 50.837 | 3.48× |
| 25% feed | 43 → 12 | 522 → 132 | 88.925 | 36.458 | 2.44× |
| 100% feed | 43 → 12 | 522 → 132 | 92.259 | 39.290 | 2.35× |
| 200% feed | 43 → 12 | 522 → 132 | 89.537 | 36.947 | 2.42× |
| 100% upset | 44 → 12 | 538 → 132 | 90.180 | 37.863 | 2.38× |
| All | 173 → 48 | 2104 → 528 | 360.901 | 150.558 | 2.40× |

[Per-case results](solver-defaults.csv) were measured in a WSL release
build pinned to logical CPU 4, with other validation running. The harness
prepares the package outside the timer, warms each method once, then
alternates execution order over six paired rounds. It compares stream
flows, enthalpy flows, temperatures, pressures, phases, compositions and
unit duties and checks tear closure. The project tests also check reaction
extent, purity and balances including chemical generation. Pass counts
exclude inner predictor iterations. Solver time includes their cost.
Different topologies may see less benefit or spend extra time on a rejected
prediction. These measurements do not establish a universal speedup.

```sh
FLOW_BENCHMARK_DEFAULTS=1 taskset -c 4 cargo test --locked --release \
  -p flowsheet-project --test desktop_stress_cases -- \
  --exact hydrogen condensate methanol --nocapture --test-threads=1
```

[Lean proofs](lean/README.md) check the mathematical models during
development. Runtime verification still checks each floating-point solution.

## Follow-up measurement of cubic root storage

The PR, PR-BM and SRK evaluators now keep at most two stationary points,
four interval boundaries and three roots in fixed-size arrays. A single
admissible root needs no Gibbs ranking. Multiple roots retain the Gibbs
comparison. The public root list still returns a vector. The root
iteration, critical-point diagnostics and residual tolerances are unchanged.

Both binaries here use automatic recycle prediction and the temperature
cache. The baseline is local main at `970810fe`. Each column shows the
percentage reduction in the sum of median solver times for that group.
Negative values indicate a slower candidate.

| Group | Run 1 | Run 2 | Run 3 |
|---|---:|---:|---:|
| 25% feed | 8.8% | 11.8% | 20.3% |
| 100% feed | 10.3% | 19.4% | 19.1% |
| 200% feed | 12.0% | 5.7% | 22.1% |
| 100% upset | 7.7% | −5.9% | 19.4% |
| Standard purity | 8.2% | 4.7% | 21.7% |
| Tight purity | 11.0% | 10.6% | 18.9% |
| Condensate | 9.0% | 10.4% | 25.5% |
| Hydrogen | 10.4% | −2.0% | 17.4% |
| Methanol | 10.1% | 13.2% | 15.5% |
| All 24 points | 9.7% | 7.9% | 20.2% |
| Faster points | 24 | 19 | 24 |

The [three runs](cubic-root-timings.csv) took 188.84 → 170.52,
418.89 → 385.84 and 320.70 → 255.88 ms respectively. All retained 48
passes and 528 unit executions. Concurrent builds and tests caused large
timing variation. The median reduction across runs was 9.7%. A dedicated
host would be needed for precise estimates.

Build the stress test as above with `--no-run` at each revision and copy
the two executables to separate paths before rebuilding. Keep both
source trees available for the test data. From the repository root run

```sh
taskset -c 4 python3 validation/compare-solver-defaults.py /path/to/before /path/to/after
```

The script alternates binary order over six rounds and reports the median
of each binary's six default solver timings per point. Each timing already
uses the warmed six-pair harness described above. Run 2 started with the
candidate by swapping the paths. The CSV puts the baseline first for all
three runs.
