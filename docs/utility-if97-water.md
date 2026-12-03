# IAPWS-IF97 water and steam utility properties

The utility backend covers ordinary pure water (CAS 7732-18-5), condensate,
plain cooling water, and wet, saturated or superheated steam. Projects can
assign LP, MP and HP headers any absolute pressure in the supported range.
The [utility stream requirements](utility-stream-requirements.md) define how
fluid-backed services and duty-only energy connections fit into a flowsheet.

## Operating limits

| Input or operation | Supported interval and behavior |
| --- | --- |
| Pressure | 1,000–16,000,000 Pa absolute, inclusive |
| Temperature | 273.16–1073.15 K, inclusive |
| TP | Stable liquid below saturation and stable vapor above it. Within 0.000001 K of saturation, specify an endpoint or a vapor mass quality instead. |
| Saturation | Region 4 at supported pressures, about 280.120–620.507 K. Use either saturated endpoint or a mass quality from 0 to 1. |
| PH | At a fixed pressure, enthalpies between the two saturation endpoints determine quality by the lever rule. Outside that interval, bounded temperature inversion uses the stable phase. The outer bounds on enthalpy depend on pressure and the temperature limits. |
| Plain water and condensate | Subcooled and saturated liquid, with mass-specific enthalpy, thermodynamic density and isobaric heat capacity. |

The calculation uses the Gibbs equations for Regions 1 and 2, the saturation
relations for Region 4 and the published gas constant of 461.526 J/(kg K).
The 16 MPa limit keeps both endpoints in Regions 1 and 2. Ice, metastable
states, Regions 3 and 5, critical and supercritical states, glycol mixtures and
water with material dissolved salts are outside this backend's scope. [IAPWS R7-97(2012), Eqs. (1), (7), (15)–(17), (30)–(31)](https://iapws.org/public/documents/UWTF-/IF97-Rev.pdf)

The caloric reference is `iapws-if97-native-mass-v1`. IAPWS sets saturated
liquid internal energy and entropy to zero at the triple point. Enthalpy uses
`h = u + pv`, so the reference liquid enthalpy there is approximately
0.611783 J/kg. Steam, wet states, condensate, and cooling water use this same
reference. The native mass basis is independent of the process package and of
the NASA7 mapping used by the reactive CO₂–water standard in draft #337.
[IAPWS R7-97(2012), Eqs. (8)–(10)](https://iapws.org/public/documents/UWTF-/IF97-Rev.pdf) · [Draft #337](https://github.com/alexdamps-stack/engineering-property-estimation/pull/337)

## Utility Manager interface

Use `property_packages::water_utility::WaterUtilityPackage::new()`. The
package reports its model, dataset and caloric-reference identifiers through
`model_metadata()`, `data_metadata()` and `caloric_reference()`. The
dataset and implementation versions are each 1.0.0.

Pass `thermo_types::Pressure` in Pa absolute with a `WaterStateSpec`.

| State specification | Quantity |
| --- | --- |
| `Tp(Temperature)` | Absolute temperature in K |
| `Ph(SpecificEnthalpy)` | Signed mass-specific enthalpy in J/kg on the native IF97 basis |
| `Saturated(SaturationInput)` | `SaturatedLiquid`, `SaturatedVapor`, or `Quality(x)` as kg vapor per kg total water |

Use `steam_supply(pressure, spec)` for a vapor-containing supply and
`liquid_water(pressure, spec)` for condensate and either cooling-water state.
Use `evaluate(pressure, spec)` when the caller can accept any supported
phase. `saturation_temperature(pressure)` and
`saturation_pressure(temperature)` provide the saturation curve in the same
envelope. A state reports typed T, p and h, `WaterPhase`, density in kg/m³,
and optional isobaric heat capacity in J/(kg K). Vapor quality is available in the wet state
and at its endpoints, where it is 0 for liquid and 1 for vapor. For a wet
state, enthalpy and specific volume are mass-weighted by quality and equilibrium
heat capacity is unavailable. PH reports the enthalpy residual in J/kg and the
temperature iteration count.

Supply and return pressures and conditions are explicit. For one conserved
utility mass flow, `duty_to_process_w(supply, return_state, MassFlow)`
calculates `m_dot * (h_supply - h_return)` using kg/s and returns signed W
into the process. Steam heating is positive and cooling water is negative.
An energy stream continues to use its existing positive-in-the-stream-direction
convention. Utility configuration and flow ownership belong to the caller.

The backend reports ambiguous TP as `UnsupportedCapability` with the
required state inputs. An out-of-range or wrong-phase state returns
`OutsideValidityDomain`. PS, viscosity and thermal conductivity are
unavailable. Work modes and ratings that require those properties need
separate qualification before enablement. The IAPWS releases for water
viscosity and conductivity are R12-08 and R15-11, respectively.
[IAPWS releases](https://iapws.org/documents/release)

## Verification

The frozen fixture links each case to its published source and pins the
transcribed coefficient extract by SHA-256.

- **Release reproduction.** IF97 R7-97(2012) Tables 5 and 15 supply four
  homogeneous points for specific volume, enthalpy and heat capacity.
  Tables 35 and 36 supply six forward and inverse saturation points. These
  verify the equations against the release's own calculation checks.
  [IAPWS release](https://iapws.org/public/documents/UWTF-/IF97-Rev.pdf)
- **Independent calculated references.** Wagner and Kretzschmar, *International
  Steam Tables*, second edition, Tables 2 and 3 supply four saturation rows
  from 1 to 160 bar absolute and six single-phase rows covering compressed
  liquid and superheated steam. The fixture derives wet enthalpy and volume
  from the published endpoints, and derives steam-to-condensate and
  cooling-water duties from the published single-phase enthalpies. PH uses
  the independently tabulated enthalpies to recover temperatures or wet
  quality. These are IF97 model comparisons, with no experimental accuracy
  claim. [Published steam tables](https://doi.org/10.1007/978-3-540-74234-0)

The standalone Python check uses decimal arithmetic and finite differences
of dimensional Gibbs energy, while the Rust implementation uses analytic
derivatives of the dimensionless potential. The offline Rust tests also
exercise the package entry points, saturation ambiguity, range and phase
errors, endpoint and wet PH recovery, temperature boundaries, and a return
state reconstructed from duty. The energy closure criterion is 2e-9 scaled.
Existing reference budgets are unchanged.

Run these hosted verification commands from the repository root.

```sh
python validation/if97/check-water-utility.py
python validation/consolidate-tolerances.py
cargo fmt --all -- --check
cargo test -p property-packages --locked --test water_utility_reference
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
julia --project=validation/julia validation/julia/check.jl
```

The standard Clapeyron check uses Julia 1.11.7 with the locked environment.
It covers the existing calculation paths. The IF97 evidence comes from the
dedicated source check and package test above.
