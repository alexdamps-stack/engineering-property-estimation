# Aqueous MEA chemistry and qualification status

Orca Item 81 · [#287 solvent package](https://github.com/alexdamps-stack/engineering-property-estimation/issues/287) · [#286 reactive flashes](https://github.com/alexdamps-stack/engineering-property-estimation/issues/286) · [#282 electrolyte foundation](https://github.com/alexdamps-stack/engineering-property-estimation/issues/282)

The [mixed-solvent eNRTL equation layer and Akula audit](mixed-enrtl-status.md)
records the requirements for a separate, formulation-matched reactive dataset.
Its [reduced MEA adapter](mixed-enrtl-status.md#reduced-mea-single-liquid-adapter)
solves a six-species closed liquid with explicit energy-consistent model
parameters and native reaction constants supplied by the caller. It uses
the Akula reaction network and remains separate from the Sadegh extract.

## Native calculation available

`thermo_data::aqueous::solvent::mea_chemistry()` loads [the versioned chemistry extract](../data/source-extracts/aqueous-mea-v1.json). Call `dataset.assemble(feed_moles, temperature, pressure)` with apparent water, monoethanolamine and optionally dissolved CO₂, then call `thermo_solvers::speciation::speciate_aqueous` on the assembled liquid with an explicit, matched activity provider. The MEA component identifier is local to this aqueous catalog. Package construction still requires the complete embedded component record.

The numerical bounds are 298.15 K, 100,000 Pa liquid pressure, positive water and MEA, up to 30 mass% MEA on an unloaded solvent basis, and 0–1 mol apparent liquid CO₂ per mol apparent MEA. The unloaded mass fraction uses water plus MEA in its denominator. Speciation partitions CO₂ between molecular CO₂, bicarbonate, carbonate and carbamate, and partitions MEA between neutral MEA, protonated MEA and carbamate. Water dissociation participates in all cases. Zero CO₂ selects the water and MEA protonation network. The solver closes the two apparent inventories, water through the oxygen balance, and charge. Native tests exercise trace and loaded cases with manufactured, composition-dependent activities. The maximum absolute natural-log mass-action residual and scaled balance residual are each limited to `1e-10`. Those tests are numerical checks.

The reference-point chemistry uses the molal infinite-dilution standard in water for ions, CO₂ and MEA, with pure liquid water as solvent standard. The dataset uses the Sadegh extended UNIQUAC standard-state values, including fitted MEA values, independently of the model's mole-fraction coordinates. It converts the tabulated kJ/mol to J/mol and derives `ln K = −ΔG°/(RT)` for product-positive stoichiometry. Reaction enthalpy uses the corresponding `ΣνH°`. The molecular phase-transfer data use `ln(f_liquid/p°) = ln(a_liquid) + (G°_liquid − G°_gas)/(RT)`. For CO₂ the scale multiplies molality-standard activity, and only the molecular aqueous CO₂ activity enters this expression. The transfer enthalpy is `H°_liquid − H°_gas`. These quantities share the source's standard-state reference at one point. The package still needs temperature-dependent standards, excess and sensible enthalpy, phase transfer over T and p, and a vapor fugacity model. The checked-in species formulas follow the balanced source reactions and the NIST MEA formula. An independent reproduction using the accompanying Reaktoro files should resolve the MEA, MEAH⁺ and carbamate hydrogen counts in that YAML against these formulas before using its output as a fixture. [Sadegh thesis, §§3.5–3.6 and 5.2, Tables 5-7 and 5-13](https://www.cere.dtu.dk/-/media/centre/cere/publications/phd-thesis/2013/negar_sadegh_2013.pdf#page=93) · [Smith et al. on the molal reference and exact activity conversion](https://doi.org/10.1002/cjce.70438) · [Pinned supplementary YAML for external reproduction](https://github.com/Smith-Research-Group/Gibbs_Energy_Minimization_Thermodynamics-SI/blob/556652c71acb2a293e44c65137b7e0e1ce2a5784/eUNIQUAC.Sadegh.yaml) · [NIST Chemistry WebBook for MEA](https://webbook.nist.gov/cgi/cbook.cgi?ID=141-43-5&Units=SI)

The schema records the activity formulation, separate versioned interaction, volatility, vapor and caloric assets, and an optional qualified package envelope. The shipped extract marks all four phase assets and the qualified envelope as absent. Requests for the assets return `MissingParameter`, bounds violations return `OutsideValidityDomain`, and unsupported feed or molecular transfer requests return `UnsupportedCapability`. The activity provider is mandatory. The project registry offers the [experimental pressure screen](mea-pressure-estimate.md). Reactive TP and PH for flowsheet simulation remain pending.

## Evidence and gaps

Comparison status depends on the parameterization. Reserve independent runs by laboratory and series before regression. Record the article revision and table or attachment, absolute total pressure and CO₂ partial pressure separately, gas wet/dry basis, unloaded solvent basis, loading, reported uncertainties and data rights. Preserve raw and normalized values and tag each series as fit, independent, or excluded. The [registered Moioli fixture](../validation/fixtures/aqueous-mea-moioli-v1.json) reserves 43 pressure–loading observations, with a prospective comparison budget on 19. Experimental comparison remains pending.

| Evidence | Verified basis, envelope and rights | Role and remaining work |
|---|---|---|
| Zhang, Que and Chen, Fluid Phase Equilibria 311 (2011), pp. 67–75 | Aspen Plus 2009 eNRTL liquid with PC-SAFT vapor. The authors report up to 443 K, 20 MPa pressure, 40 wt% MEA and loading 1.33 mol/mol. Treat these as publication maxima with source-specific coverage. Binary VLE, excess enthalpy and heat capacity and ternary VLE, absorption heat, heat capacity and NMR entered parameter identification. Publisher preview and version of record identified. Full table access and reuse terms for a parameter extract are unresolved. | Primary eNRTL formulation target. Obtain Tables 1–6, source equations and regression-case membership. Confirm the limiting reference state of each species, the concentration and pressure basis of each data block, matrix defaults that the authors specify explicitly, and the caloric and PC-SAFT parameters before porting. Keep this formulation separate from Sadegh's parameter set. [10.1016/j.fluid.2011.08.025](https://www.sciencedirect.com/science/article/pii/S0378381211004043) |
| Sadegh, DTU PhD thesis, March 2013 | Extended UNIQUAC liquid and SRK vapor. The ternary envelope reported in §5.6.3 is −16 to 140 °C, 0 to 6086 kPa **CO₂ partial pressure**, loading 0.01–1.3, and 10–40 wt% MEA. Table 5-24 documents 385 fit observations across several property types. Tables 5-7 and 5-13 supply the small standard-state extract used here. No general reuse license was located for the thesis or for the pinned Reaktoro supplementary repository. | Basis for the bounded chemistry and a future formulation-matched numerical comparison. Its full model needs the selected extended UNIQUAC interactions and a matching **vapor** model for VLE. Resolve the data rights and transcription against the thesis before bundling a complete set. [Table 5-24](https://www.cere.dtu.dk/-/media/centre/cere/publications/phd-thesis/2013/negar_sadegh_2013.pdf#page=135) · [Reported envelope](https://www.cere.dtu.dk/-/media/centre/cere/publications/phd-thesis/2013/negar_sadegh_2013.pdf#page=142) |
| Measured fit VLE for initial parameter regression | Sadegh fit examples are Shen and Li (1992), 15.29 and 30 wt% at 40–100 °C, 1.1–2550 kPa CO₂ partial pressure, and Ma’mun et al. (2005), 30 wt% at 120 °C, 7.3–191.9 kPa CO₂ partial pressure. Ma’mun's journal article includes an MDEA series as well. Publisher reuse for tables is unresolved. | Start with the original measurements and their uncertainties. For an eNRTL reproduction trace membership against Zhang's actual tables before classifying a series. [Sadegh Table 5-24](https://www.cere.dtu.dk/-/media/centre/cere/publications/phd-thesis/2013/negar_sadegh_2013.pdf#page=135) · [Ma’mun et al., 10.1021/je0496490](https://doi.org/10.1021/je0496490) |
| Measured held-out VLE candidates | Moioli (Gases 6(1), 1, online 2025, CC BY 4.0), Tables 2–3, 30 wt% unloaded MEA. At 40 °C the reported loading and CO₂ partial-pressure ranges are 0.2032–0.8778 and 2–2060 kPa. At 100 °C they are 0.1699–0.6219 and 6–2298 kPa. The reported values involve gas-volume and EOS reductions and quoted pressure resolution. A further primary dataset, 10.1021/je301030z (2013, ACS copyright), contains 15 and 30 mass% at 313, 353 and 393 K, loading 0.1–1.3. Jou, Mather and Otto (1995) report 30 mass%, 0–150 °C and 0.001–20,000 kPa CO₂ partial pressure with different assays. | Freeze the later Moioli series as a held-out candidate relative to Zhang. Exclude its literature reprints and interpolations and preserve the authors' PR reduction and uncertainty. Pursue 10.1021/je301030z as a second independent series after checking rights and original tables. Jou is a plotted comparison outside Sadegh Table 5-24, but its use by Zhang still needs row-level review. Avoid adopting a pressure envelope from any single partial-pressure curve. [Moioli](https://doi.org/10.3390/gases6010001) · [10.1021/je301030z](https://pubs.acs.org/doi/10.1021/je301030z) · [Jou et al.](https://doi.org/10.1002/cjce.5450730116) |
| Measured heat of absorption | Kim and Svendsen (2007), nominal 30 wt% MEA at 40, 80 and 120 °C, calorimetry with loading steps about 0.03–0.07 mol/mol, ACS copyright. Kim, Hoff and Mejdell (2014), Appendix A Table A1-1, new measurements in 30 wt% aqueous MEA at 40, 80 and 120 °C on a modified calorimeter. The paper also contains 10 and 70 wt% at 120 °C in Table A1-2. Article license CC BY-NC-ND 3.0. | The 2007 MEA series is explicitly in Sadegh's fit. The 2014 newly measured series is a held-out candidate for both earlier publications. Resolve redistribution of extracted data and record each feed interval and pressure. Compare signed, interval-averaged heat per mole CO₂ absorbed to matched calorimetry, including gas enthalpy and dilution. Remove older comparison rows from the held-out set. [2007 article](https://doi.org/10.1021/ie0616489) · [2014 article](https://doi.org/10.1016/j.egypro.2014.11.154) |
| Measured species distributions | Böttinger, Maiwald and Hasse (2008), online NMR of the MEA and DEA systems over 293–353 K, loading to 1.1 across the systems. The study reports unloaded amine fractions 0.2 and 0.3 g/g. Verify the MEA run concentration directly from the primary tables before converting to the model basis. The neutral and protonated MEA peak represents their sum. Elsevier copyright. Wong, Shariff and Bustam (2016), in situ Raman, molality data for aqueous MEA 10–30 mass%, 303.15–323.15 K and 1–50 bar experimental pressure. RSC offers a supporting PDF and permissions process. The paper's Deshmukh–Mather curves are fitted results. | Böttinger is explicitly a held-out comparison in Sadegh §5.6.3.4. Its status against eNRTL must be checked against Zhang's NMR fit input. Use the 2016 measured Raman supplement as a candidate independent of both earlier fits. Check for overlapping runs with the group's 2015 paper and map unresolved peaks to combined observables. Obtain data rights, measurement calibration and per-run ranges before publishing fixtures. [Böttinger et al.](https://doi.org/10.1016/j.fluid.2007.09.017) · [Wong et al., 2016 and supplement](https://doi.org/10.1039/C5RA22926J) · [Wong et al., 2015](https://doi.org/10.1016/j.ijggc.2015.05.016) |
| Open archives for source verification | Searches for aqueous single-MEA equilibrium (P_{CO₂}), absorption heat and measured species distributions in Zenodo did not yield an applicable standalone dataset. Zenodo 10200790 is Gilardi et al., v1, CC BY 4.0, one PDF. The Aspen ELECNRTL blend is 15 wt% AP and 40 wt% PRLD, evaluated at 40–120 °C and 0.01–1 mol/mol loading. Zenodo 17208811 is Lago et al., v1, CC BY 4.0, small density and acoustic tables for nonaqueous MEA–CO₂ and DEA–CO₂ binaries up to 393 K and 70 MPa, with companion formulations under 17209074. | Reuse the HS3 regression and validation workflow as methodological evidence. Use the binary density/acoustic measurements only for a matching side-property/EOS study. Both archives fall outside the aqueous-MEA VLE, heat-of-absorption and species holdouts. [10200790](https://zenodo.org/records/10200790) · [HS3 publication](https://doi.org/10.1016/j.ijggc.2023.103911) · [17208811](https://zenodo.org/records/17208811) · [17209074](https://doi.org/10.5281/zenodo.17209074) |
| Independent reactive flash comparison under #286 | Start with a declared CO₂–H₂O range, without amine, anchored by the existing reduced carbonate and speciation paths. Skylogianni et al. (2020) Table 3 gives measured binary CO₂ solubility and Henry data including a water series near 298 K. Valtz et al. (2004) measured binary VLE at 278.2–318.2 K to 8 MPa. The existing PHREEQC checks constrain single-liquid chemistry. | Check both primary tables and rights, distinguish total versus molecular dissolved CO₂, specify the liquid and vapor fugacity and caloric reference, and generate independent flash fixtures. Test convergence, TP-to-PH round trips, endpoints and phase appearance/disappearance, material and energy closure and out-of-domain failures. [Skylogianni et al.](https://doi.org/10.1016/j.jct.2020.106176) · [Valtz et al.](https://doi.org/10.1016/j.fluid.2004.10.013) · [Shared aqueous path](aqueous-speciation.md) |
| Mongstad process evidence | Montañés, Flø and Nord (2017), CC BY 4.0, 2015 CHP campaign. Table 3 gives nominal 30 wt% MEA, absorber inlet 3.58–3.64 vol% CO₂ with water separately reported at 3.36–4.22 vol%, lean loadings 0.229–0.342, rich loadings 0.475–0.500 mol/mol and stripper bottom 116.6–121.8 °C. Case 1 calibrated the author's rate-based model. Other steady-state cases and transient data were used for process validation. Faramarzi et al. Table 12 gives baseline C3-4 at 0.01 barg CHP gas supply, 3.7 dry vol% CO₂ and 3.7 vol% water. This is roughly 1.01 bara at 1 bar ambient and a wet feed mole fraction of about 0.0356. Stripper overhead was 0.91 barg. That baseline reports 31 wt% lean MEA on a CO₂-free basis and 30 wt% including CO₂. Use the source basis for each run. | First process target is near-atmospheric dilute CHP absorber gas and about 1.9 bara stripper overhead. Confirm measured ambient and measurement positions before converting gauge pressures for a reproduced case. Include N₂ and O₂ and water vapor with documented partitioning and enthalpy. Prove native equilibrium-stage absorber and stripper cases separately with component and energy closure and a package/dataset/version reload. Use Mongstad's technique and case definitions for the later packed-column comparison. The facility's 13–14 vol% RFCC option, higher pressures, blends and impurities each require their own feed specification and validation. [Montañés et al., §3 and Table 3](https://doi.org/10.3390/en10101527) · [Faramarzi et al., Table 12](https://gassnova.no/app/uploads/sites/5/2022/04/Appendix.pdf#page=2) |

## Remaining numerical and integration gates

### First MEA process benchmark

Use the measured Mongstad CHP case C3-4 for the first 30 wt% loaded MEA
comparison. The loaded lean solvent is reported as 31 wt% MEA on a CO₂-free
basis. The gas supply is 59,430 Sm³/h at 29.8 °C and 0.01 barg, reported on a
15 °C and 101.3 kPa standard-volume basis. Its CO₂ content is 3.7 mol% dry,
or about 3.56 mol% wet after accounting for the reported water. The measured
lean feed is 57,434 kg/h at 37.0 °C. For a separate stripper replay, use the
60,775 kg/h rich feed at 110.7 °C and the 0.91 barg stripper top pressure.
Assuming 101.3 kPa ambient gives approximately 102.3 kPa absolute at the gas
supply and 192.3 kPa absolute at the stripper top. Test-day ambient pressure
is unavailable in the published case.
[Faramarzi et al., Appendix C, Table 12](https://gassnova.no/app/uploads/sites/5/2022/04/03-TCM-Verified-Baseline-Results.pdf#page=43)

| Published KPI | C3-4 target |
|---|---:|
| CO₂ capture from product flow | 83.4% |
| CO₂ removal by gas balance | 83.7% |
| Lean and rich CO₂ loading | 0.20 and 0.48 mol/mol MEA |
| Reboiler duty | 3,323.06 kW |
| Specific reboiler duty on product CO₂ | 3.62 GJ/t |

Using the printed gas rates gives 99.67% carbon closure between the measured
product and gas-side removal. The rounded liquid flow, composition and
loadings imply 3,476 kg/h solvent-side uptake, 4.76% above the gas-side
3,318 kg/h removal. An independent IF97 estimate from the reported steam
and condensate conditions gives 3,321.74 kW. These reconstructed values
check the feed and measurement bases. Keep the published discrepancies
when assessing model predictions. With duty prescribed, compare the
calculated stripper loading and product. For an independent duty comparison,
specify the desired regeneration and condenser boundary instead.
[Faramarzi et al., §§5–6 and Appendix C](https://gassnova.no/app/uploads/sites/5/2022/04/03-TCM-Verified-Baseline-Results.pdf#page=38)

Jensen's PhD thesis Paper 1 uses 35 wt% MEA with biogas and specifies 98%
capture. It supplies a subsequent flowsheet comparison at a different feed
basis. C3-4 is the initial measured target for the 30 wt% package. The packed
equipment comparison also depends on mass transfer and heat integration.
[Jensen, Paper 1 Table 1](https://backend.orbit.dtu.dk/ws/portalfiles/portal/340739254/1-s2.0-S2772656823000581-main.pdf#page=4)

Run the reduced eNRTL stage comparison with
`cargo run --release --locked -p thermo-solvers --example mongstad_mea_stage`.
The 37 °C isothermal absorber stage gives 82.25% gas-side CO₂ removal and
0.4639 mol/mol rich loading, compared with 83.7% and 0.48 mol/mol measured.
This uses 31 wt% unloaded MEA and treats N₂ and O₂ as insoluble.
An independent stripper energy balance uses measured product CO₂, water
content, reflux and stream temperatures as inputs. With the liquid
inventories closed on that basis it calculates 0.2104 mol/mol lean loading
and 3.131 MW heat input, 5.8% below the measured 3.323 MW. This comparison
checks the enthalpy model with fixed separation. It includes the reflux
and overhead sensible and latent heats and assumes negligible MEA carryover.
For the resulting lean liquid, the calculated volatile fugacities sum to
193.85 kPa at the sump temperature and 222.89 kPa at the reported reboiler
solution temperature. The two measured temperatures represent different
process locations. The source supplies a 192.3 kPa estimated absolute
overhead pressure.
At 121 °C and the published top pressure, a single equilibrium flash of
the rich feed gives 0.2385 mol/mol liquid loading and 2,983 kg/h vapor CO₂.
Its calculated heat input from the inlet equilibrium state is 7.29 MW.
Specifying the measured 3.323 MW heat input instead gives 117.87 °C,
0.2907 mol/mol liquid loading and 2,328 kg/h vapor CO₂.
That flash lacks the packed stripper's countercurrent vapor and reflux,
which limits comparison with the measured 3.32 MW reboiler duty. A
two-stage trial at the measured column temperatures and common top
pressure failed to close its vapor recycle. The stage test checks component
closure and the TP-to-PH round trip. Akula's
doctoral dissertation uses the same measured case in Tables 47–48.
[Native stage model](mixed-enrtl-status.md#reduced-mea-capture-screening-model) ·
[Akula dissertation](https://researchrepository.wvu.edu/etd/11370/)

### Temperature-specified shortcut across two pilot plants

Run `cargo run --release --locked -p thermo-solvers --example mea_pilot_shortcut`.
The comparison uses Mongstad C3-4 and the 30 wt% MEA campaign at Lysekil from
Biermann's PhD thesis, Paper II. Lysekil A-004f is the base-case run with both
measured loadings. C-001a is a lower solvent circulation run from the
capture-rate series. The latter reports capture and duty but omits loadings.
Use the individual run's measured loaded MEA mass fraction. In Lysekil it
varies during the nominal 30 wt% campaign. The reported Lysekil duty is
corrected for heat losses. The Lysekil gas volume is interpreted at 0 °C
and 101.325 kPa, consistent with the design-run flow conversion in Paper
II, Table 6, and the reported CO₂ product rate and capture on the two
runs. Ambient pressure is assumed to be 101.325 kPa for the
Lysekil gauge conversions.
[Biermann thesis, §6.1.2 and Paper II](https://research.chalmers.se/publication/531680/file/531680_Fulltext.pdf) ·
[Paper II, §2.3](https://doi.org/10.1021/acs.iecr.2c02205) ·
[Supporting information, Tables S.3–S.4](https://acs.figshare.com/articles/journal_contribution/21133109)

The shortcut estimates lean loading at the stripper pressure from the
bubble condition at the measured hot lean temperature. It uses the sump
outlet stream at Mongstad and the reboiler reading at Lysekil. Two
countercurrent equilibrium stages use either the measured lean inlet and
rich outlet liquid temperatures or the means of the measured temperatures
in the upper and lower halves of the packing (`--packing-temperatures`).
Liquid and vapor transfers are iterated until the streams agree.
The combined absorber component balance must close to relative `1e-8`.
The regenerator releases the CO₂ removed in the absorber. It uses the
rich liquid's water activity at the measured overhead temperature to
estimate stripping steam, then condenses
part of that steam at the measured condenser outlet temperature. The
enthalpy balance predicts reboiler duty. The regenerator uses negligible
MEA in the overhead. Water and MEA can be added to reconcile the
regenerator outlet with the specified lean circulation. The temperature
boundaries include the effect of the plant's heat recovery, with the
measured rich stripper feed temperature as an input. The absorber
represents the noncondensable carrier gas with insoluble nitrogen.

The calculation uses the same reduced eNRTL parameters in both plants.
Capture, lean and rich loadings, reflux and duty are outputs. The
temperature-specified runs give the following comparisons.

| Pilot case | CO₂ capture, calculated / measured | Reboiler duty, calculated / measured (kW) | Specific duty, calculated / measured (MJ/kg CO₂) |
|---|---:|---:|---:|
| Mongstad C3-4 | 98.28% / 83.7% | 3236.55 / 3323.06 | 3.009 / 3.62 |
| Lysekil A-004f | 90.23% / 88.6% | 122.70 / 119.60 | 3.751 / 3.76 |
| Lysekil C-001a | 66.05% / 61.1% | 85.60 / 81.90 | 3.364 / 3.41 |

With the inlet and outlet temperatures, the Lysekil heat-load estimates
are within 5% of both measurements. Mongstad's specific duty differs by
17% because of the capture error even though its reboiler load is close.
The predicted lean and rich loadings are 0.1924 and 0.5044 at Mongstad,
compared with 0.20 and 0.48. They are 0.1899 and 0.5236 at Lysekil A-004f,
compared with 0.17 and 0.51. The maximum relative absorber component
residual across the three runs is `1.5e-9`.

Using mean packing temperatures changes the three capture estimates to
95.82%, 77.20% and 57.77%, respectively. This improves the low-circulation
Lysekil comparison and underpredicts the Lysekil base case by 11.4
percentage points. The sensitivity is principally in absorber capture.
The regenerator balance can be used with either a specified reflux or
an estimate from the overhead water fugacity. Interpreting the capture
number as a packed-column prediction requires a separate gas–liquid
transfer model and absorber validation. Biermann and coauthors assessed
packing and transfer assumptions against measured temperature profiles
in their rate-based Aspen model because the pilot packing specification
was confidential. [Paper II, §3.2.2](https://doi.org/10.1021/acs.iecr.2c02205)

For a separate Mongstad operating-point comparison, use one absorber
stage at 37.0 °C and the measured reflux of 1,227 kg/h. With lean loading
still estimated by the bubble condition, the predicted capture is 84.36%
and the predicted reboiler load is 3,176.96 kW, or 3.441 MJ/kg CO₂. This
equipment simplification was selected after comparing the stage variants
and has been checked at C3-4. The Lysekil results use the same liquid
thermodynamics with two stages and calculated reflux. These comparisons
support using the equilibrium and caloric model for benchmark studies
with explicit equipment assumptions.

The operating-point benchmark accuracy is accepted for these studies.
Across the three selected comparisons, the largest reboiler duty
deviation is 4.52% relative and the largest capture deviation is 4.95
percentage points. These are observed deviations for the specified
equipment assumptions. Capture at the lower-circulation Lysekil point
differs by 8.1% relative. The benchmark acceptance applies to known
operating points with these inputs and equipment assumptions.

### Package work

The **Aqueous MEA capture** property package is available as an experimental
flowsheet selection. It requires water, monoethanolamine, carbon dioxide,
nitrogen and oxygen. Its serialized identifier is `Reactive-MEA`. The
standalone `Amine` pressure screen remains available separately.

The package uses six-species eNRTL for the reactive liquid and ideal vapor.
Nitrogen and oxygen stay in the vapor. TP and PH use 7–210 kPa absolute.
Amine-free vapor can be evaluated from 283.15 K. The liquid branch covers
303.15–403.15 K, 20–40 wt% unloaded MEA and 0–0.60 mol CO₂/mol MEA. The
[liquid volume correlation](../data/source-extracts/reactive-mea-volume-v1.md)
provides a consistent Gibbs pressure correction for fugacity and calorics.
PS, saturation searches, transport and amine-free water condensation are
unavailable. The reduced reaction network has no hydrogen ion for pH.

The [lean solvent valve](../examples/reactive-mea-valve.flowsheet.json) tests
component and energy closure and project reload. Apparent mole fractions
remain the stream balance basis. The liquid result also stores true species
amounts per apparent liquid mole, native log activities and CO₂ loading.
The split solver uses a `2e-9` log-fugacity residual limit and the PH
inverse uses a `1e-10` scaled energy residual limit.
The [homogeneous liquid](../examples/reactive-mea-liquid.json) and
[wet flue gas flash](../examples/reactive-mea-flue-gas-tp.json) run in the CLI.

#### Desktop pilot benchmarks

Mongstad CHP C3-4 and Lysekil A-004f and C-001a are pending a complete
flowsheet solve with the experimental **Aqueous MEA capture** package.
The [pilot comparisons above](#temperature-specified-shortcut-across-two-pilot-plants)
use temperature-specified contacts and a regenerator balance. The desktop
KPI comparison needs capture, reboiler duty, specific duty, and both
solvent loadings from a solved absorber and stripper. Specific duty is in
GJ/t CO₂, numerically equivalent to the MJ/kg CO₂ used above.

- Both [equilibrium-stage column solvers](a17-columns-stages.md) ask the
  property package for its saturation temperature interval before stage
  initialization. Reactive-MEA returns `UnsupportedCapability` for that
  request. The absorber also needs stage equations that allow exactly zero
  liquid nitrogen and oxygen. Its current equilibrium residuals use the
  logarithms of each active component's mole fractions in both phases.
- The reboiled stripper additionally needs bubble-point initialization and
  a supported overhead condensation and reflux calculation. Reactive-MEA
  has neither a bubble-point search nor amine-free water condensation.
  At Mongstad's reported reboiler solution temperature of 125.1 °C, the
  existing C3-4 rich-feed flash test also encounters the 40 wt% unloaded
  MEA limit as water vaporizes.
  [Faramarzi et al., Appendix C, Table 12](https://gassnova.no/app/uploads/sites/5/2022/04/Appendix.pdf#page=3)
  [#287 tracks equilibrium-stage absorber and stripper qualification](https://github.com/alexdamps-stack/engineering-property-estimation/issues/287).
- Lysekil A-004f and C-001a report rich stripper inlet pressures of 1.45
  and 1.36 barg, about 246 and 237 kPa absolute at 101.325 kPa ambient.
  Both are above the package ceiling of 210 kPa. The reported stripper
  pressure itself is about 191 kPa absolute. A model using a boundary at
  column pressure needs to document where it represents the rich feed.
  C-001a has no published lean or rich loading. Show those measurements as
  unavailable when a calculated comparison is possible.
  [Biermann et al., Supporting Information, Tables S.3–S.4](https://acs.figshare.com/articles/journal_contribution/21133109)
- Use an **equilibrium-stage absorber** label for the eventual desktop
  cases while [#288 tracks reactive mass transfer in packed columns](https://github.com/alexdamps-stack/engineering-property-estimation/issues/288).

#### Broader package qualification

1. Choose a matched liquid/vapor formulation and license-clear versioned dataset. A faithful Zhang reproduction requires mixed-solvent multielectrolyte eNRTL, its standard-state conversion and full interactions, and PC-SAFT vapor. An alternative source candidate is Akula et al. with modified symmetric eNRTL, simplified chemistry, a separate Henry mixing rule and analytical excess enthalpy. Its values and fitting set belong together. Match the method, parameterization and standard states before comparing or implementing mixing and reaction calorics. [Akula et al. and supporting appendices A–E](https://doi.org/10.1002/aic.17935)
2. Verify activity derivatives, Gibbs–Duhem, enthalpy from the same potential, neutral gas and solvent standard states across phase transfer, and a full apparent-to-true inventory map. Extend TP with phase stability and a shared closed-reactive liquid solver inside the flash. Extend PH over the qualified T interval and a common phase enthalpy reference. Finish non-amine checks and held-out MEA VLE, calorimetry and speciation with tolerances fixed before comparison.
3. Qualify stage and flowsheet/component closure to relative `1e-8` and scaled energy closure to `2e-9` across the intended expanded domain. Extend TP-to-PH and project round-trip checks before promoting the package. [Property model requirements](property-model-requirements.md)
4. Run hosted `Rust CI` on Windows and Ubuntu, with formatting, workspace Clippy/tests and documentation. Run its `Independent Clapeyron numerical check` with Julia 1.11.7. That standard check runs existing reference suites and invokes Rust test builds. It does not provide an MEA experimental benchmark. [CI workflow](../.github/workflows/ci.yml) · [Clapeyron workflow](../.github/workflows/clapeyron.yml)
