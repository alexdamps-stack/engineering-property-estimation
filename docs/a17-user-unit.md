# Native User unit modes

Add **User unit** from the Extensibility palette and choose an operating mode
in the properties panel. All modes run through **Solve**. **Custom Unit** and
**Calculator** use the same bounded arithmetic as Spreadsheet. Cell addresses
run from A1 through H16.
Formulas accept numbers, cell references, parentheses, and `+`, `-`, `*`,
and `/`, with an optional leading `=`. A formula is limited to 512 bytes
and 32 levels of nesting. Use SI values. Arithmetic leaves dimensional
analysis and conversions to the author. A directly mapped typed value
must match its destination quantity.

## Custom Unit

Connect material ports `in` and `out`. Make cells for inlet values, numbers
or formulas. Inlet values include total molar flow (mol/s), mass flow (kg/s),
temperature (K), absolute pressure (Pa) and molar enthalpy (J/mol) on the
project package's reference. Optionally map a cell to the outlet pressure.
The inlet pressure is used when no pressure cell is mapped.

Choose an adiabatic outlet, an outlet temperature cell, or a signed duty
cell. For example, set A1 to inlet temperature and B1 to `=A1 + 30`.
Choose outlet temperature and map it to B1 to heat by 30 K. Solve uses the
selected property package for the TP flash and calculates the necessary
duty. Specified duty and adiabatic pressure changes use a PH flash. A duty
of zero at unchanged pressure in those modes carries the inlet state through.
The optional `duty` port reports the net duty to a calculated Energy Source.
Positive W enters the process.

The contract is steady state with one bulk fluid inlet and outlet, no
reaction or external material exchange, and no change in kinetic or
gravitational potential energy. Total molar flow and each package component
flow carry through. The sequential engine checks component balance and
`H_out - H_in - Q` with its ordinary tolerances. A zero-flow inlet gives an
empty outlet and zero duty. A nonzero duty at zero flow fails, and a mapped
output that requires a property of an absent state fails. Invalid dimensions
for direct mappings, nonpositive pressure or temperature, arithmetic errors,
or an unavailable or invalid flash fail the unit.

## Equation Model

Connect the same material inlet and outlet as a Custom Unit. Choose
**Equation Model** and use **Load model example** for an editable starting
point. For a fixed 30 K temperature rise, enter the following model.

```text
param delta_T = 30
let T_out = T_in + delta_T
```

Inlet variables are `T_in` (K), `p_in` (Pa absolute), `n_in` (mol/s),
`m_in` (kg/s) and `h_in` (J/mol on the package reference). Define one or
more outlet quantities from the table. Use at most one thermal output.

| Output | Effect |
|---|---|
| `p_out` | Absolute pressure in Pa. Defaults to inlet pressure. |
| `T_out` | Outlet temperature in K. The package runs a TP flash and calculates the duty. |
| `Q` | Signed duty in W into the unit. The package runs a PH flash as needed. |

Omit both thermal outputs for adiabatic operation. Flow and composition
carry through and the ordinary material and energy balance checks apply.
A connected duty port reports the resulting duty. See **Equation values (SI)**
in the results for the evaluated parameters, definitions and solved unknowns.
An empty inlet has zero mass and molar flow. Expressions that read its
temperature, pressure or enthalpy require an inlet state, and an empty stream
accepts only zero duty.

For an implicit model, declare unknowns with initial guesses and write one
equality per unknown. The radiant heater example balances radiation to a
wall against convection into the process, using the inlet temperature as
the bulk temperature for the film correlation.

```text
param T_source = 650  # K
param rad = 3e-8      # Emissivity × area × Stefan–Boltzmann constant, W/K^4
param UA = 120        # Process film conductance, W/K
unknown T_wall = 350  # K
unknown Q = 5000      # W
eq Q = rad * (T_source^4 - T_wall^4)
eq Q = UA * (T_wall - T_in)
```

Use one statement per line and `#` for comments. Declare each case-sensitive
name before use. `param` and initial guesses take numeric literals. `let`
defines an expression and `eq` relates two expressions. The operators are
`+`, `-`, `*`, `/` and `^` (right-associative power), with parentheses and
`abs`, `exp`, `ln` and `sqrt`. Use consistent SI dimensions in the equations.

