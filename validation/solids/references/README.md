# Offline solids reference fixtures

These are independent scalar references for steps 2, 3 and 5 of the [solids implementation plan](../../../docs/solids-implementation-plan.md). The calculations use dry bin mass for screen and recycle. The cyclone references cover an ambient-air oil-mist benchmark, a dry-dust loading sweep, and dry fly-ash pressure measurements. Full reacting flowsheet stress cases have separate acceptance criteria.

| File | Content |
|---|---|
| [manifest.json](manifest.json) | Source locators, inputs, assumptions, commands and tolerances |
| [dirgo-leith-1985.json](dirgo-leith-1985.json) | Published apparatus and pressure-drop table, plus approximate readings of measured grade efficiencies |
| [expected.json](expected.json) | Calculated SI outputs, model errors relative to the published observations, and synthetic cases |
| [dry-cyclone-observations.json](dry-cyclone-observations.json) | Published dry-particle observations, test conditions, PSD summaries and missing input fields |
| [dry-cyclone-expected.json](dry-cyclone-expected.json) | Held-out bulk and fines comparisons, descriptive fitted curves, and untuned fly-ash pressure comparisons |
| [generate.py](generate.py) | Standard-library Python implementation of the arithmetic and equations |

From the repository root with Python 3.10 or later:

```sh
python3 validation/solids/references/generate.py --check
python3 validation/solids/references/generate.py --write
```

In Windows PowerShell with Python installed in WSL, prepend `wsl.exe` to each command. `--check` reads the existing fixtures without changing them. `--write` explicitly regenerates the calculated file. Neither command needs network access, a Rust build, a property package or a Julia environment. The numeric check uses the greater of an absolute tolerance of `1e-12` in the output field's units and a relative tolerance of `1e-10`. It also checks field names, array lengths, booleans and nulls. The separate experimental screening limits are 0.10 absolute grade fraction at every point and 10% relative pressure drop at every point. These are engineering screening criteria. The study's statistical confidence intervals are separate.

## Specified three-bin split

Each class splits by `coarse_i = feed_i * efficiency_i` and `fines_i = feed_i - coarse_i`. Divide outlet bin flows by that outlet's total to obtain its PSD. The report gives ordered bins without physical edges. The local changed-feed and zero-coarse cases keep that same abstract bin order. [Solid handling report, numerical balance check](https://docs.google.com/document/d/1n3vqCbBzyd7u9ezoDkYs7UkuzDrrD_uZ/edit)

| Case | Feed (kg/h) | Coarse (kg/h) | Fines (kg/h) | Coarse recovery |
|---|---|---|---|---:|
| Report | 20, 35, 45 | 2, 17.5, 40.5 | 18, 17.5, 4.5 | 60% |
| Changed feed, same curve | 45, 35, 20 | 4.5, 17.5, 18 | 40.5, 17.5, 2 | 40% |
| Zero coarse, all grades zero | 20, 35, 45 | 0, 0, 0 | 20, 35, 45 | 0% |

The report's coarse PSD is `[1/30, 7/24, 27/40]`. The zero-coarse PSD is undefined and stored as JSON `null`. The inputs are a dry, single-population specification with a mass-based PSD and fractions in [0, 1]. Conversion from kg/h to kg/s divides by 3600.

## Equal total with a different recycle PSD

The report describes the failure mode. The local fixture uses the report's feed as one iterate and exchanges its fine and coarse classes in the next. The residual is candidate minus previous. Both totals are 100 kg/h, while the bin residuals are `[25, 0, -25]` kg/h. The maximum absolute bin residual is `1/144` kg/s. The `1e-8` kg/s fixture threshold therefore requires the size-resolved check to report unconverged. Fluid state, time dependence, bin remapping and retained liquid are outside this calculation.

The companion mixer and bulk splitter have fresh flow `F` and return fraction `r = 0.5` on all dry bins of a common mesh. The steady mixer outlet is `F/(1-r)`, the recycle is `r F/(1-r)`, and the product is `F`. These give bin flows of 40, 70 and 90 kg/h at the mixer outlet and 20, 35 and 45 kg/h in each splitter outlet. Each tear-bin and external mass balance closes exactly.

