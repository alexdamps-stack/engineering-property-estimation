# User unit model builder

Open the editable [Light Classic](index.html), [Dark Classic](index.html?theme=dark),
[High Contrast](index.html?theme=contrast) or [compact](index.html?compact=1)
preview from disk. The controls also show the [user-authored law in place](index.html?law=authored).
The compact reference keeps the palette and inspector visible for comparison
with the graph. The compact desktop builder exposes those panels through its
**Module palette** and **Module inspector** menus.

The preview uses [HTML](index.html) for the workspace, [CSS](preview.css) for
theme and layout tokens, and [JavaScript](preview.js) for the module cards and
editable SVG port and wire geometry. The desktop uses the shared egui drawing
functions in [model_builder_visual.rs](../../../crates/thermo-desktop/src/model_builder_visual.rs)
with the active desktop theme.

## Cards, ports and wires

Use the module name as the card title. Keep inlet labels at the left and outlet
labels at the right. Show the unit for temperature, pressure and duty beside
the port name. Include the direction and quantity in the port control's
accessible name. Position the port anchors in the graph layout and paint the
markers at those anchors. Draw wires behind cards in output-to-input order,
with an open arrow near the receiving port when the final segment has room.

| Tile | Glyph | Example |
|---|---|---|
| Boundary | I/O | Process inlet / Process outlet |
| Correlation | f | Heat-transfer law |
| Balance | BAL | Material/energy balance |
| Property calculation | TP | Outlet properties |
| User-authored | fx | Film correlation |

| Type | Port marker | Wire | Desktop theme ink |
|---|---|---|---|
| Material | Hollow 8-point square | Solid | Operating |
| Energy | Hollow 10-point diamond | 7-point dash, 4-point gap | Warning |
| Scalar | Hollow 8-point circle | Dots at 5-point intervals | Method |

The compact design keeps the same names, shapes, wire styles and units.
Selection uses the desktop selection border and fill. A continuous outer
outline marks keyboard focus, including when a card is selected. A separate
ring marks a compatible target while connecting. A cross marks an invalid
target or proposed route, with the rejection reason beside the connection
controls. Keep the port type visible beneath these marks.

Use the simulator's status glyphs and labels for **Underspecified**, **Ready
(not solved)**, **Solved**, **Warning**, **Failed** and **Stale (recalculate)**.
Stale values keep their text contrast and carry the stale label. A diagnostic
that names a module can select it and bring it into view.
[Flowsheet and UI proposal](../../flowsheet-and-ui.md)

The outer PFD continues to use the project's generic `USER` drawing in
[`symbols.rs`](../../../crates/thermo-desktop/src/symbols.rs) with anchors
defined in [`view.rs`](../../../crates/thermo-desktop/src/view.rs). The
heater example uses that generic drawing on the flowsheet. The internal
cards represent model relations. [ISO 10628 library](../iso-10628/README.md)

## Build and solve the starter heater

1. Use **SI** display units. Create a Peng–Robinson project with explicit zero
   binary interactions and the components methane and ethane. Connect a
   **Feed** to a **User unit** and the unit's outlet to a **Product**. Set the
   feed to 300 K, 500,000 Pa absolute and 2 mol/s with mole fractions 0.60
   methane and 0.40 ethane. Connect an optional **Energy source** to the duty
   inlet to report the calculated duty on an energy stream.
2. Select the **User unit**, choose **Open model builder**, then **Load starter
   heater**. To assemble the same model manually, place the five named modules
   from the palette and connect the ports below. Use the canvas or the
   **Connect ports** selectors in the module inspector.
3. Keep the defaults of `UA = 100 W/K`, `T_utility = 450 K` and `dp = 0 Pa`.
   Expose `UA` and `T_utility` on **Heat-transfer law** and `dp` on **Outlet
   properties** to edit them from the placed User unit. The starter already
   exposes all three. Choose **Back to flowsheet** and **Solve**.
4. Open the User unit's results or the builder's **Solved values (SI)**.
   Expect about **404.035943 K** at the outlet, **500,000 Pa** absolute,
   **9,798.202847 W** duty into the process and an `energy_residual_w` near zero.
   The acceptance case closes the energy balance within `0.0001 W` and both
   component residuals are zero. The outlet keeps the feed composition and
   2 mol/s flow. Check the project result provenance for Peng–Robinson with
   the configured zero-interaction policy.
5. In the builder select **Heat-transfer law**, choose **Fork heat-transfer
   law**, keep the **Equation** implementation, and name it **Film correlation**.
   Enter the equation below and choose **Save and replace module**. The
   replacement retains the port connections and instance values. Solve again
   and compare the outlet temperature, duty and residual against step 4.
6. Save and reopen the project. Load the starter on a second User unit with the
   same feed conditions and choose **Replace module** → **Film correlation**
   on its heat-transfer module. Set that unit's `UA` to **60 W/K** and solve.
   Its duty is lower and the first unit retains **100 W/K**. An edit to one
   instance's conductance makes its earlier results stale until the next solve.

| Output | Input | Port |
|---|---|---|
| Process inlet | Material/energy balance | `feed` |
| Process inlet | Outlet properties | `feed` |
| Process inlet | Heat-transfer law | `T_in` (K) |
| Outlet properties | Material/energy balance | `outlet` |
| Outlet properties | Process outlet | `outlet` |
| Outlet properties | Heat-transfer law | `T_out` (K) |
| Outlet properties | Heat-transfer law | `p_out` (Pa absolute) |
| Heat-transfer law | Material/energy balance | `Q` (W) |

The built-in law computes `Q = UA * (T_utility - (T_in + T_out) / 2)`.
The authored form averages the two approach temperatures and keeps the same
inputs `T_in`, `T_out`, `p_out` and output `Q`. Pressure is available to the
law through its port contract. The outlet property calculation uses
`p_out = p_in - dp` and evaluates trial outlet states in the project's package.
The balance closes `n_in * (h_out - h_in) - Q = 0` on a consistent enthalpy reference.

```text
Q = UA * ((T_utility - T_in) + (T_utility - T_out)) / 2
```

The engine provides the starter through
[`ModuleAssemblySpec::heater_starter`](../../../crates/flowsheet-core/src/units/simple_logical/module_assembly.rs).
The [project regression](../../../crates/flowsheet-project/tests/module_assembly.rs)
covers the same graph, feed, package and parameter values through solve, save,
reload and instance edits.
