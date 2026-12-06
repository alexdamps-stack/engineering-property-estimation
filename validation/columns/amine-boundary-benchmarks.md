# Item 95 · Published column boundary comparisons

The C-4201 Aspen reference is reconstructed and its balances close. The Rust
Amine Package cannot calculate its outlets. An independent methanol–water
absorber runs through the Rust column equations with the published feed
phases specified explicitly. The Rust result conserves material and energy,
but its predicted methanol removal differs by **−80.89 percentage points**.
The reactive column milestone remains open. The baseline checkout was
`93509ac2b79c1c08204b0970912c447499cf180b`.

| Source | Column and specifications | Predicted outputs available | Rust scope and assumptions |
|---|---|---|---|
| C-4201 Aspen backup, saved RateSep result | Seven BALLAST valve trays, two feeds, two products, adiabatic, prescribed absolute stage pressures | Four saved streams with true-species flows, phase state, mass, temperature and enthalpy | Exact saved boundary replay and balance audit. MDEA/H₂S and reactive flashes, valve-tray transfer and a mixed on-stage feed path are required for an outlet solve. |
| Tiesma (2021), §§3.3 and 4.1, Tables 14–18 and 30 | Twelve rate-based FLEXIPAC 250Y segments in two sections, 0.43 m ID, 0.61 m wash and 5.49 m absorption, 1.013 bara. Three feeds and three products, including a 3.5 kmol/h stage-2 liquid draw. | Stream flows, true-species compositions, temperatures | Screened out. The current rate-based unit has a single bed and two feeds and products. FLEXIPAC 250Y is outside the rate-based packing catalog, and the reactive MEA and wash boundaries are coupled. The stream entering the wash from the absorption section is absent from Table 30. |
| Chowdhury, Ishikawa and Hirata (1980), Tables 2–3, Example 5 | Eight adiabatic equilibrium stages at 1 atm, two feeds and two products | Overhead flow, wet H₂O and methanol fractions, and both outlet temperatures. Bottoms flow and composition can be inferred from conservation. | Column-only comparison with PR, explicit zero binary interactions, and 79:21 molar N₂:O₂ for dry air. The normal PR TP feed preparation predicts a small condensate. A nitrogen-only sensitivity uses the same specifications. |

[C-4201 backup][c4201] · [Tiesma thesis, printed pp. 34–39 and 52][tiesma] · [Chowdhury et al., pp. 454–455][chowdhury]

## C-4201 boundary reconstruction

Use the saved streams `S1` and `S3` **after** the upstream heater blocks,
and `42-14` and `42-18` immediately at the column outlets. The [case
fixture](c4201-boundary-v1.json) records the source fingerprint, all 41 saved
true species, the seven pressures, and the phase compositions and flows of
the partly condensed feed. The Rust audit uses the saved result, including
the liquid in S1. The C-4201 block's `ELECNRTL` override takes precedence over the
global property selection. Use reaction set R-1, five-point reactive
liquid film, vapor film, Scheffe film/area and Bennett holdup. The deck
diameter is 1.28 m and the weir height is 46.5 mm. There are no side draws,
end duties or specified stage duties in the block. The 20 kPa difference
between stage 7 and stage 1 comes from the pressure specification.
[Aspen `FLOWSHEET`, `BLOCK RADFRAC C-4201` and saved stream sets][c4201]

| Stream | Stage | Temperature (°C) | Pressure (bara) | Mass (kg/h) | True flow (kmol/h) | Vapor mole fraction |
|---|---:|---:|---:|---:|---:|---:|
| S1 sour feed, on-stage | 7 | 53.713300 | 33.03 | 8245.20000 | 368.920468 | 0.959236679 |
| S3 lean solvent | 1 | 60.498200 | 33.13 | 4600.00000 | 146.884299 | 0 |
| 42-14 sweet gas | 1 | 65.899383 | 32.83 | 7130.24590 | 339.542177 | 1 |
| 42-18 rich liquid | 7 | 61.551165 | 33.03 | 5714.95410 | 175.314335 | 0 |

