# Block Flow & Sankey

Block Flow & Sankey is a standalone editor for steady-state block diagrams,
mass and energy balances, and Sankey charts. It is a separate internal project
in this repository with its own crates, documentation, examples, packaging and
release workflow. It is not a flowsheet simulator front end and must not depend
on the simulator crates.

The project stays in the repository's Cargo workspace. It uses the same
toolchain, lockfile, lints and quality gates as the rest of the repository. See
[AGENTS.md](AGENTS.md) for the project's contribution rules.

## Layout

| Path | Contents |
|---|---|
| `crates/block-balance` | Block documents, balance equations, templates, property adapters and Sankey layout |
| `crates/block-balance-desktop` | Standalone desktop app (`egui`) and its headless self-test |
| `docs/` | [Development plan](docs/block-flow-sankey-development-plan.md), [property qualification matrix](docs/block-flow-property-qualification.md) and open [UI review findings](docs/ui-review-2026-12.md) |
| `examples/` | Native `.balance.json` documents with worked-case references, such as the [future fuels, terminals and pipelines set](examples/future-fuels/README.md) |
| `packaging/` | Windows installer, Ubuntu archive, staging, notices and desktop smoke tests ([distribution guide](packaging/README.md)) |

Shared libraries stay in the repository's `crates/` directory:
`property-packages`, `engineering-units`, `edit-history` and
`engineering-desktop-style`. Changes to these libraries affect both this app
and the simulator.

## Run

From the repository root:

```sh
cargo run -p block-balance-desktop --locked
```

See the [distribution guide](packaging/README.md) for the Windows installer and
the Ubuntu archive.

## Using the app

Open **Help → Quick start** for an offline walkthrough from a blank diagram
to a closed mass and energy balance with exports.

Choose **Examples → Basic balance** for a two-block material and energy balance, or add sources,
process blocks, and sinks to a new diagram. Switch to **Mass Sankey** or
**Energy Sankey** to explore the live diagram. Drag to pan, use Ctrl+scroll
or the zoom buttons to zoom, and choose **Fit** to see the whole chart. Hover
over a ribbon for its rate. Click a block to highlight its incoming and outgoing
ribbons, or click a ribbon to inspect its endpoints and open it in **Block Flow**.
Use **Find in Sankey** to select a block or flow by name and **Returns** to
highlight ribbons routed back to an earlier column. **Export SVG** saves a
closed diagram. **Balance Table**
shows known rates and missing inputs, and **Export CSV** includes residuals.
Set **Energy type** on each duty link to distinguish electrical power, shaft
work, heat, or cooling. Cooling is the heat rate leaving the block being cooled.
The Energy Sankey colors these separately from energy carried by material and
uses kW for each transfer rate. Open **Boundary energy by type** in the balance
table to see what enters and leaves the plant in each category. SVG and CSV
exports carry the same categories. Older unclassified duties open as **Unspecified**.

Open **Appearance** in either Sankey view to choose a theme, adjust layout
spacing, label size, and ribbon opacity, or change individual colors for the
background, blocks, text, and flow types. You can also hide block names or the
energy legend. The project saves these settings for both Sankey views, and
**Export SVG** uses the chart appearance.

With **Track energy** enabled, open **Process properties** to select a process
model and component roster. Then choose **From stream state** on a material
flow and enter temperature, absolute pressure, and mole composition. Use the
calculated enthalpy reference for that document's material energy balance.
The app also accepts entered rates and specific enthalpies.
See the [Block Flow property qualification matrix](docs/block-flow-property-qualification.md)
for supported operations, validation evidence, and export provenance.

On a boundary energy flow, select a **Utility** service and enter its supply
and return states. The app can infer utility flow from a known duty or calculate
the duty with **From utility mass rate**. The calculated utility flow appears in
the service details. The [development plan](docs/block-flow-sankey-development-plan.md)
records model coverage, the remaining qualification work, and release gates.

Open **Block library** for mixer, splitter, heater, cooler, pump, and bulk
separator templates. **Open unit example** loads a complete balance with both
Sankey views, and **Insert block** places the template in the current BFD.
Choose named inlet and outlet ports when making connections.

