# PR, PR-BM and SRK property coverage

## Component and property audit

| Property | PR | PR-BM | SRK | Evidence and limits |
|---|---|---|---|---|
| Pure-component inputs | Shared | Shared | Shared | Cubic database uses critical temperature and pressure, acentric factor, molar mass, ideal-gas heat capacity and a shared sensible reference. The base eight species are supplemented by H₂/CO, 1-butanol, ten flue-gas species and five terminal species. Their component data qualifications are source-specific. Local catalog entries and petroleum pseudo-components require their own provenance. See the [component data register](../data/README.md). |
| Mixture interactions | Explicit matrix | Explicit matrix | Explicit matrix | Constant symmetric attraction `kij`, zero diagonal, linear covolume mixing. Projects supply complete matrices and source text. Explicit zero and petroleum rules remain approximations. The opt-in methane/propane matrices below are specific to their EOS and validation basis. There is no general measured interaction library. |
| Thermodynamic density | Untranslated PR volume | Untranslated PR volume with BM continuation in attraction | Untranslated SRK volume | The PR/PR-BM fixtures already check homogeneous and equilibrium phase densities. The SRK fixture adds matched homogeneous, TP and caloric inverse comparisons. Agreement verifies the formulas and matching parameter conventions. |
| Engineering liquid density | Shared side property | Shared side property | Shared side property | COSTALD and Tait plus ChemSep water/methanol correlations. The prepared hydrocarbon/light-gas subset and pure water/methanol have bounded comparisons. Water/methanol and CO₂/hydrocarbon mixture values are unassessed. The engineering result is reported separately from EOS density. See [engineering liquid density](liquid-density-status.md). |
| Dynamic viscosity | Shared methods | Shared methods | Shared methods | Chung for gas/dense fluid consumes each EOS phase volume. ChemSep liquid correlations with log-mole-fraction mixing. Eight supported components (methane, ethane, propane, N₂, CO₂, O₂, water and methanol). Pure CoolProp comparisons reach 2.4% dilute nonpolar, 10.6% dense nonpolar and 13.2% liquid deviations. Liquid mixture estimates are unassessed. See [transport properties](transport-properties.md). |
| Thermal conductivity | Shared methods | Shared methods | Shared methods | Chung for nonpolar gas/dense fluid, ChemSep plus DIPPR 9H mixing for liquids. Same data set and EOS volume dependence in gas. Pure CoolProp deviations reach 10.9% in gas and 9.8% in liquid. Polar vapor conductivity is unavailable. Liquid mixtures are unassessed. See [transport properties](transport-properties.md). |

The methane/propane separator temperatures exceed the liquid transport
cutoff for dissolved methane (`0.75 Tc`); the liquid viscosity and
conductivity are therefore unavailable. The tie-line measurements exercise
equilibrium only. The pure gas transport comparisons used PR phase volumes
at 250–550 K and 0.01–10 MPa, with reduced-density limits. Separate density
and transport comparisons for PR-BM and SRK gas mixtures, pressure-corrected
liquid transport and coverage of C₄+ feed components remain gaps. Existing
engineering-density comparisons against CoolProp reach 0.80% deviation
for eight qualified light-component bubble-point mixtures and 9.2% for
the unassessed ethane/CO₂ mixture.

## SRK numerical verification

