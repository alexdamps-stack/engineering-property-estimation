# Expander FEL sizing

In the Expander specification, set **FEL sizing** to **Design point** and enter
all four fields. Run the normal project simulation and open the Expander
results. The project saves the design basis with the unit specification and the
estimate or unavailable reason with the rotating results.

| Input | SI basis |
|---|---|
| Design inlet flow | Positive molar flow in mol/s at the solved inlet temperature, absolute pressure and composition, at least the solved flow |
| Flow margin factor | Finite multiplier of at least 1, for example 1.10 for a 10% allowance |
| Shaft rating margin factor | Finite multiplier of at least 1, applied at the capacity flow |
| Generator efficiency | Fraction in (0, 1], electrical real power out divided by mechanical shaft power in |

The estimate holds the solved inlet state, discharge pressure and expander
isentropic efficiency fixed as flow scales. The fixed-efficiency process solve
uses an adiabatic enthalpy balance with negligible changes in bulk kinetic and
potential energy. The sizing calculation uses the actual recovered power from
that balance, so the expander efficiency has already been applied. The
generator is assumed directly coupled, with the specified efficiency held
constant at the rating point.

- Capacity flow in mol/s is design inlet flow × flow margin factor.
- Actual inlet capacity in m³/s is capacity flow × the package's solved inlet
  phase molar volume in m³/mol. The result is at the reported inlet T and p.
- Shaft rating in W is positive recovered shaft power divided by solved molar
  flow, multiplied by capacity flow and the shaft rating margin factor. The shaft
  allowance is additional to the power increase from flow margin.
- Generator rating in W is shaft rating × generator efficiency. It represents
  electrical output at that mechanical rating.

The estimate requires positive solved flow, a pressure drop, positive power
recovery and one vapor or supercritical equilibrium phase at each actual
endpoint. It uses the package phase labels and reports unavailable sizing for
liquid or multiphase endpoints, missing inlet molar volume or extrapolated
endpoint properties. Unassessed endpoint properties or an inferred regression
interval are flagged on a calculated estimate. The phase check concerns the
endpoints only. It cannot certify dryness through the wheel or provide a
dew-point margin.

This is a steady, single-point FEL-1/FEL-2 capacity and real-power estimate.
Machine selection requires vendor information on speed, geometry, performance at
other loads, and operating limits. Generator selection also requires electrical
and installation inputs such as power factor, apparent power, losses outside the
generator and site derating. The capacity and rating estimates are independent
of material and energy stream balances.

The steady-flow shaft-work relation follows the first law. The inlet flow
conversion follows mass continuity expressed in molar units. [NASA Glenn, Conservation of Energy](https://www1.grc.nasa.gov/beginners-guide-to-aeronautics/conservation-of-energy/), [NASA Glenn, Mass Flow Rate Equations](https://www1.grc.nasa.gov/beginners-guide-to-aeronautics/mass-flow-rate-equations/).
