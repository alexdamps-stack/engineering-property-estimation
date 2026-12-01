# Relief valve ideal-nozzle estimate (#184)

Select **Choked ideal gas** or **Subcritical ideal gas** in the Relief valve's
**Sizing basis**. Connect one material inlet carrying the prescribed positive
relief load and its stagnation temperature and absolute pressure. Enter the
receiver's static back pressure as an absolute pressure and specify a constant
ideal-gas `γ = cp/cv` in `(1, 5/3]`. The unit has one material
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

For **Subcritical ideal gas**, the case requires `p* < p_back < p₀`.
The converging nozzle's throat is also its exit. In subsonic flow the static
exit pressure equals the receiver pressure, and the ideal exit state and area
follow from the isentropic relations and continuity.
[NASA Glenn nozzle performance](https://www.grc.nasa.gov/www/k-12/airplane/nozzleh.html),
[NASA Glenn isentropic flow equations](https://www.grc.nasa.gov/www/k-12/airplane/isentrop.html)

```text
pₑ = p_back
Tₑ = T₀ · (pₑ/p₀)^[(γ − 1)/γ]
Maₑ = √{[2/(γ − 1)] · [(p₀/pₑ)^((γ − 1)/γ) − 1]}
Gₑ = pₑ · Maₑ · √[γ/(R Tₑ)]
Aₑ = ṁ / Gₑ
```

`Maₑ` is the exit Mach number and `Aₑ` is the subcritical throat area in m².
As `p_back` decreases toward `p*`, this area approaches the choked result.
Equality at `p*` belongs to **Choked ideal gas**. As `p_back` approaches
`p₀`, the ideal mass flux tends to zero and the required area grows without
bound for a fixed positive load. A back pressure at or above the inlet pressure
or outside the selected regime produces an out-of-range diagnostic on
**Absolute back pressure**.

The project package supplies the inlet state, checks equilibrium at the ideal
throat conditions for the selected basis, and flashes the bulk discharge at
`p_back` and inlet molar enthalpy. Nozzle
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
opening, set pressure, lift or blowdown model. Real-gas sizing, liquid,
flashing and two-phase relief, steam sizing, and transient or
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

`ideal_subcritical_nitrogen` uses the same inlet, with the back pressure
`235201.18526083315 Pa` derived independently from exit Mach `0.60`. The
reference calculates the mass flux from Mach and stagnation conditions with
NASA Glenn's mass-flow function. The solver starts from the specified
pressure and calculates the flux using the throat state. The reference checks
its pressure, temperature and area ratios against NACA Report 1135, printed
page 21, Table I at Mach 0.60. It also checks the sonic pressure, temperature
and density ratios in Table II at Mach 1. The checks allow half a unit in the
last displayed decimal of these perfect-gas table values at `γ = 1.4`.
[NASA Glenn mass-flow function](https://www.grc.nasa.gov/www/k-12/airplane/mflchk.html),
[NACA Report 1135, printed page 21](https://www.grc.nasa.gov/WWW/K-12/airplane/Images/naca1135.pdf#page=25)

Run `node validation/relief-valve/reference.mjs` to print the choked fixture,
or add `--subcritical` to print the subcritical fixture. Use `--check` to
compare both calculations to the committed fixtures.

The project tests compare the choked area `0.004069300079248836 m²` and the
subcritical area `0.0048351403446325655 m²` at relative tolerance `1e-10`.
Both test the sonic limit `158484.53631515225 Pa` at absolute tolerance
`1e-8 Pa`. These tolerances allow numerical evaluation and package molar-mass
roundoff for the matched inputs. The tests also cover the sonic boundary,
typed pressure and input diagnostics, balance closure, and v4 persistence.
Experimental validation and product capacity certification require separate
evidence.
