# A17 status

Work package A17 (#170). One section per group; each group edits only its
own section. Conventions: [a17-architecture.md](a17-architecture.md).
Status values: *deferred*, *drawn only*, *calculated*, *calculated (partial)*, *not
feasible in steady state* (with the reason).

## Foundation (integrator)

| Item | Issue | Status | Notes |
|---|---|---|---|
| Energy streams, energy source/sink, heater/cooler energy ports | #171 | calculated | Tests in `crates/flowsheet-core/tests/energy.rs`; project format 4. |
| All A17 kinds in `UnitKind`, grouped palette, ISO 10628 symbols | #170 | done | Individual groups enable calculation as implementations become available. |
| Variable/numbered ports, group modules, format version 4 | #170 | done | See the architecture document. |

## Rotating

The [pure refrigerant cycles](refrigerants-status.md) exercise compressor
PS and PH flashes, high-side heat rejection, isenthalpic expansion into
two phases and evaporator duty. The R744 cycle includes a supercritical
gas cooler outlet. R717 condenses before throttling.

| Kind | Issue | Status | Specification | Validation / reference | Notes |
|---|---|---|---|---|---|
| Pressure–entropy flash | A14, #226 | calculated | Overall mole fractions, absolute pressure, molar entropy on the package caloric reference | Cubic: 28 matched PR/PR-BM states in `validation/rotating/ps-v1.json` (`thermo-solvers/tests/ps.rs`). NRTL-IG and GERG-2008: TP→PS round trips and pure entropy lever rule against `nrtl-v1.json` and `gerg-equilibrium-v1.json` (`property-packages/tests/operations.rs`). EOS-CG-2021: gas-branch TP→PS round trips. | Availability follows the property package. Reactive-MEA and EOS-CG-2021-Water return `UnsupportedCapability` for PS. |
| Pump, compressor | A14 | calculated | Outlet pressure or pressure increase; isentropic efficiency (0, 1] | `ng-compressor` and `water-pump` references in `ps-v1.json` (PR and PR-BM), consumed by `flowsheet-core/tests/rotating.rs` | Shaft power on the optional `power` inlet. |
| Expander | A14 | calculated | Outlet pressure or pressure drop; isentropic efficiency (0, 1] | `ng-expander` and `propane-two-phase-expander` references (lever-rule outlet) | Recovered power on the optional `power` outlet. Two-phase outlets are allowed and warned. |
| Multistage compressor | #182 | calculated | Stages 1–8, discharge pressure, stage isentropic efficiency, intercooler outlet temperature (two or more stages) | `ng-two-stage-intercooled` reference: stage outlets, stage powers, intercooler duty | Total power on `power`, heat removed on `intercooler duty`. |

All four machines use the isentropic-efficiency model. A PS flash at the
outlet pressure and the inlet molar entropy gives the ideal outlet and
\(\Delta h_s\). Pumps and compressors take \(\Delta h = \Delta h_s/\eta\),
expanders \(\Delta h = \eta\,\Delta h_s\), and a PH flash at the outlet
pressure gives the actual outlet. At \(\eta = 1\) the isentropic state is the
outlet. The shaft power \(W = \dot n\,\Delta h\) is the unit's external duty,
positive into the fluid, and closes the engine's component and energy
balances. Results report, per stage, the inlet and outlet pressures, the
isentropic and actual outlet temperatures, and the isentropic and actual
power (`UnitResult::rotating`, added behind format version 4).

Rules and failures:

- A pump inlet with any vapor fails, as does a compressor inlet with any
  liquid. A single supercritical phase is accepted by both. A pump outlet with
  vapor or a compressor discharge with liquid is a warning.
- Pumps and compressors reject an outlet pressure below the inlet pressure;
  expanders reject one above it. Equal pressures pass the inlet state through
  with zero power.
- Zero inlet flow gives an empty outlet, zero power and a warning.
- The multistage compressor uses an equal pressure ratio
  \((p_{out}/p_{in})^{1/N}\) and cools to the same temperature at constant
  pressure after every stage except the last (no aftercooler). An intercooler
  that would heat the gas or condense liquid fails; add a separator for
  condensate knockout.

Not modelled: polytropic efficiency, performance curves, speed, mechanical
and driver efficiency, pressure ratio as a specification, intercooler
pressure drop, power taken from an energy stream (for example an expander
driving a compressor). The machines call the package PS flash (`FlowsheetPackage::ps`, #226), available for PR/PR-BM/SRK, NRTL-IG, GERG-2008 and the EOS-CG-2021 gas branch. Under NRTL-IG the liquid enthalpy and entropy do not depend on pressure (no Poynting term), so a pump does no work in that model; the unit reports this as a warning. An engineering liquid density is #228.

### Multistage compressor FEL sizing

Select **FEL sizing → Design point** in the multistage compressor's
Specifications, enter the train design molar flow, then solve and open
Results. Projects store the optional `sizing` object on the compressor spec
and report the outcome in `UnitResult::rotating.compressor_sizing`. The design
flow is entered in mol/s in SI projects. Capacity, driver and intercooler
margins are independent, finite nonnegative fractions entered as decimals.
Zero applies no allowance.

The screen holds solved composition, stage pressures, intercooler outlet
temperature and stage efficiency fixed. For each stage, it calculates actual
inlet volume flow as `design flow × stage inlet molar volume`, in m³/s.
The molar volume comes from the package at that stage's own suction
conditions, including intercooling upstream of later stages. The inlet
capacity basis is that flow multiplied by `1 + capacity margin`. The largest
inlet capacity basis controls by this metric, with the first stage reported
on a tie.

Stage shaft loads and individual intercooler duties scale by
`design flow / solved flow`, since the respective molar enthalpy changes
stay fixed. The driver basis in W is the sum of those shaft loads multiplied
by `1 + driver margin`, at the delivered shaft boundary. Each intercooler's
heat removal basis in W is its scaled process duty multiplied by
`1 + intercooler margin`. The train cooling basis sums the individual
requirements. The last stage has no intercooler. The margins apply to their
respective outputs independently. The relations follow mass continuity and
the steady-flow energy balance with negligible kinetic and potential energy
changes. [NASA Glenn flow continuity](https://www1.grc.nasa.gov/beginners-guide-to-aeronautics/mass-flow-rate-equations/),
[NASA Glenn energy balance and shaft work](https://www1.grc.nasa.gov/beginners-guide-to-aeronautics/conservation-of-energy/).

Scope is a single steady design point for one train. The screen requires a
positive-flow solve with a pressure rise, positive shaft load, and a single
vapor or supercritical phase at each suction and discharge. It requires a
positive, finite suction molar volume and nonnegative intercooler duties.
Extrapolated package states are outside the domain. Unassessed package
validity is shown with the result. Missing data, invalid inputs and
out-of-domain conditions make the screen unavailable while preserving
any successful process solve. Material and energy balances use the simulated
operating point. Use the results as capacity and duty requirements for later
equipment selection. Compressor maps, surge/choke and turndown, geometry,
mechanical transmission losses, motor electrical demand, exchanger area,
and cooling utility conditions are outside the scope.

## Heat transport

| Kind | Issue | Status | Specification | Validation / reference | Notes |
|---|---|---|---|---|---|
| Air cooler | #179 | calculated (partial) | Specify process outlet temperature, nonpositive duty, fixed terminal approach, or effective UA. Choose specified airflow and power or [fixed-speed fan curve rating](air-cooler-fan-rating.md) with a calibrated air-path resistance. | Analytical pressure intersection and countercurrent effectiveness, sensible-air and fan energy balances, TP/PH agreement, terminal feasibility and failure cases. | One material inlet and one outlet. ISO asset `s2-x2505-heat-exchanger-with-finned-tube-and-fan`. |
| Fired heater | #180 | calculated | Specify process outlet temperature, nonnegative process duty, or duty from an energy stream, with an assigned pressure drop. | Reverse of the independent process cooler reference for PR and PR-BM, plus sign, connection and zero-flow checks. | Duty-only model with one material inlet and one outlet. ISO asset `s2-2533-furnace`. |
| Multi-stream exchanger | #181 | calculated (partial) | For 2–12 material passes, assign each direction and pressure drop. Specify outlet temperature, signed duty or a fixed terminal approach on the fixed passes. Close the balance on one pass or allocate the remainder across two or more automatic passes on one side. | Independent dilute-gas and propane phase-change references, capacity and internal pinch failures, heat closure, and v4 reload checks. | Full-span countercurrent feasibility with prescribed or capacity-proportional duties and refinement near sampled phase changes. Retains ISO asset `s2-2516-heat-exchanger-of-plate-type`. |
| Pipe segment | #183 | calculated (partial) | Choose incompressible liquid, low-Mach compressible gas, or homogeneous vapor–liquid flow. Assign length, inside diameter, Darcy friction factor and signed elevation change. An optional reference density applies to liquid flow. | Independent pressure and energy cases, phase and domain failures, and v4 reload. | Adiabatic full-bore flow. The vapor–liquid mode requires equal phase velocities and both phases throughout. Retains ISO asset `s6-x322-pipeline-with-thermal-insulation`. |
| Relief valve | #184 | calculated (partial) | Opt in to a choked or subcritical ideal-gas case with a prescribed inlet relief load, absolute back pressure and constant `cp/cv`. | NASA Glenn references, NACA sonic and subsonic ratios, and project tests for the regime boundary, balances, diagnostics and v4 persistence. | Ideal throat-area estimate. [Relief valve basis](a17-relief-valve.md) |

The air cooler and fired heater carry the process molar flow and overall composition through one
equilibrium outlet. Assigned outlet temperature uses TP and derives process duty
from the enthalpy change. Assigned duty uses PH at outlet pressure. Pressure
loss must leave positive absolute outlet pressure. The engine closes component
and process enthalpy balances using the signed process duty.

The air cooler models a dry, near-atmospheric air stream with constant
\(c_p = 1005\) J/(kg K). Airflow is specified or calculated from the supplied
fan curve and calibrated air-path resistance. Positive heat rejection
requires the process inlet to be warmer than ambient. The specified-duty,
outlet-temperature and fixed-approach modes accept zero terminal approach at
either end. The process outlet must be at least as warm
as the air inlet, and the air leaving the exchanger must be at most as warm
as the process inlet. Equipment sizing, fan-speed prediction, humidity, and
evaporative cooling are outside the model.
[WMO dry-air heat capacity, summarized in Table 1](https://tsapps.nist.gov/publication/get_pdf.cfm?pub_id=929976).

The process duty \(Q\) is negative for heat rejection. Fan power \(W_f\) is
specified or calculated as shaft work and credited to the discharge air after
the exchanger terminals. The discharge air gains \(-Q + W_f\). Fan power stays outside
the process enthalpy balance, and a calculated energy source connected to
the existing fan power port reports only \(W_f\). A stopped process has an
empty outlet and zero process duty, with independent fan operation.

The fired heater's optional duty port reports process duty with a calculated
energy source in temperature or assigned-duty mode. In energy-stream mode
the connected stream supplies that duty. The model reports heat absorbed by
the process fluid and rejects heat removal. Applying a nonzero assigned
heat input to an empty process stream fails. Fuel use, combustion efficiency,
flue gas, emissions and furnace design require additional models.

Existing version 4 records retain their kinds and port identities. Old
records load with the outlet temperature unset and zero pressure drop.
Earlier air cooler records use specified airflow and fan power. The rated
mode adds a `fan_rating` object to version 4.

### Fixed approach in the two-stream exchanger and air cooler

Both units offer a choice of hot-end or cold-end approach. The specified
temperature difference is a nonnegative equality at the chosen terminal.
Each setting replaces the outlet-temperature or duty specification.

| Unit | Fixed hot end | Fixed cold end |
|---|---|---|
| Two-stream exchanger | Hot inlet temperature minus cold outlet temperature. The cold outlet setpoint and pressure give duty by TP. PH at the hot outlet pressure closes the hot stream. | Hot outlet temperature minus cold inlet temperature. The hot outlet setpoint and pressure give duty by TP. PH at the cold outlet pressure closes the cold stream. |
| Air cooler | Process inlet temperature minus air outlet temperature before fan heat. The required rise from ambient determines process duty using the dry-air heat-capacity rate. PH determines the process outlet. | Process outlet temperature minus ambient air inlet temperature. TP determines the process outlet and duty. The dry-air balance gives the air outlet before fan heat. |

The two-stream exchanger takes both pressure drops as inputs. The air cooler
takes its process pressure drop, ambient air temperature, and either air-side
specification. Fan power raises the discharge temperature after the hot-end
reference point and reports on the fan port.

Fixed approach needs flowing process streams on both sides of the two-stream
exchanger and flowing process fluid through the air cooler. The solver rejects
an approach that reverses heat transfer, crosses the other terminal, or cannot
produce a valid outlet state. A zero approach is the limiting terminal case.
These checks cover the two terminal planes. Internal pinch, area and
predictive performance require further equipment models.

The results show the achieved approach and solved duty. Version 4 records
store the terminal choice and difference in kelvins. Earlier records keep
their thermal choice and connection identities.

### Dry-air UA rating

UA rating takes a finite, nonnegative effective overall conductance in W/K.
The effective UA uses a countercurrent log-mean temperature difference (LMTD)
basis. For a real crossflow bundle, supply a conductance that already includes
the flow-arrangement correction at the operating point. The model treats it as
constant during the solve.

For heat rejection \(q=-Q>0\), the air-side heat-capacity rate is
\(C_a=\dot m_a c_p\) and the air outlet before fan heat is
\(T_{a,\mathrm{in}}+q/C_a\). The process outlet is the equilibrium PH state
at the specified outlet pressure and molar enthalpy
\(h_{p,\mathrm{in}}-q/\dot n_p\). The solver bounds \(q\) by the air-side
terminal and the process enthalpy at the lower feasible temperature, then
solves \(q=UA_{\mathrm{eff}}\,\mathrm{LMTD}\). It requires both
\(T_{p,\mathrm{in}}-T_{a,\mathrm{out}}\) and
\(T_{p,\mathrm{out}}-T_{a,\mathrm{in}}\) to be strictly positive. The
desktop shows both approaches and both the pre-fan and discharge air
temperatures. Zero UA gives zero process duty with the assigned pressure drop.
A stopped process retains the empty outlet and zero process duty. Fan power
remains independent in both cases.

The terminal LMTD is a lumped approximation. The property package supplies
equilibrium enthalpy and can represent phase change within its flash domain.
The rating does not resolve internal pinches, separate phase zones, detailed
pressure profiles, fin or tube geometry, or changes in conductance with flow
or fouling. Rating fails if the package cannot evaluate the required states or
if no duty closes the equation with positive terminal differences within the
package domain and numerical resolution.

The independent constant-heat-capacity reference uses the closed-form
countercurrent effectiveness–NTU relation, including its equal-capacity limit.
At 420 K process inlet, 300 K air inlet, 2,010 W/K on both sides and 2,010 W/K
effective UA, it gives 120,600 W of heat rejection and 360 K at both outlets
before fan heat. The test also covers unequal capacity rates with each side
limiting, and checks the process and fan-inclusive air balances. The rating
option is an additive `ua_w_per_k` thermal choice in project format 4. Earlier
records keep their existing thermal choice or load with the same unset default.

### Multi-stream exchanger

Each `in k` connects through its own pass to `out k` with the same molar
flow and composition. The hot streams share one flow direction and the cold
streams run countercurrent across the same two terminal planes. Both directions
are required. Each pass takes a nonnegative pressure drop that must leave
positive absolute outlet pressure when flowing. Pressure drop is an input.

With $N$ passes, the explicit mode takes $N-1$ independent thermal
specifications. In outlet-temperature mode, TP determines enthalpy and
duty from the setpoint.
In fixed-duty mode, PH determines the outlet. Positive signed duty heats the
pass. The one **Heat balance** pass uses PH with duty equal to minus the sum
of the other duties. The sum of duties must close to zero and the external
duty is zero. The results report the total internal transfer, the signed
duty into each pass, and the attained difference for fixed-approach passes.

**Fixed approach** replaces an outlet-temperature or duty input on the
selected pass. Choose the flowing inlet of an opposite-direction pass at the
same terminal. For a hot outlet the equality is $T_{h,out}-T_{c,in}=\Delta T$.
For a cold outlet it is $T_{h,in}-T_{c,out}=\Delta T$. The chosen gap fixes
the selected outlet temperature, TP gives its duty, and the heat balance
pass absorbs the remaining duty. Several independent fixed approaches can
reference known inlets. They cannot also prescribe duty or outlet temperature
on those passes.

The separate **Minimum approach** is a feasibility bound. For
every flowing hot/cold pair the engine checks both $T_{h,out}-T_{c,in}$
and $T_{h,in}-T_{c,out}$ against it within $10^{-9}$ K. A zero-flow pass
requires explicitly zero duty and produces an empty outlet. It does not take
part in terminal comparisons or provide a reference for a fixed approach.
A zero-flow balancing pass cannot determine an outlet state.

**Automatic duty** replaces the single heat-balance pass. Choose at least
two flowing passes of the same direction, and specify outlet temperature,
signed duty or fixed approach on every other pass. With $M$ automatic
passes, the $N-M$ fixed specifications and the adiabatic balance determine
the total signed automatic duty. Equal use of terminal enthalpy capacity
provides the remaining $M-1$ relations, with no duty weights to enter.

For cold automatic passes the terminal temperature limit is the coolest
flowing hot inlet minus the minimum approach. For hot automatic passes it
is the warmest flowing cold inlet plus the minimum approach. Flash each
automatic pass at its limit and specified outlet pressure. Its signed
capacity $C_i$ is the molar flow times the difference between this
equilibrium enthalpy and the inlet enthalpy. If the fixed passes sum to
$Q_{\rm fixed}$, the allocation is
$Q_i = f C_i$ with $f = -Q_{\rm fixed}/\sum C_i$. Each pass must have
capacity in its declared direction or zero capacity, and the required
fraction must be in $[0,1]$. A zero remainder gives zero automatic duty.
When the exact limit would require duty in the opposite direction, a
pass may stay at zero duty if its isenthalpic outlet meets the same
terminal approach tolerance.
The outlet calculation uses PH for partial utilization and the limiting
TP state for full utilization. Compensated summation preserves small
remainders when fixed duties cancel. The allocation snaps to zero or full
capacity within a roundoff bound of twice machine epsilon times the sum
of the absolute duties being compared. The usual heat balance and
approach checks still apply.

Automatic duty requires a flowing opposite-direction pass and always checks
both terminals and the full-span zones. The package must support TP at the
capacity points and PH at the calculated outlet and interior states. A wrong
duty direction, insufficient capacity, failed flash, or approach violation
ends the solve with a diagnostic. A different duty distribution may be
feasible when the capacity-proportional allocation encounters an internal
pinch. The rule checks one distribution and has no search or duty
maximization.

**Full-span zones** also checks the minimum approach inside the exchanger.
The pass outlet calculations above supply the terminal states for the
analysis. Start with 32 equal duty intervals,
ordered from the cold end (hot outlets and cold inlets) to the hot end
(hot inlets and cold outlets). For fraction $f$ in that direction,
interpolate each pass's molar enthalpy and pressure between its two
terminal values and obtain temperature and phase labels by PH equilibrium.
Between any two planes, each pass exchanges the same fraction of its signed
total duty. The endpoint heat balance therefore closes each modeled zone to
the same relative accuracy. Flowing zero-duty passes still participate in
the approach check.

Bisect an interval when the sampled counts of active vapor, liquid or
supercritical phases differ on any pass. Check both halves in order from
the cold end until each detected transition is bracketed within $1/8192$
of total duty. Each added plane evaluates all flowing passes, with a limit
of 192 added planes. If another plane is needed at the limit, the solve
fails with the one-based pass number and unresolved duty interval. This
bounds the zone check to 2,676 interior PH evaluations at 12 flowing
passes, with fewer for unchanged states.

The lowest hot temperature minus the highest cold temperature at each
sampled plane gives the limiting pair there. The interior comparison
allows $10^{-6}$ K of PH temperature noise. The result reports the smallest
sampled gap, pass numbers and the fraction of duty from the cold end. An
approach violation or failed interior flash fails the solve with pass and
location context. If either side has no flowing pass, there is no pinch
result.

This is a bounded feasibility check under an assumed proportional duty
allocation and linear pressure variation in the duty coordinate. A different
heat allocation can change the minimum approach. The refinement helps where
PH reports a phase change across sampled duty planes. A phase excursion that
begins and ends inside an interval with matching sampled phases can escape
detection, as can a minimum driven by curvature inside a single phase or
within a resolved transition bracket. With zero transferred duty, the
normalized coordinate still interpolates pressure. A physical map from duty
fraction to position requires geometry and a heat-transfer model. The
remaining A15/A17 scope includes general heat-allocation optimization,
intermediate pass entries and exits, hydraulic pressure profiles, and
plate-fin rating.
See the
[A15 specification goal](development-plan.md) and
[Watson and Barton, Simulation and Design Methods for Multiphase Multistream Heat Exchangers](https://skoge.folk.ntnu.no/prost/proceedings/dycops-cab-2016/proceedings/media/papers/0172.pdf).

**FEL-1/FEL-2 thermal sizing** is available through
`flowsheet_project::solve_project_with_multi_stream_exchanger_sizing`.
Pass a map from exchanger unit ID to sizing basis with the usual project
solve inputs. The API returns the ordinary result snapshot and a transient
sizing report or diagnostic for each requested unit. A successful process
solve retains its stream states, balances and feasibility settings. The
screen also runs on existing terminal-only project files and reports internal
approach failures in the sizing result. Core callers with a final
`Calculation` can use `size_multi_stream_exchanger` with the unit's solved
package instance.

Enter a finite, positive **service overall U** in W/(m² K) and a finite,
nonnegative **area margin fraction** (0.15 for 15%). Here U is bulk-to-bulk
conductance per unit of equivalent single-counted hot-to-cold surface. Use
a value on that area basis for the assumed service, including both fluid
films, wall resistance, and the fouling and extended-surface effectiveness
applicable to the design basis. The screen uses the supplied U uniformly
across passes and zones. It applies the margin to area after the thermal
calculation, so the input operating duty and required UA stay fixed.

Each interval between assessed planes transfers
$Q_z = Q_{\rm transfer}(f_{\rm hot}-f_{\rm cold})$. Approximate the
minimum-approach envelope as linear in duty within that interval and use
the logarithmic mean of its two endpoint gaps, with the common gap as the
equal-temperature-difference limit. Then $UA_z = Q_z/\Delta T_{\rm lm,z}$,
$A_{\rm base}=\sum_z UA_z/U$, and
$A_{\rm design}=A_{\rm base}(1+\text{area margin fraction})$. The
ordinary two-stream LMTD and overall-U definitions are given in
[U.S. DOE Fundamentals Handbook, DOE-HDBK-1012/2-92, Vol. 2, module HT-02, equations 2-2 and 2-3](https://www.energy.gov/sites/default/files/2026-04/DOE-HDBK-1012-92_VOL2.pdf#page=25).
Using the limiting full-span gap for all heat in an interval is this
screen's approximation. The controlling hot/cold pair can change between
planes. Count the aggregate duty once and sum the interval areas. The
result is an equivalent aggregate surface, without multiplication by the
number of passes or a sum over every possible hot/cold pair. Distributing
it among physical surfaces requires a heat allocation and equipment
geometry.

The validity domain is the solved, steady, adiabatic full-span
countercurrent case with working PH evaluations, resolved sampled
profiles, and a representative service U. The sampling limits above
apply to sizing as well. Flowing zero-duty passes still constrain the
envelope. A sampled gap within the existing feasibility tolerance of a
positive approach limit can be used if the gap itself exceeds $10^{-6}$ K.
For positive duty, breaches of the approach bound or gaps at or below
$10^{-6}$ K yield a diagnostic without a design area. Zero total duty
returns zero UA and area with an empty zone breakdown. Positive duty
requires solved connected endpoints for all flowing passes. An inlet
directly on a recycle tear falls outside the screen because the snapshot
does not retain the inlet guess consumed by the final exchanger solve.
The report covers thermal conductance and area. Equipment geometry,
channel allocation, pressure-drop rating and vendor performance require
separate design inputs.

Tests check feasible explicit and automatic four-pass cases against
independently integrated dilute-gas heat capacities. Separate cases
reject insufficient terminal capacity and a remaining duty of the wrong
sign. Pure propane at unequal isobaric pressures
provides an interior pinch and a temperature-crossing case while both
terminal gaps exceed 10 K. Where the condensing and boiling plateaus
overlap, the difference between the saturation temperatures determines
the approach. The test compares the feasible interior minimum to the
[NIST Chemistry WebBook Antoine correlation](https://webbook.nist.gov/cgi/cbook.cgi?ID=C74986&Mask=4&Type=ANTOINE).

A second propane case uses the
[independent teqp/Cantera PR saturation reference](../validation/fixtures/ph-v1.json)
at 280 K to set the hot dew point and cold bubble point at 33.0% and 32.2% of
duty. Both passes are on the same isobaric saturation plateau in that
interval, so the reference gap is 0 K. The original grid has a minimum of
about 0.301 K and would accept a 0.2 K approach. The refined calculation
rejects that approach and reports the plateau pinch in a solve with a 0 K
approach.

Version 4 records each automatic pass as `"thermal": "automatic_duty"`,
with the same pass numbering and pressure drop fields as explicit modes.
It saves the calculated pinch in the existing result field. The optional
zone setting still controls explicit modes. Legacy records without that
setting or a saved pinch keep terminal checks and their existing fingerprint.

Legacy v4 exchanger records keep their count, numbering and connections.
They load with zero drops and minimum approach, one hot pass first, cold
passes after it, and the last pass selected for heat balance. Specify the
other thermal settings before solving.

### Pipe segment

The flow models apply to steady forward flow through a full, circular pipe of
constant inside diameter and uniform grade. Enter the Darcy friction factor
for the operating conditions. Length and diameter must be positive, the factor
must be nonnegative, and the magnitude of the elevation change cannot exceed
the pipe length. Positive elevation change raises the outlet. All models
preserve molar flow and overall composition. The energy balance counts
$\dot m g\Delta z$ separately. The optional legacy heat port reports zero to
a calculated energy source. The pipe rejects a nonzero heat specification.
A stopped pipe has an empty outlet and zero duty.

#### Incompressible liquid

For mass flow $\dot m$, bore area $A = \pi D^2/4$, and constant density $\rho$,
the mean velocity is $u = \dot m/(\rho A)$. Darcy–Weisbach gives the friction
loss $f_D(L/D)\rho u^2/2$. The outlet absolute pressure is the inlet pressure
less this loss and the signed hydrostatic term $\rho g \Delta z$, with
$g=9.80665$ m/s². A downhill pipe can gain pressure. The outlet pressure must
stay positive.

With no heat transfer or shaft work and equal inlet and outlet velocities,
the target molar enthalpy is $h_{out}=h_{in}-M g\Delta z$, where $M$ is the
mixture molar mass. The package PH flash determines the outlet state.
Friction dissipates mechanical energy within the stream.

The hydraulic density comes from the package's engineering liquid density at
the inlet when the reference density is blank. Both endpoints must then be
in the correlation's qualified domain. Entering a reference density explicitly
uses that value throughout the pipe. Both routes require one equilibrium
liquid phase at each endpoint. The model rejects more than 5% relative change
from the inlet value in the package thermodynamic density, and also in the
engineering density when selected. The thermodynamic density check screens
the incompressible approximation. The package retains its own volume and
caloric model for equilibrium.

The endpoint checks use the phase states returned by the selected package.
The liquid model assumes liquid flow throughout the segment.

The test in `flowsheet-project/tests/heat_transport.rs` compares a 1 kg/s
water flow to an independent Darcy–Weisbach calculation for a 100 m pipe,
50 mm bore, friction factor 0.024 and density 997 kg/m³. The friction loss
is 6243.905239 Pa and a 12 m rise adds 117326.7606 Pa of hydrostatic head.
The test compares pressures within 0.001 Pa and enthalpy changes within
0.00002 J/mol, and checks the engine's component and energy tolerances.

#### Low-Mach compressible gas

The gas mode uses the steady one-dimensional momentum equation with
Darcy–Weisbach wall friction and gravity. With $G=\dot m/A$ and axial distance
$x$, neglecting convective acceleration gives

$$\frac{dp}{dx}=-\frac{f_D G^2}{2D\rho(p,h)}-\rho(p,h)g\frac{\Delta z}{L}.$$

With negligible change in kinetic energy, the steady-flow adiabatic energy
balance gives $h(x)=h_{in}-M g\Delta z\,x/L$ on a molar basis. Density varies
along the pipe. The selected package supplies it from PH at each integration
stage and at the outlet. The implementation integrates $p/p_{in}$ versus
$x/L$ with adaptive Dormand–Prince 5(4), local relative tolerance $10^{-8}$,
absolute tolerance $10^{-10}$ and a limit of 256 step attempts. A segment
reports a failure if it cannot reach the outlet within those bounds.
[Chapman et al., U.S. DOE report 861668, Appendix A, eq. (A.2.2)](https://www.osti.gov/servlets/purl/861668),
[BCcampus steady-flow energy equation, §5.2](https://pressbooks.bccampus.ca/thermo1/chapter/5-2-steady-flow-and-transient-flow/).

Every sampled state must have positive absolute pressure and one phase labeled
vapor, with finite positive density and speed of sound. The method requires
$u/a\leq 0.2$ and $0.8\leq Z\leq 1.2$.
These are conservative limits for the reduced momentum and energy balances.
The solver fails on condensation or other phase labels including supercritical.
The package enforces its computational pressure limits and the pipe checks
the configured flash temperature interval. An invalid flash or a state
flagged as extrapolated fails the solve. The phase checks use the labels
returned by the selected package at numerical sample points. For packages
that evaluate only a homogeneous gas branch, the result inherits that
limitation. Global phase stability and continuous phase boundaries remain
outside the scope of these checks. Cubic PR and NRTL-IG vapor cases are
covered by tests.

The ideal-gas tests use steam at 430 K and 200 kPa, 25 mol/s and 0.1 m bore.
With $L=60$ m and $f_D=0.02$, the horizontal pressure-squared solution gives
179356.801254 Pa. For frictionless rises and falls of 1000 m, the independent
references integrate water's NASA7 heat capacity for the enthalpy change and
use constant ideal-gas entropy to obtain 190300.782761 and 210069.999724 Pa,
respectively. These references verify the reduced equations within 0.02 Pa
and the tests also check temperature, component flow and energy closure.

#### Homogeneous vapor–liquid flow

Choose this mode when both phases can be represented by a common velocity and
local thermodynamic equilibrium. Use an effective two-phase Darcy friction
factor for those conditions. The model applies the reduced momentum equation
above with the homogeneous density. The mixture specific volume is
$v=1/\rho=(1-q)/\rho_l+q/\rho_v$, where $q$ is **mass** vapor quality.
The package provides the phase mole amounts, compositions and volumes. The
pipe divides their total volume by their total mass so that different phase
molar masses are accounted for. The PH flash updates phase amounts and
densities as pressure and elevation change. The same adiabatic molar enthalpy
relation closes the energy balance. [Lee, Devahdhanush and Mudawar (2017),
eqs. (17) and (20), with the Fanning factor converted to Darcy](https://engineering.purdue.edu/mudawar/files/articles-all/2017/2017-09.pdf).

At each integration sample the package must return one vapor and one denser
liquid with positive amounts and volumes, within the flash interval and
without an extrapolation flag. The method also tests a centered PH stencil
with pressure perturbations of $10^{-5}p$ and molar enthalpy perturbations
of $10^{-5}RT$. With $v_m$ the mixture molar volume and $h$ molar enthalpy,
it requires $(\partial v/\partial p)_h + v_m(\partial v/\partial h)_p < 0$
and $G^2(|(\partial v/\partial p)_h| + |v_m(\partial v/\partial h)_p|)\leq
0.04$. These checks bound the local coefficients of the neglected
$G^2\,dv/dx$ momentum term and the kinetic energy change. The sum of
derivatives before taking absolute values is $(\partial v/\partial p)_s$,
so the bound also limits the local equilibrium Mach number to 0.2.
It is a numerical applicability screen for the reduced equations, with no
flow-pattern or critical-flow prediction. A phase boundary that interrupts
PH or removes a phase at a sample or stencil point fails with a diagnostic.
The model can carry small nonzero amounts of either phase as long as those
checks pass. Use the phase checks as samples of the calculated path.

The independent short-segment test uses the NIST saturation volumes at
100 kPa, $v_l=0.00104315$ and $v_v=1.6939$ m³/kg. At 20% mass quality,
6 mol/s of water, a 0.1 m bore, 20 m length and a Darcy factor of 0.02,
the constant-inlet-volume approximation gives a friction loss of
128.653154 Pa and signed elevation head of ±288.758266 Pa for ±10 m.
The test compares the three outlet pressures within 7 Pa to allow for
the ideal-gas vapor volume and property changes along the short segment.
It also checks component and energy closure, gas and liquid traces at
0.01% mass, and failure at dryout and excessive inertia.
[NISTIR 5078, Table 2](https://www.nist.gov/system/files/documents/srd/NISTIR5078-Tab2.pdf).

A horizontal methanol–water case independently integrates density over
pressure at constant enthalpy. The pressure integral must equal
$f_D(L/D)G^2/2$ within a relative tolerance of $10^{-5}$. The reference
computes mass quality from the returned phase compositions and component
molar masses.

#### Project compatibility and remaining scope

Existing v4 pipe records use the liquid mode and retain geometry, reference
density, results and port identities. Earlier palette-only records load with
length, diameter and friction factor unset and elevation change zero. The
v4 discriminators for the variable-density modes are `low_mach_gas` and
`homogeneous_vapor_liquid`. Selecting either mode clears the liquid-only
reference density.

Slip, separated or unqualified flow patterns, phase appearance or
disappearance, three-phase flow, fittings and other local losses, heat
transfer, kinetic energy and choking models, friction-factor prediction,
changing bore or grade, and transient behavior remain outside this scope.

## Simple and logical

| Kind | Issue | Status | Specification | Validation / reference | Notes |
|---|---|---|---|---|---|
| Component splitter | #172 | calculated | Overhead recovery from 0 to 1 for each package component. Bottoms receives the remainder. | Analytic component split, empty outlet, signed duty and failure cases through `flowsheet-project/tests/component_splitter.rs`. Desktop form exercised headlessly. | The isothermal, zero-pressure-drop mode reuses the cubic TP flash at each flowing outlet. It calculates the net duty and can report it on its optional energy inlet. Recoveries are stored by component ID in project format 4. |
| Virtual Stream | #173, #174 | calculated | Choose the source from 1–12 numbered material inlets. Set 1–12 numbered outlets with an independent finite, nonnegative flow factor for each. Defaults to inlet 1 and outlet 1 at factor 1. | State copying, signed boundary accounting, resizing and round trips in `flowsheet-project/tests/logical_streams.rs`. Desktop form exercised headlessly. | Logical box in Mixing/splitting, with required material ports on both sides. |
| Stream multiplier | #173 | calculated (legacy) | One finite, nonnegative flow factor. | Analytic flow and enthalpy accounting in `flowsheet-project/tests/logical_streams.rs`. | Keeps its original one-inlet, one-outlet layout and specification editor in saved projects. |
| Stream selector | #174 | calculated (legacy) | Choose one of 2–12 connected inlets by its one-based port number. | Analytic forwarding and boundary accounting in `flowsheet-project/tests/logical_streams.rs`. | Keeps its original specification editor and ISO asset `s6-2103-valve-three-way-type-general` in saved projects. |
| Stream cutter | #175, #754 | calculated | Choose a destination package. The picker shows compatibility with the inlet package. | Independent Clapeyron TP-to-PH references and solver and persistence checks. | Qualified PR, PR-BM, SRK and NRTL-IG boundaries with canonical component mapping. See the [contract table and limits](stream-cutter.md). |
| Tank | #178 | calculated | Adiabatic, specified outlet temperature, or signed duty, with a specified pressure drop. | Matched isenthalpic outlet reference, closure, failure and v4 reload checks in `flowsheet-project/tests/tank.rs`. | One inlet and one bulk outlet. Retains ISO asset `s1-x2063-tank-with-conical-roof-and-flat-bottom`. |
| Adjust | #212 | calculated | Vary one unset unit input within finite bounds to meet a specified measured value. | Analytical splitter and recycle cases, failure and reload checks in `flowsheet-project/tests/adjust.rs`. | Logical `ADJ` block with no material or energy ports. |
| Set | #213 | calculated | Copy one scalar from a calculated stream property or unit duty into an unset specification of the same quantity. | Direct equality, balances, invalid links, cycles and v4 reload checks in `flowsheet-project/tests/set_links.rs`. | Logical `SET` block with no material or energy ports. |
| Spreadsheet | #214 | calculated | Imports literal CSV cells and typed process inputs, reads solved streams, evaluates formulas, and exports values to CSV or process inputs through Set. | CSV round trips, formulas, writer validation, recycle closure, and reload in `flowsheet-project/tests/spreadsheet.rs`. | Portless logical block with the existing `f(x)` symbol. |
| User unit | #218, #413 | calculated | Use cell formulas or named steady-state equations to specify a material outlet. Assemble heater physics from connected modules and author replacement laws. Use a portless Calculator to write selected process specifications. | Component and energy closure, coupled equations, typed writes, and save/reopen coverage in `flowsheet-project/tests/user_unit.rs` and `flowsheet-project/tests/module_assembly.rs`. | [Native mode configuration and limits](a17-user-unit.md). |
| Balance | #215 | calculated (partial) | Audit of signed material, energy and process terms, or bounded solve of one feed molar flow against one total molar-flow equation. | Audit envelopes and energy accounting in `balance_audit.rs`. Analytical splitter and recycle closures, failure paths and v4 persistence in `balance_solve.rs`. Desktop form and results tests in `thermo-desktop/tests/ui.rs`. | The logical block retains its existing `BAL` symbol because the ISO 10628 catalog has no balance-audit symbol. |
| Recycle | #216 | calculated | Insert the Logical palette's Recycle block in a loop to select its material outlet as the tear. No fields to set. | A10 material and energy conservation case, mixed explicit/automatic tears, version 4 save and reload, and headless desktop wiring and solve. | Passes the inlet state and flow through with zero duty. Retains the existing `RCY` logical box (no ISO 10628 equivalent) and two material ports. |
| Control block | #217 | drawn only (palette) | The Flowsheet menu runs a separate PI inventory study with a typed inventory setpoint and bounded inlet command. | Analytic PI inventory and unforced drain cases, checkpoint replay and desktop interaction tests. | [PI inventory study and remaining flowsheet prerequisites](a17-dynamic-controls.md). |

The network solver cuts every Recycle block outlet that lies on a directed
cycle before selecting automatic tears for the remaining cycles. Outside a
cycle the block passes the stream through without introducing iteration.
The A10 starting states, direct substitution limits, cancellation, balance
checks and tear reports apply. The desktop has no custom tear guess,
circulation-flow or acceleration controls. The existing version 4 block and
stream records carry the configuration without a format change.

The splitter prescribes component recoveries. Both outlets can contain vapor
and liquid depending on their composition at the inlet temperature and pressure.
An empty outlet has no thermodynamic state. Adiabatic and prescribed-duty
splitting would require a separate outlet-temperature solve. The existing
palette drawing retains ISO reference asset `s3-x2616-impact-separator`.

Virtual Stream replaces the multiplier and selector for new placements. Connect
every configured port. Each positive factor scales the selected inlet's molar flow
and copies its thermodynamic state without a flash. A factor of zero produces an
empty outlet without a state. Selecting a zero-flow inlet gives zero flow at every
outlet, even when another inlet has flow. The signed material exchange is the sum
of the outlet flows minus all inlet flows, calculated for total moles, each
component and stream enthalpy at the respective states. Heat duty is zero.
Numbered connections survive resizing by port identity. To remove a connected
port, disconnect it first. If the desktop inlet count removes the source,
choose a new source before solving. Growing the outlet count starts each new
factor at 1.

Add a Spreadsheet from the Logical palette and choose an address under **Add
cell**. A project containing only spreadsheets can solve without a feed.
Formula cells accept an optional leading `=`, decimal numbers (including
scientific notation), unary signs, parentheses, `+`, `-`, `*`, `/`, and
case-insensitive references to cells on the same sheet. For example,
`=(A2 - 273.15) / 10`. Multiplication and division bind more tightly than
addition and subtraction, and operators at the same precedence associate to
the left. The sheet has 128 addresses (A1:H16), a 512-byte limit per formula,
and a 32-level limit on nested parentheses and unary signs. Arithmetic uses
binary64 scalars with no automatic unit conversion.

Choose **Process input** in the cell editor to read a fixed input in SI units.
The available fields are the Set scalar fields in each unit's selected mode.
The binding follows later edits to that input. Clearing the input, changing
its mode, or deleting the unit produces a cell diagnostic. Stream bindings
read the solved process state, which reflects any Set writes.

Material bindings read molar flow (mol/s), mass flow (kg/s), temperature (K),
absolute pressure (Pa), or molar enthalpy (J/mol). Energy bindings read signed
duty (W), positive into the stream destination. The Results section previews
formulas, numbers and fixed inputs as you edit. Select **Solve** to update
stream-bound cells from the final process results, including converged
recycle streams. Empty streams can report zero flow. State properties need a
thermodynamic state. Cell errors appear alongside independent results.

Select **Replace cells from CSV…** to load a headerless UTF-8 grid starting at
A1. The file may have a UTF-8 BOM and LF or CRLF record endings. Within a
quoted field, commas and line breaks are literal and doubled quotes encode a
quote. Unquoted empty fields leave cells empty, unquoted finite decimals
create numbers, and quoted fields create text. Other unquoted strings also
create text, including strings starting with `=`. Enter an expression in
**Formula** mode to evaluate it. An empty file clears the sheet. CSV is
limited to 256 KiB and A1:H16. The entire file must parse before cells change.

Select **Export values to CSV…** to write the occupied rectangle as UTF-8
with CRLF record endings. Formula and binding results are exported as
values, and errors are exported as quoted `Error:` text. Solve before
exporting a sheet with stream bindings. Export quotes all text and prefixes
an apostrophe when it starts with an apostrophe, tab or line break, or the
first non-space character is `=`, `+`, `-` or `@`. Import removes that marker
from quoted fields, so those text values round trip.

Select **Export cell via Set** for a numeric cell, then choose its output
quantity in SI units and a compatible process target. Direct input and
stream bindings supply their own quantity. Formulas and numbers require an
explicit output quantity. A target's mode must support the field and its
saved value must be blank. Each field can have one Set writer. Set copies the
value during calculation and validates it against the target specification.
The saved target remains blank. A connected Set reads the selected cell's
dependencies on each calculation pass. Links that create process dependency
cycles are rejected. A cell error in an exported dependency fails that Set
calculation, while errors in other cells leave process results available.
Read-only bindings preserve the process calculation order.

Project format 4 stores cells, Set links and the optional result snapshot.
A legacy Spreadsheet block opens with an empty sheet.

The legacy multiplier and selector can exchange material with the modeled boundary.
The multiplier's external material is the inlet scaled by `factor − 1` at its existing state.
The selector forwards its chosen inlet as-is, including zero flow, and records
the other inlets as external outflow. Each unselected inlet carries its own
enthalpy across the boundary, so no mixing or flash is needed. These units
have zero heat duty. Results record the signed total and component molar
flows and their carried enthalpy, with positive flow into the flowsheet.
The same component and energy closure checks include these terms in both
acyclic solves and final recycle closure.

Virtual Stream, the legacy specifications and the optional exchange result are
stored in project format 4. Existing multiplier and selector records retain
their ports and stored settings. If the record omits the legacy factor or
selection, enter the missing value before solving. The engine revision marks
results from older balance rules stale.

The steady-state tank carries the inlet flow and overall composition to a
single equilibrium outlet, including both phases when the fluid splits.
It uses TP for an assigned outlet temperature and PH for an assigned duty
or adiabatic pressure loss. Adiabatic service at unchanged pressure preserves
the inlet phase state. The optional energy inlet reports the calculated or
specified duty to a calculated energy source. Empty inlets give empty
outlets and a zero-duty warning. Inventory, level and time-dependent
operations are outside the steady-state model. Existing v4 tank records
default to adiabatic operation and zero pressure drop.

For a FEL-1/FEL-2 capacity estimate, select **Storage capacity** under **FEL
tank sizing**, enter the storage or hold-up interval in seconds and the
working fill fraction, then run the ordinary project solve. The estimate
uses the positive, single-liquid-phase bulk outlet at its solved
temperature, pressure and composition. The package's engineering liquid
molar volume in m³/mol converts outlet molar flow to volumetric flow
`Q` in m³/s. For constant throughput, integrating `Q` over the specified
interval gives `V_working = Q × interval`. The total internal capacity is
`V_total = V_working / working_fill_fraction`. The fill fraction is the
usable volume divided by total internal volume, in (0, 1]. Choose it to
account for any reserved heel, freeboard and capacity allowance required
by the design basis.

For a **Vertical flat-ended cylinder** with a prescribed inside diameter
`D` in metres, dividing total capacity by the circular cross-section
gives the inside height `H = 4 V_total / (π D²)`. This ideal interior has
a uniform cross-section with no head volume or internal displacement.
The estimate covers capacity and these optional internal dimensions.
Mechanical and code design, venting and relief, variable-flow surge
analysis, and the suitability of the specified interval and fill
fraction require separate engineering.

The tank Results panel reports capacity and the density method and
validity, or the reason sizing is unavailable. An unassessed engineering
density is labelled as such. Zero flow, vapor or multiple phases, absent
engineering density and values outside its domain give sizing diagnostics.
Sizing is optional in v4 project records and its inputs and results
round-trip with the project. Its diagnostics are independent of the
steady-state balance.

Balance Audit evaluates an envelope after the process converges, including
recycle closure. Select each crossing material or energy stream once and
mark it In or Out. Energy follows its stream direction and retains the
solved duty's sign. An audit has no physical ports; several audits can
reference the same stream. For each unit inside the envelope, add its
process terms as In when they are relevant. These terms include external
 material exchange and its enthalpy, component generation and the negative
 standard heat of reaction, the negative change in gravitational potential
 energy, and the net unit duty less duties already
represented by connected energy streams. Reference energy streams
separately where they cross the envelope. Internal transfers cancel within
the envelope.

Results show outlet-minus-inlet component residuals (mol/s) and energy
residual (W). The component closure budget is 1e-8 relative to the sum of
absolute component-flow contributions. The energy closure budget is 2e-9
relative to the largest of absolute energy contributions summed, the
summed material thermal scale, and 1 W. A mismatch raises a warning and
retains the residuals and process results. Duplicate or unavailable
references are input errors. Project format 4 stores the reference IDs,
directions, and results. Referenced inputs can independently stale the audit.
Older Balance blocks keep their original ports and connections on load.
Disconnect those ports and choose **Switch to Audit** to configure an audit.

[Aspen Plus User Guide, chapter 25](https://web.ist.utl.pt/ist11038/acad/Aspen/AspUserGuide10.pdf).

### Balance total molar flow solve

Choose **Solve total molar flow**, select one Feed whose molar flow is blank,
and enter increasing, finite flow bounds with a nonnegative lower bound.
Mark at least one distinct material stream **In** and one **Out**. The
equation is the sum of outlet molar flows minus the sum of inlet molar flows.
Enter a strictly positive absolute tolerance for that residual. The editor
uses the project's display units and the project stores values in mol/s.

Balance owns exactly one typed input and one equation, giving one variable
minus one equation and zero degrees of freedom before checking rank.
The other unit inputs must be specified normally or supplied by valid Set
links. A fixed value or another logical writer cannot own the selected
feed flow. A flowsheet can contain one outer solve block, either Balance
solve or Adjust, alongside any number of read-only Balance audits.
Composition, component-flow and energy equations, non-feed variables, and
coupled solves are outside this mode. Energy streams and unit terms remain
available in Audit mode.

Use a continuous operating range on one process branch. Each trial
recalculates the process and closes any recycle before reading the signed
crossings. The endpoints must bracket zero or one must meet the tolerance.
Both endpoints and a probe near the accepted point must show a nonzero
numerical response. The scalar rank check compares the change in residual,
scaled by the larger total inlet or outlet flow, with the change in input
as a fraction of bound width. It requires a normalized secant magnitude
above 1e-7 and a scaled response above 128 machine epsilons. The local
probe moves 0.1% of the bound width toward the farther endpoint. An
identically closed envelope has rank zero and cannot determine a feed flow.

The solver uses at most 66 bracket trials and one rank probe. An
infeasible bracket, rank deficiency, inner solve failure, cancellation,
precision exhaustion, or exceeding the trial limit returns a failure
without publishing a partial calculation. Success publishes the converged
process results from the accepted trial, the effective feed flow, the
signed residual and the number of trials. The authored Feed input stays
blank. Changing the equation, its reference inputs or the feed conditions
stales dependent results. Project format 4 stores the tagged solve mode and
its optional result. Existing audit and legacy records load as before.

### Adjust design specification

Add one Adjust from **Logical**. Choose a measurement, its setpoint and an
absolute tolerance. Choose the adjustable input and set its inclusive lower
and upper bounds. The bounds use the input's units. The setpoint and tolerance
use the measured quantity's units, with a difference unit for temperature or
pressure tolerance. Calculations and project records use SI.

Adjust shares the typed references in the Set table below. The measurement and
input can have different dimensions. For example, vary the splitter fraction
to reach a product molar flow. Set the unit's specification mode first and
leave the adjustable input blank. Each input can have one writer. Set can own
a different input, including another field on the same unit.

The solver evaluates the lower bound first, then the upper bound if needed.
An endpoint within the tolerance is accepted. Otherwise the endpoint
measurements must straddle the setpoint and the solver bisects the bracket.
Each trial runs the full process solve and converges any recycle before
reading the measurement. Cancellation, inner failure, an unavailable
measurement, a missing bracket, and failure to meet the tolerance at floating
point precision or within 66 trials all prevent publication of a trial result.
Choose bounds over a continuous operating range where the inner model can
solve. The method does not search unbracketed roots or choose among multiple
solutions. Recycle accuracy can limit the attainable outer tolerance.

The accepted result records the adjusted input, measured value, signed
residual and trial count. Adjust adds no material, energy, or process terms to
the flowsheet. Trial inputs are temporary. Format 4 stores the specification
and optional result. Earlier format 4 placeholders load with an empty
specification, and deleted references stay unresolved until edited.
The palette uses the existing logical `ADJ` box. The ISO 10628-2 catalog has
no portless design-specification symbol.

### Set links

Add Set from **Logical**, then select its source and target in the specification
panel. Choose the target unit's specification mode and leave the linked input
blank. Each target input accepts one writer. Changing the target mode, entering
a fixed value, or deleting a referenced stream or unit makes the link invalid
until it is corrected. The Messages panel identifies the Set block.

| Source | Compatible targets |
|---|---|
| Material stream temperature (K) | Feed temperature or heater, cooler or separator outlet temperature |
| Material stream absolute pressure (Pa) | Feed or valve outlet absolute pressure |
| Material stream molar flow (mol/s) | Feed molar flow |
| Material stream molar vapor fraction (0 to 1) | Splitter fraction to outlet 1 |
| Heater, cooler or separator duty (W, positive into the source unit) | Heater, cooler or separator duty |

Set copies the value in SI with no scale or offset. The target retains its
usual sign, range and process checks. A zero-flow source can supply its flow
value. Temperature, pressure and vapor fraction require a calculated state,
and the package must report a vapor fraction to use it as a source. Set itself
transfers no material or heat. The target unit solves and balances normally.

The engine runs the source producer before Set and Set before the target.
Links can form acyclic chains across branches. A cycle containing Set is
rejected even with explicit tear guesses. For a non-Mixer tear inlet, Solve
initializes from the nearest upstream feed and evaluates its Set inputs as their
dependencies and tear guesses become available. If initialization cannot
proceed because a required tear lacks a guess, supply explicit tear states
through the solver API.

Format 4 stores optional typed `source` and `target` records. An older empty
Set record opens as an unconfigured Set. References use stable stream and unit
identifiers, and linked results become stale when their source, link or target
inputs change. The palette uses the project's existing `SET` box because
ISO 10628-2 has no logical Set symbol.

## Reactors

Conversion, yield, equilibrium, Gibbs, stirred-tank, plug-flow and batch reactors
(#191–#197) run through the flowsheet engine and desktop. See the
[reactor model and validation record](a17-reactors.md) for specifications,
formation-basis balances, kinetic rate bases and supported limits.

## Columns

| Kind | Issue | Status | Specification | Validation / reference | Notes |
|---|---|---|---|---|---|
| Shortcut column | #185 | calculated | Light and heavy key, light-key recovery to distillate and heavy-key recovery to bottoms (each strictly 0–1, sum above 1), column pressure, total or partial condenser, and one of reflux ratio, multiple of minimum reflux or theoretical stages. | Seven PR/PR-BM cases from the independent teqp/Cantera/SciPy generator `validation/columns/` (binary, ternary with distributing methane, high-pressure let-down feed, partial condenser, specified stage count, both together), checked within the fixture's declared tolerances by `flowsheet-core/tests/shortcut_column.rs`. Project round trip, legacy reload and a headless desktop test. | Fenske–Underwood–Gilliland (Molokanov fit) with Kirkbride feed location. One feed, total or partial condenser, partial reboiler. Reports $N_{min}$, $R_{min}$, $R$, $N$, feed stage and the distillate recovery of every component. Retains ISO asset `s1-x8100-column-general`. |

The [rigorous distillation column](a17-columns-stages.md) (#186) solves
an equilibrium-stage cascade with a total or partial condenser and a partial
reboiler, a condenser and stage pressure-drop profile, and two Aspen-style
column specifications. Choose ideal trays or one
[ideal packed bed sized by HETP](a17-columns-packing.md), with numbered
feeds and liquid and vapor side draws. The [absorber or stripper](a17-columns-stages.md#absorber-and-stripper)
(#187) solves countercurrent adiabatic contact with ideal trays or one HETP
bed, yielding the outlet phase flows and the stage temperature profile.

| Kind | Issue | Status | Specification | Validation / reference | Notes |
|---|---|---|---|---|---|
| Rigorous distillation column | #186 | calculated (partial) | Condenser pressure plus condenser drop and a per-stage or whole-column drop; total, partial-vapor or partial vapor-and-liquid condenser; top specification (reflux ratio, reflux rate, distillate rate, condenser duty, distillate mole fraction or recovery) and bottom specification (distillate fraction, bottoms rate, reboiler duty, boilup ratio, bottoms mole fraction or recovery); 1–24 ideal trays or one HETP bed; numbered feeds, liquid and vapor side draws. | `distillation-v1.json` (PR/PR-BM ethane/propane), `extended-v1.json` (PR methanol/water at 1 atm, PR propane/methanol to 430 K) and `specs-v1.json` (partial condensers, vapor draw, pressure drop, reboiler duty, purity/boilup, condenser duty/recovery) from independent teqp/Cantera/SciPy generators; `flowsheet-project/tests/{distillation_column,columns_domain,column_specifications}.rs`. NRTL-IG methanol/water and GERG-2008 behaviour tests; liquid–liquid split, unsupported-package and infeasible-specification failures; headless desktop form test. | Any package component; package bubble/dew domain. Stage liquid–liquid check with the package VLLE flash. No tray efficiency, side heaters, subcooling or stage-temperature specifications. Specification fields added behind format version 4. |
| Absorber / stripper | #187, #241 | calculated (partial) | Column pressure; 1–24 ideal trays or one HETP bed; or (#241) a **rate-based** packed bed (up to the 20 bar absolute transport ceiling with supported hydraulics): packed height, diameter, metal Pall rings 25/50 mm (Perry's Table 14-13), Onda 1968 mass transfer with a user σc, effective-diffusivity two-film model, 1–24 segments, interfacial-area factor, optional trace-component transport basis. | `absorber-v1.json` (PR/PR-BM ethane/propane) and the methane/CO2/methanol-solvent case of `extended-v1.json`; `flowsheet-project/tests/{absorber,columns_domain}.rs`, NRTL-IG behaviour test. Rate-based: `rate-based-v1.json` (PR/PR-BM nitrogen/methanol/water scrubbing at 2–2.5 bar, segment profiles and hydraulics; published worked examples of Fuller, Wilke–Chang and Robbins) from the independent generator, large-area limit against the equilibrium stages, pressure, flooding, wetting and transport failures, round trip and legacy reload (`flowsheet-project/tests/rate_based_absorber.rs`). | Any package component; stage temperatures in the package bubble/dew interval, pressure bounded by the package's TP/PH operations. Same liquid–liquid check. Rate-based: [a17-columns-rate-based.md](a17-columns-rate-based.md); needs package transport properties, engineering liquid density and Fuller/Wilke–Chang data (eight transport components, gas ≤ 2 MPa); fixed or coupled pressure, with Robbins, pre-loading Billet–Schultes, Stichlmair, or vendor pressure drop and independent flood capacity. Structured packing, Maxwell–Stefan films, and the rate-based distillation bed remain open. |
| Petroleum fractionator | #190 | calculated (partial) | One main column composed on the rigorous MESH solve: numbered feeds carrying characterised pseudo-components, total / partial-vapor / partial vapor-and-liquid condenser, the distillation top specifications or a total-distillate cut point, a reboiler (with a distillation bottom specification or a bottoms cut point) or stripping steam to an adiabatic bottom stage, liquid side products by molar flow, standard liquid volume flow at 60 °F (M/(SG ρw)) or a TBP / ASTM D86 cut point (temperature at a vol%) or signed 5–95% TBP / D86 gap/overlap with another product (outer Broyden iteration on trial molar flows), pressure profile, 1–24 trays or one HETP bed; pump-arounds (draw stage → return stage at or above it, molar circulation, return temperature or duty, `pump-around duty k` energy outlets) and side strippers on side products (1–24 stages at the draw-stage pressure, steam or reboiler with duty or boilup ratio, vapor returned to a chosen stage, bottoms = product), solved simultaneously with the main column in one Newton system. TBP and D86 5/10/30/50/70/90/95 % points of every product in the results and the desktop (default pseudo-component basis; D86 by inverse Riazi–Daubert, with optional ethane/propane TBP on a 60 °F saturated-liquid-equivalent basis). | `petroleum-v1.json` from the independent teqp/NumPy/SciPy generator (8-cut crude-like TBP curve; two molar draws with reboiler; two volume draws plus a molar draw with partial condenser and pressure drop; steam-stripped with water kij = 0.5 approximation); `flowsheet-project/tests/petroleum_fractionator.rs` (reference agreement, balance closure, infeasible draws, missing characterisation, unsupported packages, round trip, drawn-only legacy record); `petroleum-v2.json` from the independent network-MESH generator (two pump-arounds by return temperature and duty; two reboiled strippers by duty and boilup ratio with a volume-specified stripped product; steam stripper plus pump-around on a steam-stripped column) and `petroleum_side_sections.rs` (reference agreement incl. stripper profiles and all duties, balance closure, infeasible pump-around and stripper failures, nonconvergence, ports, records and results round trip, older records).; `petroleum-curves-v1.json` from the standard-library generator (synthetic curves, every reference product's curves, E3.1 read backwards, a TBP 95 % + D86 50 % cut-point case on the two-draw column); `flowsheet-project/tests/petroleum_curves.rs` and `thermo-data/tests/distillation_curves.rs` (curves, side and end cut points recover the independent columns, combined split-distillate curves, gap/overlap targets from independent curve fixtures, invalid or conflicting specifications, round trip, results without curves). | [a17-columns-petroleum.md](a17-columns-petroleum.md). **Not yet modelled:** gap/overlap controlled by reflux or reboiler degrees of freedom, D86 calibration for light-end blends and liquid-equivalent TBP for unqualified species, three-phase condenser with free-water decant (realistic steam stripping with a cold drum fails as a condenser liquid split), monolithic MultiFrac/SCFrac and heat-integrated section networks (see the [dry two-column recycle benchmark](petroleum-column-coupling.md)), furnace/overflash specifications and refinery correlations beyond the pseudo-component characterisation. Pseudo-components exist in the cubic packages only (250–600 K). Fields added behind format version 4. |

### Shortcut column

The optional [FEL tray sizing screen](a17-columns-shortcut-sizing.md) estimates
physical tray count and tangent-to-tangent height from the solved stage count
and a user-entered tray basis.

The column takes one feed and produces a distillate and a bottoms product.
It has one uniform pressure with no pressure drop. The condenser and
partial reboiler both operate at that pressure. The bottoms leave as
saturated liquid at their bubble point. A total condenser (the default)
returns the distillate as saturated liquid at its bubble point. A partial
condenser returns it as saturated vapour at its dew point. The column
pressure may not exceed the feed pressure: the feed is let down
isenthalpically and keeps its own enthalpy. The inputs are independent. The
operating specification is one of reflux ratio, multiple of minimum reflux
or number of theoretical stages. The keys must be two different
package components, and both must be present in the feed. The light key must
be more volatile than the heavy key at column conditions.

- **Feed condition.** The method takes
  $q=(h_{dew}-h_F)/(h_{dew}-h_{bub})$, using the saturated enthalpies of the
  feed composition at column pressure. Subcooled feeds give $q>1$ and
  superheated feeds give $q<0$.
- **Volatility and split.** Relative volatilities are package K-value ratios
  to the heavy key. Each is the geometric mean of its value at the overhead
  dew point and at the bottoms bubble point. These are iterated together with
  the Fenske total-reflux split to a fixed point, with $\max|\Delta\ln\alpha|<10^{-10}$
  in at most 100 iterations. Fenske (1932) gives $N_{min}$. The
  Hengstebeck–Geddes form gives the non-key distribution, and the key
  recoveries are met exactly.
- **Minimum reflux.** Underwood (1948) gives the minimum reflux from the root
  between the key volatilities. The keys must be adjacent: the model rejects
  a feed component whose volatility lies between them.
- **Stages and feed location.** Gilliland (1940) gives the stage count in the
  Molokanov et al. (1972) form
  $Y=1-\exp[(1+54.4X)/(11+117.2X)\cdot(X-1)/\sqrt X]$, with
  $N=(N_{min}+Y)/(1-Y)$, where $X=(R-R_{min})/(R+1)$. When the stage count
  is specified instead, $Y=(N-N_{min})/(N+1)$, the fit is inverted for $X$
  by bisection and $R=(X+R_{min})/(1-X)$. Stage counts include the reboiler
  and a partial condenser, and exclude a total condenser. Kirkbride (1944)
  gives the number of rectifying stages. The feed stage, counted from the
  top, is that number plus one; a partial condenser is stage 1.
- **Duties.** With a total condenser, $Q_C=(R+1)D(h_{V,top}-h_D)$, where the
  overhead vapour is at the dew point of the distillate. With a partial
  condenser, the condenser equilibrium is the dew point of the distillate
  composition $x_D$. The reflux is the incipient liquid $x_R$ of that dew
  point, so it sits at its own bubble point in equilibrium with the vapour
  distillate. The vapour entering the condenser has the composition
  $y_1=(x_D+Rx_R)/(R+1)$ from the constant-molar-overflow top balance, at
  its dew point. Then $Q_C=D[(R+1)h_V(y_1)-h_D-Rh_R]$. The relative
  volatilities, split and $R_{min}$ are the same for both condensers. The
  reboiler duty $Q_R$ closes the overall enthalpy balance. Both duties must
  be positive. The condenser-duty port reports $Q_C$ and the reboiler-duty
  port reports $Q_R$ to a calculated source or a sink. The net external duty
  is $Q_R-Q_C$.
- **Reported estimates.** $N_{min}$, the Underwood root, $R_{min}$, $R$,
  Gilliland $X$, $N$, the rectifying stages and feed stage, $q$, the key
  relative volatility, both duties, the temperature of the vapour entering
  the condenser, and the fraction of each feed component recovered in the
  distillate (the key and non-key distribution).

The solver fails explicitly when:

- the feed has zero flow or no state;
- a key is unknown, absent from the feed or the same as the other key;
- the column pressure exceeds the feed pressure;
- a bubble or dew point lies outside the package's bubble/dew domain, is near critical, or is a three-phase bubble point (the feed liquid splits);
- the keys are inverted or not adjacent;
- the volatilities do not converge;
- $R_{min}\le 0$, $R\le R_{min}$ or the multiple of minimum reflux is at most 1;
- a specified stage count is missing, not positive, or at most $N_{min}$;
- either duty is not positive or the bottoms are not hotter than the overhead;
- any result is not finite.

It warns when the Gilliland abscissa lies outside 0.01–0.9 or when a non-key
component distributes between the products.

**Domain and limits.** Bubble and dew points use the package's bounded
saturation solver. Under the cubic packages this covers every package component
(including water, methanol and pseudo-components) over the package temperature
interval and 1 kPa–10 MPa ([A13 status, #227](a13-status.md#227-extended-domain)).
A feed whose liquid splits into two liquids is rejected, but the stage
model does not test internal stages for a second liquid, so water–hydrocarbon
systems remain outside the validated scope. The results are design estimates.
Several things are not modelled:

- tray hydraulics, column diameter and efficiencies;
- side draws and multiple feeds;
- a mixed (vapour and liquid) distillate, or a subcooled reflux;
- non-adjacent keys, or more than one Underwood root;
- liquid–liquid phases;
- temperature approaches at the condenser and reboiler utilities.

Constant relative volatility and constant molar overflow are inherent
assumptions of the method.

**Persistence.** Version 4 records store the keys, recoveries, pressure,
operating choice (`ratio`, `minimum_multiple` or `theoretical_stages`) and
condenser. These fields were added behind format version 4 without a
version bump. A record without `condenser` loads as a total condenser, and a
total condenser is not written. An earlier empty `shortcut_column` record
loads with every input unset. Unit results carry the optional
`shortcut_column` estimate. Its `distillate_recoveries` list is empty for
results saved before it was added. Unknown fields and choices are refused.

**Rigorous columns.** The shortcut estimates for $N$, feed stage, $R$ and
$D$ can guide specifications for the [equilibrium-stage distillation
column](a17-columns-stages.md). That column and the absorber both support
ideal trays and HETP beds. Rate-based packing is a later batch; the
[petroleum fractionator](a17-columns-petroleum.md) (#190) reuses the
rigorous column with pseudo-component feeds, side products, stripping steam, pump-arounds and side strippers. Both rigorous
columns take their domain from the package: any package component and the
package's bubble/dew temperature interval, with stage properties from the
package's homogeneous-phase operation (PR/PR-BM/SRK, NRTL-IG and GERG-2008;
EOS-CG-2021 fails explicitly). After convergence every stage is tested for a
second liquid with the package's VLLE flash; a split fails the column, and a
package without VLLE (GERG-2008) publishes a warning that the check was
skipped. A detailed condenser or reboiler heat-transfer model should expose a fixed
temperature approach to a defined utility reference.

## Multiphase

| Kind | Issue | Status | Specification | Validation / reference | Notes |
|---|---|---|---|---|---|
| Three-phase separator | #176 | Calculated | Adiabatic, outlet temperature, or signed duty, with an assigned pressure drop. | Independent PR/PR-BM VLLE TP and physical NRTL-IG invariant PH cases, with balances, in `crates/flowsheet-project/tests/multiphase_separator.rs`. | Vapor, light liquid and heavy liquid outlets. |
| Decanter | #177 | Calculated | Same vessel specifications. The equilibrium state must contain liquid phases only. | Independent NRTL-IG water/1-butanol liquid split, vapor rejection, balances and v4 reload in `crates/flowsheet-project/tests/multiphase_separator.rs`. | Light liquid and heavy liquid outlets. |
| Liquid-liquid extractor | #189 | Calculated (PR, PR-BM, NRTL-IG; GERG-2008 and EOS-CG-2021 fail with `UnsupportedCapability`) | 1–50 ideal stages or a packed section (HETP, height or stage basis); column pressure; isothermal (temperature) or adiabatic; feed phase detect/heavy/light | `validation/multiphase/extractor-v1.json` (Python standard library, NRTL water/methanol/1-butanol, 1, 3 and 8 stages); single stage = VLLE TP flash; adiabatic single stage = VLLE PH flash; balances; project round trip | [a17-multiphase-extractor.md](a17-multiphase-extractor.md). Records added behind format version 4. |
| Three-phase distillation | #188 | Calculated (PR, PR-BM, NRTL-IG; GERG-2008 and EOS-CG-2021 fail explicitly) | 1–24 ideal trays or one packed bed (HETP); feed stage 2..N; column pressure; decanter temperature; reflux liquid light / heavy (whole liquid or reflux ratio) or fractions of both; feed-to-bottoms fraction | `validation/multiphase/three-phase-column-v1.json` (Python standard library, NRTL-IG water/1-butanol, four decanter-only cases covering all reflux modes) and `three-phase-column-vlle-v1.json` (Python standard library, two NRTL-IG water/1-butanol and two PR water/propane cases with two liquids on trays and reboiler); decanter = VLLE TP flash of the condensate; three-phase stage = VLLE PH flash of its contents; balances; energy ports; failure paths; project round trip and drawn-only record | [a17-multiphase-three-phase-column.md](a17-multiphase-three-phase-column.md). Full VLLE stage model: any tray and the reboiler carry one or two liquids, found automatically (phase-count oscillation, nonconvergence and unsupported packages fail explicitly). Per-stage phase counts and both liquids in the results and the desktop. PR water–hydrocarbon kij = 0.5 is the documented VLLE approximation. Records and results added behind format version 4. |

The separator and decanter flash at the inlet pressure minus the specified
nonnegative drop. Outlet pressure must stay positive. Specified outlet
temperature uses the package VLLE/LLE TP flash and calculates duty from the
enthalpy change. Adiabatic operation uses the VLLE/LLE PH flash at the inlet
molar enthalpy, including at zero pressure drop. Specified duty shifts the
PH target by duty divided by the inlet molar flow. Positive duty heats the
fluid. The optional energy inlet reports the signed duty to a calculated
energy source. Empty inlets yield empty outlets and zero applied duty during
recycle iteration. A nonzero duty requires positive inlet flow in the final
result.

The package sorts two liquids by mass density. A lone liquid goes to
`light liquid`, and absent phases have zero flow and no state. The separator
routes a single supercritical phase to `vapor` and retains its phase label.
The decanter fails if a vapor or supercritical phase forms because its
ports carry liquids only. The vessels use the cubic package and NRTL-IG
VLLE/LLE domains. Packages without that operation (GERG-2008 and
EOS-CG-2021) return an unsupported capability error for flowing inlets.
The model assumes equilibrium and steady state. Settling rate, entrainment,
and vessel sizing are outside its scope.

The existing ISO 10628 symbols and port identities are retained. Old version
4 records open in adiabatic mode at zero pressure drop. The independent
reference is `validation/fixtures/vlle-v1.json` from the locked Julia
Clapeyron generator.

## Solids

All 14 kinds are available in the Solids palette. Saved drawn-only records
retain their kinds and ports and require calculation inputs before solving.
The [implementation plan](solids-implementation-plan.md#acceptance-status)
records the acceptance evidence and outstanding qualification.

| Kind | Issue | Calculation available |
|---|---|---|
| Cyclone | #198 | Geometry-based screening grade and pressure loss. [Dry collection](dry-particulate-collection.md) |
| Hydrocyclone | #199 | Specified dry solids and liquor recovery. [Slurry treatment](slurry-purge-treatment.md) |
| Baghouse | #200 | Specified grade and pressure loss. [Dry collection](dry-particulate-collection.md) |
| Rotary vacuum filter | #201 | Specified dry recovery and retained cake liquor. [Slurry treatment](slurry-purge-treatment.md) |
| Solids separator | #202 | Specified bulk dry recovery. [Particle material streams](particle-material-streams.md#specified-solids-separator-and-screen) |
| Crystallizer | #203 | Isothermal binary KCl precipitation with bulk product or geometric seed growth. [KCl limits and evidence](solids-size-change.md#binary-kcl-and-water) |
| Centrifuge | #204 | Specified dry recovery and retained cake liquor. [Slurry treatment](slurry-purge-treatment.md) |
| Electrostatic precipitator | #205 | Specified grade and pressure loss. [Dry collection](dry-particulate-collection.md) |
| Venturi scrubber | #206 | Specified particulate capture, pressure loss, water evaporation and liquor mist carryover. [Wet collection](wet-particulate-collection.md) |
| Crusher | #207 | Specified conservative breakage matrix or calibrated dolomite jaw-gradation interpolation. [Size-change evidence](../validation/solids/size-change-evidence/README.md) |
| Screen | #208 | Specified oversize recovery by size class. [Particle material streams](particle-material-streams.md#specified-solids-separator-and-screen) |
| Dryer | #209 | Specified water evaporation into the carrier gas with duty. [Slurry treatment](slurry-purge-treatment.md) |
| Granulator | #210 | Constant-kernel contact-time calculation and re-rating for a specified count ratio. The glass-bead benchmark rejected the model for physical prediction. [Size-change evidence](../validation/solids/size-change-evidence/README.md) |
| Solids washer | #211 | Complete-mix wash with specified retained cake liquor. [Slurry treatment](slurry-purge-treatment.md) |

The [calcium-looping screening unit](../examples/stress-tests/calcium-looping.md)
tracks CaO, CaCO₃ and CaSO₄ internally and exposes gas and energy ports. The
connectable carbonator and calciner expose the dry bulk sorbent circuit, including
fresh makeup, recycle and purge. The wet train also uses a specified mist
separator.
