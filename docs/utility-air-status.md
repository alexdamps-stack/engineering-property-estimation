# Utility air properties

## Standard dry air (#344)

`property_packages::utility_air::DryAirPackage::tp` accepts typed Kelvin
temperature and absolute pascal pressure. It returns density in kg/m³,
enthalpy in J/kg and isobaric heat capacity in J/(kg·K), with versioned model,
data, validity and caloric-reference metadata. The fixed dry-air composition
is 0.7812 N₂, 0.2096 O₂ and 0.0092 Ar by mole. The fixed molar mass is
0.0289586 kg/mol. Enthalpy uses the integration constants of Lemmon Eq. (24)
on the paper's ideal-crystal reference. Dry-air heat transfer into the utility
is the dry-air mass flow times outlet minus inlet specific enthalpy.

The declared envelope is 250–500 K and 101.325–1000 kPa absolute, a single
gas branch above the air maxcondentherm. Out-of-range inputs return
`OutsideValidityDomain`. The paper's larger EOS envelope would require
additional qualification. Typed utility calls are independent of the
process package and of the energy stream's planning label.

Eleven points from Lemmon Table A2 cover 101.325, 500 and 1000 kPa and the
temperature endpoints. The offline fixture compares the implementation to
published outputs of the same equation. It also supplies an independent
enthalpy difference for sensible heating, alongside the numerical check
that integrated cp matches Δh. The publication's experimental accuracy
discussion applies to the source EOS. These tests establish implementation
agreement, with no new experimental dataset. See the [source register](../data/source-extracts/utility-air.md)
and [fixture](../validation/fixtures/utility-dry-air-v1.json).

Dry-air viscosity and conductivity need a Lemmon–Jacobsen transport
implementation and independent test points. PS, PH, cryogenic phase changes
and equipment rating have no entry points in this utility package.
