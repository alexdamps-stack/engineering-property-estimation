# Guidance for AI contributors: Block Flow & Sankey

This directory is a separate internal project. The repository-level
[AGENTS.md](../../AGENTS.md) still applies. This file adds the project's own
rules.

Keep the project's code, documentation, examples and packaging in this
directory. Use the repository's `crates/` directory only for libraries the
project shares with the simulator (`property-packages`, `engineering-units`,
`edit-history`, `engineering-desktop-style`). Do not add dependencies on
`thermo-desktop`, `flowsheet-core` or `flowsheet-project`. Rust CI enforces
this. Before adding a shared library dependency, update the trigger paths in
`.github/workflows/block-flow-distribution.yml`.

Quality gates are the same as for the rest of the repository. Before handing
over a change, run these commands from the repository root:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo doc --workspace --no-deps --locked
```

For iteration, `cargo test -p block-balance -p block-balance-desktop --locked`
is enough. Run the workspace-wide commands before a pull request, and always
after changing a shared library. On Windows with Smart App Control, run Cargo
in WSL. If a change affects property-package behavior or reference data that
the app uses, the repository-level Clapeyron and property-model requirements
also apply.

Every example in `examples/` has a test that opens the document and checks
that the balance closes. Each test also compares at least one stream against
the worked-case value. Take expected values from the case's source calculation
(for example, `examples/future-fuels/source/`), not from the app's output. Do
not widen tolerances or change baselines to make a failing check pass. Find
the cause in the document, the model or the source data.

Packaging scripts in `packaging/` locate the repository root from their own
location. Keep that behavior and run them from any directory. Distribution
changes are checked by the Block Flow distribution workflow on Windows and
Ubuntu.
