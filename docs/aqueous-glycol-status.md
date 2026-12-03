# Aqueous glycol utility properties (#343)

The `property_packages::{AqueousGlycol, GlycolKind, GlycolState}` API evaluates
one binary coolant at a fixed composition, independently of the process package.
The Utility Manager can map the existing glycol service labels to
`GlycolKind::EthyleneGlycol` and `GlycolKind::PropyleneGlycol`. Build the coolant
with `AqueousGlycol::new(kind, glycol_mass_fraction)`, then call
`state_tp(Temperature, Pressure)` for the supply and return. The typed inputs
use kelvin and absolute pascals. The fraction is kg of glycol per kg of solution.

| Result | Units and basis |
| --- | --- |
| `density_kg_per_m3` | kg of solution per m³ |
| `enthalpy_j_per_kg` | J/kg of solution |
| `cp_j_per_kg_k` | J/(kg of solution · K) at fixed pressure and composition |
| `dynamic_viscosity_pa_s` | Pa·s |
| `thermal_conductivity_w_per_m_k` | W/(m·K) |
| `freezing_temperature_k()` on the coolant | K at onset of freezing |

Use the same coolant instance for both endpoints. With `MassFlow` in kg/s,
heat absorbed by the coolant is
`mass_flow.value() * (return_state.enthalpy_j_per_kg - supply.enthalpy_j_per_kg)`
in W. Reverse the sign for the corresponding heat into the process unit.
The model, dataset revision, caloric reference, composition and validity travel
with the state. Each glycol and composition has its own enthalpy zero.
This interface covers the property calculation. The existing energy-stream
labels continue to record the service of a duty-only connection.

## Operating envelope

| Input | Ethylene glycol and water | Propylene glycol and water |
| --- | --- | --- |
| Glycol mass fraction | 0.15–0.40 | 0.15–0.55 |
| Absolute temperature | 253.15–353.15 K (−20 to 80 °C) | 253.15–353.15 K (−20 to 80 °C) |
| Absolute pressure | 95–500 kPa | 95–500 kPa |
| Freeze margin | Strictly above the correlated freezing point plus 5 K | Strictly above the correlated freezing point plus 5 K |

Endpoints of the fixed intervals are inclusive. The freeze margin is a
conservative engineering guard for the composition-dependent onset. The
pressure window applies the incompressible approximation to low-pressure
coolant service well below boiling. Density, viscosity, thermal conductivity
and freezing temperature are pressure-independent in this model. Published
measurements used for qualification cover 97–100 kPa. Results at other
pressures within the window use the specified incompressible pressure
correction and have matched-formulation evidence.

Unsupported states report `OutsideValidityDomain` with the offending input and
its interval. The freezing diagnostic includes the predicted onset and required
margin. Invalid scalars use the `thermo_types` input errors. The model covers
homogeneous binary liquids. Additives, inhibited products, dissolved salts,
boiling, slush, supercooling, and process equilibrium are outside its scope.

## Formulation and source

