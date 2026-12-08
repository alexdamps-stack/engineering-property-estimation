# Reacting flowsheet stress tests

Every stress-test flowsheet contains a chemical reaction and a material stream that returns unconverted reactant to the reactor. Each linked file opens at nominal feed. In the desktop simulator use **File > Open**, choose the file, and press **F5**. To keep a run, use **File > Save as**. Use **File > Open** to switch projects or **File > Exit** to close the editor. Reopen the copy to inspect the saved flowsheet and its results.

To open a project with the workspace build from the repository root, run

```sh
cargo run --locked -p thermo-desktop -- examples/stress-tests/ammonia-cracker-priority.flowsheet.json
```

## Terminal and carbon-utilization cases

Start with the CO₂ terminal to test a dispatch decision against both pipeline delivery and storage headroom. The table covers the nine fluid scenarios and the combined and explicit calcium-looping pairs. The four solids-treatment pairs are linked below. Use a desktop build from this revision for the terminal component records and solids equipment. Purity targets throughout are proposed exercise values.

| Scenario | Openable operating modes | Nominal calculated result |
|---|---|---|
| Liquid CO₂ receipt, pipeline export and methanation | [Export priority](co2-terminal-export.flowsheet.json) · [Utilization priority](co2-terminal-utilization.flowsheet.json) | At the same 20 mol/s receipt, pipeline deliveries are 16 and 7 mol/s. The methane products are 96.801 and 99.278 mol% CH₄. |
| Regasified LNG and synthetic methane send-out | [Base send-out](lng-sendout-base.flowsheet.json) · [Peak send-out](lng-sendout-peak.flowsheet.json) | Grid delivery rises from 51.25 to 121.30 mol/s. Methane falls from 97.983 to 96.509 mol% and line pressure loss rises from 0.523 to 2.926 kPa. |
| Wet flue-gas conditioning, CO₂ capture and CO production | [Dilute feed](flue-carbon-dilute.flowsheet.json) · [Rich feed and tighter polishing](flue-carbon-rich.flowsheet.json) | At 100 mol/s wet feed, the saved modes deliver 0.670 and 2.907 mol/s of product at 98.583 and 99.365 mol% CO. |
| Methanol synthesis, storage and dispatch | [Berth priority](methanol-standard.flowsheet.json) · [Pipeline priority](methanol-tight.flowsheet.json) | The terminal sends 25% or 80% of stabilized product through the line. Methanol purity is 99.588 or 99.858 mol%. |
| Condensate stabilization and flash-gas upgrading | [Standard](condensate-standard.flowsheet.json) · [Tight](condensate-tight.flowsheet.json) | Residue gas meets 86 or 89 mol% CH₄, respectively. |
| Wet reformate shift and hydrogen purification | [Standard](hydrogen-standard.flowsheet.json) · [Tight](hydrogen-tight.flowsheet.json) | Product meets 98.5 or 99.8 mol% H₂, respectively. |
| Kerosene finishing and pipeline changeover | [Direct dispatch](kerosene-direct.flowsheet.json) · [Skid-priority finishing](kerosene-finishing.flowsheet.json) | At 50 t/h, saleable flow is 48.438 or 46.891 t/h with 0.01700 or 0.00950 mass% residual olefin. |
| Sulfur-bearing flue gas and calcium looping | Explicit [Standard](calcium-looping-explicit-standard.flowsheet.json) / [Tight](calcium-looping-explicit-tight.flowsheet.json) · Integrated [Standard](calcium-looping-standard.flowsheet.json) / [Tight](calcium-looping-tight.flowsheet.json) | Nominal carbonator capture is 95.102% or 99.410%, with dry utilization-feed purity of 95.672 or 99.736 mol% CO₂. |
| LOHC import and carrier return | [Unloading](lohc-unloading.flowsheet.json) · [Simultaneous discharge and backloading](lohc-simultaneous.flowsheet.json) | At 10 t/h receipt, the hydrogen pipeline receives 99.933285 or 99.994758 mol% H₂. |
| Ammonia import, liquid dispatch and cracking | [Liquid priority](ammonia-liquid-priority.flowsheet.json) · [Cracker priority](ammonia-cracker-priority.flowsheet.json) | At 10 t/h receipt, residual ammonia in hydrogen product is 6.7996 or 0.6945 ppm mol. |

