# Flowsheet and User Interface — Proposal

Date: November 7, 2026; decisions updated November 8, 2026. Status: **A8 and A9 decisions recorded in section 5.** This document describes how the flowsheet engine (A8) behaves and how the desktop interface (A9) looks and works. Remaining items marked *proposed* (for example undo/redo, typed-unit input and localization) are not implemented yet. The GUI framework decision (section 4.7) is based on the prototype described in the [development plan](development-plan.md), section 8; the implementation record is [A9 status](a9-status.md).

## 1. Target users and design principles

The [process symbol reference](design-reference/iso-10628/README.md) supplies 296
editable SVG equipment, valve, and piping drawings with a searchable catalog and
AI reuse guidance. Use it when selecting canvas graphics; symbol availability
does not imply an implemented unit-operation model.

The users are **process engineers**. They know commercial and open simulators (Aspen HYSYS/Plus, DWSIM, UniSim) and expect a process flow diagram (PFD), forms for specifications, stream tables, and engineering units. Design principles that follow from this:

- **Familiar conventions over novelty.** Canvas with unit symbols and streams, a properties panel, and a stream table, as in established simulators.
- **Traceability.** Every result shows its property package, model and data version, and solver status. Values are never shown without a status.
- **No silent wrong numbers.** Stale, out-of-domain, and failed results are visibly different from valid results. `NaN` is never displayed.
- **Keyboard and clipboard friendly.** Engineers move numbers between the simulator, spreadsheets, and reports all the time.
- **Small, dependable scope first.** The demonstration process must work end to end before more unit operations are added.

## 2. Flowsheet engine contract (A8)

### 2.1 Solution approach — *proposed: sequential-modular*

Unit operations are solved one at a time in topological order of the stream connections. Each unit receives fully defined inlet streams and computes its outlets with the property package.

Reasons: easy to understand and diagnose (a failure points to one unit), matches what process engineers know, and is sufficient for the acyclic demonstration process. [A10](a10-status.md) adds deterministic tear streams and bounded direct substitution, with closure checks, cancellation and project/desktop support. Wegstein acceleration and an equation-oriented solver remain outside the implemented scope.

### 2.2 Streams — *proposed*

A material stream holds:

| Group | Content |
|---|---|
| State | Temperature, absolute pressure, total molar flow, composition (mole fractions) |
| Phase result | Vapor fraction, phase compositions and flows, phase identification |
| Properties | Molar enthalpy and entropy, molar mass, mass flow, per-phase density, Z, and further properties the package supports |
| Provenance | Property package, model and data versions, calculation status, solver diagnostics |

