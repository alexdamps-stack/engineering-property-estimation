# Dry particulate collection

The desktop Solids palette includes **Cyclone** (#198), **Baghouse filter** (#200) and **Electrostatic precipitator** (#205). Each has one material inlet, a gas outlet carrying all free gas and the uncaptured fines, and a dry-solids outlet carrying the catch. Results show overall and constituent recovery, grade by bin, the three size distributions, gas pressure drop and actual-volume dust concentration. Cyclone results also show inlet velocity. A dust-free gas feed gives zero fines and undefined recovery. The figures in the dry-solids outlet represent zero carrier gas and no hopper leakage.

Enter dry particle masses on a size mesh. The gas entering and leaving the collector must be a single vapor phase with finite, positive flow and package properties inside the computational domain. The gas pressure loss is applied using the package's isenthalpic PH operation. Each dry size class is conserved separately, with the original dry-solid temperature and sensible enthalpy retained in both outlets. Dust concentration is the dry mass rate divided by actual gas volume at the corresponding port. Convert to the required reference-volume, dry-gas or oxygen-corrected basis separately for comparisons with emissions limits.

## Cyclone screening rating

Specify the body and gas outlet diameters, rectangular inlet height and width, vortex finder immersion, total height, cylinder height, dust outlet diameter, and dynamic gas viscosity at inlet conditions. The property package supplies the gas state, density and actual gas volume. The particle density comes from the constituent property record and must exceed the gas density. Size is interpreted as spherical volume-equivalent diameter. Each bin uses its arithmetic midpoint. The configuration is a tangential, reverse-flow cyclone with a narrowing cone and no inlet vanes.

The Leith–Licht grade uses Dirgo and Leith's geometry factor, capped natural vortex length, Alexander exponent and modified inertia. The Shepherd–Lapple pressure model multiplies inlet dynamic pressure by `16 a b / De²`. The implementation screens for inlet velocity 5–25 m/s, gas temperature 273.15–450 K, inlet dust loading at most 1 g/m³, positive geometry factor, vortex termination in the cone and vortex exponent in [0, 1). These limits bound the software calculation. Experimental data within that envelope remain sparse. The equations omit rebound, re-entrainment, clustering, slip correction and dust-loading effects. [Independent equations, input bases and source locators](../validation/solids/references/README.md)

| Comparison | Result |
|---|---|
| Independent grade and pressure calculations | Rust reproduces the locked Python fixture for the Dirgo–Leith grade points, pressure points, and synthetic gas-rate and inlet-size sweeps. The regression uses the fixture's 1e-12 absolute and 1e-10 relative tolerances. |
| Ambient Stairmand oil mist | Maximum Leith–Licht grade miss is 0.402 against a 0.10 absolute screen. At 15 m/s Shepherd–Lapple gives 869.73 Pa against 785 Pa measured, a 10.79% miss against a 10% screen. The maximum relative pressure miss across five rates is 15.56%. |
| Dry fly ash, standard-roof Stairmand | The unadjusted pressure calculation gives 385.28 Pa at 10 m/s and 1113.46 Pa at 17 m/s, compared with 440 Pa and 1180 Pa. The 10 m/s point misses the 10% screen and the 17 m/s point passes. The nominal loading of 10 g/m³ exceeds the declared software envelope. The pressure comparison exercises the equation in isolation. |
| Dry Hurricane_MK pilot | The independently evaluated Smolik bulk loading correction passes four held-out emitted-fines and bulk-recovery comparisons. It uses a measured anchor for each dust at the same reported gas rate. Exact pilot geometry and numeric size-grade arrays are unavailable. Smolik remains a bulk-only comparison. |

Predictive dry-cyclone qualification is open. It requires a matched test with run-level gas properties, geometry, inlet loading, size basis and size-resolved inlet and outlet measurements plus differential pressure at defined taps. The oil-mist data use optical count grades and nominal gas properties. The fly-ash pressure points lack the matching measured grade curve and particle density. The warm flue-gas projects use an assumed viscosity and synthetic particle properties. [Locked observations and screening outcomes](../validation/solids/references/README.md)

## Baghouse and ESP specifications

Enter the ascending mesh edges, one captured mass fraction per bin, and the gas pressure loss in Pa for the intended operating point. Each flowing population must use the specified mesh. The grade defines the class mass split directly. The specified drop applies independently of the grade and must leave positive absolute outlet pressure. Both checks are covered separately in the reacting projects through class mass, pressure and energy closure. For rate or process changes that affect the real equipment, supply a new grade and drop appropriate to the new operating point.

| Equipment | Grade data required | Pressure data required | Predictive model status |
|---|---|---|---|
| Baghouse | Matched inlet/outlet size grades for the media, dust, air-to-cloth ratio, cake state and cleaning cycle represented by the input. | Measured gas-path loss at matching flow and cake condition, with the tap boundary stated. | Fabric/cake resistance and cleaning-cycle rating await grade and resistance data. [EPA fabric-filter design chapter](https://www.epa.gov/sites/production/files/2020-10/documents/cs6ch1.pdf#page=14) |
| Dry ESP | Matched grades for the same fields, gas flow and dust resistivity, with a stated rapping condition. | Measured gas-path loss at matching volumetric flow and the same inlet/outlet tap definitions. | Migration, re-entrainment and pressure-loss rating await independent data. The legacy power port must be left open in the specified method. [EPA ESP operation and maintenance manual](https://nepis.epa.gov/Exe/ZyPURL.cgi?Dockey=20008QN4.TXT) |

The equipment drawings reuse ISO 10628-2 X2618, X8022 and X8125, traced from Steven Baltakatei Sandoval's source sheets under CC BY-SA 4.0. [Symbol catalog and attribution](design-reference/iso-10628/README.md)

## Reacting project checks

Open [Dusty Standard](../examples/stress-tests/calcium-looping-dusty-standard.flowsheet.json) or [Dusty Tight](../examples/stress-tests/calcium-looping-dusty-tight.flowsheet.json) and solve. The explicit calcium and utilization circuits carry the sorbent recycle and gas reject recycle. Stack conditioning takes the carbonator exhaust to 410 K. The **Fly ash challenge feed** adds 0.4 g/s of synthetic dry solids at the nominal 100 mol/s fresh flue rate. The challenge stream represents a prescribed particulate load at the stack cleanup inlet. The upstream bulk calcium stage has no particle entrainment calculation. The nominal particle edges are 0, 4, 16 and 48 µm. Standard uses dry mass fractions 20%, 35% and 45%. Tight uses 45%, 35% and 20%. Both profiles are synthetic.

| Case | Dry CO₂ in utilization feed, minimum | Treated stack fines, maximum at actual conditions | Baghouse grade and loss | ESP grade and loss |
|---|---:|---:|---|---|
| Standard | 95 mol% | 10 mg/m³ | 85%, 95%, 98% / 650 Pa | 55%, 75%, 90% / 140 Pa |
| Tight | 98 mol% | 1 mg/m³ | 94%, 98%, 99% / 950 Pa | 88%, 94%, 98% / 210 Pa |

At 100 mol/s, Standard gives 689.48 Pa cyclone loss, 25.33 mg/m³ cyclone outlet fines and 1.081 mg/m³ treated stack fines. Tight gives 511.42 Pa, 51.05 mg/m³ and 0.290 mg/m³, respectively. Across the three rates, treated stack fines range from 1.022 to 1.155 mg/m³ in Standard and 0.276 to 0.307 mg/m³ in Tight.

The project regression exercises both cases at 75, 100 and 125 mol/s, scales fresh ash, CaO and H₂ with flue rate, and checks dry CO₂ grade, escaped fines, per-bin ash closure, calcium and shift extents, signed gas generation and both flowing recycles. At a fixed gas rate and loading, an additional run shifts dust to the fine bin and checks that cyclone carryover rises independently of pressure drop. Save solved results, reopen and recalculate to compare the collector results. Editing a collector grade marks its saved result and downstream results stale.

```sh
python3 validation/solids/references/generate.py --check
cargo test --locked -p flowsheet-core --lib cyclone_matches_independent
cargo test --locked -p flowsheet-project --test dry_collection_cases -- --nocapture
cargo test --locked -p thermo-desktop --test ui -- dry_collection deferred_solids specified_solids
```
