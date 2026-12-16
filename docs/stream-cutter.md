# Stream cutter (#175)

The cutter has one material inlet and one material outlet. Use **Properties →
Property package → Package library** to add and name additional packages. Choose a **Destination package** in the cutter's specification
panel. For example, with PR as the default, add a PR-BM package and select it
at the cutter. A second cutter can select the default PR package or another PR
entry to switch back to that model. Selecting the inlet's package is a
specification error. A package assigned to a cutter or sub-flowsheet cannot be removed.

The cutter reflashes at the inlet's absolute pressure and molar enthalpy.

A sub-flowsheet inherits its parent's property package by default. Select a
library package or the project default in its inspector to start a new package
region. Feeds use their assigned scope's package. A stream crossing into another
region reflashes when its source and destination packages differ. Its reported
state is on the receiving side, and its provenance identifies both packages.

A cutter's destination takes precedence downstream inside the same scope,
including nested windows that inherit that scope. Another cutter or an
explicitly configured scope starts a new assignment. Multiple material inlets
inside one scope must agree, including both sides of an exchanger and any
zero-flow inputs. Energy streams carry duty independently of package assignment.

Every boundary must match a row in the engine's compatibility contract table.

| Source and destination (either direction) | Canonical component roster | Caloric basis | Binary interactions |
| --- | --- | --- | --- |
| PR ↔ PR-BM | Same embedded component IDs in the same order | NASA7 ideal heat capacities, with pure ideal enthalpy and entropy zero at 298.15 K and 1 bar | Same ordered interaction matrix and source |

The solver checks the two packages before calculating and verifies the reference
carried by each phase crossing the boundary. The PR ↔ PR-BM contract uses no
caloric offset. A transition without a contract fails during specification
validation and names both packages.

The cutter carries total molar flow, every overall component flow, mass flow,
pressure and enthalpy flow across the boundary. Its duty is zero. The engine
checks 1e-8 relative component and mass closure and 2e-9 scaled energy closure.
The destination flash recomputes temperature, phase split, entropy, density
and other state properties. Empty streams propagate without a state. The
configured PH bounds and the destination package's existing VLE flash domain
apply. An inlet with multiple liquid phases is rejected.

Format 7 stores explicit library entries by stable project-local IDs. A
cutter's destination or a sub-flowsheet package setting can reference one of these IDs. Formats 4–6 continue to
read `project` as the default and `alternate` as the implicit matching PR
variant with the default package's component and interaction inputs. A cutter
with an unset destination requires a selection before solving.

Each cutter and its dependents include the relevant package fingerprints in
their result currency checks. Changes to package inputs make affected results
stale. Renaming a package leaves its ID and fingerprints unchanged. Results in
library regions store their package ID and model and data provenance. The
desktop shows this information for material streams in **Diagnostics and
provenance**. Legacy single-package files retain their calculation path and
fingerprints.

The existing cutter drawing uses the traced `s6-516-reducer` asset with
separately defined material ports. [Asset attribution and license](design-reference/iso-10628/README.md#attribution-and-license)

The independent cases cover a single-phase PR-to-PR-BM transition and a
two-phase PR-BM-to-PR transition. The generator uses Clapeyron TP and PH on
matched parameters and the same caloric basis. It also calculates a
downstream specified-temperature outlet on the assigned package. See the
[fixture](../validation/fixtures/stream-cutter-v1.json),
[generator](../validation/julia/generate_stream_cutter.jl) and
[solver and persistence tests](../crates/flowsheet-project/tests/stream_cutter.rs).
Generate a candidate with the locked Julia 1.11.7 environment.

```text
julia --project=validation/julia validation/julia/generate_stream_cutter.jl --output stream-cutter-candidate.json
```

## Requirements for broader support

- Additional package families need a typed component roster and data identity,
  a qualified enthalpy reference transformation where the caloric bases differ,
  and independent validation over each supported phase and composition domain.
- Reordered or different rosters need an explicit canonical ID mapping and a
  policy for missing components and composition-indexed unit specifications.
  Pseudo-component support needs shared characterization identity beyond its
  project-local ID.
- VLLE transfer requires further qualification.

## Recycles

Compatible package regions can participate in the same recycle, including
inside or across a solve block. Cutter outlets, material sources and scope
entries anchor package assignment before tear initialization. Within a scope the
assignment follows material connections, including those on cycles. Paths
without an anchor use the scope's base package. If two paths reach a regular
unit with different packages, the solver names the conflicting inlet and
requires a cutter before the join.

A tear on a scope boundary represents the receiving side of the stream. Its
starting state, updates and residuals use the receiving package. The boundary
still checks component flow on the shared canonical IDs, mass and energy
on the shared caloric basis. The closed tear also satisfies the cutter's
component, mass and energy tolerances on the receiving side.
