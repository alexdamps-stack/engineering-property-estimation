# MEA CO₂ pressure screen

The [Item 95 column comparison](../validation/columns/amine-boundary-benchmarks.md)
records the C-4201 reactive boundary and the operations needed to calculate
its outlets with an amine package.

## Scope and predeclared comparison

This estimate supports screening for ternary H₂O/MEA/CO₂ at nominal
30 mass% MEA on a CO₂-free solvent basis. The closed domain is
40–120 °C (313.15–393.15 K) and apparent loading
0.30–0.40 mol total CO₂ per mol total MEA. The result is a strictly
positive equilibrium CO₂ partial pressure in Pa. It represents the
common nominal loading coordinate of the simulator results.

| Construction or check | Data and role |
|---|---|
| Cold Aspen construction | CCSI Aspen Plus V10 ELECNRTL Table 1 rows 5 and 7 give a line in log pressure versus feed loading at 313.15 K. The exact numerical rows bracket both loading limits. |
| HYSYS construction | Use the already digitized nominal α = 0.30 and 0.40 readings at 40, 80 and 120 °C. Fit a straight line in log partial pressure versus loading at each temperature. |
| Cold in-domain check | CCSI row 6 is withheld from construction and checks interpolation inside the cold interval. |
| Plot shape check | At the three reported temperatures, use α = 0.35 readings from the already available HYSYS curves. These points share the same traces as the anchors and check shape. |
| Outside-domain checks | Reserve CCSI row 8 and all HYSYS α = 0.45 points. Compare only a diagnostic continuation of the edge slope once the callable formula is fixed. |
| Published baseline | Evaluate the existing Xu–Rochelle Table 2 pressure correlation on the same nominal coordinates. It uses experimental pressure data and does not serve as a simulator observation. |

