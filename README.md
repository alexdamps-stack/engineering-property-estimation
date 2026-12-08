# Engineering Tools — Property Estimation

A Rust workspace for a planned standalone thermodynamic property engine and steady-state flowsheet simulator.

**Status: homogeneous PR/PR-BM implementation.** Validated SI types, eight pinned component records, NASA7 ideal contributions, cubic roots, fugacities and caloric properties are implemented with offline independent reference comparisons. The CLI evaluates reproducible JSON cases. A4 adds TPD stability assessment, two-phase TP flash and pure saturation pressure with independent reference comparisons ([A4 record](docs/a4-status.md)); A5 adds PH flash with a pure-fluid saturation lever rule, energy diagnostics and independent references ([A5 record](docs/a5-status.md)); A7 adds a directed, temperature-dependent NRTL liquid with an explicitly selected ideal-gas vapor, pinned methanol/water data, and gamma-phi bubble/dew points and TP/PH flash with independent Clapeyron references ([A7 record](docs/a7-status.md)). `flowsheet-core` supplies the A8 sequential engine with native unit operations, balances and the qualified headless demonstration ([A8 record](docs/a8-status.md)); A9 makes `thermo-desktop` a usable `egui` editor: it creates, solves in the background, modifies, saves and reloads projects through the GUI-independent `flowsheet-project` crate, marks exactly the affected results stale after edits, keeps failures visible, and ships as a Windows installer ([A9 record](docs/a9-status.md)). See the [A1–A3 verification record](docs/a1-a3-status.md) for formulation, tests, domains and remaining acceptance gates.

## Development plan

A10 adds deterministic tear-stream recycle solving, closure diagnostics,
bounded iteration and cancellation, plus desktop/project support and an
analytically checked recycle demonstration ([A10 record](docs/a10-status.md)).
Open [the recycle example](examples/recycle.flowsheet.json) in the editor, or run
`cargo run -p flowsheet-project --example recycle --locked` for the headless case.

A6 now supplies a [native 21-component GERG-2008 homogeneous path](docs/a6-status.md),
including native ideal/residual derivatives and caloric properties. Run
`cargo run -p thermo-cli --locked -- examples/gerg-natural-gas.json` for a
temperature/molar-density calculation, or use `examples/gerg-tp-natural-gas.json`
for pressure inversion with an explicit density bracket. Both return analytic
fugacity coefficients. Native GERG TP/PH flashes support the declared dry-gas
domain; examples are `gerg-tp-flash-binary.json` and
`gerg-ph-flash-natural-gas.json`. The A6 record gives bounds and verification.

Read the [English development plan](docs/development-plan.md) for priorities, dependencies, acceptance criteria, and indicative effort. The [original German plan](ENTWICKLUNGSPLAN.md) is preserved as the planning baseline.

Initial numerical priorities are PR/PR-BM, validated component data, stability assessment, and TP/PH flash. Native GERG-2008, NRTL, a flowsheet editor, and later acceleration are separate work packages. Excel integration is deferred.

## Workspace

| Crate | Intended role |
|---|---|
| `thermo-types` | Units, identities, composition bases, states, errors |
| `thermo-data` | Component data, interaction parameters, provenance |
| `thermo-models` | Equations of state, activity models, derivatives |
| `thermo-solvers` | Root finding, phase stability, flash calculations |
| `property-packages` | Compatible model/data combinations |
| `flowsheet-core` | Streams, unit operations, balances, calculation order |
| `flowsheet-project` | Versioned project files, package selection, result snapshots and invalidation |
| `thermo-cli` | Command-line entry point |
| `thermo-desktop` | Native flowsheet editor (`egui`) |
| `block-balance` | Steady-state block balances, documents, and Sankey layout |
| `block-balance-desktop` | Standalone Block Flow & Sankey app (`egui`) |
| `engineering-desktop-style` | Shared typography and control sizing for the desktop apps |

Additional directories: `packaging/` for the Windows installer, `data/` for pinned source transcriptions, `examples/` for reproducible cases, `validation/` for independent reference comparisons, and `docs/` for planning and architecture.

## Getting started

