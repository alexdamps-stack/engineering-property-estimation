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

## Humid air (#345)

`property_packages::utility_air::HumidAirPackage::state` accepts typed
dry-bulb temperature in K, absolute pressure in Pa, and one `MoistureSpec`.
Use an RH fraction in [0,1], a humidity ratio in kg water/kg dry air, or a
liquid-water dew point in K. The state includes W, saturation W, RH, water
mole fraction, saturation enhancement, dew point, enthalpy in J/kg dry
air, volume in m³/kg dry air and gas density in kg/m³ of total gas volume.

The declared envelope is 278.15–323.15 K and 84.54–101.325 kPa absolute,
from zero moisture through liquid-water saturation. It covers the
ambient-temperature portion of the ASHRAE chart range where the
IAPWS G7-04 Henry correlation data include the dry-carrier constituents.
Supersaturated requests and dew-point inputs outside the envelope return
`OutsideValidityDomain`. An otherwise valid gas state with a lower dew
point returns `HumidAirDewPoint::BelowDomain`. Zero moisture returns
`HumidAirDewPoint::Dry`.

The gas model uses RP-1485 second and third molar-density virials. The
dry-carrier virials come from the Lemmon EOS and the water virials from
IAPWS-95. Reporting uses the ASHRAE dry-air molar mass of 0.028966 kg/mol
and IAPWS-95 water molar mass of 0.018015268 kg/mol. The pressure-virial
saturation calculation includes Henry solubility and the liquid Poynting
correction, evaluated as an IF97 Gibbs pressure difference. The virial
dry limit has h=0 at 273.15 K and 101.325 kPa. The vapor and drain liquid
share the IAPWS liquid triple-point internal-energy datum.

`HumidAirPackage::cool_at_constant_pressure` accepts inlet state inputs
and a prescribed outlet temperature. The result includes both gas states,
heat removed in J/kg dry air and an optional separate drain of pure water
at outlet T and p. The condensate has its own mass in kg water/kg dry air
and IF97 liquid enthalpy in J/kg water. In a cooling path through saturation,
W_out = W_sat and W_drain = W_in − W_out. The heat removed is
h_in − h_out − W_drain × h_drain. Dry-air flow is conserved. This balance
assumes a uniform outlet with liquid removed at the outlet temperature,
no entrainment and negligible dissolved-air mass in the drain.

The independent implementation comparisons use the [ASHRAE 2025
Handbook](https://handbook.ashrae.org/Handbooks/F25/SI/F25_Ch01/F25_Ch01_si.aspx)
Table 2 at six temperatures, inversion of four precise Table 2 saturation
ratios as dew points, chart points at 84.54 and 101.325 kPa, and Example 3's
197 kW cooling case. The drain enthalpy is compared independently to the
NIST SRD 69 IAPWS-95 liquid value at the drain pressure, whereas the chart
calculation approximates it with saturated liquid at the same temperature.
Example 1's rounded chart values for dew point and enthalpy do not agree
with a calculation at its separately rounded W within 0.5 K and 250 J/kg
dry air. The fixture retains those values for traceability. Quantitative
dew-point tests use Table 2. Moisture cross-input, dry-limit and balance
identities are implementation consistency checks. Neither the handbook
values nor SRD 69 constitute new experimental validation.
[Fixture and budgets](../validation/fixtures/utility-humid-air-v1.json)

A local Python source reproduction used the expanded enhancement equation,
bisection and finite temperature differences. Against the independent data,
its maximum absolute errors were 0.000000499 kg water/kg dry air for
saturation W, 0.000533 K for the dew inversions and 0.173 J/kg water for
drain enthalpy. It gave 198.188 kW for Example 3 versus the Handbook's
197 kW chart calculation. The Rust qualification tests run on hosted CI.

The package provides gas state points for future evaporative-equipment
balances and a bounded prescribed-temperature cooling balance. Wet-bulb,
fog, frost, transport, PS, PH, cooling-tower and installed equipment
modes are outside the delivered capabilities. The warm-liquid IF97 slice
is scoped to humid-air calculations. General water uses the separately
verified [water and steam utility package](utility-if97-water.md).

## Hosted checks

```sh
cargo fmt --all -- --check
cargo metadata --format-version 1 --locked --no-deps
python validation/consolidate-tolerances.py
cargo test -p property-packages --locked --test utility_dry_air --test utility_humid_air
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
julia --project=validation/julia validation/julia/check.jl
```

The Clapeyron check is the standard hosted check using Julia 1.11.7. Its
coverage is the existing process models. The air tests above exercise the
independent utility implementations.
