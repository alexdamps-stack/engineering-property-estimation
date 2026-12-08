# Fired heater FEL-1/FEL-2 sizing

Select a fired heater in the flowsheet, then choose **FEL sizing → Fired input and
surface** in its specification. Supply the design basis and solve normally. The
unit results show the design absorbed duty, fired input on the selected heating
value basis, effective exposed process surface, and optional fuel mass flow.
Project JSON saves the basis under the fired-heater specification's `sizing`
field and the estimate under the unit result's `fired_heater_sizing` field.

The duty-only heater solves the process outlet and absorbed duty using its
existing thermal specification and property package. Sizing uses that solved
duty, including when it comes from an energy stream. The modeled process
streams and original duty determine the material and energy balances.

| Input | SI basis and admissible range |
|---|---|
| Solved process duty, `Q_abs` | W, finite and strictly positive for sizing |
| Thermal efficiency, `η` | Fraction in (0, 1], defined as absorbed process heat divided by fuel heat input at the design condition |
| Efficiency heating-value basis | Explicit LHV or HHV for the denominator of `η` |
| Allowable absorbed heat flux, `q_allow` | W/m², finite and positive, averaged over the effective exposed process surface carrying the entire process duty |
| Absorbed duty margin, `m` | Finite nonnegative fraction, e.g. 0.20 adds 20%. Enter zero if the solved duty already includes the full design allowance |
| Optional fuel heating value, `HV` | J/kg of the actual supplied fuel, finite and positive, with an explicit LHV or HHV matching the efficiency. Use the same fuel composition and moisture basis for both inputs |

The screen computes the following quantities.

- Design absorbed duty `Q_design = Q_abs × (1 + m)` [W].
- Required fuel heat input `Q_fired = Q_design / η` [W, LHV or HHV].
- Effective exposed area `A = Q_design / q_allow` [m²].
- Design fuel mass flow `ṁ_fuel = Q_fired / HV` [kg/s], when the supplied heating value qualifies.

For example, 1.0 MW absorbed duty with 20% margin, 0.80 LHV efficiency, and
30 kW/m² allowable average absorbed flux gives 1.2 MW design absorbed duty,
1.5 MW LHV fired input, and 40 m² effective exposed area. A supplied 50 MJ/kg
LHV gives 0.030 kg/s of fuel. These values illustrate the arithmetic.

This is a steady-state screen for an indirectly fired heater when the supplied
thermal efficiency and average absorbed flux represent the same design load and
process-surface scope. Effective exposed area is inferred by rearranging
`q_average = Q_design / A`. Match the area definition used to establish the
allowance and use a whole-duty average. Radiant-section, peak tube, and
projected-area flux allowances need a separate basis assessment before use.
Detailed design requires separate work on radiant and convection duty,
tube geometry, local flux, film and tube-metal temperature, draft, emissions,
burner selection, turndown, and mechanical and code compliance. Supply efficiency
and flux limits suited to the service, process fluid, and design conditions.

Missing or inadmissible design inputs, zero absorbed duty, and out-of-range
numerical results suppress the estimate and produce unit result diagnostics.
Missing or inadmissible fuel data suppress only fuel mass flow. The process
solution and balances remain available in these cases. Legacy projects with no
sizing field remain duty-only.

The efficiency definition follows the U.S. Department of Energy and Industrial
Heating Equipment Association's [process heating sourcebook, second edition,
Appendix B, p. 97](https://www1.eere.energy.gov/manufacturing/tech_assistance/pdfs/process_heating_sourcebook2.pdf#page=101).
The [DOE glossary entry for heat of combustion](https://www.energy.gov/cmei/fuels/glossary)
defines LHV and HHV by the treatment of water in the combustion products. The
surface equation here follows the heat-rate-per-area definition.
