# Mathematical acceleration roadmap

These seven proposals extend the [current solver](../validation/solver-defaults.md). Priorities reflect expected reach, cost and feasibility. Eligibility should follow from equations and operating state, independent of benchmark names, component identities and particular feed rates.

| Priority | Proposal | Main application | First measurement |
|---|---|---|---|
| 1 | Simultaneous recycle and phase equilibrium | Reacting separator loops | Full flashes per closure |
| 2 | Shared phase stability calculations | Repeated equilibrium calculations | Stability iterations and fugacity evaluations |
| 3 | Analytical flowsheet scaling | Throughput studies | Full solves per study |
| 4 | Sparse and low-rank thermodynamic mixing | Large mixtures | Cost versus component count |
| 5 | Differential continuation | Parameter sweeps and optimization | Corrector steps and rejected predictions |
| 6 | Physical Jacobian with low-rank corrections | Coupled nonlinear recycles | Factorizations and residual evaluations |
| 7 | Mathematical flowsheet compiler | Large networks with eliminable equations | Remaining nonlinear dimension and total time |

## 1. Simultaneous recycle and phase equilibrium

**Implemented in Automatic.** The [recycle predictor](../crates/flowsheet-core/src/recycle/reduction.rs) freezes the first observed separator recoveries for initialization. The [coupled solver](../crates/flowsheet-core/src/recycle/reduction/simultaneous.rs) then solves equilibrium and recycle together. The original chord iteration remains available as a fallback. See the [validation results](../validation/simultaneous-recycle.md).

At fixed separator temperature and pressure, let $v$ and $l$ be outgoing vapor and liquid component molar rates. Let $f$ include fresh feeds and fixed source terms, and $B$ be the constant material transfer around the loop. Then

$$
l+v=f+Bv,\qquad l=f-(I-B)v.
$$

Write $x=l/\sum_i l_i$ and $y=v/\sum_i v_i$. For a common fugacity convention, solve one equation per active component using only $v$ as the unknown vector.

$$
F_i(v)=\ln(y_i\phi_i^V)-\ln(x_i\phi_i^L)=0.
$$

With $G_V$ and $G_L$ denoting derivatives of log fugacity with respect to the corresponding **phase component amounts**, the chain rule gives

$$
J=G_V+G_L(I-B).
$$

Include normalization in these derivatives. For phase rates $n$, composition $z$ and total $N$, $\partial z_i/\partial n_j=(\delta_{ij}-z_i)/N$. Use the [package derivative interface](../crates/property-packages/src/flowsheet.rs) and check directional derivatives against independent differences on fixed roots.

**Scope and safeguards.** The elimination is exact for an affine return map. A local linearization can only propose a step. Start with two positive phases and a fixed active set. Limit steps to physical rates, reject trivial or unstable splits and verify full balances, equilibrium and phase stability. Revert to the existing solver on phase disappearance, extra phases, missing derivatives or poor conditioning. An unknown temperature requires an energy equation and another unknown.

## 2. Shared phase stability calculations

The measured 24-point matrix after recycle improvements still required 974 TP samples, 48,714 tangent-plane distance (TPD) iterations and 73,630 fugacity evaluations. The [stability solver](../crates/thermo-solvers/src/stability.rs) already uses multiple starts, duplicate detection and safeguarded acceleration.

At fixed temperature and pressure the normalized TPD for trial composition $w$ is

$$
D(w;d)=\sum_i w_i[\ln w_i+\ln\phi_i(w)-d_i].
$$

At exact equilibrium coexisting phases have equal chemical potentials. With identical standard states and active components, both phases therefore define the same reference vector $d$. Share evaluations at identical trial states and reuse stationary points as starts for the other phase.

For two approximate reference vectors and any normalized nonnegative $w$,

$$
|D(w;d_1)-D(w;d_2)|=|w^T(d_2-d_1)|\leq\|d_2-d_1\|_\infty.
$$

A negative trial with sufficient margin can demonstrate instability for both references. Positive values from finite searches cannot establish global stability. Explore curvature bounds for certified local regions later. Preserve independent searches wherever the bound is inconclusive, roots change, active sets differ or reference states are incompatible.

