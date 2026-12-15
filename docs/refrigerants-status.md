# Pure refrigerant cycles and package status

Choose **Pure-Refrigerant** with exactly one component, `carbon-dioxide` (R744)
or `ammonia` (R717). Search for R744 or R717 in the component picker.
The desktop example **Pure refrigerant cycle** has two
operating modes. You can also open a project below and press **F5**. Try
changing compressor efficiency while holding both pressures and suction
temperature fixed. Lower efficiency increases power and discharge temperature.
The cooling duty stays fixed because the valve inlet and evaporator outlet
states are specified.

## Example results

Each project passes 1 kg/s through a compressor, a gas cooler or condenser,
an isenthalpic valve and an evaporator. Both have 5 K suction superheat, 75%
isentropic efficiency and a 308.15 K high-side cooler outlet. The examples
specify suction at the inlet and check the return state at the outlet. This
is one pass around the cycle without an iterative recycle. The pressure
levels and evaporating temperatures differ, so use each COP for its own case.

| Quantity | [Transcritical CO₂](../examples/r744-refrigeration.flowsheet.json) | [Ammonia](../examples/r717-refrigeration.flowsheet.json) |
|---|---:|---:|
| Suction / discharge pressure (MPa absolute) | 2 / 9 | 0.29 / 1.55 |
| Suction temperature (K) | 258.647 | 268.096 |
| Discharge temperature (K) | 391.419 | 425.745 |
| Compressor shaft power (kW) | 93.890 | 337.640 |
| Evaporator duty (kW) | 144.117 | 1096.906 |
| Cooling COP, duty / shaft power | 1.535 | 3.249 |
| Valve outlet vapor fraction | 0.51016 | 0.16362 |

[Project tests](../crates/flowsheet-project/tests/refrigerants.rs) verify each
stream flow, suction and return pressure and enthalpy, constant valve enthalpy,
energy closure within 0.001 W, saved results and a repeat solve after reload.

## State calculations

The native Rust package uses the pure-fluid Helmholtz equations in the
[existing coefficient inventory](../data/EOS-CG-2021-NOTICE.md). It evaluates
each fluid with its own gas constant and ideal terms. Mixture departure terms,
binary parameters and cubic models are absent. Keep inlet and outlet
enthalpies and entropies on the same reference.

