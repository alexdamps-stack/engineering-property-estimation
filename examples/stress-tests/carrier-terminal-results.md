# Carrier terminal stress tests

Use a desktop build that includes the embedded terminal component data. Open
a project with **File > Open** and solve with **F5**. Each file starts at
10 t/h receipt. Change the feed rate for the other operating points, then solve
again. Use **File > Save as** to keep a run, and reopen the saved copy to inspect
the results. In the project stream table, read the overall mole fractions for
hydrogen purity and multiply the ammonia mole fraction by one million for
residual ammonia in ppm mol.

The feed's **Molar flow** field uses kmol/h in the saved Process metric unit
set. Enter 50.92372 / 101.84744 / 152.77116 for LOHC or
293.59057 / 587.18113 / 1174.36226 for ammonia.

| Project | Receipt sweep, t/h | Operating mode | H₂ target |
|---|---|---|---|
| [LOHC unloading](lohc-unloading.flowsheet.json) | 5 / 10 / 15 | Retain 80% of rich receipt and draw 20% for active dehydrogenation. The lean tank retains its output. | ≥99.9 mol% |
| [LOHC simultaneous](lohc-simultaneous.flowsheet.json) | 5 / 10 / 15 | Draw carrier at the full receipt rate while sending H₂ to the pipeline and backloading lean carrier. | ≥99.99 mol% |
| [Ammonia liquid priority](ammonia-liquid-priority.flowsheet.json) | 5 / 10 / 20 | Send 80% of receipt through the liquid export header and 20% to the cracker. | ≥99.9 mol% H₂ and ≤10 ppm mol NH₃ |
| [Ammonia cracker priority](ammonia-cracker-priority.flowsheet.json) | 5 / 10 / 20 | Send 30% through the liquid header and 70% to the cracker. | ≥99.99 mol% H₂ and ≤1 ppm mol NH₃ |

## Results at 10 t/h receipt

| Operating mode | H₂, mol% | NH₃, ppm mol | Product, mol/s | Reactor feed / recycle, mol/s | Extent without / with recycle, mol/s |
|---|---:|---:|---:|---:|---:|
| LOHC unloading | 99.933285 | — | 16.0569 | 7.6884 / 2.0302 | 4.0739 / 5.4604 |
| LOHC simultaneous | 99.994758 | — | 78.5976 | 38.4421 / 10.1511 | 20.3695 / 27.3022 |
| Ammonia liquid priority | 99.938133 | 6.7996 | 46.4515 | 42.2300 / 9.6088 | 12.2329 / 15.7926 |
| Ammonia cracker priority | 99.993681 | 0.6945 | 159.1738 | 147.8051 / 33.6310 | 42.8153 / 55.2741 |

Across each sweep, the unloading and liquid-priority recipes meet the lower
purity requirement. The simultaneous and cracker-priority recipes meet both.

## LOHC collection delay

The reactor runs at 575 K with 72% single-pass methylcyclohexane conversion
by C₇H₁₄ → C₇H₈ + 3 H₂. Condense the effluent, polish the knockout gas, and
return 93% of the rich fraction recovered from the knockout liquid. The
toluene-rich remainder enters the lean return tank. Compare **Reactor feed**
with **Fresh carrier draw** and **Recycle**. Read hydrogen quality at
**Hydrogen pipeline delivery**, downstream of the pressure letdown to 10 bar
absolute and the gas line.

Assume the lean return tank has 40 t of free capacity and collection stops for
eight hours. Use the steady **Lean carrier backloading** rate in simultaneous
mode or **Lean tank accumulation** in unloading mode. The normal draw fills
headroom after 40 t divided by the lean production rate in t/h. Once the tank
fills, continuing dehydrogenation requires lean-carrier removal. For a steady
cutback over the full delay, multiply the original rich draw by the lesser of
1 and 40 t divided by projected eight-hour lean production. Set the first
outlet fraction on **Rich-carrier dispatch** to 1 minus the reduced draw
divided by receipt. The cutback assumes the rich tank can accept the diverted
receipt reported in **Rich tank accumulation**.

At 5/10/15 t/h receipt, unloading adds 7.206/14.412/21.618 t to the lean
tank over eight hours. Simultaneous operation would add
36.030/72.059/108.089 t. At 10 and 15 t/h the tank would fill after 4.441
and 2.961 hours, respectively. Keeping the rich draw at 5.551 t/h for the
full delay fits the available lean headroom at either point.

## Ammonia shipping delay

The cracker runs at 590 K with 75% single-pass NH₃ conversion by
2 NH₃ → N₂ + 3 H₂. Recover unreacted NH₃ after cooling, return 92% of the
recovered stream and purge the balance. Read **Hydrogen product** for quality
and **Reactor feed** for the load including recycle.

Assume an eight-hour shipping delay, 50 t of free ammonia tank capacity and a
constant fresh cracker draw. Inventory gain equals receipt minus fresh cracker
draw, integrated over the delay. That is the liquid export flow times eight
hours when receipt stays at its scheduled rate. If the tank would fill, cap
receipt at the fresh cracker draw plus 6.25 t/h for the full delay. In a saved
copy, reduce receipt and update the dispatch split to keep the fresh cracker
draw at its original value.

At 5/10/20 t/h receipt, liquid priority needs 32/64/128 t of added tank
inventory after eight hours. At 10 and 20 t/h the tank would fill after
6.250 and 3.125 hours, respectively. Planned receipt limits are 8.25 and
10.25 t/h for those two points. Cracker priority needs 12/24/48 t and can
maintain scheduled receipt at all three points.

## Model scope and reproducibility

The scenarios use Peng–Robinson with explicit zero binary interactions,
prescribed reactor conversions and prescribed cleanup and carrier recovery
fractions. Both receipts are pure and enter pressurized tanks at 20 bar
absolute. The ammonia header uses a fixed screening density of 620 kg/m³.
The inventory exercises use a separate mass ledger with assumed headroom
and constant rates. The native tank unit solves steady-state flow and
energy balances. Tank heel, boil-off, berth scheduling, equipment sizing,
and cracking and carrier kinetics are outside these examples.

From the repository root, run

```sh
cargo test --locked -p flowsheet-project --test carrier_terminal_cases -- --nocapture
```

The test checks reaction stoichiometry, elemental closure, flowing recycle,
plant component and energy balances including reaction terms, delivery
quality, shipping-delay inventory and native project save/reopen.
The mass comparison accounts for the small difference in the independently
tabulated reactant and product molecular weights.
