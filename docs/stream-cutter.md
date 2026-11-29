# Stream cutter (#175)

The cutter has one material inlet and one material outlet. In an acyclic
project, select a **Destination package** in its specification panel. For
example, with PR as the project package, select **Alternate (PR-BM)**. The
cutter uses the destination package to reflash the stream at the inlet's
absolute pressure and molar enthalpy. A second cutter can select **Project
(PR)** to return to the default package. Selecting the package already used
by the inlet is a specification error.

Feeds start in the project package. Ordinary units use the package carried by
their material inlets and assign it to all their material outlets. Multiple
connected material inlets of the same unit, including an exchanger's two
sides, must carry the same package. This rule also applies to streams with
zero flow. Energy connections carry duty independently of package assignment.

The two packages share the complete list of canonical embedded component IDs,
in the same order, along with the configured interaction matrix, its source,
and the PH search interval. The ideal caloric basis uses NASA7 heat-capacity
integrals with pure ideal h and s zero at 298.15 K and 1 bar. The solver checks
both package references before calculation and verifies the reference carried
by each phase crossing the boundary. There is no caloric offset.

The cutter carries total molar flow, every overall component flow, mass flow,
pressure and enthalpy flow across the boundary. Its duty is zero. The engine
checks 1e-8 relative component and mass closure and 2e-9 scaled energy closure.
The destination flash recomputes temperature, phase split, entropy, density
and other state properties. Empty streams propagate without a state. The
configured PH bounds and the destination package's existing VLE flash domain
apply. An inlet with multiple liquid phases is rejected.

The format 4 cutter specification adds an optional `destination` field with
the value `alternate` or `project`. An older cutter drawing loads with the
destination unset and requires a selection before solving. Legacy
single-package files use their original calculation path and fingerprints.
Each cutter and its dependents include both packages' model and data identities
in their result fingerprints. Units and streams in the alternate region store their own
provenance. The desktop displays a material stream's package in **Diagnostics
and provenance**. The existing cutter drawing uses the traced `s6-516-reducer`
asset with separately defined material ports. [Asset attribution and license](design-reference/iso-10628/README.md#attribution-and-license)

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