### Operating the terminal cases

**Liquid CO₂ terminal.** Receive 99.5 mol% CO₂ with 0.5 mol% N₂ at 260 K and 50 bar. From the buffer tank send 80% or 35% through a 3 km, 120 mm ID liquid line. Vaporize the balance, add H₂, and methanate it by CO₂ + 4 H₂ → CH₄ + 2 H₂O with 78% single-pass CO₂ conversion. Recover gas, recycle 25% or 40% of the reject to the reactor, and purge the balance. Cross 10/20/30 mol/s receipt with both modes by scaling H₂ with receipt (nominal 16/52 mol/s for export/utilization). Check ≥99 mol% CO₂ at pipeline delivery, 95/99 mol% CH₄ in the separate synthetic-gas product and outlet pressure above 99% of pipeline inlet pressure.

**Blocked-export exercise.** Assume 20 m³ of spare tank volume. If export stops for eight hours while receipt and utilization continue at their solved rates, required storage is blocked mass flow × 28,800 s ÷ 1,000 kg/m³. At nominal receipt export priority needs **20.24 m³**, exceeding headroom. Utilization priority needs **8.86 m³**. At 150% receipt those numbers become 30.36 and 13.28 m³. This is a separate inventory calculation using the steady-state export flow. The native tank solves a steady-state material and heat balance. The test assumes fixed hydraulic densities of 1,000 kg/m³ for liquid CO₂ and 785 kg/m³ for methanol.

**Warm LNG send-out.** Begin at the regasifier outlet, 310 K and 30 bar, with 50 mol/s of 98 mol% CH₄ in base operation or 120 mol/s of 96.5 mol% CH₄ in peak operation. N₂ is the balance. Blend recovered synthetic methane from a side train fed nominally with 1.5 mol/s CO₂ and 6 mol/s H₂. That train uses the same methanation reaction and recycles 25% or 40% of separator reject. Test 50/100/150% of both feed rates. Check 96 and 97 mol% CH₄ after the 2 km, 300 mm ID gas line and delivery pressure above 99% of inlet pressure. Base operation meets both purities. Peak operation meets the lower one. LNG unloading, cryogenic tank boil-off, rollover and vaporizer duty are outside the warm-gas boundary.

**Flue gas to carbon monoxide.** Cool wet feed at 1.12 bar from 410 to 305 K, remove condensate, and send a specified 90% of the remaining CO₂ to utilization. Add H₂ equal in molar flow to the CO₂ in the incoming wet gas. The reverse water-gas shift reactor converts 12% of its inlet CO₂ at 590 K by CO₂ + H₂ → CO + H₂O. Polish the product, return 25% or 40% of reject and purge the rest. Capture and polishing use prescribed component recoveries. To isolate feed effects, keep one polishing recipe fixed and cross **all three compositions** with 50/100/150 mol/s wet feed. Then repeat with the other recipe. Across the 18 combinations, the first recipe meets the 98 mol% CO target and misses 99%. The second meets both.

| Synthetic wet feed, mol% | CO₂ | H₂O | N₂ | O₂ |
|---|---:|---:|---:|---:|
| Dilute, oxygen-rich | 5 | 8 | 75 | 12 |
| Intermediate | 10 | 6 | 78 | 6 |
| CO₂-rich | 18 | 6 | 73 | 3 |

**Methanol terminal.** After synthesis and stabilization, pump product to 30 bar, pass it through a 300 K pressurized buffer and divide it between berth and pipeline delivery. The 1 km line has a 65 mm inside diameter. Compare the two delivery streams with total stabilized product after each throughput or feed-quality change. The pressure and geometry are screening assumptions.

**Kerosene terminal.** At 100 t/h, a 30-minute interface cut requires about 63.3 m³ against 40 m³ of assumed slop headroom. The 15-minute cut fits. The case guide covers all 24 combinations of modes, throughputs, feed grades and cuts. [Kerosene results and reproduction steps](kerosene-results.md)

**Calcium looping.** Cross wet-gas throughput with CO₂ concentration and sulfur loading; inspect recycled sulfate, sorbent makeup, calciner heat and CO product purity. At 5 mol% CO₂ and 500 ppm SO₂, standard-mode capture falls to 94.947%, below the 95% target. [Calcium-loop results and matrix](calcium-looping.md)