The local solver handles up to 12 simultaneous steady-state algebraic
unknowns inside a sequential flowsheet. It uses damped Newton steps and a
scaled residual tolerance of `1e-9`. Each equation's residual is divided by
the larger of 1 in its SI units and the absolute initial values of its two
sides. For very small physical quantities, normalize the equation by a
representative scale. Provide guesses near the physically relevant solution.
The model is limited to 48 statements and 8 KiB. Syntax, missing degrees of
freedom, singular Jacobians and failure to converge produce unit diagnostics.

## Module Assembly

Select **Open model builder** on a User unit to assemble the physics on an
internal canvas. **Load starter heater** places the process inlet and outlet,
heat-transfer law, material/energy balance and outlet property modules with
their connections. To assemble it manually, use the module palette and connect
the typed ports on the canvas or through the inspector's connection selectors.
Select which parameters to expose in the main unit inspector, then choose
**Back to flowsheet** and **Solve**. [Starter walkthrough and visual reference](design-reference/model-builder/README.md)

The assembly solves a steady-state heat-transfer model with one external
material inlet, one outlet and an optional reporting duty port. The package
calculates the trial outlet at absolute pressure `p_in - dp`. The balance
equates the enthalpy-flow rise to the duty from the connected heat-transfer
module. Review the final duty, stream state and balance residuals under
**Solved values (SI)**.

Select the heat-transfer module and choose **Fork heat-transfer law** to write
an equation or a piecewise routine. Either implementation receives `T_in`
and `T_out` in K and `p_out` in Pa absolute. Its instance parameters are
`UA` in W/K and `T_utility` in K. The equation form uses `Q = expression`
with signed W into the process. A routine can use ordered `let` definitions,
`if comparison => expression` branches, and a final `else => expression`.
The first matching branch supplies the duty. This example applies a reduced
conductance below 350 K.

```text
let driving_force = T_utility - (T_in + T_out) / 2
if T_in < 350 => 0.6 * UA * driving_force
else => UA * driving_force
```

Save and replace the selected module to reuse its wires and parameter values.
The project library exposes saved definitions for placement or replacement in
another assembly. Each instance has its own parameter overrides.

## Calculator

Calculator has no ports. Configure cells to read fixed process inputs or
calculated material and energy streams, enter numbers, and evaluate formulas.
Choose which cells write to process specifications. Each cell can write to
one target, and a Calculator can write several targets. Select a target in
its existing specification mode and clear its fixed value first. Supported
targets are feed temperature, pressure and molar flow, heater/cooler and
separator outlet temperature or duty, valve outlet pressure, and splitter
fraction. The target label gives the output's SI units.

Solve orders the process producers of each mapped cell's reachable stream
inputs before the Calculator and the target units after it. Fixed process
input cells read saved values. To read an earlier calculated value, bind a
cell to the resulting stream. Several writes to the same specification
conflict, including writes from Set and Spreadsheet exports made through
Set. Formula cycles and dependency cycles through the process graph fail
with diagnostics. This mode uses direct assignment with no iteration on
Calculator dependencies. An error in a required output or its inputs fails
the solve. Other cell errors can be inspected in the results.

Writes affect the calculation's working specifications. Saved input fields
stay unset, and successful results show the working values and are marked
stale when upstream inputs change. Failure or cancellation produces no
partial results and leaves saved inputs intact.

## Saved projects

Modes are saved as optional tagged configurations on the existing
format-4 `user_unit` record. An older unconfigured record opens with its
original material and energy port identities. Choose a mode before solving
it. Disconnect streams before changing a connected block to Calculator.
Changing modes starts a fresh set of mappings. Earlier versions of the app
can open unconfigured records and may reject configured records.

Module definitions and wiring are saved with the unit specification. Module
positions are saved alongside the flowsheet layout. Moving a module preserves
result currency. Changes to the model input or the physics mark affected
results as stale.

The existing generic User unit drawing covers all modes. Connection
points come from the selected mode. The modes are native to Flowsheet
Simulator and run without extra runtime components.

To run the focused regression checks, use
`cargo test --locked -p flowsheet-project --test user_unit`,
`cargo test --locked -p thermo-desktop --test ui user_unit_mode_editor` and
`cargo test --locked -p thermo-desktop --test ui desktop_equation_model`.
For module assemblies, use
`cargo test --locked -p flowsheet-core -p flowsheet-project --test module_assembly`
and `cargo test --locked -p thermo-desktop --test ui desktop_module_builder`.
