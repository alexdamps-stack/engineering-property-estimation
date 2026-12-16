# Stream cutter (#175)

The cutter has one material inlet and one material outlet. Use **Properties →
Property package → Package library** to add and name additional packages. In an
acyclic flowsheet, choose a **Destination package** in the cutter's specification
panel. For example, with PR as the default, add a PR-BM package and select it
at the cutter. A second cutter can select the default PR package or another PR
entry to switch back to that model. Selecting the inlet's package is a
specification error. A package assigned to a cutter cannot be removed.

The cutter reflashes at the inlet's absolute pressure and molar enthalpy.

Feeds start in the project package. Ordinary units use the package carried by
their material inlets and assign it to all their material outlets. Multiple
connected material inlets of the same unit, including an exchanger's two
sides, must carry the same package. This rule also applies to streams with
zero flow. Energy connections carry duty independently of package assignment.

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
cutter's destination can reference one of these IDs. Formats 4–6 continue to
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
- Recycles need package assignment across cycles before tear-state
  initialization, package-aware closure, and convergence tests. VLLE transfer
  needs a phase-selection and stability contract at the destination.