**Dry stack collection.** Solve [Dusty Standard](calcium-looping-dusty-standard.flowsheet.json) and [Dusty Tight](calcium-looping-dusty-tight.flowsheet.json) to exercise cyclone screening and specified baghouse and ESP performance with active calcium reactions and two flowing recycles. The cases vary fresh flue rate, inlet dust grades, the stack particulate limit and recovered dry CO₂ purity. [Inputs, validity and verification](../../docs/dry-particulate-collection.md)

**Cyclone catch size change.** Solve [Sized Standard](calcium-looping-sized-standard.flowsheet.json) and [Sized Tight](calcium-looping-sized-tight.flowsheet.json) to crush and agglomerate the dry cyclone catch. They retain the same reacting gas and calcium circuits and specify particle-count targets of 80% and 70% of the inlet count. [Inputs and re-rating checks](../../docs/solids-size-change.md)

**Wet stack collection.** Solve [Wet Standard](calcium-looping-wet-standard.flowsheet.json) and [Wet Tight](calcium-looping-wet-tight.flowsheet.json) to exercise Venturi particulate capture, water evaporation and liquor mist carryover. The cases vary fresh flue rate and check stack particulate limits of 5 and 1 mg/m³ and recovered dry CO₂ targets of 95 and 98 mol%. [Inputs, validity and verification](../../docs/wet-particulate-collection.md)

**Carrier terminals.** At 10 t/h receipt, simultaneous LOHC discharge fills 40 t of lean-carrier headroom in 4.44 hours if collection stops. Reducing the carrier draw to 5.551 t/h covers the full eight-hour delay. At the same ammonia receipt rate, cracker-priority operation delivers 99.993681 mol% H₂ with 0.6945 ppm mol NH₃. The carrier guide includes the reactions, recycle fractions, feed-entry units and delay calculations. [Carrier modes and reproduction steps](carrier-terminal-results.md)

For slurry handling, solve [Purge Standard](calcium-looping-purge-standard.flowsheet.json) and [Purge Tight](calcium-looping-purge-tight.flowsheet.json). The calcium purge train includes specified hydrocyclone, rotary filter, centrifuge, complete-mix washer and dryer models with a flowing wash liquor return. [Operating points and checks](../../docs/slurry-purge-treatment.md)

## Operating the original three process trains

**Methanol synthesis from dry syngas** is the clearest demonstration of the value of recycle. At 50 bar, mix fresh gas with recycled high-pressure knockout vapor. The reactor converts 25% of inlet CO at 510 K by CO + 2 H₂ → CH₃OH. Cool to 305 K, collect the crude liquid and purge part of the unconverted gas to limit methane accumulation. Return 30% of knockout vapor in standard service or 45% in tight service. Let the liquid down to 20 bar or 5 bar and flash at 310 K or 320 K, respectively, to remove dissolved light gases. Read **Stabilized methanol** for purity and the absolute **Crude condenser** duty for the cooling load. The feed contains methane as an inert. The reported purity is for this dry four-component system.

**Condensate stabilization and flash-gas upgrading.** Mix lean and rich feeds at 50 bar, chill to 244 K or 231 K, throttle to 15 bar and knock out condensate. Warm the liquid to 240 K or 235 K before a second flash at 6 bar. Recompress its flash gas to 15 bar, add makeup H₂ and convert 35% of the reactor inlet ethane at 550 K by C₂H₆ + H₂ → 2 CH₄. Cool the effluent to 315 K, return 20% to the reactor inlet and blend the remainder into the first separator's vapor. Read **Residue gas** after blending and the absolute **Cold box** duty. Increased chilling changes both the composition of the export gas and the amount of ethane available to the reactor.

**Shift conversion and hydrogen purification.** Mix wet reformate at 20 bar with recycled polisher reject. Convert 75% of reactor inlet CO at 510 K by CO + H₂O → CO₂ + H₂. Cool to 315 K, knock out water, then send the gas through bulk separation and polishing. For H₂/CH₄/CO₂/CO/H₂O, the bulk stage forwards 96/28/16/22/4% of the respective inlet component. The polisher sends 95/15/8/13/6% to product in standard service and 88/1.8/0.8/2.5/1% in tight service. Return 40% or 70% of polisher reject to the shift feed and purge the balance. Read **Hydrogen product** for quality and **Combined feed** at the bulk-stage inlet for load, after water removal.