Install [Rust through rustup](https://www.rust-lang.org/tools/install). The repository pins its toolchain in `rust-toolchain.toml`. On Windows, install the MSVC C++ build tools and Windows SDK required by the Rust MSVC toolchain; on Ubuntu/WSL, install `build-essential` and `ca-certificates` first. GitHub CI checks Ubuntu and Windows.

From the repository root:

```sh
rustup show
cargo build --workspace --locked
cargo run -p thermo-cli --locked
cargo run -p thermo-cli --locked -- examples/homogeneous-binary.json
cargo run -p thermo-desktop --locked
```

The desktop command opens an empty flowsheet editor. To start a new flowsheet,
use **New** to add components from the database in the **Properties** tab, then
choose a property model. Use **Flowsheet** to work on the drawing and
**Properties** to revisit the model and components.
Use **File > Open** to load
the [mix, cool, expand and separate example](examples/demonstration.flowsheet.json)
or the [recycle example](examples/recycle.flowsheet.json), then press **F5** to solve.
A `*.flowsheet.json` path can also be passed as a command-line argument.
`-- --self-test report.json` runs the headless acceptance workflow without a window.
The Windows installer is built by `packaging/windows/build.ps1` (see the
[A9 record](docs/a9-status.md)). The A8 headless engine runs the independently
qualified process through native unit-operation APIs:

```sh
cargo run -p flowsheet-core --example demonstration --locked -- PR-BM
cargo run -p flowsheet-core --example demonstration --locked -- PR 100
```

The optional final argument scales all feed flows. JSON output includes streams,
phase properties, model/data/reference provenance, duties, balances and solver
diagnostics. See the [A8 implementation and verification record](docs/a8-status.md).

For future flowsheet/UI design, see the [process symbol reference](docs/design-reference/iso-10628/README.md):
296 editable SVG symbols, a searchable visual catalog, source references, and AI reuse guidance.

### Block Flow & Sankey

Run the standalone app with `cargo run -p block-balance-desktop --locked`.
See the [distribution guide](packaging/block-flow/README.md) for the Windows
installer and Ubuntu archive.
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

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo doc --workspace --no-deps --locked
julia --project=validation/julia validation/julia/check.jl
```

The Julia command is the standard independent PR/PR-BM comparison using Julia
1.11.7 and the locked Clapeyron.jl 0.6.30 environment. It runs on every push/PR
and in scheduled numerical validation. Ordinary Rust tests also compare the
committed Clapeyron reference values offline, without requiring Julia. See
[comparison scope and evidence](validation/clapeyron-checks.md).

### Desktop UI tests

`crates/thermo-desktop/tests/ui.rs` runs the whole editor headlessly with [`egui_kittest`](https://docs.rs/egui_kittest). The tests never open a window or move the real mouse:

- **Interaction tests** inject pointer and key events: placing units, connecting nozzles, moving and deleting.
- **Snapshot tests** render the UI off-screen and compare it with the PNG baselines in `tests/snapshots/`.

After an intended visual change, set `UPDATE_SNAPSHOTS=1` to re-record the baselines, then review the PNGs before committing. CI compares the snapshots on Linux and Windows. A per-pixel threshold of 0.6 and up to 20 differing pixels absorb anti-aliasing differences between renderers. When a comparison fails, CI uploads the `*.new.png` and `*.diff.png` images as the `ui-snapshot-diffs-<os>` artifact.

On Windows with **Smart App Control** enabled, freshly built unsigned test executables can be blocked ("An application control policy has blocked this file"). Run the UI tests in WSL instead (needs Ubuntu with rustup and `mesa-vulkan-drivers`):

```powershell
wsl -d Ubuntu --cd "$PWD" -- bash scripts/wsl-ui-tests.sh
wsl -d Ubuntu --cd "$PWD" -- env UPDATE_SNAPSHOTS=1 bash scripts/wsl-ui-tests.sh
```

Numerical tests compare homogeneous PR and PR-BM separately against teqp and NASA7 against Cantera. They verify implementation agreement; A4 stability/flash tests compare against an independent SciPy/teqp equilibrium solution; global stability proof and experimental accuracy are not claimed. See the [testing strategy](docs/testing-strategy.md), [contributing](CONTRIBUTING.md), [architecture](docs/architecture.md), and [artifact inventory](docs/artifact-inventory.md).

## Access and licensing

This project is public and released under the [MIT License](LICENSE). Third-party data, symbols and fonts keep their own licenses, recorded next to them (for example `data/source-extracts/` and `docs/design-reference/iso-10628/`). Workspace packages remain `publish = false`. Access to linked historical ChatGPT conversations depends on the reader's account permissions.
