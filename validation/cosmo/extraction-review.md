# COSMO extraction model review

The target is 5% relative error for recovery and the other reported material
KPIs of a single isothermal equilibrium contact. These cases use equal masses
of the measured raffinate and extract to reconstruct each test feed. The feed
and KPI references are derived from equilibrium measurements. They are distinct
from a plant or pilot outlet test with a separately measured feed. The resulting
comparison covers equilibrium selectivity, water or hexane carryover, recovery
and phase flow. It supplies no extraction rate, heat duty or solvent recycle
qualification.

## What changed in the Rust calculation

The [native example](../../crates/thermo-models/examples/cosmo_screen.rs) tries
the existing Rachford–Rice iteration first. If that search fails, it tries a
damped Newton solve of equal liquid activities in logit component allocations.
Every trial preserves the component balance. It accepts a root only below the
homogeneous Gibbs energy at the same feed and temperature. Among fallback
roots it retains the lowest Gibbs energy found with the finite set of starts.
This is an isothermal two-liquid contact search with no global stability
certificate.

The second 303.15 K N-formylmorpholine contact now finds a weak split using the
PySCF refit with additive dispersion. Rust reproduces the matched Julia result
within `2e-7` absolute in phase compositions and molar phase fraction. The
decrease in Gibbs energy per mole of feed is `−5.42953e-5 RT`. The predicted
benzene recovery is 89.36% against 42.76% from the measured tie line. Hexane
carryover is 83.34% against 10.74%. This isolates a solver issue and quantifies
the much larger remaining model error.
[Julia diagnostic](audit_contacts.jl) ·
[Earlier equation-by-equation comparison](../../docs/cosmo-sac-status.md)

## Model and profile combinations

