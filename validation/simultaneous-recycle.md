# Simultaneous separator and recycle prediction

The [Automatic solver](solver-defaults.md) tries a coupled Newton prediction on cold starts with one vapor return, a fixed separator inlet temperature and pressure, and an affine component transfer. This shares the existing reduction limits and topology checks. It permits fixed conversion and fixed molar extents, mixers, temperature conditioning and downstream component splits. The rule uses the operations and phase state. It has no list of benchmark names or substances.

## Equations and verification

Let the separator feed be $f+Bv$ where $v$ is the vapor component flow vector before the return split. The empty-tear calculation supplies $f$. Propagating scaled basis vectors up to the separator gives $B$, including the downstream return fractions. Set $A=I-B$. The frozen-recovery prediction supplies the initial vapor amounts and $l=f-Av$ supplies liquid amounts.

For each phase let $n$ be the component rates, $N$ their sum, $z=n/N$ and $D$ the package Jacobian of log fugacity coefficients along $e_j-z$. The derivative of $\log(z_i\phi_i)$ with respect to $n_j$ is

$$
G_{ij}=\frac{\delta_{ij}}{n_i}+\frac{D_{ij}-1}{N}.
$$

With $F=\log(y\phi^V)-\log(x\phi^L)$, solve $(G_V+G_L A)\operatorname{diag}(v)s=-F$ and take $dv=\operatorname{diag}(v)s$. Update **both** phases by the same step length, using $dl=-A\,dv$. Forming the new liquid by subtracting nearly equal rates on every iteration caused four hydrogen points to fall back during development. The incremental form preserves dilute liquid rates. [Lean](lean/Flowsheet/Recycle.lean) checks elimination and damped-step balance in exact arithmetic.

The [implementation](../crates/flowsheet-core/src/recycle/reduction/simultaneous.rs) allows 12 Newton steps with up to eight step lengths each. It requires positive rates, each phase fraction above $10^{-8}$, all mole fractions above $10^{-14}$, distinct compositions and a decreasing maximum absolute log residual. Singular solves, missing derivative support and unusable steps return control to the existing chord predictor. Cancellation propagates.

At a maximum residual of $10^{-10}$ or less, the code rebuilds the feed independently by propagating the proposed recycle through the original transfer operations. A package TP flash must return liquid and vapor with both sets of component rates matching the prediction within the specified scaled recycle tolerance. Only this flash supplies the vapor state. A selective split requires its own state reconstruction. Normal flowsheet closure and balance checks still apply. The method makes no claim of global root uniqueness.

## Results against b85b6077

The [24 rows](simultaneous-recycle.csv) include two timing comparisons on a shared WSL host. Each comparison alternates the order of the executables over six rounds on logical CPU 4. Each binary warms the solver and measures six runs per point per round. Times below sum the per-point medians of the reported medians. The second comparison starts with the new binary. Positive percentages mean less elapsed time. The groups overlap.

| Group | TP requests | Before → after, ms | Time saved | Reverse order, ms | Time saved |
|---|---:|---:|---:|---:|---:|
| Hydrogen | 148 → 120 | 26.81 → 19.40 | 27.7% | 23.47 → 18.87 | 19.6% |
| Methanol | 114 → 64 | 30.71 → 24.17 | 21.3% | 27.79 → 22.71 | 18.3% |
| Eligible total | 262 → 184 | 57.52 → 43.57 | 24.3% | 51.26 → 41.58 | 18.9% |
| Condensate control | 80 → 80 | 58.56 → 53.30 | 9.0% | 48.48 → 49.28 | −1.6% |
| 25% feed | 84 → 66 | 28.29 → 23.31 | 17.6% | 24.19 → 22.77 | 5.8% |
| 100% feed | 86 → 66 | 28.47 → 24.05 | 15.5% | 24.70 → 21.99 | 11.0% |
| 200% feed | 86 → 66 | 28.24 → 23.92 | 15.3% | 25.14 → 22.12 | 12.0% |
| Nominal upset | 86 → 66 | 31.08 → 25.59 | 17.7% | 25.72 → 23.98 | 6.7% |
| Standard purity | 167 → 132 | 56.86 → 46.48 | 18.2% | 49.60 → 44.61 | 10.1% |
| Tight purity | 175 → 132 | 59.23 → 50.39 | 14.9% | 50.14 → 46.25 | 7.8% |
| All 24 | 342 → 264 | 116.09 → 96.87 | 16.6% | 99.74 → 90.87 | 8.9% |

Every eligible point ran faster in both comparisons. Condensate bypassed this path, with identical work and mixed timing changes. In total 23 points were faster in the first comparison and 19 in the second. The host was shared and the timing ranges are observations, not confidence intervals.

Across 24 solves, TP samples including caloric evaluations fell from 974 to 896, TPD iterations from 48,714 to 41,906 and fugacity evaluations from 73,630 to 63,234. Both versions performed 48 recycle passes and 528 unit executions. The 24 printed product, purity, recovery, load, recycle and reaction extent lines matched. The comparison harness checked stream states and duties against bounded Wegstein, and the projects checked positive extent, chemical generation, balances, purity decisions and recycle closure.

The 16 coupled solves took 52 Newton steps in total with zero rejected trials or fallbacks. Median assembly time was 5.4 µs and median total prediction time was 336 µs across single instrumented observations at these points. The separate fixed-extent replay also supplied all 16 eligible seeds in three to five steps with zero rejected trials. No fallback cost can be inferred from these successful cases.

## Verification

The locked flowsheet-core and flowsheet-project test run passed 752 tests with one existing release benchmark ignored. All three focused release tests passed. They check the coupled Jacobian against independent fixed-root differences across three scales, reject invalid phase splits, recover an independent TP solution, propagate cancellation and reject mismatched or single-phase verification feeds. Workspace formatting, strict all-target Clippy for both crates and the development Lean build passed. All six live Julia 1.11.7 [Clapeyron stages](clapeyron-checks.md) reproduced the committed fixtures within their original tolerances.

## Reproduction

Build the release stress test in separate target directories for baseline `b85b6077` and the candidate. Keep a copy of each executable. From the repository root run

```sh
cargo test --locked --release -p flowsheet-project --test desktop_stress_cases --no-run
taskset -c 4 python3 validation/compare-solver-defaults.py "$before" "$after"
taskset -c 4 python3 validation/compare-solver-defaults.py "$after" "$before"
FLOW_BENCHMARK_DEFAULTS=1 "$after" --exact hydrogen condensate methanol --nocapture --test-threads=1
FLOW_FIXED_EXTENT=1 "$after" --exact hydrogen condensate methanol --nocapture --test-threads=1
```

The [stress harness](../crates/flowsheet-project/tests/desktop_stress_cases.rs) prints WORK for package counters and SEPARATOR for steps, rejected line-search trials, seed status, assembly nanoseconds and total prediction nanoseconds. Setup is included in prediction time. The ordinary comparison also checks the physical results against bounded Wegstein. Fixed-extent tests hold the attained reaction extent constant and check the same material balance and product.