The [SRK fixture](../validation/fixtures/srk-clapeyron-v1.json) has independent
pure and mixture entries, generated with Julia 1.11.7 and the locked
Clapeyron 0.6.30 environment. It uses exact SRK critical factors, Soave's
alpha as implemented by Clapeyron (`0.480 + 1.574ω − 0.176ω²`), van der
Waals one-fluid mixing with explicit nonzero mixture attraction interactions,
and no volume translation. The generator verifies the mixed attraction
and covolume parameters. It shares the component inputs, gas constant,
NASA7 heat capacities and 298.15 K / 1 bar pure ideal-gas anchor with the
engine. Clapeyron handles roots, derivatives and equilibrium independently.
[Clapeyron SRK constructor](https://github.com/ClapeyronThermo/Clapeyron.jl/blob/v0.6.30/src/models/cubic/RK/variants/SRK.jl)

- **Pure.** Methane gas and propane vapor/liquid homogeneous states at
  210–260 K and 0.101325–3 MPa plus pure propane saturation at 260 K.
  PH and PS reconstruct vapor quality 0.4 from Clapeyron's pure saturation
  pressure and phase-weighted enthalpy/entropy.
- **Mixture.** Homogeneous binary liquid and dense ternary gas. Native
  Clapeyron TP flash with up to two phases for four binary/ternary cases
  (compressed liquid, single gas and two distinct VLE splits). PH and PS
  recover the independently calculated TP state from pressure and
  phase-weighted enthalpy or entropy. Checked mixture points span
  235–390 K and 3–9 MPa absolute (TP subset 240–320 K, 3–5 MPa).

The offline Rust test uses the same property-specific absolute-plus-relative
budgets as the PR/PR-BM homogeneous and flash comparisons, and the A13
saturation pressure budget. The standard Julia check also regenerates the
SRK fixture in a temporary directory and compares it before running Rust.

| SRK comparison | Largest absolute difference |
|---|---:|
| Pure homogeneous mass density | 3.41 × 10⁻¹² kg/m³ |
| Mixture homogeneous mass density | 2.27 × 10⁻¹² kg/m³ |
| Homogeneous enthalpy, pure and mixture | 9.46 × 10⁻¹¹ J/mol |
| Homogeneous cₚ, pure and mixture | 1.02 × 10⁻¹² J/(mol K) |
| Mixture TP phase fraction | 2.19 × 10⁻¹¹ |
| Mixture PH / PS temperature | 1.40 × 10⁻⁸ / 4.42 × 10⁻⁹ K |
| Pure propane saturation pressure | 8.27 × 10⁻⁹ Pa |
| Pure propane PH / PS quality | 2.66 × 10⁻¹⁴ / 2.57 × 10⁻¹⁴ |

These cases leave SRK mixture saturation/retrograde/near-critical coverage,
VLLE, wet feeds, pseudo-components and extended transport qualification open.

## Experimentally anchored methane/propane separation

The source extract contains numerical facts from the ThermoML archive
by the National Institute of Standards and Technology (NIST), archive DOI
10.18434/mds2-2422, contributed by May et al., *J. Chem. Eng. Data* 60
(2015), 3606–3620. On 2026-12-13 the pressure and gas-composition datasets
3 and 4 were joined by their matching row index, temperature and liquid
methane fraction, filtered to methane/propane, and pressure converted
from kPa to absolute Pa. The extract retains source row indices, archived
pressure/vapor-composition expanded uncertainties and a source hash.
[ThermoML entry](https://trc.nist.gov/ThermoML/10.1021/acs.jced.5b00610.html),
[archive record and license](https://catalog.data.gov/dataset/thermoml-data-archive),
[NIST data terms](https://www.nist.gov/open/license)

The [opt-in interaction data](../data/source-extracts/methane-propane-kij-v1.json)
fit each variant on eight tie lines from the 243.61–243.64 K isotherm
over 0.891–6.402 MPa. The fit minimizes RMS log-fugacity mismatch on the
measured phase compositions with equal weight per component and point.
Select the stored matrix and `interaction_source` for the project model
in the order `["methane", "propane"]`. The fitted values are constant
binary inputs, with an explicit calibration range. Use of a different EOS
or thermophysical data changes the fit.

The equilibrium knockout uses a fixed 100 mol/s feed of 75 mol% methane
and 25 mol% propane at each measured T and p, with an adiabatic separator
and zero pressure drop. The experimental anchor is the two measured phase
compositions. Reference vapor fraction is the binary lever rule
β = (z_CH₄ − x_CH₄)/(y_CH₄ − x_CH₄). The primary KPI is the fraction
of feed propane recovered as liquid, (1 − β)(1 − x_CH₄)/(1 − z_CH₄).
The target is 5% relative to that reference recovery. Vapor fraction and
vapor methane purity are companion readings. The feed and KPI are
derived comparison conditions, with no measured equipment duty,
throughput or nonideal separation efficiency. Tie-line covariance is
unavailable, so the 5% engineering target is a pointwise screen.

All 15 held-out tie lines were run at 203.40–283.38 K and
3.576–8.320 MPa absolute. Each case closed the component and energy
balances within `1e-8` and `2e-9` scaled residual, respectively, and
the project inputs passed a save/reload round trip.

| Model | Fitted k₁₂ | Zero k₁₂ points within 5% / worst | Fitted k₁₂ points within 5% / worst |
|---|---:|---:|---:|
| PR | +0.00273384 | 15/15 / 3.36% | 15/15 / 3.67% |
| PR-BM | −0.00192339 | 15/15 / 4.43% | 15/15 / 4.06% |
| SRK | −0.00881068 | 13/15 / 14.59% | 13/15 / 16.98% |

SRK's misses are the two warmest points (273.48 K at 7.102 MPa and
283.38 K at 7.630 MPa). Its worst fitted recovery difference across
the remaining 13 points at 203.40–263.56 K is 2.09%, compared with
2.75% at zero k₁₂. At 8.320 MPa the measured tie line implies 7.05 mol%
vapor and 97.38% liquid propane recovery. Fitted PR-BM gives 17.10 mol%
vapor and 93.43% propane recovery. Across all six model/input combinations
the maximum methane vapor purity error is 0.81 percentage points. The
5% result applies to propane recovery only. More temperatures and feed
compositions are needed to qualify a continuous range or extend this
binary input to multicomponent gas.

Reproduce the two checks from the repository root.

```sh
julia --project=validation/julia validation/julia/generate_srk.jl --output srk-candidate.json
julia --project=validation/julia validation/julia/fit_methane_propane_kij.jl --output kij-candidate.json
cargo test --locked -p thermo-solvers --test clapeyron srk_matches_independent_clapeyron -- --nocapture
cargo test --locked -p flowsheet-project --test methane_propane_separator -- --nocapture
```

Verification on 2026-12-13 in WSL Ubuntu passed the live Clapeyron standard
check, the locked workspace tests (1,726 passed, 3 ignored), workspace
Clippy with warnings denied, formatting and the tolerance registry check.
Independent reruns reproduced both the SRK fixture and the interaction
file byte for byte.
