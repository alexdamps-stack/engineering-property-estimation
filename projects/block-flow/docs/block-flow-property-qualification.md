# Block Flow & Sankey property qualification

Block Flow uses the selected process package for the temperature–pressure
flash and reports material energy as mass rate × mixture specific enthalpy.
Use absolute pressure, mole fractions on the selected component roster, and
one caloric reference throughout the material energy balance. The app marks
invalid or incompatible energy results and continues to report mass.

## Process packages

Each row gives the extent of the Block Flow evidence. Package input limits
and component catalogs can be wider than these cases. States outside the
listed evidence have no app qualification claim, even when the package
returns a value.

| Model | Block Flow qualification status for TP enthalpy | Evidence |
| --- | --- | --- |
| PR | Reference-checked cases with the fixture's mixtures and zero interaction matrix. User-provided parameters require separate validation. | [Clapeyron fixture](../../../validation/fixtures/clapeyron-v1.json) and [PR qualification](../../../validation/clapeyron-checks.md) |
| PR-BM | Reference-checked cases with the fixture's mixtures and zero interaction matrix. User-provided parameters require separate validation. | [Clapeyron fixture](../../../validation/fixtures/clapeyron-v1.json) and [PR-BM qualification](../../../validation/clapeyron-checks.md) |
| SRK | Formulation checked for methane vapor at 298.15 K and 4 MPa. Mixtures and other phases have no independent Block Flow qualification. | [Independent volume and departure calculation](../crates/block-balance/tests/properties.rs) |
| NRTL-IG | Reference-checked methanol–water TP cases at the temperatures, pressures and mole fractions in the fixture, using the embedded parameters. | [NRTL fixture](../../../validation/fixtures/nrtl-v1.json) and [A6 qualification](../../../docs/a6-status.md) |
| Aqueous-Henry-IG | Formulation checked for dilute nitrogen in water at 300 K and 101.325 kPa. The water–nitrogen split case checks phase handling. Experimental qualification is pending. | [Aqueous Henry status](../../../docs/aqueous-henry-status.md) and [adapter checks](../crates/block-balance/tests/properties.rs) |
| GERG-2008 | Reference-checked for the first dry mixture TP case in the equilibrium fixture using the embedded data. Other app states use the package's declared limits and upstream evidence. | [GERG equilibrium fixture](../../../validation/fixtures/gerg-equilibrium-v1.json) and [A13 qualification](../../../docs/a13-status.md) |
| EOS-CG-2021 | The enthalpy difference is reference-checked between the two states of the first EOS-CG unit case. Absolute enthalpy and the wider mixture domain have no independent Block Flow qualification. | [Package operations fixture](../../../validation/fixtures/package-operations-v1.json) |

## Utility services

The app evaluates the supply and return states for each service. It calculates
duty from a specified nonnegative utility mass rate or infers utility mass rate
from a known duty. For inference, the enthalpy change must be nonzero and the duty
must agree with the transfer direction. Supply and return use the same mass and
caloric basis. Humid air uses kg of dry air and reports a separate condensate rate
when the constant-pressure cooling calculation produces a drain.

| Service | Supported supply and return domain | Upstream qualification evidence |
| --- | --- | --- |
| LP steam, MP steam, HP steam | Site-defined headers share IF97 bounds of 1–16,000 kPa and 273.16–1073.15 K. Supply accepts saturated vapor, wet steam with quality strictly between 0 and 1, or superheated vapor. Return accepts those steam states, saturated condensate, or TP. | [IF97 water and steam](../../../docs/utility-if97-water.md), [#341](https://github.com/alexdamps-stack/engineering-property-estimation/issues/341) |
| Water / condensate | Pure stable liquid at TP or saturated condensate at either endpoint within the same IF97 bounds. | [IF97 water and steam](../../../docs/utility-if97-water.md), [#342](https://github.com/alexdamps-stack/engineering-property-estimation/issues/342) |
| Cooling water with ethylene glycol | Liquid binary mixture, 0.15–0.40 glycol mass fraction, 253.15–353.15 K, 95–500 kPa, and strictly more than 5 K above the correlated freezing point. | [Glycol qualification and formulation bounds](../../../docs/aqueous-glycol-status.md), [#343](https://github.com/alexdamps-stack/engineering-property-estimation/issues/343) |
| Cooling water with propylene glycol | Same coolant temperature, pressure, and freeze margin as ethylene glycol, with 0.15–0.55 glycol mass fraction. | [Glycol qualification and formulation bounds](../../../docs/aqueous-glycol-status.md), [#343](https://github.com/alexdamps-stack/engineering-property-estimation/issues/343) |
| Dry air | Standard dry gas at TP, 250–500 K and 101.325–1000 kPa. | [Lemmon EOS qualification](../../../docs/utility-air-status.md#standard-dry-air-344), [#344](https://github.com/alexdamps-stack/engineering-property-estimation/issues/344) |
| Humid air | 278.15–323.15 K, 84.54–101.325 kPa, dry through saturated. Specify humidity ratio at both endpoints for a constant-moisture calculation, or select a constant-pressure cooling return with a prescribed temperature and a calculated drain when needed. | [ASHRAE RP-1485 qualification](../../../docs/utility-air-status.md#humid-air-345), [#345](https://github.com/alexdamps-stack/engineering-property-estimation/issues/345) |

The [process](../crates/block-balance/tests/properties.rs) and
[utility](../crates/block-balance/tests/utilities.rs) adapter tests reuse
the upstream references to check rates and exercise invalid inputs and
incompatible energy specifications.

## Calculation provenance in exports

The CSV's energy flow rows carry a `calculation_provenance_json` field for
completed property calculations. An energy SVG carries the same records in
the `calculation-provenance` metadata element, keyed by document flow ID.
IDs match those in the SVG flow labels and CSV. Metadata can include zero-rate
or grouped flows without visible ribbons. Draft CSV rows retain their status
if a property calculation is pending or rejected.

Each record identifies the model and data with their versions, the caloric
reference, and the effective interaction source. Process records give the
temperature, pressure, mole fractions, ordered component roster, applied
cubic interaction matrix when applicable, and resolved material mass rate.
Utility records give the service, both state specifications, applicable glycol
concentration, and entered mass rate if supplied. All inputs in these JSON
records are in SI. A fixed-duty utility record documents the property inputs
available to infer utility flow from the duty on the CSV row or SVG ribbon.