## Cyclone observations

Dirgo and Leith tested one 0.305 m reverse-flow Stairmand high-efficiency cyclone using filtered room air and spherical mineral-oil droplets of density 860 kg/m³. The recorded lengths use Table 1's rounded metre values. `D` is the body diameter, `De` the gas outlet diameter, `a` and `b` the rectangular inlet height and width, `S` the vortex finder immersion, `H` the cyclone height, `h` the cylindrical height and `B` the dust outlet diameter. The published design gas rate is 0.139 m³/s. From the rounded geometry, `15 a b` gives 0.13908 m³/s. [Dirgo and Leith (1985), Table 1 and Experiments](https://www.tandfonline.com/doi/pdf/10.1080/02786828508959066#page=3)

The observations include all five published static-loss measurements. At 15 m/s the measured drop is 785 Pa. The grade data use approximate readings of the experimental markers in Fig. 6, checked against the publisher PDF's figure descriptions for Figs. 5 and 9. They are mean count efficiencies in optical size classes. The nominal midpoint grid in the fixture uses the published 1 µm threshold and 0.75 µm interval width. The plot-reading resolution of about 0.02 in efficiency fraction is approximate. Direct PDF rendering was unavailable from the publisher, so the extraction has no pixel calibration. Raw counts and numerical confidence intervals are unavailable in the paper. [Dirgo and Leith, pp. 408–411](https://www.tandfonline.com/doi/pdf/10.1080/02786828508959066#page=10)

The paper reports that its highest inlet concentrations were in the range of 50 mg/m³. It gives ambient air conditions without exact run-level temperature, pressure, density, viscosity or humidity. It also gives no run-specific inlet mass loading or mass PSD for the selected curve. These omissions prevent reconstruction of a measured total collection or outlet fines mass flow. The particle phase was an oil mist chosen to suppress rebound and re-entrainment, so this is a dilute aerosol benchmark. A loading-dependent dry-dust rating and the plan's measured outlet-fines requirement still need a dataset with dry feed and the corresponding loading, PSD and outlet measurements. [Dirgo and Leith, Experiments and Results](https://www.tandfonline.com/doi/pdf/10.1080/02786828508959066#page=12)

## Cyclone calculations and limits

The reference rates the published geometry using fixed nominal air properties of 293.15 K, 101325 Pa, 1.204 kg/m³ and 1.81e-5 Pa·s. The last two values are direct inputs. Diameter is the volume-equivalent diameter in metres, which is the geometric diameter for these spheres. The gas rate is actual volume at the assumed inlet condition and the inlet velocity is `Q/(a b)`. The equations apply to a dilute, steady, reverse-flow geometry. This fixture uses positive velocities with vortex termination inside the cone. It provides no validation for elevated temperature, non-spherical dust, solids interaction, wall loss or liquid routing.

- **Leith–Licht grade.** Use Dirgo and Leith Eqs. 10–15, including their geometry factor, capped natural vortex length, Alexander exponent, particle density and the `n+1` factor in modified inertia. The model assumes full radial mixing of uncollected particles and perfect capture on reaching the wall. At this geometry it gives `C = 55.37543416` and `n = 0.56278604`. At the smallest and largest comparison classes its grade fractions are about 0.442 and 0.742, against measured plot readings of 0.04 and 0.97. The maximum absolute miss is 0.402. The paper reports the same error pattern of overprediction for small particles and underprediction at most sizes above the cut. The authors' modified Barth curve used adjustments to their test data and is unsuitable as an independent prediction on that dataset. [Dirgo and Leith, pp. 405–406 and 413–414](https://www.tandfonline.com/doi/pdf/10.1080/02786828508959066#page=6) · [Leith and Licht (1972), original publication record](https://jglobal.jst.go.jp/en/detail?JGLOBAL_ID=201602000620683385)