The S1 liquid is **15.0384235 kmol/h and 747.664341 kg/h**. The gas is
353.882044 kmol/h and 7497.53566 kg/h. Use the saved `STRM_XY` composition
and `STR_PHAS` flows rather than multiplying the total composition by the
vapor fraction. Lean S3 is about 50.00 wt% MDEA including acid gases
(50.04 wt% on a water-plus-MDEA basis).
[Aspen `DSET STREAM MATERIAL` `RES_STR`, `STR_MAIN`, `STRM_XY`, `STR_PHAS`][c4201]

Balances are outlet minus inlet. Reported mass closes to the printed
digits. Summing true moles gives −0.948255 kmol/h, consistent with a
reactive species basis. For a conserved inventory use apparent CO₂ =
molecular CO₂ + bicarbonate + carbonate, apparent H₂S = molecular H₂S +
bisulfide + sulfide, and apparent MDEA = MDEA + protonated MDEA.
Apparent water recovers the residual oxygen after removing the oxygen
assigned to the other apparent components. COS and each mercaptan stay
in their own molecular inventories. This basis, together with the charge
check, accounts for reaction rather than forcing each true ion to balance.
The audit checks each apparent component within 2×10⁻⁶ kmol/h
at the backup's numerical print precision. It checks S1 phase splits
against the overall component flows at the same precision and compares
absolute pressure using 1 bar = 100 kPa.

| Metric | Aspen reference | Rust column prediction | Rust − Aspen | Source location |
|---|---:|---|---|---|
| Total mass residual (kg/h) | 0.00000 | Unavailable | — | Four `RES_STR` |
| Max absolute apparent-species residual (kmol/h) | 7.364×10⁻⁷ | Unavailable | — | Four `STR_MAIN` and R-1 |
| Sweet / rich mass (kg/h) | 7130.24590 / 5714.95410 | Unavailable | — | Product `RES_STR` |
| Sweet CO₂ (wet ppm molar) | 1.530839 | Unavailable | — | 42-14 `STR_MAIN` |
| Sweet H₂S (wet ppm molar) | 1516.919334 | Unavailable | — | 42-14 `STR_MAIN` |
| CO₂ / H₂S removal from S1 (%) | 99.944972 / 87.996639 | Unavailable | — | S1 and 42-14 `STR_MAIN` |
| Lean CO₂ / H₂S loading (mol/mol MDEA) | 0.00021728 / 0.00460909 | Unavailable | — | S3 `STR_MAIN` |
| Rich CO₂ / H₂S loading (mol/mol MDEA) | 0.04912969 / 0.20024056 | Unavailable | — | 42-18 `STR_MAIN` |
| Sweet / rich temperature (°C) | 65.899383 / 61.551165 | Unavailable | — | Product `RES_STR` |
| Enthalpy-flow residual (W) | +0.0465 | Unavailable | — | Four `STR_MAIN`, same Aspen reference |

On a dry gas basis the reference concentrations are 1.544239 ppm CO₂ and
1530.197428 ppm H₂S. Removal is `(S1 component flow − sweet component flow)
/ S1 component flow` and uses the full mixed S1 feed. Rich loading includes
acid already in S3, while the H₂S inventory excludes sulfur bound to COS
and mercaptans. The energy residual is within the rounding of the Aspen
enthalpy-flow fields. The Rust example carries out these checks on the
Aspen records and reports the package eligibility failures. Those checks
do not provide independent outlet predictions. [C-4201 saved stream results][c4201]

