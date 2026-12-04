# Experimental sieve-tray hydraulic diagnostic

Item 95 baseline in this checkout was
`8fef84c6405148fb3d24178a6ce99c234256f52a`. The shipped merge was
`7e278d775025e9339d0307534b33abaf932899b6`. The diagnostic checks the
eight rows of the supplied Item 95 CSV against the primary publications.
The runnable example contains the public measurement values. The supplied
CSV itself stays outside the repository. This comparison carries no design
qualification.

## Load and output trace

* The column passes the local phase molar rates multiplied by their respective
  molar volumes to `SieveTrayGeometry::rate` as actual m³/s. It passes bulk
  vapor and liquid mass densities in kg/m³. The shell area used for the packed
  film path does not divide the sieve loads.
* The benchmark converts reported gas factor as `Qg = F * Aref / sqrt(rho_g)`
  and outlet weir load as `Ql = wL * Lw / 3600`. The sieve model divides the
  actual gas flow by the bubbling area for superficial velocity, then by
  fractional hole area for hole velocity. When converting the same F-factor
  back to flow and using the same gas density in the model, gas density
  cancels from the dry term and from Eq. (24) through the flow parameter.
* The dry loss is the orifice term in Pa. The liquid contribution is
  `rho_l * g * h_cl` in Pa, with `h_cl` from Almoslh et al. Eq. (24).
  There is no separate modeled residual term. The wet total is the sum of
  dry and liquid contributions. The benchmark compares wet total directly
  with total measured under wet operation and subtracts dry once to find
  each wet increment. The column normalizes per-tray Pa by spacing
  internally and converts back to per-tray Pa for the report.
  [Almoslh et al., Eqs. (17)–(25)](https://doi.org/10.3390/app10134617)

## Schulz (2020) dry and wet pressure drop

Section 5.2 describes the pressure drop across the tray increasing from the
dry runs to the water-loaded runs. This supports interpreting 5.8 and
9.2 mbar as wet **totals**. With 100 Pa/mbar, the wet increments are
580 − 130 = 450 Pa and 920 − 280 = 640 Pa. They are derived by subtraction.
Section 4 gives a 0.164 m² shell area, 0.139 m² bubbling area, 11 mm holes,
5.7% open area on the bubbling basis, and a 0.240 m long, 0.050 m high
outlet weir. The example uses the bubbling-area gas-factor convention
explicitly documented for the related 2021 rig. The 2020 paper does not
give the two gas volume rates independently. Using the shell instead
would further increase the modeled dry loss by `(0.164/0.139)^2`.
[Schulz et al. (2020), §§4 and 5.2](https://doi.org/10.1002/cite.201900112) ·
[Schulz et al. (2021), §2 and Table 1](https://doi.org/10.1002/cite.202000140)

At 10 m³/(m·h) the wet runs use 2.4 m³/h, or 0.000666667 m³/s,
and the dry runs use zero liquid. The diagnostic uses 1.204 kg/m³ for
air and 998 kg/m³ for water. The 2020 paper gives room temperature
293.15 K and notes air humidification. The numerical densities are
assumptions, with the cancellation described above. Neither a measured
dry discharge coefficient nor the pitch is supplied for this comparison.
The example uses `Cd = 1` to show the minimum dry loss within the Rust
model's allowed coefficient range. For the wet screen it assumes an
equivalent triangular pitch of 43.88 mm from hole diameter and opening.
This is a geometry assumption. The sample froth, residence time, and gas
limits only allow use of the wet evaluator. They do not enter these
pressure terms.

| F (Pa^0.5) | Case | Reference (Pa) | Before (Pa) | After (Pa) | Signed error (Pa) |
|---:|:---|---:|---:|---:|---:|
| 1.00 | Dry | 130 | 153.89* | 153.89 | +23.89 |
| 1.50 | Dry | 280 | 346.26* | 346.26 | +66.26 |
| 1.00 | Wet increment, derived | 450 | 327.09 | 327.09 | −122.91 |
| 1.50 | Wet increment, derived | 640 | 295.56 | 295.56 | −344.44 |
| 1.00 | Wet total | 580 | 480.98 | 480.98 | −99.02 |
| 1.50 | Wet total | 920 | 641.82 | 641.82 | −278.18 |

\* The baseline wet API rejected zero liquid at both gas rates. The
baseline example evaluated the identical dry formula independently at
zero liquid. The wet totals came directly from the unmodified Rust API.
Each wet total is the listed dry loss plus the modeled liquid head (the
modeled wet increment here) plus zero residual. The dry cases have zero
liquid head and zero residual. The measured residual cannot be extracted
without measured liquid head. Errors are model minus reference.

Even at `Cd = 1` the dry term exceeds both measurements under the
bubbling-area assumption. Matching them separately would require
`Cd ≈ 1.088` and `1.112`, outside the current model's input domain.
The earlier 4.5% result in the column notes only checked the square-law
trend after normalization at the first point. Here the dry term was left
unfitted. At fixed liquid flow and geometry the Eq. (24) head term
decreases with `F^(-1/4)`, so neither a fixed pitch change nor a different
fixed dry coefficient can reverse the modeled wet-increment trend.
Schulz et al. (2021) independently plot wet increment, with a decline at
low gas loads and a local maximum near F = 1.6 Pa^0.5 for weir loads
1.25–2.5 m³/(m·h). This check is qualitative and belongs to a different
operating series from the 2020 two-point comparison.
[Schulz et al. (2021), Figure 2 and §4](https://doi.org/10.1002/cite.202000140)

## Vishwakarma (2021) clear-liquid head and weeping

Tables 4.1–4.2 give the 800 mm tray, 0.44 m² active area, 5 mm holes,
13.55% free area, 12 mm triangular pitch, 15 mm deck thickness, 20 mm
outlet weir height, 465 mm weir length, 365 mm spacing and 20 mm
downcomer clearance. The source defines the gas load as an F-factor,
but the origin of its velocity reference area could not be established
from the nomenclature, §4.2 or the related apparatus description.
The example reports both plausible superficial-flow conversions, using
0.44 m² active area and 0.50265 m² shell area. Neither uses the hole
area as the reported F-factor basis. The hole area enters the orifice
term once. The same density and coefficient assumptions as above are
used. The liquid feeds from the reported weir loads are 0.99975, 1.99950
and 2.99925 m³/h. Treat those feed rates as inputs to the closure. The
simulator has no model for subtracting weeping from the local inventory.
[Vishwakarma, §§4.2 and 5.2.3, Tables 4.1–4.2](https://tud.qucosa.de/api/qucosa%3A77838/attachment/ATT-0/?L=1)

The measured heights are deck-manometer heads on the test tray,
corrected for gas momentum and capillary rise. The thesis distinguishes
them from liquid inventory integrated over the froth. Tank T3 measures
weeping collected at the **bottom of the two-tray simulator**, over
multiple pump cycles. That result cannot be compared to a quantitative
weeping flux from the current single-tray model. The wet evaluator checks
a minimum vapor velocity supplied by the user and has no weeping-rate
output. All weeping predictions and errors are therefore unavailable.
The table gives model values before and after the change, which agree
at the displayed precision. Parentheses are signed head errors.

| F | Weir load | Head ref (mm) | Active-area head (mm) | Shell-area head (mm) | Collected weeping (L/h) |
|---:|---:|---:|---:|---:|---:|
| 1.77 | 2.15 | 7.76 | 9.02 (+1.26) | 8.73 (+0.97) | 148.36 |
| 1.77 | 4.30 | 9.49 | 10.73 (+1.24) | 10.38 (+0.89) | 244.46 |
| 1.77 | 6.45 | 10.35 | 11.88 (+1.53) | 11.49 (+1.14) | 474.28 |
| 2.05 | 2.15 | 8.40 | 8.70 (+0.30) | 8.41 (+0.01) | 20.73 |
| 2.05 | 4.30 | 9.92 | 10.34 (+0.42) | 10.01 (+0.09) | 41.75 |
| 2.05 | 6.45 | 10.92 | 11.45 (+0.53) | 11.07 (+0.15) | 89.60 |

For both area scenarios the reported head rises with gas load at fixed
liquid feed and the prediction falls. The following predicted
decompositions are in Pa, with model residual zero throughout. The
thesis table has no paired pressure-drop measurements, so there are no
signed pressure errors to compute for this rig.

| F | Weir load | Active dry / head / total | Shell dry / head / total |
|---:|---:|:---|:---|
| 1.77 | 2.15 | 85.32 / 88.32 / 173.63 | 111.35 / 85.43 / 196.77 |
| 1.77 | 4.30 | 85.32 / 105.03 / 190.34 | 111.35 / 101.59 / 212.93 |
| 1.77 | 6.45 | 85.32 / 116.23 / 201.55 | 111.35 / 112.43 / 223.77 |
| 2.05 | 2.15 | 114.45 / 85.13 / 199.58 | 149.36 / 82.35 / 231.71 |
| 2.05 | 4.30 | 114.45 / 101.24 / 215.69 | 149.36 / 97.93 / 247.29 |
| 2.05 | 6.45 | 114.45 / 112.04 / 226.49 | 149.36 / 108.37 / 257.73 |

## Reproduction and tests

Run from the checkout in an Ubuntu shell. The commands below used the
existing WSL target directory.

```sh
export CARGO_TARGET_DIR=~/.cache/thermo-target CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=4
cargo test --offline --locked -p flowsheet-core --lib sieve_tray
cargo run --offline --locked -p flowsheet-core --example sieve_tray_hydraulics
cargo test --offline --locked -p flowsheet-project --test rate_based_absorber
cargo clippy --offline --locked -p flowsheet-core --lib --tests --examples -- -D warnings
```

The first two commands were run before editing the solver. Both existing
unit tests passed. To reproduce the initial example against the baseline,
use the current example with the dry call replaced by the following
calculation. The attempted original wet API call at the same dry point
returned `invalid sieve-tray phase properties, froth data or vapor velocity bounds`
at both F-factors.

```rust
eprintln!("F={f}: dry point via wet API: {:?}", schulz.rate(dry_point));
let hole_velocity = dry_point.vapor_flow_m3_s
    / schulz.bubbling_area_m2
    / schulz.hole_area_fraction;
let dry = 0.5 * dry_point.vapor_density_kg_m3
    * (hole_velocity / schulz.discharge_coefficient).powi(2);
```

The initial gas-only regression using `rate` failed with the same error.
The red run used `cargo test --offline --locked -p flowsheet-core --lib
dry_deck_rating_uses_hole_velocity_without_liquid` with that test calling
the original wet evaluator at zero liquid.
The new dry API is shared with the wet evaluator and bypasses the wet
domain checks only for the gas-only diagnostic. The regression checks an
independently computed 25 Pa result, equality of the dry API and the dry
component under wet operation, and one addition of the liquid head.
The 10⁻¹² Pa absolute tolerance allows binary64 roundoff in this small
arithmetic case. Experimental measurements do not set regression
tolerances. No coefficients or wet model equations were changed.
After the change, all three sieve-tray unit tests and all 19 rate-based
column integration tests passed. The example, targeted Clippy,
`cargo fmt --all -- --check`, `git diff --check`, and the 31-fixture
reference-budget audit passed.

## Qualification still open

The benchmarks distinguish a dry-loss level discrepancy and a wet-head
trend deficiency. They leave the contributions of actual head, orifice
behavior during wet operation and wet residual unresolved. Obtain total
pressure drop at the six Dresden wet operating points and dry pressure
drop at the same two gas loads, with the same tap reference, gas flow
and geometry. Then run the same-tray diagnostic twice with only the
liquid-head input changed between predicted and measured head. Until
then, the Dresden head data are a head-only comparison and cannot be
combined with the Schulz pressure totals.