- **Lapple grade comparison.** The report's variant includes buoyancy, using `rho_p - rho_g` in the timed-flight cut diameter. Dirgo and Leith use particle density in their comparison. The Theodore–De Paola fit converts the size ratio to a fractional curve, `1/(1+(d50/d)^2)`. The fixed `N = 5` matches the untuned comparison choice in Dirgo and Leith. Effective turns depend on geometry and velocity, and the grade fit traces to a single geometry. This variant gives `d50 = 4.9552 µm` at 15 m/s and a maximum absolute grade miss of 0.453. [U.S. EPA, Eq. 5.1-1](https://www3.epa.gov/ttn/catc/cica/files/finepmtech.pdf#page=89) · [Theodore and De Paola (1980)](https://www.tandfonline.com/doi/abs/10.1080/00022470.1980.10465160) · [Dirgo and Leith, Eqs. 1–2 and p. 413](https://www.tandfonline.com/doi/pdf/10.1080/02786828508959066#page=4)

- **Shepherd–Lapple pressure.** The independent 1973 evaluation by Leith and Mehta reproduces the standard tangential, no-inlet-vane variant of Shepherd and Lapple's correlation. `K = 16 a b/De²` multiplies the inlet dynamic pressure `rho_g v_i²/2` to give the positive loss in Pa. With rounded geometry, `K = 6.42105263` and the design loss is 869.73 Pa, 10.79% above the observed 785 Pa. The maximum error is 15.56%. The method depends on inlet and gas outlet areas with a fixed coefficient. It has no terms for loading, wall roughness, vortex finder immersion or cone height. [Shepherd and Lapple (1940), no-vane variant](https://doi.org/10.1021/ie50369a042) · [Leith and Mehta (1973), Eq. 3](https://www.academia.edu/14779416/CYCLONE_PERFORMANCE_AND_DESIGN)

The three correlations fail their respective experimental screens. `--check` verifies reproducibility of the fixture, including those failed comparisons. The synthetic sweep independently changes gas rate at constant inlet mass concentration, then changes inlet PSD at constant design rate. It applies the Leith–Licht grade pointwise to three representative diameters, with a synthetic particle concentration of 25 mg/m³. It reports both outlet fines mass rate and concentration, with the carrier gas volume conserved for that calculation. The results are numerical expectations for testing a rating implementation under those explicit inputs. The measured observations remain the benchmark for physical qualification.

## Dry-particle evidence

The two experiments support separate physical comparisons. Use the Hurricane_MK data for the effect of inlet loading on bulk collection and emitted fines at a fixed gas rate. Use the standard-roof Stairmand data for pressure drop at known geometry and loading.

### Fixed-geometry loading sweep

Alves, Paiva and Salcedo used a 0.460 m diameter Hurricane_MK pilot with ambient air at a reported 311 m³/h and 15–30 °C. For dry samples A and B, Table 2 reports inlet and emitted fines concentrations at three loadings per sample. They sampled inlet and gas outlet simultaneously and used laser diffraction for the PSD and grade measurements. The fixture records both samples' measured particle densities and porosity, their volume-based inlet and outlet PSD summaries, and the locator for each experimental grade curve. The pressure drop of 1.95 ± 0.15 kPa applies to the pilot campaign. The paper withholds the exact pilot geometry other than body diameter. The patent gives ranges for the cyclone family and a distinct 460 mm example operating point. Those ranges do not identify the as-built test geometry. [Alves et al., Tables 1–2 and Sections 3.1–3.2](https://sigarra.up.pt/faup/en/pub_geral.show_file?pi_doc_id=109383) · [US20160368004A1, Table 1 and Section 6b](https://patents.google.com/patent/US20160368004A1/en)