At this revision the experimental package requires the exact H₂O/MEA/CO₂
roster and returns `UnsupportedCapability` for flowsheet equilibrium.
The material and energy model needs reactive TP and PH, suitable speciation
and calorics, and hydrocarbon and sulfur transport. In addition, the
available rate-based tray option uses sieve decks, the absorber gas port
requires a single vapor phase, and the film diffusivity domain ends at
20 bara. These are implementation gaps with or without stage profiles.
The underlying work is tracked in
[#286](https://github.com/alexdamps-stack/engineering-property-estimation/issues/286),
[#287](https://github.com/alexdamps-stack/engineering-property-estimation/issues/287)
and [#288](https://github.com/alexdamps-stack/engineering-property-estimation/issues/288).

## Independent methanol–water absorber

Table 2 specifies 96.30 mol/h vapor at 25 °C with 3.42 mol/h methanol,
2.88 mol/h water and 90.00 mol/h air to stage 8. Stage 1 receives
67.41 mol/h of pure liquid water at 20 °C. Both feeds and all stages use
101325 Pa. There are no condenser, reboiler or side streams. Table 3 gives
32.96 °C and 94.83 mol/h wet vapor at stage 1, with 0.18 mol% methanol and
4.92 mol% water. Stage 8 gives the bottoms temperature of 31.22 °C.
The comparison uses the paper's computed values.
[Chowdhury et al., Fig. 1 and Tables 2–3, Example 5][chowdhury]

The paper uses Wilson liquid activities, Antoine vapor pressures and
Henry partitioning of the carrier. Rust uses the native PR package,
with zero binary interactions as a reproducible unfitted baseline.
The PR TP calculation returns 0.996488659 vapor fraction versus the
specified all-vapor inlet, a difference of −0.3511 percentage points.
The absorber rejects this equilibrated mixed feed. The second run passes
the specified vapor and its homogeneous PR enthalpy to the same Rust
absorber directly. A conventional project Feed performs TP, so the
column-only result below cannot be reached with that feed's normal
flowsheet configuration at these exact inputs.

The Rust mass residual was +2.17×10⁻¹⁹ kg/s, the largest absolute component
residual was 3.47×10⁻¹⁸ mol/s, and the energy residual was +3.07×10⁻¹² W.
Tests enforce closure relative to the feed mass, total mole flow and
thermal scale at 10⁻⁹. Rows marked “balance” infer the liquid composition and flow by
subtracting the published overhead component flows from the inputs.
Those derived rows cannot give a separate reference closure check.
Mass flows use the 79:21 carrier assumption and the Rust component molar
masses on both sides (32.04216 g/mol methanol, 18.015268 g/mol water,
28.01348 g/mol N₂ and 31.9988 g/mol O₂).

| Metric | Published | Rust, specified vapor | Rust − published | Source or derivation |
|---|---:|---:|---:|---|
| Overhead molar flow (mol/h) | 94.8300 | 95.3849 | +0.5549 | Table 3, plate 1 |
| Bottoms molar flow (mol/h) | 68.8800 | 68.3251 | −0.5549 | Balance |
| Overhead mass (kg/h) | 2.68588 | 2.73474 | +0.04887 | Table 3, component flows |
| Bottoms mass (kg/h) | 1.28654 | 1.23767 | −0.04887 | Balance |
| Overhead methanol (wet ppm molar) | 1800 | 30793 | +28993 | Table 3, plate 1 |
| Overhead water (wet mol%) | 4.9200 | 2.5662 | −2.3538 pp | Table 3, plate 1 |
| Bottoms methanol (mol%) | 4.7173 | 0.7067 | −4.0107 pp | Balance |
| Overhead methanol flow (mol/h) | 0.17069 | 2.93716 | +2.76647 | Table 3, flow × fraction |
| Methanol removal (%) | 95.0089 | 14.1182 | −80.8908 pp | Tables 2 and 3, component flows |
| Overhead temperature (°C) | 32.9600 | 24.4594 | −8.5006 | Table 3, plate 1 |
| Bottoms temperature (°C) | 31.2200 | 26.4300 | −4.7900 | Table 3, plate 8 |

The overhead contaminant error is **28,993 ppm absolute**, or **+1,611%**
relative to the published value. Reading the last digits in Tables 2–3
as rounded values gives approximately 94.86–95.15% reference removal.
Changing the Rust carrier to nitrogen alone changes removal by only
+0.00149 pp and overhead methanol by −0.44 ppm. The material and energy
closures bracket the disagreement to the property/phase model or stage
physics. The inlet split already differs before the column runs. The large
removal and temperature errors are consistent with differences in aqueous
methanol equilibrium and mixing enthalpy between the two packages. This
comparison leaves the cause unresolved. Transfer and property parameters
use the unfitted baseline. [Chowdhury et al., §§2–3][chowdhury]

## Delft screening details

The thesis's standalone case in Table 30 feeds 6.1 kmol/h of wet flue gas
(0.366 H₂O, 4.941 N₂, 0.793 CO₂ kmol/h) at stage 12, approximately
1316.05 kg/h of unloaded 30 wt% MEA at stage 3, and 4 kmol/h of water at
stage 1. All feeds are 40 °C at 1.013 bara. Table 30 closes reported total
mass at 1568.019 kg/h with the 63.109 kg/h wash draw included. The VAPES
and BOTTOMS products are 143.32 and 1361.59 kg/h, at 61.4 and 58.3 °C.
VAPES contains 0.092 kg/h CO₂, or about 385 wet molar ppm. Removal from
the gas using 34.9 kg/h CO₂ in FLUE is **99.736%**. The text's 99.5%
uses only bottoms carbamate in the numerator, so it is a separate
quantity. Rich loading is about 0.122 mol CO₂/mol MEA, counting both
carbamate and bicarbonate and counting neutral, protonated and carbamate
MEA in the denominator. The inlet has zero CO₂ loading. Both loadings
lie below the experimental pressure screen's 0.30–0.40 mol/mol domain.
Tables 14–18 and 30 provide no independently matched absorber
boundary with the wash removed. The separate post-recycle Table 37 was
excluded. [Tiesma, Fig. 21, Tables 14–18 and 30, and Eq. 48][tiesma]

## Comparison bands and disposition

The following are proposed engineering screening bands for comparison
between simulation models. They do not replace exact conservation checks,
and none are used to adjust solver tolerances or fit parameters.

| Metric | Proposed absolute comparison band | Reason |
|---|---|---|
| Product molar and mass flow | 2% of the corresponding reference flow | Bulk stream allocation must be close enough to support equipment and solvent loading estimates. |
| Trace gas composition | Larger of 1 ppm or 20% below 10 ppm. Larger of 5 ppm or 10% at 10 ppm and above. Report both ppm and relative error. | An absolute floor keeps near-zero values interpretable. A relative band distinguishes meaningful loss of selectivity at higher outlet levels. |
| Gas moisture and solvent composition | 0.5 mol percentage points where reported on the same basis | Limits composition changes that can dominate phase flow and latent heat. |
| Acid loading and capture | Larger of 0.005 mol/mol or 10% of rich loading. Capture within 3 percentage points with a separate ppm check. | Rich inventory affects circulation and regeneration. Near-total capture can hide large treated-gas contamination errors. |
| Outlet temperatures and independently predicted duty | 3 K and 10% of duty magnitude | Flags shifts relevant to heat balance and utility demand. Prescribed duty and pressure are checked as inputs. |

The independent physical absorber falls within the flow band on molar
flow and overhead mass flow. The inferred bottoms mass, methanol
separation, water content and outlet temperatures exceed their bands.
There is no full reactive Rust column comparison. Detailed sieve-tray
hydraulics remain unqualified by these cases. C-4201 uses valve trays
and supplies a fixed pressure profile. The separate
[sieve-tray hydraulic diagnostic](sieve-tray-hydraulics.md) documents
the evidence available for that model.

## Reproduce from the checkout

From the repository root in Ubuntu or WSL2:

```sh
export CARGO_TARGET_DIR="$HOME/.cache/property-estimation-item95"
cargo run --offline --locked -p flowsheet-project --example c4201_boundary
cargo test --offline --locked -p flowsheet-core --lib chowdhury -- --nocapture
cargo test --offline --locked -p flowsheet-core --lib --test columns_stages \
  -p flowsheet-project --test amine_package --test rate_based_absorber --test columns_domain
julia +1.11.7 --project=validation/julia validation/julia/check.jl
```

The C-4201 audit uses the extracted fixture without Aspen or the backup
at runtime. The Chowdhury case inputs are in the Rust test. The original
Amine Package and rate-based tests were run before these benchmark
additions. Native Windows compilation hit application-control error 4551
on a dependency build script, so the Rust runs used WSL2.
The targeted Rust command passed 175 tests. All six groups in the live
Clapeyron standard check passed using the committed tolerances.

[c4201]: c4201-boundary-v1.json
[tiesma]: https://repository.tudelft.nl/file/File_f8a334ed-bd50-4c54-b3ee-97fb6847d786?preview=1
[chowdhury]: https://www.jstage.jst.go.jp/article/jcej1968/13/6/13_6_450/_article
