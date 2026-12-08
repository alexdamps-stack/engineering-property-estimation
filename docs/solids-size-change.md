# Solid size change and KCl crystallization evidence

## Specified crusher

The #207 crusher applies a single-pass mass transfer matrix to each dry constituent independently. The inlet particle mesh must match the specified edges. Each row gives the fractions of its parent class delivered to each daughter class. Rows sum to one within 1e-10, and entries for daughters larger than their parent are zero. The diagonal retains mass in the parent class. The unit preserves each population's dry composition, temperature, and enthalpy, and passes its free carrier through. Use dry feed and leave the power port open.

The offline three-bin test checks daughter masses of 6, 6.5 and 2.5 kg/s for a 15 kg/s constituent, and 4, 5 and 1 kg/s for a second, 10 kg/s constituent. This verifies conservation and the orientation of the matrix. Material and machine-specific breakage prediction, power, and geometry design remain unqualified.

## Calibrated dolomite jaw crusher

The same native unit offers **Calibrated jaw gradation** for the reference
double-toggle jaw and prepared 16–25 mm Jaźwica dolomite feed. Interpolation
covers closed-side settings of 5.9–8.5 mm at six measured sieve apertures. The
held-out 6.5 and 7.9 mm settings gave maximum cumulative passing errors of
1.60 and 1.29 percentage points against a 3-point limit. The setting controls
gradation in the reference machine. Throughput, power and scale-up require
separate evidence. [Calibration, source data and native setup](../validation/solids/size-change-evidence/README.md#jaw-crusher-gradation-re-rating)

## Constant-kernel granulator

The #210 granulator accepts one dry, single-constituent population with one occupied seed class and an explicitly specified seed diameter. It uses plug-flow contact at the calibration seed number concentration, with compact agglomerates and volume addition. Enter the observed surviving particle count ratio `r_c` at contact time `t_c`. The fitted exposure rate is `(1/r_c - 1)/t_c`. A rating uses the specified time `t`, and design for count ratio `r` solves `t = (1/r - 1)/rate`. The design calculation calls the same rating for its product mesh.

Enter positive contact times and count ratios strictly between zero and one.

For clusters of `k` seeds, the diameter is `d_0 × k^(1/3)` and the mass fraction is `k × r^2 × (1-r)^(k-1)`. The implementation integrates this distribution at the user-specified diameter edges. It reports the time and count ratio, and the stream results report the class masses. Extend the upper edge if its unresolved mass fraction exceeds 1e-10. Smaller tails are assigned to the last bin for closure. Size-changing units audit total dry mass by constituent and population. Other units and recycle convergence continue to check individual classes. [Scott's exact constant-kernel population balance](https://doi.org/10.1175/1520-0469%281968%29025%3C0054%3AASOCDC%3E2.0.CO%3B2)

The offline mesh check independently sums discrete cluster masses and compares every bin on eight nested meshes. It also checks that the mass-weighted diameter estimated using bin midpoints converges to within 0.1% of the exact cluster-diameter moment. The case inputs use synthetic calibration points. Physical granulation equipment, scale-up, changes in seed concentration, binder or moisture effects, porosity, growth, attrition, and residence-time distributions remain unqualified. The design output is a contact time at the stipulated calibration concentration. Sizing hardware requires separate data.

The glass-bead batch comparison rejected the physical constant-kernel
prediction. The maximum held-out diameter mean and standard deviation errors
were 68.6 and 66.4 µm against limits of 25 and 30 µm, respectively.
[Experimental conditions and residuals](../validation/solids/size-change-evidence/README.md#glass-bead-fluidized-bed-granulation)

## Binary KCl and water

The standalone model interpolates measured saturation mass fractions for anhydrous KCl in pure water over 298.15–356.33 K near ambient pressure. The 298.15 K knot is the 26.46 mass% observation of reference 7 in SDS 47 Table 2. The remaining six knots are from the experimental column of Potter and Clynne Table 1. The offline check holds out the 313.15 and 333.15 K observations from SDS 47 reference 3. It tests a water-conserving cooling yield against the independent concentration measurements. [USGS observations](https://pubs.usgs.gov/publication/70162702) · [IUPAC-NIST critical evaluation and source references](https://srdata.nist.gov/solubility/IUPAC/SDS-47/SDS-47.pdf)

The [source extract](../data/source-extracts/kcl-water.json) retains the original table units and identifies the measurements used for the offline comparison.

The heat calculation applies to precipitation from an already cooled, near-saturated binary solution at 298.15 K. It subtracts inlet solution excess enthalpy from the saturated outlet solution excess enthalpy. The reference is pure water and crystalline KCl at 298.15 K, so the water and pure-solid contributions cancel at equal temperature. Kilday supplies the infinite-dilution term, and Parker's apparent molal enthalpies supply the concentration correction up to 5 mol/kg water. The calculation is checked against separate arithmetic using those calorimetric data. Direct heat measurements on a crystallizing slurry and the sensible duty of cooling concentrated feed still need qualification. [NBS dilution calorimetry, Table XV A](https://doi.org/10.6028/NBS.NSRDS.2) · [NBS solution calorimetry](https://pmc.ncbi.nlm.nih.gov/articles/PMC6756264/)

At 298.15 K, 1 kg/s of water with 0.372755 kg/s of dissolved KCl yields 0.012951 kg/s of crystals and 0.359804 kg/s of dissolved KCl. The calculated isothermal precipitation releases 2.365 kW. With the example's two seed classes and 0.1 kg/s of dry seed, the same yield increases the representative diameters by 7.382 µm.

The independent Archer Hess calculation gives −2.386 kW at the native case's liquid endpoints of 5.000000 and 4.826283 mol/kg water. At the reference fixture's stipulated 5.000 and 4.825 mol/kg endpoints, the package and Archer calculations give −2.383 and −2.403 kW respectively. These are matched-composition material enthalpy comparisons within a 1% engineering comparison tolerance. The native equilibrium yield uses the measured saturation mass fraction separately from the enthalpy comparison. The evidence does not establish a measured slurry or jacket duty. The Lopes fixed-activity run-mean growth data at 303–313 K do not qualify the geometric allocation at 298.15 K or support transient growth during cooling. [Independent caloric and seeded-growth evidence](../validation/solids/crystal-evidence/README.md)

The [native crystallizer example](../examples/kcl-brine-crystallizer.flowsheet.json) uses the KCl-Brine package. At 298.15 K and 100 kPa, enter 4.5–5.0 mol dissolved KCl per kg water. The package carries an already-cooled metastable liquid feed above saturation. The crystallizer sends the mother liquor and dry crystals to the slurry outlet. The vapor port has zero flow and no state. The signed duty is calculated from outlet minus inlet enthalpy on the common water-liquid and crystalline-KCl reference. A negative duty is heat released.

Dry KCl seed inventory can carry through unchanged while new crystals form a separate bulk population. With sized seed growth selected, the unit instead apportions the equilibrium yield by compact crystal volume. This preserves seed count and applies a common diameter increase to the representative sizes and mesh edges. Unsaturated feed without dry crystals passes through, and feed with dry crystals below saturation requires a dissolution model.

The two-class benchmark checks the volume and mass balance. Published seeded KCl measurements report a small seed-size effect in a steady fluidized bed and a residence-time effect on growth rates. KCl growth rates, size-dependent kinetics, nucleation, dissolution, and crystallizer equipment design remain unqualified. The example verifies a phase transition and energy balance. It has no chemical reaction or material recycle and is outside the reacting stress-test suite. [Pure-water KCl fluidized-bed measurements](https://scholar.tecnico.ulisboa.pt/records/56440bcb-4eb3-4a2c-a40e-75b3cdcc3ab9)

## Native stress cases

Open [Sized Standard](../examples/stress-tests/calcium-looping-sized-standard.flowsheet.json) or [Sized Tight](../examples/stress-tests/calcium-looping-sized-tight.flowsheet.json). The cyclone catch feeds the crusher and then the agglomerator. The test crosses 75, 100 and 125 mol/s fresh flue gas with both existing product grades, and checks reaction generation, both recycles, crusher and granulator dry mass and energy, and rating at the designed contact time. The desktop test opens the standard case, inspects the two specification forms, solves, saves, closes, reopens and resolves the saved case.

```sh
cargo test --locked --offline -p flowsheet-core --lib size_change
cargo test --locked --offline -p thermo-models --test kcl_water
cargo test --locked --offline -p flowsheet-project --test crystallizer_cases
cargo test --locked --offline -p thermo-desktop --test ui kcl_crystallizer_opens_solves_saves_and_resolves_in_desktop
cargo test --locked --offline -p flowsheet-project --test dry_collection_cases sized_reacting_cases_close_at_three_rates_and_rerate_at_design_point
cargo test --locked --offline -p thermo-desktop --test ui solid_size_change_project_opens_solves_saves_and_recalculates_in_desktop
```
