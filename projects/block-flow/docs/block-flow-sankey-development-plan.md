# Block Flow & Sankey development plan

The development build now runs standalone and supports BFDs, mass and energy
Sankeys, and property-backed material and utility links. The block library
provides six named-port unit templates and balance examples. The Custom
Modeler saves reusable templates with typed ports and default balance rules.
The release gates in this plan include operating-range qualification, stage
grouping, and clean-system distribution tests.

## 1. Product and release scope

**Block Flow & Sankey** is a standalone desktop application in the Engineering
Tools suite. It serves process engineers building conceptual designs, checking
measured balances, or preparing reports on material, utilities, recovery, and
losses. A user can install the app on a clean Windows or Ubuntu system, open it
offline, and complete the entire workflow using its own executable and files.

The first release covers a steady-state block flow diagram (BFD), total mass and
energy balances, separate interactive Sankey views, and SVG and CSV export.
Users start with a blank BFD or open an existing balance document. The unit of
modeling is a named process stage. Detailed equipment sizing, reaction and
separation models, dynamic inventory, batch totals, and simulator project
exchange are outside the first release.

| Workflow | First-release outcome |
|---|---|
| Draw a BFD | Place process blocks, connect material and energy flows, identify the plant boundary, and group blocks into process stages. |
| Enter known rates | Enter estimates or measurements directly. Enable optional property-backed material enthalpy per stream when the inputs are available. |
| Check balances | See inflow, outflow, residual, and status for each block, stage, and plant boundary, with independent mass and energy status. |
| Build and share a Sankey | Inspect mass and energy charts, see where material and energy go, and export a closed diagram as SVG with its balance table as CSV. |

## 2. Architecture and standalone boundary

```mermaid
flowchart LR
    Desktop["Block Flow & Sankey desktop"] --> Balance["Balance model and document"]
    Balance --> Properties["Shared property packages and embedded data"]
    Simulator["Flowsheet Simulator"] --> Properties
    Balance --> Output["BFD, balance table, and Sankey projection"]
```

- Add a GUI-independent `block-balance` crate for graph validation, rate
  resolution, persistence, the property adapter, and the graph projection used
  by the charts. Add an egui `block-balance-desktop` binary for the BFD editor,
  chart layout and rendering, and native file dialogs. Use in-process Rust
  libraries for calculation. Keep the new dependency trees clear of
  `thermo-desktop`, `flowsheet-project`, and `flowsheet-core`, including
  transitive dependencies.
- Reuse `property-packages`, embedded component records from `thermo-data`,
  and existing quantity and diagnostic types. Put the shared package catalog,
  preparation helpers, and utility state calculations below the application
  boundary. Preserve the simulator's package defaults and numerical results
  when extracting shared helpers. The catalog describes which operations,
  components, phases, and ranges each model supports. Package setup records
  the ordered component roster, interactions, and their source when applicable.
  An all-zero interaction matrix requires an explicit, recorded choice.
- Give Block Flow & Sankey its own executable, launcher, settings location,
  installer identity, and document association. Ship its property code and data
  with its own distribution. Start with a per-user Windows installer and a
  standalone Ubuntu archive with a launcher and documented system libraries.
  Each distribution must support the complete workflow without a simulator
  installation, a license service, a network connection, or a development
  runtime.

## 3. Property model coverage

The first release targets all seven existing process packages with
temperature–pressure (TP) flash support and the shared utility packages below.
Each model is available for its independently qualified use cases. Keep the
manual rates workflow available for projects with limited state data.

| Model or family | Use in Block Flow & Sankey |
|---|---|
| Peng–Robinson (PR), Peng–Robinson Boston–Mathias (PR-BM), and Soave–Redlich–Kwong (SRK) | Evaluate material enthalpy for supported hydrocarbon and gas mixtures. Qualify each cubic variant separately with its own interaction parameters and caloric reference. |
| NRTL with an ideal-gas vapor phase (NRTL-IG) | Evaluate material enthalpy for supported nonideal liquid mixtures with the matching directed interaction and vapor-model data. |
| Aqueous Henry with an ideal-gas vapor phase (Aqueous-Henry-IG) | Evaluate material enthalpy for gases and dilute dissolved gas in water within the model's qualified composition and state ranges. |
| GERG-2008 | Evaluate material enthalpy for supported natural-gas compositions and states. |
| EOS-CG-2021 | Evaluate material enthalpy for supported carbon-capture and CO₂-rich gas mixtures. |
| IAPWS-IF97 water and steam | Evaluate water, steam, and condensate supply and return states for utility duties. |
| Aqueous ethylene glycol and propylene glycol | Evaluate heating and cooling utility states for supported concentrations and temperatures. |
| Lemmon dry air and ASHRAE RP-1485 humid air | Evaluate dry-air and humid-air utility states. Report the dry-air mass basis and account for condensate when present. |

