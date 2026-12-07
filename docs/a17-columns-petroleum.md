# A17 columns: petroleum fractionator (#190)

The petroleum fractionator (`UnitKind::PetroleumFractionator`, Aspen PetroFrac
/ HYSYS crude column equivalent) is calculated since #190: one main column for
feeds characterised as petroleum pseudo-components
([pseudo-component status](pseudo-components-status.md), #229), with
pump-arounds and side strippers solved simultaneously with it. Code:
`crates/flowsheet-core/src/units/columns/petroleum.rs` and
`side_sections.rs`.

## Model

The fractionator is composed on the rigorous MESH solve of the
[distillation column](a17-columns-stages.md#rigorous-distillation) (#186). Its
specification maps onto a `DistillationColumnSpec` with the same stage
numbering, feeds, liquid side draws, pressure profile, condenser and top
specification. Results are reported as the distillation column result (stage
temperatures and pressures, duties, distillate, reflux, bottoms, boilup), so
the project results and the desktop panel show them unchanged.

- **Stages.** Stage 1 is the condenser, stages 2..N+1 the ideal trays (or one
  HETP bed) and the last stage the reboiler or, with stripping steam, the
  bottom tray. 1–24 internal stages.
- **Feeds.** The fixed `feed` port is feed 1; `feed 2..n` are numbered ports.
  Each feed enters its stage as a whole with its own enthalpy and must be at or
  above the stage pressure. The combined feed (without steam) must carry at
  least one characterised pseudo-component.
- **Condenser.** Total (liquid `overhead`), partial vapor (vapor `overhead`),
  or partial vapor and liquid (vapor `overhead` plus `liquid distillate` at a
  molar rate). A three-phase condenser with a free-water decant is not
  modelled: a condenser liquid that splits fails as
  "stage 1 liquid splits into two liquids".
- **Top specification.** The distillation set: reflux ratio, reflux rate,
  distillate rate, condenser duty, distillate mole fraction or recovery, plus
  a TBP or D86 cut point on the total distillate.
- **Bottom.** *Reboiler*: a partial reboiler with one of the distillation
  bottom specifications (distillate fraction, bottoms rate, reboiler duty,
  boilup ratio, bottoms mole fraction or recovery) or a TBP or D86 cut point
  on the bottoms, and the `reboiler duty`
  energy inlet. *Stripping steam*: a `stripping steam` inlet enters the bottom
  stage, which is adiabatic and has no reboiler. The zero bottom duty replaces
  the second specification, so the distillate becomes a Newton unknown
  (`BottomEnd::Adiabatic` in `distillation.rs`). The steam can be any stream;
  water needs explicit water/pseudo-component interaction parameters.
- **Side products.** `side draw k` leaves an internal stage at its liquid
  state. The rate is either a molar flow or a **standard liquid volume flow**
  at 60 °F. The standard liquid volume of a pseudo-component is
  M / (SG ρw), with SG its 60 °F/60 °F specific gravity and
  ρw = 999.0170824 kg/m³ (water at 60 °F and 1 atm, IAPWS-95 via CoolProp
  7.2.0); mixtures mix ideally. The same definition gives the assay cut
  mole fractions (nᵢ ∝ VᵢSGᵢ/Mᵢ). A volume-specified product is converted to
  its molar flow by successive substitution on its own composition, each pass
  a converged column, until the molar flow changes by less than 1e-11
  relative (at most 30 passes). Every component that can reach a draw must
  then be a pseudo-component; database components (water, light ends) have
  no specific gravity and fail explicitly. A side product can also use a
  **cut point** or **gap/overlap** specification.

## Distillation curves and product specifications

Code: `crates/thermo-data/src/distillation_curves.rs` (pure functions) and
`crates/flowsheet-core/src/units/columns/petroleum_curves.rs` (results and
the cut-point iteration).

**TBP curve of a product.** The curve is built from the product composition
and the package's pseudo-components (normal boiling point Tbᵢ, standard
liquid molar volume vᵢ = Mᵢ/(SGᵢ ρw)):

- the components are ordered by Tb; component i boils over the interval
  between the midpoints to its neighbours, [(Tbᵢ₋₁ + Tbᵢ)/2, (Tbᵢ + Tbᵢ₊₁)/2],
  and the end intervals extend half the neighbouring spacing beyond the end
  components (a single component boils at its Tb);
- its share of the curve is its standard liquid volume share xᵢvᵢ/Σxⱼvⱼ, and
  the temperature rises linearly with cumulative volume within the interval.

The intervals are fixed by every pseudo-component of the package, including
those absent from the product, so the curve changes continuously with the
composition. 0 % and 100 % are the lower end of the lightest and the upper
end of the heaviest component present. This is the inverse of the assay
cutting: a product made of equal-temperature cuts in their assay proportions
returns the assay curve at every cut boundary (unit test). Curves are on a
**pseudo-component basis** by default. Database components are left out, and
their mole fraction is reported with the curve.

**Ethane and propane.** The optional **Include ethane and propane in TBP**
setting adds each pure light end as a step at its normal boiling point. The
step occupies its share of the product's additive liquid-equivalent volume,
using `x / ρ` with the pure saturated-liquid molar density at 60 °F and each
fluid's saturation pressure. The remaining volume follows the original
pseudo cut intervals, rescaled over the remaining volume percent. At a step
boundary the curve returns the temperature of the lower-boiling component.
[NIST source records](../data/source-extracts/petroleum-light-ends.md)

At least one inlet must carry ethane or propane and every flowing component
must have curve data. Methane, water and other unqualified database components
fail explicitly on this basis. A light end's boiling point must lie below
the low end of the pseudo-component intervals. The setting applies to TBP
results, cut points and gaps. A target on a pure-component step can have zero
sensitivity to the adjusted flow. The existing solver reports singular
sensitivities or unmet targets. The legacy assay and the standard-volume
side-product specification use their original definitions.

**ASTM D86.** D86 = (TBP/a)^(1/b) (°R), the exact inverse of the API
(Riazi–Daubert) correlation TBP = a·D86^b already used for assay input
(M. R. Riazi, T. E. Daubert, Hydrocarbon Processing 59(3), 1980, and Ind.
Eng. Chem. Process Des. Dev. 25, 1986; constants of Fahim, Al-Sahhaf and
Elkilani 2010, Eq. (3.3) and Table 3.2), applied at the tabulated 0, 10, 30,
50, 70, 90 and 95 vol% points of the TBP curve. Between those points D86 is
linear in volume percent; above 95 vol% it is not defined. The correlation was
developed for whole fractions; for narrow cuts the converted D86 points need
not increase with volume and are reported as calculated.

The D86 conversion is available on the pseudo-component basis. D86 results
are shown as unavailable and D86 specifications are rejected when the
light-end liquid-equivalent basis is selected. Applying the correlation to
the combined basis needs calibration against measured light-end blends.

**Results.** Every product with characterised material reports TBP and, on
the pseudo-component basis, D86 temperatures at 5, 10, 30, 50, 70, 90 and
95 vol% in `DistillationColumnResult::product_curves`, saved as
`distillation_column.product_curves` behind format version 4 (results
saved before it load with no curves) and shown in the desktop results.

**Cut-point specifications.** A cut point sets the TBP (0–100 vol%) or D86
(0–95 vol%) temperature at a selected volume percent. Each cut point takes
one specification. Select **Distillate cut point** as the top specification,
**Bottoms cut point** as the reboiler specification, or **Cut point** as a
side-product rate. A steam-stripped bottom has zero duty, which takes the
bottom specification. Its distillate and side products can still use cut
points. For a partial vapor-and-liquid condenser, the distillate cut uses
the molar-flow-weighted composition of both outlets. The results add a
`total distillate` curve alongside the two outlet curves in this case.

**Gap/overlap specifications.** Select **5–95% gap / overlap (TBP / D86)**
as a side-product rate and choose total distillate, bottoms, or a different
side product as the comparison. The target in K is the heavier product's
temperature at 5 vol% minus the lighter product's temperature at 95 vol%,
with the same curve basis for both points. A positive value is a gap,
a negative value is an overlap, and zero means the two points coincide.
Distillate is first, side products follow draw-stage order, and bottoms
is last. The products need distinct stages, and a pair can have only one
specification per basis. A stripped side product uses the stripper bottoms.
For a split condenser the total distillate combines both outlets, and the
results include the combined curve. The specification replaces one side
product's flow specification and may be combined with cut points and other
draw-rate specifications.

The outer Broyden iteration varies the logarithms of the reflux flow for a
distillate cut, the bottoms flow for a bottoms cut, and the side-product flow
for a side cut point or gap/overlap. When a fixed total distillate rate is
paired with a bottoms cut, the material balance sets the bottoms flow and
the iteration varies reflux instead. The optional starting estimate is in
mol/s of the flow being varied. By default reflux starts at twice the
specified distillate flow, or 60% of the main feed when that flow is free.
The bottoms estimate starts at half the main feed remaining after estimated
side draws and any fixed liquid
distillate. A side draw starts at the main feed divided by
`2 × (number of side products + 1)`.

Each evaluation solves the column, including any standard-volume products.
The algorithm starts with a forward-difference Jacobian, limits flow changes
to a factor of `exp(0.5)`, and halves a step up to four times to reduce the
residual norm. Convergence requires every target to be met within 1e-6 K in
at most 25 iterations. The solver reports targets beyond the TBP span,
singular sensitivities, stalled residuals, failed trial solves and iteration
limits.

## Pump-arounds and side strippers

Both are solved **simultaneously** with the main column in one Newton system
(`crates/flowsheet-core/src/units/columns/side_sections.rs`, hooked into
`distillation::calculate_sections`; the plain distillation column passes no
side sections and is unchanged). The unknowns of each side stripper follow
the main-column profile, and its MESH residuals follow the main-column
residuals; the coupling streams are feeds and draws whose flows,
compositions and enthalpies are functions of the unknowns, so the Jacobian
is block-structured (main block, one diagonal block per stripper, coupling
blocks through the draw and return stages). The dense finite-difference
Newton of the column solves it as a whole.

- **Pump-around** (`PumpAround`): a molar flow P of liquid leaves internal
  stage i at the stage liquid state and returns to stage j, 2 ≤ j ≤ i, as a
  feed of the same composition at the return-stage pressure. The cooling is
  either a **return temperature** (enthalpy of the liquid root at that
  temperature) or a **duty** Q removed (h_return = h_L,i − Q/P). The duty
  leaves on the energy outlet `pump-around duty k`; with a return
  temperature it is P (h_L,i − h_return) of the converged column. After
  convergence a return temperature must lie below the draw-stage temperature
  and the returned liquid must be a single liquid at the return pressure (TP
  flash); a duty must be positive.
- **Side stripper** (`SideStripper`, one per side product): 1–24 equilibrium
  stages at the pressure of the product's draw stage. The draw S from main
  stage i enters its top stage with the main stage's liquid enthalpy, its top
  vapor returns to main stage r, 2 ≤ r ≤ i, with its own enthalpy, and its
  bottom liquid is the side product on that product's `side draw` port at
  the product's flow specification (molar or standard liquid volume, the
  latter through the same outer substitution as unstripped products). It is
  stripped by **steam** (port `stripper steam k`, to its adiabatic bottom
  stage; at or above the stripper pressure, positive flow) or by a partial
  **reboiler** (energy inlet `stripper reboiler duty k`) with a **duty** or a
  **boilup ratio** V_N/B. The stripper's total balance gives
  S = B + V_1 − F_steam, so the stripper adds only its stage unknowns
  (temperature, log ratios, log vapor flow per stage) and, with a reboiler,
  its specification residual. Every stripper stage passes the same
  liquid–liquid and phase-split checks as the main column.
