# Reduced MEA capture screening inputs

The first native screening formulation uses water, MEA, molecular CO₂,
MEAH⁺, MEACOO⁻ and HCO₃⁻. Inputs and equations are transcribed into
`thermo_data::enrtl::mixed`. The DWSIM Plus comparison uses the vendor
documentation and publicly printed numbers. The implementation uses
independently written equations. The vendor package and compound database
have their own versions and additional species.

| Input | Source and calculation basis |
|---|---|
| Local composition | DWSIM Plus guide Eqs. 27–29 and Table 13, pinned Core documentation revision `542721f41722392f64d04eb30d380417db8fbd64`. The CO₂ and ion standards are aqueous infinite dilution. MEA and water use pure-liquid standards. |
| Electrostatics | Eq. 26 with closest approach 14.9, water dielectric 78.54 + 31989.38 K × (1/T − 1/298.15 K) and the standard water molar mass. The screening density is a local quadratic in T − 298.15 K using 997.0474 kg/m³ as the reference density and slope −0.25647 kg/(m³ K). The −0.00379 kg/(m³ K²) curvature is an engineering approximation for the warm liquid interval. Physical constants use the same precision as the Akula implementation. |
| Residual reaction constants | DWSIM Plus guide Tables 11–12 and Eqs. 21–24. The carbonate, hydrogen-ion and hydroxide equilibria are eliminated, retaining the two reactions whose stoichiometries conserve the MEA, water and CO₂ inventories. The Bates–Pinching temperature function is extrapolated above 323 K, and carbamate hydrolysis above 393 K. |
| Water and CO₂ fugacities | Embedded pure-water liquid saturation reference. Carroll et al. mole-fraction Henry constant in MPa converted to Pa, with the guide's 34 cm³/mol pressure correction from the water saturation pressure. |
| MEA vapor pressure | Wanderley et al., Chemical Engineering Research and Design 169 (2021), Table A1, coefficients 7.44237, 1560.9667 and 171.200. Eq. 9 uses log₁₀ of pressure in mmHg with temperature in °C. |
| Ideal MEA sensible enthalpy | Reid et al. polynomial as quoted in the 2008 Telemark thesis, Table 2.4. The coefficients give Cp in J/(mol K) with T in K. Integrate from 298.15 K. The other four apparent species use the embedded ideal-gas correlations. |

[Pinned DWSIM Plus guide](https://github.com/DanWBR/dwsim11/blob/542721f41722392f64d04eb30d380417db8fbd64/helpsystem/docs/263-specialized-models-property-packages.md#L1342-L1830) ·
[Carroll et al.](https://srd.nist.gov/JPCRD/jpcrd427.pdf) ·
[Wanderley et al., Table A1](https://ntnuopen.ntnu.no/ntnu-xmlui/bitstream/handle/11250/2737128/1-s2.0-S0263876221001295-main.pdf?isAllowed=y&sequence=4#page=15) ·
[Ideal-gas heat capacity coefficients](https://openarchive.usn.no/usn-xmlui/bitstream/handle/11250/2439027/Master_thesis.pdf?isAllowed=y&sequence=1#page=66)
