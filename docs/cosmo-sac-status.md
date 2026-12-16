# Predictive COSMO solvent screening

Predictive COSMO remains the last [follow-on roadmap item](petroleum-assay-priority-5.md). The native screen evaluates liquid activity coefficients on nine [CC BY 4.0 Kim–Kwon profiles](../data/source-extracts/cosmo-sac-pyscf-v1/README.md). The refinery and furfural extraction cases exceed the 5% relative process criterion. The methanol/water bubble comparisons support preliminary low-pressure VLE screening.

The [process assessment](cosmo-process-assessment.md) compares flash recovery
and additional extraction cases, and identifies where solvent screening can
inform a process decision.
The [extraction review](../validation/cosmo/extraction-review.md) compares the
matched DMol³ formulation, PySCF with fitted corrections, NRTL with a thesis
water–2-MTHF pair, and measured tie-line interpolation on reserved data.

## Formulations and operating scope

- **COSMO-SAC 2010 with the Kim–Kwon PySCF refit** uses the symmetric NHB/OH/OT exchange matrix, effective segment area 7.25 Å² and the Staverman–Guggenheim combinatorial term. Liquid activity coefficients have a pure-liquid reference and support infinite-dilution evaluation within the frozen component set. [Hsieh, Sandler and Lin, 2010](https://doi.org/10.1016/j.fluid.2010.06.011), [Bell et al., 2020](https://doi.org/10.1021/acs.jctc.9b01016), [Kim and Kwon, 2026](https://doi.org/10.1002/aic.70652)
- **PySCF 2010 with additive dispersion (experimental)** retains exactly the same profiles, size and exchange parameters. It adds Bell's binary Margules correction using the supplied molecular dispersion class and ε/kB. The ternary extension sums the pair potentials as `g^E_dsp/(RT) = Σ(i<j) A_ij x_i x_j` and differentiates the extensive potential for each `ln γ_i`. The inputs support a same-data sensitivity comparison for N-formylmorpholine and methanol/water. Reproduction of the original 2014 fit would require its matching surfaces, parameter set and qualification. Sulfolane fails explicitly because its ε/kB is missing. [Hsieh, Lin and Vrabec, 2014](https://doi.org/10.1016/j.fluid.2014.01.032), [paper and erratum](https://mb.uni-paderborn.de/fileadmin-mb/tdy/Publikationen/Veroeffentlichungen/COSMO-SAC-dsp.pdf)

The Rust API accepts normalized liquid mole fractions between 298.10 and 363.15 K. The lower bound includes the coldest measured CPME contact. The activity model has no pressure term. The example uses an imposed two-liquid contact and modified Raoult bubble predictions using the repo's CoolProp vapor-pressure correlations. The API has no general stability, caloric, saturation or flowsheet package capability.

The dimensionless dispersion coefficient is `A_ij = 0.5 w_ij (√(ε_i/kB) − √(ε_j/kB))²`. Bell uses `w_ij = +0.27027 K⁻¹` by default and flips its sign for water with acceptor-only or carboxylic-acid partners, and for carboxylic acids with non-hydrogen-bonding or donor/acceptor partners. The same coefficient is used for both orientations of a pair. [Pinned cCOSMO dispersion implementation](https://github.com/usnistgov/COSMOSAC/blob/1b82456be38026719b16cad4076109bef3fcb309/include/COSMO_SAC/COSMO.hpp#L501)

## Single refinery solvent contact

Use the measured benzene/n-hexane/solvent tie lines at 101.3 kPa. ThermoML block 1 reports sulfolane at 308.15–318.15 K. Block 2 reports N-formylmorpholine. Phase 2 is solvent-rich. Reconstruct n-hexane by mass closure. Mix 0.5 kg of each measured phase to construct each 1 kg overall feed, convert to overall mole fractions, and solve from generic ratio guesses. The measured endpoint compositions imply the material KPIs by the lever rule. The 50% extract mass fraction is a constructed basis, and the study supplies no plant-feed split. No benchmark values were used to adjust the profiles or parameters. The Kim–Kwon refit uses infinite-dilution activity measurements. Overlap of these compound pairs with the source calibration records is unverified. [Mahmoudi and Lotfollahi, 2010](https://doi.org/10.1016/j.jct.2009.10.010), [ThermoML data mapping](https://trc.nist.gov/ThermoML/10.1016/j.jct.2009.10.010.html)

| Sulfolane T (K) | Benzene recovery, measured basis → 2010 | Selectivity, measured → 2010 | Hexane carryover, measured basis → 2010 | Extract mass fraction, basis → 2010 |
|---:|---:|---:|---:|---:|
| 308.15 | 38.95% → 73.83% | 9.89 → 3.05 | 6.06% → 48.03% | 50.00% → 75.10% |
| 313.15 | 37.00% → 67.29% | 13.26 → 3.56 | 4.24% → 36.60% | 50.00% → 69.04% |
| 318.15 | 33.29% → 67.12% | 10.73 → 3.41 | 4.44% → 37.47% | 50.00% → 69.12% |

The 2010 screen finds two distinct liquids for all three sulfolane feeds.
Benzene recovery deviations are +82% to +102% relative, selectivity deviations
are −73% to −68%, and hexane carryover is approximately 7.9–8.6 times the
experimental basis. For N-formylmorpholine, the native example finds one weak
split with additive dispersion. The other five model and feed combinations
remain unresolved by the finite search.

The sulfolane predictions have an RMS deviation of 0.110 over the 18 selected endpoint mass fractions. Mahmoudi and Lotfollahi report a two-phase composition RMS deviation of 0.0120 for their sulfolane UNIQUAC fit and 0.0163 for their N-formylmorpholine fit. Their results describe correlations fitted to the measured tie lines over their dataset. The native benchmark uses an unfitted prediction on a subset and the constructed contact basis. [Published UNIQUAC correlations](https://trc.nist.gov/ThermoML/10.1016/j.jct.2009.10.010.html)

An additional Julia search seeded from the measured phase compositions found
a weak split with additive dispersion for the 303.15 K N-formylmorpholine
case with 42.76% reference recovery. The calculated recovery is 89.36%,
hexane carryover is 83.34% versus 10.73% on the measured basis, and
selectivity is 1.68 versus 6.21. The split reduces Gibbs energy by about
`5.43e-5 RT` per mole relative to the homogeneous feed. The Rust example
recovers this root using a damped Newton search in component allocations
from generic initial guesses. Both implementations show the same large
benzene recovery and hexane carryover errors.
[Contact audit](#clapeyron-contact-audit) ·
[Native regression](../crates/thermo-models/examples/cosmo_screen.rs)

## Furfural recovery from aqueous liquor

The runnable benchmark compares 2-methyltetrahydrofuran (2-MTHF) and
cyclopentyl methyl ether (CPME) at three measured tie lines per solvent.
Equal masses of the measured phases define each feed. Both configurations
find an extract and a raffinate on all six cases. The predicted furfural
recovery errors are 9.45–17.61% relative for plain 2010 and 11.51–22.04%
with additive dispersion. Plain 2010 also gives the smaller water
carryover error on every case. The dispersion term is negative for each
water–ether pair and lowers the excess Gibbs energy of mixing those pairs.
[Männistö et al. ThermoML](https://trc.nist.gov/ThermoML/10.1016/j.jct.2017.02.016.html) ·
[Frozen input rows](../data/source-extracts/cosmo-furfural-extraction-v1.json)

The example also runs both solvents on a common feed at 298.15 K using
1 kg of 5 wt% aqueous furfural and 1 kg of pure solvent. Plain 2010
predicts 85.7% furfural recovery and 111 g of water in the 2-MTHF
extract, versus 78.2% and 17.9 g in the CPME extract. The lower water
carryover gives CPME an advantage if water removal dominates the downstream
cost. The example uses an assumed feed and an isothermal equilibrium stage.
Measured solvent circulation and duty remain necessary for design.

## Methanol/water bubble pressure and vapor composition

The two observations use the same saturation-pressure inputs and ideal-vapor approximation for both COSMO-SAC configurations and the fitted ChemSep NRTL baseline. ChemSep's inferred interval is 337.69–373.13 K, so the 323.15 K NRTL value is extrapolated. The Kim–Kwon fit used infinite-dilution activity data. Their VLE validation included a methanol/water isotherm near 323 K, so the first result cannot be assumed independent of their published VLE evaluation. Exact overlap of published validation rows and the historical ChemSep calibration rows is unknown. [Kurihara et al., 1995, Table 2](https://doi.org/10.1021/je00019a033), [Kurihara et al., 1993, Table II](https://doi.org/10.1021/je00011a031), [ChemSep input](../data/source-extracts/liquid-nrtl.provisional.json)

| T (K), liquid methanol x | Model | Bubble pressure (kPa) | Vapor methanol y |
|---|---|---:|---:|
| 323.15, 0.2842 | Measured | 30.620 | 0.70290 |
| | PySCF 2010 | 31.050 (+1.40%) | 0.68692 (−2.27%) |
| | Additive dispersion | 31.253 (+2.07%) | 0.68852 (−2.05%) |
| | ChemSep NRTL, extrapolated | 31.827 (+3.94%) | 0.69703 (−0.83%) |
| 346.38, 0.501 | Measured | 101.300 | 0.78700 |
| | PySCF 2010 | 101.591 (+0.29%) | 0.78269 (−0.55%) |
| | Additive dispersion | 102.028 (+0.72%) | 0.78269 (−0.55%) |
| | ChemSep NRTL | 102.490 (+1.17%) | 0.78573 (−0.16%) |

Both COSMO-SAC variants are within 5% for both bubble observables at these two points. Accurate bubble pressure at specified liquid composition provides evidence for this limited VLE calculation. Flash or column design would need measured phase fractions and compositions across the operating envelope, an independently verified phase-stability solver and caloric closure.

## Numerical references and reproduction

Run the contact and bubble comparisons and the offline checks from the workspace root.

```sh
cargo run --release -p thermo-models --example cosmo_screen
cargo test -p thermo-models --test cosmo_sac --example cosmo_screen
```

The independent fixture uses cCOSMO 1.0.3 pinned to `1b82456be38026719b16cad4076109bef3fcb309`, NumPy 2.3.5 and SciPy 1.16.3. The generator calls cCOSMO's combinatorial and residual terms explicitly, applies the five released exchange coefficients, and independently evaluates dispersion through binary cCOSMO calls and the derivative of the ternary pair potential. SciPy minimizes Gibbs energy over extract component amounts subject to the overall feed and then checks stationarity. These tests use tolerances of 1e−8 absolute in ln γ, 2e−7 in contact mole fractions and 0.04 J/mol for the Gibbs–Helmholtz derivative comparison. They also cover pure limits, Gibbs–Duhem, permutation, material balance, and failure cases. [Generator](../validation/cosmo/generate_reference.py), [fixture and input hashes](../validation/fixtures/cosmo-sac-pyscf-v1.json)

```sh
git clone https://github.com/usnistgov/COSMOSAC.git
git -C COSMOSAC checkout 1b82456be38026719b16cad4076109bef3fcb309
git -C COSMOSAC submodule update --init --recursive
python -m pip install numpy==2.3.5 scipy==1.16.3 ./COSMOSAC
python validation/cosmo/generate_reference.py /tmp/cosmo-sac-pyscf-reference.json
```

### Clapeyron 0.6.30

The workspace pin is Julia 1.11.7 with Clapeyron 0.6.30, git tree `334cbdd30299287d498109dd553afdd6aff1f69f`. `COSMOSAC10` accepts three 51-bin **area** profiles `Pnhb`, `POH` and `POT`, plus `V` and `A`. `COSMOSAC02` takes one 51-bin profile. `COSMOSACdsp` uses the 2010 residual and combinatorial terms plus epsilon and molecular class flags. Its dispersion routine uses only components 1 and 2, so the script verifies only binaries. When importing PySCF profiles explicitly, convert its `H2O` header into Clapeyron's water flag. The pinned fetch shortcut expects `WATER`, whereas cCOSMO interprets `H2O`. [Pinned Clapeyron model sources](https://github.com/ClapeyronThermo/Clapeyron.jl/tree/v0.6.30/src/models/Activity/COSMOSAC)

Clapeyron's `COSMOSAC10` uses 7.50 Å² and `R = 0.001987` kcal/(mol·K). Its compiled OH–OT matrix entry is present in only one orientation. The check gives ΔW/R of 0 and −2428.93 K for the opposite classes at −0.020 and +0.020 e/Å² and 308.15 K. The cCOSMO symmetric calculation uses 7.25 Å² and its own gas constant. The same-profile benzene/n-hexane check aligns the constants in cCOSMO and exercises only NHB bins at 308.15 K, where the OH–OT asymmetry has no effect. On the same PySCF methanol/water profiles at 323.15 K and `x_methanol = 0.2842`, Clapeyron gives ln γ of [0.238890, 0.080651] for its 2010 configuration and [0.247704, 0.082041] with its binary dispersion correction. The matched Kim–Kwon refit gives [0.301967, 0.094806] and [0.310781, 0.096195]. The differences include the exchange coefficients and effective area. The matching binary dispersion increments isolate the additive correction from the base-model comparison.

```sh
julia --project=validation/julia validation/cosmo/check_clapeyron.jl
```

The Clapeyron `use_nist_database` shortcut downloads NIST-hosted Delaware-derived profiles. The NIST code has permissive terms. Its source surface files from Delaware and Virginia Tech have academic, non-commercial terms, and the Delaware notice requires author consent to redistribute. Commercial rights for those source surfaces or their derived profiles have not been established here. Use the open PySCF subset for distributable benchmarks. [NIST code license and BioVia notice](https://github.com/usnistgov/COSMOSAC/blob/1b82456be38026719b16cad4076109bef3fcb309/README.md#license), [Delaware data notice](https://github.com/usnistgov/COSMOSAC/blob/1b82456be38026719b16cad4076109bef3fcb309/profiles/UD/Readme.txt)

### Clapeyron contact audit

The [audit script](../validation/cosmo/audit_contacts.jl) uses the same
PySCF profile bins, binned surface areas, molecular volumes, temperature and
molar feed in each comparison. It runs the stock Julia activity model and
changes one part of the calculation at a time. The activity models share a
local Julia isoactivity solver based on extract component amounts, including
trials initialized from the measured endpoints. The matched calculation uses
Clapeyron's combinatorial term and Gauss–Seidel segment iteration with the
symmetric interaction kernel, the published PySCF refit, and the 7.25 Å²
effective area. The numerical comparison covers finite-composition contacts.
[Clapeyron model source](https://github.com/ClapeyronThermo/Clapeyron.jl/blob/v0.6.30/src/models/Activity/COSMOSAC/COSMOSAC10.jl) ·
[Bell et al. COSMO-SAC reference](https://doi.org/10.1021/acs.jctc.9b01016)

| Furfural recovery | 2-MTHF at 299.40 K | CPME at 298.10 K |
|---|---:|---:|
| Derived from measured tie line | 90.74% | 90.44% |
| Stock Clapeyron 0.6.30 in the common isoactivity solver | Split unresolved | Split unresolved |
| Restore symmetric OH–OT coupling | 78.10% | 72.95% |
| Also use 7.25 Å² and the cCOSMO gas constant | 81.13% | 76.65% |
| Also apply the PySCF refit | 82.17% | 75.15% |
| Also apply the ternary dispersion correction | 80.30% | 70.67% |

The matched Julia calculation agrees with all 15 distinct splits in the
independent cCOSMO/SciPy fixture within `3.5e-10` in phase mole fractions
and molar split. Rust's successive-substitution contact solver passes
the same fixture within `2e-7`. The two Julia models that differ only by
OH–OT symmetry behave differently on the same aqueous feeds under the same
root solver. The symmetry change has no observable effect on the selected
sulfolane and N-formylmorpholine feeds, which have no active hydroxyl bins.

Clapeyron's built-in Michelsen flash also returned one active phase for the
308.15 K sulfolane and 299.40 K 2-MTHF examples. It returned two active phases
for the 298.10 K CPME example, with an infinite log-activity residual because
furfural is present in one returned phase and exactly zero in the other. A directional
Gibbs–Duhem check on the 2-MTHF and CPME feeds produced residuals of
−0.597 and −0.729 with the stock kernel, and magnitudes below `1e-10` with
the matched symmetric refit. The check perturbs furfural and water in
opposite directions at fixed temperature and total mole fraction.
[Clapeyron Michelsen flash](https://clapeyronthermo.github.io/Clapeyron.jl/dev/properties/flash/#Clapeyron.MichelsenTPFlash)

For the assumed 298.15 K common feed, the matched Julia contact reproduces
the Rust results at the displayed precision. With stock Clapeyron activities
and the same isoactivity solver, the 2-MTHF split was unresolved and CPME
gave 93.42% furfural recovery and 44.59 g water per kg of aqueous feed.
The matched CPME values are 78.23% and 17.93 g/kg. This is the effect of
the formulation choices on an illustrative feed.

The experimental tie lines test the activity model independently of the
contact solver. At liquid equilibrium, `x_extract γ_extract = x_raffinate
γ_raffinate` component by component. At the measured 299.40 K 2-MTHF
endpoints, the PySCF refit gives a furfural activity ratio of
`exp(1.0094) = 2.74` between extract and raffinate. The calculated contact
therefore shifts furfural toward the aqueous phase. At the analogous CPME
point the factor is `exp(0.8972) = 2.45`. Dispersion makes the extract water
activity still lower relative to the raffinate at both measured endpoints,
and the solved contacts transfer more water to the extract. For the
308.15 K sulfolane row, the modeled extract-to-raffinate activity ratio for
n-hexane is `exp(-0.9044) = 0.40`, which drives excessive hexane
co-extraction. None of these diagnostics depends on selecting a predicted
phase split. The measured systems were also correlated with fitted UNIQUAC
models in their source papers.
[Furfural measurements](https://trc.nist.gov/ThermoML/10.1016/j.jct.2017.02.016.html) ·
[Refinery measurements](https://trc.nist.gov/ThermoML/10.1016/j.jct.2009.10.010.html)

```sh
julia --project=validation/julia validation/cosmo/audit_contacts.jl
```

### Separate exact COSMO-RS reference

The TU Hamburg reference runs openCOSMO-RS_py 1.0.0 at `b36aab480c1bcfdcf5f45526bd686e906b9d9861`, with `default_orca`, one upstream ORCA COSMO_TZVPD conformer per compound and the `pure_component` reference state. It consumes underlying COSMO segments, element identities and the orthogonal charge descriptor. The parser converts atomic units to Å for geometry, Å² for segment area and e/Å² for charge density, and computes energy terms in the reference implementation's units. The PySCF three-profile histogram omits the segment descriptors required by this parameterization. Exact native COSMO-RS would require validated matching surface and parameter rights and a separate implementation. The reference toolkit is LGPL-3.0-only at this pin. The upstream test geometry and surface files are read locally from the pinned checkout and are absent from this repository. [TUHH repository and license](https://github.com/TUHH-TVT/openCOSMO-RS_py/tree/b36aab480c1bcfdcf5f45526bd686e906b9d9861), [Gerlach et al., 2022](https://doi.org/10.1016/j.fluid.2022.113472)

```sh
git clone https://github.com/TUHH-TVT/openCOSMO-RS_py.git
git -C openCOSMO-RS_py checkout b36aab480c1bcfdcf5f45526bd686e906b9d9861
python -m pip install numpy==2.3.5 scipy==1.16.3 ./openCOSMO-RS_py
python validation/cosmo/check_opencosmors.py openCOSMO-RS_py
```

At 323.15 K, openCOSMO-RS gives [0.349294, 0.110154] for methanol/water at x = [0.2842, 0.7158] and [1.137507, 0.000000] at x = [0, 1]. Its first result differs from the native base result by +0.047327 and +0.015348 in ln γ. The differences combine formulation and quantum input-generation effects.