- Allow selection of one process package per BFD, with utility models assigned
  independently per service. Derive a utility duty from a stated utility flow
  and supply and return enthalpy change, or derive the utility flow from a
  stated duty. Keep inferred utility flow in the service details. A utility
  contributes to the process mass boundary only when the user draws an
  explicit material connection. If linked utility supply and return material
  streams already represent a transfer in the boundary balance, show the
  corresponding duty in the service details and count the material enthalpy
  terms in the balance.
- Record the package, model and data versions, caloric reference, inputs, and
  parameter provenance with calculated results and their exports. Require
  explicit errors for unsupported operations, incompatible components or
  references, and out-of-domain states. Capability-specific models such as the
  experimental aqueous MEA CO₂ partial-pressure model are candidates for
  dedicated property tools. A pressure-only result cannot supply material
  enthalpy.
- Add future EOS, activity, electrolyte, and specialty models through catalog
  entries and qualified property operations. Apply the same reference
  requirements to each addition. Release support is assigned by operation and
  domain, with matched independent fixtures required before exposure.

## 4. Balance and document contracts

### Diagram and inputs

- Model process blocks, feed and utility sources, product and waste sinks, and
  recovery and loss sinks. A material edge carries one mass rate and optionally
  one energy rate. An energy edge carries heat or work. Internal links are
  entered once and belong to both connected blocks. Use typed ports and stable
  identifiers. Display generic rectangles for process blocks.
- Let a material outlet use a fixed rate, a fraction of the block's total mass
  inflow, or the remaining inlet mass after the other outlets. Allow one
  remainder per block for each quantity. Keep missing input and explicit zero
  distinct. Resolve dependencies independently by quantity, with mass rates
  resolved first wherever they drive material energy. Check recycles with
  sufficient specified rates and identify the unresolved links when a cycle
  still depends on itself.
- Record material energy as a fixed signed rate, mass rate multiplied by
  specific enthalpy, or one outlet remainder. For a state-derived value, use
  temperature, absolute pressure, and mole composition with the selected
  property package. Compute energy flow from mass rate times the package's
  molar enthalpy divided by mixture molar mass. Store the property source and
  caloric reference. A zero material rate has zero energy flow. A positive
  material rate with unavailable properties remains unresolved.
- Require one material-energy reference per document. Manual energy values
  must be declared on that reference. A document can use a documented manual
  reference or the selected package reference. Changing the reference
  invalidates affected results and requires reconfirming affected manual
  entries. Combine utility and material energy through utility duties expressed
  as enthalpy differences within the utility model's own reference.
- Close mass and energy against their respective in-minus-out residuals. Use
  an initial relative budget of `1e-6` times the greater of total inlet or
  outlet magnitudes, with absolute floors of `1e-9 kg/s` and `1e-3 W`.
  Reject negative mass rates and nonfinite inputs or results. Preserve signed
  reference-relative material energy. A loss is an explicit outgoing flow or
  a user-designated remainder. Any other imbalance remains a residual.

### Saved document and result state

- Use a versioned `.balance.json` format with a document type identifier,
  stable graph IDs, quantity specifications, property settings and reference,
  diagram layout, groups, and display units. Store canonical rates in kg/s and
  W. Default to kg/h and kW on screen.
- Block Flow format 6 saves the caloric reference last confirmed on each fixed
  material energy rate and specific enthalpy. Editing the input on the active
  reference or confirming it in the inspector records that reference. A
  different active reference leaves the input pending, including after reopen.
  Versions 1 through 5 migrate by affirming existing manual inputs on the
  saved nonblank reference. Inputs without a reference still require review.
- Format 7 stores the display unit preset and per-quantity overrides.
- Format 8 stores each stage's name, process block IDs, and collapsed state.
  Use **Edit → Group blocks into stage** to select connected blocks and the
  **Stages** menu to inspect a stage in Block Flow or Sankey. The stage details
  show both boundary balances and provide access to member diagnostics.
  Deleting a block or flow dissolves a stage when fewer than two members remain
  or the remaining members are disconnected. Undo restores the previous group.
