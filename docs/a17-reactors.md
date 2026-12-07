# A17 reactors

Status: implemented:
- conversion reactor (#191)
- yield reactor (#192)
- equilibrium reactor (#193)
- Gibbs reactor (#194)
- CSTR (#195)
- plug-flow reactor (#196)
- batch reactor (#197)

All seven are part of the A17 palette extension (#170).

Every reactor has one material inlet and one material outlet. Energy streams
are not modelled yet, so the duty is reported on the unit result. The outlet
is one equilibrium stream at the outlet conditions; route it to a separator
for a vapor/liquid split. New reactors start without an adiabatic default,
because an adiabatic exothermic reaction readily leaves the package
temperature domain.

| Unit | Aspen Plus / HYSYS / DWSIM | Chemistry | Thermal | Other inputs |
|---|---|---|---|---|
| Conversion reactor | RStoic / Conversion | Reactions, each with **one of**: fractional conversion of a key reactant, or molar extent (mol/s); applied in order | Adiabatic, outlet T, or duty | Pressure drop |
| Yield reactor | RYield / Yield Shift | Relative mass yields; inert components | as above | Pressure drop |
| Equilibrium reactor | REquil / Equilibrium | Independent reactions, each with K **from Gibbs energies** or a **correlation** `ln K = a + b/T + c ln T + d T` | as above | Fugacity basis, temperature approach, pressure drop |
| Gibbs reactor | RGibbs / Gibbs | All non-inert components; element conservation | as above | Fugacity basis, temperature approach, inerts, pressure drop |
| CSTR | RCSTR / CSTR | Kinetic reactions | as above | Volume (m³), pressure drop |
| Plug-flow reactor | RPlug / PFR | Kinetic reactions | **One of**: isothermal T, adiabatic, coolant (T_c and U) | Length and diameter (m), linear pressure drop |
| Batch reactor | RBatch | Kinetic reactions | **One of**: isothermal T, adiabatic | Reaction time (s); constant pressure |

## Shared foundations

### Data

Element counts come from the source formulas. Standard formation enthalpy and
absolute entropy come from the retained NASA7 constants a6 and a7 of the
lower interval:
- `Component::standard_formation_enthalpy`;
- `Component::standard_entropy`;
- `Component::standard_gibbs_energy(T)`, which is `dHf + h(T) − T (S0 + s(T))`
  on the cp integration the package already uses.

H₂ and CO were added for synthesis-gas chemistry in a separate extract,
`data/source-extracts/components-reacting.provisional.json`. It is produced
by `validation/prepare-source-data.ps1 -Set reacting` from the same pinned
CoolProp and Cantera sources and hashes. The script still reproduces the base
extract byte for byte (apart from line endings).

The base extract is unchanged, so every fixture that hashes it stays valid. A
package that uses an extension component reports the data version
`2026-11-07.1+reacting-2026-11-23.1`. All other packages keep their
provenance.

### Energy balance

Stream enthalpies are zero for each pure ideal gas at 298.15 K and 1 bar, so
reactors add the standard formation enthalpy of their generation:

    n_out h_out − n_in h_in + Σ_i g_i ΔHf°_i = Q

Adiabatic and duty specifications of the equilibrium, Gibbs and CSTR reactors
find the outlet temperature with a bracket that starts at the inlet
temperature and expands in doubling steps (10, 20, 40 K …), followed by Brent's
method. The energy balance is then closed exactly with a PH flash at the
converged composition. If the solution lies outside the package interval, the
message says whether the outlet would be too hot or too cold. The plug-flow
and batch reactors carry the formation-basis enthalpy along the integration
instead.

### Balances

The unit balance subtracts the generation from the component residuals and
adds `Σ g ΔHf°` to the energy residual. Recycle closure re-evaluates the same
terms.

Every reactor except the yield reactor enforces element conservation at
1e-8 relative per element. The mass residual is reported, because the pinned
CoolProp molar masses are not atom-consistent beyond about 1e-6 relative. The
yield reactor enforces mass and warns when elements do not balance.

Equilibrium reactors start from a trace floor of 1e-14 of the feed on every
species, which keeps the minimization interior. Species that can neither form
nor react leave at that trace level, which is far inside the 1e-8 element
budget.

### Specification checks

Before any property calculation, the engine checks:
- missing values, duplicate components, zero coefficients, reactions without a
  reactant or product, and a conversion key that is not a reactant;
- order components and the catalyst density whenever a rate is per catalyst
  mass;
- that every named component exists in the package;
- that every reaction conserves every element;
- that equilibrium reactions are linearly independent.

## Conversion and yield reactors

**Conversion reactor.**
- Reactions are applied in order. A conversion refers to the amount of the key
  reactant that enters that step (the HYSYS rank convention).
- A reaction that would consume more of a component than is present fails with
  the reaction number and the component.

**Yield reactor.**
- The non-inert feed mass is distributed over the yields, and inerts pass
  through.
- Mass closes by construction. When elements differ by more than 1e-6
  relative, the result carries a per-element warning, as in RYield.

### Preliminary continuous yield reactor volume

In the yield reactor's **Specifications**, enable **FEL sizing → Continuous volume**.
Supply an independent, positive residence time in seconds, interpreted as space
time based on actual feed at the reactor inlet including inerts. Yield
specifications alone provide no reaction rate or design time. The screen uses
\(V_{\mathrm{work}}=\dot V_{\mathrm{in}}\tau\), the space-time definition
rearranged for volume. [Glavič, 2022, section 3.2 and Table 2](https://doi.org/10.3390/standards2010004).

The inlet flow (m³/s) is the solved inlet molar flow multiplied by the single
phase's molar volume at inlet temperature and absolute pressure. For vapor
and supercritical feeds this volume comes from the solved package state. Liquid
feeds use the package's engineering liquid density. The optional liquid fill
fraction is working volume divided by gross internal vessel volume, with
\(0<f\le1\). When supplied, \(V_{\mathrm{gross}}=V_{\mathrm{work}}/f\).
For example, enter 75% in percent display or 0.75 in fractional display.
Both volumes are in m³. Leaving the fraction blank gives the working volume
only. Project JSON stores the inputs under the yield reactor's
`spec.sizing` as `residence_time_s` and optional `fill_fraction`. The
normal project solve stores the estimate or sizing diagnostic under
`results.units.<id>.yield_reactor_sizing`.

The screen assumes a steady continuous process and requires matching single-phase
labels at the inlet and outlet. It applies the supplied time to the inlet volume rate
without modeling changes in volumetric flow through the reactor. The estimate
does not establish residence-time distribution, internal phase behavior,
kinetic sufficiency, mixing, heat-transfer area, geometry, or mechanical
design. Flow, time, and the calculated volumes must be finite and positive.
Missing or unsupported volume data, multiphase streams, mismatched phase labels, and
out-of-domain volume properties return a sizing diagnostic. The result flags
an unassessed property domain. Sizing runs on the final solved streams and
has no effect on yields, duties, or balances.

## Equilibrium and Gibbs reactors

Both reactors minimize the Gibbs energy of one fluid phase,

    G/RT = Σ n_i (μ°_i/RT + ln(p/p°) + ln x_i + ln φ_i),

subject to linear invariants `B n = B n0`:

| Reactor | Invariants `B` | Standard potentials `μ°` |
|---|---|---|
| Gibbs | One row per element over the non-inert components, plus one unit row per inert | `g°_i(T)` from the data |
| Equilibrium | The null space of the stoichiometry of the listed reactions | The least-norm vector that reproduces every `ln K_j`: `μ°/RT = −ν (νᵀν)⁻¹ ln K` |

`ln K` comes from Gibbs energies (`−Σ ν g°/RT`) or from the user correlation.
Conditions are on the fugacity basis, with the ideal gas at 1 bar as the
standard state.

The minimizer works on the element potentials and ln N. It uses Newton's
method with row equilibration and backtracking and converges the scaled
constraint residuals to 1e-13. The outer loop updates the fugacity
coefficients by successive substitution until they change by less than 1e-11.

Options:
- **Fugacity basis:** *Package* uses the fugacity coefficients of the selected
  PR/PR-BM model for the reacting fluid, from a single homogeneous phase on the
  minimum-Gibbs root. *Ideal gas* uses partial pressures.
- **Temperature approach:** equilibrium is evaluated at the outlet
  temperature plus the approach, as in Aspen. The outlet state stays at the
  outlet temperature.
- **Inerts (Gibbs):** excluded components pass through unchanged.

The equilibrium reactor reports one extent per reaction. The Gibbs reactor
reports none.

After solving, the [Gibbs reactor working-volume screen](gibbs-reactor-sizing.md)
uses an independently supplied residence time and a named inlet volume basis.

Limits:
- Only one fluid phase reacts. When the outlet flash splits into vapor and
  liquid, the result carries a warning that equilibrium was computed for a
  single phase. Multiphase chemical equilibrium is not included.
- Equilibrium reactions must be independent; redundant ones are rejected with a
  message.

### Equilibrium reactor FEL working volume

After solving the project, select the equilibrium reactor and open **Results →
FEL working-volume estimate**. Choose **Outlet vapor** or **Outlet engineering
liquid**, enter a nominal residence time in seconds, and enter a nonnegative
working-volume margin as a fraction (0 for no margin). The entries stay in the
editor session. For programmatic use, call
`flowsheet_project::size_equilibrium_reactor` with the current project
fingerprints and the result of `solve_project` or a current saved result.

The estimate takes the steady outlet as representative of a well-mixed fluid
inventory. It multiplies actual outlet volumetric flow `Q` in m³/s by the
user-supplied residence time `τ` to obtain nominal working volume `Qτ` in m³,
then multiplies that by `1 + margin`. The residence-time relation follows
Danckwerts' constant-throughput, completely mixed vessel framework. Here
`τ = V/Q` is a nominal design basis at the outlet state, so it remains a
screening assumption if flow or density varies inside the vessel.
[P. V. Danckwerts, *Continuous flow systems. Distribution of residence times*,
Chemical Engineering Science 2 (1953), 1–13.](https://doi.org/10.1016/0009-2509(53)80001-1)

The vapor basis uses total outlet mass flow divided by the solved package
vapor density. The liquid basis uses the package's existing engineering liquid
volumetric flow and its engineering density provenance. Both are evaluated at
actual outlet temperature and absolute pressure, including when the reactor
uses a separate temperature approach or ideal-gas fugacity for the chemistry.
The screen requires a connected, current outlet with positive flow and a
single phase matching the chosen basis. Multiphase and supercritical results,
extrapolated states, and missing densities are outside its scope. The estimate
reports unassessed model validity and any outlet warnings.

The equilibrium solve supplies composition and duty. The user must establish
residence time separately from kinetics, experiments, or design experience.
The screen estimates fluid working volume only. Internals, headspace,
disengagement, geometry, mixing, heat transfer, mechanical design and
verification of conversion at the selected residence time require separate
design work.

## Kinetic reactors

### Rate expressions

Each kinetic reaction has:
- stoichiometric coefficients;
- a reacting phase (vapor or liquid; a single supercritical phase counts as
  either);
- a concentration basis;
- a rate basis;
- a rate law.

The options follow Aspen Plus and DWSIM.

| Option | Choices |
|---|---|
| Concentration basis | Molar concentration (mol/m³), mass concentration (kg/m³), mole fraction, mass fraction, partial pressure `x p` (Pa), fugacity `x φ p` (Pa), each in the reacting phase |
| Rate basis | Per m³ of reacting phase (mol/(m³ s)), or per kg of catalyst (mol/(kg s)) with a catalyst bulk density (kg catalyst per m³ reactor) |
| Rate law | **Power law** `r = k_f Π q^a − k_r Π q^b` (reverse optional), or **LHHW** `r = k (K₁ Π q^a − K₂ Π q^b) / (Σ_i K_i Π q^c)^m` |
| Rate constants | Arrhenius `k = k0 (T/T_ref)^n exp(−E/R (1/T − 1/T_ref))`, or `k0 T^n exp(−E/RT)` without a reference temperature; LHHW constants `exp(a + b/T + c ln T + d T)` |

Rates are evaluated on a TP equilibrium state (isothermal) or a PH state
(adiabatic or coolant) of the local contents.

Phase volume uses no slip: a volume-based rate is multiplied by the reacting
phase's share of the contents' volume, computed from the phase molar volumes.
A reaction whose phase is absent has zero rate. A zero concentration with a
positive order gives zero rate; with a negative order it is an error.

Units of k0 follow from the basis, the orders and the rate basis; they are
entered in SI and are the user's responsibility.

### CSTR

The CSTR solves `ξ_j = V R_j(T, p_out, x_out)` for the reaction extents by
damped Newton iteration with a finite-difference Jacobian, keeping all flows
nonnegative. It starts from no reaction. If the direct solve fails, it
continues in volume from zero over 20 steps, which follows the low-conversion
branch deterministically.

Adiabatic and duty specifications use the temperature bracket described
above. If several steady states exist (adiabatic exothermic CSTR), the one
nearest the inlet temperature is found. Other branches are not searched.

### Plug-flow reactor

The plug-flow reactor integrates component flows, extents and the
formation-basis enthalpy flow along the length:
- `dn/dz = A Σ ν R`;
- `dH/dz = U π D (T_c − T)` for a coolant, 0 when adiabatic;
- the temperature is fixed when isothermal.

The pressure falls linearly with the specified drop. Integration uses adaptive
Dormand–Prince 5(4) at relative tolerance 1e-9 with at most 20 000 accepted
steps.

The explicit integrator does not handle stiff problems: very fast kinetics, or
a very large wall coefficient relative to the heat-capacity flow. Such cases
end with a "more than 20000 steps" or "step underflow" message rather than a
result. An implicit integrator is a follow-up.

### Batch reactor

The batch reactor runs at constant pressure (the inlet pressure) and integrates
the contents of one mole charged over the reaction time. The reacting volume is
`N v(T, p, x)` from the package.

In the steady-state flowsheet, the outlet is the time-averaged product. The
outlet molar flow is the inlet flow times the final amount per mole charged.
Cycle and turnaround time enter only the optional vessel sizing screen.

The isothermal duty includes bringing the charge to temperature. Constant
volume operation would need a TV flash and is not included.

#### Preliminary vessel sizing (FEL-1/FEL-2)

Use the solved average inlet molar flow across the vessel train, an explicitly
specified repeat time for each vessel, and the number of identical vessels
sharing the flow equally. Each vessel handles one identical charge per cycle.
The repeat time must cover the reaction time plus the applicable charging,
heating or cooling, discharge, cleaning and other turnaround time. The screen
assumes steady cyclic operation with that schedule. The cycle-throughput
relation follows the material accounting in equation 2 of the authors' batch
throughput study. [Koulouris, Siletti and Petrides, ESCAPE 14](https://skoge.folk.ntnu.no/prost/proceedings/escape14/papers/mpop007.pdf)

```text
charge per vessel [mol] = average inlet [mol/s] × cycle time [s] / vessel count
peak occupied volume per vessel [m³] = charge per vessel × peak specific volume [m³/mol charged]
minimum internal volume per vessel [m³] = peak occupied volume per vessel / fill fraction
```

Set a maximum occupied fraction strictly between zero and one. The volume
allowance implicit in this fraction is up to the designer. Two volume bases
are available:

- **Specified peak.** Supply the highest expected occupied charge volume over
  the cycle per mole of initial charge, from the process design basis. If the
  basis gives a peak volume in m³ at a reference charge, divide it by that
  charge in mol. This assumes the peak volume scales with the charge for the
  same composition and operating procedure. Use the volume that the charge
  occupies below the headspace, including any governing expansion during
  charging, heating, reaction, or other cycle operations. This basis requires
  no density calculation.
- **Sampled liquid trajectory.** Use the volume at the inlet charge and at
  every accepted reaction integration point, including the initial and final
  reaction states. The estimate uses the package's qualified engineering
  liquid density, independent of the kinetic liquid-volume setting. Each
  sample uses the total moles remaining per initial mole so the occupied
  volume can change even at constant molar volume. The domain is a single
  liquid at each sampled state with no phase-state extrapolation and a
  density within its declared domain. Missing package density yields an
  unavailable result. The sampled maximum can miss a peak between points or
  during unmodeled turnaround and heat-up steps.

The result is a per-vessel capacity screen. Scheduling, continuous-time peak
search, vapor/pressure inventory, reactive relief, foaming, agitation, heat
transfer area, internals displacement, mechanical design and equipment
selection require separate engineering bases.

Set the optional `sizing` object on the batch specification in the project
JSON or populate `UnitSpec::Batch::sizing` through the core API. For example:

```json
{
  "cycle_time_s": 7200.0,
  "parallel_vessels": 2,
  "fill_fraction": 0.75,
  "volume_basis": {
    "type": "specified_peak",
    "peak_m3_per_mol_charged": 0.0001
  }
}
```

For the trajectory option use `{"type": "sampled_liquid_trajectory"}` as the
volume basis. The normal project solve reports `results.units[id].batch_sizing`
with the SI estimate and peak source, or a status explaining the incomplete,
invalid, unavailable or out-of-domain basis. Projects without `sizing` omit
the result. The screen evaluates after the reaction calculation and leaves
stream conditions, duty and balances as calculated by the reactor.

## Supported domain and limits

- **Temperature.** The PR/PR-BM package covers 200–600 K (0.01 Pa to 100 MPa),
  and every reactor outlet, every temperature at which an equilibrium is
  evaluated (including the approach) and every integration state must lie in
  it. Many adiabatic exothermic reactions leave it, and so does steam reforming
  at its usual temperatures. These fail visibly.
- **Components.** The embedded set is methane, ethane, propane, nitrogen,
  carbon dioxide, oxygen, water, methanol, hydrogen and carbon monoxide.
- **Hydrogen.** PR with zero kij is a known weak representation of hydrogen's
  volumetric behavior. There is no component-specific accuracy fixture for H₂
  or CO; they use the same verified cubic implementation as the other
  components.
- **Formation data.** Ideal-gas NASA7 formation properties agree with tabulated
  CODATA/JANAF/ATcT values within 0.6 kJ/mol. This is source agreement, not
  experimental qualification.
- **Not included.**
  - Multiphase chemical equilibrium.
  - Liquid activity bases (γ x) for kinetics.
  - Constant-volume batch.
  - Implicit (stiff) integration.
  - Ergun pressure drop.
  - Profiles in the result.
  - Energy ports.
  - Multiple steady-state search.
  - Selectivity specifications.

## Verification

| Fixture | Generator | Covers | Budgets |
|---|---|---|---|
| `validation/fixtures/reactions-v1.json` | `generate-reaction-references.py` | Conversion and yield cases; 8 formation enthalpies | Flows 1e-12 relative; duties 1e-9 relative |
| `validation/fixtures/reactors-v1.json` | `generate-reactor-references.py` | Equilibrium, Gibbs and kinetic cases; standard Gibbs energies of 7 components | Flows 1e-8; duties 1e-7; Gibbs energies 1e-6 J/mol |

Neither generator calls Rust, and CI regenerates both fixtures and compares
them with the committed copies.

`reactors-v1.json` has three equilibrium cases, all on the ideal-gas fugacity
basis and checked against Cantera `equilibrate("TP")` at rtol 1e-14 over the
same species:
- a Gibbs reactor with shift and methanation at 560 K;
- the water-gas shift with a 20 K approach;
- methanol synthesis with a correlation K, solved by SciPy `brentq`.

It also has three kinetic cases:
- a CSTR with a reversible power law on partial pressures (`brentq`);
- a catalytic plug-flow reactor with a power-law shift on mole fractions and
  LHHW methanation on partial pressures, with pressure drop (`solve_ivp`
  DOP853 at rtol 1e-13);
- a constant-pressure batch reactor on molar concentration, with the reacting
  volume from a separate Python PR implementation whose exact critical
  constants are derived independently.

The Rust tests remove the PR residual enthalpy of the solved inlet and outlet
and compare the remaining ideal-gas duty.

Further tests in `crates/flowsheet-core/tests/reactor_models.rs`:
- the equilibrium condition `Σν ln f = ln K` with package fugacities, and a
  measurable nonideal shift at 19 bar;
- duty round trips and adiabatic closure for the equilibrium, Gibbs and CSTR
  reactors;
- plug-flow thermal modes: U = 0 equals adiabatic, and a hot coolant heats the
  gas and increases conversion;
- dependent reactions, a missing catalyst density, unknown order components,
  and the required inputs of each default.

`crates/flowsheet-project/tests/reactors.rs` round-trips every option of every
reactor through format 5 and stores the extents of a solved CSTR. Its format 4
migration test compares the calculated results exactly.

## Project format

Format 5 adds a project reaction library with named definitions, named sets,
and stable identifiers for both. Conversion, equilibrium and kinetic sets hold
an ordered list of reaction IDs. A reaction can be used in several sets of the
same type. Conversion, equilibrium, CSTR, plug-flow and batch reactors store
a set ID. Conversion reactors store their own extent and key reactant by
reaction ID, so vessels using the same set can have different conversions.
Equilibrium reactors keep the fugacity basis and temperature approach.
Kinetic reactors keep the liquid-volume basis and the catalyst bulk density
required by rates expressed per catalyst mass.
Yield and Gibbs reactors retain their mass yields and inert-component inputs
as applicable. Results may also store the names used at the time of the solve.

Readers migrate format 4 inline definitions to one set per reactor, named
after the reactor tag. Reactions are named `<tag> reaction k` in their original
order. Format 4 added all seven reactor kinds and the optional
`results.units.<id>.reaction` record. Versions 1–3 are read unchanged and
reject A17 unit kinds.

## Interface

The palette lists all seven reactors with traced ISO 10628 symbols.
ISO 10628-2 has no general reactor symbol, so vessels stand in, with
attribution retained:

| Reactor | Symbol |
|---|---|
| Conversion | Fixed-bed column `s1-x8015` |
| Yield | Fluidized-bed column `s1-x8014` |
| Equilibrium | Jacketed vessel `s1-x2069` |
| Gibbs | Spherical vessel `s1-2063` |
| CSTR | Jacketed vessel with agitator `s1-x8006` |
| Plug flow | Jacketed pipeline `s6-x409` |
| Batch | Vessel with heating/cooling coil `s1-x8000` |

The CSTR and batch nozzles sit on the vessel wall inside the jacket or coil.

Every reactor has a **Reactions** section in its inspector. Use **Edit in
Properties → Reactions** to open the editor with the current set selected.
The same action is available in the reactor context menu and command search.
Set-consuming reactors show a set picker and links with each reaction’s
equation and status. Follow a link to edit that reaction. Conversion, extent
and catalyst bulk density are entered on the vessel. Yield and Gibbs reactors
explain how they define their products. Gibbs also links to **Edit components**.

**Properties → Reactions** edits the named sets and the existing per-component
chemistry fields, including equilibrium constants and the kinetic rate laws.
When deleting a reaction or set used by a reactor, the confirmation names the
affected vessels. Reaction and set edits are available through Undo.

Results show duty and one row per named reaction, with its extent and
standard heat at 298.15 K and 1 bar, both per mole of extent and as a heat
flow. Conversion and kinetic rows show the key reactant and the fraction
consumed by that reaction. The key is the specified component for a fractional
conversion or the first listed reactant for a fixed extent or kinetic reaction.
Conversion reactors divide by the amount entering the step. Kinetic reactors
divide by the amount entering the reactor and show a dash when the key is
absent from the feed. A reverse extent gives a negative conversion.

The component balance shows inlet, outlet and net generation in the selected
display units. The element balance residual is the greatest absolute
outlet-minus-inlet atom flow divided by the greater of the inlet and outlet
flows for that element. Round-off appears as a bound. Copy reactor results
exports both tables as tab-separated text with the result status.
