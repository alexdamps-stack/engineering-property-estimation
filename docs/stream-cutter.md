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
| PR ↔ PR-BM | Canonical embedded component IDs, mapped by ID | Shared NASA7 ideal-gas reference | Same interaction values on shared component pairs and same source |
| PR ↔ SRK | Flowing methane, ethane and propane, mapped by ID. Both states must lie within 235–435 K and 10–50 bar. | Shared NASA7 ideal-gas reference | Same interaction values on shared component pairs and same source |
| PR-BM ↔ SRK | Flowing methane, ethane and propane, mapped by ID. Both states must lie within 235–435 K and 10–50 bar. | Shared NASA7 ideal-gas reference | Same interaction values on shared component pairs and same source |
| PR ↔ NRTL-IG | Methanol and water in both packages, in either order. Both states must lie within 275–425 K at 1 bar and 10–90 mol% methanol. | Shared NASA7 ideal-gas reference | Zero PR binary interactions and the embedded methanol–water NRTL data |

The solver checks the two packages before calculating and verifies the reference
carried by each phase crossing the boundary. These contracts share pure ideal
enthalpy and entropy zeros at 298.15 K and 1 bar, so their caloric transformation
has a zero offset. Liquid caloric and cubic departure terms belong to each
model's state calculation. They remain part of the enthalpy passed to PH.
A transition without a contract fails during specification validation and names
both packages.

A contract with different references must declare both reference identities,
the independent qualification evidence and a destination-minus-source offset
for every flowing canonical component. The solver would add the composition
weighted offset to the PH target and audit closure on the destination reference.
The receiving stream would record the applied offset and its evidence. Every
current contract uses the shared reference.

The destination composition is assembled by canonical component ID. Components
that exist only in the destination start at zero. A source component that is
absent from the destination must carry exactly zero flow. Recovery fractions,
reactor species and other composition-indexed specifications are checked against
the package used by their unit.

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

The additional [fixture](../validation/fixtures/stream-cutter-pairs-v1.json)
and [generator](../validation/julia/generate_stream_cutter_pairs.jl) validate
SRK in both directions with each PR variant and PR ↔ NRTL-IG. The reference
cases cover vapor, liquid and VLE, pure propane and binary and ternary mixtures,
reversed component order, and cubic rosters with a zero-flow source or destination
component.
The standard Clapeyron check regenerates the new fixture in a temporary directory.
To generate a candidate separately, run the generator in the same locked
Julia 1.11.7 environment.

```text
julia --project=validation/julia validation/julia/generate_stream_cutter_pairs.jl --output stream-cutter-pairs-candidate.json
```

## Requirements for broader support

- Additional package families need a typed component roster and data identity,
  a qualified enthalpy reference transformation where the caloric bases differ,
  and independent validation over each supported phase and composition domain.
- PR-BM ↔ NRTL-IG and SRK ↔ NRTL-IG remain outside the contract table.
  Their references are shared, but the boundary states for those pairs have not
  been independently qualified. The PR ↔ NRTL-IG contract is limited to the
  binary, pressure and temperature range in the table.
- GERG-2008 and other packages with distinct caloric bases require independent
  qualification of a composition-weighted reference offset and TP-to-PH closure.
  The engine rejects those pairs until that evidence is available.
- Pseudo-component support needs shared characterization identity beyond its
  project-local ID. Local catalog records are outside the embedded data used
  for qualification.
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
starting state, updates and residuals use the receiving package and roster. The
boundary checks canonical component flows, mass and energy on the destination
caloric reference. An explicit cutter in a converged loop also maps its inlet
to that basis before checking closure. The closed tear satisfies the cutter's
component, mass and energy tolerances on the receiving side.
