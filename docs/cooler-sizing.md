# Cooler FEL-1/2 sizing

Connect the Cooler's heat outlet to an Energy sink and both material ports to
material streams. In **Properties → Utilities**, define supply and return
conditions for a cooling utility. On the energy connection, set the utility
service and select its effective profile. Solve the flowsheet, then open
**Cooler sizing · FEL-1/2** in that connection's inspector. Enter an effective
overall coefficient in W/(m² K), a strictly positive minimum approach in K,
and a nonnegative duty margin as a fraction. The coefficient uses the proposed
surface area basis and includes whatever fouling allowance the user adopts.
The screen has blank, session-only inputs and evaluates current results against
the current utility profile. Headless callers can use
`flowsheet_project::size_cooler` with the same project inputs and results.

The solved process duty is negative for cooling. The positive design heat
rejection equals its magnitude multiplied by one plus the duty margin. The
margin scales load at fixed terminal temperatures and effective U. Utility
rates come from the utility package's enthalpy balance at the original solved
duty. The return must absorb the heat from the process on the package's
documented mass basis. A zero load has no sizing requirement. A heating load
or an incompatible utility enthalpy change cannot be screened as cooling.

For ideal counterflow, the hot-end approach is process inlet minus utility
return. The cold-end approach is process outlet minus utility supply. Both
must meet the specified minimum. For the admitted profiles below, the design
conductance is design heat rejection divided by the log mean of the two
approaches, with the common approach used when they are equal. Dividing
conductance by effective U gives the design area. The underlying counterflow
equations are from the U.S. Department of Energy's *Fundamentals Handbook:
Mechanical Science*, ME-02, equations 2-1 and 2-2.
[DOE-HDBK-1018/1-93, pp. 6–7](https://www.energy.gov/sites/default/files/2026-04/DOE-HDBK-1018-93_VOL1.pdf#page=75)

The method assumes uniform effective U and profiles linear in transferred
heat, with constant temperature for a latent-only zone. Sensible endpoints
must have the same liquid or vapor phase on each side, with process
temperature falling and utility temperature rising. The utility must retain
its humidity ratio for sensible warming. Pure-fluid process condensation at
equal endpoint pressure and temperatures within 1 µK has a latent-only basis
when the solved vapor fraction decreases. An isothermal boiling utility
requires equal saturation pressure and temperature and increasing quality
from the qualified utility evaluator.

Linear temperature profiles put the minimum approach at a terminal. Hidden
phase changes, strong variation in heat capacity and other nonlinear profiles
require a zoned model to check for interior pinch. Gliding condensation, mixed
sensible/latent duties, and unsupported endpoint regimes retain the equivalent
design duty and qualified operating utility rates, with a diagnostic in place
of area. A terminal approach violation also suppresses area. Geometry,
hydraulics, mechanical design and vendor performance require separate
evaluation.
