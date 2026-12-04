# A17 columns: rate-based packed sections (#241)

Part of the columns group; see [a17-implementation-brief.md](a17-implementation-brief.md)
§ "Columns and reactors as packed beds" and [a17-columns-packing.md](a17-columns-packing.md)
for the equilibrium (HETP) path. Code:
`crates/flowsheet-core/src/units/columns/{packing,packing_data,rate_based,absorber}.rs`
and `crates/thermo-models/src/diffusivity.rs`.

The **adiabatic absorber / stripper** has a rate-based mode. Select
**Stichlmair (1989)** for pressure drop and **Stichlmair flood point (1989)**
for predictive hydraulics through the loading region. Both work with fixed
or coupled bed pressure and the two metal Pall-ring sizes. Robbins pressure
drop and Kister–Gill flood capacity are limited to **3 bar absolute**. The
Fuller gas diffusivity is limited to **20 bar absolute**. These limits apply
at the states described below. The rigorous distillation column still uses
the HETP bed. The standard metal Mellapak 250Y has experimental rate-based
methods described in [Experimental Mellapak 250Y](#experimental-mellapak-250y).

## Calculation mode

`AbsorberSpec::calculation` is a `PackedCalculation`:

* `Equilibrium` (default): ideal trays or an HETP bed, unchanged. Records
  without the new field load as this mode.
* `RateBased(RateBasedSpec)`: the packed option needs a **height** basis.
  The experimental sieve-tray option uses the tray count, geometry,
  and operating inputs described below.

| `RateBasedSpec` field | Meaning | Validation |
|---|---|---|
| `diameter_m` | column inside diameter, m | required, > 0 |
| `segments` | mixed-flow segments over the height | 1–24 (`MAX_RATE_SEGMENTS`) |
| `packing` | library entry | see below |
| `correlation` | Onda, Onda with Billet–Schultes area, Billet–Schultes films and area, or Rocha–Bravo–Fair films and area | Onda default. The Billet–Schultes options use a 70% pre-loading screen. Rocha–Bravo–Fair is experimental for Mellapak 250Y. |
| `film_model` | film model | `EffectiveDiffusivity` |
| `pressure_drop_correlation` | Robbins (1991), Billet–Schultes (1999), Stichlmair (1989), Rocha–Bravo–Fair (1993), or vendor rating | Robbins default; vendor mode requires total bed drop |
| `flooding_correlation` | Kister–Gill, Stichlmair flood point (1989), Rocha–Bravo–Fair (1993), or vendor-rated flood gas flow | Kister–Gill default; vendor mode requires rated flow |
| `couple_pressure_drop` | feed the selected calculated pressure profile back into the segment equations | opt-in, default false |
| `specified_hydraulics` | pressure drop and flood flow supplied independently from measurements/vendor rating | opt-in; each field required only for its selected rating method |
| `max_pressure_drop_pa_m` | rating target for peak segment pressure drop per metre | optional, positive |
| `max_flooding_fraction` | rating target for peak segment fraction of flood | optional, greater than zero and at most 1 |
| `interfacial_area_factor` | multiplier of the correlated area | 0 < f ≤ 1e6, default 1 |
| `critical_surface_tension_n_m` | σc of the packing material (Onda wetted area), N/m | **Required for Onda wetted area**, > 0 |
| `packing_contact_angle_deg` | liquid contact angle on metal packing, in degrees | Required for Rocha–Bravo–Fair, 0 to 180 inclusive |
| `wetting_surface` | random packing surface class of the minimum-wetting rule | Perry's Table 14-16 classes, default bright metal |
| `gas_transport_neglected`, `liquid_transport_neglected` | components left out of that phase's transport properties (approximation, opt-in) | package ids, no duplicates; each ≤ 1 mol% in the phase |

Project records: `rate_based` on the absorber record (snake-case packing,
correlation, film-model and surface names), behind format version 4.
Results: `AbsorberProfile::rate_based` (`RateBasedSegmentsProfile`), absent
for the equilibrium mode and for older results. Rate-based results include
absolute pressures at segment boundaries. With fixed pressure, the profile is
an estimate obtained by adding the correlated pressure drops downward from
the specified pressure. All thermodynamic and transport calculations and both
outlet states use the specified pressure in this mode.

With coupled pressure, each segment's bulk vapor uses the upper boundary
pressure, its bulk liquid uses the lower boundary pressure, and interface
equilibrium and the Robbins pressure correction use the mean of those
pressures. Both outlet streams use their corresponding bed boundary pressure.
Inlet enthalpy flows enter the existing adiabatic energy balances at their
stream values. The gas feed must supply at least the computed bottom pressure
and the liquid feed must supply at least the specified top pressure. The
pressure limit depends on the selected pressure-drop model and the property
domains.

For coupled predictive pressure drop, the solver starts at uniform pressure.
It integrates segment pressure drops from the top down, resolves the
transfer equations at those boundary pressures, and repeats until each
boundary pressure changes by at most 1e-6 Pa. It reports failure if the
profile fails to converge within 30 updates. Coupled supplied pressure
drop sets the boundary pressures before the first transfer solve.

Pressure-drop and flooding methods are separate. The pressure profile can
also be fixed or coupled independently. Vendor pressure drop is distributed
uniformly over the packed height; vendor flood flow is used only to calculate
fraction of capacity. Each rating must represent the packing and operating
conditions.

Results include bed drop divided by top absolute pressure and, when a target
is set, the target minus the largest segment value. Negative margins are
reported as rating warnings naming the controlling segment for each target,
counted from the top. The topmost segment is reported on a tie. The supplied
diameter and height are inputs to the rating. The targets leave the pressure
update and actual flooding limit in effect. Stichlmair and Billet–Schultes
report the liquid volume per unit bed volume used by their pressure-drop equations.
Billet–Schultes reports its pre-loading estimate. Mellapak 250Y with a vendor
pressure-drop rating displays the Rocha–Bravo–Fair holdup used for film
velocities. For the other packings, a pressure-drop selection without a holdup
equation leaves the holdup profile empty.

### Choosing a packing

Open **Browse packings** in a rate-based absorber or stripper's section
specification. Filter by random or structured packing and compare surface
area, void fraction and data sources. **Use packing** assigns the selected
solver-supported catalog entry. Choose its pressure-drop and flooding
methods separately in the section settings.

The compiled catalog offers 25 mm and 50 mm metal Pall rings and experimental
standard metal Mellapak 250Y. Super-Ring No. 0.3 is reference geometry. In an
equilibrium packed section, use the same catalog to assign a packing and
enter the HETP for the case.

**Browse local catalog** is available from equilibrium and rate-based
column specifications. Load a version 1 JSON file containing an `entries`
array. Each entry has a unique string `id`, a `name`, a `kind` of
`packing`, `tray` or `method`, and an optional `data` object. The
browser shows the supplied values and keeps the file's contents in memory
for the current desktop session. Solver assignments still use the
qualified choices in the section specification.

## Segment model

The bed of height \(Z\) is divided into \(n\) equal segments of height
\(\Delta z\), numbered from the top. Each segment is a mixed-flow cell in
the nonequilibrium-stage formulation. Bulk vapor and bulk liquid are at the
segment's outlet states, and an interface at phase equilibrium separates two
films. [Krishnamurthy and Taylor (1985)](https://doi.org/10.1002/aic.690310312).

The segment unknowns are vapor and liquid component flows, \(T_V\),
\(T_L\), \(T_I\), interface \(x_I\) and \(y_I\), and component fluxes
\(N_i\) (signed **rates**, mol/s, positive toward liquid). The package
provides fluid thermodynamics. Packing geometry and the transfer and
hydraulic correlations are evaluated separately from the cell balances.

* The phase component balances share the same signed rates.
  \(v_{i,j+1} - v_{i,j} - N_{i,j} = 0\), \(l_{i,j-1} - l_{i,j} + N_{i,j} = 0\).
  The top liquid and bottom vapor inlet terms are fixed feed flows and
  enthalpy rates. The interior inlet terms come from the neighboring outlets.
* Energy balances of each phase with the film energy fluxes
  \(E_V = h_V A (T_V - T_I) + \sum_i N_i \bar H_i^V(T_I, y_I)\),
  \(E_L = h_L A (T_I - T_L) + \sum_i N_i \bar H_i^L(T_I, x_I)\), and
  \(E_V = E_L\) at the interface. The vapor balance loses \(E_V\) and the
  liquid balance gains \(E_L\). With interface closure the film terms
  cancel from the adiabatic bed's overall energy balance.
  The species enthalpies approximate
  \(\partial(nH)/\partial n_i\) with forward differences in mole numbers
  at fixed interface temperature and pressure on the requested phase root.
  This requires a package with homogeneous phase enthalpy at the original
  and perturbed compositions on the same molar caloric reference as the bulk
  and feed enthalpies. A direct partial molar enthalpy capability would need
  to return the same derivative, phase basis and reference.
* Interface equilibrium \(\ln y_{I,i} - \ln x_{I,i} = \ln K_i(T_I, x_I, y_I)\)
  uses the package fugacity coefficients at common interface temperature and
  pressure. Feed-absent species stay at zero and are omitted from logarithmic
  equations and perturbations. Feed-present species must be admissible in both
  phases. Supporting a liquid-only species requires a package phase-species
  mask and consistent changes to the seed, equations, and stability checks.
* **Film model (effective diffusivity)**, for every component except one
  reference per phase (the most abundant in that phase's feed):
  \(N_i = c_V k_{V,i} A (y_i - y_{I,i}) + \bar y_i N_t\),
  \(N_i = c_L k_{L,i} A (x_{I,i} - x_i) + \bar x_i N_t\), with
  \(N_t = \sum N_i\), \(\bar y = (y + y_I)/2\) and \(A = f a_w A_c \Delta z\).
  The effective wetted area per bed volume is \(f a_w\) in m²/m³. Multiplying
  it by the segment volume \(A_c\Delta z\) gives m². The cell uses
  \(kA\) in m³/s and \(hA\) in W/K, each with one factor of \(A\).
  This is a documented first step: no Maxwell–Stefan multicomponent films,
  no high-flux correction.
* **Heat transfer.** Chilton–Colburn analogy \(j_H = j_D\) in both phases,
  \(h = \bar k\,c\,c_p(\mathrm{Sc}/\mathrm{Pr})^{2/3}\), with
  \(\mathrm{Sc}/\mathrm{Pr} = \mathrm{Le} = \lambda/(c\,c_p \bar D)\).
  Here \(\bar k\) is the correlation's coefficient at the mean effective
  diffusivity \(\bar D\) of the non-reference components. The volumetric
  heat capacity uses molar concentration \(c\) and molar \(c_p\). On a mass
  basis the equivalent product is \(\rho c_{p,\mathrm{mass}}\).
  [Chilton and Colburn (1934)](https://doi.org/10.1021/ie50299a012).

Concentrations: vapor \(1/v\) from the package EOS; liquid from the
package's **engineering liquid density** (#228), which fails explicitly when
unavailable. Diffusivities: gas Fuller binaries combined by Wilke's
stagnant-mixture rule; liquid Wilke–Chang with every component a dilute
solute in the liquid's reference component (the solvent) and the liquid's
viscosity as the solvent viscosity.

### Solver

All segment unknowns are solved simultaneously by Newton's method with a
finite-difference Jacobian and a max-norm line search to a scaled residual
of 1e-10. The variables use log flows relative to feed, scaled temperatures,
interface log ratios and feed-scaled transfer rates. Film conductances enter
the rate and energy row scales so the equilibrium limit stays well scaled.

The terminal-fed bed has a block-tridiagonal Jacobian at each fixed pressure
profile. Perturbing one segment changes its own rows and its immediate
neighbors' rows. Predictively coupled pressure is updated outside this
Newton solve. The shared block Thomas solver factors the diagonal and
successive Schur complements with partial pivoting within each block.
The same pivot floor as the dense solver, 1e-14 times the maximum absolute
Jacobian entry, guards weak local pivots. A rejected pivot, nonfinite block
step, or stalled block line search retries with the baseline dense solve,
which can pivot across segments. A single cell uses the dense solve directly.
Any future topology with nonlocal dependencies needs those derivatives
assembled into a full Jacobian before choosing a solver.

The equilibrium-stage absorber seeds Newton with one ideal stage per
segment, the infinite-rate limit of the segment equations. If the
package's PH flash of the feed blend fails, the seed cascade starts from a
TP flash of the blend at the flow-weighted inlet temperature instead (a
starting point only). The nitrogen/methanol/water case in #243 now solves
in equilibrium mode using the corrected cubic PH flash. If the direct solve
fails, continuation reduces the area multiplier from 10⁴ to 1 in decade
steps. A failed step is halved in log space and retried from the last
converged state. The minimum step is 1/64 of a decade, with at most 32
subdivision retries. A successful solve reaches the specified area factor.
Nonconvergence is an explicit error. After convergence every
interface is checked with the package TP flash of its tie-line midpoint and
the VLLE flash, as for equilibrium stages.

For \(n\) segments and block width \(s\), the normal linear solve costs
\(O(ns^3)\) and the three bands store \(3ns^2\) entries including the unused
boundary blocks. The dense fallback stores \(n^2s^2\) entries and has a cubic
worst case in \(ns\). At 24 segments and three active species
(\(s=16\)), the matrix counts are 18,432 and 147,456 entries, respectively.
These counts exclude temporary storage and property calculations. To time
the integration case on a hosted runner, build and run the following command
once on each revision, then collect at least seven warm samples per revision
on the same runner. Alternate revisions with separate build directories.
Report median and range, runner and toolchain, and which cases passed. This
times the fixture checks and the entire solve, including equilibrium seeding,
property evaluations and pressure updates.

```sh
cargo test -p flowsheet-project --locked --release --test rate_based_absorber segment_profiles_match_independent_references -- --exact --test-threads=1
```

## Verification of constants

Every constant in the code was checked against the source listed, digit by
digit, from a copy that could be read in this work (2026-11-28). "Primary"
means the original publication; "secondary" means a reproduction that cites
the original.

| Constant / form | Value in code | Source read | Status |
|---|---|---|---|
| Onda wetted area, eq. (1) | \(a_w/a_t = 1-\exp[-1.45(\sigma_c/\sigma)^{0.75}Re_L^{0.1}Fr_L^{-0.05}We_L^{0.2}]\), \(Re_L = L/(a_t\mu_L)\), \(Fr_L = L^2a_t/(\rho_L^2 g)\), \(We_L = L^2/(\rho_L\sigma a_t)\) | Onda, Takeuchi, Okumoto, J. Chem. Eng. Japan 1(1) (1968) 56, eq. (1) p. 56 and nomenclature p. 61 (primary, <https://www.jstage.jst.go.jp/article/jcej1968/1/1/1_1_56/_article>) | verified |
| Onda k_L, eq. (2) | \(k_L(\rho_L/\mu_L g)^{1/3} = 0.0051(L/a_w\mu_L)^{2/3}Sc_L^{-1/2}(a_tD_p)^{0.4}\) | same, eq. (2) p. 57 | verified |
| Onda k_G, eq. (3) | \(k_GRT/(a_tD_G) = 5.23(G/a_t\mu_G)^{0.7}Sc_G^{1/3}(a_tD_p)^{-2.0}\); 2.00 for packings smaller than 15 mm | same, eq. (3) and text p. 58 | verified |
| Onda σc of steel (0.075 N/m) | **removed**: user input | the σc table is in Onda, Takeuchi, Koyama, Kagaku Kōgaku 31 (1967) 126, which could not be obtained | **not verified → user input** |
| Metal Pall rings 25 mm: a, ε, F_p, F_pd | 205 m²/m³, 0.94, 183 1/m, 174 1/m | Perry's Chemical Engineers' Handbook, 8th ed. (2008), Table 14-13, p. 14-60 (secondary; F_p from Kister 1992, F_pd from Robbins 1991) | verified |
| Metal Pall rings 50 mm: a, ε, F_p, F_pd | 105 m²/m³, 0.96, 89 1/m, 79 1/m | same | verified |
| Previous library values (Raschig brochure 350: 215/0.95/157 and 105/0.96/66) | **replaced** | Raschig "PALL-Ring 350" p. 3 and Table 1 p. 10: values confirmed, but they are wet "tower packing factors" of a different correlation basis, and no dry factor F_pd is given | replaced by Perry's Table 14-13 |
| Robbins ΔP, eqs. 14-145 to 14-151 | \(\Delta P = C_3G_f^210^{C_4L_f} + 0.4(L_f/20000)^{0.1}[C_3G_f^210^{C_4L_f}]^4\), C3 = 7.4e-8, C4 = 2.7e-5; \(G_f = 986F_s(F_{pd}/20)^{0.5}\), × \(10^{0.3\rho_G}\) above atmospheric pressure; \(L_f = L(62.4/\rho_L)(F_{pd}/20)^{0.5}\mu_L^{0.1}\) (\(\mu_L^{0.2}\) for F_pd > 200, \((20/F_{pd})^{0.5}\) for F_pd < 15) | Perry's 8th ed. p. 14-59 (secondary, citing Robbins, Chem. Eng. Prog. 87(5) 87, 1991) | verified; the pressure factor and F_pd regimes were **added** (missing before) and the dry factor F_pd is now used (the wet factor was used before) |
| Robbins domain | ≤ 3 bar absolute, **enforced** | Perry's 8th ed. p. 14-61 | verified; the previous 8–10 bar cases were outside it |
| Kister–Gill flood ΔP, eq. 14-142 | 0.12 F_p^0.7 inH2O/ft (F_p in 1/ft); not for F_p > 60 1/ft (**enforced**) | Perry's 8th ed. p. 14-58 (secondary, citing Kister and Gill, Chem. Eng. Prog. 87(2) 32, 1991) | verified; **changed from 0.115** |
| Flooding fraction with Robbins + Kister–Gill | G / G at flood ΔP | Perry's 8th ed. p. 14-61 ("For flood … Robbins recommends his pressure drop method together with Eq. (14-142)") | verified |
| Minimum wetting | Q_MW = Q_table (200/a_p)^0.5, Table 14-16 (bright metal 3.0, oxidized metal 0.7, …, m³/(m² h)), doubled for liquids above 25 mN/m | Perry's 8th ed. eq. 14-166 and Table 14-16, p. 14-79 (secondary, Glitsch Bulletin 345 and Kister 1992) | verified; **replaces** the Morris–Jackson 0.08 m³/(m h) rule, which could not be checked |
| Fuller–Schettler–Giddings | \(D = 10^{-3}T^{1.75}(1/M_A+1/M_B)^{1/2}/(P[\Sigma_{vA}^{1/3}+\Sigma_{vB}^{1/3}]^2)\), cm²/s, P in atm | Cussler, *Diffusion*, 3rd ed. (2009) Eq. 5.1-9 / Example 5.1-2, reproduced with citation of Fuller et al., Ind. Eng. Chem. 58(5) 18 (1966) in University of Jordan "Transport Phenomena II, 03 Diffusion coefficients" slides 19–21 (<https://www.madar-ju.com/storage/images/files/file_1731705111VrPpO.pdf>) | verified; **changed** from Poling's 0.00143/M_AB form with the 1969 volumes to the 1966 form and volumes |
| Fuller diffusion volumes | N2 17.9, O2 16.6, CO2 26.9, H2O 12.7; C 16.5, H 1.98, O 5.48 | same slides, slide 20 (FSG 1966 table) | verified; **changed** (were the 1969 set, with CO2 26.7 wrong even for that set, 26.9 per COMSOL's reproduction) |
| Wilke (1950) mixture rule | \(D_{i,m} = (1-y_i)/\sum_{j\ne i}y_j/D_{ij}\) | Getzinger, "Steady-state diffusion in ternary gas mixtures", LBNL 1962, eq. 13 p. 5 (<https://escholarship.org/uc/item/0w40t47j>), citing Wilke (1950) | verified (secondary) (previously labelled "Blanc's law") |
| Wilke–Chang | \(D = 7.4\times10^{-8}(\phi_BM_B)^{1/2}T/(\mu_BV_A^{0.6})\), cm²/s; φ water 2.6, methanol 1.9, others 1.0 | U. Jordan slides 34 and 37, citing Wilke and Chang, AIChE J. 1 (1955) 264 | verified; the unverified mixed-solvent φM rule was **removed** (single solvent = liquid reference component) |
| Tyn–Calus V_b | 0.285 V_c^1.048 (cm³/mol) | Thesis, Al-Nahrain University (<https://nahrainuniv.edu.iq/sites/default/files/Thesis_68.pdf>), eq. 2-36 §2.10.2, citing Tyn and Calus (1975) | verified (secondary) |
| Chilton–Colburn | \(j_H = (h/c_pG)Pr^{2/3} = j_D = (k_c/\bar v)Sc^{2/3}\) | [Chilton and Colburn (1934)](https://doi.org/10.1021/ie50299a012) | implemented in both films |
| Fuller domain ≤ 2 MPa, liquid 250–500 K | declared limits | — | declared (not literature constants) |

Published worked examples reproduced (in `thermo-models` and
`packing_data` unit tests and recorded in the fixture's
`published_examples`):

* Fuller: Cussler Example 5.1-2, H2–N2 at 294 K and 2 atm, 0.37 cm²/s
  (computed 0.3697); n-butanol–air at 273 K, 1 atm, 7.73e-6 m²/s (computed
  7.70e-6; the printed value carries intermediate rounding).
* Wilke–Chang: ethylbenzene in water at 293 K, 0.77e-5 cm²/s (computed 0.766e-5).
* Robbins: Perry's 8th ed. Example 13 (2-in metal Pall rings, air/water):
  G_f = 1653 (computed 1654.4; the example rounds F_s to 1.53), L_f = 9859
  (9859.0), ΔP 0.40 inH2O/ft read from the chart (equations 0.381).

No worked example of the Onda correlations with all inputs stated was
available; Onda is checked for implementation agreement only.

### Packing library

| Packing | Size | a, m²/m³ | ε | F_p, 1/m | F_pd, 1/m |
|---|---|---|---|---|---|
| Pall rings, metal | 25 mm | 205 | 0.94 | 183 | 174 |
| Pall rings, metal | 50 mm | 105 | 0.96 | 89 | 79 |

Source: Perry's 8th ed. Table 14-13 for Onda and Robbins. Billet–Schultes
uses separate Pall-ring data from Billet and Schultes (1999), Table 2a.
Stichlmair hydraulics use their own geometry and friction coefficients.
For 25 mm rings, Stichlmair et al. Table 1 gives 215 m²/m³, voidage 0.94,
and coefficients 0.05, 1, 3. For 50 mm rings, the [University of Adelaide
hot potassium carbonate study](https://digital.library.adelaide.edu.au/server/api/core/bitstreams/aa34a568-2e8d-4abe-8507-ba99e54d356e/content),
Table 2.2.5, fits 2-inch Pall/Flexiring dry curves with 102 m²/m³, voidage
0.96, and coefficients 15.98, −1.56, 2.54.
Ceramic Raschig rings have a packing factor of 587 1/m, above the Kister–Gill
limit of 60 1/ft.

### Hydraulics

Per segment: wetted area, fraction of flood and selected pressure drop at the
segment's loads. Robbins is limited to 3 bar absolute at the midpoint of the
segment's boundary pressures. Billet–Schultes uses
the published pre-loading holdup equation and is limited to 70% of the
selected flood criterion in this implementation. Kister–Gill capacity is
calculated using Robbins and inherits its 3 bar absolute limit, regardless
of the selected pressure-drop method. The Billet–Schultes pressure-drop source data cover
gas density through 28 kg/m³, while loading/flooding tests cover only through
1.37 kg/m³. Vendor pressure-drop and flood-flow ratings can be selected
separately. [Billet and Schultes (1999)](https://doi.org/10.1205/026387699526520).

Fuller gas diffusivity uses the bulk vapor outlet pressure of each segment,
at its upper boundary. The bottom boundary is the liquid outlet pressure of
the final segment. It may exceed a correlation's limit if the states that
use that correlation remain within its domain and the property-package and
gas-inlet constraints are satisfied. In fixed-pressure mode, all segment
calculations use the specified column pressure. The estimated profile is a
rating output.

Stichlmair uses the irrigated frictional pressure drop (eqs. 13–16) and the
flooding turn (eqs. 17–18). The solver brackets the lower pressure-drop root
before the turn. Flood capacity is the gas load at the turn for that
segment's liquid load and phase properties. Liquid viscosity is limited to
5 mPa·s, the approximate upper range stated for the holdup equation. The
holdup correlation is primarily based on air/water data. The project tests
exercise the implementation up to 19.5 bar absolute at the bed top. Hydraulic
accuracy across this pressure range and for other fluid pairs still needs
qualification. [Stichlmair, Bravo and Fair (1989)](https://doi.org/10.1016/0950-4214(89)80016-7).

## Explicit failures

* segment hydraulic midpoint above 3 bar absolute for Robbins pressure drop
  or Kister–Gill flood capacity, or F_p > 60 1/ft for Kister–Gill;
* segment bulk vapor outlet pressure above 20 bar absolute for Fuller;
* Billet–Schultes pre-loading estimate outside its implemented capacity range;
* in coupled mode, bed bottom pressure above the gas inlet pressure, or
  pressure profile nonconvergence;
* flooding: a segment at or above the selected flood capacity, or no
  sub-flood root when using Stichlmair pressure drop;
* Stichlmair holdup above its implemented liquid-viscosity limit or outside
  the packing voidage;
* liquid load below the minimum wetting rate;
* transport properties unavailable through the package (#225 domain) —
  unless the component is listed as neglected and stays at or below 1 mol%;
  a listed component above that fails;
* engineering liquid density or diffusivity unavailable;
* temperatures outside the package bubble/dew interval, missing distinct
  roots, interface not reproduced by the package flash or a second liquid;
* nonconvergence of the seed or the segment equations.

**Trace transport basis (approximation, opt-in).** The #225 transport
domain rejects any liquid containing a trace of a supercritical component
and the conductivity of any gas containing water or methanol, so no
practical absorber has all its transport properties. The neglected-component
lists are empty by default. When used, the listed components are removed
from that phase's viscosity, conductivity and surface tension (the rest
renormalised; the phase's own EOS state at that composition), each must
stay at or below 1 mol% in the phase, the unit publishes a warning naming
the components and the largest neglected fraction, and the result stores
that fraction (shown in the desktop). Diffusivities and densities always use
the actual phase.

## Validation

* `validation/columns/rate-based-v1.json` from
  `validation/columns/generate-rate-based-references.py` (NumPy/SciPy with
  the teqp/Cantera, transport and liquid-density reference adapters; never
  calls Rust). Two nitrogen/methanol/water scrubbing columns (PR, 50 mm Pall
  rings, 2.5 bar, 2 m, 6 segments; PR-BM, 25 mm Pall rings, 2 bar, 1.5 m,
  5 segments), σc = 0.075 N/m as a case input. The generator uses a
  different formulation (bulk mole fractions and total flows with
  summations, partial molar enthalpies from \(\partial \ln\varphi/\partial T\)
  and NASA7), checks both phases of every interface with the multi-start
  TPD stability search, and first reproduces the published worked examples
  above. Budgets are declared in the generator before any comparison.
  `flowsheet-project/tests/rate_based_absorber.rs` compares every segment
  temperature, flow, composition, flux, area, flooding fraction and
  pressure drop, the outlets, overall component and energy closure, both
  phases' signed transfer balances in each segment and the project round trip.
* Stichlmair's Appendix A provides an independent worked example for
  irrigated pressure drop and flood velocity. The project test exercises
  both metal Pall-ring sizes at 8 bar absolute and the 50 mm rings at
  19.5 bar absolute, with coupled pressure, balance closure, and a project
  round trip.
* The [50 mm metal Pall-ring measurements](../validation/columns/pall-ring-hydraulics-v1.md)
  cover the pressure-drop rise at 1.65 bar absolute and flood capacity at
  1.60 and 11.6 bar absolute. Stichlmair underpredicts the last measured
  1.65 bar drop by 57% and overpredicts the 11.6 bar flood gas flux by
  23–28% across two liquid-load interpretations. A matched above-3-bar
  pressure-drop sweep through loading and flood is still needed.
* Supplied-drop cases exercise the last segment exactly at and above the
  Kister–Gill and Fuller limits, with bed bottom pressures above those limits.
  Independent method selections also exercise the Robbins and Kister–Gill
  diagnostics above 3 bar absolute.
* The [dense-gas diffusivity reference](../validation/transport/dense-gas-diffusivity-v1.md)
  compares the Takahashi chart against held-out trace CO₂ measurements in
  nitrogen. For the eight in-chart states above 20 bar absolute, mean
  absolute percentage error is 3.51% for the extrapolated Fuller equation
  and 3.26% with the correction.
* Limiting behaviour: with an area factor of 1e5 the nitrogen/CO2/water wash
  at 3 bar reproduces the equilibrium-stage absorber with one tray per
  segment; with factor 1 less CO2 is absorbed.
* Failure tests: pressure above 3 bar, flooding, minimum wetting, strict
  transport domain, a neglected component above 1 mol%, an unknown
  neglected component, spec issues (including the missing σc); legacy
  records load as the equilibrium mode.

### Independent packing benchmarks

| Packing and measurements | What the comparison supports |
|---|---|
| Mellapak 250Y, atmospheric air and water, 13 pressure-drop observations | Rocha–Bravo–Fair reproduces the dry gradient within 9.7%. With measured liquid holdup supplied, it still underpredicts the two highest irrigated gradients by 21.8–22.7%. This screens the pressure-drop closure with imposed holdup. Prediction of irrigated holdup, flood and film transfer still needs separate checks. [Reproducible benchmark](../validation/columns/mellapak-250y-hydraulics-v1.md) |
| Metal Super-Ring No. 0.3, isobutane and n-butane at total reflux, 6.9 and 11.4 bar absolute | The reported flood capacity factors are 0.066 and 0.063 m/s. A separate Billet–Schultes screen with geometry-specific constants and estimated mixture viscosities underpredicted the highest selected pre-flood gradients by approximately 73% and 79%, respectively. The comparison is specific to that geometry and fluid pair. [Test report, summary and Tables IV–V](https://raschig-usa.com/wp-content/uploads/2020/pdf/RASCHIG%20SUPER-RING%200_3%20-%20FRI%20Test%20Results.pdf#page=3) |

Use the library entry and coefficients for the selected packing and method.
Keep specific area, void fraction and dimensions on their stated geometry
basis, and keep measured holdup, pressure drop and flood criteria on their
original operating basis. Qualification of structured-packing film transfer and pressurized Pall-ring
hydraulics requires measurements at matched operating conditions.

## Experimental mass transfer

The mass-transfer selector includes an experimental option that combines
Onda film coefficients with the Billet–Schultes (1999) pre-loading
effective area (equations 9–10). The area uses the paper's geometry for
the selected metal Pall ring and its 0.03 N/m surface-tension floor.
The option omits the Onda critical surface-tension input and is bounded
to 70% of the selected flood criterion as a pre-loading screen. It is
an equation-level reference for comparison. Experimental performance
against measured separation remains unverified.

The **Billet-Schultes films and area** option also uses the authors'
liquid and vapor film coefficients and theoretical liquid holdup
(equations 6–11 and Table 2a). It uses the published constants for each
supported metal Pall-ring size. Film coefficients are on a velocity
basis, with the area applied once in the segment balances. The existing
heat-transfer analogy uses the selected film coefficients. The same
pre-loading screen applies. Hydraulic rating and its reported holdup
follow the separately selected pressure-drop and flooding methods.
[Billet and Schultes (1999)](https://doi.org/10.1205/026387699526520)

## Experimental Mellapak 250Y

Select standard metal **Mellapak 250Y** under **Browse packings**. Enter the
column diameter, packed height and the contact angle of the working liquid
on the sheet metal. The contact angle is a case input in degrees. Use a
representative value for the actual liquid and surface finish. Sulzer gives
an approximate minimum liquid load of 0.2 m³/(m² h) for sheet-metal Mellapak,
which is the operating-load screen. The usual phase, transport and pressure
checks still apply.
[Sulzer structured packing brochure, p. 6](https://www.sulzer.com/en/-/media/files/products/separation-technology/brochures/english/structured_packings_e10686_en_web.pdf#page=6)

| Independent setting | Available Mellapak methods |
|---|---|
| Mass transfer | Rocha–Bravo–Fair (1996) films and area |
| Pressure drop | Rocha–Bravo–Fair (1993), Billet–Schultes (1999) pre-loading, or a supplied total bed drop |
| Flooding capacity | Rocha–Bravo–Fair (1993) hydraulic fold, or a supplied flood gas mass flow |

The Rocha–Bravo–Fair geometry is Tsai's Table 6.1 standard stainless sheet
packing, with 250 m²/m³ area, 0.95 void fraction, 45° channel inclination
from horizontal, 17 mm channel side, 24.1 mm base and 11.9 mm crimp height.
The equations here use side length (S) and angle (alpha) directly.
The base and crimp identify the geometry.
[Tsai (2010), Tables 6.1 and B.9](https://sites.utexas.edu/rochelle/wp-content/uploads/sites/3310/2015/02/Mass_Transfer_Area_of_Structured_Packing.pdf)

The 1993 equations use $\mathrm{Re}_L=\rho_Lu_LS/\mu_L$,
$\mathrm{We}_L=\rho_Lu_L^2S/\sigma_L$ and $\mathrm{Fr}_L=u_L^2/(gS)$.
With the wetting factor $F_t$ from Eq. (18), the holdup is
$h_L=(4F_t/S)^{2/3}[3\mu_Lu_L/(\rho_L\varepsilon\sin\alpha\,g_\mathrm{eff})]^{1/3}$,
where $g_\mathrm{eff}=g(1-\rho_G/\rho_L)(1-p/1025)$ and $p$ is the
irrigated pressure gradient in Pa/m. The dry gradient in Eqs. (20)–(23)
uses $u_G/(\varepsilon\sin\alpha)$ and $S$. Eq. (29) multiplies the dry
gradient by $[1-(0.614+71.35S)h_L]^{-5}$. The solver follows the low-pressure
root from zero gas load. The maximum admissible dry gradient of the coupled
equations locates the hydraulic fold at the segment liquid load. The flood
fraction is the ratio of actual superficial gas velocity to its value at
the fold. At or above that fold the films lack a sub-flood holdup solution,
even when a vendor flow sets the reported fraction of capacity.
[Rocha, Bravo and Fair (1993), Eqs. 6–7, 18–23 and 29](https://doi.org/10.1021/ie00016a010)

The 1996 area uses $a_e=0.35F_t a_p$ with the Mellapak surface
enhancement factor. The vapor film uses $\mathrm{Sh}_G=0.054\mathrm{Re}_G^{0.8}\mathrm{Sc}_G^{1/3}$
on side length and relative channel velocity. The liquid film uses
$k_L=2\sqrt{0.9D_Lu_{Le}/(\pi S)}$. The channel velocities are
$u_{Le}=u_L/(\varepsilon h_L\sin\alpha)$ and
$u_{Ge}=u_G/[\varepsilon(1-h_L)\sin\alpha]$. Film coefficients in m/s
are converted to component conductances using the effective area once,
with the existing area multiplier and effective diffusivities.
[Rocha, Bravo and Fair (1996)](https://doi.org/10.1021/ie940406i) ·
[Olujić and Seibert (2014), Eq. 8](https://hrcak.srce.hr/file/195538)

The optional **Billet–Schultes pre-loading drop** uses the metal
Mellapak 250Y Table 2b row, $a_p=250$ m²/m³, $\varepsilon=0.970$ and
$C_{P,0}=0.292$. The rating uses equations (11), (24)–(25) and (28)–(30)
with the $1/\varepsilon$ factor and the pre-loading holdup. The 70%
screen against the selected capacity and 28 kg/m³ vapor-density limit
apply. Reported holdup comes from the pressure-drop method. The film
velocities use Rocha–Bravo–Fair holdup in every combination. The Mellapak
row leaves the Billet–Schultes $C_L$ and $C_V$ film constants blank.
[Billet and Schultes (1999), Table 2b](https://doi.org/10.1205/026387699526520)

Equation-level tests check the low-load branch, fold, area and film
coefficients against a separate pressure-parameterized calculation.
Project tests use a coupled nitrogen/CO₂/water absorber, exercise all six
pressure-drop and flood choices, and solve after saving and reopening
each case. The atmospheric hydraulic benchmark substitutes measured
holdup. Quantitative validation of the predicted wet gradients, flood
and separation requires matched load, wetting and separation data.
[Mellapak 250Y hydraulic benchmark](../validation/columns/mellapak-250y-hydraulics-v1.md)

### First sieve-tray path

Select **Rate-based sieve trays (experimental)** in the absorber or
stripper. The solver uses one mixed-flow cell per uniform, single-pass
tray. It solves the countercurrent component and enthalpy balances with
whole-tray conductances and supports fixed or coupled pressure. For
coupled pressure it adds each dry-deck loss and clear-liquid head from
the top tray down. The local gas pressure must stay within the package
and Fuller applicability ranges. The solve rejects tray states
outside the supplied velocity limits, or when the estimated froth
height reaches the tray spacing.

Projects save the tray geometry and operating inputs in an optional
rate-based field. Packed and equilibrium cases retain their existing
records. The result uses one tray pitch to convert the stored
pressure gradient to pressure drop per tray, and shell area times
the pitch to convert area density to whole-tray effective area for
display. Liquid holdup is clear-liquid volume divided by shell area
times pitch.

The experimental single-pass reference in
`crates/flowsheet-core/src/units/columns/sieve_tray.rs` evaluates one tray
at a prescribed phase state. It uses Almoslh et al. equations (17)–(25)
for clear-liquid height, the spray and mixed froth–emulsion area branches,
and whole-tray liquid and vapor film conductances in m³/s. Actual phase
volumetric rates enter in m³/s. For Eq. (17), the ratio of liquid molar flow
to molar density is the liquid volumetric flow. The area cancels when
forming the film conductances. The dry-deck loss uses the hole velocity
and an explicit discharge coefficient. The reported total adds the
clear-liquid head. Froth density, residence time, and active-area weeping
and flood velocity bounds are case inputs. This calculation covers the
deck and liquid head. Downcomer backup and entrainment remain outside
the rating. The velocity bounds are supplied for each uniform tray
configuration.

An arithmetic check exercises both area regimes at a common active
area of 0.2 m² and a vapor volume rate of 0.16 m³/s. With liquid rates
of 0.00005 and 0.001 m³/s, the calculated interfacial areas are 1.289
and 3.395 m² and the total pressure drops are 214.9 and 327.8 Pa.
The test uses prescribed phase properties and operating bounds.

A single-pass sieve section needs an explicit active bubbling area, hole
diameter, pitch and open area, deck thickness, weir length and height,
tray spacing, and downcomer inlet/outlet areas and clearance. The Almoslh
et al. test gives the shell and deck diameters, hole diameter, hole area
fraction, weir height, tray spacing, phase feeds and outlet CO₂
measurements. For a matched case, obtain the active area, pitch pattern,
weir length, deck thickness and downcomer dimensions. Its Eqs. (17)–(25)
give the liquid film, Chan–Fair gas film, Zuiderweg area and clear-liquid
height correlations. They still need a liquid residence time per pass,
relative froth density, and flooding vapor velocity on the active-area
basis.
[Almoslh et al. (2020), §2.1 and Eqs. 17–25](https://www.mdpi.com/2076-3417/10/13/4617) ·
[Chan and Fair (1984)](https://doi.org/10.1021/i200027a032)

A hydraulic rating also needs a deck orifice coefficient on the
hole-velocity basis, a downcomer outlet-loss relation, and a separate
weeping criterion. Use measured pressure drop and limit points at
the matched geometry and loads to check those closures. A first
rate-based stage must consume gas and liquid conductances on a whole-tray
basis.
[Tray holdup and hydraulic limits (2023)](https://doi.org/10.3390/pr11041131)

Schulz et al. report dry sieve-tray losses of 130 and 280 Pa at gas
F-factors of 1.0 and 1.5 Pa^0.5. Anchoring the dry orifice model at the
first point gives 292.5 Pa at the second, 4.5% above the measurement.
At the same reported liquid load, the wet totals are 580 and 920 Pa,
so the measured wet-minus-dry increment rises from 450 to 640 Pa.
At fixed geometry, liquid rate and phase densities, Eq. (24) instead
scales liquid head with the inverse fourth root of gas F-factor.
Anchoring the wet increment at the first point gives 407 Pa at the
second. These two dry and wet pairs screen the pressure-drop trends.
They provide neither a transferable discharge coefficient nor wet
hydraulic qualification for the experimental solver.
[Schulz, Schäfer and Bart (2020), Section 5.2](https://doi.org/10.1002/cite.201900112)

The [reproducible sieve-tray diagnostic](../validation/columns/sieve-tray-hydraulics.md)
also compares absolute dry and wet losses without fitting the dry coefficient
and checks clear-liquid head separately on the Dresden tray.

## Next steps

* For wider column topology, define condenser and reboiler boundary
  equations, feed and draw balances, and any side-circuit or global
  specification couplings. Verify the Jacobian structure and qualify phase,
  component and energy closure for the new topology (#186).
* A verified σc table (Onda et al. 1967) as library data; complete
  Billet–Schultes loading-region and dense-gas capacity validation. For
  additional pressure-drop methods
  such as GPDC, verify the chart basis and fit against the original source.
* Resolve the liquid-load discrepancy in the published 11.6 bar flood
  point and obtain a matched pressurized pressure-drop sweep through
  loading and near flood. The measurement requirements and source leads
  are in the [hydraulic comparison](../validation/columns/pall-ring-hydraulics-v1.md).
* Qualify finite-composition dense-gas diffusion and companion phase
  properties for an end-to-end packed-bed case beyond the existing Fuller
  envelope. The [tracer reference](../validation/transport/dense-gas-diffusivity-v1.md)
  records the measured basis and open dependencies.
* Maxwell–Stefan films require pair diffusivities, a defined flux reference
  frame and independent multicomponent transport cases. Reactive films also
  require phase-specific species admissibility, reaction and energy source
  terms, and independent closure and transfer evidence. Rate-based trays
  need their own validated interfacial area, holdup and hydraulic limits.
* Diameter or height sizing requires a separate design problem with target
  constraints, feasible bounds and independent sizing cases.