[CCSI Table 1](https://mea-ssm.readthedocs.io/en/latest/tutorials.html) ·
[AspenTech HYSYS Figure 4](https://www.aspentech.com/-/media/aspentech/home/resources/white-papers/pdfs/fy22/q2/at-07257_innovating_carbon_capture_wp_1021.pdf?sc_lang=en#page=7) ·
[Xu and Rochelle, Table 2](https://www.sciencedirect.com/science/article/pii/S1876610211000324)

Use the geometric mean of the CCSI and HYSYS log-linear pressure
curves at the cold endpoint. The 80 and 120 °C pressure curves use
the HYSYS readings directly. Between neighboring temperatures,
interpolate log pressure linearly in reciprocal absolute temperature.
Fix these rules and the data split before evaluating errors.

Use a factor of **1.5** as a practical screening allowance and
comparison goal on the in-domain construction and check points.
This corresponds to `p/1.5` through `1.5 p`. It is an engineering
allowance around the central estimate. The available data do not
give a statistical interval or independent validation at intermediate
temperatures. Out-of-domain continuations have no acceptance gate.

## Result and use

The estimate met the predeclared factor-of-1.5 comparison on all four
withheld in-domain points. Its worst symmetric error factor on those
points was **1.259**, versus **1.536** for Xu–Rochelle. The single
withheld numerical Aspen point, CCSI row 6, gives **60.31 Pa** estimated
versus **61.71 Pa** reported. The three other checks are readings from
the same HYSYS traces used for construction. In particular, the exact
matches at the warm construction points are interpolation endpoints.

In Flowsheet Simulation, create a **New** project with exactly
`water`, `monoethanolamine` and `carbon-dioxide`. Choose
the **MEA CO₂ pressure screen** property package, marked **Experimental**,
then open **Properties → Property analysis**. Enter temperature and the
three apparent liquid mole
fractions, then select **Estimate CO₂ partial pressure**. For 80 °C
(353.15 K in SI) enter the following mole fractions by component.

| Component | Apparent mole fraction |
|---|---:|
| Water | 0.854234703366011 |
| Monoethanolamine | 0.107974293802955 |
| Carbon dioxide | 0.037791002831034 |

This is 30 wt% unloaded MEA and 0.35 mol/mol loading. The central result
is **2.750 kPa**, with engineering bounds of **1.833–4.124 kPa**.

The [native package](../crates/property-packages/src/amine.rs) uses total
apparent CO₂ divided by apparent MEA for loading, and MEA mass divided by
MEA plus water mass for the unloaded weight basis. It reuses the apparent
monoethanolamine identity (CAS 141-43-5) and water/MEA molar masses in the
aqueous feed data. Mixture order follows the project. The roster must
contain exactly the three named components. The mole fractions must be
finite and nonnegative and sum to 1 within 1e-10. The unloaded MEA mass
fraction must be within 1e-6 of 0.30 (±0.0001 weight percentage points).
A computed loading within 1e-12 mol/mol of an endpoint may be rounded to
that endpoint. These tolerances accommodate input and arithmetic rounding.

The `Amine` package selection is saved in the project. This version uses
the existing project temperature-bound fields for the fixed screening limits.
The analysis input and result stay in the desktop session.
The package operation returns pressures in Pa with model and data provenance.
Out-of-domain states are refused. TP and PH are unavailable, so the app
disables Solve and the project solve entry point refuses to run.
The estimate covers pressure screening only. Species distributions,
reactive flashes, enthalpy, acid gas blends and equipment sizing
require separate models and evidence.
[Apparent feed identity and molar masses](../data/source-extracts/aqueous-mea-v1.json)

### Numerical Aspen Plus comparison at 313.15 K

| CCSI row | Feed loading | Reported pCO₂ (Pa) | Estimate or continuation (Pa) | Error | Xu–Rochelle (Pa) | Error | Role |
|---|---:|---:|---:|---:|---:|---:|---|
| 5 | 0.277134 | 23.39 | 20.03 | −14.4% | 23.17 | −1.0% | Outside-domain construction bracket |
| 6 | 0.343877 | 61.71 | 60.31 | −2.3% | 72.60 | +17.6% | Withheld in-domain row |
| 7 | 0.410621 | 212.95 | 181.61 | −14.7% | 276.44 | +29.8% | Outside-domain construction bracket |
| 8 | 0.477344 | 1,472.44 | 546.69 | −62.9% | 1,278.56 | −13.2% | Reserved diagnostic continuation |

CCSI Table 1 specifies 7 g/h water, 3 g/h MEA, 40 °C and a vapor cut
of 0.0001. The loading is the CO₂ molar feed divided by the apparent
MEA molar feed. The numerical source provides partial pressure and
does not give the total pressure or the equilibrium liquid loading
for those rows. [CCSI tutorial, Table 1](https://mea-ssm.readthedocs.io/en/latest/tutorials.html)

### Approximate HYSYS curve comparison

| Nominal T (°C) | Loading | Curve read (Pa) | Estimate or continuation (Pa) | Error | Xu–Rochelle (Pa) | Error | Role |
|---|---:|---:|---:|---:|---:|---:|---|
| 40 | 0.30 | 25 | 29.22 | +16.9% | 33.52 | +34.1% | Construction |
| 40 | 0.35 | 53 | 66.73 | +25.9% | 81.41 | +53.6% | Withheld same curve |
| 40 | 0.40 | 130 | 152.39 | +17.2% | 220.57 | +69.7% | Construction |
| 40 | 0.45 | 440 | 348.02 | −20.9% | 666.68 | +51.5% | Reserved diagnostic continuation |
| 80 | 0.30 | 1,200 | 1,200.00 | 0.0% | 1,590.75 | +32.6% | Construction |
| 80 | 0.35 | 2,600 | 2,749.55 | +5.8% | 3,258.04 | +25.3% | Withheld same curve |
| 80 | 0.40 | 6,300 | 6,300.00 | 0.0% | 7,273.74 | +15.5% | Construction |
| 80 | 0.45 | 17,000 | 14,435.11 | −15.1% | 17,701.37 | +4.1% | Reserved diagnostic continuation |
| 120 | 0.30 | 32,000 | 32,000.00 | 0.0% | 34,420.79 | +7.6% | Construction |
| 120 | 0.35 | 67,000 | 66,932.80 | −0.1% | 61,547.72 | −8.1% | Withheld same curve |
| 120 | 0.40 | 140,000 | 140,000.00 | 0.0% | 117,772.22 | −15.9% | Construction |
| 120 | 0.45 | 300,000 | 292,831.01 | −2.4% | 241,164.63 | −19.6% | Reserved diagnostic continuation |

The HYSYS curves use equilibrium solution loading and whole-kelvin
labels of 313, 353 and 393 K. This screening estimate aligns those
labels to the nominal 40, 80 and 120 °C slices. The loading-basis
difference from CCSI remains unresolved. The curve reads carry
±0.05 log₁₀ reading allowance (about ×/÷1.12). That allowance
describes graph extraction only, excluding composition, pressure
path and basis discrepancies. The HYSYS chart provides no total
pressure for the reads. The middle points come from the solid
estimated traces on physical page 7 of the pinned vendor PDF.
[AspenTech HYSYS Figure 4](https://www.aspentech.com/-/media/aspentech/home/resources/white-papers/pdfs/fy22/q2/at-07257_innovating_carbon_capture_wp_1021.pdf?sc_lang=en#page=7)

At the reserved points, extending the surrogate underestimates
CCSI row 8 by 62.9% and the HYSYS 0.45 values by 2.4–20.9%.
The previous Xu–Rochelle equation is a useful outside-domain
comparison here. Neither the curve reads nor the few numerical
outputs justify relaxing the estimate's 0.40 loading bound.

## Reproducible checks

The [comparison fixture](../validation/fixtures/mea-pressure-estimate-v1.json)
records all 16 comparisons and both errors. The test checks both
closed domain endpoints, positivity and monotonicity on a 41×41
grid, continuity through 353.15 K, and rejection just outside
each bound and at loading 0.45. Each temperature
slice is an increasing log-linear loading function. At both loading
endpoints the pressure increases between adjacent temperature
slices, so interpolation in reciprocal temperature is increasing
throughout the supported rectangle.

The Python replay uses the standard library and the fixture is unchanged
from the original screening analysis. The native test checks the supported
fixture points and the worked example against the same numerical budget.
For a source audit, `--ccsi-tutorial` verifies the four numerical rows in
the pinned CCSI tutorial. `--hysys-pdf` verifies the vendor PDF and repeats
the plot reads within ±0.05 log₁₀ units with an available pypdf reader.
An existing wheel can be supplied with `--pypdf-wheel`. The fixture retains
the two source hashes and numerical comparisons. The full tutorial and
vendor PDF stay external.
[Pinned CCSI tutorial](https://github.com/CCSI-Toolset/MEA_ssm/blob/698c22f2454fc0910e19a9d4dba04559424f0a5f/docs/source/tutorials.rst) ·
[CCSI license](https://github.com/CCSI-Toolset/MEA_ssm/blob/698c22f2454fc0910e19a9d4dba04559424f0a5f/LICENSE.md)

```sh
python3 validation/electrolytes/check-mea-pressure-estimate.py --check
python3 validation/consolidate-tolerances.py
```
