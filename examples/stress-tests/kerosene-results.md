# Kerosene finishing and pipeline changeover

Open [Direct dispatch](kerosene-direct.flowsheet.json) or [Skid-priority finishing](kerosene-finishing.flowsheet.json) in Flowsheet Simulator and press **F5**. Both files start at 50 t/h of combined fresh kerosene. Save a solved copy with **File > Save as** and reopen it to inspect the results.

| Saved mode | On-spec bypass | Off-spec skid feed | Olefin in skid feed | Single-pass conversion | Interface cut |
|---|---:|---:|---:|---:|---:|
| Direct dispatch | 45 t/h | 5 t/h | 0.50 mass% | 75% | 15 min |
| Skid-priority finishing | 5 t/h | 45 t/h | 2.00 mass% | 99.5% | 30 min |

The bypass carries 0.005 mass% olefin. The skid uses 1-dodecene (C₁₂H₂₄) for the tracked olefin and n-dodecane (C₁₂H₂₆) for saturated kerosene. Hydrogenation consumes one mole of H₂ per mole of olefin converted. The 480 K reactor feeds a separator at 310 K and 10 bar absolute. The separator sends its liquid to **Dispatch blend**. The gas splitter routes 40% of the vapor through the **Hydrogen recycle** block and purges 60%. The blend traverses a level, 1 km pipeline with a 250 mm bore and a Darcy friction factor of 0.022.

## Run the stress points

- For each file, cross 25, 50 and 100 t/h of combined fresh kerosene with 0.50 and 2.00 mass% olefin in **Off-spec kerosene**. Keep the saved bypass share and bypass composition. To set a feed composition on a molar basis, divide each mass fraction by its molar mass and normalize the two results. Use 168.3190 g/mol for 1-dodecene and 170.3348 g/mol for n-dodecane. To get mol/s, sum the two original mass fractions divided by their respective molar masses in kg/mol and multiply by the feed flow in kg/s.
- Scale **Hydrogen makeup** with the off-spec feed mass flow. Use 0.12 mol/s of H₂ per mol/s of n-dodecane-equivalent skid feed, or 0.97847 and 8.80619 mol/s at 50 t/h total for direct and finishing, respectively.
- Read the 1-dodecene content in **Saleable kerosene** in mass percent and compare with both 0.10 and 0.02 mass%. From molar output, calculate mass% as 100 × 1-dodecene mole fraction × stream molar flow × 0.168319 kg/mol ÷ stream mass flow in kg/s. If the selected limit is exceeded, put the retained flow on quality hold in the exercise.
- Test both cuts in each mode by setting the **Interface cut** fraction to its first outlet to 0.03125 for 15 minutes or 0.06250 for 30 minutes. These fractions average the cut over an eight-hour campaign. Slop volume is **Pipeline delivery** mass flow × cut duration ÷ 790 kg/m³. Average saleable throughput is the line mass flow × the fraction of the campaign outside the cut. Compare the inventory with 40 m³ of assumed free space.

## Solved results

| Saved mode | Pipeline delivery (t/h) | Average saleable flow (t/h) | Product olefin (mass%) | Slop (m³) | Pressure loss (kPa) |
|---|---:|---:|---:|---:|---:|
| Direct dispatch | 50.0009 | 48.4384 | 0.01700 | 15.823 | 4.459 |
| Skid-priority finishing | 50.0168 | 46.8908 | 0.00950 | 31.656 | 4.462 |

At nominal feed, the direct and finishing reaction extents are 0.03094 and 1.47785 mol/s, respectively. Their recycle flows are 0.5665 and 4.2991 mol/s at 99.993 mol% H₂. Purge flows are 0.8498 and 6.4486 mol/s.

Across 25–100 t/h, direct dispatch delivers 0.01700 or 0.05450 mass% olefin with the 0.50 or 2.00 mass% skid feed, respectively. Both grades meet the 0.10 mass% limit. The richer grade exceeds the 0.02 mass% limit. Finishing delivers 0.00275 or 0.00950 mass%, meeting both limits with either feed.

The 30-minute cut at 100 t/h needs about 63.3 m³, exceeding the assumed headroom by 23.3 m³. All other throughput and cut combinations fit. At 100 t/h the 15-minute cut needs about 31.7 m³.

The project uses a PR molecular surrogate with zero binary interaction parameters and prescribed conversion. The steady-state tank passes the averaged interface flow through to the inventory boundary. The cut duration and headroom are external accounting assumptions. Interface dispersion, tank filling dynamics, catalyst kinetics and the remaining fuel quality specifications fall outside the exercise.
