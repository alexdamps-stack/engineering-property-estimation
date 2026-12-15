# Automatic recycle acceleration

The default Wegstein setting in new and existing projects uses
`RecycleMethod::Automatic`. Direct substitution and Broyden selections
remain intact. Core callers can select `RecycleMethod::BOUNDED_WEGSTEIN`
to run the previous schedule without prediction.

On a cold start the first pass measures the return with empty tears.
For linear component transfers the solver solves (I − A)x = b, where b is
that first return and A maps changes in tear rates to changes in the
return. Independent components can use xᵢ = bᵢ/(1 − aᵢ). Fixed conversions
can couple components. Eligible two-phase vapor returns first try a
[simultaneous equilibrium and recycle prediction](simultaneous-recycle.md).
The fallback uses at most 64 reduced flash iterations with a
contraction-dependent stopping test.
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

## Additional default solver changes after da5fa012

The new paths are automatic. None selects an example by name, component
identity, feed rate or product specification.

- **Cubic roots.** For a monic cubic f, the Halley correction is
  f f′ / (f′² − f f″ / 2). Clearing the nested divisions leaves one
  division per proposal. The existing sign checks, bracket replay and
  residual test remain authoritative. A standalone comparison with
  da5fa012 matched root bits and errors for 200,000 PR and SRK polynomials.
- **Isothermal mixing.** Composition changes at fixed temperature still
  require the mixture attraction, covolume and component cross terms.
  They can omit the two temperature derivative sums when bounds on all
  terms guarantee finite sums. Outside those bounds the full evaluation
  runs. Enthalpy and temperature derivatives always use caloric mixing.
- **Caloric flash.** Starting from a valid temperature hint, single-phase
  samples propose up to three steps using dH/dT = Cp or dS/dT = Cp/T
  at constant pressure. Each step is capped at a quarter of the allowed
  range. The solver tests actual equilibrium values, uses geometric search
  when a slope is unavailable and retains the original full fallback.
- **Linear recycles.** Prescribed molar extents enter b and disappear from
  A. With C uncoupled components and T tears, T simultaneous component
  perturbations form C independent T × T systems instead of one CT × CT
  system. Fixed conversion can still couple species and uses the full
  system. Specified mixer pressures and explicit recycle blocks can now
  participate in eligible paths.
- **Nonlinear recycles.** The first split gives a vapor recovery for each
  component. The solver temporarily treats these recoveries as constants
  to build A and factor I − A. It then restores equilibrium and estimates
  an initial return by solving (I − A)x = b. Subsequent chord corrections
  solve (I − A)Δx = F(x) − x with the same factorization. The solver retires
  it if the residual fails to halve. Two ordinary steps can also supply
  depth-one Anderson mixing, using component-scaled residual differences.
  An invalid or non-improving extrapolation restores the ordinary step.
  A jump never supplies the contraction ratio for early stopping.
  The original 64 evaluations, cancellation and full closure check remain.

### Work and timing

Each stage used the same 24 reacting, flowing-recycle points and the
release harness above. The standard matrix retained 48 full passes and
528 unit executions. The [work counters](solver-work.csv) include inner
thermodynamic work. Here each row adds to the preceding implementation.

| Stage | TP requests | TP samples | TPD iterations | Fugacity evaluations |
|---|---:|---:|---:|---:|
| Through caloric flash | 545 | 1,175 | 66,194 | 99,950 |
| Anderson mixing | 434 | 1,066 | 56,721 | 86,625 |
| Initial frozen split | 365 | 995 | 50,603 | 76,437 |
| Reused chord factor | 342 | 974 | 48,714 | 73,630 |

The last row includes the guard on weak corrections. A pilot without
that guard had the same counts. These three recycle changes cut fugacity
work by 26.3% in aggregate. The counts for condensate stayed at 33,832.
Hydrogen went from 30,915 to 19,263 and methanol from 35,203 to 20,535.

The additional fixed-extent control freezes each attained extent, then
re-solves the modified problem. It compares recycle and product flows,
purity, extent, elemental and component balances, and closure. Against
bounded Wegstein the 24 modified problems went from 112 to 48 passes and
1,368 to 528 unit executions. This control uses the same thermodynamics
on both sides. Reproduce it with

```sh
FLOW_FIXED_EXTENT=1 taskset -c 4 cargo test --locked --release \
  -p flowsheet-project --test desktop_stress_cases -- \
  --exact hydrogen condensate methanol --nocapture --test-threads=1
```

The [stage measurements](solver-stages.csv) record microseconds per
stress point using the six-round comparison above. The first comparison
of each candidate and its replays gave these reductions in total time.
Changes in machine load limit precision, especially for small differences.

| Change from preceding stage | First | Additional runs |
|---|---:|---:|
| Halley arithmetic | 4.6% | 1.7% |
| Isothermal mixing | 13.2% | 3.8% |
| Caloric proposal | 7.5% | 8.7% |
| Anderson mixing alone | 16.0% | −7.5%, −28.3%, 14.3% |
| Frozen recovery seed after affine extension | 10.1% | 7.7% |
| Chord iteration without weak-step guard | 0.6% | |
| Guarded chord versus seed alone | 1.5% | 3.9% |

The Anderson replays were noisy even on the condensate control where
work stayed constant. One replay shared its pinned CPU with another
benchmark. The extra affine cases were compared separately against
bounded Wegstein above. The two intermediate cumulative comparisons
from da5fa012 through affine and frozen recovery gave 9.3% and 16.1%.
Do not add stage percentages or infer an isolated Anderson timing gain.

### Final comparison against da5fa012

Three full comparisons on CPU 4 improved all 24 points each time.
Total time went from 171.605 to 123.473 ms, 152.858 to 99.719 ms and
118.645 to 77.672 ms. In the CSV the chord_to_base pair has the
candidate first. The quiet columns record the last comparisons after
large builds finished. The host was still shared. All 24 printed product, purity, recovery, load, recycle and reaction
extent lines matched da5fa012 at the displayed precision. Within each
binary the harness also compares phase identities, compositions, flows,
duties and state variables with bounded Wegstein. These grouped reductions
describe the same 24 solves.

| Group | Baseline first | Candidate first | After builds |
|---|---:|---:|---:|
| 25% feed | 28.0% | 36.0% | 34.5% |
| 100% feed | 24.3% | 34.6% | 35.4% |
| 200% feed | 31.0% | 36.3% | 35.5% |
| 100% upset | 28.7% | 32.1% | 32.7% |
| Standard purity | 23.6% | 31.7% | 31.9% |
| Tight purity | 31.9% | 37.5% | 36.9% |
| Condensate | 21.1% | 23.6% | 25.3% |
| Hydrogen | 23.0% | 36.9% | 38.4% |
| Methanol | 40.2% | 47.1% | 43.5% |
| All points | 28.0% | 34.8% | 34.5% |

### Verification

The five-crate debug run during development passed 1,019 tests with
two existing ignores. After integrating the recycle changes, 350 focused
release tests and eight desktop recycle checks passed. The six live
Julia 1.11.7 stages reproduced the committed Clapeyron fixtures within
their declared tolerances. Formatting, strict four-crate Clippy and the
[Lean build](lean/README.md) passed. The rational proofs check algebraic
identities. They do not prove global phase stability or floating-point
convergence.
