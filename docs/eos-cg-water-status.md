# EOS-CG-2021-Water knockout

Select **EOS-CG-2021-Water** with carbon dioxide and water in either component
order. The package computes molecular vapor–liquid equilibrium at
308.15–318.15 K and 0.49–2.001 MPa absolute. TP covers pure feeds, single-phase
mixtures and overall compositions between the two equilibrium endpoints.
PH inverts the same TP enthalpy over the selected temperature interval.
Pure CO₂ is gas and pure water is liquid across that interval. Neither pure
component encounters saturation within these bounds.

The homogeneous vapor operation spans 303.15–445 K and 0.15–2.001 MPa
absolute with up to 4 mol% H₂O. It evaluates a prescribed composition on
the low-density branch, including metastable states. The homogeneous liquid
uses the TP/PH pressure and temperature bounds and up to 1 mol% CO₂.
Fugacity coefficients are available for both phases. PS, saturation searches,
three-phase flash, reaction formation properties and transport return
`UnsupportedCapability`.

## Formulation and phase selection

The vapor uses the native EOS-CG-2021 Helmholtz mixture and the low-density
pressure root. The liquid uses ideal mole-fraction mixing. Its water standard
starts at the EOS-CG pure-water vapor fugacity at IF97 saturation pressure and
adds the IF97 Region 1 Gibbs increment up to the total pressure. The CO₂
standard uses the IAPWS G7-04 infinite-dilution Henry equation on its own
saturation path and adds `34.2 cm³/mol × (p − p_sat)` to its standard Gibbs
energy. This near-ambient partial molar volume is the value adopted by
Meyer and Harvey. Use of ideal liquid mixing and a constant CO₂ partial
molar volume is part of this bounded screening model. The pressure derivative
of these standards gives the liquid molar volume. Temperature derivatives
at fixed composition and pressure give enthalpy, entropy and heat capacity
on the same pure-fluid caloric offsets as the vapor.
[EOS-CG-2021](https://doi.org/10.1007/s10765-023-03263-6) ·
[IAPWS G7-04](https://iapws.org/relguide/HenGuide.pdf) ·
[IAPWS IF97](https://iapws.org/technical-guidance/release/IF97-Rev) ·
[Meyer and Harvey, Eq. 24](https://doi.org/10.1002/aic.14818)

For each equilibrium T and p, the solver finds the vapor composition where
the sum of vapor fugacities divided by their liquid standard fugacities is
one. The two ratios give the coexisting liquid composition. The binary
common tangent and lever rule set phase appearance and phase amounts.
An independent isotherm scan found a single pressure crossing at each of
78 sampled gas states spanning the knockout and compression conditions.
An independent Gibbs curvature screen checked six vapor mole fractions up
to 0.04 at each of four T–p points. The existing warm CCS and subcritical
exterior-root fixture covers different homogeneous states. The figures
support this two-phase model within its bounded conditions. Global
stability in dense CO₂, additional liquids and electrolyte phases remains
open. [Reference reproduction](../validation/eos-cg/README.md)

## Jensen HP-FG compression and knockout

Run `cargo run --locked -p property-packages --example jensen_hp_fg`.
The original PR-BM and multicomponent screening cases remain available in
that benchmark. The package case preserves the 50,623 kg/h wet feed and
its 2.8693 mol% water and lumps the trace gases into CO₂. It uses prescribed
homogeneous gas for polytropic compression at 78% efficiency and package
TP for the 313.15 K drums at 0.49 and 1.70 MPa. Each cooler drops 0.05 MPa
and its process outlet temperature is imposed. Jensen's appendix gives
ProMax PR process-model outputs. Cooler duties and dissolved CO₂ in the
drains are model predictions. [Jensen et al., Appendix A](https://doi.org/10.1016/j.ijggc.2025.104309)

| KPI | Jensen ProMax | Native zero-kij PR-BM | EOS-CG-2021-Water |
|---|---:|---:|---:|
| Total shaft work rate, kW | 3186.000 | 3187.782 | 3191.537 |
| First drum wet gas, kg/h | 50344.000 | 50307.951 | 50344.517 |
| Second drum wet gas, kg/h | 50117.000 | 50114.209 | 50120.540 |
| First drum water, ppmv | 15757.000 | 13973.966 | 15754.023 |
| Second drum water, ppmv | 5034.000 | 4720.458 | 5213.510 |

The EOS-CG package case gives 1703.266 and 1891.739 kW of cooler duty and
1.360 and 3.557 kg/h of dissolved CO₂ in the drains. The largest drum
component residual was 8.2 × 10⁻¹⁴ mol/s, the largest log-fugacity residual
was 2.0 × 10⁻¹³ and whole-section energy and mass residuals were
4.4 × 10⁻⁷ kW and 4.8 × 10⁻¹² kg/h in magnitude. Compression work was
integrated independently of the endpoint enthalpy rise. The flowsheet
regression solves both drums at their tabulated states through the project
package, verifies component and energy closure and reopens stored results.
The benchmark compressor uses homogeneous properties and the separate
polytropic integration in the example.

## Experimental comparison

| Temperature (K) | Pressure (MPa) | Measured gas water (ppmv) | Modeled (ppmv) | Relative difference |
|---:|---:|---:|---:|---:|
| 313.17 | 0.5002 | 15340.0 | 15466.6 | +0.83% |
| 313.17 | 1.0003 | 8070.7 | 8181.8 | +1.38% |
| 313.17 | 1.5007 | 5621.9 | 5776.2 | +2.75% |
| 313.17 | 2.0010 | 4413.9 | 4593.8 | +4.08% |

These are Meyer and Harvey’s measured dew compositions at their exact
temperatures and pressures. The differences exceed their 0.51% relative
expanded uncertainty on that isotherm. At 308.20 K, two Valtz et al. liquid
CO₂ mole fractions at 0.579 and 1.889 MPa were 0.00276 and 0.00856.
The model gives 0.002630 and 0.007989, errors of −4.72% and −6.68%.
Both comparisons use published coefficients and provide screening evidence
at the listed states. The Valtz points may overlap the source EOS regression
data. The Jensen appendix supplies simulated shaft power for the process
comparison.
[Meyer and Harvey, Tables 2 and 5](https://tsapps.nist.gov/publication/get_pdf.cfm?pub_id=917841) ·
[Valtz et al., Table 6](https://doi.org/10.1016/j.fluid.2004.10.013)

The warm 2–20 MPa CO₂-rich roots and the pressure-integrated neutral-CO₂
standard remain separate screening results. Extending equilibrium to storage
conditions needs composition stability and mutual-solubility data, a
qualified aqueous activity model with carbonate reactions, and finite-feed
calorimetry on a common inlet basis. NaCl brine needs water activity,
salting out and excess enthalpy on the same species basis. Wet GERG
equilibrium, CO₂-rich liquid, mixed-gas impurities, dense wet transport,
hydrates and mineral equilibria remain open. The reactive MEA package
continues to use its separately qualified chemistry and phase model.
[Fresh-water storage comparison](../validation/eos-cg/storage-screen.md)

## Verification

The package tests check independent tie-line compositions, vapor density
and fugacities, phase calorics, phase appearance from both sides, pure feeds,
reversed component order, PH recovery and capability limits. The benchmark
also checks 128- and 256-step compression integration and relative section
energy closure. WSL reproduced the knockout, exterior-root and neutral-CO₂
fixtures. Formatting, workspace Clippy with warnings denied, all 1,730
enabled workspace tests and the live Clapeyron standard with Julia 1.11.7
passed. The existing Reactive MEA stripper PH test passed on WSL and
reported a partition convergence error at 383.85 K on Windows.
