# Dry two-column petroleum coupling benchmark (#190)

Two existing `PetroleumFractionator` units can exchange material through the
flowsheet's [A10 recycle interface](a10-status.md). The benchmark uses one
liquid transfer and one vapor return. Both columns have an independent
condenser and reboiler. It compares the project solver's outer material tear
with an independent simultaneous MESH calculation for both cascades.

## Connections and specifications

| From | To | State carried |
|---|---|---|
| Fresh Feed | A `feed`, stage 3 | 100 mol/s at 350 K, light/heavy cut mole fractions 0.55/0.45 |
| A `bottoms` | B `feed`, stage 2 | Bottom-stage liquid, including its enthalpy |
| B `overhead` | Recycle block → A `feed 2`, stage 2 | Partial-condenser vapor, including its enthalpy |
| A `overhead` and B `bottoms` | Products | Net distillate and residual liquid |

Both columns use PR with an explicit zero-`kij` approximation and the same
two characterised pseudo cuts (`pseudo:crude-2` and `pseudo:crude-4` from
`petroleum-v1.json`). Stage pressure is 150 kPa throughout. A has two ideal
trays and a total condenser. B has one ideal tray and a partial vapor
condenser. The duties are separate utility streams. The Recycle block's
outlet is the tear. In the once-through case B's overhead is an external
product and A has one feed.

Each section uses two operating specifications. A and B respectively fix
reflux ratios of 1.6 and 1.2, and distillate-to-gross-feed ratios of 0.33 and
0.22. Reflux ratios set condenser liquid return relative to each section's
distillate. The feed ratios and total balances determine molar circulation.
With fresh flow `F`, let `dA` and `dB` be the fractions and `R` the return
molar flow. Then `B_A = (1 - dA)(F + R)` and `R = dB B_A` in the closed
case. The denominator `1 - dB(1 - dA)` must be positive. The return's
composition and enthalpy still depend on both columns. A second independent
setpoint on the same flow would overdetermine the system.

## Residual and state contract

- The reference solves a 33-variable system. At seven stages it solves
  temperature, liquid and vapor mole-fraction log ratios, and liquid flow.
  Five vapor flows are free, with both top vapor outlets fixed by the
  condenser types and the calculated distillate flow. The residuals are
  14 component balances, 14 log-fugacity equalities, three interior
  energy balances and two reflux ratios. Condenser and reboiler duties
  close the remaining energy balances. Binary tangent-plane scans and
  distinct liquid/vapor roots verify the final phase sets.
- A link uses source molar component flows and enthalpy flow on the common
  package reference. The source pressure must meet or exceed the receiver
  stage pressure. This case uses equal pressures. It preserves the liquid
  and vapor source states on the links. No heat or work is added at the
  connection. The external network balances include fresh feed, products
  and all four utilities. Intercolumn flow and enthalpy cancel internally.
- The existing project solver runs each column's own MESH calculation
  with the previous pass's tear input. Acceptance requires the A10 tear
  state mismatch to be within `1e-10` and the connected units' component
  and energy balances to close. That makes the returned state a solved
  feedback variable. A one-pass limit from an empty tear fails, and an
  inlet below its receiving stage pressure reports the failing column.
  The acyclic solver rejects the closed graph as cyclic.

## Independent evidence

| Quantity | Once through | Coupled |
|---|---:|---:|
| A → B liquid, mol/s | 67.0000 | 78.5832 |
| B overhead, mol/s | 14.7400 exported | 17.2883 returned |
| A distillate, mol/s | 33.0000 | 38.7051 |
| Light cut in A distillate, mole fraction | 0.927263 | 0.940792 |
| B bottoms, mol/s | 52.2600 | 61.2949 |

The independent generator uses Node's standard library. It computes PR
properties by bracketing cubic roots and integrates the previously
characterised cuts' heat capacities. It uses a damped Newton solve, starting
with the once-through solution and increasing the fraction returned in
increments of 0.25. No production calculation supplies its expected values.

```sh
node validation/columns/generate-petroleum-column-loop.mjs > petroleum-column-loop-candidate.json
cargo test --locked -p flowsheet-project --test petroleum_column_loop
```

The project regression compares both products, both transfer states, stage
temperatures, four duties, network balances and JSON round trips. It uses the
petroleum-v1 budgets for flows, compositions, temperatures and duties, plus
0.02 J/mol for molar enthalpy to cover propagation of the temperature and
composition budgets. Independent reference states are synthetic PR
implementation checks, based on a dry two-cut mixture.

## Remaining scope

The existing graph interface uses whole outlet-to-feed material streams
and retains a sequential-modular tear. A monolithic MultiFrac/SCFrac unit
would need explicit per-section and stage identifiers, link source and
destination phase semantics, flow or split ownership, pressure-changing
link handling and DOF validation across the links. It also needs a general
residual assembler and numerical tests for initialization, rank deficiency,
vanishing phases and interacting loops. Heat-integrated columns need a
separate energy-link specification and residual. This benchmark makes no
convergence claim for other loops. Free-water decant has a separate
[property-model qualification](petroleum-decant-qualification.md).