- Format 6 also stores optional material supply and return flow IDs on a
  boundary thermal duty. A valid pair crosses the duty's process block from a
  source and to a sink. The material energy alone enters closure and the Sankey.
  The duty remains visible in the inspector and CSV. CSV keeps its counted
  `value` cell empty and records the declared duty and material enthalpy
  change in dedicated detail columns. A difference beyond the energy closure
  tolerance appears on the duty and block. A broken association requires
  repair or explicit unlinking.
  Unlinking restores the duty's contribution. Older documents migrate with
  their duties standalone.
- Store a copy of each placed block template and bind links to its named ports.
  Keep standalone custom templates in versioned `.block-template.json` files.
  Required connections affect closure for the quantities they carry. Outlet
  defaults create editable flow specifications when the link is drawn.
- Write atomically. Reject unsupported file versions, duplicate IDs, dangling
  references, invalid connections, nonfinite values, and invalid groups before
  replacing the open document. A broken utility association is an energy
  diagnostic and can be saved as a draft. Persist the inputs and recompute
  results on open. Save drafts with unfinished specifications.
- Return per-link values and origins, per-boundary closure, and diagnostics
  from one evaluated snapshot. After an input edit, mark affected results stale
  while recalculating. Commit a background property result only when its input
  revision still matches. Layout and group changes recalculate the view
  without repeating property calls.

## 5. Sankey design and acceptance

- Generate the mass and energy charts from the same evaluated snapshot as the
  balance table. Each chart has its own proportional width scale and units.
  Use the same names, selection, and stage divisions as the BFD. A signed
  negative material enthalpy rate reverses the energy ribbon. Its detail view
  gives the signed value, reference, and original material direction.
- Allow users to collapse a connected, nonoverlapping group into a named
  stage. Show crossing links and hide internal links in the stage view. Compute
  stage residuals from the actual boundary and keep unresolved member
  diagnostics accessible. Choose deterministic layers and route return links
  visibly for loops. Retain all nonzero terms in the table, including terms
  whose proportional ribbons are too thin to label.
- Show known links in an incomplete preview with a visible status. Export the
  selected SVG only when its quantity is current and closes for the model.
  Permit mass SVG export while energy is incomplete, and vice versa when the
  energy inputs are sufficient. Keep the CSV available for diagnosing drafts.
- Build screen rendering and SVG from the same layout data. Include titles,
  labels, units, grouping, and the energy reference where relevant. Include
  stable link IDs, endpoints, rates, units, value origin, residuals, and status
  in the CSV. Long names should remain readable through inspection and in the
  table. Status and selection use text or shape as well as color.

## 6. Implementation milestones

| Milestone | Work | Exit gate |
|---|---|---|
| M0 · Independent application shell | Add the two crate targets, native window, New/Open/Save, first document format, and dependency check. | An isolated build target launches with a blank BFD and round-trips its own empty file. |
| M1 · BFD to Sankey vertical slice | Add graph editing, fixed rates, losses, forward calculation, mass and energy chart layout, linked selection, and export. | The analytical example below runs from a blank document through both SVGs and the CSV in the new app. Complete this before expanding the property UI. |
| M2 · Balance rules and shared properties | Add split and remainder rules, diagnostics, background property calls, provenance, the process package and utility catalog, grouping, and recycle routing. Bring up one TP model end to end before enabling the other families and utilities. | The analytical fixture passes. Each advertised model passes its own reference and application tests. Property failures leave the independent mass result available. |
| M3 · Desktop quality and distribution | Complete keyboard interaction, layout and accessibility checks, independent artifacts, clean-system smoke tests, and first-run documentation. | Both clean-system runs create, solve, save, reopen, and export offline. Release evidence is attached to the build. |

## 7. Tests and quality gates

### Acceptance fixtures

Use the following hand-calculated steady-state case as the first end-to-end
fixture. A feed supplies **1,000 kg/h** at **360 kJ/kg**, or **100 kW**. The first
block adds **15 kW** of utility and loses **2.5 kW**. Its outlet supplies
**1,000 kg/h** and **112.5 kW** to the next block. The second block produces
**50 kg/h** of waste carrying **5 kW**. Its remainder is **950 kg/h** of product
carrying **107.5 kW**. Grouping the two blocks removes the internal ribbon and
retains all crossing rates and both closure results. At **2,000 kg/h**, with the
same enthalpies, 5% waste split, utility and loss, the product becomes
**1,900 kg/h** and carries **202.5 kW**.

