# CO₂–water liquid standard and humid-vapor screen (#286)

The native `Co2WaterLiquidWaterStandard` provides the compressed pure-liquid
water Gibbs energy, enthalpy, entropy, isobaric heat capacity, molar volume
and fugacity at **298.15–303.2 K and 100–600 kPa**. The existing reactive TP
solver continues to use its original G7-04 and ideal-vapor model. The new
standard is an isolated increment for the paired potential.

## Compressed liquid water

The evaluator uses IF97 Region 1 for the liquid and only the ideal part of
Region 2 to remove the source's native reference at 100 kPa. It applies the
temperature-dependent mapping

```text
g_w*(T,p) = g_IF97,liquid(T,p) - g_IF97,ideal(T,p°) + g_NASA7,ideal(T,p°)
```

with `p° = 100000 Pa`. The NASA7 pure-water ideal enthalpy and entropy are
zero at 298.15 K and 100 kPa. The IF97 equations use their published
specific gas constant and the embedded water molar mass when converted
to molar units. The fugacity follows from the difference between
`g_w*` and the engine's pure ideal-water Gibbs energy, divided by engine
`RT` and exponentiated with `p°`. It does not require a separate water
activity, vapor-pressure correction, or volume estimate for this pure
liquid standard. Pressure differentiation of `g_w*` gives the liquid
molar volume. Temperature derivatives give the sensible quantities and
transfer offsets on one reference. [IAPWS R7-97(2012), Eqs. (7), (16) and Tables 2, 5, 10](https://iapws.org/relguide/IF97-Rev.pdf)

The independent Python generator differentiates scalar Gibbs energies
numerically. It checks the unshifted Region 1 equation against the 300 K,
3 MPa verification values in the release and produces five in-envelope
reference states for the native analytical derivatives. The 3 MPa
calculation checks source transcription in Python. The native API confines
its region to the approved TP envelope, which lies entirely in IF97 Region 1.

Against the prior audit's selected NIST IAPWS-95 outputs at 600 kPa, the
mapped IF97 sensible rise from 298.15 to 303.2 K differs by **0.028 J/mol**
(budget 5). Across the two endpoints, the maximum volume difference is
**2.45 ppm** (budget 1500 ppm) and the maximum Cp difference is
**0.0072 J/(mol K)** (budget 2). The enthalpy difference cancels source
reference offsets. This closes the independently formulated pure-water
screen. These are equation comparisons. [NIST Chemistry WebBook](https://doi.org/10.18434/T4D303)

## Humid CO₂ vapor

The pressure virial screen computes `g^R = p B_mix(T,y)`, where
`B_mix = y_w²B_ww + 2y_w y_c B_wc + y_c²B_cc`. It uses the low-density
limit of IF97 Region 2 for `B_ww` from its terms linear in pressure,
Weiss for `B_cc` in 265–320 K, and Hellmann Eq. (10) for `B_wc` in
200–2000 K. This avoids applying Harvey–Lemmon's water fit below the
temperature range of the underlying fit data. Hellmann's independent
potential calculation compares explicitly against the Wheatley–Harvey
**2016 corrected** correlation. The Wheatley–Harvey erratum aligns the
reported results with the supplement potential. The screening model uses
Hellmann coefficients only for the cross term. EOS-CG and the virial
model are compared at the same T, p and measured or specified composition.
[IAPWS IF97, Table 11](https://iapws.org/relguide/IF97-Rev.pdf) ·
[Weiss](https://doi.org/10.1016/0304-4203(74)90015-2) ·
[Hellmann](https://doi.org/10.1016/j.fluid.2018.11.033) ·
[Wheatley–Harvey erratum](https://doi.org/10.1063/1.4967488)

Volume, both ln φ values, residual enthalpy and residual Cp come from
the same pressure-virial potential. The independent EOS-CG comparator
solves the low-density pressure root using the repository's published
H₂O–CO₂ and pure-component residual Helmholtz terms and differentiates
the scalar residual Gibbs energy at fixed pressure. It uses residual
functions only, so the EOS-CG legacy ideal offsets never enter the
comparison. This is an offline homogeneous-model screen at five points
in **298.15–303.2 K, 100–600 kPa, and 0.005–0.010 water mole fraction**.
The numerical derivative stencils lie within the source formulations'
ranges. The comparison exercises sampled gaseous states and neither
qualifies the full composition range nor extends the registered EOS-CG
flowsheet package. [EOS-CG-2021](https://doi.org/10.1007/s10765-023-03263-6)

| Quantity | Maximum difference from EOS-CG | Screen budget |
|---|---:|---:|
| Water ln φ | 0.011052 at 298.15 K, 600 kPa, y_w = 0.005 | 0.010 |
| CO₂ ln φ | 0.000274 | 0.010 |
| Residual enthalpy | 11.44 J/mol | 30 J/mol |
| Residual Cp | 0.356 J/(mol K) | 0.5 J/(mol K) |
| Relative molar volume | 0.0723% | 0.5% |

Four comparisons pass all budgets. The water fugacity difference at
the cold, high-pressure corner exceeds its budget. Halving the derivation
steps changes the largest casewise ln φ differences by less than
7 × 10⁻¹³ and preserves the pass/fail results. The difference is between
models. The corner has no measured fugacity coefficient in the fixture.

**Measured dew point.** One Meyer–Harvey Table 2 row lies inside the
envelope at 303.14 K and 500.2 kPa. The screening liquid combines the
IF97 water standard with the earlier Weiss 1 atm CO₂ standard, its
constant-volume pressure adjustment, and the same reduced carbonate
equations. Matching both volatile fugacities with the virial vapor
predicts `y_w = 0.00889667` against measured `0.0088966`. The relative
difference is **0.000735%** against the isotherm's published **0.75%**
expanded uncertainty. This single phase-composition observation tests
the paired equilibrium at the dew point. It supplies neither an enthalpy
observation nor an independent decomposition of the gas and liquid
fugacity errors. [Meyer and Harvey, Tables 2 and 5](https://doi.org/10.1002/aic.14818)

## Evidence boundary and stopping point

The scoped source search found the Meyer–Harvey phase-composition row
and no independent matching coupled thermal record. The original
Wheatley–Harvey derivation of cross Joule–Thomson coefficients from
mixture calorimetry starts above 363 K. The Gernert EOS-CG evidence
catalog places its compiled CO₂–water excess enthalpies at 323 K or
higher. The Koschel ThermoML archive gives dissolution heat at 323.1
and 373.1 K. Zenodo GasBrineBench remains a source index. Its compilation
license leaves the original study terms distinct.
[Wheatley–Harvey Table IV](https://doi.org/10.1063/1.3574345) ·
[Gernert, §6.3](https://trc.nist.gov/refprop/Documents/Humid_Gases_and_CCS_Mixtures_Gernert.pdf#page=124) ·
[Koschel ThermoML record](https://trc.nist.gov/ThermoML/10.1016/j.fluid.2006.06.006.html) ·
[GasBrineBench](https://doi.org/10.5281/zenodo.22834145)

**PH and package registration remain disabled.** Resume when there
is a traceable in-envelope mixture caloric reference with absolute
temperature and pressure, gas and dissolved composition, and declared
enthalpy endpoints or offsets. It must cover the humid gas residual
enthalpy or a measured heat of phase transfer or mixing with sufficient
state data to calculate it on the common water/CO₂ reference. A point
near the cold, high-pressure boundary would also resolve the water
fugacity discrepancy. Additional thermal or VLE points across the
intended phase-crossing interval are needed to bound whichever
humid-vapor formulation is adopted. Fix the mixture property and
energy acceptance budgets from those sources before comparing. The
current fixture budgets govern only the stated component and model
screens. Once the coupled basis passes, verify the phase-crossing
TP-to-PH inversions, apparent component and energy closure and project
save/reload.

The fixture retains isolated numerical source parameters and the
transformed numerical dew-point row with attribution and exact locators.
The IAPWS release and journal tables remain at their sources. The
existing NIST IAPWS-95-derived values and notes on their extraction are
linked through the preceding audit inputs. The EOS-CG source parameter
file and its upstream provenance remain in the repository. No new
third-party executable or dataset archive is required.

## Verification commands

```sh
python3 validation/electrolytes/check-reactive-co2-water-standards.py --check
python3 validation/electrolytes/audit-reactive-co2-water-calorics.py --check
python3 validation/electrolytes/generate-reactive-co2-water-reference.py --check
python3 validation/consolidate-tolerances.py
cargo fmt --all -- --check
cargo test -p thermo-models --locked --test co2_water_liquid_water
cargo test -p thermo-solvers --locked --test reactive_co2_water
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
julia --project=validation/julia -e 'using Pkg; Pkg.instantiate()'
julia --project=validation/julia validation/julia/check.jl
```

Use the locked Julia environment with Julia 1.11.7 for the standard
Clapeyron check. The new Python screen supplies the independent IF97
and humid-component evidence.