Energy streams (#171, A17) carry a duty in W, positive in the stream direction, that is, into the destination unit; unit duties keep the convention "positive into the unit" (section 2.3). An energy stream connects energy ports only and is determined by exactly one end: an energy source (specified, or reporting the duty its unit calculates), a heater or cooler that calculates its duty, or a heater set to take its duty from the stream. Details: [A17 architecture](a17-architecture.md), section 7. Use **Properties → Utilities** to define project profiles and service defaults. In the energy connection inspector, assign a service and optionally override its project default. The **Energy streams** results tab lists the effective profile and duty. Equipment that takes its duty from a stream requires a connected energy inlet. Utility fluid calculations require qualified packages as specified in the [utility stream requirements](utility-stream-requirements.md).

Feeds use the default property package. A [stream cutter](stream-cutter.md) can switch a downstream region between PR and PR-BM on an acyclic flowsheet.

### 2.3 Unit operations and specifications — *implemented (A8)*

Each unit has material and optional energy ports, with variable ports where the specification defines them (`flowsheet_core::Unit::ports` and `UnitSpec`). A specification enum stores mutually exclusive choices. Heaters may take their duty from an optional energy inlet and coolers may report duty to an optional energy outlet. The [A17 status](a17-status.md) and [reactor documentation](a17-reactors.md) describe the expanded unit palette and its calculations.

| Unit | Material ports | Specification (choose one where listed) | Defaults | Calculation |
|---|---|---|---|---|
| Feed | 1 out | T, absolute p and total molar flow (mol/s); mole-fraction composition supplied separately, in package component order | — | TP flash |
| Product | 1 in | None | — | Boundary; no calculation |
| Mixer | 2 in (`in 1`, `in 2`), 1 out | Outlet pressure: lowest inlet pressure, or a value not above it | Lowest inlet pressure; adiabatic | Sum of flowing inlet flows and enthalpies, then PH flash |
| Heater / cooler | 1 in, 1 out | One of: outlet T or duty (W, positive into the unit); plus pressure drop | Outlet T; pressure drop 0 | TP or PH flash; duty reported. Optional [heater thermal sizing](heater-sizing.md) in Heater results. |
| Valve | 1 in, 1 out | One of: outlet pressure or pressure drop | Outlet pressure | Isenthalpic PH flash |
| Pipe segment (A17, #183) | 1 in, 1 out, optional heat port reports zero | Flow model, length, inside diameter, Darcy friction factor, elevation change, optional liquid reference density | Incompressible liquid, level pipe, package engineering liquid density | Adiabatic single-liquid, low-Mach single-vapor, or homogeneous vapor–liquid flow with Darcy–Weisbach friction, signed elevation head, and package PH states. [Pipe models](a17-status.md#pipe-segment) |
| Two-phase separator | 1 in, 2 out (`vapor`, `liquid`) | Adiabatic, or one of outlet T / duty; plus pressure drop and optional [FEL sizing basis](separator-sizing.md) | Adiabatic, pressure drop 0, FEL sizing off | Flash at outlet conditions; if single phase, the absent outlet carries zero flow, no state and a warning |
| Splitter | 1 in, 2 out (`out 1`, `out 2`) | Fraction of the inlet flow to `out 1`, 0 to 1 | — | Inlet state copied to both outlets |
| Virtual Stream (A17, #173 and #174) | 1–12 numbered inlets and 1–12 numbered outlets | Source inlet and a nonnegative flow factor per outlet | 1 inlet, 1 outlet, source inlet 1, factor 1 | Copies the source state without a flash. Reports the signed excess or deficit of material and enthalpy across all ports. |
| Heat exchanger (two-stream) | 2 in (`hot in`, `cold in`), 2 out (`hot out`, `cold out`) | Choose hot outlet T, cold outlet T, transferred duty, or a fixed hot- or cold-end approach. Assign both pressure drops. | Hot outlet T; pressure drops 0 | Hot-to-cold duty with terminal crossover checks. Fixed approach uses the opposite inlet to set the selected outlet. Optional [FEL sizing](fel-heat-exchanger.md) estimates conductance and surface area from the solved case. |
| Distillation column (A17, #186) | Numbered feeds, liquid distillate and bottoms, optional numbered liquid draws | Pressure, reflux ratio, distillate fraction, and stage assignments. Choose ideal trays or a packed bed specified by HETP. | Five internal trays and feed at stage 2 | PR or PR-BM equilibrium cascade with a total condenser and partial reboiler. Reports stage temperatures and both duties. [Column model](a17-columns-stages.md) |
| Absorber (A17, #187) | Gas and liquid inlets and outlets | Absolute pressure. Choose ideal trays or a packed bed specified by HETP. | Five ideal trays | PR or PR-BM adiabatic equilibrium contact. Reports both outlet phase flows and stage temperatures. [Absorber model](a17-columns-stages.md#absorber-and-stripper) |
| Pump / compressor | 1 in, 1 out | One of: outlet pressure or pressure increase; plus efficiency | Outlet pressure; efficiency 0.75 | Not calculable yet (see below) |
| Expander | 1 in, 1 out | One of: outlet pressure or pressure drop; plus efficiency | Outlet pressure; efficiency 0.75 | Not calculable yet (see below) |
| Conversion reactor (A17, #191) | 1 in, 1 out | Reactions, each with stoichiometric coefficients by component and one of: fractional conversion of a key reactant or molar extent (mol/s); adiabatic, or one of outlet T / duty; plus pressure drop | Outlet T (required); pressure drop 0 | Reactions applied in order; element balance checked before solving; formation-basis energy balance, then TP or PH flash ([reactors](a17-reactors.md)) |
| Yield reactor (A17, #192) | 1 in, 1 out | Relative mass yields by component; inert components; adiabatic, or one of outlet T / duty; plus pressure drop | Outlet T (required); pressure drop 0 | Non-inert feed mass distributed over the yields; formation-basis energy balance, then TP or PH flash; warning when elements do not balance ([reactors](a17-reactors.md)) |
| Equilibrium reactor (A17, #193) | 1 in, 1 out | Independent reactions, each with K from Gibbs energies or a correlation; fugacity basis (package or ideal gas); temperature approach; adiabatic, or one of outlet T / duty; plus pressure drop | Outlet T (required); package fugacities; approach 0 | Gibbs-energy minimization over the reaction invariants ([reactors](a17-reactors.md)) |
| Gibbs reactor (A17, #194) | 1 in, 1 out | Inert components; fugacity basis; temperature approach; adiabatic, or one of outlet T / duty; plus pressure drop | Outlet T (required) | Gibbs-energy minimization over element balances ([reactors](a17-reactors.md)) |
| CSTR (A17, #195) | 1 in, 1 out | Kinetic reactions (power law or LHHW; concentration, rate and phase bases); volume; adiabatic, or one of outlet T / duty; plus pressure drop | Outlet T and volume (required) | Material balance on the extents at outlet conditions ([reactors](a17-reactors.md)) |
| Plug-flow reactor (A17, #196) | 1 in, 1 out | Kinetic reactions; length and diameter; one of isothermal T, adiabatic, or coolant T and U; plus linear pressure drop | Isothermal T, length, diameter (required) | Adaptive integration along the length ([reactors](a17-reactors.md)) |
| Batch reactor (A17, #197) | 1 in, 1 out | Kinetic reactions; reaction time; isothermal T or adiabatic | Isothermal T and time (required) | Constant-pressure time integration; outlet is the averaged product ([reactors](a17-reactors.md)) |

Pumps, compressors, expanders and the multistage compressor calculate with an isentropic-efficiency model on the cubic package (A14). See the rotating section of the [A17 status](a17-status.md#rotating) for the formulation, inlet-phase rules and validation.

The [FEL compressor sizing screen](compressor-sizing.md) uses a solved single-stage
compressor for suction capacity, driver shaft rating and optional thermal checks.

*Original proposal, not implemented.* The first version of this table also proposed feed flows as mass or standard volume, feed compositions as mass fractions, n-inlet mixers and n-outlet splitters (n−1 split fractions), energy ports on heaters, coolers and separators, and outlet vapor-fraction specifications. These are scheduled in the development plan: extended specifications and n-port units as A15, vapor-fraction specifications after A13.

### 2.4 Specification check

Before solving, every unit's specification is checked (`Flowsheet::spec_issues`) for missing values, non-finite numbers, nonpositive temperatures and absolute pressures, negative flows and pressure drops, split fractions outside 0 to 1, efficiencies outside (0, 1], and a duty whose sign contradicts the unit kind (a negative heater duty or a positive cooler duty). Reactor chemistry is checked for missing or duplicate components, zero coefficients, reactions without a reactant or product, a conversion key that is not a reactant, and mass yields that are all zero. Whether the named components exist in the package, and whether each reaction conserves every element, is checked against the package before any property calculation. Duplicate specifications cannot occur, because each choice is stored as a single enum value. Unconnected ports, a missing feed and, for the acyclic API, unresolved recycles are reported as structural diagnostics. The result is a per-unit status (section 4.6) and a message that names the unit and the field. The solver does not start on an underspecified flowsheet; it reports what is missing.

Checks that need calculated inlet states run during the solve and fail the named unit instead: a valve outlet pressure above its inlet pressure, a mixer outlet pressure above the lowest flowing inlet pressure, a pressure drop that leaves a nonpositive absolute outlet pressure, and an exchanger duty that would cross terminal temperatures. A heater outlet temperature below its inlet, or a cooler outlet temperature above it, is reported as a unit warning on the result, because inside a recycle it depends on the current iterate.

Empty streams can pass through thermal units with a warning. A final result requires positive inlet flow for an imposed nonzero duty. An exchanger needs flow on both sides to meet a duty or change the flowing side's enthalpy to meet an outlet temperature. During recycle iteration, a temporary empty path can propagate so the next pass can establish flow.

### 2.5 When calculation runs — *proposed*

- **Manual solve is the default** (toolbar button and `F5`). An **auto-solve** toggle recalculates after each confirmed edit.
- Calculation runs in a background thread. The interface stays responsive and shows a progress indicator with a **Cancel** button.
- Any edit marks the affected unit and all downstream streams as **stale** immediately (section 4.6), even before the next solve.

### 2.6 Project file — *implemented*

Project files use JSON with a top-level `format_version`. Writers use version 5, and readers accept versions 1 through 5. Version 5 stores project reactions and ordered sets for conversion, equilibrium and kinetic reactors. Readers migrate each format-4 reactor with inline chemistry to its own set, named after the reactor tag, and preserve the reaction order. Version 4 added energy connections and A17 units, including reactor specifications and results. Projects declaring versions 1 through 3 cannot contain A17 unit kinds. A project stores the components, property package selection, reaction library, units, streams, specifications, canvas layout, and display settings. Results include their engine, model, and data provenance. Results with incompatible provenance are shown as stale until recalculated.

Reading and writing support up to 64 MiB, 10,000 units, and 20,000 streams. New identifiers stay within the range of integers that JSON readers can exchange exactly. Duplicate layout entries and stored compositions that have the wrong number of components are rejected. Both the editor and the project API save through an atomic replacement of the destination file.

The optional PI inventory study stores its settings and committed step count in
the project. Open it from the **Flowsheet** menu to run or resume it.
[PI inventory study](a17-dynamic-controls.md)

## 3. Main window

```
┌───────────────────────────────────────────────────────────────────────────────────┐
│ File  Edit  View  Flowsheet  Tools  Help                                          │
│ [New][Open][Save] │ [Undo][Redo] │ [▶ Solve F5] [■ Cancel] [Auto-solve ☐] │ Units: Process metric ▾ │
├──────────┬───────────────────────────────────────────────────────┬────────────────┤
│ PALETTE  │ CANVAS                                                │ PROPERTIES     │
│          │                                                       │ V-100 (Valve)  │
│ Streams  │  [Feed 1]─S1─┐                                        │ Status: Solved │
│  Material│              ├─[M-100]─S3─[E-100]─S4─[V-100]─S5─[D-100]─S6 (vapor)
│  Energy  │  [Feed 2]─S2─┘              │Q-1                     │   └─S7 (liquid)│
│ Units    │                                                       │ Spec:          │
│  Mixer   │                                                       │ ◉ Outlet p     │
│  Heater  │                                                       │   [ 20.0 ] bar(a)
│  Cooler  │                                                       │ ○ Pressure drop│
│  Valve   │                                                       │ Results:       │
│  Separat.│                                                       │ T out  -28.4 °C│
│  Splitter│                                                       │ Vap.fr. 0.912  │
├──────────┴───────────────────────────────────────────────────────┴────────────────┤
│ [Stream table] [Messages (2)] [Diagnostics]                                         │
│           S1        S2        S3        S4        S5        S6        S7           │
│ T  °C     25.0      40.0      31.2     -10.0     -28.4     -28.4     -28.4          │
│ p  bar(a) 50.0      50.0      50.0      49.5      20.0      20.0      20.0          │
│ ...                                                                               │
├───────────────────────────────────────────────────────────────────────────────────┤
│ Package: PR-BM (data v0.3) │ Solved 14:02:11, 6 units, 0 errors, 1 warning        │
└───────────────────────────────────────────────────────────────────────────────────┘
```

| Area | Content |
|---|---|
| Toolbar | File actions, undo/redo, solve/cancel, auto-solve toggle, active unit set |
| Palette | Material and energy streams, unit operations; drag onto the canvas or click to place |
| Canvas | PFD with standard-like unit symbols, auto-generated tags (`M-100`, `E-100`, `V-100`, `D-100`, `S1` …), zoom, pan, snap to grid |
| Properties panel | Specification form and key results for the selected unit or stream; radio buttons for mutually exclusive specifications |
| Bottom panel | Stream table, message list, solver diagnostics |
| Status bar | Property package and data version, last solve time, error and warning counts |

The numbers in the sketch are illustrative layout content, not calculated results.

Use the **Inspector**, **Palette**, and **Results** checkboxes in the toolbar to
hide or restore each panel. Use Tab to reach a checkbox and Space to toggle it,
or drag a panel's inner edge to resize it. The application remembers the panels'
visibility and preferred sizes across restarts. On a smaller window, panels may
use less space so the canvas stays usable. **Fit view** frames the equipment in
the available canvas and keeps it framed as the canvas resizes, until you pan or
zoom.

Select **Amine Package — Experimental** for a water/MEA/CO₂ project and
open **Properties → Property analysis** to evaluate equilibrium CO₂ partial
pressure for an apparent liquid composition. The project saves the package
selection and the analysis stays in the desktop session. Flowsheet solving
requires TP and PH, which this pressure screen cannot provide.
[Scope and comparison evidence](mea-pressure-estimate.md)

## 4. Proposals for the open items

### 4.1 Demonstration workflow

1. **New project** → add components from the database in the **Properties** tab,
   then choose a property model (PR-BM for the demonstration). Setup highlights any components
   for which the selected model has no data.
2. Place two **Feeds**, a **Mixer**, a **Cooler**, a **Valve**, and a **Separator**. Drag from outlet to inlet or use **Flowsheet → Connect…** to choose the ports by keyboard.
3. Enter feed conditions and compositions in the properties panel; unspecified fields are highlighted.
4. Specify cooler outlet temperature and valve outlet pressure; the separator stays adiabatic.
5. **Solve** → units turn to "solved"; read the stream table; check messages.
6. Change the valve pressure → downstream streams turn stale → solve again.
7. **Save**, close, **reopen**: inputs and layout are restored; results are shown as valid only if versions match.

This workflow is also the A9 acceptance script.

### 4.2 Result presentation

- **Stream table** with streams as columns and properties as rows. Quantity and Units stay in view when scrolling across streams. Use **Rows** to show, hide and reorder results. The desktop app remembers the row layout. The proposed phase-specific rows group vapor and liquid results.
- Result table significant figures in Preferences applies to material and energy streams, property and phase analysis, reactor results, and worksheet readings. Comparable readings share a decimal count. Nonzero values below 0.001 or at least 1,000,000 use scientific notation. Result-table exports keep full numeric precision and use the selected decimal separator. Worksheet CSV uses decimal dots and comma delimiters. Worksheet formulas accept typed decimal commas and store them as dots.
- **Unit summary** in the properties panel: duty, pressure drop, vapor fraction, outlet temperature.
- **Copy** on each results tab produces tab-separated text for spreadsheets. Export **CSV** from the Stream table tab or **View → Export stream table**, with a comma or semicolon separator. Stream table exports preserve the visible quantity order and full numeric precision, and always include the Status row. Failed streams carry the failure diagnostic and have empty result cells.
- **Phase envelope plot** for a stream after A13, with the stream's operating point marked.
- A **printable report** (PDF or HTML) with inputs, results, versions, and messages is a later addition.

### 4.3 Units of measure

- All calculations run in SI internally; conversion happens only at input and display.
- Predefined unit sets: **SI** (K, Pa, mol/s, W) and **Process metric** (°C, bar, kg/h, kmol/h, Nm³/h, kW) as the default for process engineers. Users can override individual quantities.
- **Gauge versus absolute pressure is always explicit** (`bar(a)` / `bar(g)`); gauge values require a project-wide atmospheric pressure setting.
- **Standard volume units show their reference conditions** (for example `Nm³/h (0 °C, 1.01325 bar)`, `Sm³/h (15 °C, 1.01325 bar)`), following the A1 contract.
- Every input field shows its unit and accepts a typed unit (`5 barg`, `-10 C`).

### 4.4 Interaction basics

- **Undo/redo** for all model edits (specifications, placement, connections), implemented as commands on the flowsheet model, not in the GUI layer.
- Copy/paste and duplicate of units including specifications; delete with confirmation if streams would be disconnected.
- Keyboard shortcuts for common actions (`F5` solve, `Ctrl+Z/Y`, `Del`, `Ctrl+C/V`).
- Auto-generated, editable tags following common PFD conventions.

### 4.5 Language and number format — *proposed*

- Interface text in **English first**, with all strings externalized (for example with the `fluent` crate) so a **German** translation can follow without code changes.
- Number format follows the operating-system locale for display and input (decimal comma in German locales). Clipboard copy uses the same locale as the user's spreadsheet application, which normally matches the system locale; CSV export uses a selectable separator.

### 4.6 Status and error display

Each unit and stream has one status. Status uses **color, shape and text**. Equipment drawings stay neutral. CAD grips mark selection, and a continuous outline marks keyboard focus.

| Status | Canvas | Values in tables |
|---|---|---|
| Underspecified | Amber `!` badge | Missing inputs highlighted |
| Ready (not solved) | Normal outline | Empty |
| Solved | Green ✓ badge | Current values |
| Warning (for example out of declared domain, single phase in separator) | Amber ⚠ badge | Current values with a warning status |
| Failed (non-convergence, missing parameters) | Red ✕ badge | Message names the cause |
| Stale (input changed since last solve) | Neutral dashes and dashed outline | Readable italic values with "Stale (recalculate)" status |

Messages with an associated unit link to it. Click a link or activate it with the keyboard to select the unit, bring it into view and open its inspector. When the message names a specification the inspector can identify, it scrolls to the corresponding control and gives it keyboard focus. Other linked messages show the diagnostic alongside the unit's specifications. Flowsheet-wide messages stay in the Messages pane.

Open **View → Theme** to choose Light Classic, Dark Classic, Blueprint, Drafting Paper or High Contrast. The setting applies to Flowsheet and Properties and is saved as a desktop preference. Light Classic is the default until a different preset is saved.

Use **View → Stream overlay** to color solved material streams by absolute pressure, temperature or phase. The pressure and temperature legends show the range of current results in the active display units. Stale, failed and unavailable results use status marks.

The [User unit model builder reference](design-reference/model-builder/README.md)
shows the internal module cards, typed ports, connection states and steady-state
heater walkthrough.

### 4.7 GUI framework candidates

The prototype in development plan section 8 compares at least two candidates on the same small task: canvas with five units and connections, a properties form, a stream table, a background solve with cancel, and an installer for Windows.

| Candidate | Strengths | Points to check |
|---|---|---|
| `egui` (with a node-graph crate such as `egui-snarl`) | Fast to build tool-style UIs, good canvas control, simple threading model | Immediate-mode redraw cost for large flowsheets; look and feel; accessibility |
| `iced` | Retained, Elm-style architecture; clean separation of state and view | Custom canvas effort; maturity of text input and tables |
| `Slint` | Declarative UI, native-looking widgets, good tooling | Licensing terms for the intended distribution; custom canvas effort |

Evaluation criteria: canvas performance with about 100 units, table and form quality, keyboard and clipboard support, high-DPI rendering, Windows packaging and installer size, accessibility, license, and project activity. Proposed starting point: prototype with `egui` first, compare with `Slint`.

**Prototype status (November 7, 2026).** A first `egui` prototype is in `crates/thermo-desktop`. It edits the GUI-independent topology model in `flowsheet-core`. It covers:

- The canvas: place, move, connect, pan, and zoom.
- A technical-drawing look for the canvas:
  - Orthogonal stream routing with closed, filled ISO 128 arrowheads, and stream numbers in diamonds.
  - Monochrome symbols drawn from the traced vector geometry of the ISO 10628-2:2012 symbol sheets (Wikimedia Commons, CC BY-SA 4.0; see the [process symbol reference](design-reference/iso-10628/README.md)). The standalone SVG files in `docs/design-reference/iso-10628/symbols/` are embedded unchanged and parsed with `usvg`. `TRACED` in `crates/thermo-desktop/src/symbols.rs` names the asset for each unit: in-line static mixer `s4-x2673-in-line-static-mixer`, heater and cooler `s2-x8079-heat-exchanger-general-condenser`, valve `s6-2101-valve-general`, shell-and-tube exchanger `s2-2511-heat-exchanger-with-straight-tubes-fixed-tube-plates`, pump `s4-2301-pump-liquid-type-general`, compressor `s4-2302-compressor-vacuum-pump-general`, expander `s5-2571-turbine-general`, separator `s1-2062-tank-vessel-with-dished-ends`, conversion reactor `s1-x8015-column-with-fixed-bed`, yield reactor `s1-x8014-column-with-fluidized-bed`, equilibrium reactor `s1-x2069-vessel-with-dished-ends-and-heating-cooling-jacket`, Gibbs reactor `s1-2063-spherical-vessel`, CSTR `s1-x8006-jacketed-vessel-with-dished-ends-and-agitator-driven-by-electric-motor`, plug-flow reactor `s6-x409-jacked-pipeline`, and batch reactor `s1-x8000-vessel-with-full-tube-heating-cooling-coil`. ISO 10628-2 has no general reactor symbol; these vessels stand in for the reactor types ([reactors](a17-reactors.md)). The CSTR and batch nozzles sit on the vessel wall, inside the jacket or coil drawn outside it. The pipe lines drawn beside each symbol on the sheet are left out, because the streams take their place. The heating/cooling medium nozzles of the heater and cooler stay. Each symbol is scaled uniformly into its block, so the blocks have the reference proportions (heater and cooler 40 × 70, separator and reactors 50 × 75). Dashed reference lines (bed boundaries) are drawn dashed, and zero-length round-capped strokes (fluidized-bed particles) as dots. Connection ports are defined separately in `view.rs`, and a test checks that every port lies on the traced line work. Additions: a medium arrow on the heater and cooler, and project symbols for the splitter and feed/product, which the sheets do not cover.
  - CAD lettering, a model-space grid with major lines, grips on the selection, and snap markers on free nozzles.
  - The dark scheme looks like CAD model space; the light scheme looks like a plotted sheet.
- The properties form, with the section 2.3 specification sets and radio buttons.
- The pre-solve statuses *Underspecified* and *Ready*.
- The message list, a stream table without values, and the status bar.
- The SI and Process metric unit sets.
- Additional units beyond the demonstration: splitter (two outlets, one split fraction), two-stream shell-and-tube heat exchanger, pump, compressor, and expander. Pumps, compressors, and expanders can be drawn and specified (pressure plus an editable 75 % default efficiency) but were marked as not yet calculable at A9 (section 2.3).
- Stream numbers placed beside their lines, avoiding equipment, status badges, other numbers, and all stream lines.

**A9 status (November 8, 2026).** The editor now also covers background solving with progress and cancel, an auto-solve toggle, the section 4.6 statuses on canvas and in tables, results in the properties panel and stream table with tab-separated copy, feed compositions, a new-project dialog, versioned save/load, and a Windows installer. The A17 work adds energy streams. The A9 work deferred splitters with more than two outlets, undo/redo, typed-unit input, CSV export, and localization.

**Evaluation and decision (#52).** The criteria were assessed on the A9 editor, which is the prototype's full successor; details and measurements are in [A9 status](a9-status.md), section 4.

| Criterion | egui result |
|---|---|
| Canvas with about 100 units | 150 units and 100 streams: 0.78 ms CPU per frame (release, layout, hit-testing and tessellation, excluding GPU). Frames are drawn only on input or while a solve runs |
| Tables and forms | Grid-based specification forms, radio-button choices, composition editor and stream table are sufficient. `egui_extras` tables remain available for larger tables |
| Keyboard and clipboard | F5, Esc, Del, Ctrl+N/O/S/Shift+S; stream table copied as tab-separated text through the platform clipboard |
| High DPI | egui follows the operating-system scale factor; the canvas is vector line work that scales with zoom. Not snapshot-tested at a scale factor other than 1 |
| Windows packaging | One statically linked executable without runtime dependencies; 17 MB executable; 7.1 MB Inno Setup installer and 7.2 MB portable ZIP, built and smoke-tested on the Windows CI runner |
| Accessibility | **Flowsheet → Equipment and streams…** opens a tagged list. Use the arrow keys to reach an item and Enter to select it in the canvas and open its inspector. **Flowsheet → Connect…** offers labeled outlet and inlet selectors and announces rejected connections through AccessKit. The headless UI tests locate these controls through the accessibility tree. |
| License and activity | MIT/Apache-2.0; actively maintained |

A Slint prototype was **not** built. The comparison was judged unnecessary for this gate because egui meets every criterion above. Slint offers no immediate-mode painter, so the PFD canvas (routing, tags, hit-testing and symbols) would have to be re-expressed as declarative path elements. Its royalty-free or GPLv3 licensing would also need a distribution decision. The geometry in `view.rs` and the whole calculation and project layer are framework-independent, so a later port stays bounded. **Decision: egui is the GUI framework.**

## 5. Decisions and remaining interface gate

A8 decisions recorded November 8, 2026 for #47. Sections 2.1–2.3 are
accepted for the headless engine with the explicit implementation scope below.
The desktop layout and framework evaluation remain A9 proposals.

| Decision | Selected behavior | Implementation / owner |
|---|---|---|
| Solution approach | Deterministic sequential-modular calculation; acyclic API retained, recycle-capable API uses tear streams and bounded direct substitution | A8 plus [A10](a10-status.md); desktop/project solves use [Recycle block outlets](a17-status.md#simple-and-logical) on loops and automatic tears on remaining cycles |
| Unit specification sets | Section 2.3 enums; TP feeds, adiabatic PH mixer, T/duty heater/cooler, PH valve, adiabatic/T/duty separator | A8; vapor-fraction specs remain A13 |
| Initial input basis | Explicit ordered mole fractions and mol/s; SI absolute pressure; one immutable cubic package for every stream | A8; existing thermo-types conversions may be applied explicitly by callers |
| Splitter in first version | Include one inlet, two outlets and one split fraction, including 0 and 1 | A8; arbitrary port counts are deferred |
| Additional prototype exchanger | Hot/cold outlet temperature or transferred duty; independent side pressure drops; no terminal crossover | A8; pumps/compressors/expanders require PS and remain unsupported |
| Separator phase endpoints | Preserve existing phases for unchanged adiabatic conditions; absent outlet has zero flow, no state, and a warning | A8; a single supercritical fluid uses the vapor port by routing convention and retains its actual label |
| Project file format | Versioned JSON with integer `format_version`, package/component/input/layout selections and result provenance; unknown versions fail; incompatible results load stale | `flowsheet-project` writes version 5 and reads versions 1–5. Version 2 added recycle results, version 3 added heat-exchanger transferred duty (#152), version 4 added energy connections and A17 units, and version 5 added the reaction library. The A8 example JSON is a calculation report. |
| Result invalidation | Compare full topology/specification snapshot, feed compositions and immutable package identity; a failed solve returns no partially current result | A8 API; A9 adds per-unit input fingerprints (unit, feed composition, package/provenance and all upstream units) so only affected results turn stale, plus background solve and cancel |
| Default unit set | Process metric display, SI calculations | Existing prototype; A9 |
| Interface language | English first; German localization deferred | Existing prototype; A9 |
| GUI framework | **egui** (evaluation in section 4.7; Slint not prototyped, reasons recorded) | Decided in A9 (#52); calculation and project layers stay framework-independent |

The numerical API and supported domain are recorded in [A8 status](a8-status.md).
No new equipment graphics are introduced by the headless engine; the existing
ISO symbol assets, attribution, license and explicit port definitions are retained.
