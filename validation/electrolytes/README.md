# Aqueous electrolyte reference qualification (#285)

The fixture has three independently consumable sections. `matched_nacl` checks
one binary eNRTL formulation. `matched_carbonate` checks a reduced aqueous
equilibrium problem. `observed_nacl` assesses agreement with experimental
series. The checked-in inputs fix the sources, recipes and budgets before
comparison. This evidence covers a single aqueous phase at 298.15 K.

## Reactive CO₂–water TP reference

The standalone Decimal generator solves charge and apparent-inventory
balances and computes phase splits independently of the Rust implementation.
It uses the embedded carbonate reaction constants and fixed model conventions
at 298.15 K and 101325 Pa. The nine cases include pure feeds, single-phase and
two-phase states, and a point on each side of both phase boundaries. The
comparison verifies the stated formulation. Comparison with measured VLE and
calorimetry remains separate work.

```sh
python validation/electrolytes/generate-reactive-co2-water-reference.py --check
cargo test -p thermo-solvers --locked --test reactive_co2_water_reference
```

## NaCl source and calibration record

| Purpose | Selection and provenance | Redistribution |
|---|---|---|
| Water activity | El Guendouzi, Dinane and Mounir (2001), J. Chem. Thermodyn. 33, 1059–1072, Table 4, p. 1064, observed water activity at 0.5–6 mol/kg. Seven selected relative-humidity observations, inferred from calibrated droplet growth. The reported relative-humidity uncertainty spans ±0.05% to ±0.2%. The apparatus uses a NaCl or LiCl reference solution. The two lower-molality entries that also appear in its calibration table are excluded. [Publisher](https://doi.org/10.1006/jcht.2000.0815) | Academic Press copyright on the article. The extract contains selected numerical facts with attribution. Publisher text, tables, page images and PDFs are absent. |
| Mean molal ionic activity coefficient | Wang, Yang, Zhang and Sang (2016), J. Chem. Eng. Data 61, 3027–3033, water–NaCl binary (zero CdCl₂). Seven EMF-derived values from the sodium/chloride ion-selective cell, 0.0101–0.9998 mol/kg at 100 kPa, with the combined expanded uncertainties reported by ThermoML. The extraction selects `nPureOrMixtureDataNumber=2` and property and variable number 1. [Primary paper](https://doi.org/10.1021/acs.jced.6b00075) · [NIST ThermoML record](https://trc.nist.gov/ThermoML/10.1021/acs.jced.6b00075.html) · [XML](https://trc.nist.gov/ThermoML/10.1021/acs.jced.6b00075.xml) | Public NIST archive access with publisher cooperation. The extract contains selected numerical facts with attribution. Archive files and publisher tables are absent. [Archive metadata](https://doi.org/10.18434/mds2-2422) |
| Matched eNRTL parameter set | Chen and Evans (1986), AIChE J. 32, 444–454, Table 1, NaCl row. `tau_salt_to_water=-4.5916`, `tau_water_to_salt=9.0234`, `alpha=0.2`, `rho=14.9`. Table 1 identifies Robinson and Stokes (1970) as the source of historical osmotic calibration data and lists a maximum molality of 6. The individual NaCl fit rows and weights are unspecified in the paper. The matched calculation obtains the water Debye–Hückel slope `A_phi` at 298.15 K from Chen et al. (1982), Eq. 29. [Primary paper](https://doi.org/10.1002/aic.690320311) · [Page images](https://ptacts.uspto.gov/ptacts/public-informations/petitions/1473576/download-documents?artifactId=KaPjDPrHf_WjElaXwn0bIL_t-VypyN6skV4iRfmimHGV2WLQd5WdfhM) · [Water slope](https://doi.org/10.1002/aic.690280410) | Wiley copyright on the papers. The extract contains numerical parameters and an independently derived binary expression with attribution. |

These are narrow numerical excerpts. Public access to a paper or archive does
not confer a license to redistribute the source file. The basis for retaining
the excerpts is that the underlying measurement and parameter values are
factual data. [USGS data licensing guidance](https://www.usgs.gov/data-management/data-licensing)

The 2001 and 2016 series postdate the 1986 calibration. Both are held out
for this frozen parameter set, with the hygrometer reference calibration
dependency stated above. Reclassify any row as calibration if a subsequent
parameter set uses it directly or through a derived fit. Neither the published
Pitzer-fitted activity column in the 2001 paper nor its older reference columns
are used. The EMF series represents activity coefficients inferred from
measurements, including the reference potential and individual cell calibration.
The numerical extract is reproducible from the archived property values.
Recomputing those values directly from voltages would require the original
binary cell readings and reference intercept. The archive record provides
the derived coefficients and uncertainties.

### Salt conventions

Use the molality of fully dissociated NaCl formula units in mol per kg of
water. Both true-ion molalities equal analytical salt molality `m`.
The solvent standard is pure liquid water at the same state. Ionic coefficients
refer to the hypothetical infinite-dilution molal standard state at
`m° = 1 mol/kg` and tend to unity at dilution. With the true-species mole
fractions `x_i`, a mole-fraction-normalized ionic coefficient converts as
`gamma_i,m = x_w gamma_i,x`. Compare the geometric mean of the Na⁺ and Cl⁻
coefficients. The water and salt observables are dimensionless.
`phi = -ln(a_w)/(2 M_w m)` for positive `m`, using `M_w` in kg/mol.
At zero salt, use the pure-water limit for `a_w` and `g^E/RT`; the
ionic coefficient is a limit and `phi` is undefined from this ratio.
The benchmark has no pH observable.

The pressure-independent binary calculation is evaluated at nominal
101325 Pa. The hygrometric series has unspecified absolute pressure and the
ThermoML series uses 100000 Pa. Comparison treats both as near ambient,
without pressure corrections. The claimed coverage is the sampled molalities
and single temperature for each observable. The widest sampled ranges are
0.5–6 mol/kg for water activity and 0.0101–0.9998 mol/kg for mean ionic activity.
No saturation, mixed solvent, or salt speciation model is exercised.

## Carbonate reference

Parkhurst (1995), USGS WRI 95-4227, Attachment B, `PHREEQC.DAT` supplies
three 25 °C log₁₀ K values for the equilibrium reactions below. The USGS
reference is a federal work. Only the numerical constants were transcribed.
The five feed recipes and calculated expected values are original to this
fixture. [USGS report, Attachment B](https://pubs.usgs.gov/wri/1995/4227/report.pdf#page=144)

| Reaction as written | log₁₀ K |
|---|---:|
| H₂O ⇌ H⁺ + OH⁻ | −14.000 |
| CO₃²⁻ + H⁺ ⇌ HCO₃⁻ | 10.329 |
| CO₃²⁻ + 2 H⁺ ⇌ CO₂* + H₂O | 16.681 |

`CO₂*` is the lumped dissolved molecular carbon species, including hydrated
carbonic acid in the effective first dissociation constant. The same
dimensionless molal standard state applies to neutral solutes and ions.
Use `a_i=m_i/m°` for all solutes and fix `a_w=1` for the ideal-dilute
activity model. The pressure is 101325 Pa. The pH is `-log10(a_H+)` on this
activity convention. It has no electrode calibration, liquid-junction,
total-pH, free-scale seawater or NBS-scale correction.

Each recipe gives mol of apparent solutes in 1 kg of initially added water
(water molar mass 0.018015268 kg/mol). The system is closed to carbon exchange
and equilibrates as one liquid. There is no gas reservoir, precipitation,
ion pairing or redox chemistry. The generator tracks the water changed by
reaction and converts each solute with the resulting kg of water. Total
inorganic carbon is the sum of CO₂*, HCO₃⁻ and CO₃²⁻. In this species set,
alkalinity is `n_HCO3 + 2 n_CO3 + n_OH - n_H = n_Na - n_Cl` in equivalents.
The recipes cover acidic, buffered with spectator salt, bicarbonate,
alkaline and trace-carbon mixtures, with charged species in the millimolal
range or lower except for spectator ions at approximately 5–6 mmol/kg.
They provide formulation-matched implementation evidence using source
constants. The standard PHREEQC activity corrections and species catalog
extend beyond this reduced problem. Comparing its default output to this
fixture would require matching both the activity law and species set.

A measured carbonate validation remains open. It needs a solution with known
initial carbon and alkalinity or equivalent boundaries at known T and p,
reported pH scale and calibrations, and a carbonate activity parameter set
on the same standard states. No carbonate data were fit in this slice.

## Acceptance budgets

Use `abs(actual - expected) <= atol + rtol*abs(expected)` with finite inputs
and outputs. Check every row on its declared formulation and species set.
These budgets precede any solver-to-reference or model-to-observation
comparison.

| Gate | Quantity | Budget |
|---|---|---|
| Matched NaCl | Molar excess Gibbs energy divided by RT, ln water activity, ln mean molal coefficient | `2e-9` absolute each |
| Matched NaCl | Osmotic coefficient at `m >= 0.01 mol/kg` | `2e-7` absolute, allowing the division of ln water activity by molality |
| Matched carbonate | Each species amount (mol), including water and exact-zero spectators | `1e-12 + 2e-7*abs(reference)` |
| Matched carbonate | Activity pH | `2e-7` absolute |
| Matched carbonate | H, O, C, Na and Cl material closure (mol of atoms) | `1e-12 + 1e-9*abs(feed total)` per element |
| Matched carbonate | Electroneutrality (equivalents) | `1e-12 + 1e-9*sum(abs(z_i)*n_i)` |
| Matched carbonate | Alkalinity closure (equivalents) | `1e-12 + 1e-9*abs(feed alkalinity)` |
| Matched carbonate | Natural-log mass action residual `sum(nu_i ln a_i) - ln K` | `1e-8` absolute per reaction |
| Observed NaCl | Water activity | `0.006` absolute per row, allowing experimental scatter and historical model error |
| Observed NaCl | Mean molal ionic activity coefficient | `0.04` absolute per row, compared with reported expanded uncertainties of approximately 0.033–0.034 |

For charge, use the sum of absolute charge contributions as the scaling
quantity when comparing the residual to zero. Use actual species and
activities to recompute closure even if the solver reports convergence.
Physical species amounts must be nonnegative and reaction participants
with a logarithmic activity must have positive activity.

## Reproduction and Rust integration

The [fixture](../fixtures/aqueous-electrolytes-v1.json) records the SHA-256
hashes of the inputs and generator. Python 3.14.4 with the standard library
was used locally. Generation uses 50-digit Decimal arithmetic, needs no
network or third-party packages, and never invokes the Rust engine. From
the repository root, run the three offline checks.

```sh
python3 validation/electrolytes/generate-reference.py --check
python3 validation/electrolytes/generate-reference.py --compare-observations
python3 validation/consolidate-tolerances.py
```

For intentional regeneration, substitute `--output /tmp/aqueous-candidate.json`
for `--check` and review the diff before adopting the candidate.

- `matched_nacl.cases[]` supplies the apparent salt molality and an `expected`
  record. The Rust test builds the apparent NaCl feed through the catalog and
  solver, then checks the adapter's water and molal ionic activities and the
  direct model's excess potential. The reference differentiates
  the two local-cell types plus Pitzer–Debye–Hückel on this one-dimensional
  electroneutral path using a five-point stencil. Compare the excess
  potential per mole of true species, ln water activity, ln mean molal
  coefficient and the osmotic coefficient within the declared budgets.
  At zero salt, the test uses the direct model's dilution limit and skips the
  null ratio. The positive trace case also checks the ratio with the same budget.
- `matched_carbonate.cases[]` supplies `feed_mol` keyed by apparent feed IDs
  plus `initial_water_kg`. Build the water feed as
  `initial_water_kg / water_molar_mass_kg_per_mol` mol. Match
  `expected.species_mol` by canonical species ID suffix after `aqueous:`
  and treat absent spectator ions as zero. For the ideal-dilute activity
  provider, return `ln(m_i / m°)` for the supplied current-water molalities
  and zero for `ln(a_w)`. Use the fixture temperature, pressure and reaction
  constants. Compute `expected.ph` from the returned hydrogen-ion activity.
  Recompute the elemental, alkalinity, charge and reaction residuals from
  the solved state using each case's totals and the section's stoichiometry.
  The reference eliminates carbon with the three activity ratios, solves
  oxygen conservation for the remaining solvent water, and brackets and
  bisects electroneutrality in pH.
- `observed_nacl.source_series` contains separate `hygrometry` and `emf`
  series with explicit `columns` and `rows`. Evaluate the frozen eNRTL
  model at each supplied molality and nominal model pressure. Evaluate
  the water activity and molal mean activity agreement separately from
  the matched fixture, using the observation budgets above.

### Results and hosted checks

The offline check reproduced all 7 matched NaCl cases, 5 carbonate cases
and 14 selected NaCl observations byte for byte. All carbonate cases
closed each material, charge and natural-log reaction residual to within
`1e-35` in the Decimal calculation. Reference pH ranged from 4.528719 for
the carbon dioxide feed to 10.744431 for the sodium carbonate feed.
The frozen independent eNRTL calculation passed all 7 water-activity rows
(maximum absolute error 0.00348266 at 6 mol/kg) and all 7 mean-activity
rows (maximum absolute error 0.0306539 at 0.0101 mol/kg).
The [Rust fixture tests](../../crates/thermo-solvers/tests/aqueous_electrolyte_reference.rs)
passed all three case groups in isolated Rust execution. The tests exercise
apparent NaCl recognition and the eNRTL adapter, and check ideal-dilute
carbonate balance and mass-action residuals against the independent recipe.
The experimental evidence covers the two sampled NaCl activity observables.

Run these commands on hosted workers using the pinned Rust toolchain
and Julia 1.11.7. The live Clapeyron
check also exercises the existing PR and NRTL regression suite.

```sh
cargo fmt --all -- --check
cargo test -p thermo-models --test enrtl --locked
cargo test -p thermo-solvers --test aqueous_speciation --test aqueous_electrolyte_reference --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
julia --project=validation/julia -e 'using Pkg; Pkg.instantiate()'
julia --project=validation/julia validation/julia/check.jl
```
