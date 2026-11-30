# Petroleum light-end TBP reference inputs (#190)

Dataset `petroleum-light-ends-srd69-1`. The four inputs used by the engine
are evaluations of the pure-fluid reference equations via NIST Chemistry
WebBook (SRD 69). The source units are K, MPa, and mol/m³. The boiling
temperature is evaluated at 1 atm (101 325 Pa); the reference molar density
is the **liquid** column at 60 °F (288.705555… K) and the indicated pure-fluid
saturation pressure. The molar-volume conversion is the reciprocal of that
density. The saturation pressures are shown here to identify the states.

| Component and CAS | Normal boiling point (K) | Saturation pressure at 60 °F (MPa) | Saturated-liquid density at 60 °F (mol/m³) | NIST data queries |
|---|---:|---:|---:|---|
| Ethane, 74-84-0 | 184.568588 | 3.41720951 | 11837.2442 | [1 atm](https://webbook.nist.gov/cgi/fluid.cgi?Action=Data&Wide=on&ID=C74840&Type=SatT&PLow=1&PHigh=1&PInc=1&TUnit=K&PUnit=atm&Digits=9&DUnit=mol%2Fm3&RefState=DEF), [60 °F](https://webbook.nist.gov/cgi/fluid.cgi?Action=Data&Wide=on&ID=C74840&Type=SatP&TLow=60&THigh=60&TInc=1&TUnit=F&PUnit=MPa&Digits=9&DUnit=mol%2Fm3&RefState=DEF) |
| Propane, 74-98-6 | 231.036248 | 0.742664958 | 11490.6493 | [1 atm](https://webbook.nist.gov/cgi/fluid.cgi?Action=Data&Wide=on&ID=C74986&Type=SatT&PLow=1&PHigh=1&PInc=1&TUnit=K&PUnit=atm&Digits=9&DUnit=mol%2Fm3&RefState=DEF), [60 °F](https://webbook.nist.gov/cgi/fluid.cgi?Action=Data&Wide=on&ID=C74986&Type=SatP&TLow=60&THigh=60&TInc=1&TUnit=F&PUnit=MPa&Digits=9&DUnit=mol%2Fm3&RefState=DEF) |

The equations are documented by [Bücker and Wagner (2006)](https://doi.org/10.1063/1.1859286)
for ethane and [Lemmon, McLinden and Wagner (2009)](https://doi.org/10.1021/je900217v)
for propane. This extract retains individual computed values with source
attribution. No source tables, code or coefficients are redistributed. NIST
retains its [WebBook copyright and data notice](https://webbook.nist.gov/chemistry/#copyright).

The volume convention is a pure-component liquid equivalent at fixed
temperature with additive volumes. It follows the type of conversion used
for C₅ and lighter fluids in [ASTM D2421](https://store.astm.org/d2421-26.html).
Each light end is gaseous at 60 °F and 1 atm. The reciprocal densities
represent pressurised saturated liquids and are used only to weight a
calculated boiling-point distribution. [ASTM D2892](https://store.astm.org/standards/d2892)
defines a test for stabilized crude, and [ASTM D86](https://store.astm.org/standards/d86)
defines atmospheric distillation of petroleum liquids. Applying the existing
Riazi–Daubert conversion to this liquid-equivalent basis would require
separate calibration against measured curves.
