# Preliminary two-stream heat exchanger sizing

In the heat exchanger’s **Specifications**, enable **FEL sizing**, enter the
design basis, and solve the project. The estimate or diagnostic appears in the
unit’s **Results**. The project saves the optional basis under the exchanger
specification’s `sizing` field and the outcome under
`results.units.<id>.heat_exchanger_sizing`. Rust callers can set
`UnitSpec::HeatExchanger.sizing` and call `flowsheet_project::solve_project`.
The sizing screen uses the final solved duty and material streams, including
for recycle cases. Missing or invalid sizing inputs leave those calculations
and their balance evidence available.

| Design input | SI unit or range | Basis |
| --- | --- | --- |
| Overall design U | W/(m² K), positive | Use the surface basis appropriate to the equipment concept, including any design fouling allowance in U. Calculated area uses that same basis. |
| LMTD correction F | Dimensionless, 0 < F ≤ 1 | Use 1 for ideal counterflow. For another arrangement supply an independently justified F for the duty and terminal temperatures. |
| Minimum local approach | K, positive | Minimum acceptable hot–cold separation at both terminals and at each sampled internal counterflow point. |
| Maximum profile deviation | K, nonnegative | Largest permitted absolute departure of either stream temperature from its own straight line in the duty coordinate. |
| Additional area fraction | Dimensionless, nonnegative | Fraction added to the calculated area. Enter 0 for no additional surface allowance. |

Let `Q` be the positive transferred duty in W. The two terminal differences are
`T_hot,in − T_cold,out` and `T_hot,out − T_cold,in`. Their logarithmic mean
`LMTD_cf` is the larger minus the smaller divided by the natural logarithm of
their ratio. Equal differences have that common value as their mean.

- Corrected driving force is `F × LMTD_cf` in K.
- Effective conductance on the counterflow basis is `Q / LMTD_cf = F × U × A`
  in W/K. Required conductance on the corrected basis is `Q / (F × LMTD_cf) = U × A`
  in W/K.
- Calculated area is required conductance divided by design U in m². Area with margin is calculated area
  multiplied by `1 + additional area fraction`. This area allowance leaves
  the solved duty and temperatures unchanged.

The heat-transfer relationship and the arrangement correction follow
[ASHRAE Handbook, Heat Exchangers, equations (1)–(2)](https://handbook.ashrae.org/handbooks/S20/SI/s20_ch47/s20_ch47_si.aspx).
The mean temperature difference assumes nearly constant heat capacities and
heat-transfer coefficients, as described in the
[U.S. Department of Energy Fundamentals Handbook, HT-02, pages 19–21](https://www.energy.gov/sites/default/files/2026-04/DOE-HDBK-1012-92_VOL2.pdf#page=57).

## Validity domain

The screen covers positive sensible duty with each stream remaining a single
liquid or a single vapor, no external heat exchange, and one representative
overall U. For the counterflow reference it samples both streams at 15 evenly
spaced internal duty fractions plus the two terminals. It interpolates pressure
and molar enthalpy between the solved endpoints and flashes each internal
point with the exchanger’s own property package. The screen rejects sampled
phase changes, multiphase or supercritical states, extrapolated properties,
insufficient approach, and profile departures larger than the supplied
tolerance. Errors identify the affected side and duty location when available.

Equal increments of duty do not imply equal lengths or areas. Sampling can
miss a narrow phase excursion or pinch between points. The screen uses the
package’s existing validity evidence, including any unassessed property
domains. The arrangement factor corrects the mean driving force only.
Verification of the actual flow arrangement, local approaches, fouling,
hydraulics, geometry and mechanical design is outside this estimate.
