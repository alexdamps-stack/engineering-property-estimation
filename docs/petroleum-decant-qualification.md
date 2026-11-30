# Petroleum fractionator free-water decant qualification (#190)

The existing cubic package can attempt TP/PH VLLE with a characterised cut.
`CubicPackage` passes its full composition and explicit interaction matrix
to the same multiphase flash as a database-only mixture. The published
[#224 verification](vlle-status.md) covers methane/propane/water and
database-only NRTL systems. The water–cut interaction in `petroleum-v1.json`
is a symmetric constant `kij = 0.5` approximation used for a hot stripping
case. It has no calibration for a cold drum's aqueous and hydrocarbon phases.
The current NRTL package has no pseudo-component capability.

## Cold drum prerequisite

The binary case uses water and a cut characterised from n-decane boiling point
and specific gravity, with PR at 101 325 Pa. Both liquids form from a
500 K vapor cooled to 298.15 K. In a second case the water loading is one tenth
of the calculated saturation mole fraction in the hydrocarbon liquid, and
the free-water phase disappears. The independent reference uses the same
specified cubic formulation to compare calculations, including phase amounts,
the two component balances, liquid compositions and cooling duty. The
regression in `flowsheet-project/tests/multiphase_separator.rs` uses the
standalone Decanter to check both products, energy closure, save/reload and
refusal to decant a vapor at the hot inlet temperature.

The locked Clapeyron environment supplies PR properties. The generator
solves the two-liquid material and fugacity balances to 256-bit precision
and scans binary compositions for negative tangent-plane distances.
The reference cooling duties are 103.294 kJ/mol with free water and
108.893 kJ/mol with the lean feed. Regenerate a candidate with Julia 1.11.7.

```sh
julia --project=validation/julia validation/julia/generate_petroleum_decant.jl --output petroleum-decant-candidate.json
```

The physical check compares the binary approximation to the measurements
compiled by Haulait-Pirson and Hefter. At about 298 K the compilation gives
tentative aqueous decane mole fraction `1.9e-9` and an order-of-magnitude
water-in-decane estimate `6e-4`. The PR case gives `2.0e-39` aqueous decane
and `3.55e-4` water in the organic liquid. Even allowing for the uncertainty
in the low-concentration measurements and the use of a characterised cut,
this calculation supplies no quantitative basis for hydrocarbon carry-under.
The comparison distinguishes numerical closure from model accuracy.
[IUPAC–NIST binary solubility evaluation](https://srdata.nist.gov/solubility/sol_detail.aspx?sysID=38_238)

## Remaining work

Qualify a candidate water–hydrocarbon property method on measured mutual
solubility in both directions and on three-phase onset for a defined mixture
over its intended condenser temperature and pressure range. Add independent
checks of phase enthalpy and duty, and define which pseudo cuts the parameter
set may represent. A published starting point is the Søreide–Whitson PR
modification, which has a separate water attraction term and distinct binary
interactions for aqueous and nonaqueous phases. It requires its own package
qualification before use on petroleum cuts.
[Søreide and Whitson, Fluid Phase Equilibria 77](https://doi.org/10.1016/0378-3812(92)85105-H)

The smallest subsequent column case is a specified-temperature total
condenser with an organic reflux and a separate free-water product. Stage 1
of the ordinary MESH column has one liquid. A decanter must couple the
incoming top-tray vapor, the outlet liquid phase amounts and the organic
reflux to the column's material and energy equations. The existing
three-phase distillation column has a two-liquid condenser and solves the
reflux coupling, with its own phase constraints and a different port and
specification set. A downstream Decanter can split a cooled vapor stream on
its own, but that arrangement does not solve reflux inside the fractionator.
Vapor coexistence in the drum would require a further set of equations and
reference cases. The fractionator has no free-water port or decant setting
pending the qualification and coupled-column regression.