The fixture implements the Smolik loading correction as reproduced in Alves et al. Eq. 12. Given the measured bulk collection `eta_1` at loading `C_1`, the predicted penetration at `C_2` is `(1 - eta_1) * (C_1 / C_2)^k`. Use the lowest loading of each sample as its measured anchor. Apply the published fixed exponent `k = 0.18` to the two higher-loading runs held out from parameter choice. The empirical comparison assumes the same hardware, inlet PSD and nominal gas rate within each sample. It uses no geometry fit and cannot predict a grade curve or the first-run collection. The separate descriptive outputs use the authors' sample-specific exponents, fitted on this campaign. The calculated outlet fines concentration is the product of penetration and inlet concentration. The observed concentration is the direct comparison quantity. Multiplication by the nominal pilot gas rate estimates the corresponding outlet fines mass rate assuming the same outlet gas volume flow. [Alves et al., Eq. 12 and Figs. 7 and 11](https://doi.org/10.1016/j.powtec.2014.11.016)

| Sample and held-out run | Inlet loading (mg/m³) | Observed outlet fines (mg/m³) | Predicted outlet fines (mg/m³) | Relative error |
|---|---:|---:|---:|---:|
| A, 2 | 450 | 33 | 31.60 | −4.23% |
| A, 3 | 584 | 40 | 39.13 | −2.17% |
| B, 2 | 363 | 15 | 14.60 | −2.70% |
| B, 3 | 1231 | 43 | 39.73 | −7.61% |

All four held-out rows pass the predeclared dry limits of 0.01 absolute bulk collection fraction and 10% relative outlet fines concentration. The bulk and fines criteria emphasize different aspects of the same mass balance. The publication rounds concentrations and efficiencies independently.

### Known-geometry pressure comparison

Karadeniz and Demir tested a standard-roof 0.290 m Stairmand high-efficiency cyclone with a nominal fly-ash loading of 10 g/m³ and a feed median of 15.22 µm. Their inlet and outlet pressure measurements and dust-bin recovery are averaged over five replicates at each velocity. The fixture uses the two endpoints stated numerically in the text, with inlet area and outlet diameter from Table 1. The source does not give the gas density at each point, so the untuned Shepherd–Lapple calculation uses nominal ambient air at 1.204 kg/m³. The correlation represents a dilute baseline and contains no dust-loading correction. The mass difference between nominal feed and collection can include other losses in addition to the gas-outlet fines. The source's Table 2 cut diameters were inferred from measured bulk recovery and median feed diameter, with no measured grade curve. [Karadeniz and Demir, Table 1 and Sections 2.2 and 3.1](https://doi.org/10.1155/2021/7207994)

| Inlet velocity (m/s) | Reported pressure drop (Pa) | Untuned calculation (Pa) | Relative error | 10% pressure screen |
|---|---:|---:|---:|---|
| 10 | 440 | 385.28 | −12.44% | Fail |
| 17 | 1180 | 1113.46 | −5.64% | Pass |

### Data still needed for a matched grade and pressure rating

For Hurricane_MK, the original same-run numeric grade or inlet/outlet PSD ordinates and bin definitions would support a size-resolved comparison. Reproducing a geometry-based rating additionally needs the tested inlet dimensions, barrel height, cone height and spigot, vortex finder diameter and immersion, plus each run's gas state, gas outlet flow, pressure measurement and tap definition. For the standard Stairmand setup, the geometry is documented. The missing pieces are fly-ash particle density and shape or an equivalent diameter convention, run-specific air properties and loading, and independently measured size-resolved outlet mass or matched inlet and outlet PSDs with their respective mass rates.

Faulkner and Shaw's 1D3D and 2D2D cornstarch and alumina experiments also measured pressure and exhaust-filter mass at 1 and 2 g/m³. Their Table 2 summarizes cut and slope by dust and cyclone. The reported summaries lack the run-specific grade arrays and a crosswalk to pressure and loading by replicate. Hoffmann et al. identify a promising industrial-scale dataset at 15 m/s and 0.5–130 g/m³. The accessible abstract describes the measured trends but the underlying tables and figures could not be verified from the publisher. Neither source contributes numeric observations to the fixture. [Faulkner and Shaw, author thesis chapter II](https://hdl.handle.net/1969.1/3786) · [Hoffmann et al. (1992)](https://doi.org/10.1016/0032-5910(92)85058-4)