- **Start.** A column with side strippers first solves a precursor: the main
  column with each stripper replaced by its bottoms drawn at the draw stage
  and its steam fed to the return stage (the same external balance), with
  the pump-arounds. The coupled system starts from that profile, each
  stripper stage at the draw-stage state, and goes straight to the
  simultaneous Newton solve (free distillate and reflux included); the outer
  flow iteration is only the fallback. Infeasible specifications show up as
  a failed coupled solve, typically a main stage running dry below a draw
  (singular Jacobian) or a stripper whose vapor vanishes.
- **Balances.** The unit balance includes every stripper steam inlet and
  every duty: `duty_w` = reboiler − condenser − Σ pump-around duties +
  Σ stripper reboiler duties. The result reports the pump-around duties and
  each stripper's stage temperatures, draw, vapor return and reboiler duty
  (`DistillationColumnResult::pump_around_duties_w`, `side_strippers`).

**General coupled columns.** The simultaneous MESH calculation supports side
strippers with a liquid feed from and vapor return to the main column. The
[dry two-column benchmark](petroleum-column-coupling.md) connects two complete
fractionators through the existing flowsheet recycle and compares their
results against a simultaneous reference. A monolithic MultiFrac-style
interface needs a column-network specification, independently specified end
stages and general intercolumn material or energy residuals.

