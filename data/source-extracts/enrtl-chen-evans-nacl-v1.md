# Chen–Evans aqueous NaCl eNRTL parameter record

Dataset `aqueous-enrtl-chen-evans-nacl`, version `1.0.0`.
The runtime transcription is in `crates/thermo-data/src/enrtl.rs`.

| Numerical input | Value | Source |
|---|---:|---|
| Water-to-electrolyte interaction `tau_water,salt` | 9.0234 | Chen and Evans (1986), Table 1, NaCl |
| Electrolyte-to-water interaction `tau_salt,water` | −4.5916 | Same row |
| Nonrandomness `alpha` | 0.2 | Table 1 |
| Fit isotherm and maximum salt molality | 298.15 K, 6 mol/kg water | Table 1, NaCl osmotic-coefficient fit |
| Mole-fraction PDH closest-approach parameter `rho` | 14.9 | Chen and Evans (1986), notation. Dimensionless in `rho sqrt(I_x)`. |
| Water molal PDH osmotic slope correlation | −61.44534, 2.864468, 183.5379, −0.6820223, 0.0007875695, 58.95788, with 273.15 K as the temperature origin | Chen et al. (1982), Eq. 29, based on Pitzer and Silvester (1976) |
| Water molar mass | 0.018015268 kg/mol | [Embedded water component](components.provisional.json) |

The source parameter fit is isothermal and has no pressure correlation. The
implementation declares one nominal ambient pressure, 101325 Pa. This is a
project domain choice. Zero molality is included as the pure-water limit.
Local interaction enthalpy and heat-capacity coefficients remain unspecified.

This extract transcribes numerical constants and their locators. The published
articles and experimental data retain their respective copyrights.

- Chen and Evans, *AIChE Journal* 32 (1986), 444–454. [Article](https://doi.org/10.1002/aic.690320311)
- Chen, Britt, Boston and Evans, *AIChE Journal* 28 (1982), 588–596. [Article](https://doi.org/10.1002/aic.690280410)
