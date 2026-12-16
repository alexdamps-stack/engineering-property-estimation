# EOS-CG-2021 CO₂–water root references

The [version 1 fixture](co2-water-roots-v1.json) verifies the homogeneous
CO₂-rich EOS used in the first CCS milestone. Its warm cases cover pure CO₂
and 0.001 mole fraction water at 323.1, 348.1 and 373.1 K and at 2, 8 and
20 MPa absolute. A 348.1 K, 8 MPa case exercises 10⁻⁸ mole fraction water.
Every pure CO₂ case includes the infinite-dilution water fugacity coefficient.

The separate cooler cases illustrate subcritical root selection at 293.15 K.
Pure CO₂ chooses the low-density exterior at 5 MPa and the high-density
exterior at 6 and 10 MPa. A wet 6 MPa case exercises the high-density exterior
with water present. An interior mathematical root has positive stiffness and
lower Gibbs energy than the selected exterior at 5 MPa. The comparison must
be restricted to physical exterior branches. The cooler cases qualify no
transport or product envelope.

The fixture uses the original CO₂–H₂O pair retained in EOS-CG-2021 and the
published Span–Wagner CO₂ and Wagner–Pruss H₂O records. It verifies
fixed-composition homogeneous roots. It provides no evidence of aqueous phase
appearance, composition stability, transport, or experimental accuracy.
[EOS-CG-2021 and supplement](https://doi.org/10.1007/s10765-023-03263-6) ·
[Original binary formulation](https://doi.org/10.1016/j.jct.2015.05.015) ·
[Embedded data provenance](../../data/EOS-CG-2021-NOTICE.md)

## Reproduce

From the repository root with CPython 3.14.4, using only the standard library:

```sh
python3.14 -B validation/eos-cg/generate-co2-water-roots.py
python3.14 -B validation/eos-cg/generate-co2-water-roots.py --output /tmp/ccs-roots-candidate.json
```

The first command checks byte-for-byte reproduction. The second exclusively
creates a new candidate for review. The generator verifies the pinned input
hash and pair orientation, then evaluates the published scalar Helmholtz
potential from those coefficients. It scouts pressure crossings and spinodals
on two binary64 grids and refines brackets in 60-digit Decimal. A second
Decimal derivative step verifies root location and all compared state
quantities. It also checks pressure closure, the residual chemical potential
sum, the Gibbs identity, branch counts and cooler selections. It uses no
engine results or engine calls.

Absolute enthalpy and entropy follow the native embedded pure-fluid offsets,
including the CO₂ IIR offset, with the published pure source gas constants
applied to the ideal-gas temperature/reference terms. The unit ideal
log-density and ideal mixing terms use the mixture gas constant. Residual
enthalpy subtracts the matching ideal gas at the same temperature and
composition. Both caloric references and the gas constant are recorded in
the fixture.

## Read the fixture

- `schema` identifies this revision. `component_order` is CO₂ then H₂O.
  `provenance` records source publications, the exact source extract and
  generator hashes, coefficient inventory revision and Python version.
- `warm_homogeneous_cases` and `cooler_diagnostic_cases` contain inputs,
  spinodal densities and pressure roots in ascending density order. Index
  `selected_exterior_root_index` is zero-based into the case's `roots`.
- `roots[].branch` identifies a single exterior, low- or high-density
  exterior, mechanically unstable crossing, or nonphysical interior crossing.
  Pressure, density, stiffness and residual Helmholtz energy are present on
  every root. Fugacity coefficients in log form, enthalpy, residual enthalpy,
  entropy and Gibbs energy are present on positive-stiffness roots so the
  cooler cases can expose invalid unconstrained Gibbs rankings.
- `comparison_budgets` defines per-quantity comparison tolerances. Apply the
  stated absolute-plus-relative rule to each scalar, including each component
  of `ln_phi`. Branch labels and selected root indices are discrete.

The density search is bounded and finite. The test grid checks representative
branch topology. Establishing phase stability or qualifying the whole
requested temperature and pressure range needs separate evidence.

The Rust entry point is `thermo_solvers::eos_cg_roots::eos_cg_co2_rich_root`.
It brackets pressure on the exterior branches of the fixed-composition
isotherm and ranks the admissible roots by Gibbs energy when requested. Its
public inputs cover 323.1–373.1 K, 2–20 MPa absolute and up to 0.001 mole
fraction water. The Rust tests also exercise the colder diagnostic cases
through the internal root selector.

```sh
cargo test -p thermo-solvers --locked --lib eos_cg_roots
```

## Binary knockout reference

`knockout-reference-v1.json` contains independent formulation-matched tie
lines for the Jensen drums, two corners, and the temperatures and pressures
of the dew and aqueous uptake observations. The generator reuses the scalar
Helmholtz potential above, perturbs extensive moles for vapor fugacity and
computes liquid calorics from the independent IAPWS Gibbs and Henry
expressions. It also checks sampled pressure-root counts and gas Gibbs
curvature, and records the input hashes and numerical agreement budgets.
The experimental rows remain separate from the formulation-matched values.
[Package status and measured comparison](../../docs/eos-cg-water-status.md)

```sh
python3.14 -B validation/eos-cg/generate-knockout-reference.py
python3.14 -B validation/eos-cg/generate-knockout-reference.py /tmp/knockout-candidate.json
cargo test --locked -p property-packages -p flowsheet-project --test eos_cg_knockout -- --nocapture
```

The [fresh-water storage screen](storage-screen.md) compares a separate
high-pressure candidate with paired phase compositions and finite-feed
calorimetry. Its wet homogeneous roots have a native implementation check.
