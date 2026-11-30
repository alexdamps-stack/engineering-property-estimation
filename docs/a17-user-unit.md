# Native Custom Unit and Calculator

Add **User unit** from the Extensibility palette and choose an operating mode
in the properties panel. Both modes run through **Solve** and use the same
bounded arithmetic as Spreadsheet. Cell addresses run from A1 through H16.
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

Both modes are saved as optional tagged configurations on the existing
format-4 `user_unit` record. An older unconfigured record opens with its
original material and energy port identities. Choose a mode before solving
it. Disconnect streams before changing a connected block to Calculator.
Changing modes starts a fresh set of mappings. Earlier versions of the app
can open unconfigured records and may reject configured records.

The existing generic User unit drawing covers both modes. Connection
points come from the selected mode. The two modes are native to Flowsheet
Simulator and run without extra runtime components.

To run the focused regression checks, use
`cargo test --locked -p flowsheet-project --test user_unit` and
`cargo test --locked -p thermo-desktop --test ui user_unit_mode_editor`.
