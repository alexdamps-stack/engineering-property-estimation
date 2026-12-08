# Specified slurry separation, washing and drying

The Solids palette offers five models for prescribed operating points. Equipment rating remains open pending matched geometry, operating conditions, liquid properties and separation or drying data.

| Unit | Input specification | Outlet accounting |
|---|---|---|
| Hydrocyclone (#199) | Dry solids recovery and liquor recovery to underflow | The dry split applies to each constituent and size bin. Feed free liquid and retained liquid are pooled and leave as free liquor in both outlets. |
| Rotary vacuum filter (#201) | Dry solids recovery and wet-basis cake liquor fraction | Captured particles retain mixed liquor. The remaining liquor and escaped solids go to filtrate. |
| Centrifuge (#204) | Dry solids recovery and wet-basis cake liquor fraction | Captured particles retain mixed liquor. The remaining liquor and escaped solids go to centrate. Leave the power port open for this model. |
| Solids washer (#211) | Wet-basis cake liquor fraction for one perfectly mixed stage | Cake liquor, free feed liquor and particle-free wash liquid fully mix. Cake retains a share, and the rest leaves as spent wash. |
| Dryer (#209) | Fraction of retained water evaporated and a common outlet temperature | Water removed from the cake enters the vapor outlet. Other retained components stay in the cake. The calculated duty includes evaporation and sensible heating or cooling. A calculated heat source can carry that duty. |

For dry cake mass flow D and a wet-basis liquor fraction w, the retained mass flow is D × w / (1 − w). Specify a fraction below 100% and supply sufficient liquid. The cake liquor contains every pooled liquid component in its mixed proportion. Each captured particle population receives liquor in proportion to its dry mass. The wet separators and washer are adiabatic at the lowest flowing fluid pressure and use the selected package to find a common outlet temperature. Feed liquor and equilibrated outlet liquor must be single liquid phases within the package's evaluable domain. Dryer inlet and outlet gas must be single vapor phases, with any remaining cake liquor liquid. A two-phase exhaust or insufficient liquor causes an explicit solve failure.

The solver balances each free-plus-retained component in these five units and each dry constituent by population and size bin. Other particle units and the generic Balance block report retained liquor by population. A Balance block spanning a stream-to-cake or cake-to-gas transfer therefore shows those inventory changes separately. Stream inspection shows retained mass by component. The Dryer results show its calculated duty.

## Reacting purge-treatment projects

Open [Standard](../examples/stress-tests/calcium-looping-purge-standard.flowsheet.json) or [Tight](../examples/stress-tests/calcium-looping-purge-tight.flowsheet.json) and solve. The hot purge from the original calcium-looping circuit goes to a slurry mixer, hydrocyclone, rotary filter, centrifuge, washer, then dryer. A divider returns 45% of spent wash liquor to the wash mixer. Results include calcium reactions, reverse water-gas shift, sorbent and process-gas returns, and the additional wash liquor return.

The purge train treats its calcium constituents as inert during liquid contact. Hydration and other solid–liquid reactions, dissolution, precipitation and drying kinetics are outside the modeled scope. Tight mode uses more slurry makeup water to keep its larger hot purge in the liquid domain.

| Mode | Nominal slurry makeup | CO product goal | Final cake water goal | Hydrocyclone dry recovery | Dryer evaporation |
|---|---:|---:|---:|---:|---:|
| Standard | 55 mol/s | ≥98 mol% | ≤14 wt% | 94% | 60% |
| Tight | 180 mol/s | ≥99 mol% | ≤3 wt% | 98% | 90% |

The nominal flue-gas feed is 100 mol/s. For the 75 and 125 mol/s runs, scale the fresh hydrogen, sorbent, slurry and wash water, and dryer nitrogen by the same factor. Inspect dry mass recovery on the hydrocyclone, retained water on Finished cake, and the CO fraction on Purified product. Save a copy, reopen it, and solve again after changing the evaporation fraction.

| Nominal result | CO product | Final cake water | Wash liquor return | Dryer duty |
|---|---:|---:|---:|---:|
| Standard | 98.6109 mol% | 13.4615 wt% | 8.53110 mol/s | 52.293 kW |
| Tight | 99.4095 mol% | 2.4390 wt% | 13.29564 mol/s | 238.894 kW |

Both modes meet their respective grades at all three feed rates. The plant balance includes the signed generation from the three calcium reactions and reverse water-gas shift. Rounding in the upstream calcium model's solid molecular weights gives a net generation mass below 0.2 ppm of fresh input on these cases.

## Verification

- The independent filter material balance starts with 0.4 kg/s dry solids and 1 kg/s of liquor containing 20 wt% methanol. At 75% solids recovery and 25 wt% wet-cake liquor, the cake contains 0.08 kg/s water and 0.02 kg/s methanol. The filtrate carries 0.72 kg/s water and 0.18 kg/s methanol.
- The independent mixed-wash balance starts with 0.4 kg/s dry solids, 1 kg/s of liquor containing 20 wt% methanol and 1 kg/s fresh water. At 20 wt% cake liquor and 40% return, the cake retains 0.09 kg/s water and 0.01 kg/s methanol. The return carries 1.14 kg/s water and 0.126667 kg/s methanol. The purge carries 1.71 kg/s water and 0.19 kg/s methanol.
- The isothermal dryer test evaporates 0.005 kg/s of water at 25 °C into dilute nitrogen. The IAPWS-95 tabulated latent heat of 2441.7 kJ/kg gives a 12.2085 kW estimate. The PR package predicts 12.6749 kW including the isothermal change in gas composition, 3.82% higher. [NIST/IAPWS-95 steam tables, Table 1](https://tsapps.nist.gov/publication/get_pdf.cfm?pub_id=906704#page=5)

Run the cases and desktop acceptance from the repository root.

```sh
cargo test --locked -p flowsheet-core -p flowsheet-project --lib --tests
cargo test --locked -p flowsheet-project --test slurry_cases --test particle_feeds --test dry_collection_cases -- --nocapture
cargo test --locked -p thermo-desktop --test ui slurry_project_edits_solves_inspects_saves_and_reopens_in_desktop
cargo test --locked -p thermo-desktop --test ui every_palette_entry_places_its_unit_kind
cargo test --locked -p thermo-desktop --test ui solids
cargo test --locked -p thermo-desktop --test ui dry_collection_project_shows_method_inputs_and_solves_from_desktop
julia --project=validation/julia validation/julia/check.jl
```

The WSL workspace build passed the Rust suites, the desktop harness checks and the native executable's `--self-test`. Julia 1.11.7 regenerated and matched all six locked Clapeyron fixtures. The existing ignored water–butanol comparison against experiment is documented in [VLLE status](vlle-status.md).
