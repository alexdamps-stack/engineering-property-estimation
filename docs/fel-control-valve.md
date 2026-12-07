# FEL control-valve liquid sizing

The `Valve` unit solves an isenthalpic let-down using the specified outlet
pressure or pressure drop. The optional FEL-1/FEL-2 sizing result estimates the
flow coefficient required for one solved operating case and its flow reserve.
The `ReliefValve` unit addresses a separate [relief service](a17-relief-valve.md).

## Project entry point

In the project JSON, add a `control_valve_sizing` object to the desired
`units` entry (alongside its `spec`). In Rust, set the corresponding entry
in `Project::control_valve_sizing` and call `solve_project`. Omit the
object for a regular valve solve with no sizing assessment.

| Input field | Required design basis |
|---|---|
| `reference` | Nonblank engineering evidence for the two factors, the proposed valve travel and the turbulent, Newtonian liquid assumption. |
| `liquid_pressure_recovery_factor` | Conservative lower bound on the candidate's bare-valve liquid pressure recovery factor `F_L`, dimensionless in (0, 1]. |
| `incipient_cavitation_ratio` | Conservative lower bound on `x_Fz`, the pressure drop ratio at incipient cavitation applicable to the candidate and the service, dimensionless in (0, 1]. |
| `flow_margin_fraction` | Nonnegative finite fraction of the solved inlet volumetric flow to add at the same pressures and fluid conditions. |
| `pressure_margin_pa` | Nonnegative finite pressure reserve in Pa deducted from the limiting differential pressure. |

Use the desktop's normal project solve, then select the valve to see its
design coefficients or sizing diagnostic. The desktop preserves the input
object on save. Enter the basis in JSON or through the Rust project API. Saved
results are under the valve's `results.units` entry in
`control_valve_sizing`. When reading a saved estimate in the API, check
the unit result currency and compare the stored basis with the current basis.
Sizing runs after the network closes, and unavailable sizing leaves the
converged pressure, flow and balances intact.

## Calculation and scope

- The inlet and the solved PH outlet must each have strictly positive flow
  and exactly one present equilibrium liquid phase. The valve must have a
  positive pressure drop. The package must supply bubble pressures for both
  liquid states and engineering liquid densities within their declared
  domains. The densities must agree within 5% of the inlet value. This
  screening tolerance checks the endpoint approximation of an incompressible
  fluid. Use care with non-vaporizing multicomponent mixtures.
- The outlet pressure must exceed both the inlet-temperature and
  outlet-temperature bubble pressures. For a pure liquid the bubble pressure
  is its vapor pressure. For a mixture the inlet bubble pressure at the
  solved liquid composition represents the onset of vapor formation in the
  pressure-drop screen. Heterogeneous bubble points are outside scope.
- For a line-sized valve with no reducers or other attached fittings, use
  `F_P = 1`. With absolute inlet pressure `p1` and inlet bubble
  pressure `pv`, the allowable drop is the smaller of
  `F_L²(p1 − pv)` and `x_Fz(p1 − pv)`, minus the specified pressure
  reserve. The actual drop must be strictly below that limit. The first
  expression is a conservative lower bound on the bare-valve choking limit
  `F_L²(p1 − F_F × pv)` because the liquid critical pressure ratio
  factor `F_F` is below one on the handbook correlation. The second
  expression screens earlier incipient cavitation with the supplied ratio.
  Published water-test factors need a service-specific basis where fluid
  properties or candidate travel differ from the measurement conditions.
- Compute operating volumetric flow `Q` from the solved molar flow
  and package engineering liquid molar volume at the inlet. Design flow
  equals `Q` times one plus the flow margin fraction. For either flow,
  `K_v = 3600 Q × √[(ρ1/999)/(Δp/100000)]`, with `Q`
  in m³/s, inlet engineering density `ρ1` in kg/m³, and
  `Δp` in Pa. `K_v` is in m³/h of reference water at a
  1 bar drop. `C_v = K_v/0.865` gives US gal/min of reference water
  at a 1 psi drop.

The screen assumes a documented turbulent regime with negligible viscosity
correction. It covers the specified flow reserve at unchanged boundary
conditions. It provides preliminary required coefficients only. Gas,
flashing, cavitating, choked, non-Newtonian, laminar and mixed-phase service
are outside the method. Valve diameter, port and trim selection, installed
characteristic, rangeability, actuator, noise, erosion and relief capacity
require separate engineering.

## Sources

- Fisher, *Control Valve Handbook*, sixth edition, Chapter 5, §§ 5.6–5.8.
  Liquid flow equation, absolute vapor pressure, geometry and choking factors
  and the 0.865 coefficient conversion. [Emerson handbook](https://www.emerson.com/is/content/emerson/en/final-control/isolation-valves/documents/control-valve-handbook-en-3661206.pdf#page=110)
- SAMSON, *Cavitation in Control Valves*, pp. 15–17. The incipient
  cavitation ratio, dependence on travel and comparison with
  `Δp/(p1 − pv)`. [SAMSON L351 EN](https://www.samsongroup.com/document/l351en.pdf#page=17)
- Valmet, *Flow Control Manual*, liquid flow § 3.2 and SI reference density.
  [Valmet manual](https://www.valmet.com/globalassets/sharepoint/imported/flowcontrol_manual.pdf#page=165)
- IEC 60534-2-1:2011 publication description. Newtonian, incompressible
  scope and caution on multicomponent liquids. [IEC](https://webstore.iec.ch/en/publication/2461)