The density, reference-pressure heat capacity and conductivity are shifted
bivariate polynomials in `T − Tbase` and `w − wbase`. Viscosity is the
exponential of its shifted polynomial and freezing temperature is a polynomial
in `w − wbase` alone. Both coefficient sets come from [CoolProp 7.2.0 MEG](https://github.com/CoolProp/CoolProp/blob/98b3523d5daa98454618d381d2ae53f7471d216b/dev/incompressible_liquids/json/MEG.json)
and [MPG](https://github.com/CoolProp/CoolProp/blob/98b3523d5daa98454618d381d2ae53f7471d216b/dev/incompressible_liquids/json/MPG.json),
which credit Åke Melinder's [2010 IIR monograph](https://iifiir.org/en/fridoc/properties-of-secondary-working-fluids-secondary-refrigerants-or-4239).
The [coefficient extract](../data/source-extracts/aqueous-glycol-v1.json)
preserves the source's row order
and the SHA-256 of each original file. The pinned project supplies the
[MIT terms](../data/source-extracts/CoolProp-LICENSE.txt).

At mass fraction `w`, set `Tref = 298.15 K`, `pref = 100000 Pa` and
`v(T,w) = 1/ρ(T,w)`. Integrate the source heat capacity from `Tref` to `T`
at `pref`, then add `(p − pref)(v − T ∂v/∂T)` at the requested temperature.
This follows the incompressible enthalpy pressure derivative. Evaluate
`Cp = Cp_source − (p − pref) T ∂²v/∂T²`, so it is the derivative of the
returned enthalpy at fixed pressure. The engine defines `h(Tref,pref,w) = 0`
separately for every composition. Absolute enthalpy has no formation or
mixing datum. The CoolProp reference state and its pressure convention are
handled explicitly by the utility formulation.

## Verification

`validation/check-aqueous-glycol.mjs` evaluates the pinned polynomials using
direct powers, Simpson integration of the cubic heat capacity and a centered
finite-difference stencil for the pressure correction. The matched fixture
has 75 accepted TP states over three compositions per glycol, up to five
temperatures per composition and three pressures, plus six freezing points.
This measures numerical agreement for a common coefficient set. The stored
references were generated using Node.js 24.15.0. The Rust suite reads both
fixtures offline and checks the enthalpy derivative, enthalpy zero, typed
metadata, and range and freezing errors.

The independent fixture transcribes observations from three studies published
after the model source. Tsurko et al. supply freezing, density, dynamic
viscosity and Cp at 100 kPa (EG Tables 2, 7, 18, 29 and PG Tables 3, 11, 22,
33). Five in-domain compositions are sampled across 5–65 °C, with 20 points
each for density and viscosity and 15 for Cp.
The fixture retains source units and converts measured molality `m` to mass
fraction using `w = m M / (1 + m M)` with `M` in kg/mol. The independent
sensible enthalpy and duty estimates come from trapezoidal integration of
measured Cp on 25→45 and 45→65 °C segments, with 2.5 kg/s for the duty.
The calorimetry supplies the slope for these estimates. [Tsurko et al. (2026), CC BY 4.0](https://doi.org/10.1021/acs.jced.5c00403)

Conductivity uses six individual observations each at 25 wt% EG and 51.43 wt%
PG. The temperatures span 273.93–343.40 K for EG and 254.17–352.41 K for PG.
The fixture records factual measurements in SI rather than reproducing the
authors' tables, text, or figures. [Jiang et al. (2023), SI Table 3s](https://doi.org/10.1016/j.molliq.2023.122268) · [Deng and Zhang (2021), preprint v4 Table 6](https://arxiv.org/abs/1711.07189v4)

| Comparison | Screening allowance | Maximum in-domain discrepancy |
| --- | ---: | ---: |
| Density | 1% | 0.0925% |
| Dynamic viscosity | 15% | 11.43% |
| Thermal conductivity | 5% | 2.14% |
| Freezing temperature | 5 K | 1.68 K |
| Cp | 5% | 4.44% |
| Sensible enthalpy difference | 5% | 3.92% |
| Supply/return heat duty | 5% | 3.92% |

The observed discrepancies describe the sampled literature comparisons.
The 42.77 wt% EG extension case exceeded the fixed caloric screen at 25 °C
(Cp by 5.64% and the 25→45 °C enthalpy difference and duty by 5.13%).
The EG mass-fraction ceiling is therefore 40 wt%. The fixture retains the
excluded observations and tests that the API refuses that composition.

Run the lightweight source and reference checks from the repository root.

```sh
node validation/check-aqueous-glycol.mjs
node validation/check-aqueous-glycol.mjs --verify-upstream
python validation/consolidate-tolerances.py
cargo fmt --all -- --check
cargo metadata --offline --locked --format-version 1 --no-deps
git diff --check
```

Only `--verify-upstream` requires network access. The explicit maintainer command
`node validation/check-aqueous-glycol.mjs --write-reproduction` writes the
coefficient extract and matched fixture from the pinned source. Review their
diffs before committing any changes. The measured observations are curated
independently.

Run the Rust checks in hosted CI.

```sh
cargo test -p property-packages --locked --test aqueous_glycol
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo doc --workspace --no-deps --locked
julia --project=validation/julia validation/julia/check.jl
```

The Julia standard check uses version 1.11.7 and the locked repository project.
It exercises the existing process models. The glycol comparisons use the
independent glycol fixtures.
