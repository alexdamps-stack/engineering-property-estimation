# Venturi wet particulate collection

The Solids palette offers **Venturi scrubber** (#206, traced X8034), representing a Venturi with downstream mist separation. Connect flowing vapor with dry dust to **gas in** and a separate, particle-free water-based liquid to **liquid in**. **Gas out** contains the treated vapor, residual fly ash and any unrecovered liquor mist. **Slurry** carries the captured dry classes with a separately inspectable free liquid. The optional **duty** port reports the duty at the prescribed common outlet temperature.

Enter an operating-point gas pressure drop, one net dry mass capture fraction per size bin, droplet recovery, wash-water evaporation fraction and outlet temperature. The size edges must match each flowing dust population exactly. Net grade is the fraction recovered to slurry after mist separation. It applies directly to each dry constituent and class. Enter grade and pressure loss for the same equipment boundary and operating point. The unit subtracts the entered drop from the inlet gas pressure. Gas and slurry leave at the same pressure, which must be positive and at or below the scrubbing-liquid supply pressure.

The specified fraction of inlet wash water transfers to the vapor. For each liquid component, the prescribed droplet recovery drains that fraction of the remaining liquor to slurry. Unrecovered liquor leaves in a separate retained-liquid population named **Venturi liquor mist**. The gas volume used for the dry fines concentration excludes mist. The vapor at the inlet and outlet and the liquid feed, slurry liquor and mist must each be single phase within the selected package's evaluable domain. The duty is the total outlet enthalpy flow minus total inlet enthalpy flow, including the evaporation and sensible heat. A negative duty is heat removal.

## Evidence and model scope

The grade, pressure loss and droplet and water transfer are specifications. Changing flow leaves those entered values fixed. Use measurements or vendor-supplied values matched to the equipment and flow. The EPA pilot comparison documents geometry and condition dependence and shows that the original Calvert pressure equation systematically overpredicts for the Wen and Uchida apparatus. Predictive grade, hydraulic loss, droplet-size response, evaporation, gas absorption and solids dissolution require separate models and matched evidence. [EPA Venturi Scrubber Performance Model, Chapter 4](https://nepis.epa.gov/Exe/ZyPURL.cgi?Dockey=91016WNN.TXT)

## Native reacting wet-stack cases

Start with [Wet Standard](../examples/stress-tests/calcium-looping-wet-standard.flowsheet.json) or [Wet Tight](../examples/stress-tests/calcium-looping-wet-tight.flowsheet.json). The stack branch cools carbonator off-gas, introduces three fly-ash bins and sends the gas to the Venturi. The separate utilization train carries out reverse water-gas shift and returns unconverted gas. The calcium circuit circulates solid sorbent through carbonation, sulfation and calcination.

| Operating recipe | Fresh wash at nominal flow | Net capture in 0–4 / 4–16 / 16–48 µm bins | Droplet recovery | Wash water vaporized | Gas loss | Acceptance targets |
|---|---:|---|---:|---:|---:|---|
| Standard | 6 mol/s | 95 / 99 / 99.7% | 99.8% | 15% | 2.2 kPa | Stack fines below 5 mg/m³, dry recovered CO₂ at least 95 mol% |
| Tight | 8 mol/s | 99 / 99.9 / 99.95% | 99.95% | 18% | 4.1 kPa | Stack fines below 1 mg/m³, dry recovered CO₂ at least 98 mol% |

The stack is conditioned to 410 K before ash addition, and the Venturi outlets are fixed at 350 K. The wash enters at 300 K and 112 kPa absolute with 1 ppm mol dissolved CO₂ as a tracer. Wash CO₂ stays in the liquor and appears in both slurry and mist. Recipes and targets are synthetic. At 75 and 125 mol/s fresh flue feed, scale fresh ash, CaO, H₂ and wash flow from their 100 mol/s values by the same factor. Dust is reported in actual cubic metres of outlet vapor at its solved pressure and temperature.

| Nominal result | Standard | Tight |
|---|---:|---:|
| Stack fines, mg/m³ | 2.337609 | 0.880464 |
| Dry recovered CO₂, mol% | 95.6718 | 99.7356 |
| Water evaporated, kg/s | 0.016214 | 0.025942 |
| Stack liquor mist, kg/s | 0.000184 | 0.000059 |
| Slurry liquor, kg/s | 0.091694 | 0.118121 |
| Duty into Venturi, kW | −105.692 | −51.238 |

The project tests solve all six combinations and check the grade by bin, pressure loss, water and dissolved CO₂ routing, energy, reaction extents, recycle closure, and plant material balances including signed chemical generation. Both projects are saved with results, reopened and recalculated. The desktop test edits a grade field, solves, saves and reopens the project and recalculates through **F5**.

```sh
cargo test --locked -p flowsheet-project --test wet_collection_cases -- --nocapture
cargo test --locked -p thermo-desktop --test ui wet_collection_project_opens_solves_saves_and_recalculates_in_desktop
```
