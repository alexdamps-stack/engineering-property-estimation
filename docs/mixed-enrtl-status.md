# Mixed-solvent eNRTL equation layer

[Item 81 and the aqueous MEA package](aqueous-amine-status.md) · [#284 activity model](https://github.com/alexdamps-stack/engineering-property-estimation/issues/284) · [#286 reactive flash](https://github.com/alexdamps-stack/engineering-property-estimation/issues/286) · [#287 solvent package](https://github.com/alexdamps-stack/engineering-property-estimation/issues/287)

`thermo_models::MixedEnrtlModel` evaluates one prescribed liquid from normalized
true-species mole fractions and a complete explicit parameter set. It returns
excess Gibbs energy, natural-log activities, and fixed-true-composition excess
enthalpy and heat capacity. It uses Akula et al. Appendix A and the Table 2
interaction structure. The only embedded parameter set is the W2 unloaded
MEA–water molecular limit. It evaluates at 298.15–363.15 K and nominal
101,325 Pa. The multielectrolyte equation tests use synthetic parameters.
[Akula et al., version of record](https://doi.org/10.1002/aic.17935) · [Author
manuscript, including Appendices A–E](https://www.osti.gov/pages/servlets/purl/1963954)
· [W2 source extract](../data/source-extracts/enrtl-akula-mea-water-w2-v1.md)

## Formulation and limits

- Appendix A3 weights true fractions by absolute ionic charge for ions and
  by one for molecules. The molecular, cation and anion neighborhoods use
  the Table 2 Boltzmann and nonrandomness averages. Each directed
  molecule–molecule, molecule–pair and applicable pair–pair row is explicit,
  including pair self nonrandomness. Molecular self energy is structurally
  zero, as is pair self energy. Same-sign ionic neighbors are excluded by
  the local-composition formulation. Missing rows, solvent mass/dielectric/
  density parameters or electrostatic inputs produce `MissingParameter`.
- The local short-range potential uses A2/B9 to reference ions and Henry
  solutes to infinite dilution in pure water. Each solvent uses its pure
  liquid state. The long-range term uses true mole-fraction ionic strength,
  the mass-weighted solvent dielectric, and the solvent-mole-weighted
  molar volume of A4–A9. The Born term shifts the electrostatic reference
  from mixed solvent to water with an explicit prefactor in kelvin.
  At zero ionic strength the active system reduces exactly to the molecular
  potential. Ionic log coefficients at that endpoint are unavailable
  because the proportions of the approaching salts would have to be
  specified. Positive solute-free solvent inventory and an electroneutral
  ionic inventory are required.
- Activities come from differentiating the **extensive** A1 potential at
  fixed T and p. The directional derivatives retain the composition
  dependence of charge fractions in A2/A3, and of the solvent dielectric
  and molar density in PDH and Born. Appendix B6–B8 display local
  derivatives with effective interactions held fixed, B12 omits the
  derivative of the solvent-dependent PDH coefficient, and B1 omits the
  solvent contribution from differentiating the Born potential. This
  implementation follows the potential and its derivatives. Agreement
  with that potential cannot establish equivalence to the activity
  equations used by the authors' fitted ternary calculation.
- For `f = gᴱ/(RT)`, excess enthalpy is `−RT² ∂f/∂T` and excess heat
  capacity is `−R(2T ∂f/∂T + T² ∂²f/∂T²)`. Derivatives use the same
  potential and B14 dielectric correlation throughout. The printed C4–C6
  expansion should be checked against B14 before attempting an independent
  port of its derivative formulas. These fixed-composition excess terms do
  not include standard-state sensible enthalpy, phase transfer or changes
  in reacting species amounts.

Physical ionic mixtures need a parameterization matched to these derivative
conventions and its own pressure, temperature and composition bounds.
For returned aqueous solute activities, `ln a_m = ln a_x − ln(M_water ×
1 mol/kg)` where both scales share an infinite-dilution reference. The
corresponding standard-state conversion is `μ°_x = μ°_m − RT ln(M_water ×
1 mol/kg)`. Pure-solvent MEA also needs the pure-to-dilute standard-state
conversion to enter a uniform molal solute activity basis. The earlier
Sadegh extract has fitted extended UNIQUAC ion standard-state values and
includes hydroxide, hydrogen ion and carbonate. Akula uses pure-solvent
MEA and reduced six-species chemistry in D14–D15, with fitted MEAH⁺ and
MEACOO⁻ standards in Table 6. The standard-state scale conversion does not
reconcile these fits or reaction networks. A separate [reduced MEA
adapter and evidence audit](#reduced-mea-single-liquid-adapter) accepts
caller-supplied constants for this potential. Reactive TP/PH and package
registration remain pending.

## Evidence and bounds of the source audit

| Evidence | Finding and remaining decision |
|---|---|
| Akula manuscript and supplement | OSTI author manuscript 1963954, SHA-256 `2985ed09076512ec4473385507c96adb7cdae3c3db904c24b83c54f84a669142`. Pages 59–82 contain Appendices A–E. The Wiley record lists a separate 320.4 KB supplement and says underlying data came from public domain resources. Public manuscript access and the data-availability statement do not establish redistribution terms for the full article, supplement, fitting files or compiled measurements. Verify the matched fitted implementation or independent solver before importing a full ternary parameter set. [OSTI manuscript](https://www.osti.gov/pages/servlets/purl/1963954) · [Wiley supplement listing](https://doi.org/10.1002/aic.17935) |
| Ternary parameter trace | Table 6 provides the refit carbamate-pair/water directions and the fitted MEAH⁺ and MEACOO⁻ Gibbs, enthalpy and heat-capacity constants. B3 and B4 specify the source defaults and inherited Zhang interactions. B1 lists two MEA dielectric alternatives. D2 lists three aqueous Henry correlations. Confirm the selected rows and any additional overrides against the authors' regression input, the Born prefactor in A10 with the units of the stated radius, and whether the fitted activities include the composition derivatives described above. Resolve the phase standard states, D2–D8 mixed-solvent Henry and pure solvent fugacity paths, D22–D31 formation standard conversions, and E1–E8 caloric bookkeeping as one versioned set. [Tables B3–B4](https://www.osti.gov/pages/servlets/purl/1963954#page=67) · [Table 6](https://www.osti.gov/pages/servlets/purl/1963954#page=34) · [Appendix D](https://www.osti.gov/pages/servlets/purl/1963954#page=72) |
| Fitting versus validation | Akula Table 3 fits 263 partial-pressure rows across Aronu, Hilliard, Jou, Xu and Kim et al. (2014), and 93 absorption-heat rows from Kim et al. (2014) and Kim/Svendsen (2007). The heat sets in the earlier Zhang/Sadegh audit are fit data for Akula. Akula reports 4.5% pressure MAPE (30 wt%, 40–120 °C, loading 0.003–0.5 mol/mol), plus 5.9% heat MAPE on their reported comparison. Figure 7 compares Böttinger and Jakobsen NMR at 30 wt% and 40 °C without including speciation in regression. Verify original NMR peak groupings and rights. The registered Moioli fixture reserves an independent pressure series for the future liquid–vapor calculation. [Table 3](https://www.osti.gov/pages/servlets/purl/1963954#page=26) · [Results and NMR comparison](https://www.osti.gov/pages/servlets/purl/1963954#page=38) · [Moioli](https://doi.org/10.3390/gases6010001) |
| Independent numerical verification | The offline [Decimal generator](../validation/electrolytes/generate-mixed-enrtl-reference.py) evaluates a scalar extensive potential in 55-digit arithmetic and obtains reference derivatives by finite differences. Three W2 cases use the explicit two-molecule reduction. Two synthetic cases exercise two solvents, a Henry solute, two cations including a divalent ion, and two anions. The fixture fixes absolute tolerances of `1e-12` on `gᴱ/(RT)`, `1e-11` on ln coefficients, `1e-7 J/mol` on excess enthalpy and `1e-8 J/(mol K)` on excess heat capacity. The native tests also check Gibbs–Duhem along charge-balanced directions, water and neutral-solvent limits, the trace salt mean coefficient, caloric derivatives and error paths. [Expected values](../validation/fixtures/mixed-enrtl-akula-v1.json) |

## Reduced MEA single-liquid adapter

`thermo_solvers::speciation::ReducedMeaEnrtl` consumes a complete six-species
`MixedEnrtlModel` and two forward natural-log equilibrium constants at the
requested temperature and pressure. It checks the activity formulation,
dataset identity and revision and requires reaction-data provenance. The
constants must already match the model and the native reference basis.
The adapter works with arbitrary input species ordering. It reports amounts
and activities in water, MEA, molecular CO₂, MEAH⁺, MEACOO⁻ and HCO₃⁻ order.

The two forward reactions are 2 MEA + CO₂ ⇌ MEAH⁺ + MEACOO⁻ and MEA + CO₂ +
H₂O ⇌ MEAH⁺ + HCO₃⁻. The balances in D18–D21 conserve apparent water, MEA
and CO₂ and close charge. A nested scalar solve partitions total reacted
CO₂ and bicarbonate at fixed activity corrections. The shared aqueous
activity iteration requires both absolute ln(Q/K) residuals to be at most
`1e-10`. The domain requires at least one mole of water per apparent mole
of MEA and at most one mole of CO₂ per apparent mole of MEA, in addition
to the supplied model's trial-state bounds. At zero apparent CO₂, the
network returns the two-solvent liquid with absent reaction residuals.
The reduced network has no ionization of unloaded MEA, pH or phase
appearance. The solver yields a mass-action stationary state for the
prescribed liquid, with explicit domain or convergence errors. Its native
tests use manufactured equilibria and check balance, activities, reference
conversion, feed scaling and wrong-dataset rejection.
[Akula D14–D24](https://www.osti.gov/pages/servlets/purl/1963954#page=75)

For phase transfer and energy balances, `ReducedMeaEnrtl::liquid_phase`
uses the corresponding molecular transfer standards and fixed-pressure
temperature slopes together with the reaction constants and their slopes.
It returns water, MEA and molecular CO₂ fugacities and apparent-molar Gibbs
and enthalpy departures from the ideal gas. Enthalpy includes the volatility
standards on apparent inventories, van 't Hoff reaction enthalpy on both
reaction extents, and eNRTL excess enthalpy on the true inventory. A test
checks the enthalpy and the three apparent chemical potentials by
differentiating the equilibrium Gibbs energy numerically. These operations
require explicit, formulation-matched inputs for all three volatility
standards and both reactions.

### Reduced MEA capture screening model

`MeaCaptureScreen` uses six true species and the two balanced reactions above.
Its short-range terms use the Chen–Song ion-centered neighborhoods with the
six reported MEA overrides, common nonrandomness 0.2, and the published
defaults. Its electrostatics use pure-water Pitzer–Debye–Hückel without a
Born term. The two forward reaction constants and their temperature slopes
come from reactions 15−17−18 and 15−17 in the DWSIM Plus guide. The MEA
std-state conversion includes the model's own infinite-dilution coefficient.
The [source record](../data/source-extracts/reduced-mea-capture-screen-v1.md)
identifies the literature and the simplifying assumptions.

The [independent Python calculation](../validation/electrolytes/check-reduced-mea-capture.py)
gives 8.0265, 171.8598, and 3344.7048 Pa of CO₂ fugacity at 313.15 K and
0.20, 0.40, and 0.50 mol/mol loading, respectively. The native implementation
agrees within the fixed 0.005% numerical allowance without the pressure
correction. DWSIM Plus prints 7.91, 169, and 3330 Pa of bubble CO₂ partial
pressure for the corresponding loadings. The measured Moioli rows give
8 of 19 within the existing comparison budget when treating fugacity as
partial pressure. The [bubble calculation](#measured-pressure-holdout)
checks the actual pressure range and the CO₂ pressure correction separately.
The screening model drops carbonate and both water ions.
[DWSIM Plus example](https://dwsim.org/help/api/property-packages/co2-capture.html#example) ·
[Moioli pressure series](https://doi.org/10.3390/gases6010001)

The stage flash uses ideal-gas vapor and insoluble N₂ and O₂. It matches
the three volatile fugacities on the apparent inventory basis and treats
the ions as aqueous species. The screening standards are evaluable at
303.15–403.15 K and 7–210 kPa absolute. The stage requires a water-rich
liquid and explicitly rejects trials outside its supported loading range.
Single-liquid states are available for solvent feeds.
For carrier-free solvent a coupled Rachford–Rice split
with liquid speciation at every update handles zero loading and cases
where the carbon partition cannot close. This includes trials where
water and MEA fugacities alone exhaust the imposed pressure.
The solver uses a safeguarded Newton step on log equilibrium ratios,
with damped substitution if a derivative probe loses a phase.
Carrier gas still requires positive CO₂. All-vapor states remain
unsupported. The absolute PH tolerance scales with apparent feed moles.
On the usual two-phase branch the stage brackets dissolved apparent
CO₂ and closes water and MEA partitioning
at each trial. The fixed-pressure enthalpy solve uses the same TP state
and a caller-provided temperature bracket. Packed-column operation and a
registered flowsheet package remain open.
[Mongstad process comparison](aqueous-amine-status.md#first-mea-process-benchmark)

The adapter's native A/B-consistent standards are pure liquid for water
and MEA, and infinite dilution in pure water on a true mole-fraction basis
for CO₂ and all ions. D23 uses the pure-solvent fugacity with reference
pressure 101,325 Pa. D28 uses the pure-water Henry standard for **chemical**
equilibrium, while B10 and D2–D8 supply the mixed-solvent Henry path for
**phase** equilibrium. Check the stars on D16–D17 against B1–B2 and
D23/D28–D31 before importing a regression convention. For fixed T,p, let
`s = -ln(M_water × 1 mol/kg)` and `g = ln γ_MEA^pure(x_water = 1)`.
The change from native to molal ln(a) is `δ = 0` for water, `s − g` for
MEA and `s` for the other solutes. The matched shifts are
`ln K₁,new − ln K₁,native = −s + 2g` and
`ln K₂,new − ln K₂,native = g`. In general `μ°_new = μ°_native − RTδ`
and `H°_new = H°_native + RT² (∂δ/∂T)_p`. The adapter supplies the
activity shifts at one state. A caloric port needs the T-dependent MEA
reference conversion, the matched standard-state enthalpies, and E1–E8
total-liquid and gas bookkeeping. [Appendices B, D and E](https://www.osti.gov/pages/servlets/purl/1963954#page=61)

### Fit provenance and unresolved selections

| Input | Reconstruction from publication and remaining evidence |
|---|---|
| B3/B4 short-range interactions | B3 explicitly gives α = 0.2, zero molecule–molecule and pair–pair τ, pair→molecule τ = −4 and molecule→pair τ = +8. The proposed reconstruction uses the B4 bicarbonate-pair/water overrides, water→pair `(8.5721, 0)` and pair→water `(−4.0092, 0)` in `a + b/T`. It uses Table 4 W2 water/MEA and Table 6 E1–E4 carbamate-pair/water in place of their respective earlier B4 entries. Require the exact Pyomo matrix and confirmation of remaining default rows before assigning a fitted dataset ID. [B3–B4](https://www.osti.gov/pages/servlets/purl/1963954#page=67) · [Table 4](https://www.osti.gov/pages/servlets/purl/1963954#page=27) |
| Table 6 and D6 thermochemistry | Table 6 E1/E3, water→carbamate pair, gives `(18.588, −1533.6 K)`; E2/E4, reverse, gives `(−7.056, 1224.1 K)`. S1–S4 give formation Gibbs `(−481.9, −179.3) kJ/mol` and enthalpy `(−712.0, −324.0) kJ/mol` for MEACOO⁻ and MEAH⁺, respectively. Their Cp1/Cp2 constants are `(113.5, 258.4) J/(mol K)`. D6 supplies the inherited HCO₃⁻ and ideal-gas molecular standards. Confirm the scale of the Table 6 Gibbs input relative to D31's molality-to-mole-fraction conversion and whether the fitted Cp constants replace the full D6 ion polynomials. D31 shifts ionic formation Gibbs by `RT ln(55.51)` from molal to mole-fraction standard at the reference state. [Table 6](https://www.osti.gov/pages/servlets/purl/1963954#page=34) · [D28–D32 and D6](https://www.osti.gov/pages/servlets/purl/1963954#page=77) |
| B1/D2 and Born units | With B14, B1 offers Ikada MEA `(35.76, 14836, 273.15)` and Hilliard MEA `(31.07, 15128, 298.15)`, with water `(78.51, 31989, 298)`. D2 offers aqueous CO₂ Henry `(a,b,c,d)` from Chen et al. `(170.713, −8477.7, −21.957, 0.00578)`, Yan/Chen `(100.65, −6167.7, −10.191, −0.01)` and Zhang/Chen `(91.344, −5876, −8.598, −0.012)`. D6 gives a separate pure-MEA Henry correlation. Confirm selected B1 and D2 rows against executable inputs. B13/A10 print a factor of `800π` with SI constants in A1. Plugging in the text's typical radius of 3 Å yields `278.375 K`. The usual SI Born factor `8π` yields `27837.531 K` for the same radius. Obtain the actual radius, unit conversion and effective prefactor from the fitted input. [A10](https://www.osti.gov/pages/servlets/purl/1963954#page=61) · [B13–B14 and B1](https://www.osti.gov/pages/servlets/purl/1963954#page=64) · [D2](https://www.osti.gov/pages/servlets/purl/1963954#page=73) |
| A versus B activity convention | The [offline Decimal diagnostic](../validation/electrolytes/check-akula-activity-conventions.py) isolates the PDH and Born terms at the existing synthetic 323.15 K fixture composition. Differentiating extensive A4 gives MEA PDH ln(γ) `−0.229006870`; B12 gives `+0.065816274`. The difference is the derivative of the composition-dependent `A_x`. Differentiating A10 gives MEA Born ln(γ) `+0.578497249`; B1 omits it. This establishes that the printed equations differ for a mixed ionic solvent. A replay of the actual Table 6 fit, with case-level results or original Pyomo input, is still needed to identify the convention used in regression. |
| Implementation and rights search | The e17935 article names a future Pyomo/IDAES release. The IDAES publication repositories were checked for a usable parameterization. Sherman et al.'s 2026 follow-up cites Akula's **2021** process paper (0c05035) and imports `MEA_solvent` from its pinned IDAES dependency. That dependency chooses `Ideal` and molarity-form reactions and provides no replay of e17935. No e17935 fitted Pyomo input or licensed complete bundle was located in those repositories, OSTI or Zenodo. The author manuscript is publicly accessible, and Wiley describes the fit data as derived from public-domain resources. The article lists AIChE copyright, and redistribution terms for the supplement or full compiled fit remain unresolved. Keep the table audit as provenance until a matching parameter set can be reproduced and its reuse established. [Wiley record](https://doi.org/10.1002/aic.17935) · [Sherman et al.](https://doi.org/10.1021/acs.iecr.6c00102) · [Published code](https://github.com/IDAES/publications/blob/c8e01420982582e6688461813799194f99b4ecb1/sherman_et_al_2026/flowsheets/mea_properties.py#L1-L13) · [Pinned dependency](https://github.com/IDAES/idaes-pse/blob/6a588c799fbaf00cb1b32b814fcee6ad111bc4c1/idaes/models_extra/column_models/properties/MEA_solvent.py#L1048-L1137) |

### Measured pressure holdout

The [Moioli fixture](../validation/fixtures/aqueous-mea-moioli-v1.json)
contains all 43 rows in Tables 2 and 3 of the version of record (CC BY 4.0).
It preserves the article's PR-based loading reduction, partial pressures
at the reported precision and one-based source row order, including
nonmonotonic values. The prospective comparison covers the original Akula
loading interval's overlap with Table 2 rows 1–9 and Table 3 rows 1–10
at 313.15 and 373.15 K. The predeclared engineering allowance is
`|p_predicted − p_observed| ≤ 2000 Pa + 0.30 p_observed` per selected row.
The paper reports in whole kPa and an approximate 16.18% deviation from
interpolated Jou data above 10 kPa at 313.15 K. The absolute allowance
addresses the low-pressure scale. Neither the per-row total pressure nor
per-row expanded uncertainty is tabulated.
[Moioli paper, §§2.2.2 and 4, Tables 2–3](https://doi.org/10.3390/gases6010001) · [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)

For the reduced screen, `ReactiveAnalysis::bubble_pressure` takes apparent
liquid mole fractions in project order and temperature in K. It returns
total pressure and molecular partial pressures in Pa in the same order.
`MeaCaptureScreen::bubble_pressure` solves for total pressure equal to
the sum of water, MEA and molecular CO₂ liquid fugacities, including the
CO₂ Poynting correction at that pressure. This assumes an ideal vapor
without carrier gas. Total pressure is a model output here.

| Temperature | Within budget | Below budget's lower limit | Outside 7–210 kPa total pressure |
|---|---|---|---|
| 313.15 K, Table 2 | Row 9 | Row 8 | Rows 1–7 below 7 kPa |
| 373.15 K, Table 3 | Rows 3–6, 8–9 | Rows 1, 2, 7 | Row 10 above 210 kPa |

**Seven of eleven evaluable rows pass.** Eight further rows have no
supported bubble point. All eleven predictions are below the measured
CO₂ partial pressures. For example, Table 3 row 7 gives 10.064 kPa
versus 19 kPa measured, a difference of 8.936 kPa against a 7.7 kPa
allowance. The reduced model fails the 19-row qualification criterion.
The pressure correction changes the proxy by less than 3 Pa on each
evaluable row. It cannot explain the discrepancy.

Run `python3 validation/electrolytes/check-reduced-mea-capture.py` for the
independent bisection and per-row errors. Run
`cargo test --locked -p thermo-solvers --test mea_capture_screen` for
the native replay, phase onset, material balances and TP-to-PH checks.
The 0.005% numerical comparison with Python checks implementation accuracy.
The experimental budget and original measured fixture are unchanged.

The [aqueous amine evidence matrix](aqueous-amine-status.md#evidence-and-gaps)
records Zhang, Mongstad and the two Zenodo records. Zenodo 10200790 covers
HS3 methodology and 17208811 covers nonaqueous binary density and acoustic
measurements. The [Wagner pressure study](../validation/electrolytes/mea-wagner.md)
and [heat and species comparisons](../validation/electrolytes/mea-heat-species.md)
give further evidence on the reduced model. The next gate is a licensed,
versioned parameterization with case-level agreement on activities,
reaction constants and phase fugacity. Reactive TP/PH,
phase appearance, energy and material closure and project reload remain
required before package registration. Hosted Windows and Ubuntu Rust CI
and the Julia 1.11.7 Clapeyron standard check must run on this change.
[Property model requirements](property-model-requirements.md)