**First test.** Compare stability classifications, additional-phase detection and accepted roots near bubble, dew and liquid–liquid boundaries. Count avoided evaluations separately from skipped starts.

## 3. Analytical flowsheet scaling

**Implemented for independent, fully eligible sensitivity studies.** See the
[study controls](flowsheet-and-ui.md) and [validation](../validation/throughput-studies.md).
Mixed flowsheets currently rerun the full model. Reusing an eligible upstream
subgraph while recalculating the rest remains a separate extension.

For a common throughput multiplier $\lambda>0$, an eligible steady-state flowsheet obeys

$$
(\dot n,Q,W,\xi)'=\lambda(\dot n,Q,W,\xi),\qquad
(T,P,x)'=(T,P,x).
$$

Here $\xi$ is reaction extent per unit time. Classify equations by how they scale and propagate that classification through the graph, including recycle loops.

| Operation | Conditions for reuse |
|---|---|
| Mixer | All inlet rates scale together and the pressure rule remains valid |
| Fixed splitter or component recovery | Fractions stay fixed |
| Fixed-conversion reactor | Conversion and intensive conditions remain valid |
| Fixed-TP equilibrium separator | Composition and phase branch remain unchanged |
| Specified outlet temperature heater | Duty can scale and pressure conditions remain valid |
| Fixed-ratio compressor | Efficiency and operating regime remain unchanged |
| Fixed duty or fixed molar reaction extent | Recalculate unless the specification scales too |
| Fixed-volume kinetic reactor or flow-dependent pressure drop | Recalculate affected equations |

A fully eligible 100-point throughput study could use one full solve followed by 99 transformations and checks. For partial eligibility, recalculate the affected subgraph. Always rerate equipment loads, capacities, hydraulic limits and warnings.

**First test.** Compare every transformed point with a cold solve. Include a control where only one feed changes and another where a capacity limit becomes active.

## 4. Sparse and low-rank thermodynamic mixing

For the classical quadratic mixing rule in the [cubic models](../crates/thermo-models/src/cubic.rs), set $u_i=x_i\sqrt{a_i(T)}$ and $K_{ij}=k_{ij}$. Then

$$
a=\sum_{i,j}u_i u_j(1-k_{ij})=
\left(\sum_i u_i\right)^2-u^TKu.
$$

Zero interaction coefficients give an exact linear-time calculation. Sparse interactions cost $O(N+\mathrm{nnz}(K))$ with suitable storage. For symmetric interactions, store each off-diagonal pair once and count it twice in the quadratic form. Reuse $Ku$ for component cross terms.

| Components | Dense ordered pairs | Terms in zero-interaction sum |
|---:|---:|---:|
| 5 | 25 | 5 |
| 20 | 400 | 20 |
| 100 | 10,000 | 100 |
| 500 | 250,000 | 500 |

**First test.** Implement exact zero and sparse paths before considering a low-rank approximation. Preserve temperature and composition derivatives and infinite-dilution values. Compare mixing parameters, fugacities, caloric properties, roots and phase classifications with dense evaluation. Arithmetic counts alone do not predict end-to-end speedup.

For a later approximation $\tilde K$, the scalar error satisfies $|\Delta a|\leq\|K-\tilde K\|_2\|u\|_2^2$. Root sensitivity and derivative errors need separate checks. Use dense verification near phase changes or when the error budget is uncertain.

## 5. Differential continuation

For a converged flowsheet $F(x,p)=0$ on a smooth branch, differentiate with respect to operating parameters $p$. Compute a predicted change by solving

$$
F_x\Delta x=-F_p\Delta p,\qquad x_{\mathrm{pred}}=x+\Delta x.
$$

Reuse a factorization of $F_x$ for several parameter directions. Correct the prediction against the original equations at the requested target. Candidate inputs include feed composition, pressure, conversion, product purity, reflux ratio and exchanger temperature.

