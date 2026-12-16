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
comparison verifies the stated formulation. See the [experimental comparison
for the temperature-dependent solver](#comparison-with-measured-co₂-uptake-and-dissolution-heat).

```sh
python validation/electrolytes/generate-reactive-co2-water-reference.py --check
cargo test -p thermo-solvers --locked --test reactive_co2_water_reference
```

## Reactive CO₂–water PH reference

The independent 60-digit Decimal reference uses a charge-balance solve on
the true-solvent mass basis, then closes the apparent phase inventories and
the enthalpy balance. It reads pinned pure-water saturation and ideal-gas
caloric inputs. The fixture records the analytical reaction constants and
the formulation, includes each single-phase limit and both sides of each
phase transition, and reserves two targets outside the enthalpy bracket.
The same reference states exercise the Rust TP calculations and the PH
inverse. All comparison budgets are registered in
[`validation/tolerances.json`](../tolerances.json).

```sh
python validation/electrolytes/generate-reactive-co2-water-ph-reference.py --check
cargo test -p thermo-solvers --locked --test reactive_co2_water_reference
```

### Comparison with measured CO₂ uptake and dissolution heat

Fonseca, Almeida and Fachada (2007) measured dissolved CO₂ by the change in
gas volume and calculated the apparent liquid mole fraction using virial and
solvent vapor corrections. Their 14 CO₂–water points span 290.27–302.93 K and
postdate the 2003 Henry correlation used here. Use the experimental `x₂`
column in the CO₂ block of Table 2 on printed p. 1410.
It reports uptake normalized to 101325 Pa **CO₂ partial pressure** with
Henry's law. The authors report a mole-fraction uncertainty of `1e-6` and
repeatability of about 0.5%. The ThermoML compiler evaluated separate 95%
expanded uncertainties of `1.1e-5` to `1.5e-5` in absolute mole fraction. The
paper specifies the pressure basis for ThermoML's generic pressure field.
[Primary paper, Sections 3.1–3.2 and Table 2](https://www.eq.uc.pt/~fonseca/artigos/Automated_apparatus_for_gas_solubility_measurements.pdf#page=4) ·
[NIST ThermoML dataset](https://trc.nist.gov/ThermoML/10.1016/j.jct.2007.05.013.html) ·
[JSON data and compiler uncertainties](https://trc.nist.gov/ThermoML/10.1016/j.jct.2007.05.013.json)

For each temperature, run `reactive_co2_water_thermal_tp` with 1 mol of
apparent water, 1 mol of apparent CO₂ and 101325 Pa total pressure. Calculate
`x_CO2` from the apparent liquid inventories and `p_CO2 = y_CO2 * 101325 Pa`
from the vapor inventories. Put the published `x₂` on the model's pressure
basis using `r = p_CO2 / 101325 Pa` and `x_adjusted = r x₂ / (1 − (1 − r) x₂)`.
This scales the measured carbon-to-water molar ratio by `r`. Map the absolute
uncertainty by multiplying it by `r / (1 − (1 − r) x₂)²`. Dissociation adds a
small nonlinearity, so the pressure adjustment is a dilute approximation.

The signed relative differences `(x_CO2 − x_adjusted) / x_adjusted` ranged
from −3.03% at 290.27 K to +0.86% at 302.13 K, with a mean absolute difference
of 0.88%. Thirteen points fall within the mapped compiler uncertainties. At
290.27 K the model falls short by `2.29e-5` in liquid mole fraction, against
a mapped uncertainty of `1.47e-5`. The series covers measured total liquid
uptake from 290.27 to 302.93 K. Vapor water content, pH and the ends of the
288–313 K solver interval still need independent measurements.

Berg and Vanderzee (1978) used solution calorimetry in excess NaOH and a
thermochemical cycle to obtain the standard gas-to-neutral-aqueous CO₂
dissolution enthalpy at 298.15 K. The original abstract gives
`−(4720 ± 40) cal_th/mol`, or `−19.748 ± 0.167 kJ/mol` using
4.184 J/cal_th. The model's neutral CO₂* standard is `−R × 2300 K`, or
`−19.123 kJ/mol`. It predicts 0.625 kJ/mol less heat release, 3.17% of the
experimental magnitude and greater than the reported uncertainty. This
comparison treats the model's lumped neutral pool as the experimental neutral
aqueous standard. The constant slope leaves the transfer heat independent of
temperature. Qualification of the PH model against finite-feed calorimetry
and of the temperature dependence of dissolution heat remains open.
[Primary paper and abstract](https://doi.org/10.1016/0021-9614(78)90029-0) ·
[Original abstract mirror](https://auth.eurekamag.com/research/089/026/089026785.php)

### CCS neutral CO₂* dilute solution heat screen (#286)

Koschel, Coxam, Rodier and Majer (2006), §3.1.2 and Table 4 on printed
p. 116, give binary-water dilute solution heats from the initial
composition dependence of the measured flow-mixing heats. The reference
is real pure CO₂ at the measurement temperature and total pressure. The
heats and the authors' reported uncertainties below are per mole of
dissolved CO₂. Table 4 also reports derived hydration values on the
ideal-gas reference at 0.1 MPa, using separate residual enthalpy models.
[Original article and Table 4](https://doi.org/10.1016/j.fluid.2006.06.006) ·
[Article copy](https://www.academia.edu/117681427/Enthalpy_and_solubility_data_of_CO2_in_water_and_NaCl_aq_at_conditions_of_interest_for_geological_sequestration)

NIST ThermoML dataset 1 reproduces the eight Table 3 saturation
compositions and pressures, including 19.47 MPa at 373.1 K. Dataset 2
archives 143 finite-feed mixing heats from Tables 1–2. Its final binary
isobar is 19.50 MPa at 373.1 K, as printed in Table 2. For example, the
323.1 K, 2.06 MPa, overall `x_CO2 = 0.0032` entry is −0.0474 kJ per mole
of mixed feed in the archive and −47.4 J/mol after restoring the sign in
Table 1. The archive's compiler uncertainties apply to those archived
properties. The comparisons below use the original Table 4 pressures
and uncertainties for the derived dilute heats.
[NIST ThermoML record](https://trc.nist.gov/ThermoML/10.1016/j.fluid.2006.06.006.html) ·
[Archived JSON](https://trc.nist.gov/ThermoML/10.1016/j.fluid.2006.06.006.json)

For each retained row, evaluate `NeutralCo2Standard::evaluate(T, p)` and
`eos_cg_co2_rich_root(T, p, 0.0, RootSelection::MinimumGibbs)` with total
pressure in Pa. The Rust prediction uses
`(liquid.transfer_enthalpy_j_mol - root.state.residual_enthalpy) / 1000`.
The liquid term is relative to ideal CO₂ at the same temperature and
1 bar. Subtracting the dry, pure-CO₂ EOS-CG enthalpy departure puts the
prediction on Table 4's real-CO₂ reference. All heat columns are in
kJ/mol CO₂. Signed error is prediction minus the Table 4 heat.

| T (K) | p (MPa) | Table 4 heat ± reported uncertainty | Rust liquid transfer | Rust pure CO₂ departure | Predicted heat | Signed error |
|---:|---:|---:|---:|---:|---:|---:|
| 323.1 | 2.06 | −14.8 ± 0.7 | −15.182 | −0.753 | −14.429 | +0.371 |
| 323.1 | 5.10 | −13.1 ± 0.3 | −15.130 | −2.124 | −13.006 | +0.094 |
| 323.1 | 10.53 | −7.5 ± 0.3 | −15.036 | −7.101 | −7.935 | −0.435 |
| 323.1 | 14.20 | −5.6 ± 0.2 | −14.971 | −9.259 | −5.712 | −0.112 |
| 323.1 | 20.20 | −4.7 ± 0.2 | — | — | Outside screening range | — |
| 373.1 | 5.05 | −6.3 ± 0.4 | −7.874 | −1.393 | −6.481 | −0.181 |
| 373.1 | 10.08 | −4.6 ± 0.2 | −7.844 | −3.054 | −4.789 | −0.189 |
| 373.1 | 19.47 | −1.8 ± 0.1 | −7.779 | −6.321 | −1.458 | +0.342 |

Both Rust paths reject 20.20 MPa under the inclusive 2–20 MPa screening
bounds. Five of seven retained heats are within the reported uncertainties,
with a mean absolute error of 0.247 kJ/mol. The candidate releases too much
heat at 323.1 K and 10.53 MPa and too little at 373.1 K and 19.47 MPa.
These frozen-coefficient holdouts screen the combined dilute liquid and pure
CO₂ models. The [Decimal fixture](../fixtures/neutral-co2-standard-reference-v1.json)
checks reproduction of the volume fit and pressure integral. Direct
finite-feed calorimetry and independent dilute volume qualification remain
open.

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
