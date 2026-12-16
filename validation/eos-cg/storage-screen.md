# Fresh-water storage screen

The binary screen combines the EOS-CG-2021 CO₂-rich phase, the IAPWS IF97
compressed-water standard and the IAPWS G7-04 CO₂ Henry standard. The CO₂
pressure term integrates the McBride-Wright partial molar volume from water
saturation to total pressure. The part below the source fit’s nominal
15 MPa lower limit is an extrapolation. Ideal mole-fraction mixing in the
aqueous phase accounts for solvent dilution. This screen targets molecular
partitioning and mixing heat. The native knockout package keeps its
308.15–318.15 K and 0.49–2.001 MPa TP/PH limits.
[IAPWS G7-04](https://iapws.org/relguide/HenGuide.pdf) ·
[McBride-Wright et al.](https://doi.org/10.1021/je5009125)

The independent Decimal implementation solves both fugacity equalities
and rechecks the solution with a finer density scan and derivative step.
It limits the CO₂-rich search to mechanically stable exterior roots,
selects by fixed-composition Gibbs energy, and uses the binary lever rule.
This tests the existence and numerical closure of a candidate tie line
between the two prescribed phase models. Stability against additional
phases and finite-concentration aqueous activities still needs evidence.

## Measured phase compositions

The 15 paired Hou measurements span 323.15–373.15 K and 2.426–17.533 MPa
absolute. The modeled aqueous CO₂ differs by −5.5% to +7.1% and falls within
the reported composition uncertainty at 6 of 15 points. The modeled
CO₂-rich water runs 1.3–14.9% high, outside the reported composition
uncertainty at every point. The paired fugacity residuals at the measured
compositions are also in the report. The water log residual
`ln(f_rich / f_aqueous)` ranges from −0.136 to −0.013. This measures
disagreement of the combined model.
Some Hou observations may overlap the source EOS regression data.
[Hou et al., Table 1](https://doi.org/10.1016/j.supflu.2012.11.011)

| T (K) | p (MPa) | Measured aqueous CO₂ (mol%) | Modeled (mol%) | Measured CO₂-rich water (ppmv) | Modeled (ppmv) |
|---:|---:|---:|---:|---:|---:|
| 323.15 | 2.980 | 0.901 | 0.895 | 5070 | 5561 |
| 323.15 | 10.021 | 2.054 | 1.967 | 4030 | 4632 |
| 348.15 | 10.167 | 1.593 | 1.578 | 8050 | 8832 |
| 373.15 | 10.235 | 1.365 | 1.362 | 17470 | 18384 |
| 373.15 | 17.070 | 1.872 | 1.770 | 17120 | 17674 |

Two later water observations around 373.27 K show the same bias, +5.2%
at 4.71 MPa and +8.8% at 15.09 MPa. The three aqueous observations from
the same study differ by −2.4% to −7.8%. Each phase uses its own reported
temperature and pressure. The comparison uses the lower and upper
pressures and omits the study’s 10 MPa calibration data. The hottest
measurements lie just above the 373.1 K limit of the original neutral
standard screen, so they are offline diagnostics.
[Sanchez-Vicente and Trusler, Table 6](https://doi.org/10.3390/en15113936)

All modeled CO₂-rich phase compositions for the paired observations
exceed the public homogeneous root limit of 0.001 mole fraction water.
For example, at 323.15 K and 10.021 MPa the predicted aqueous loading is
1.114 mol/kg water. That exceeds the 1 mol/kg limit of the reduced
carbonate catalog. The seven Koschel saturation estimates fall within
their reported expanded uncertainties, but those estimates come from
the calorimetric breaks and provide a different check from the directly
sampled compositions.
[Koschel et al., ThermoML](https://trc.nist.gov/ThermoML/10.1016/j.fluid.2006.06.006.html)

## Finite-feed heat of mixing

The comparison uses pure compressed water and real pure CO₂ inlets at
the measured temperature and total pressure. It subtracts their weighted
enthalpies from the equilibrated outlet enthalpy in joules per mole of
total feed. The same Gibbs potentials used for the fugacity standards
supply their enthalpies. The script checks the component and energy
identities separately. It compares two selected points per in-range
pressure series, one below the measured calorimetric break and one
above it. The model puts all seven lower feeds in liquid and all seven
upper feeds in two phases. The 373.1 K high-pressure heat series is
reported at 19.50 MPa.
Its saturation estimate is reported at 19.47 MPa and is evaluated there.
[Koschel et al., Tables 1–3 and ThermoML series 1–2](https://trc.nist.gov/ThermoML/10.1016/j.fluid.2006.06.006.html)

Twelve of 14 finite-feed heats fall within the archived expanded
uncertainties. The two outside the intervals are at 323.1 K. At 5.10 MPa
and overall CO₂ mole fraction 0.0208, the model gives −175.1 J/mol feed
versus −189.6 ± 5.8 J/mol. At 10.53 MPa and overall fraction 0.0120, it
gives −95.2 J/mol versus −86.9 ± 3.8 J/mol. Heat agreement alone leaves the
measured water bias unresolved. The evidence supports continued wet-root
and aqueous-model qualification before exposing a storage TP/PH option.

## Offline reproduction

Use CPython 3.14.4 from the repository root.

```sh
python3.14 -B validation/eos-cg/compare-storage.py --check
cargo test --locked -p thermo-solvers --lib eos_cg_roots
```

[Observations](storage-observations-v1.json) records the source rows and
units. [The frozen report](storage-screen-v1.json) records the exact
calculations, pressure roots and input hashes. Optionally add
`--thermoml /path/to/koschel.json` with the original
archive file to check the Koschel extract against its pinned SHA-256.
To write a new candidate for review, substitute `--output /tmp/ccs-storage.json`
for `--check`.

The largest log-fugacity residual along the 27 modeled tie lines is
6.4 × 10⁻²⁰ in Decimal arithmetic. The Rust test exercises the internal
homogeneous selector at those same fixed compositions and checks root
counts, density, stiffness, fugacities and calorics using the existing
root tolerances. The public gas and equilibrium limits remain in force.
