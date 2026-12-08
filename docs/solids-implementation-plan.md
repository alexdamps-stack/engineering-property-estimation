# General solids handling implementation plan

Proposed sequence for the native steady-state simulator. The first release should let an engineer connect, solve and inspect a reacting solids circuit in an ordinary `.flowsheet.json` project. The first application is sulfur-bearing flue gas with a circulating calcium sorbent. The shared stream model also serves slurry processing and bulk materials.

## Implemented scope

The desktop exposes all 14 registered solids equipment kinds (#198–#211) with at least one calculation method each. The combined calcium-looping unit retains its gas and energy ports. The connectable carbonator and calciner reuse its screening chemistry with explicit dry bulk solids makeup, recycle and purge. General material streams carry named particle populations alongside the free carrier. Mixers, splitters, balance audits and recycles track class masses and retained liquid. [Solids capability index](a17-status.md#solids) · [Explicit calcium circuit](../examples/stress-tests/calcium-looping.md#explicit-solids-circuit) · [Particle material streams](particle-material-streams.md)

The Drive report distinguishes solid formation and dissolution, transport of particle populations, and equipment performance. Its three-bin example gives an exact first acceptance test. Its recovered screen regressions provide later comparisons if the input distribution, basis, model and fitted parameters match. Saved vendor settings and form layouts document available inputs. Predictive performance requires independent worked results or measured data for the selected method. [Solid handling in process simulators, sections on mathematics, implementation and evidence limits](https://docs.google.com/document/d/1n3vqCbBzyd7u9ezoDkYs7UkuzDrrD_uZ/edit)

## Delivery order

| Step | Scope | Acceptance before advancing |
|---|---|---|
| 1. Carry solids through a project | Extend material streams and feed/result records with optional named particle populations. Store dry mass flow in kg/s by constituent and size bin, mesh edges in metres, and retained liquid by component. Allow bulk solids with unknown size. Define solid temperature, enthalpy reference and property provenance. Add feed, product and stream-inspector support at the same time. | Open an existing fluid project and reproduce its results. Enter a dry solid-only feed and a mixed carrier/solids feed, save, close, reopen and recalculate. A dry outlet with zero particles reports zero flow and an undefined size distribution. A fluid-only unit receiving particles reports the unsupported input explicitly. |
| 2. Conserve material and converge recycles | Extend mixing, splitting, energy and component audits, and recycle initialization, updates and residuals. Add class masses before normalizing for display. Start with one shared mesh per population. Support differing meshes only with a documented, mass-conserving remap and explicit handling of tails. | Independently close each constituent, retained liquid and total energy. Two recycle iterates with equal total mass and exchanged fine/coarse inventories must fail the convergence check. A mixer/splitter recycle must converge to its analytical class flows. |
| 3. Deliver the first two equipment models | Implement the simple solids separator (#202) with specified bulk recovery, then the screen (#208) with user-entered grade efficiency by bin. Expose feed and both outlet distributions, component recoveries and overall recovery. Enable each unit in Add when its desktop flow works. | Reproduce the report’s 100 kg/h feed with bin masses 20, 35 and 45 kg/h and coarse recoveries 10%, 50% and 90%. Coarse outlet must be 2, 17.5 and 40.5 kg/h. Fines must be 18, 17.5 and 4.5 kg/h. Total coarse recovery is 60%. Change the inlet distribution and verify the resulting recovery. |
| 4. Deliver the first reacting solids flowsheet | Provide connectable carbonator and calciner stages using the existing calcium chemistry, a visible solids return, purge and fresh CaO feed. Keep the existing combined unit readable and runnable. Initially use specified bulk solids recovery. Any size-resolved reaction needs a declared rule for assigning reacted mass to particles. | At matched assumptions, compare the explicit loop against both existing modes and the 24-point matrix. Check all three extents, species recycle and purge, heat duties, dry CO₂ purity and downstream CO purity. Remove the old internal-boundary accounting for every flow now crossing an explicit port. Save, close, reopen and solve both new modes. |
| 5. Add flue-gas particulate equipment | Implement gas cyclone (#198) rating first, then baghouse (#200) and electrostatic precipitator (#205). For each selected method qualify its inputs, grade efficiency and pressure drop separately. Add venturi scrubber (#206) after droplet capture and a component-resolved slurry outlet exist. | For the cyclone, reproduce an independent grade curve and pressure-drop point at known geometry and loading. Vary gas rate and inlet dust size and measure outlet fines. Add a dusty flue-gas variant of step 4 with both a particulate limit and a CO₂ product specification. |
| 6. Add slurry separation, washing and drying | Implement hydrocyclone (#199), rotary vacuum filter (#201), centrifuge (#204), solids washer (#211), then dryer (#209). A specified split or cake moisture can ship first if labeled as a specification. Geometry rating needs qualified liquid properties, resistance, settling or drying-rate data as applicable. | Recover water and dissolved solute separately in filtrate and retained cake liquor. Close a wash circuit with liquor recycle. For drying, match water lost by the solids to water gained by the gas and include the evaporation duty. Extend the reacting flue-gas case with purge treatment for a full stress test. |
| 7. Add size change and solid formation | Implement crusher (#207) using a conservative breakage matrix. Add crystallizer (#203) yield for one qualified solid/liquid system, then size-dependent growth. Implement granulator (#210) with a calibrated population balance. Add equipment design modes after the corresponding rating model is verified. | Check crusher mass by constituent across all daughter bins. For crystallization, reconcile dissolved solute removed, dry crystals formed and heat released or absorbed against independent solubility and caloric data. For granulation, demonstrate mass conservation and size-distribution convergence on mesh refinement. Re-rate equipment at its calculated design point. |

## Acceptance status

| Step | Evidence in the current tree | Open scope and qualification |
|---|---|---|
| 1. Carry solids | Dry and mixed feeds, carrier-free products, zero-flow PSD, property reference checks, explicit fluid-only rejection and a fluid project regression are exercised in `particle_feeds` and the desktop suite. [Particle material streams](particle-material-streams.md) | Bulk or one specified common size mesh per population. |
| 2. Conserve and recycle | Constituent and size-class closure, retained liquid and energy checks, exchanged-bin residual rejection, and analytical mixer/splitter class flows are covered by the recycle and particle feed suites. [Independent scalar references](../validation/solids/references/README.md) | A mass-conserving remap between different meshes and its treatment of tails remain open. |
| 3. First separators | Solids separator #202 applies prescribed bulk recovery. Screen #208 applies a grade by size class. The locked report case gives 60% coarse recovery, and a changed feed with the same grades gives 40%. A zero coarse outlet has undefined PSD. [Particle tests and operating scope](particle-material-streams.md#specified-solids-separator-and-screen) | Predictive screen performance requires matched measured data. |
| 4. Reacting calcium | The explicit and combined circuits are compared on the 24-point matrix, with checks on carbonation, calcination and sulfation, species flows, stage duties and dry CO₂ and CO grades. [Calcium case results](../examples/stress-tests/calcium-looping.md) | Chemistry remains a screening calculation. Explicit sorbent is dry bulk and size-resolved sorbent is rejected. |
| 5. Gas particulate equipment | Cyclone #198 uses geometry-based screening. Baghouse #200, ESP #205 and Venturi #206 use specified grade and pressure loss. The reacting dusty and wet projects check rate and grade sensitivities, with captured wet solids and component-resolved slurry/mist. [Dry collection](dry-particulate-collection.md) · [Wet collection](wet-particulate-collection.md) | The aerosol grade and pressure screens missed their limits. An anchored dry loading correlation passes the held-out bulk and fines rows, and untuned fly-ash pressure passes only one of two endpoints. A matched dry grade/pressure rating and predictive baghouse, ESP, Venturi and mist rating remain open. |
| 6. Slurry separation, washing and drying | Hydrocyclone #199, rotary filter #201, centrifuge #204, washer #211 and dryer #209 use specified split, cake liquor, complete-mix washing or evaporation. Independent water and solute balances, dryer latent duty and the reacting wash recycle are exercised at two product grades and three fresh feed rates. [Slurry model scope and verification](slurry-purge-treatment.md) | Geometry-based separation, washing and drying-rate models remain open. |
| 7. Size change and formation | Crusher #207 has a conservative specified matrix and a bounded dolomite jaw-gradation rating. Granulator #210 re-rates a synthetic contact-time design and checks mass and mesh convergence. Crystallizer #203 checks binary KCl isothermal yield and signed duty for already-cooled brine, with optional geometric seed growth. [Size change and crystallization](solids-size-change.md) · [Physical size-change comparisons](../validation/solids/size-change-evidence/README.md) | The dolomite check qualified gradation interpolation for the source apparatus and feed. Crusher power and hardware sizing remain open. The glass-bead experiment rejected the constant-kernel granulator. Physical calibration, throughput and hardware sizing remain open. Whole-cooling duty, measured jacket heat transfer, growth kinetics, nucleation, dissolution and crystallizer design remain open. |

The desktop lifecycle regression opens, solves, saves, closes, reopens and
re-solves the two fluid examples, both modes of the six calcium-looping
variants and the standalone KCl example. It runs the editor with a headless
UI harness and uses the editor's file methods for opening and saving.

```sh
cargo test --workspace --locked --offline -j 3
cargo test --locked --offline -p thermo-desktop -p thermo-models -p thermo-solvers -p thermo-types --lib --bins --tests -j 3 --no-fail-fast
cargo test --workspace --locked --offline --doc -j 3
cargo test --locked --offline -p thermo-desktop --test ui solids_and_legacy_examples_reopen_current_and_resolve_in_desktop -j 3
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked --offline -j 3 -- -D warnings
julia --project=validation/julia validation/julia/check.jl
python3 validation/solids/references/generate.py --check
python3 validation/solids/crystal-evidence/compare.py
python3 validation/solids/size-change-evidence/check.py
```

The size-change comparison returns exit status 1 for the recorded physical
granulator rejection. [Comparison protocol](../validation/solids/size-change-evidence/README.md)

On 2026-12-07 in WSL, the desktop lifecycle regression passed all 15 projects.
Formatting, workspace Clippy with warnings denied, and the Git whitespace
check passed. The first offline workspace run passed 738 tests before
reaching a desktop placement test that assumed all energy outlets use the
bottom edge. The test now checks the carbonator's upper vessel-heat outlet
and lower gas-conditioning outlet. The desktop rerun and remaining workspace
targets passed 469 tests, including 196 desktop integration tests. Workspace
doctests passed. Two existing tests were ignored, a canvas performance
measurement and a water/1-butanol experimental comparison.

Julia 1.11.7 reproduced all six locked Clapeyron fixtures and
passed the enabled Rust comparisons. The scalar solids and dry
cyclone fixtures reproduced, and the independent KCl comparison passed. The
dolomite crusher passed both held-out settings. The granulator's physical
comparison reproduced the rejected glass-bead result.

## Engineering decisions that affect more than one step

- **Bulk versus particle information.** A bulk-only stream can enter a specified bulk separator. A screen or grade-rated cyclone needs a size distribution. Record the input basis and derive display fractions from the stored masses. Number-based input needs density, shape and a stated conversion method. Track moisture as retained liquid so it cannot also appear as free liquid.
- **Properties and energy.** Keep fluid flashes on the selected package. Obtain solid heat capacities, density and formation data through an explicit solid-property interface with validity ranges and a common enthalpy reference. Support a solids-only energy balance without requiring a carrier-fluid flash. Put phase formation, reaction generation and transfers between free and retained liquid into the audit exactly once. [Property model requirements](property-model-requirements.md)
- **Persistence and verification.** Use the existing project migration and result-fingerprint mechanisms. Test old projects, newly solved projects and edited inputs that make saved results stale. At each step verify the normal desktop path for input and inspection. Use small analytical tests for individual operations. For every new full stress scenario include an active reaction, a flowing recycle, multiple feed rates and product grades, and a native project round trip. [Stress-case requirements and examples](../examples/stress-tests/README.md)
- **Steady state first.** Silo filling and withdrawal, hopper discharge, pneumatic conveying and time-varying bed inventories need their own holdup, geometry or transport models and evidence. A carrier/particle stream enables those later developments. Cryogenic CO₂ freeze-out and precipitation from terminal fluids separately require qualified solid–fluid phase equilibrium for the relevant mixtures.