Add a versioned acceptance set with an independent, formulation-matched
enthalpy reference for each process model and supply and return references
for each utility model. Reuse qualified repository cases wherever the model,
parameters, operation, and caloric basis match. Fill any gaps with new
independently generated cases before enabling that model for release. At the
adapter boundary test a representative state, applicable single- and two-phase
states, a boundary condition, and an out-of-domain rejection. Compare the
reported enthalpy and reference, then verify the independent arithmetic from
enthalpy to energy rate. For utilities, also check wet steam, zero enthalpy
change, glycol concentration limits, and humid-air condensation where relevant.
Keep reference generation independent of the app.

| Gate | Required tests and evidence |
|---|---|
| Balance correctness | Known and missing values, explicit zero, multiple inlets, splits at 0% and 100%, conflicting specs, insufficient outlet remainder, incompatible energy reference, numerical overflow, independent quantity closure, and fixed versus unresolved recycle paths. Check the analytical fixture at link, block, stage, and plant levels. |
| Property correctness | Publish a coverage matrix by model, operation, and qualified range. Compare every advertised process and utility model with matching independent references. Check mixture molar mass, duty-to-flow and flow-to-duty conversion, model/data provenance, reference compatibility, and parameter changes. Exercise invalid composition, unsupported operations, unavailable model data, background result staleness, and mass chart availability with unresolved energy. |
| Document integrity | Round-trip ordinary, grouped, and incomplete files. Test safe rejection of unknown versions and a detailed simulator file, a failed save that preserves the last saved file, and graph edits that remove invalid selection and group references. |
| Sankey correctness | Use programmatic checks for endpoint and width ratios, zero and negative rates, tiny and large ribbons, stable order, merge and split, multiple recycle links, and grouping. Parse generated SVG and CSV against the analytical fixture. Exercise large labels, dark and light themes, chart navigation, and keyboard access. |
| Desktop workflow | Drive New → Draw → Balance → Mass/Energy Sankey → Export → Save → Open through the public UI on Windows and Ubuntu. Check that edits update both views, incomplete charts are labeled, and closed exports agree with the table. Use a fixed 100-block, 300-link performance fixture. On each release platform, record median evaluation and layout time over five warmed runs and require it to stay below one second for fixed-rate inputs. |
| Standalone installation | Build the new binary explicitly and verify its dependency tree. In clean Windows and Ubuntu environments with the network disabled and the simulator absent, start from the new distribution alone. Open the example, calculate a property-backed stream, save and reopen a project, and export both SVGs and CSV. On Windows, verify install and uninstall in a separate smoke pass. |

Run the following checks on implementation changes and publish the resulting
reports for a release candidate. Targeted binary builds and tests establish app
independence. Workspace checks protect the suite's shared libraries.

```text
cargo fmt --all -- --check
cargo tree -p block-balance-desktop --locked
cargo build -p block-balance-desktop --profile dist --locked
cargo test -p block-balance -p block-balance-desktop --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
julia --project=validation/julia validation/julia/check.jl
julia --compile=min --project=validation/julia validation/julia/check-gerg.jl
```

Use locked Julia 1.11.7 for the standard Clapeyron and GERG checks. These
regressions complement the property catalog's per-model acceptance tests.
Leave committed reference values and tolerances in place when investigating a
failure. Record the package versions, test platform, commit, built artifact,
and results of each acceptance gate. The release gate requires analytical
balance evidence, the full property coverage matrix, and successful offline
execution from the distributed artifacts.

## Repository references

- [Shared engine and runtime boundary](../../../docs/architecture.md)
- [Flowsheet usability and status conventions](../../../docs/flowsheet-and-ui.md)
- [Process symbol reference](../../../docs/design-reference/iso-10628/README.md)
- [Property model requirements](../../../docs/property-model-requirements.md)
- [Utility property models and duty conventions](../../../docs/utility-stream-requirements.md)
- [Testing strategy](../../../docs/testing-strategy.md)
- [Locked Clapeyron verification](../../../validation/clapeyron-checks.md)
