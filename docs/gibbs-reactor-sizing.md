# Gibbs reactor working-volume screen

This FEL-1/FEL-2 screen estimates fluid working volume at a single simulated
steady-state point. Supply an independent residence-time target in seconds
from test data, a separate kinetic design, or another documented engineering
basis. Use a time specified on the same inlet volume basis as the screen.
For this calculation the target is an inlet-referenced nominal space time.
Gibbs minimization determines equilibrium composition subject to the model's
constraints. Establishing whether a candidate design can approach that
equilibrium requires separate kinetic and contacting evidence.

## Calculation and validity

Choose one volumetric basis at the solved reactor inlet temperature and
absolute pressure, upstream of the reactor pressure drop.

| Basis | Solved inlet requirement | Actual inlet volume flow `Q` |
| --- | --- | --- |
| `inlet_vapor` | Single vapor phase | Mass flow divided by the active package's vapor density |
| `inlet_liquid` | Single liquid phase with engineering density available | Existing project engineering liquid volumetric flow |

The design flow is `Q_design = Q × (1 + capacity_margin_fraction)`. The
working volume is `V_working = residence_time_s × Q_design`, in m³. Enter a
finite positive time and a finite nonnegative capacity margin as a fraction.
For example `0.15` represents 15% additional throughput at the same inlet
temperature, pressure, composition and density. The relation between inlet
volumetric flow, working volume and nominal space time is the definition
given in [Elements of Chemical Reaction Engineering, Chapter 2, Space Time](https://public.websites.umich.edu/~elements/7e/02chap/summary.html).
The capacity margin is an explicit design assumption.

The screen requires a current solved Gibbs reactor and a positive-flow inlet.
Multiphase and supercritical inlets, basis mismatches, extrapolated phase
properties and invalid numerical results return diagnostics. An absent
engineering liquid property makes liquid sizing unavailable. A failed
engineering liquid density evaluation retains the package diagnostic, and
unassessed validity is reported in the sizing diagnostics. The report includes
the inlet package provenance and the liquid density method where applicable.

The output is limited to fluid working volume. Vessel geometry, freeboard,
shell capacity, catalyst inventory, phase holdup, heat transfer, internals,
pressure design and relief require separate engineering.

## Run on a project

From a repository checkout, pass a saved project file and the exact unit tag.
The command runs the ordinary project solver and prints a separate JSON sizing
report.

```text
cargo run -p flowsheet-project --example gibbs_reactor_sizing -- project.json "R-101" inlet_vapor 30 0.15
```

Rust callers can use `flowsheet_project::size_gibbs_reactor` with the project,
a current `ResultSet` from `solve_project` or a saved project, the reactor ID
and a `GibbsReactorSizingBasis`. The sizing basis and report live outside the
project file. The same solved snapshot can be screened at multiple design
margins or residence times.
