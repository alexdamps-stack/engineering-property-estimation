# Analytical throughput sensitivity

In **Sensitivity and case studies**, select **Independent points** and vary the molar flow of a feed. For a linear grid with two to four positive material feeds, **Scale all feeds proportionally** is on by default. Clear it to vary only the selected feed. The first feed shown in the grid supplies the horizontal axis. All input rates are captured in SI, including the other feeds. Explicit case rows also qualify. The existing limit is four study inputs.

## What is calculated

The [study worker](../crates/thermo-desktop/src/study/execution/throughput.rs) solves the first point and checks the actual project and its residuals. Every later row is compared directly to that point. The coordinator requires the same positive multiplier on every feed, to within four machine epsilons relative. Blank cells refer to the captured baseline. Scaled rows still check the pinned study and project files, respect cancellation and have individual checkpoints. The factor and source appear in **Attempts** and the CSV.

For feed vector $f$, return vector $r$ and multiplier $k>0$, a return map satisfying $F(kf,kr)=kF(f,r)$ preserves closure. If $F(f,r)=r$, then $F(kf,kr)=kr$. The [Lean proofs](lean/Flowsheet/Recycle.lean) check this implication, the balance with chemical generation, and composition invariance. The operation checks determine where the assumption is valid.

- Material flow, heat or shaft duty, and reaction extent scale by $k$. Temperature, pressure and mole fractions keep their values. State warnings attached to those unchanged intensive states accompany the result.
- The accepted operations include mixers, splitters, component recoveries, fixed conversion, prescribed temperature or adiabatic separation, temperature-controlled heating and cooling, valves and fixed-efficiency pressure changes. Fixed pressure drops are intensive. Unsupported specifications anywhere in the flowsheet require full calculations.
- A normalized residual with denominator $\max(s,1)$ can grow by at most $\max(k,1)$ on scaling. The worker uses this bound for energy and recycle checks with a floating-point margin. Component residuals normalized by total inlet flow are invariant. The worker also bounds the scale using the magnitudes of extensive quantities.
- The optimization produces only requested scalar study observations. It never writes a scaled flowsheet result or treats a scaled point as a recycle seed. Selecting the numerical recycle residual requires actual iterations. Ordered continuation, property studies, invalid points, missing observations, variable feed ratios, fixed reaction extents, fixed duties, sizing and hydraulic calculations retain ordinary solves. For mixed graphs, the current fallback recomputes the whole point.
- The first point of a potential sweep runs alone before the remaining worker slots open. This can add startup latency to parallel studies that turn out to be ineligible.

## Tests

The [regressions](../crates/thermo-desktop/src/study/execution/throughput/tests.rs) compare with independent cold solves at 25%, 100% and 200% throughput under both standard and tight purity specifications. They check flowing recycle, reaction extent, balances including generation, duties, rate, purity, temperature and pressure. The condensate cooler crosses the 700 kW screening limit at double throughput. The methanol train retains three independent solves and its delivery pressure changes with flow. Other checks cover nonproportional feeds, zero rates, fixed specifications, cancellation and baseline tampering.

## Release measurements

The [paired measurements](throughput-studies.csv) below sum four 100-point sweeps per train, covering standard and tight purity and both execution orders on WSL. The first run overlapped other build and test activity. The repeat ran after those jobs finished. The largest scaled difference across both runs was $2.66\times10^{-14}$ or less.

| Run | Train | Full solves (s) | Automatic (s) | Speedup |
|---|---|---:|---:|---:|
| initial | hydrogen | 10.9255 | 0.3557 | 30.7× |
| initial | condensate | 10.5855 | 0.2586 | 40.9× |
| initial | all | 21.5110 | 0.6143 | 35.0× |
| repeat | hydrogen | 10.6928 | 0.2197 | 48.7× |
| repeat | condensate | 10.6753 | 0.2228 | 47.9× |
| repeat | all | 21.3681 | 0.4424 | 48.3× |

## Benchmark protocol

The release benchmark runs a 100-point grid from 25% to 200% of nominal feed with one worker slot and both execution orders. The control explicitly requests one isolated process per point. The candidate uses one normal solve and 99 analytical rows. Both write every checkpoint. Wall time includes worker startup, process supervision, calculation and writing study records. It excludes creation of the captured project and later inspection. Process supervision polls at 25 ms intervals, so the ratios describe the desktop study workflow and include time saved by skipping process launches. They do not measure a single equilibrium calculation.

The benchmark reloads both runs and checks all seven scalar outputs at every point. It requires identical applied inputs and a maximum scaled difference $|x-y|/\max(1,|x|)<10^{-7}$, with $x$ from the control.

```sh
cargo build --locked --release -p thermo-desktop --bin thermo-desktop
export STUDY_WORKER_EXE="$(realpath "${CARGO_TARGET_DIR:-target}/release/thermo-desktop")"
cargo test --locked --release -p thermo-desktop --lib benchmark_proportional_studies -- --ignored --nocapture
```
