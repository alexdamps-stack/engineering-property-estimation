# Aqueous eNRTL model slice for #284

The [mixed-solvent Akula formulation](mixed-enrtl-status.md) has its own
equations, parameter records and numerical evidence.

The native Rust evaluator covers homogeneous liquid water with one completely
dissociated 1:1 electrolyte, NaCl, at 298.15 K and 101325 Pa. The nominal ambient
pressure is a project domain choice for the pressure-independent isothermal fit.
Salt molality ranges from the pure-water limit through 6 mol per kg of water.
The upper bound is the published regression limit. The calculation assumes the
liquid phase exists. Phase stability, precipitation, water self-ionization,
speciation, and reactive TP and PH are outside this model slice.

The formulation is the binary aqueous specialization of Chen and Evans (1986),
with the NaCl osmotic-coefficient fit in Table 1, p. 449. The directed local
parameters, PDH constants, and source locators are pinned with dataset version
`1.0.0`. The fitted quantities were osmotic coefficients. Ionic activity
agreement should be assessed independently of the water-property regression.
[Chen and Evans (1986)](https://doi.org/10.1002/aic.690320311) ·
[Parameter record](../data/source-extracts/enrtl-chen-evans-nacl-v1.md)

## Composition and standard states

Use the true mole fractions of H₂O, Na⁺, and Cl⁻, normalized over all three.
One mole of apparent NaCl contributes one mole of each ion. Water activity is
`a_w = x_w gamma_w` on the pure-liquid water standard state at the system
temperature and pressure. Ions use the unsymmetric mole-fraction convention
`a_i^x = x_i gamma_i^x`, with `gamma_i^x -> 1` at infinite dilution in pure
water. The excess Gibbs energy has these same standard states and is expressed
per mole of true species.

For comparison with molal data, `gamma_i^m = x_w gamma_i^x` since
`x_i = m_i M_w x_w`, where `M_w` is the molar mass of water in kg/mol.
The dimensionless molal activity uses `m_i / (1 mol/kg)` with `gamma_i^m`.
The mean coefficient is the geometric mean of the two ion coefficients on
the requested scale. The individual ion coefficients are equal by symmetry in
this formulation. The measurable salt quantity and the derivative on the
electroneutral manifold determine their mean.

## Excess potential and temperature derivatives

Write `s = x_Na+ + x_Cl-` and `I_x = s/2`. For `f = g^E/(RT)`, the
long-range Pitzer–Debye–Hückel contribution in Chen and Evans (1986) is

```text
f_PDH = -4 A_phi(T) I_x ln(1 + rho sqrt(I_x)) / (rho sqrt(M_w)).
```

`A_phi(T)` is the molal osmotic Debye–Hückel slope for pure water from
Chen et al. (1982), Eq. 29. The closest-approach parameter `rho` multiplies
`sqrt(I_x)` on the mole-fraction scale. Pure water is both solvent and ionic
reference medium, so this aqueous formulation uses PDH and local composition.
[Chen et al. (1982)](https://doi.org/10.1002/aic.690280410)

The local term uses unlike-ion and water neighbors around ions, and local
electroneutrality around water. Let `G_ij = exp(-alpha tau_ij)` with
`w = water` and `e = electrolyte`. Applying the infinite-dilution reference
shift and collecting powers of `s` gives the binary expression used in Rust.

```text
f_local = -tau_ew G_ew^2 s^2 / (1 + (G_ew - 1) s)
          -tau_we s^2 / (2 G_we + (1 - 2 G_we) s).
```

With `f = f_PDH + f_local`, differentiation of the extensive potential gives
`ln gamma_w = f - s df/ds` and `ln gamma_±^x = f + (1 - s) df/ds`.
The latter is half the derivative with respect to the addition of a salt pair.
Using the referenced form of `f_local` retains its quadratic dilution limit.

At fixed true composition, the model supplies both temperature derivatives of
`f_PDH` at 298.15 K from the published `A_phi(T)` correlation. The
corresponding PDH portions of excess enthalpy and heat capacity are
`-RT² f_PDH'` and `-R (2T f_PDH' + T² f_PDH'')` respectively. The NaCl row
supplies local interaction energies only at 298.15 K. A saline request for
full derivatives returns `MissingParameter`, as both full excess caloric
properties depend on the missing local temperature coefficients. Pure water
has identically zero excess derivatives.

## Integration boundary

`thermo_models::EnrtlModel::for_species` binds ordered true species IDs,
`aqueous:water`, `aqueous:sodium-ion`, and `aqueous:chloride`.
`EnrtlModel::sodium_chloride` selects that canonical order.
`evaluate(Temperature, Pressure, &[f64])` takes the true mole fractions
and returns `EnrtlState` arrays in the bound order. `ln_activities` uses
`None` for zero activity and keeps the limiting activity coefficient available.
The evaluator enforces electroneutrality to a relative tolerance of `1e-10`
on the ionic pool, then averages the two ion fractions within that tolerance.
Unavailable species interactions return `MissingParameter` at binding.
State-domain violations return `OutsideValidityDomain` at evaluation.
The evaluator exposes `ModelMetadata` and `DataMetadata` for adapter provenance.

The [apparent NaCl adapter](aqueous-speciation.md#fully-dissociated-nacl-with-enrtl)
detects NaCl in the catalog and evaluates its fixed true-species inventory.
It returns molal-scale ion activities and the same pure-liquid-reference water
activity. Reactive catalog trials include ions outside the binary domain.

A #283 adapter can map its ordered true species and requested activity scale
into this interface. The full common-ion, mixed-electrolyte and mixed-solvent
cases require the corresponding formulation and interaction data. In particular,
using an amine dataset requires matching the regression's definition of effective
composition, molecule/molecule, molecule/ion-pair and ion-pair/ion-pair terms,
and any solvent-mixture dielectric and Born treatment. Its neutral solute
standards must match the Henry reference, ionic standards and reaction constants.
A caloric amine extension also needs temperature-qualified interactions and a
common species and reaction enthalpy reference. The NaCl data only cover the
three-species aqueous system above. [Austgen et al. (1989)](https://doi.org/10.1021/ie00091a028)

## Verification

The model tests compare analytic binary activity expressions, the Debye–Hückel
dilution limit, and finite differences of the extensive excess Gibbs energy.
They check the Gibbs–Duhem relation, the PDH temperature derivatives and
enthalpy identity, and missing-data and domain errors. The solver regression
tests exercise the apparent-feed adapter against the independent NaCl
formulation and experimental series. [Reference qualification](../validation/electrolytes/README.md)

```sh
cargo fmt --all -- --check
cargo test -p thermo-models --test enrtl --locked
cargo test -p thermo-solvers --test aqueous_speciation --test aqueous_electrolyte_reference --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
julia --project=validation/julia validation/julia/check.jl
```

Use Julia 1.11.7 for the standard regression check of the existing Clapeyron
fixtures. The eNRTL benchmark uses a separate reference.
