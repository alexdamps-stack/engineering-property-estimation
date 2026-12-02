# Reactive CO₂–water TP flash (#286)

`thermo_solvers::co2_water::co2_water_tp` is a native binary TP entry point.
It accepts apparent moles in `[water, carbon-dioxide]` order, absolute pressure
and temperature. Its model domain is **298.15–303.2 K and 100–600 kPa**, with
liquid loadings through **0.25 mol apparent CO₂ per kg apparent liquid water**.
The cap applies to the liquid inventory. A CO₂-rich feed can be vapor or can
split into a dilute liquid and a CO₂-rich vapor. The domain excludes salts,
added acid or base, amines, other gases, solids, hydrates and dense CO₂ phases.
This is a low-pressure dilute model. The empirical holdout covers bulk liquid
solubility at 303.1 K, and phase-boundary and speciation coverage is primarily
equation-based.

## Standards and phase selection

The liquid uses ideal mixing of true species. The water activity is its true
mole fraction, and each solute activity is its true mole fraction divided by
`M_water × 1 mol/kg`. The latter approaches the dimensionless molality at
infinite dilution. The solver reuses the existing carbonate network and the
catalog's 298.15 K constants. Its dedicated data entry point applies the
constant-enthalpy van't Hoff correction over this interval, using PHREEQC's
reaction signs and enthalpies. The ordinary speciation entry point still uses
its original point domain. The TP approximation drops pressure dependence of
the liquid standards and reaction constants.
[USGS PHREEQC.DAT, Attachment B](https://pubs.usgs.gov/wri/1995/4227/report.pdf#page=144)

The vapor uses `f_i = y_i p`, with unit fugacity coefficients for both species.
Water has a pure-liquid reference and `f_w^L = x_w p_sat(T)`. Neutral
dissolved carbon uses `f_CO2^L = x_CO2* H_x(T)`, where `H_x` is the
infinite-dilution fugacity divided by solute mole fraction at pure-water
saturation. Both pressure functions follow IAPWS G7-04. The model omits
Poynting corrections and gas nonideality. At 600 kPa a water reference volume
of approximately 18 cm³/mol would give a log Poynting correction of roughly
0.0044. Gas-phase deviations are composition-dependent, especially for water
in CO₂-rich gas. The Valtz spot comparison below screens their effect on the
coexistence compositions. The approximation has no general gas-phase
accuracy claim. [IAPWS G7-04, equations (3) and (4)](https://iapws.org/technical-guidance/release/HenGuide)

The reduced catalog's neutral CO₂(aq) is the effective molecular pool CO₂*,
with dilute hydration included in the net dissociation constant. The Henry
relation uses this neutral pool, treating its small hydration correction to
the volatility standard as negligible here. Total dissolved inorganic carbon
is CO₂* + HCO₃⁻ + CO₃²⁻, on the apparent CO₂ basis. Apparent water follows
the total H/O inventory, including water consumed by dissociation. True
species amounts and activities are returned separately from the conserved
apparent phase amounts. Only neutral water and CO₂ enter the vapor.

At fixed T and p the dilute liquid loading is bracketed between zero and the
liquid cap. Speciation closes the charge and mass-action system at each
trial. The scalar tie-line equation requires the two liquid fugacities to
sum to the prescribed pressure. Those fugacities define the gas endpoint.
The binary lever rule compares the apparent feed to both coexistence
endpoints and returns only material phases. An out-of-range T or p raises
`OutsideValidityDomain`, and the bracket and iteration budget are checked
explicitly. Apparent closure and two-phase fugacity residuals are returned
alongside the existing chemical closure evidence.

## Evidence and source rights

| Source | Use and provenance |
|---|---|
| [Valtz et al. (2004)](https://doi.org/10.1016/j.fluid.2004.10.013) | Static-analytic measurements of both phase compositions. Tables 6–7 contain a paired in-domain point at 298.28 K and 504 kPa. The independent equations predict about 3.9% lower apparent liquid CO₂ and 2.8% lower vapor water than the reported binary compositions. Higher-pressure rows and other isotherms extend beyond the model. The article carries an all-rights-reserved notice, and this cross-check retains a citation and derived deviations with the source numbers at the publisher. |
| [Skylogianni et al. (2020)](https://doi.org/10.1016/j.jct.2020.106176) | The CC BY 4.0 [version of record, p. 11, Table A.1](https://openarchive.usn.no/usn-xmlui/bitstream/handle/11250/2675645/Skylogianni_%2BCO2%2Bsolubility%2Bin%2Bmixtures%2Bof%2BMDEA%2Bwith%2BMEG%2C%2BMEG%2BH2O%2Band%2BH2O%2Band%2BTEG_%2Bincluding%2Bsupporting%2Binformation.pdf?sequence=3#page=11) places the binary pure-water validation data in **Table A.1**. Table A.3 concerns MDEA/MEG isotherms. The two retained 303.1 K rows are inferred bulk uptake with published standard uncertainties. Their reported liquid fraction is on an apparent basis, and the flash uses measured total pressure. The difference between total and pre-injection residual pressure is the authors' inferred CO₂ partial pressure. It supplies context for the measurements. |
| [AquaSolDB v2.1](https://doi.org/10.5281/zenodo.23470595) and [GasBrineBench](https://doi.org/10.5281/zenodo.22834145) | Candidate indexes for broader gas solubility, water content and solution enthalpy. Their CC BY 4.0 compilation notices are distinct from the original studies' terms. GasBrineBench explicitly limits its license to its compilation. The fixture uses the two CC BY rows from the original article. |
| [IUPAC–NIST Solubility Database](https://srdata.nist.gov/solubility/sol_detail.aspx?sysID=62_1) and [NIST ThermoML](https://www.nist.gov/mml/acmd/trc/thermoml) | The first provides historical source indexes and evaluated/modelled solubility and dissolution enthalpy. ThermoML's archive ends at 2019 and distributes participating publishers' values with their permission. The archive has a [Koschel et al. calorimetry record](https://trc.nist.gov/ThermoML/10.1016/j.fluid.2006.06.006.html) for higher-pressure CO₂ dissolution, outside this TP envelope. These entries are source leads. |
| [IAPWS G7-04](https://iapws.org/technical-guidance/release/HenGuide) and [USGS WRI 95-4227](https://pubs.usgs.gov/wri/1995/4227/report.pdf#page=144) | Only numerical coefficients and reaction enthalpies are extracted for implementation. The USGS tabulation is a federal work. The IAPWS guideline remains at the source. |

The measured rows postdate IAPWS G7-04 and are independent of its fit.
The stand-alone Python generator solves directly in true mole fractions,
using the charge cubic and a separate normalization solve. Native Rust
uses the molality-based carbonate solver and the apparent loading as the
outer unknown. The input file fixes the budgets before comparison and the
fixture records SHA-256 for the input, two parameter extracts and generator.
Nine equation cases cover pure feeds, trace CO₂, a fixed-feed pressure change,
and both sides of bubble and dew boundaries. The two measured comparisons
differ by 0.20 and 0.13 of the authors' standard uncertainty against a
predeclared limit of 1.5. The fixture separately budgets phase and species
amounts, fugacities, component/element balance, charge and log residuals.
The 300 K IAPWS check value for log Henry's constant agrees within the
precision printed in Table 6.
These comparisons address equilibrium and material closure.

## Caloric and package integration gate

Use the common engine ideal-gas convention for a future caloric model.
For pure apparent water and CO₂ vapor, set `h = s = 0` at 298.15 K and
100000 Pa with NASA7 sensible heat and ideal mixing entropy. Map liquid
standards to that same basis through `μ_i,L° − μ_i,V° = RT ln(f_i,L°/p°)`
for water and neutral CO₂, using a consistent activity scale for each
standard. The Gibbs–Helmholtz transfer enthalpy is
`−RT² d ln(f_i,L°/p°)/dT` at fixed pressure. For the aqueous reactions,
`Δ_rH° = RT² d ln(K)/dT` with the catalog's stoichiometric signs.
Use one consistent charged-species reference convention and sum true
species enthalpies per apparent mole. This accounts for reaction enthalpy
once. Ideal mixing contributes entropy but zero excess enthalpy for the
present temperature-independent mixing term.

The present Henry slope gives a provisional dissolution enthalpy of about
−19.06 kJ/mol at 298.15 K when pressure corrections are ignored. The primary
Berg and Vanderzee standard-state calorimetric result is approximately
−19.75 ± 0.17 kJ/mol. Resolve the standard-state and pressure-path effects
and predeclare a caloric acceptance budget before integrating PH. Qualify
the water transfer and liquid volume from the same potential, check the
reaction and dissolution derivatives and obtain independent sensible and
phase-change enthalpy evidence through the chosen T–p interval.
[Berg and Vanderzee (1978)](https://doi.org/10.1016/0021-9614(78)90029-0)

This TP result type carries apparent phases and chemical evidence.
`FlowsheetPackage::tp` requires `PhaseProperties`, including volume,
density, residual enthalpy, enthalpy, entropy and heat capacity. Its PH
entry requires the same caloric reference. Package registration remains
disabled until those properties are available and verified. The remaining
integration work includes TP-to-PH round trips through phase appearance
and disappearance, scaled energy closure, a closed flowsheet case, and
project save/reload.

## Verification commands

On the hosted Rust jobs, run the focused integration test and standard
workspace checks. Run the Clapeyron standard check on Ubuntu with Julia
1.11.7 and the locked project. Clapeyron verifies the existing PR/NRTL
paths. The Python fixture supplies the reactive TP reference.

```sh
python3 validation/electrolytes/generate-reactive-co2-water-reference.py --check
python3 validation/consolidate-tolerances.py
cargo fmt --all -- --check
cargo test -p thermo-solvers --locked --test reactive_co2_water
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
julia --project=validation/julia -e 'using Pkg; Pkg.instantiate()'
julia --project=validation/julia validation/julia/check.jl
```
