# Dense-gas diffusivity reference for rate-based packing (#241)

This offline comparison evaluates the Takahashi pressure correction for
trace carbon dioxide in nitrogen. It covers 17 measured states at three
temperatures. Ten lie within the chart's tabulated pressure range. The
comparison supplies a tracer benchmark. A finite-composition gas film still
needs independent qualification before extending the packed-bed pressure range.

## Correlation and measurement basis

Shinji Takahashi's 1974 chart, pp. 418–420, uses critical properties of the
carrier gas to define `Tr = T/Tc` and `Pr = p/Pc`. For a tracer in a mixed
carrier, Eqs. (8)–(9) use carrier mole fractions to average the component
critical temperatures and pressures separately. Table 2 and Eqs. (10)–(11)
give the pressure-product ratio `F = (Dp)/(Dp)°` at each pressure knot as
`F = F∞ (1 − A Tr^(−B))(1 − C Tr^(−E))`, with `(Dp)°` the 1 atm
diffusivity–pressure product. The paper reports 4.1% mean deviation across
102 pressure isotherms used to prepare the chart. Its data are mostly
self- and tracer diffusion. [Takahashi (1974), pp. 417–420](https://www.jstage.jst.go.jp/article/jcej1968/7/6/7_6_417/_pdf)

The measurements are the unstarred `x₃ = 1.000` rows of Takahashi (1977),
Table 1, p. 259. The experiment used a porous bronze plug between two
chambers and measured the diffusion of radioactive ¹⁴CO₂. With a nominal
nitrogen bath mole fraction of one and ¹⁴CO₂ at trace concentration, the
paper identifies the result as the mutual diffusion coefficient at the
dilute end of the binary. The study reported 3% experimental error. It
postdates the chart and the ¹⁴CO₂–N₂ pair is absent from the chart's Table 1,
so these measurements were held out from the fit. Both papers have the same
author. Pressures are absolute (`1 atm = 101325 Pa`), the source temperatures
25, 50 and 75 °C are converted by adding 273.15, and the printed
`D × 10³` in cm²/s is scaled by `10⁻⁷` to obtain m²/s. The source stars
the duplicate 75 °C low-pressure readings used to estimate scatter.
[Takahashi (1977), Table 1 and §3.1](https://www.jstage.jst.go.jp/article/jcej1968/10/4/10_4_258/_pdf)

The 1977 paper also reports isotope diffusion into CO₂/N₂ carrier mixtures
at `x₃ = 0.741`, `0.515` and `0.238`. Those measurements combine tracer–N₂
and tracer–unlabelled CO₂ interactions, as shown in §3.2, Eq. (2). They could
test a tracer-in-mixture model with a separate CO₂ self-diffusion baseline.
Finite-composition CO₂–N₂ mutual diffusion requires measurements of the
bulk species interdiffusing. [Takahashi (1977), §§3.1–3.3](https://www.jstage.jst.go.jp/article/jcej1968/10/4/10_4_258/_pdf)

## Numerical comparison

The [offline Python calculation](compare-dense-gas-diffusivity.py) uses
nitrogen's `Tc = 126.192 K` and `Pc = 3.3958 MPa`. It evaluates both
bounding rows of Table 2 at the given `Tr` and interpolates their factors
linearly in `Pr`. Linear interpolation is the numerical choice for this
comparison. It multiplies the Fuller `1/p` value by `F`, so both columns
use the same independently specified dilute-gas baseline with no fit to
these measurements. The Fuller equation and diffusion volumes (26.9 for
CO₂, 17.9 for N₂) are those in
[`diffusivity.rs`](../../crates/thermo-models/src/diffusivity.rs). The
reference uses 46.002 g/mol for ¹⁴CO₂ (¹⁴C with natural oxygen) and the
component record's 28.01348 g/mol for N₂. The isotope changes the Fuller
prediction by about 0.85% relative to the ordinary CO₂ molar mass.
[Span et al. (2000), Table 1](https://tsapps.nist.gov/publication/get_pdf.cfm?pub_id=907386)
[NIST atomic weights and isotope masses](https://physics.nist.gov/cgi-bin/Compositions/stand_alone.pl)

Run `python -B validation/transport/compare-dense-gas-diffusivity.py` from the
repository root. Diffusivities below are in `10⁻⁷ m²/s`. Signed errors are
`100 × (prediction / measurement − 1)`. Fuller values above 20 bar
absolute (`19.74 atm`) are analytic extrapolations for comparison. A dash
means the measured pressure exceeds the last chart knot.

| T (K) | p (atm) | Pr | Measured | Fuller | Factor | Corrected | Fuller error | Corrected error |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 298.15 | 14.41 | 0.430 | 12.1 | 11.296 | 0.9970 | 11.262 | -6.6% | -6.9% |
| 298.15 | 50.7 | 1.513 | 3.36 | 3.211 | 0.9909 | 3.181 | -4.4% | -5.3% |
| 298.15 | 88.2 | 2.632 | 1.98 | 1.846 | 0.9880 | 1.823 | -6.8% | -7.9% |
| 298.15 | 152.1 | 4.538 | 1.12 | 1.070 | 1.0052 | 1.076 | -4.4% | -3.9% |
| 298.15 | 200.4 | 5.980 | 0.887 | 0.812 | - | - | -8.4% | - |
| 298.15 | 249.2 | 7.436 | 0.720 | 0.653 | - | - | -9.3% | - |
| 323.15 | 14.37 | 0.429 | 13.6 | 13.042 | 0.9996 | 13.037 | -4.1% | -4.1% |
| 323.15 | 50.5 | 1.507 | 3.73 | 3.711 | 0.9982 | 3.704 | -0.5% | -0.7% |
| 323.15 | 100.8 | 3.008 | 1.93 | 1.859 | 0.9927 | 1.846 | -3.7% | -4.4% |
| 323.15 | 154.3 | 4.604 | 1.26 | 1.215 | 1.0189 | 1.238 | -3.6% | -1.8% |
| 323.15 | 201.8 | 6.021 | 0.975 | 0.929 | - | - | -4.8% | - |
| 323.15 | 253.3 | 7.558 | 0.831 | 0.740 | - | - | -11.0% | - |
| 348.15 | 102.9 | 3.070 | 2.12 | 2.075 | 1.0040 | 2.083 | -2.1% | -1.7% |
| 348.15 | 152.0 | 4.535 | 1.44 | 1.405 | 1.0286 | 1.445 | -2.5% | +0.3% |
| 348.15 | 202.5 | 6.042 | 1.09 | 1.054 | - | - | -3.3% | - |
| 348.15 | 245.7 | 7.331 | 0.933 | 0.869 | - | - | -6.9% | - |
| 348.15 | 250.3 | 7.469 | 0.951 | 0.853 | - | - | -10.3% | - |

The ten in-chart states give mean absolute percentage errors of 3.88% for
Fuller and 3.72% with the correction. On the eight in-chart states above
20 bar, they are 3.51% and 3.26%. The correction worsens several rows,
and the overall improvement is small relative to the reported experimental
error. The study's own chart comparison reports its pressure-product results
in §3.3. The numbers here describe absolute diffusivity using an independent
Fuller baseline. The paper's Table 2 gives some context for the baseline
offset at 298.15 K. The 1 atm Fuller value is about 0.163 cm²/s versus
0.167 cm²/s for Walker and Westenberg after the 1977 paper's isotope
adjustment and 0.172 cm²/s extrapolated by Takahashi. The comparison sets
no accuracy tolerance. [Takahashi (1977), Table 2 and §3.3](https://www.jstage.jst.go.jp/article/jcej1968/10/4/10_4_258/_pdf)

The reference evaluator takes only temperature and pressure for the known
nitrogen-carrier state. It raises `ValueError` outside 298.15–348.15 K or
`0.1 ≤ Pr ≤ 5`, including on nonfinite inputs. Those bounds also exclude
the low-pressure limit. The packed-bed calculation still uses Fuller with
Wilke effective diffusivity and rejects a segment bulk vapor outlet pressure
above 2.0 MPa with `OutsideValidityDomain`. The script runs outside the
solver.

## Remaining qualification

- Independent bulk diffusion measurements should cover multiple finite
  compositions and pressures around and above 2 MPa for the intended gas
  pairs. Piszko et al. report dynamic-light-scattering results for binary
  mixtures of CO₂, methane and propane at 293–353 K and 0.5–12 MPa. The
  abstract identifies a mixture of thermal, mutual and unresolved effective
  modes. A finite-composition comparison needs the per-state table, phase
  assignments and rows identified as mutual diffusion with uncertainties.
  [Piszko et al. (2020)](https://doi.org/10.1021/acs.jced.9b00495)
- The NIST ThermoML archive for Bogatyrev and Nezovitina (2013) provides
  five hydrogen-mixture series at a reported mass fraction of 0.5.
  Their pressure grids start at 0.1 MPa, with the next measurement at
  3.5 or 4 MPa depending on the pair. Verify the pressure and coefficient
  scales against the original tables before quantitative use. For example,
  at 300 K the archive's H₂/N₂ values give a pressure–diffusivity product
  at 4 MPa that is 10.2 times its value at 0.1 MPa. The archived uncertainty
  fields also need a unit check against the paper.
  [NIST ThermoML data](https://trc.nist.gov/ThermoML/10.1007/s10765-013-1539-3.html)
- Guevara-Carrion et al., Table 1, measure a Fick coefficient of
  `(2.40 ± 0.18) × 10⁻⁸ m²/s` at 313.45 K and 9.0 MPa by Taylor
  dispersion into pure CO₂. The reported uncertainty here is the sample
  standard deviation. For the nearby nominal 313 K condition the authors
  estimate `x_CH4 = 0.0156` for the diluted pulse, versus `0.2052` in the
  injected stock. The CO₂-rich state near the Widom line needs a
  composition-resolved thermodynamic factor to connect Fick and
  Maxwell–Stefan coefficients (`D_Fick = Γ D_MS` for a binary). The paper's
  Maxwell–Stefan values are simulated. This independent experiment is a
  near-critical challenge outside the nitrogen reference's domain.
  [Guevara-Carrion et al. (2019), Table 1 and Methods](https://pmc.ncbi.nlm.nih.gov/articles/PMC6560060/)
- A production method needs an explicit pair or multicomponent flux basis,
  a verified low-pressure limit, and failure handling for single-phase
  applicability, near-critical or two-phase states, and missing inputs.
  Its end-to-end qualification needs a pressurized packed-bed run with
  independent separation and hydraulic observations at the same packing,
  flows and pressures. Check local gas and liquid viscosity, thermal
  conductivity, density, liquid diffusivity and surface tension along
  the bed. Compare pressure profile and flood margin, outlet separation
  and energy balance, and check segment refinement and domain failures.
  See the [hydraulic evidence](../columns/pall-ring-hydraulics-v1.md) and
  [property-model requirements](../../docs/property-model-requirements.md).
