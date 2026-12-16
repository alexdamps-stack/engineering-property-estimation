# Component and interaction data

The [methane/propane matrices](source-extracts/methane-propane-kij-v1.json)
provide opt-in PR, PR-BM and SRK binary project inputs fitted to a shared
experimental isotherm. The fixed feed basis, calibration window and
held-out recovery errors are in [cubic property coverage](../docs/cubic-property-coverage.md#experimentally-anchored-methanepropane-separation).

## Molecular components for the reacting terminals

The [terminal component extract](source-extracts/components-terminal.provisional.json)
embeds the following neutral molecules for PR, PR-BM and SRK. The desktop
component catalog and project loader use the same IDs. New local catalog
imports reuse the embedded IDs by CAS. Older projects can still use their
original `aspen:` IDs with the catalogs that supplied them. Packages that use
the embedded terminal records report the `+terminal-2026-12-07.1` data suffix.

| Embedded ID | CAS | Formula | Molar mass (g/mol) | Ideal-gas formation enthalpy at 298.15 K (kJ/mol) |
|---|---|---|---:|---:|
| `ammonia` | 7664-41-7 | NH₃ | 17.03052 | −45.900 |
| `methylcyclohexane` | 108-87-2 | C₇H₁₄ | 98.18607 | −154.700 |
| `toluene` | 108-88-3 | C₇H₈ | 92.13843 | +50.200 |
| `1-dodecene` | 112-41-4 | C₁₂H₂₄ | 168.3190 | −165.400 |
| `n-dodecane` | 112-40-3 | C₁₂H₂₆ | 170.3348 | −290.830 |

Critical constants, acentric factors and molar masses come from ChemSep 8.3
via DWSIM ([Artistic 2.0 notice](source-extracts/ChemSep-LICENSE.txt)).
For 1-dodecene, the critical constants and acentric factor come from the
[PSRK Revision 4 appendix](https://doi.org/10.1016/j.fluid.2004.11.002), and
the molar mass is the numerical value from the [NIST Chemistry WebBook](https://webbook.nist.gov/cgi/cbook.cgi?ID=C112414).
The pinned `chemicals` 1.5.2 redistribution supplies the PSRK, Poling
heat-capacity and Yaws formation enthalpy and absolute entropy rows
([MIT notice](source-extracts/chemicals-LICENSE.txt)).

The Poling `cp/R` polynomials map directly to NASA7 coefficients a1–a5.
Coefficients a6 and a7 recover the tabulated formation enthalpies and
absolute ideal-gas entropies at 298.15 K. The package uses its usual zero
sensible enthalpy and entropy at 298.15 K and 1 bar. The embedded polynomials
cover 200–1000 K, and the cubic packages use 200–600 K. Liquid terminal
operations are above the pure C12 melting points, about 238 K for 1-dodecene
and 264 K for n-dodecane. Solid phases are outside the cubic model.
The extract supplies pure-component data for cubic screening. Binary
interactions remain explicit project inputs. It does not qualify ammonia
association, fitted mixture VLE, NRTL, transport or engineering liquid density.

Reproduce the extract with
`python3 validation/prepare-terminal-component-data.py --output-directory data/source-extracts`.
The generator verifies the pinned input hashes and evaluates no EOS.
`cargo test --locked -p property-packages --test terminal_components` checks
the caloric anchor, the published Poling reference heat capacities (1%),
normal boiling temperatures (6 K screening tolerance at 101.325 kPa) and
single-phase TP–PH and TP–PS round trips (20 µK) for all three cubic variants.
The normal boiling references are ChemSep for ammonia and NIST SRD 69 for
[methylcyclohexane](https://webbook.nist.gov/cgi/cbook.cgi?ID=C108872&Mask=4),
[toluene](https://webbook.nist.gov/cgi/cbook.cgi?ID=C108883&Mask=4),
[1-dodecene](https://webbook.nist.gov/cgi/cbook.cgi?ID=C112414&Mask=D) and
[n-dodecane](https://webbook.nist.gov/cgi/cbook.cgi?ID=C112403&Mask=4).
The largest observed boiling-temperature deviation was 3.0 K for 1-dodecene
in PR and PR-BM. That comparison screens pure VLE around one atmosphere.

## Local Aspen catalog

The simulator can use a private component and reaction catalog prepared from an
Aspen component archive and an Aspen reaction SQLite export.
Keep both source databases and the generated catalog outside the repository.

Run `python3 scripts/import-local-catalog.py COMPONENTS.sqlite REACTIONS.sqlite nasa_gas.yaml OUTPUT`
with Python 3.11 or later and PyYAML. Use the
[pinned Cantera caloric source](https://raw.githubusercontent.com/Cantera/cantera/4a8358eb80cfeb50474386b5f9ec0b3a83519889/data/nasa_gas.yaml).
The import checks CAS, formula, source units and NASA7 temperature coverage for
the mapped compounds, and retains the source record and database hashes. Place
the output at `%LOCALAPPDATA%/property-estimation-prototype/local-catalog.json`
on Windows or `${XDG_DATA_HOME:-~/.local/share}/property-estimation-prototype/local-catalog.json`
on Linux and WSL. Set `FLOWSHEET_LOCAL_CATALOG` to use another file. The component
picker reports the catalog's status, including the path and cause if a configured
file is missing or a file cannot be loaded. Built-in components remain available.
Restart the simulator after adding, correcting, or replacing the catalog.

Imported neutral compounds have `aspen:` IDs and are available in PR, PR-BM,
and SRK. Supply cubic interaction values or an explicit approximation as usual.
Models need their own data for activity coefficients, transport, and engineering
liquid density. A project that uses an imported component needs the same local
catalog on the machine that opens it.

In **Properties → Reactions**, open a set and choose **Add from reaction catalog**.
Search by name, equation (formulas or component names), or source. The picker
filters out entries that require components outside the project. Its checkbox
reveals those entries and names the missing components.

Adding a catalog entry copies its equation and records its source in the project.
Kinetic sets copy power-law kinetics where supplied, and equilibrium sets copy
the equilibrium correlation where supplied. A conversion set copies only
stoichiometry. For entries that contain only stoichiometry, equilibrium sets
start with Gibbs-energy equilibrium constants, and kinetic sets require
independent rate inputs. **Add reaction** starts a blank custom equation.

The importer writes `local-aspen-catalog-v2`. Version 1 catalogs still load.
The Aspen export fields mapped by the importer supply only stoichiometry. The
importer leaves out kinetics and equilibrium data until their source equation,
basis and units can be verified. Ionic and solid reaction records require a
compatible property package.

Catalog v2 reaction records retain `name`, `source` and `coefficients`. They may
also include either or both of the following objects.

- `kinetics` contains `phase` (`vapor` or `liquid`), `basis`
  (`molar_concentration`, `mass_concentration`, `mole_fraction`,
  `mass_fraction`, `partial_pressure` or `fugacity`), `rate_basis`
  (`reactor_volume` or `catalyst_mass`), `forward` and optional `reverse`.
  Each rate term contains `pre_exponential`, `activation_energy_j_mol`,
  `temperature_exponent`, optional `reference_temperature_k`, and `orders`
  (pairs of component ID and exponent, with unlisted species at order zero).
  Concentrations are in mol/m³ or kg/m³, and partial pressure and fugacity in
  Pa. Rates are in mol/(m³ s) or mol/(kg catalyst s). The units of
  `pre_exponential` follow from these bases, the orders and whether
  `reference_temperature_k` is set. See the [power-law form](../docs/a17-reactors.md).
- `equilibrium` contains coefficients `a`, `b`, `c` and `d` for
  `ln K = a + b/T + c ln(T) + d T`, with T in kelvin and a 1 bar standard state.

## Embedded data

The provisional [source extract](source-extracts/components.provisional.json) contains eight CAS-matched component constant records from pinned CoolProp 7.2.0 data and gas-phase NASA7 records from pinned Cantera 3.2.0 data. Upstream license notices are retained alongside it.

The Rust engine evaluates the embedded data directly. The [independent validation workflow](../validation/clapeyron-checks.md) uses Clapeyron.jl to generate references. CoolProp supplies upstream component constants and liquid correlations.

Before adding data, record component identifiers, units, source and version, usage terms, applicable model, validity limits, and missing parameters. Initial planned components are methane, ethane, propane, nitrogen, carbon dioxide, oxygen, water, and methanol.

`thermo-data` now checks and loads this exact pinned extract and evaluates NASA7 using the reconciled A1 caloric convention. [`components-reacting.provisional.json`](source-extracts/components-reacting.provisional.json) adds hydrogen and carbon monoxide for A17 reactor chemistry. It comes from the same pinned CoolProp and Cantera sources (`validation/prepare-source-data.ps1 -Set reacting`) and is kept separate so that fixtures hashing the base extract stay valid; packages that use these components report the data version `2026-11-07.1+reacting-2026-11-23.1`. It also parses the recorded formulas into element counts and evaluates ideal-gas standard formation enthalpies from the retained a6 constants for the A17 reactors ([reactors](../docs/a17-reactors.md)). The historical filename/schema is retained for source reproduction. Source transcription and permission evidence do not establish experimental accuracy. See [A1–A3 status](../docs/a1-a3-status.md) and [reference qualification](../docs/reference-qualification.md) for formulations, executed comparisons and remaining gates. No fitted binary interactions or implicit numerical defaults are supplied.

#228 adds [`liquid-density-costald.provisional.json`](source-extracts/liquid-density-costald.provisional.json): COSTALD characteristic volumes and SRK acentric factors (Hankinson and Thomson 1979, Table 1) for the ten base and reacting components, transcribed from the MIT-licensed `chemicals` 1.5.2 redistribution (its [notice](source-extracts/chemicals-LICENSE.txt) is retained) by [`prepare-costald-source-data.py`](../validation/prepare-costald-source-data.py). See [liquid-density status](../docs/liquid-density-status.md) for the engineering density method.

A7 adds [`liquid-nrtl.provisional.json`](source-extracts/liquid-nrtl.provisional.json): CoolProp 7.2 vapor-pressure and saturated-liquid density ancillaries for water and methanol, and the ChemSep/DECHEMA 1 atm methanol/water NRTL row (via pinned DWSIM and the MIT-licensed `thermo` redistribution, whose [notice](source-extracts/thermo-LICENSE.txt) is retained). It is produced only by the explicit [`prepare-nrtl-source-data.py`](../validation/prepare-nrtl-source-data.py). Other NRTL pairs and pure-liquid records are deliberately absent and fail as missing data. See [A7 status](../docs/a7-status.md).

The [flue-gas component extract](source-extracts/components-flue-gas.provisional.json) adds argon and individual nitrogen oxides, sulfur oxides and hydrogen halides. The [aqueous Henry extract](source-extracts/aqueous-henry-flue-gas-v1.json) keeps selected freshwater data and source references from the [Sander 5.0.0 compilation](https://doi.org/10.5194/acp-23-10901-2023) (CC BY 4.0). Both are reproduced by [`prepare-flue-gas-data.py`](../validation/prepare-flue-gas-data.py). See [package scope and data selection](../docs/aqueous-henry-status.md).

#224 adds two ChemSep extension extracts, produced only by [`prepare-chemsep-nrtl-source-data.py`](../validation/prepare-chemsep-nrtl-source-data.py) from the same pinned DWSIM commit (ChemSep 8.3, Artistic License 2.0, [notice](source-extracts/ChemSep-LICENSE.txt) retained). [`components-chemsep.provisional.json`](source-extracts/components-chemsep.provisional.json) holds 1-butanol: ChemSep critical constants, acentric factor and molar mass, and NASA7 coefficients that represent the ChemSep RPP ideal-gas heat-capacity polynomial exactly (a1..a5 = cp/R), with a6/a7 from the ChemSep ideal-gas formation enthalpy and absolute entropy. The polynomial ends at 1000 K, so the upper NASA7 interval is empty and higher temperatures are outside the domain. [`liquid-chemsep-nrtl.provisional.json`](source-extracts/liquid-chemsep-nrtl.provisional.json) holds the ChemSep equation 101 vapour pressure and equation 105 saturated-liquid density of 1-butanol and the ChemSep/DECHEMA 1 atm NRTL rows water/n-butanol and methanol/1-butanol (cross-checked against the `thermo` ChemSep table). Both files are separate so that fixtures hashing the A2/A7 extracts stay valid; selections using 1-butanol report `+chemsep-2026-11-27.1` data versions. 1-butanol has no COSTALD or transport record. See [VLLE status](../docs/vlle-status.md).

#225 adds [`transport.provisional.json`](source-extracts/transport.provisional.json): for the eight base components, the ChemSep 8.3 critical volumes, dipole moments and saturated-liquid viscosity, liquid thermal-conductivity and surface-tension correlations (from the pinned DWSIM copy of the ChemSep database, Artistic License 2.0, [notice](source-extracts/ChemSep-LICENSE.txt) retained), plus the Chung et al. (1988) association factors of water and methanol. It is produced only by [`prepare-transport-source-data.py`](../validation/prepare-transport-source-data.py). Hydrogen and carbon monoxide have no transport record and fail as missing data. See [transport properties](../docs/transport-properties.md).

## Dry solid data for particle streams

The [calcium oxide record](../crates/thermo-data/src/solid.rs) uses five
solid-phase Shomate heat-capacity coefficients, molecular weight and the
298.15 K solid formation enthalpy from the [NIST Chemistry WebBook, SRD 69,
CAS 1305-78-8](https://webbook.nist.gov/cgi/cbook.cgi?ID=C1305788&Mask=7#Thermo-Condensed),
as reviewed by Chase (1998). The heat capacity is in J/(mol K) with the
dimensionless fit argument T/(1000 K). Its range is 298–3200 K. The
formation enthalpy was converted from kJ/mol to J/mol and the molecular
weight to kg/mol. The NIST compilation is copyright by the U.S. Secretary
of Commerce on behalf of the U.S.A. under the Standard Reference Data Act.
The numerical record does not supply density. See the [stream model and
caloric reference](../docs/particle-material-streams.md).
