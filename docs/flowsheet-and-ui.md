# Flowsheet and User Interface — Proposal

This document describes the flowsheet engine and the current desktop workflow. Sections 3 and 4 cover the current window, commands, results, and preferences. Section 4.7 records the A9 prototype and framework evaluation. Section 5 records the A8 decisions. See the [development plan](development-plan.md) and [A9 implementation record](a9-status.md) for the original prototype scope.

## 1. Target users and design principles

The [process symbol reference](design-reference/iso-10628/README.md) supplies 296
editable SVG equipment, valve, and piping drawings with a searchable catalog and
AI reuse guidance. Use it when selecting canvas graphics; symbol availability
does not imply an implemented unit-operation model.

The users are **process engineers**. They know commercial and open simulators (Aspen HYSYS/Plus, DWSIM, UniSim) and expect a process flow diagram (PFD), forms for specifications, stream tables, and engineering units. Design principles that follow from this:

- **Familiar conventions over novelty.** Canvas with unit symbols and streams, an inspector, and a stream table, as in established simulators.
- **Traceability.** Every result shows its property package, model and data version, and solver status. Values are never shown without a status.
- **No silent wrong numbers.** Stale, out-of-domain, and failed results are visibly different from valid results. `NaN` is never displayed.
- **Keyboard and clipboard friendly.** Engineers move numbers between the simulator, spreadsheets, and reports all the time.
- **Small, dependable scope first.** The demonstration process must work end to end before more unit operations are added.

## 2. Flowsheet engine contract (A8)

### 2.1 Solution approach — *proposed: sequential-modular*

Unit operations are solved one at a time in topological order of the stream connections. Each unit receives fully defined inlet streams and computes its outlets with the property package.

The [recycle solver](a10-status.md) uses deterministic tear streams, closure checks and cancellation. The default Wegstein setting first tries a material balance prediction on eligible cold starts. It uses bounded Wegstein updates if the prediction is unavailable or fails verification. Direct substitution and Broyden remain selectable. See [default solver checks](../validation/solver-defaults.md).

### 2.2 Streams — *proposed*

A material stream holds:

| Group | Content |
|---|---|
| State | Temperature, absolute pressure, total molar flow, composition (mole fractions) |
| Phase result | Vapor fraction, phase compositions and flows, phase identification |
| Properties | Molar enthalpy and entropy, molar mass, mass flow, per-phase density, Z, and further properties the package supports |
| Provenance | Property package, model and data versions, calculation status, solver diagnostics |