Use **Custom Modeler** to start a blank template or edit a copy. Define named
material and energy ports, choose which connections are required, and set
default energy types and outlet rules. Save a reusable `.block-template.json` file or insert the
block directly. Each placed block keeps a copy of its template. These blocks
model specified rates, heat and work, split fractions, and balance remainders.

On a process outlet, **Share of inlet mass** uses total incoming material.
**Share of total inlet energy** includes material energy and incoming heat
and work. **Follow mass split** gives a material outlet the mass-weighted
specific enthalpy of the material inlets. Use **Remainder** on one outlet per
quantity to subtract all other outlets from the inlet total. Enter utility
duties on energy links and use the same reference for manual material energy.

The **Examples** menu also offers **Fischer–Tropsch** and **Methanol-to-Jet**.
Both flowsheets start with 100 MW of electricity, 12 t/h of net CO₂ from air,
and 14.85 t/h of water. Open **Mass Sankey** to trace oxygen, water, light-gas
recycle and purge, and liquid products. **Energy Sankey** follows electricity
through capture, electrolysis, and syngas preparation, then shows heat recovery,
rejected heat, and the energy carried by the products.

The route stages are inspired by [Eyberg et al. (2024)](https://doi.org/10.1016/j.enconman.2024.118728).
The projects use illustrative aggregate rates and a lower heating value (LHV)
basis at 25 °C. Water, CO₂, and O₂ carry zero chemical energy on this basis.
The capture boundary accounts for net CO₂ and omits the bulk air throughput.
Heat transfers are entered as duties and rejected heat closes the energy
balance. The jet-range fraction is an illustrative product split. The models
do not calculate component or carbon balances, fuel specifications, or
production cost. The headless workflow exports the two projects, their balance
tables, and both Sankey views under `ptl-examples/`.

**Gas-fired combined cycle** follows 7.2 t/h of natural gas and 360 t/h of air
through a gas turbine and a heat-recovery steam cycle. On the illustrative
100 MW fuel LHV basis, the plant exports 56 MW of electricity, rejects 28 MW
through condenser cooling, and releases 14 MW as stack gas sensible heat and
2 MW through generator and auxiliary losses. The steam loop recirculates
66 t/h of water. Cooling crosses the model boundary as a duty. The example
uses entered performance assumptions inspired by the configuration described
by the [U.S. Energy Information Administration](https://www.eia.gov/todayinenergy/detail.php?id=52158).

**Biomass to biomethane** follows 10 t/h of wet organic feed and 2 t/h of
dilution water through feed preparation, anaerobic digestion, and biogas
upgrading. It produces 0.33 t/h of biomethane, 11 t/h of wet digestate, and
0.67 t/h of CO₂-rich offgas. It tracks the chemical energy in digestate and
the methane remaining in the offgas at the upgrader outlet. The rates and
yields are illustrative inputs. The process follows the stages described by
the [U.S. EPA](https://www.epa.gov/anaerobic-digestion/basic-information-about-anaerobic-digestion).
The headless workflow exports both projects, their CSV balance tables, and
both Sankey views under `plant-examples/`.


Run the headless save, reopen, calculate, and export workflow with
`cargo run -p block-balance-desktop --locked -- --self-test target/block-balance-smoke`.

## Checks

The project uses the repository's quality gates. Rust CI runs them across the
whole workspace on Ubuntu and Windows, and a pull request must pass them before
merging:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo doc --workspace --no-deps --locked
```

For a change confined to this project, these commands give faster feedback
before the workspace-wide run:

```sh
cargo clippy -p block-balance -p block-balance-desktop --all-targets --locked -- -D warnings
cargo test -p block-balance -p block-balance-desktop --locked
```

Rust CI also fails if `block-balance-desktop` depends on `thermo-desktop`,
`flowsheet-core` or `flowsheet-project`. The
[Block Flow distribution workflow](../../.github/workflows/block-flow-distribution.yml)
builds the Windows installer and the Ubuntu archive. It then runs the offline
desktop smoke tests and the performance check whenever this project or one of
its shared libraries changes.