**First test.** Compare cold starts, existing warm starts and tangent predictions on ordered sweeps in both directions. Adapt step size to prediction error, count rejected steps and verify branch identity. Invalidate reuse after model or topology changes. Fall back on phase events, active constraints, singular Jacobians or failed correction. Consider second-order prediction only when the extra derivatives save work.

## 6. Physical Jacobian with low-rank corrections

Use analytical material balances and available thermodynamic derivatives to construct a baseline Jacobian $J_0$. Approximate the missing nonlinear response with a short history of accepted steps,

$$
J_k=J_0+U_kV_k^T.
$$

For step $s$ and residual change $y$, the missing response along that step is $y-J_0s$. Fit corrections to these observations. To solve $J_kp=-F$, reuse the factorization of $J_0$ and apply the Woodbury identity through small linear solves,

$$
J_0q=-F,\qquad J_0Z=U_k,\qquad
(I+V_k^TZ)c=V_k^Tq,\qquad p=q-Zc.
$$

**First test.** Compare against the current chord, Anderson and Broyden paths on the same loops. Cap history, reject nearly dependent updates, test conditioning of the small system and discard history after a branch change. Accept steps only after checking the actual residual. Rebuild the physical model or fall back if progress stalls.

The proposed contribution is how the simulator combines its physical model with observed corrections. The underlying matrix identities and quasi-Newton techniques are established methods.

## 7. Mathematical flowsheet compiler

Represent units as equations and dependencies. Partition a solvable linear block from the nonlinear remainder,

$$
Ax+By=c,\qquad g(x,y)=0.
$$

For nonsingular $A$, solve $Ax=c-By$ and substitute the result into $g$. If $A,B,c$ are constant, the reduced Jacobian is

$$
J_{\mathrm{red}}=g_y-g_xA^{-1}B.
$$

Apply the inverse through factored solves. Include the missing derivative terms if the linear coefficients depend on $y$.

**Implementation sequence.** Build an equation–variable incidence graph, identify independent blocks, detect structural under- or overspecification, eliminate safe linear variables and assemble sparse derivatives for the remainder. Preserve the mapping from residuals back to units, streams and user inputs.

**First test.** Start with material balances, splitters and affine reaction networks. Compare the reconstructed full solution with the existing engine. Track setup cost, fill-in, factorization size, cancellation and repeated-solve time. Retain the original equations if reduction introduces excessive fill-in, ambiguous rank or poor conditioning.

## Measurement and acceptance

Use the [reacting stress cases](../examples/stress-tests/README.md) at 25%, 100% and 200% fresh-feed rates plus nominal-flow composition upsets, under standard and tight purity requirements. Every new flowsheet stress case must contain an active reaction and a flowing material recycle.

1. Compare each candidate with the immediately preceding default and keep an original baseline for cumulative comparisons. Use warmed, alternating release runs in both binary orders with the [comparison harness](../validation/compare-solver-defaults.py).
2. Record per-case timing, iterations, package work, rejected trials, fallback cost and failed solves. Separate one-time setup from repeated solves. Include ineligible controls.
3. Check reaction extent, recycle closure, component and energy balances including chemical generation, product purity, phase identity, equipment duties and diagnostics. Preserve existing tolerances and reference fixtures.
4. Prove applicable algebraic identities and assumptions in the [development-only Lean library](../validation/lean/README.md). Run Rust regressions and the [Clapeyron standard check](../validation/clapeyron-checks.md) for thermodynamic or equilibrium changes.
5. Enable qualified improvements automatically with runtime checks and a tested fallback. Report the scope of any speedup and any regressions.

## Research targets

The targets below are exploratory and relative to the pre-optimization implementation at 40c1bd9c. The measured column reflects the direct comparison with b85b6077. Neither the targets nor the measurements imply a universal speedup.

| Workload | Measured speedup | Exploratory target |
|---|---:|---:|
| 24 reacting stress points | 5.39× | 8–12× |
| Methanol subset | 8.65× | 12–20× |
| Large multicomponent mixtures | Unmeasured | 10–30× |
| Eligible repeated throughput studies | Unmeasured | 20–100× |

For the last two rows, establish representative baselines before making performance commitments.