- **COSMO-SAC 2010 with DMol³ profiles.** Use the University of Delaware
  three-profile data from the NIST cCOSMO repository and its Hsieh 2010
  parameters, with symmetric OH–OT interactions and a 7.25 Å² effective area.
  The archived profile index covers 2-MTHF, benzene, hexane, sulfolane and
  N-formylmorpholine. An exact CPME profile was unavailable in the index.
  The profile archive has academic-use and redistribution restrictions.
  [Hsieh 2010](https://doi.org/10.1016/j.fluid.2010.06.011) ·
  [NIST cCOSMO benchmark](https://doi.org/10.1021/acs.jctc.9b01016) ·
  [Profile archive terms](https://github.com/usnistgov/COSMOSAC/blob/1b82456be38026719b16cad4076109bef3fcb309/profiles/UD/Readme.txt)
- **COSMO-SAC 2010 with PySCF profiles.** Use all three segment classes and the
  matched Kim–Kwon refit. The existing additive dispersion variant uses the
  legacy binary corrections in a pairwise excess Gibbs potential. Hsieh's
  original dispersion regression targeted binary vapor–liquid equilibrium
  and used DMol³ surfaces. The pairwise extension here is a sensitivity test
  for ternary liquid–liquid equilibrium. The published atom table has no
  sulfur term for sulfolane.
  [PySCF database and refit](https://doi.org/10.1002/aic.70652) ·
  [Hsieh dispersion formulation and erratum](https://mb.uni-paderborn.de/fileadmin-mb/tdy/Publikationen/Veroeffentlichungen/COSMO-SAC-dsp.pdf)
- **Calibrated excess Gibbs energy.** Test three symmetric or six directed
  pair coefficients added to the PySCF base. The symmetric correction is
  `Σ(i<j) Aij xi xj`, and the directed correction is `Σ(i≠j) Aij xi² xj`.
  Both scale with `313.15 K / T`. Derive every activity coefficient from
  the same potential, then fit differences in log activities at measured
  endpoints. Also test six directed NRTL parameters with the same temperature
  scaling and fixed `α = 0.30`. A separate NRTL run fixes Glass's
  water–2-MTHF pair and fits only the four furfural interactions.
  [Glass thesis, Eq. 3.7 and Tables E.4–E.5](https://publications.rwth-aachen.de/record/758817/files/758817.pdf?version=1#page=108)
- **Measured tie-line interpolation.** Sample material splits from zero to one
  along each training tie line, including water–ether binary anchors.
  Interpolate extract component inventories in
  temperature and the two independent feed mass fractions. Compute raffinate
  inventories by subtraction. A point outside the training hull or yielding
  nonpositive outlet inventories returns no estimate. This option is useful
  for interpolating a lab-scale material balance. It provides no activity,
  caloric or extrapolation model.

In the independent comparison, all activity models use the same constrained
Gibbs minimization over extract component amounts, with subsequent isoactivity
refinement. The solver receives only the feed and model and uses six generic
starts. It screens for a Gibbs energy decrease and a maximum log-activity
residual below `1e-8`. A missing split means the search returned no admissible
root. Positive results are local equilibrium candidates from that search.

## Datasets and reproducibility

Read reported mass fractions by their component and phase IDs. Reconstruct the
missing mass fraction by closure. Withhold every third row starting at row 2
and the original Rust example cases. Regress the other rows. The ether
correction and generic NRTL fits also include temperature-matched binary
miscibility endpoints within the training temperature spans. The Glass pair
comes from the independent thesis fit and is fixed before regression.
For independent CPME checks, use all 16 Zhang tie lines at 303.15 and 313.15 K.
The eight 293.15 K rows are below the comparison window.
The liquid activity calculations use the same pure-liquid reference for both
phases and omit pressure dependence across the near-atmospheric studies.
[Männistö furfural archive](https://trc.nist.gov/ThermoML/10.1016/j.jct.2017.02.016.html) ·
[Mahmoudi refinery archive](https://trc.nist.gov/ThermoML/10.1016/j.jct.2009.10.010.html) ·
[Zhang CPME archive](https://trc.nist.gov/ThermoML/10.1021/acs.jced.8b00222.html)

The script records archived source SHA-256 values, source row numbers,
measured phase compositions, fitted coefficients, calculated phase
inventories and the five material KPIs. It uses cCOSMO 1.0.3 at
`1b82456be38026719b16cad4076109bef3fcb309`, NumPy 2.3.5 and SciPy 1.16.3.
Download the JSON from the three ThermoML archive pages above. The DMol³
comparison accepts a local checkout of the NIST archive.

```sh
OPENBLAS_NUM_THREADS=1 python validation/cosmo/compare_extraction_models.py \
    furfural.json refinery.json external.json comparison.json \
    --dmol-profiles /path/to/COSMOSAC/profiles/UD/sigma3
```

For a single contact add `--system cyclopentyl-methyl-ether --contact 303.15
0.025 0.475`. This specifies 1 kg of a 5 wt% aqueous furfural feed and 1 kg of
pure solvent per 2 kg of combined feed. It reports the same split metrics for
each model, including the interpolation when the feed lies inside its hull.

## Recovery and phase quality on reserved feeds

The denominator includes every reserved row. An unresolved split or a point
outside the interpolation hull counts as a miss. Reported mean and maximum
errors describe evaluated points.

| Model | 2-MTHF recovery within 5% | CPME independent recovery within 5% | Sulfolane recovery within 5% | N-formylmorpholine recovery within 5% |
|---|---:|---:|---:|---:|
| Matched DMol³ COSMO-SAC 2010 | 0/13 | No profile | 0/7 | 0/8 |
| PySCF COSMO-SAC 2010 | 1/13 | 0/16 | 0/7 | 0/8 |
| PySCF with additive dispersion | 0/13 | 0/16 | No sulfur data | 0/8 |
| PySCF with fitted asymmetric correction | 13/13 | 16/16 | 4/7 | 1/8 |
| NRTL fitted to measured LLE | 10/13 | 16/16 | 3/7 | 2/8 |
| NRTL with the fixed Glass pair | 13/13 | — | — | — |
| Measured tie-line interpolation | 12/13 | 15/16 | 2/7 | 5/8 |

Switching from the PySCF refit to the matched DMol³ model did not resolve the
extraction error. The mean absolute 2-MTHF recovery errors were 17.77%
and 19.46% respectively. The effect on selectivity was substantial in both
cases, with mean absolute errors of 75.81% and 58.56%. The PySCF base gave
seven sulfolane splits and overpredicted the benzene recovery by a mean 83.13%.
The paired DMol³ setup found one split in seven cases, with a 99.25% recovery
error. Using a different molecular profile source substantially changes the
phase map, without grounding it to the measured splits.

At the 299.40 K measured 2-MTHF tie line, the PySCF base gives a furfural
extract-to-raffinate activity ratio of 2.744. That corresponds to a chemical
potential difference of about 2.51 kJ/mol at the observed compositions.
The equilibrium solver reduces this difference to zero by moving furfural
toward the raffinate. The root is valid for the model and predicts the
wrong material transfer for the experiment.

The fitted asymmetric COSMO correction kept 2-MTHF recovery within 4.28% on
all 13 test cases. The water carryover was within 5% on only two of those cases.
Fixing the water–2-MTHF NRTL pair to Glass's thesis values reproduced three
published binary splits to within `1e-5` absolute mole fraction. The extended
ternary NRTL fit kept furfural recovery within 1.56% and solvent recovery
within 2.72% across all 13 test cases. Its water carryover still missed
the 5% target on all 13. Binary miscibility and solute recovery therefore
give complementary checks, with the ternary carrier partition needed for
solvent-regeneration calculations.

For independent CPME recovery, the six-coefficient COSMO correction brought
the worst error down from 22.22% to 1.21%. It also kept extract mass fraction
within 1.03% and solvent recovery within 0.39% on all 16 cases. Its mean
water carryover error was 26.34%, with a maximum of 45.62%. That fit gives
a recovery estimate where the extraction section can tolerate uncertainty
in the carrier inventory. Use measured water and solvent transfer to
benchmark the recovery train as a separate process calculation.

The fitted CPME NRTL model is the stronger option for the native extraction
benchmark. It kept the recovery error within 1.46% for all 16 independent
Zhang cases and the solvent recovery error within 0.51%. Water carryover
was within 5% on 12 of 16, with a mean absolute error of 4.28% and a maximum
of 9.24%. The Rust example uses the existing NRTL implementation and the
frozen fit at 313.15 K with `τ(T) = τ(313.15 K) × 313.15 K / T`. It checks
the recoveries against the measured tie lines and a solution against
independently minimized Gibbs energy. Across feeds reconstructed at 25%,
50% and 75% extract by mass, all 48 model recoveries stay within 5%.
The maximum relative recovery error across these feeds is 3.79%. Water
carryover meets the 5% target in 34 of 48, with a maximum error of 10.64%.
This is a material equilibrium
benchmark at 303.15 and 313.15 K, with vapor, enthalpy and density qualification
required for a production package.
[Fit and measured source rows](../../data/source-extracts/cpme-furfural-nrtl-v1.json) ·
[Rust benchmark](../../crates/thermo-models/examples/cosmo_screen/cpme.rs) ·
[Matched Clapeyron verification](check_cpme_nrtl.jl)

For the in-window CPME results from Zhang, the measured-data interpolation
returned all 16 splits. Its mean absolute recovery error was 1.29% and the
maximum was 5.52%. Its water carryover errors averaged 4.53% with a maximum
of 9.07%. The same-feed estimates below illustrate why water and solvent
carryover matter even when the predicted recoveries are close.

| 303.15 K, 1 kg of 5 wt% aqueous furfural and 1 kg of solvent | Furfural recovery | Water into extract | Solvent into raffinate |
|---|---:|---:|---:|
| 2-MTHF with measured tie-line interpolation | 89.69% | 39.78 g | 111.72 g |
| CPME with measured tie-line interpolation | 89.12% | 7.43 g | 9.58 g |

These are illustrative interpolated operating points within the measured
composition hulls. The 5% recovery result supports preliminary material
balances and comparing solvent load on the recovery section. The remaining
water errors, the sparse refinery dataset and the absence of validated
calorics limit this use to the measured window.

The Zhang comparisons also cover feeds made with 25% and 75% extract by
mass on the same tie lines. At 25%, interpolation meets the 5% recovery
target on 13 of 16 feeds, with a maximum error of 13.33%. At 75% it meets
the target on all 16, with a maximum error of 1.91%. The low-extract-rate
regime needs its own validation for solvent circulation and product yield.

## What the literature suggests for integration

Tuppurainen et al. use COSMOtherm activities to regress NRTL for conceptual
process screening. That makes the screening calculation easier to run in a
flowsheet. The same predictions still underlie the fitted NRTL parameters.
For process validation Männistö uses measured LLE, VLE and excess enthalpy in
a UNIQUAC-HOC regression. The HOC correction is on the vapor side and does not
enter isoactivity of two liquids at the same temperature and pressure.
[COSMO-RS process screening](https://doi.org/10.1016/j.compchemeng.2024.108835) ·
[Männistö thesis](https://research.aalto.fi/en/publications/phase-equilibria-of-aqueous-bio-component-mixtures-with-different/)

For refinery aromatics, the sulfolane and N-formylmorpholine UNIQUAC
correlations reported by Mahmoudi and Lotfollahi are the direct process
references. Buzzi Ferraris et al. provide a further UNIQUAC reference with
measured N-formylmorpholine/n-hexane binary endpoints and a separate
N-formylmorpholine/n-heptane/benzene ternary. The latter is a complete
benchmark for a heptane-containing cut. Any transfer of interaction terms to
the hexane ternary requires its own test against the measured phase split.
[Mahmoudi and Lotfollahi](https://doi.org/10.1016/j.jct.2009.10.010) ·
[Buzzi Ferraris et al., Tables 3 and 6](https://doi.org/10.1021/je980168o)

OpenCOSMO-RS 24a is the practical next independent predictive baseline. Its
parameter set and cavity generation use matched ORCA 6.0 surfaces and
conformers. OpenCOSMO-RS 25a adds segment dispersion derived from atomic
polarizabilities, with a coupled refit of hydrogen bonding and misfit
parameters. The paper reports improved predictions for many aqueous groups,
alongside persistent errors with polar oxygenates and failures to split in
some groups. The current binned PySCF profiles lack the raw surface and
polarizability descriptors. A process comparison needs complete, matched,
reusable conformer files for each ternary mixture. Public upstream examples
contain some individual reference molecules.
[24a](https://doi.org/10.1016/j.fluid.2024.114250) ·
[25a](https://doi.org/10.1016/j.ces.2025.122170) ·
[ORCA workflow](https://github.com/TUHH-TVT/openCOSMO-RS_conformer_pipeline)

The [OpenCOSMO-RS reference script](check_opencosmors.py) runs 24a and 25a
using the same upstream ORCA methanol and water surfaces with polarizabilities.
It uses the same CoolProp saturation correlations and ideal-vapor assumption
as the Rust screen. At 323.15 and 346.38 K, 24a bubble pressure errors were
+5.66% and +2.95%, and 25a errors were +9.12% and +4.66%. Vapor composition
errors were below 1% in both. The existing PySCF COSMO-SAC models were within
2.3% on both pressure and vapor composition. These two observations favor
the current model for this binary VLE example. The comparison supplies no
accuracy claim for openCOSMO-RS on the extraction mixtures.
[Kurihara et al. 1995](https://doi.org/10.1021/je00019a033) ·
[Kurihara et al. 1993](https://doi.org/10.1021/je00011a031)