| Fluid | Source and reference | Absolute pressure for TP, PH and PS | Saturation temperature |
|---|---|---|---|
| R744 | [Span and Wagner](https://doi.org/10.1063/1.555991), R = 8.31451 J/(mol K). Saturated liquid at 273.15 K has h = 200 kJ/kg and s = 1 kJ/(kg K). | 0.55 MPa through saturation at 303.15 K (about 7.214 MPa), and 7.6–14 MPa | 220–303.15 K |
| R717 | [Gao et al.](https://doi.org/10.1063/5.0128269), R = 8.314462618 J/(mol K). Ideal Helmholtz constants −6.59406093943886 + 5.60101151987913 τ. | 0.03 MPa through saturation at 363.15 K (about 5.116 MPa) | 220–363.15 K |

TP, PH and PS use 220–500 K or a narrower project interval. The CO₂ pressure
gap excludes the immediate critical region. The package excludes solids,
mixtures, metastable branches, viscosity and thermal conductivity. It reports
phase density, molar volume, Z, ln φ, enthalpy, residual enthalpy, entropy,
Cp, Cv and speed of sound. Caloric and acoustic properties are per phase.

Saturation solves equal pressure and chemical potential on mechanically
stable outer density branches. Rounded HEOS density estimates only initialize
the iteration. The solver checks positive latent heat and a log fugacity
residual below 10⁻⁹. Pressure inversion uses the Clapeyron slope. Bubble and
dew states coincide in temperature and pressure for a pure fluid.

At coexistence, temperature and pressure alone leave quality undetermined.
Use an explicit liquid or vapor root for an endpoint, or PH or PS for a
specified mixture enthalpy or entropy. The latter use the lever rule and omit
zero-amount phases. Pure-fluid mole and mass qualities are identical.
Outside coexistence the solver uses a bracketed density inversion, then
Cp or Cp/T for temperature inversion.

## Published operating points

The [benchmark tests](../crates/property-packages/tests/refrigeration_benchmarks.rs)
apply a 5% relative engineering target to each reported comparison. The
first study compares simulations. The other two reconstruct reported
measurements. None establish a general prediction error or compressor
electrical efficiency.

### Transcritical CO₂ design comparison

[Zhang et al., Table 1 and equations 1–10](https://www.mdpi.com/1099-4300/16/11/5919)
compare a throttle and an expander with and without internal heat exchange.
The test uses saturated vapor at 5 °C leaving the evaporator and 40 °C at
the gas cooler exit. It calculates compressor efficiency from the pressure
ratio using equation 4. Internal exchanger effectiveness and expander
isentropic efficiency are each 0.8 when present. The test scans 7.6–14 MPa
in 0.1 MPa steps and maximizes cooling divided by net work, crediting any
expander output. The published optimum pressures are held out of the scan.

| Cycle | Best pressure, published / computed (MPa) | Cooling / compression / recovery, computed (kJ/kg) | COP, published / computed |
|---|---:|---:|---:|
| Valve | 9.8 / 9.8 | 111.13 / 49.32 / 0 | 2.259 / 2.253 |
| Valve with exchanger | 9.5 / 9.5 | 148.59 / 61.59 / 0 | 2.416 / 2.413 |
| Expander | 9.4 / 9.3 | 109.72 / 45.17 / 11.43 | 3.253 / 3.252 |
| Expander with exchanger | 9.2 / 9.3 | 150.16 / 59.43 / 7.81 | 2.910 / 2.909 |

At these conditions internal heat exchange raises COP with the valve and
lowers it with the expander. The largest relative discrepancy is 2.98% in
cooling for the expander alone. For the last case the paper gives 9.2 MPa
in Table 1 and 9.3 MPa in Table 2. The test retains the Table 1 comparison.
The expander calculation uses the property package directly. The desktop
examples use valves.

### CO₂ / ammonia cascade freezer

[Dopazo and Fernández-Seara, Table 3 and equations 7–19](https://archive.ammonia21.com/files/pdf_768.pdf#page=6)
report a freezer at −50 °C. For CO₂ use 682 / 2127 kPa and 124.4 kg/h.
For ammonia use 182 / 1158 kPa and 1.23 L/min converted at the liquid
outlet density. Suction superheat is 15 K, subcooling is 0.34 / 4.74 K
and reported indicated efficiencies are 0.579 / 0.588. Cooling ends at
saturated vapor, excluding line superheat. Ammonia jacket cooling is
2.822 kW from 900 kg/h of water heated from 26.2 to 28.9 °C.

| Quantity | Reported | Calculated | Difference |
|---|---:|---:|---:|
| Freezer cooling (kW) | 9.45 | 9.451 | +0.01% |
| CO₂ condenser (kW) | 13.2 | 13.152 | −0.37% |
| Ammonia evaporator (kW) | 13.5 | 13.828 | +2.43% |
| Ammonia condenser (kW) | 17.2 | 17.556 | +2.07% |
| CO₂ COP | 2.40 | 2.405 | +0.21% |
| Ammonia COP | 2.14 | 2.188 | +2.24% |
| System COP | 0.92 | 0.922 | +0.23% |

All three COPs use reported electrical powers of 3.93 and 6.32 kW.
Calculated indicated powers are 3.218 and 6.112 kW. The two sides of the
cascade exchanger differ by 0.676 kW at the measured flows. Holding the end
states fixed and equating the exchanger duties independently gives **1.170
L/min** ammonia liquid, 4.89% below the reported flow. The table retains
the measured flow.

### Industrial ammonia heat pump

[Passamonti et al., Table 6](https://re.public.polimi.it/bitstream/11311/1277971/2/HP%20overview%20%20Arianna%201-s2.0-S0140700724002706-main.pdf#page=10)
provides a separate water-side check. For 71 m³/h at the inlet, 45.1 to
50.3 °C and 100.3 kW measured shaft power, the calculated heating load is
424.39 kW against 425 kW and heating COP is 4.231 against 4.23. Both
water calculations use IF97 at an assumed 101325 Pa. This check covers the
reported heat and power boundary only. It cannot validate the ammonia states.

## Independent numerical comparison

[CoolProp HEOS](https://coolprop.org/fluid_properties/fluids/Ammonia.html)
is a separate implementation of the same reference equations. The
[generator](../validation/refrigerants/reference.py) records its input and
fluid hashes. It uses no Rust output. CoolProp is only needed to regenerate
the reference. Compare the candidate separately before updating any data.

```sh
python -m pip install CoolProp==8.1.0
python validation/refrigerants/reference.py > heos-candidate.json
git diff --no-index validation/refrigerants/heos-v1.json heos-candidate.json
cargo test --locked -p property-packages --test refrigerants --test refrigeration_benchmarks -- --nocapture
cargo test --locked -p flowsheet-project --test refrigerants -- --nocapture
cargo run --locked -p thermo-cli -- examples/refrigerant-r744-valve.json
```

[Property tests](../crates/property-packages/tests/refrigerants.rs) compare
12 saturation and 10 single-phase states with a relative tolerance of 10⁻⁷
and unit floor. HEOS 8.1.0 uses R = 8.3144598 J/(mol K) for ammonia.
At equal temperature and density, pressure, molar enthalpy, entropy and heat
capacities scale by the ratio of gas constants, and sound speed by its
square root. The fixture retains raw HEOS results. The two flowsheet tests
compare at the same physical pressures without scaling, within 5 × 10⁻⁶
relative. Additional tests cover differential identities, entropy and
enthalpy inversion, saturation endpoints and invalid inputs.