## Ports

| Index | Port | Present |
|---|---|---|
| 0 | `feed` (inlet) | always |
| 1 | `overhead` (outlet) | always |
| 2 | `bottoms` (outlet) | always |
| 3 | `condenser duty` (energy outlet) | always |
| 4.. | `side draw 1..k` (outlets) | k side products |
| | `feed 2..n` (inlets) | n feeds |
| | `liquid distillate` (outlet) | partial vapor-and-liquid condenser |
| | `stripping steam` (inlet) | steam bottom |
| | `reboiler duty` (energy inlet) | reboiled bottom |
| | `pump-around duty 1..p` (energy outlets) | p pump-arounds |
| | `stripper steam k` (inlet) or `stripper reboiler duty k` (energy inlet) | side stripper k (list order), by stripping agent |

Side draws come first among the variable ports, so a drawn-only fractionator
saved before #190 keeps its side-draw connections at the same indices.

## Failures

Explicit failures, without fallback: a package without characterised
pseudo-components ("the selected package has none") or without the component
characterisation (GERG-2008, EOS-CG-2021: "needs a cubic package with
characterised pseudo-components"); a feed without pseudo-components; side
products that leave no bottoms or distillate; a volume flow the column cannot
deliver; a volume-specified product with a non-pseudo component; a draw on
the condenser or bottom stage; every failure of the distillation solve
(infeasible specifications, loss of two-phase behaviour, a stage liquid that
splits into two liquids, nonconvergence). A selected pseudo-component without
its characterisation input fails when the package is prepared.

Pump-arounds and side strippers add: a pump-around drawn from the condenser
or bottom stage or returned below its draw, a missing flow, return
temperature or duty, or a non-positive duty (specification issues); a return
temperature not below the converged draw-stage temperature, or a returned
liquid that is not a single liquid at the return pressure; a side stripper on
a product that does not exist or a second stripper on one product, a vapor
return below the draw stage, 0 or more than 24 stages, a missing reboiler
duty or boilup ratio (specification issues); a stripper steam inlet without
flow or below the stripper pressure; a stripper reboiler that would remove
heat; a stripper whose top vapor and bottoms are below its steam (no liquid
drawn); and a coupled solve that does not converge (for example a boilup too
small to carry vapor back up the stripper, which runs the main column dry
below the draw).

## Validation

`validation/columns/generate-petroleum-references.py` (teqp 0.23.2 PR,
NumPy, SciPy; no Rust code) characterises an 8-cut crude-like TBP curve
(340–550 K, Watson K 11.8) with the independent Python correlations of
`validation/generate-pseudo-component-references.py` and solves the MESH
equations in its own variables (temperatures, log mole fractions with
explicit summations, log flows, duties, distillate and volume-specified draw
rates as unknowns), started by a Wang–Henke bubble-point iteration. Each
fitted stage phase passes the A4 adapter's multi-start TPD search.
`petroleum-v1.json` holds three cases:

| id | Condenser / bottom | Side products | Notes |
|---|---|---|---|
| `crude-two-draws-reboiled-PR` | total / reboiler (R = 2, D/F = 0.3) | stages 4 and 7, 15 mol/s each | 10 trays, 1.5 bar |
| `crude-volume-draws-partial-pressure-drop-PR` | partial vapor / reboiler (R = 3, D/F = 0.25) | stage 4 at 2.5 L/s and stage 10 at 2.0 L/s standard liquid volume, stage 6 at 10 mol/s | 10 kPa condenser drop, 0.7 kPa per stage |
| `crude-steam-stripped-PR` | partial vapor / 5 mol/s steam at 520 K, 3 bar | stages 4 and 7, 15 mol/s each | water/cut kij = 0.5 (explicit approximation) |

`crates/flowsheet-project/tests/petroleum_fractionator.rs` checks the Rust
assay cuts and standard volumes against the fixture (1e-12), every case
within the declared budgets (temperature 2e-5 K, composition 2e-7, flow
2e-5 mol/s, duty 0.02 W + 2e-6 relative), component and energy balance
closure below 1e-9, the volume specifications to 1e-10, the energy streams,
the failures above, project round trips, and the drawn-only legacy record.

`validation/columns/generate-petroleum-curve-references.py` (Python standard
library, no Rust code) gives `petroleum-curves-v1.json`: its own TBP and
inverse-D86 implementation on four synthetic component sets, on every
product of `petroleum-v1.json` at the reference composition, and on example
E3.1 of Fahim et al. read backwards (printed TBP gives the printed D86 within
0.105 °C, the propagated print rounding). The cut-point case replaces the two
molar side products of `crude-two-draws-reboiled-PR` by cut points read from
its reference products (side draw 1 TBP 95 %, side draw 2 D86 50 %), so the
expected answer is the reference column. `thermo-data/tests/distillation_curves.rs`
checks the curve functions against the fixture (1e-9 K) and E3.1;
`flowsheet-project/tests/petroleum_curves.rs` checks the reported curves of
the solved two-draw and steam columns within the composition budget
propagated per point (Σ|∂T/∂xᵢ|·2e-7, recorded in the fixture), the cut-point
column against the petroleum-v1 budgets (the recovered draw flows agree to
7e-7 mol/s), the cut points met to 1e-6 K, unattainable and invalid cut
points, the stored record, a save/reload round trip and results without
curves.

The same independent fixtures supply targets for a simultaneous overhead
TBP 95%, bottoms D86 50% and side-draw TBP 95% solve, a bottoms TBP 50%
solve at fixed total distillate rate, and an overhead D86 95% solve with
stripping steam and a partial condenser. The tests check the recovered
stage profiles, outlet flows and compositions, duties and balances, plus
the end-cut records and conflicts on load. An analytical TBP median from
the two outlet flow compositions checks the combined curve of a split
distillate in a column with standard-volume side draws.

The gap/overlap regression sets a TBP overlap with the distillate and a D86
overlap between side products from the same independent curve fixtures. It
reverses the two side-port assignments and solves both overlaps together
with a bottoms cut point. A split-condenser test uses the combined TBP 95%
point calculated analytically from the two fixed-rate outlet compositions.

`validation/columns/generate-petroleum-light-end-reference.mjs` calculates
an independent liquid-equivalent TBP curve from the NIST reference inputs
and two synthetic equal-volume pseudo cuts. The Rust regression checks both
temperature steps, the rescaled tail and the 0% and 100% limits. A project
regression checks opt-in, persistence, cut-point routing and unavailable D86.

This is implementation agreement for the stated equilibrium-stage model, not
accuracy against plant data or a commercial simulator.

Pump-arounds and side strippers are checked against `petroleum-v2.json`
from `validation/columns/generate-petroleum-side-section-references.py`,
which reuses the property, feed and start pieces of the first generator and
solves its own network MESH formulation (every stage of every cascade with
explicit summations and both flows as unknowns, the stripper draws and
volume-specified product rates as unknowns with residual specifications,
pump-arounds by continuation in their circulation):

| id | Column | Side sections |
|---|---|---|
| `crude-pump-arounds-reboiled-PR` | total / reboiler (R = 2, D/F = 0.3) | pump-arounds 7 → 5 (30 mol/s, return 400 K) and 4 → 2 (20 mol/s, 300 kW) |
| `crude-reboiled-side-strippers-volume-PR` | total / reboiler (R = 3, D/F = 0.3) | reboiled strippers on both products: 2 stages at 150 kW, and 3 stages at boilup ratio 0.5 on a 3.0 L/s volume-specified product |
| `crude-steam-side-stripper-pump-around-PR` | partial vapor / steam bottom | a 3-stage stripper with 2 mol/s steam and a 200 kW pump-around 7 → 6 |

`crates/flowsheet-project/tests/petroleum_side_sections.rs` checks main and
stripper stage temperatures, duties (condenser, reboiler, each pump-around
and stripper reboiler, also on their energy streams), internal and stripper
flows and every product within the same budgets, unit component and energy
balance closure below 1e-9 including all steam inlets, the volume
specification to 1e-10, the failures above, ports, record and result round
trips, and that fractionator records without side sections load unchanged.

## Persistence

`records/columns.rs` adds the fractionator fields behind format version 4
without a version bump (`feeds`, `feed_stages`, `products`, `internals`,
`pressure_pa`, `condenser_pressure_drop_pa`, `pressure_drop`, `condenser`,
`reflux_ratio`/`top_specification`, `distillate_fraction`/
`bottom_specification`, `stripping_steam`). A drawn-only record
`{"kind": "petroleum_fractionator", "side_draws": k}` loads as one feed, ten
trays, a total condenser and a reboiler with unset pressure and
specifications, and is written back unchanged. Stripping steam together with
a reboiler specification is refused. A cut-point side product is stored as
`{"rate": {"cut_point": {"basis": "tbp" | "astm_d86", "volume_percent": …,
"temperature_k": …, "estimate_mol_s": …}}}` (estimate omitted when unset),
also behind format version 4.

End-product cuts use optional `distillate_cut_point` and `bottoms_cut_point`
fields with the same object as `cut_point`. They use format version 4 and
are omitted unless selected. The reader rejects a cut point alongside
another specification for the same end, including stripping steam with a
bottoms cut point.

A side-product gap/overlap uses the same version and rate field as the side
cut point. The comparison is `"distillate"`, `"bottoms"`, or a one-based
side product number such as `{"side_draw": 2}`.

```json
{"rate": {"gap_overlap": {"basis": "astm_d86", "other_product": {"side_draw": 2},
                          "difference_k": -25.0, "estimate_mol_s": 15.0}}}
```

Format version 4 stores the opt-in as `include_light_ends: true` on the unit
and `light_end_liquid_equivalent: true` on each reported product curve. D86
points are then empty. Earlier saves use the default pseudo-component basis.

Pump-arounds and side strippers are two further optional lists behind format
version 4 (no bump), omitted when empty, so every earlier fractionator record
loads without them and is written back unchanged:

```json
"pump_arounds": [{"draw_stage": 7, "return_stage": 6, "molar_flow_mol_s": 25.0,
                  "cooling": {"duty_w": 200000.0}}],
"side_strippers": [{"product": 1, "stages": 3, "return_stage": 3, "bottom": "steam"}]
```

`cooling` is `{"return_temperature_k": T}` or `{"duty_w": Q}`; `bottom` is
`"steam"`, `{"reboiler_duty_w": Q}` or `{"boilup_ratio": r}`. More than 20
pump-arounds or more side strippers than side products are refused on load.
The saved results add `pump_around_duties_w` and `side_strippers` (stage
temperatures, draw, vapor return, reboiler duty) to the column estimate, also
omitted when empty.

## FEL-1/FEL-2 shell screen

Set `PetroleumFractionatorSpec::sizing` before calling `solve_project`. In a
project JSON file, add the following object to the petroleum fractionator's
`spec.unit` record. The figures illustrate the input format. Supply criteria
qualified for the service and internals of the actual project.

```json
"sizing": {
  "vapor_velocity_limit_m_s": 2.0,
  "liquid_velocity_limit_m_s": 0.1,
  "vapor_area_fraction": 0.8,
  "liquid_area_fraction": 0.1,
  "traffic_multiplier": 1.15,
  "height": {
    "kind": "trays",
    "tray_spacing_m": 0.5,
    "overall_tray_efficiency": 0.75
  },
  "axial_allowance_m": 2.0
}
```

For packed internals, set `height` to `{"kind": "packed_bed"}`. The inputs and
results are SI regardless of the project display units. The optional
`distillation_column.petroleum_sizing` unit result is saved with the solved
project. Projects without `sizing` retain the ordinary solve and omit this result.

The screen uses one accepted operating point. For each main-column interstage
stream it computes actual volumetric flow `Q = n × v_m` from its molar flow
and the selected package's homogeneous phase molar volume at the originating
stage temperature, absolute pressure and phase composition. Stage numbers start
at the condenser. The reflux and bottom vapor return are included, including
bottom vapor on a steam-stripped column. Terminal products and external feeds
or draws have no separate shell area calculation. Their effects on the
interstage flows are already included in the balances.

Each phase requires shell area `A = traffic_multiplier × Q / (u_max × f_area)`.
The phase limits `u_max` apply on the corresponding effective flow area.
The area fractions `f_area` are ratios to the shell inside cross section and
must be in (0, 1]. Each refers to the basis of its own velocity criterion.
For example, a liquid criterion expressed on the full bed face uses an area
fraction of 1. The fractions need not sum to 1. The traffic multiplier applies
to both phases and must be at least 1. The largest required area across all
interstage streams sets the uniform inside diameter `D = sqrt(4 A / pi)`.
The accepted operating load, controlling phase and originating stage are
retained for review. The calculation uses the flow identity `u = Q / A`.
All equipment-specific criteria are case inputs. [NBS flow measurement
report, pp. 108 and 111](https://nvlpubs.nist.gov/nistpubs/Legacy/TN/nbstechnicalnote1264.pdf#page=126)

For trays, the screen divides the ideal contacting tray count by the supplied
overall efficiency in (0, 1], rounds up to whole trays and budgets one
positive tray pitch per actual tray. The condenser and bottom end are
excluded from the ideal tray count. For packing, it uses the resolved HETP
bed height of the accepted column. The nonnegative axial allowance is added
to either contacting height. Include end clearances, vapor disengagement,
bottom sump, distributors and any special spacing as applicable in the
allowance for the intended shell layout.

Pump-around figures identify the draw and return stages, molar circulation
and cooling duty. Side-stripper figures identify the side product, draw and
return stages, modeled stage count, molar draw and vapor return, and reboiler
duty. These are separate accepted operating demands, with zero reboiler duty
for a steam stripper.

The screen applies to the existing single-liquid/single-vapor equilibrium
stage model with finite positive phase volumes from the package's
computational envelope. Cubic homogeneous phase volumes carry an unassessed
validity diagnostic for the service. A user must qualify the loading criteria
for the fluid, internals and operating range. The result screens one operating
case. Flooding, entrainment, weeping, downcomer backup, pressure drop, feed-zone
hydraulics, side-section vessel dimensions and mechanical design require
separate verification. A finite invalid basis, unavailable required volume or
out-of-domain load produces a sizing diagnostic without changing the solved
balances. Any missing or invalid interstage load suppresses the controlling
load and nominal diameter. Axial geometry is evaluated independently.

## Not yet modelled

- **General multi-column coupling.** A monolithic MultiFrac/SCFrac section
  network and coupled condenser/reboiler duties remain open. Standalone
  columns can use the [flowsheet tear benchmark](petroleum-column-coupling.md).
  Side strippers have no
  pressure of their own (they run at the draw-stage
  pressure), no condenser and no efficiencies; pump-arounds return liquid
  only (no partial vaporisation on return is checked for a duty
  specification) and have no temperature-drop or return-flow-ratio
  specifications.
- **Further curve specifications.** Gap/overlap is driven by a side-product
  draw rate. Using reflux or reboiler degrees of freedom to control a gap
  or overlap remains open. Extending the light-end basis to other components
  needs qualified curve inputs and, for methane above its critical
  temperature at 60 °F, a separately defined volume convention. Light-end
  D86 needs calibration against measured curves for the intended liquid products.
- **Three-phase condenser / free-water decant**, needed for realistic steam
  stripping with a cold reflux drum. The separate [three-phase distillation
  column](a17-multiphase-three-phase-column.md) has a total condenser and
  decanter. A fractionator decant would need a coupled liquid split, reflux
  and water-product balances, and support for the fractionator's side sections
  and steam bottom. The [cold-drum qualification case](petroleum-decant-qualification.md)
  documents a water/cut property-model limitation before that integration.
- Tray efficiencies, overflash and heater (furnace)
  specifications, refinery correlations beyond the pseudo-component
  characterisation (for example cold properties, RVP, flash point).
- **Package domain.** Pseudo-components are available in the cubic packages
  only, within 250–600 K; heavier cuts (vacuum residue) fall outside the
  Kesler–Lee ideal-gas and package search domains.
