# Relief valve ideal-nozzle estimate (#184)

Select **Choked ideal gas** in the Relief valve's **Sizing basis**. Connect one
material inlet carrying the prescribed positive relief load and its stagnation
temperature and absolute pressure. Specify absolute receiver back pressure
and a constant ideal-gas `γ = cp/cv` in `(1, 5/3]`. The unit has one material
outlet and no energy ports. The **Drawing only** basis is the default for new
units and for format-4 projects with an empty relief valve specification.
Those drawings require a sizing basis before they can be solved. The relief
valve uses the existing ISO asset `s6-x2124-safety-valve-spring-loaded-globe-type`
with its existing attribution. The separate Valve unit retains its isenthalpic
throttling model and pressure specifications.

## Calculation and applicability

The flow model assumes a steady, adiabatic, lossless, converging nozzle with a
dry, single-phase, calorically perfect gas. Inlet bulk velocity is assumed
negligible, so the inlet stream supplies stagnation conditions. The user must
establish the relief load, inlet stagnation conditions and applicability of
the ideal-gas and constant-`γ` approximation before using this mode.
The upper limit on `γ` is the ideal monatomic gas value. [NIST acoustic thermometry](https://tsapps.nist.gov/publication/get_pdf.cfm?pub_id=936070)

For inlet stagnation pressure `p₀`, temperature `T₀` and specific gas constant
`R = Rᵤ / M`, the sonic state is

```text
T* = T₀ · 2/(γ + 1)
p* = p₀ · [2/(γ + 1)]^(γ/(γ − 1))
G* = ρ* a* = p* · √[γ/(R T*)]
A* = ṁ / G*
```

`M` is the inlet composition's molar mass in kg/mol and `ṁ` is the prescribed
load in kg/s. The result shows `A*` in m² and the ideal choking limit `p*` as an
absolute pressure. The case requires `0 < p_back ≤ p*`. The area is independent
of `p_back` within that ideal choked regime. The equations follow the
isentropic pressure and temperature ratios at Mach 1 and continuity at the
nozzle throat. [NASA Glenn isentropic flow equations](https://www.grc.nasa.gov/www/BGH/isentrop.html),
[NASA Glenn choked mass flow](https://www1.grc.nasa.gov/beginners-guide-to-aeronautics/mass-flow-rate-equations/)

The project package supplies the inlet state, checks equilibrium at `(T*, p*)`,
and flashes the bulk discharge at `p_back` and inlet molar enthalpy. Nozzle
kinetic energy is assumed dissipated in the bulk receiver. The bulk outlet
carries the inlet molar flow, composition and enthalpy with no external heat
or shaft work. The engine checks component and energy balances. The inlet, ideal
throat and bulk discharge must each be a single vapor phase. The unit rejects
reported extrapolation and screens each state for `|Z − 1| ≤ 0.02`. This is a
density-departure screen chosen for this mode. It provides no error bound or
qualification of the entire expansion path, package or caloric approximation.

The result is an engineering estimate for an ideal nozzle. Actual relief
device sizing and selection require the applicable sizing method, a qualified
relief scenario, and device-specific data such as certified capacity or
discharge coefficients. This mode supplies no API or ASME sizing, orifice
letter, valve capacity, back-pressure or rupture-disk correction, or valve
opening, set pressure, lift or blowdown model. Subcritical gas flow, real-gas
sizing, liquid, flashing and two-phase relief, steam sizing, and transient or
network relief-load determination are outside this basis. [API 520 Part I](https://www.api.org/products-and-services/standards/important-standards-announcements/520parti),
[National Board pressure relief device certification](https://www.nationalboard.org/index.aspx?ID=64&pageID=8)

## Independent verification

`ideal_choked_nitrogen` uses 100 mol/s of pure nitrogen on a mole basis, with
300 kPa absolute and 300 K at the inlet, 101.325 kPa absolute in the receiver,
and prescribed `γ = 1.4`. The adopted molar mass `0.02801348 kg/mol` matches
the repository's base component extract (version `2026-11-07.1`, with upstream
attribution in that file). The area reference uses constant-`γ` ideal-gas
thermodynamics throughout. For the flowsheet's equilibrium and balance checks,
the test uses PR with the bundled nitrogen data and caloric reference, with no
binary pairs for the pure fluid. The ideal reference does not consume those
PR calculations or enthalpy values. [Base component extract](../data/source-extracts/components.provisional.json)

Run `node validation/relief-valve/reference.mjs` to generate the committed
fixture using the closed-form NASA Glenn choked mass flux. Add `--check` to
compare the generated values to the committed fixture. The script also
checks the pressure, temperature and density ratios against NACA Report 1135,
printed page 21, Table II at Mach 1. Those ratios are dimensionless, apply to
a perfect gas with `γ = 1.4`, and are U.S. government reference data. The script
allows half a unit in the last displayed decimal of the table values.
[NACA Report 1135](https://ntrs.nasa.gov/citations/19930091059)

The project test compares `A* = 0.004069300079248836 m²` at relative tolerance
`1e-10` and `p* = 158484.53631515225 Pa` at absolute tolerance `1e-8 Pa`.
These tolerances allow numerical evaluation and package molar-mass roundoff
for the matched inputs. The test also covers balance closure, the choking
boundary, unsupported cases, the saved result, and legacy project loading.
This verifies implementation against the ideal-gas formulation. Experimental
validation and product capacity certification require separate evidence.
