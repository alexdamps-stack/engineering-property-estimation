# Heater thermal sizing

For FEL-1/FEL-2 screening, connect an Energy source to the Heater's Q port
and connect both process ports. Assign a utility service to the Q stream
and configure its supply and return states under **Properties → Utilities**.
For a Heater specified by temperature or duty, set the Energy source to report
the connected unit's calculated duty. For a Heater specified by the energy
stream, specify the source duty. Solve the project and open **Results → FEL
heater sizing** for that Heater. The same calculation is available through
`flowsheet_project::ResultSet::size_heater` with the current project
fingerprints and utility catalog. Desktop sizing inputs are session-only.

Enter effective overall heat transfer coefficient in W/(m² K), minimum
temperature approach in K, and duty margin as a fraction of solved duty
(0.10 for 10%, 0 for no allowance). The effective coefficient should reflect
the intended area convention and any fouling or configuration derating assumed
by the engineer. The estimate uses the same area convention. Utility states
are specified in kelvin and absolute pascals in the project API.

- **Liquid water** uses two temperature–pressure states. Both states must qualify
  as liquid. The supply must be warmer than the return, with constant or
  decreasing utility pressure.
- **Condensing steam** supports saturated or wet LP, MP, or HP steam returning
  saturated condensate at the supply pressure. The utility package supplies
  saturation temperature and enthalpies. Desuperheating, subcooling, pressure
  reduction, and other utility services require a different basis.

Countercurrent hot- and cold-end approaches are
`T_utility,supply - T_process,out` and `T_utility,return - T_process,in`.
The smaller approach must meet the specified strictly positive minimum.
An equal approach at both ends gives that value as the logarithmic mean
temperature difference (LMTD). The design duty is
`solved duty × (1 + duty margin fraction)`. Design surface is
`design duty / (effective U × LMTD)`. Utility demand uses the qualified
utility enthalpy difference and scales with the same duty allowance.
The allowance presumes unchanged terminal states and effective U at design load.
See [U.S. DOE Fundamentals Handbook DOE-HDBK-1012/2-92, HT-02, pp. 36–37](https://www.energy.gov/sites/default/files/2026-04/DOE-HDBK-1012-92_VOL2.pdf#page=58)
for the counterflow temperature differences and heat transfer equation.

This screen assumes no heat losses, approximately constant heat capacity
for sensible streams, constant effective U, and negligible pressure effects
on the temperature profiles. The endpoint test checks pinch under these
temperature-profile assumptions. It requires a positive solved duty, rising
process temperature, and the same single liquid or vapor phase at each
process endpoint. Endpoint states provide no interior phase or pinch evidence
for strongly varying properties, flashing, or mixed sensible/latent service.
Mechanical geometry, hydraulic sizing, heat transfer correlations, and utility
system capacity require separate design work. The calculation reads the current
utility profile on demand and leaves the process solution and balances intact.
