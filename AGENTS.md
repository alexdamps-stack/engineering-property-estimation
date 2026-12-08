# Guidance for AI contributors

Internal projects live in `projects/<name>/` and share this Cargo workspace,
its toolchain and its quality gates. For work in a project, also follow that
project's `AGENTS.md`. Block Flow & Sankey is in `projects/block-flow/`.

Reserve installed Flowsheet Simulator rebuilds for dedicated update workspaces
or explicit requests. Run the relevant code checks for routine changes.
For a requested update in the local Windows/Ubuntu environment, run
`powershell -File scripts/update-local-app.ps1`, then run the same command with
`-Check`. The updater verifies a candidate before publishing it and leaves open
app windows running. Report failed or unavailable updates and confirm the
installed version only after the check passes.

For PR/PR-BM or NRTL/gamma-phi model, caloric-data, or equilibrium-solver changes, run the
Clapeyron standard check in addition to ordinary Rust checks:
`julia --project=validation/julia validation/julia/check.jl` with Julia 1.11.7.
The locked Julia environment and offline reference tests are described in
`validation/clapeyron-checks.md`. Keep reference generation independent of the
Rust engine. Do not automatically replace committed fixtures or widen tolerances
to resolve a failure; review formulation, data, and reference-state compatibility.

When adding a property model or package, or a capability of one (PS flash,
fugacities, saturation, multiphase flash, transport properties, liquid density,
pseudo-components), follow `docs/property-model-requirements.md`. Do not add new
`FlowsheetPackage::cubic()` dependencies in unit code; extend the package
interface and return `UnsupportedCapability` where a package lacks an operation.

For flowsheet, PFD/P&ID, equipment-symbol, or process-interface design, consult
`docs/design-reference/iso-10628/README.md` and `manifest.json` before choosing
equipment graphics. The library contains all 296 symbols from the linked Commons
reference as editable SVG assets, plus searchable HTML and PNG contact sheets.
Reuse the traced source geometry and retain its attribution/license. Define
connection ports separately; the reference does not imply implemented simulator
capabilities. Follow `docs/flowsheet-and-ui.md` for the current interface proposal.

Include at least one active chemical reaction and one flowing material recycle
in every flowsheet stress-test scenario. Exercise them at different fresh-feed
rates and product purity requirements. Check reaction extent, recycle closure
and balances including chemical generation. See `examples/stress-tests/README.md`.