All pressures are absolute. The reactors use prescribed single-pass conversions. The hydrogen separators use prescribed component recoveries. PR-BM is used for the condensate train and PR for the other two, with synthetic zero binary interactions. The targets and load ceilings below are proposed screening criteria. Purity is the overall product mole percentage of CH₄, CH₃OH or H₂, respectively.

## Nominal benchmarks

Reaction extent and recycle flow are in mol/s. Set the return divider's fraction to its first outlet to zero on a copy to reproduce the once-through comparison. Feed rate and all other settings stay fixed.

| Native project | Minimum / actual purity, mol% | Product, mol/s | Recycle, mol/s | Extent, once-through → recycle | Load / ceiling |
|---|---:|---:|---:|---:|---|
| [Condensate, standard](condensate-standard.flowsheet.json) | 86 / 86.142 | 118.406 | 0.327 | 0.0470 → 0.0540 | 523.1 / 700 kW cooling |
| [Condensate, tight](condensate-tight.flowsheet.json) | 89 / 89.156 | 114.603 | 0.843 | 0.2215 → 0.2546 | 662.7 / 700 kW cooling |
| [Methanol, standard](methanol-standard.flowsheet.json) | 99.5 / 99.588 | 3.961 | 11.901 | 3.2000 → 4.1281 | 447.3 / 535 kW cooling |
| [Methanol, tight](methanol-tight.flowsheet.json) | 99.8 / 99.858 | 4.662 | 20.985 | 3.2000 → 4.8283 | 527.6 / 535 kW cooling |
| [Hydrogen, standard](hydrogen-standard.flowsheet.json) | 98.5 / 98.806 | 35.148 | 1.838 | 1.9500 → 1.9881 | 51.872 / 56 mol/s bulk inlet |
| [Hydrogen, tight](hydrogen-tight.flowsheet.json) | 99.8 / 99.838 | 34.410 | 5.700 | 1.9500 → 2.0261 | 55.785 / 56 mol/s bulk inlet |

## Rate and feed-quality challenges

For each file, run the three feed rates below at the saved composition. For the fourth run, restore nominal rates and change the indicated feed composition. All compositions are mole percentages and feed rates are mol/s.

| Train | Low / nominal / high fresh feed | Nominal → upset composition | Tight setting on upset feed |
|---|---|---|---|
| Condensate | Lean 25/100/200, rich 5/20/40, pure H₂ 0.1625/0.65/1.30 | Lean CH₄/C₂H₆/C₃H₈/N₂/CO₂ from 88/6/3/2/1 to 80/9/8/2/1. Keep rich feed at 70/15/13/1/1. | 88.648 mol% CH₄, 836.3 kW cooling |
| Methanol | Syngas 10/40/80 | H₂/CO/CH₄ from 63/32/5 to 54/28/18 | 99.757 mol% CH₃OH, 542.3 kW cooling |
| Hydrogen | Wet reformate 13/52/104 | H₂/CH₄/CO₂/CO/H₂O from 68/14/5/5/8 to 60/21/6/5/8 | 99.741 mol% H₂, 56.358 mol/s bulk inlet |

At low and nominal rates both settings meet their own purity and load limits. At double rate they meet purity and exceed the load ceiling. At nominal rate with the upset feed, each standard recipe misses its own purity target and stays within the load ceiling. Each tight recipe misses both. For methanol, compare the gain in nominal reaction extent against the tight recipe's remaining cooling margin of 7.4 kW.

Run all ten scenarios (114 operating points plus once-through and cutback checks) from the repository root with

```sh
cargo test --locked -p flowsheet-project --test desktop_stress_cases --test kerosene_stress_cases --test calcium_looping_cases --test carrier_terminal_cases -- --nocapture
```

The test checks positive reaction extent, specified key-reactant conversion, elemental closure and recycle convergence. Across the plant boundary, each outlet component total must equal fresh input plus net chemical generation. Reported recovery divides the amount of the named component in its product by this available amount. Each of the twenty native project files is solved, saved and reopened during verification. The calcium-looping suite round-trips both nominal files and checks the full matrix separately.