Energy streams (#171, A17) carry a duty in W, positive in the stream direction, that is, into the destination unit; unit duties keep the convention "positive into the unit" (section 2.3). An energy stream connects energy ports only and is determined by exactly one end: an energy source (specified, or reporting the duty its unit calculates), a heater or cooler that calculates its duty, or a heater set to take its duty from the stream. Details: [A17 architecture](a17-architecture.md), section 7. Use **Properties → Utilities** to define project profiles and service defaults. In the energy connection inspector, assign a service and optionally override its project default. The **Energy streams** results tab lists the effective profile and duty. Equipment that takes its duty from a stream requires a connected energy inlet. Utility fluid calculations require qualified packages as specified in the [utility stream requirements](utility-stream-requirements.md).

Feeds use the package of their innermost scope. Explicit stream cutters and
sub-flowsheet boundaries can switch between compatible packages using the
same PH reflash. Recycles can span compatible package regions, including
across solve-block boundaries. A tear on a package boundary uses the receiving
package.
[Package transitions and closure checks](stream-cutter.md)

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

Project files use JSON with a top-level `format_version`. Projects with nested sub-flowsheets, additional property packages, or a sub-flowsheet package or block solve setting use version 7. Other projects use version 6 with flat sub-flowsheets and version 5 without them. Readers accept versions 1 through 7, including older version-5 files with flat sub-flowsheets. Version 5 stores project reactions and ordered sets for conversion, equilibrium and kinetic reactors. Readers migrate each format-4 reactor with inline chemistry to its own set, named after the reactor tag, and preserve the reaction order. Version 4 added energy connections and A17 units, including reactor specifications and results. Projects declaring versions 1 through 3 cannot contain A17 unit kinds. A project stores the components, default property package and any additional packages, reaction library, units, streams, specifications, canvas layout, and display settings. Results include their engine, model, and data provenance. Results with incompatible provenance are shown as stale until recalculated.

Reading and writing support up to 64 MiB, 10,000 units, and 20,000 streams. New identifiers stay within the range of integers that JSON readers can exchange exactly. Duplicate layout entries and stored compositions that have the wrong number of components are rejected. Both the editor and the project API save through an atomic replacement of the destination file.

The optional PI inventory study stores its settings and committed step count in
the project. Open it from the **Tools** menu to run or resume it.
[PI inventory study](a17-dynamic-controls.md)

### 2.7 Revision history

Use **File → Save revision…** to checkpoint the current draft. The note can
be blank. **Save** and **Ctrl+S** keep saving the editable project file.
Open **Revision history…** from **File**. After saving the draft, you can
also open it from the revision link in the status bar. The link shows
**No revisions** or the revision number with
**modified** when the draft differs from that revision. History shows the
newest revision first. **Latest** marks the most recent checkpoint, and issue
status marks issued revisions as **Issued · current** or **Superseded**.
Dates show local time, with UTC in the tooltip.

Select a row to read its note, creator, and issue records. Use **Compare**
with the current draft or another revision. **Open copy** offers
**Open read-only copy** and **Open editable copy**. **Restore…** creates a
checkpoint linked to the previous revision and the restored source.
**Issue…** records the actor and reason. **Copy issued record** in the issue
details exports JSON with UTC timestamps, the verified snapshot, and matching
completed runs for filing.

A revisioned project has an adjacent `<project filename>.revisions` directory.
**File → Back up project…** packages the saved draft, revision history,
recorded runs, and review comments. Save first to include current draft edits.
**File → Open project package…** verifies the package and creates a new
project folder. When copying the files manually, close all editor windows
and keep the draft and its revision directory together.
Each snapshot is checked against its SHA-256 digest when opened.
The history is local. For controlled distribution or formal approval, file the
issued record under the organization's quality procedures.

On revisioned projects, an explicit **Solve** or **Run study** captures the
inputs then present in the editor, including unsaved edits. The saved run
references those inputs and records its outcome. Open **Recorded runs** in
Revision history for all runs or **Runs** for the selected revision. Inspect the
baseline and outcome or save the baseline as a
revision. **Re-run in editable copy** checks the engine and property data before
opening the captured inputs for a new calculation in a detached editor.
An attempt interrupted before an outcome is written can still be
inspected with its captured baseline.

### 2.8 Reviewing changes and exchanging comments

Select a revision in **Revision history** to compare it with another saved
revision or see its matching runs. Restored revisions can share a snapshot
and therefore share matching runs. **Issue revision** can cite one completed
run against the exact snapshot. In a copy opened for review, **Return to
review** goes back to the selected evidence.

Open **Review** on a revision and choose **Request review…**. Include the
operating limits or other criteria the reviewer should check. A comment can
refer to the whole revision, a particular engineering change, or a run
outcome or result. Replies can cite a revision or a completed run. Resolution
and reopening are recorded with the comment.

**Export review package…** carries the selected snapshot, an optional
comparison snapshot, run evidence, and the subject's review requests into a
review copy. Open it with **Open project package…**. **Export review comments…**
sends the selected revision's discussion in either direction as a
`.flowfeedback` file. **Import review comments…** checks lineage and referenced
records, and repeated imports keep one copy of each event. If a reply cites a
successor the reviewer does not
have, export a fresh review package for the original subject and select the
successor as its comparison revision. Open that package before importing the
reply. Issue and review status remain separate records.

## 3. Main window

```text
File  Edit  View  Insert  Flowsheet  Tools  Help
[Flowsheet] [Properties]
New Open Save | Undo Redo | Solve (F5) Auto-solve | − 100% + Fit | Units ▾
                                      Layout ▾  [Inspector] [Palette] [Results]
┌─────────────────┬──────────────────────────┬─────────────────────────────────┐
│ Palette         │ Canvas                   │ Inspector                       │
│ Filter          │ PFD and stream tags      │ V-100               Actions ⋯   │
│ Recent          │                          │ Valve · ✓ Solved                │
│ Unit categories │                 Minimap  │ Specifications and results      │
├─────────────────┴──────────────────────────┴─────────────────────────────────┤
│ Messages | Stream table | Energy streams                     Results tools   │
├──────────────────────────────────────────────────────────────────────────────┤
│ Property package · Solve status · Error and warning counts                   │
└──────────────────────────────────────────────────────────────────────────────┘
```

| Area | Content |
|---|---|
| Menu row | Seven menus. |
| Workspace tabs | **Flowsheet** and **Properties** sit below the menu bar and above the toolbar. **Model builder** appears when a user-unit model is open. |
| Toolbar | File and history groups, **Solve** (replaced by **Cancel** with progress while solving) and **Auto-solve**, canvas zoom and **Fit**, the project's **Units** picker, and the workspace layout group. The toolbar adapts to the active workspace. |
| Palette | Filter by unit or category, reuse recent units, or browse categorized equipment and stream endpoints. |
| Canvas | PFD with equipment symbols, editable tags, and port connections. Zoom, pan, or use **View → Fit view** (`F`) to frame the drawing. Fit remains active through canvas resizes until you pan or zoom. |
| Inspector | The selection header shows the editable tag or stream name, kind, status chip, and **Inspector actions** menu. Without a selection, the inspector shows the default package and **Change package**. In long equipment forms, section chips expand their section, scroll to it, and focus its heading. |
| Properties | The workspace lists project sections beside the selected section's content. Open **Property package** to review the selected package and its operating limits. **Reference data** shows its thermodynamic method under **Model**. Use **Reactions** to edit the project reaction library and ordered reaction sets. The reactor inspector selects the applicable set. |
| Results | **Messages**, **Stream table**, and **Energy streams** when energy streams exist. Each tab offers **Copy**. The stream table also offers **Rows** and **CSV**. |
| Status bar | The default property package (for example **Default package · PR-BM**), solve status, and counts of errors and warnings. A timestamp is available for the latest recorded solve or attempt. |

Choose a preset from the toolbar **Layout** picker or **View → Layout**.
**Draw** hides Results. **Inspect** shows all three panels. **Review** hides
Palette and gives Results more height. **Canvas only** hides all three panels.
Use the **Inspector**, **Palette**, or **Results** buttons or their matching
commands in **View** to show or hide a panel. Drag a panel's inner edge to resize
it. The app remembers visibility and preferred sizes across restarts and
allocates less space to panels in smaller windows. **View → Toggle canvas only**
(`F11`) switches between Canvas only and the previous arrangement.
**View → Reset layout** restores Inspect.

In **Properties → Property analysis**, choose a calculation supported by the
active property package. TP can run at one point or across a temperature sweep.
PH and PS take molar enthalpy or entropy on the package's caloric reference.
Bubble and dew points find the saturation temperature at the specified pressure,
and transport properties are reported for each phase. **Copy from stream** fills
temperature, pressure and overall composition from a current solved material
stream. The composition can be entered in mole or mass fractions.

For a water/CO₂ or water/MEA/CO₂ project, **Reactive equilibrium (experimental)**
uses a standalone model selected by the component roster. It offers TP single
points and temperature sweeps, plus PH on the model's own caloric reference.
For reduced MEA, enter a valid temperature bracket for PH. The results list
the apparent liquid/vapor split, aqueous species and solver residuals. The
water model reports pH. The reduced MEA model reports liquid loading and omits
the hydrogen-ion equilibrium needed to determine pH.
[CO₂–water scope](aqueous-speciation.md#temperature-dependent-reactive-co₂water-tp-and-ph-equilibrium) ·
[Reduced MEA scope](mixed-enrtl-status.md#reduced-mea-capture-screening-model)

The **Solvent composition helper** in the Feed inspector and Property analysis
accepts unloaded wt% MEA, mol CO₂/mol MEA, and total molar flow. It shows
limits for the active calculation and converts these inputs to apparent mole
fractions in package order. For **Aqueous MEA capture**, fresh solvent has
zero nitrogen and oxygen. If either gas is present, confirm its removal before
applying the composition. Undo restores both the feed composition and flow.
In reactive analysis, a specified flow gives the species amount column in flow units.

Select **MEA CO₂ pressure screen** for a water/MEA/CO₂ project and
open **Properties → Property analysis** to evaluate equilibrium CO₂ partial
pressure for an apparent liquid composition. The project saves the package
selection and the analysis stays in the desktop session. Flowsheet solving
requires TP and PH, which this pressure screen cannot provide.
[Scope and comparison evidence](mea-pressure-estimate.md)

## 4. Desktop workflow and conventions

### 4.1 Demonstration workflow

1. Open **Properties** on a blank flowsheet. Add methane, ethane, propane,
   nitrogen, and carbon dioxide in that order. Use **Choose property package**
   to select PR-BM, enter a PH search interval of 200–400 K, and apply the
   package. The example uses the same components and synthetic zero binary
   interactions.
   [Demonstration project](../examples/demonstration.flowsheet.json).
2. Place Feed 1, Feed 2, Mixer (M-100), Cooler (E-100), Valve (V-100),
   Separator (D-100), and two Product units named Vapor and
   Liquid. Drag between the listed ports or open **Insert → Connect…** and
   choose the same source and destination ports by keyboard.

   | From | To |
   |---|---|
   | Feed 1 · out | M-100 · in 1 |
   | Feed 2 · out | M-100 · in 2 |
   | M-100 · out | E-100 · in |
   | E-100 · out | V-100 · in |
   | V-100 · out | D-100 · in |
   | D-100 · vapor | Vapor · in |
   | D-100 · liquid | Liquid · in |

3. Enter the feed conditions and composition in the inspector, in component
   order from step 1. The table gives mole fractions in mol/mol. If the editor
   displays mol%, enter `88` for `0.88` or type `0.88 mol/mol`. Use **Messages**
   to find missing inputs and jump to their settings.

   | Feed | Temperature | Absolute pressure | Molar flow | Mole fractions |
   |---|---:|---:|---:|---|
   | Feed 1 | 330 K | 5 MPa | 100 mol/s | 0.88, 0.06, 0.03, 0.02, 0.01 |
   | Feed 2 | 350 K | 5 MPa | 20 mol/s | 0.70, 0.15, 0.13, 0.01, 0.01 |

4. Set the cooler outlet temperature to 240 K and the valve outlet pressure
   to 1.5 MPa absolute. Keep the mixer at lowest inlet pressure and leave the
   separator adiabatic. Use zero pressure drop for the cooler and separator.
5. Press `F5` or choose **Flowsheet → Solve**. Review the stream table and messages.
6. Change the valve pressure and observe the stale downstream results, then
   solve again.
7. Save, close, and reopen the project. Its inputs and drawing are restored.
   Result currency follows the inputs and calculation provenance (section 2.6).

This workflow also records the A9 acceptance sequence.

Use **File → Open example** or search for it with **Ctrl+K** to open a bundled
reacting or solids case. Choose a case and operating mode to see the first edit
and expected solve result. Use **Save as** to keep an editable project file.

### 4.2 Result presentation

- **Messages** shows errors, warnings, and missing inputs, with filters for
  each. The recycle message records the requested and final methods, early
  closure and fallbacks when applicable, and links to the tear streams by tag.
  When the coupled separator prediction is discarded and the solve succeeds,
  expand **Automatic solver recovery** below the current recycle result to
  see which method recovered. Copy includes this detail even when collapsed.
  Recovery adds no warning or dialog. Stale results hide the detail.
- When a stream's canvas tag differs from its full name, its table header,
  inspector title, connection links and Messages show both, for example
  “S6 · separator_vapor”. Copy and CSV exports keep the same label.
- **Energy streams** lists duty and utility service, including the effective
  utility profile where applicable.
- **Stream table** shows streams as columns and quantities as rows. Quantity
  and Units stay in view when scrolling across streams. Use **Rows** to show,
  hide, or reorder quantities. The app remembers this row layout. Total mass
  includes the free carrier, dry solids and retained liquid. Use **Rows** to
  show the three contributions. The molar-flow row describes free carrier only.
- **Copy** on each results tab produces tab-separated text. Use **CSV** on the
  Stream table tab or **View → Export stream table** to save that table. The
  export preserves the visible quantity order and includes the Status row
  even when it is hidden. Failed streams carry the failure diagnostic and have
  empty result cells. **View → Results tools** also provides message and energy
  stream copy commands and the stream table row chooser.
- Select a material stream with a current thermodynamic state and a supported
  property package. Use **Tools → Calculate phase plot** in the **Properties** group
  or choose **Calculate phase plot** in the stream's context menu. The
  **Stream phase plot** section in the inspector offers the same action, draws
  the sampled bubble and dew branches, and marks the operating point.
  **Phase plot data** lists the samples.
- A printable PDF or HTML report with inputs, results, versions, and messages
  remains proposed.

### 4.3 Units of measure

- Calculations use SI internally. Use the toolbar **Units** picker for the
  active project. **SI** includes K, Pa, mol/s, and W. **Process metric**
  includes °C, bar(a), kg/h, kmol/h, and kW.
- Set **Default unit set for new projects** and per-quantity **Unit overrides**
  under **Preferences → Units and numbers**. The active unit set is saved with
  the project. Overrides apply across projects in the local desktop app.
- Pressure labels distinguish absolute and gauge pressure, for example
  `bar(a)` and `bar(g)`. Set the gauge reference under **Preferences → Units
  and numbers → Atmospheric pressure** in kPa(a). The app stores this reference
  in local preferences and applies it across projects. Pressure differences
  use a difference unit such as bar, with no reference offset.
- Quantity-aware specification fields accept a number in the displayed unit
  or a compatible suffix such as `5 barg` for pressure or `-10 C` for
  temperature. Read the displayed unit for numeric-only controls, such as
  **Atmospheric pressure** and the column cut flow estimates. Integer counts
  take a whole number. Worksheet formulas use the worksheet's expression
  syntax.

### 4.4 Interaction basics

The interface uses four value roles. **Help → Units and conventions** shows the
same legend.

| Role | Meaning | Visual cue |
|---|---|---|
| Specified | Entered input | Semibold text and a solid outline in the theme's specified colour |
| Calculated | Result | Full-strength text without an outline |
| Default | Built-in, estimated or inherited value | Muted italic text and a dotted outline, with a default or baseline cue |
| Required | Missing input needed to run | Dashed outline in the theme's required colour and the word **Required** |

Study baseline inputs and case overrides use the specified role when entered.
An empty case cell uses the captured baseline and shows **Baseline**.
Property analysis marks missing conditions and composition fractions as required and
tags the initial sweep sample count as a default. Its results use the
calculated role.

- Open **Help → Command search…** (`Ctrl+K`) to find commands, place a unit by
  kind, or reveal an existing equipment tag or stream. Use the arrow keys
  and Enter to choose a result.
- **Tools** groups commands under **Properties**, **Studies**, and **Catalogs**.
  Open **Tools → Property package…**, then choose **Change package** to review
  and apply a new selection. Command search also finds these actions with
  **property model** and **change model**. Edit components from the
  **Components** section or command search. Utility profile, property analysis,
  and study actions are available inside their tools and through command search.
- Right-click an item or blank canvas for actions specific to equipment,
  streams, or the drawing. With canvas focus use `Shift+F10` or the Menu key
  to open the context menu.
- With the canvas focused, use Tab or Shift+Tab to travel through equipment
  and streams. Arrow keys nudge selected equipment by one grid step.
  Shift+arrow nudges by five steps. Use **Flowsheet → Equipment and streams…**
  for a tagged list that can reveal an item and open the inspector.
- Ctrl-click toggles items in the selection. Shift-drag from blank canvas
  selects equipment and streams inside the rectangle. The inspector shows
  the selected roster and group actions. **Edit → Arrange** offers alignment
  and distribution commands for selected equipment.
- Use **Edit → Undo** and **Redo** (`Ctrl+Z` and `Ctrl+Y`) for model edits
  such as specifications, placement and connections. **Edit** also offers
  cut, copy, paste, duplicate, delete, and rename.

#### Sub-flowsheet windows

Select two or more units or one or more whole sub-flowsheets, and choose
**Flowsheet → Create sub-flowsheet**. The new window sits in the nearest
scope shared by the selection. Ctrl-click
title bars or minimized blocks to include whole sub-flowsheets in a selection.
The four sub-flowsheet commands are also in the canvas context
menu, which opens with a right-click, `Shift+F10`, or the Menu key. Drag the
title bar to move the window. Inside the frame, edit equipment and connect
streams as usual.

To extend a window, select units or whole sub-flowsheets and use **Add to
sub-flowsheet** to pick a destination by its full path. The destination
can take units from the canvas or its parent, and whole sub-flowsheets
that keep the tree within eight levels. Units keep their positions.

Select the title bar or minimized block and press `F2` or choose **Rename**
from its context menu. Leave the name blank to show only the stable tag.
Copies keep the name and receive a new tag.

Use **Minimize sub-flowsheet** or **Restore sub-flowsheet**, click the
**−** or **+** button, or double-click the title bar to switch views. With
canvas focus and the whole sub-flowsheet selected, press `Tab` to reach
the button and `Space` or `Enter` to activate it. The minimized block
shows its status, labels its boundary streams, and displays available net
heat duty and shaft power in the current display units. Hover over the
block to see its member units. Drag it to move the whole group. An open
window frames its child windows and any minimized blocks. A minimized
window hides its entire subtree and takes over the boundary connections.
Keyboard travel and the selection announcement identify nested windows by
their full path, such as **SF-01 › SF-03**.

**Ungroup sub-flowsheet** removes the frame and moves its direct units and
child windows up one level. Copies appear at the canvas level with their
selected subtrees and fresh project tags. Deleting a selected
window deletes its equipment and attached streams. Undo and redo restore
the tree. Each unit belongs directly to at most one window. The windows
share the flowsheet calculation. The inspector shows the window's tag, name,
package setting, boundary transitions, and available net heat duty and shaft
power. Choose **Inherit** to use the parent or project default, or select a
package from the library. The canvas labels package changes and the stream
inspector identifies the package on each side.

The project saves each window's parent tag, direct members, minimized state,
tag, name, package setting, and block solve settings.

#### Reusing a sub-flowsheet

Select a sub-flowsheet and choose **Save as template…** in its inspector,
context menu, or the Flowsheet menu. In the destination project, choose
**Insert → Sub-flowsheet from template…** and open the saved JSON file.
The inserted window and its equipment and streams receive fresh tags, and
the layout, nested windows, specifications, and block solve settings are
preserved. Streams crossing the saved window's boundary leave free equipment
ports. Restore minimized windows to connect those ports.

The destination project must include the template's components by canonical
ID. Feed mole fractions follow those IDs when the component order differs.
Scopes that inherit the original project default use the destination default.
Explicit package selections, including a selection inherited from an enclosing
window outside the template, are matched by model and package inputs. The
destination reuses a matching package or adds it to its library. The template's
reactor sets and their member reactions are added to the reaction library,
with names like **Conversion (2)** when a name is taken. Insertion feedback
lists the renamed entries.

One Undo removes the inserted window, its contents, and any packages or
reaction definitions added by the insertion. The template format has its own
top-level `format_version` (currently 1) and a 64 MiB limit. An unsupported
version, missing component, or unavailable package leaves the project
unchanged.

#### Block solving

Open **Sub-flowsheet solve settings** in the sub-flowsheet inspector,
the Flowsheet menu, or the window's context menu. Turn on **Solve as block** when a group of units has internal
recycles that should close together before its outlets are used by the rest
of the flowsheet. Leave the option off to use the enclosing solve sequence.

The parent treats the block as one node when ordering units and selecting
tears. Whenever the parent reaches the block, the solver holds the current
inlets fixed and closes the internal tears. If the block contains another
enabled block, that inner block closes each time it is reached. A loop that
leaves the block and returns to it is closed by the enclosing scope.

Each block has its own Direct substitution, Wegstein or Broyden method,
scaled tear tolerance and iteration limit. Its convergence report shows
the iterations, tear streams, final residuals and residual history from
the last invocation. Reports are available with the block settings and
in Messages. A failed inner loop stops the solve and reports the block,
its tears and the last available residuals.

#### Dialogs and tool windows

Use a modal for revisions and tasks that need a decision before work can
continue. Use a movable, non-modal window for tools used alongside the
flowsheet, such as **Sensitivity and case studies**, **PI inventory study**,
and worksheets. Give each a sentence-case title in the top header. A modal
uses a left-aligned heading and shows navigation beneath it. Tool windows
center the title in the title bar and place the close button (×) at the right.

Put a modal's primary action at the right of a fixed footer, with **Close**
or **Cancel** at the left. Place tool commands such as **Run study** and
**Replace cells from CSV** in the controls above the results or grid,
alongside related secondary commands. Keep actions on a single result or
cell next to that item. Use the title-bar button as the tool window's close
control. Escape closes the focused window after any open menu or active
editor handles it. Closing returns focus to the control that opened the
window when it is still available.

Keep the revision modal at the same size as users move between screens.
Fit it to the viewport and scroll the body while keeping the footer visible.
Give non-modal tools a default size suited to their content and the viewport.
Users can move and resize them where the layout allows. Scroll content that
exceeds the available space.

### 4.5 Preferences, language, and number format

Open **File → Preferences…** (`Ctrl+,`). Appearance and number settings are
remembered across restarts.

- **Appearance** offers **Follow system** (the default, using Light Classic or
  Dark Classic), **Light Classic**, **Dark Classic**, **Blueprint**,
  **Drafting Paper**, and **High Contrast**. **View → Theme** offers the same
  choices.
- **Interface scale** offers 90%, 100%, 125%, 150%, and 200%, also available
  under **View → Interface scale**. **Density** offers **Compact** and
  **Comfortable**. The shared desktop style uses a minimum chrome text size of
  12 px at 100% interface scale.
- **Units and numbers → Result table significant figures** sets 3–8 figures
  (default 5) for result grids, including material and energy stream tables,
  property and phase analysis, reactor results, and worksheet readings.
  Comparable readings share a decimal count. Nonzero values below 0.001 or at
  least 1,000,000 use scientific notation.
- **Units and numbers → Decimal separator** offers **Follow system**, **Dot
  (.)**, and **Comma (,)** for localized input and display. Stream table
  exports retain full precision and use the selected decimal mark. The default
  CSV command uses a comma delimiter with decimal dots and a semicolon with
  decimal commas. The explicit comma and semicolon commands choose the field
  delimiter. Worksheet CSV offers comma fields with decimal dots or semicolon
  fields with decimal commas. The initial format follows the decimal separator
  preference. Review the import preview and choose **Replace cells** to apply
  the import. Worksheet formulas accept typed decimal commas and store them
  as dots.
- The interface is in English. German interface translation remains proposed.

Under **Preferences → Behaviour → Parallel property sweeps**, the launch
option applies to sample evaluations in **Property analysis** and **Phase
envelopes**. The default is serial. Set `THERMO_EVALUATION_THREADS` before
launching the app to a count from 1 to 8 (including the calling thread), or
to `auto` to reserve one logical CPU where possible, capped at 8 threads.
Samples and the prefix reported on failure appear in the same order as in
serial mode. The study **Concurrent workers** setting controls how many
independent study points can run at once.

For throughput sensitivity, select **Independent points**, **Linear grid**
and a feed's **Molar flow**. With two to four positive material feeds,
**Scale all feeds proportionally** is on by default. The selected feed sets
the plot axis and all feeds keep their initial ratios. Clear the box to vary
only the selected feed.
**Case rows** also qualify when all feed rates change by the same factor.

For eligible flowsheets, the first point is solved normally. Later points
can reuse its phase state while scaling rates, duties and reaction extents.
Open **Attempts** on a row to see the reference point and scale factor.
The same information is included in the CSV. A changed feed ratio, fixed
duty or extent, flow-dependent pressure drop, equipment sizing, requested
recycle residual or failed numerical check causes a fresh solve. Ordered
continuation and property studies retain their existing behavior.

Study setup and results use the project's display units, unit overrides and
decimal preference. Study pressures are absolute. If the pressure override
is bar(g), the study displays those pressures in bar(a). Results and plots
use the configured significant figures.
Study CSV identifies the display units and writes full-precision values with
comma fields and decimal dots or semicolon fields and decimal commas. Saved
study inputs and results use SI.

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

Each stale inspector results section shows one notice with a solve action.
Retained values use italic text. Hover a material stream line or tag to see
its status and available readings in the active display units. Hovering a
solved absent-phase stream shows zero flows and explains why its thermodynamic
state is unavailable.

Use **View → Stream overlay** to color solved material streams by absolute pressure, temperature or phase. The pressure and temperature legends show the range of current results in the active display units. Stale, failed and unavailable results use status marks.

Use **View → Specified inputs** or search for **Specified inputs** with
**Ctrl+K**. A solid outline marks feeds and equipment that have specified inputs.
It works before solving and can be combined with a stream result overlay. It
starts off and its setting is remembered across sessions.

Use **View → Minimap** to show the drawing geometry and viewport in a small
map. Click or drag inside the map to pan. With keyboard focus on the minimap,
use the arrow keys to pan.

The [User unit model builder reference](design-reference/model-builder/README.md)
shows the internal module cards, typed ports, connection states and steady-state
heater walkthrough.

### 4.7 GUI framework candidates and A9 history

The evaluation plan in development plan section 8 called for comparing at
least two candidates on the same small task, including a canvas with five
units and connections, a properties form, a stream table, a background solve
with cancel, and a Windows installer.

| Candidate | Strengths | Points to check |
|---|---|---|
| `egui` (with a node-graph crate such as `egui-snarl`) | Fast to build tool-style UIs, good canvas control, simple threading model | Immediate-mode redraw cost for large flowsheets; look and feel; accessibility |
| `iced` | Retained, Elm-style architecture; clean separation of state and view | Custom canvas effort; maturity of text input and tables |
| `Slint` | Declarative UI, native-looking widgets, good tooling | Licensing terms for the intended distribution; custom canvas effort |

Evaluation criteria: canvas performance with about 100 units, table and form quality, keyboard and clipboard support, high-DPI rendering, Windows packaging and installer size, accessibility, license, and project activity. Proposed starting point: prototype with `egui` first, compare with `Slint`.

**Prototype status (November 7, 2026).** The first `egui` prototype in
`crates/thermo-desktop` edited the GUI-independent topology model in
`flowsheet-core`. It covered the following features.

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

**A9 status (November 8, 2026).** A9 added background solving with progress and cancel, an auto-solve toggle, status on canvas and in tables, results in the then-named properties panel and stream table with tab-separated copy, feed compositions, a new-project dialog, versioned save/load, and a Windows installer. A17 later added energy streams. A9 deferred splitters with more than two outlets, undo/redo, typed-unit input, CSV export, and localization.

**Evaluation and decision (#52).** The table records the assessment of the A9
editor at the time. The [A9 status report](a9-status.md) gives the measurement
details in section 4.

| Criterion | egui result |
|---|---|
| Canvas with about 100 units | 150 units and 100 streams: 0.78 ms CPU per frame (release, layout, hit-testing and tessellation, excluding GPU). Frames are drawn only on input or while a solve runs |
| Tables and forms | Grid-based specification forms, radio-button choices, composition editor and stream table are sufficient. `egui_extras` tables remain available for larger tables |
| Keyboard and clipboard | F5, Esc, Del, Ctrl+N/O/S/Shift+S; stream table copied as tab-separated text through the platform clipboard |
| High DPI | egui follows the operating-system scale factor; the canvas is vector line work that scales with zoom. Not snapshot-tested at a scale factor other than 1 |
| Windows packaging | One statically linked executable without runtime dependencies; 17 MB executable; 7.1 MB Inno Setup installer and 7.2 MB portable ZIP, built and smoke-tested on the Windows CI runner |
| Accessibility | At the time, the tagged equipment and streams list and the keyboard Connect dialog were under **Flowsheet**. The Connect dialog offered labeled port selectors and announced rejected connections through AccessKit. Headless UI tests located the controls through the accessibility tree. See section 4.1 for the current Connect path. |
| License and activity | MIT/Apache-2.0; actively maintained |

A Slint prototype was **not** built. The comparison was judged unnecessary for this gate because egui meets every criterion above. Slint offers no immediate-mode painter, so the PFD canvas (routing, tags, hit-testing and symbols) would have to be re-expressed as declarative path elements. Its royalty-free or GPLv3 licensing would also need a distribution decision. The geometry in `view.rs` and the whole calculation and project layer are framework-independent, so a later port stays bounded. **Decision: egui is the GUI framework.**

## 5. Decisions and remaining interface gate

A8 decisions recorded November 8, 2026 for #47. Sections 2.1–2.3 are
accepted for the headless engine with the explicit implementation scope below.
Sections 3 and 4 describe the current desktop layout and workflow.

| Decision | Selected behavior | Implementation / owner |
|---|---|---|
| Solution approach | Sequential modular calculation with automatic material prediction and bounded Wegstein updates by default | A8 plus [A10](a10-status.md). Desktop and project solves use [Recycle block outlets](a17-status.md#simple-and-logical) on loops and automatic tears on remaining cycles |
| Unit specification sets | Section 2.3 enums; TP feeds, adiabatic PH mixer, T/duty heater/cooler, PH valve, adiabatic/T/duty separator | A8; vapor-fraction specs remain A13 |
| Initial input basis | Explicit ordered mole fractions and mol/s; SI absolute pressure; one immutable cubic package for every stream | A8; existing thermo-types conversions may be applied explicitly by callers |
| Splitter in first version | Include one inlet, two outlets and one split fraction, including 0 and 1 | A8; arbitrary port counts are deferred |
| Additional prototype exchanger | Hot/cold outlet temperature or transferred duty; independent side pressure drops; no terminal crossover | A8; pumps/compressors/expanders require PS and remain unsupported |
| Separator phase endpoints | Preserve existing phases for unchanged adiabatic conditions; absent outlet has zero flow, no state, and a warning | A8; a single supercritical fluid uses the vapor port by routing convention and retains its actual label |
| Project file format | Versioned JSON with integer `format_version`, package/component/input/layout selections and result provenance; unknown versions fail; incompatible results load stale | `flowsheet-project` writes version 7 for nested sub-flowsheets, block solve settings or additional property packages. Other projects use version 6 with flat sub-flowsheets and version 5 without them. It reads versions 1–7. Version 2 added recycle results, version 3 added heat-exchanger transferred duty (#152), version 4 added energy connections and A17 units, and version 5 added the reaction library. The A8 example JSON is a calculation report. |
| Result invalidation | Compare full topology/specification snapshot, feed compositions and immutable package identity; a failed solve returns no partially current result | A8 API; A9 adds per-unit input fingerprints (unit, feed composition, package/provenance and all upstream units) so only affected results turn stale, plus background solve and cancel |
| Default unit set | Process metric display, SI calculations | Existing prototype; A9 |
| Interface language | English first; German localization deferred | Existing prototype; A9 |
| GUI framework | **egui** (evaluation in section 4.7; Slint not prototyped, reasons recorded) | Decided in A9 (#52); calculation and project layers stay framework-independent |

The numerical API and supported domain are recorded in [A8 status](a8-status.md).
No new equipment graphics are introduced by the headless engine; the existing
ISO symbol assets, attribution, license and explicit port definitions are retained.
