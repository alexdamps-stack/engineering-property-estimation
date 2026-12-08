# KCl-Brine property package

Select **KCl-Brine** and exactly **water** and **potassium_chloride**. Either component order is supported. A mole of dissolved KCl is a mole of KCl formula units. Its molar mass is 0.074551 kg/mol, the same as the dry constituent. Water uses 0.018015268 kg/mol. For example, 1 kg water and 0.372755 kg KCl contain about 55.508 mol water and exactly 5 mol KCl.

The package evaluates one liquid at 298.15–308.15 K, 95–105 kPa absolute and 4.5–5.0 mol dissolved KCl per kg water (25.12–27.15 mass% KCl). TP returns the requested liquid composition. PH solves for temperature at fixed composition on the same liquid branch. The correlations use the 1 bar reference and omit pressure corrections over the declared pressure interval. TP and PH preserve the entered pressure. A state above the measured solubility curve is flagged as metastable. Crystal formation is calculated by the crystallizer.

## Enthalpy and density

The reference `kcl-brine-water-liquid-kcl-crystal-298k` puts pure liquid water and crystalline KCl at zero enthalpy at 298.15 K and 1 bar. The brine model multiplies the integral enthalpy of dissolution by the amount dissolved and adds the integral of the solution heat capacity from 298.15 K. The package returns J per apparent mixture mole. The dry solid model returns sensible J/kg from the same reference temperature. The two references allow directly summing the liquid and solid enthalpy flows across KCl precipitation. Entropy is a thermal increment from 298.15 K at fixed composition. A cross-composition entropy balance and PS flash are outside the package scope. [Kilday solution calorimetry](https://pmc.ncbi.nlm.nih.gov/articles/PMC6756264/) · [Parker relative apparent enthalpy, Table XV A](https://doi.org/10.6028/NBS.NSRDS.2) · [NIST KCl(cr) Shomate data](https://webbook.nist.gov/cgi/cbook.cgi?ID=C7447407&Mask=2)

For sensible heat, Archer Eq. 23 and Table 4 give heat capacity at 5 mol/kg. Expressed per kg of water, this curve is used over the 4.5–5 mol/kg package interval. Checking the concentration approximation against Archer Eqs. 11–14 at the interval corners gives a difference below 0.1% per kg water. The sensible term is a correlation for the liquid stream. The comparison below covers one independent near-ambient heat capacity measurement. [Archer formulation and literature sources](https://doi.org/10.1063/1.556034)

The estimated brine density combines Laliberté's apparent solute volume with IAPWS-IF97 water volume at 1 bar. Above the density fit limit of 26.428 mass% the package flags the short extension up to the brine composition limit. Density does not enter the enthalpy or precipitation yield calculation. Solid density assumes the room-temperature KCl crystal molar volume. [Laliberté correlation](https://doi.org/10.1021/je8008123) · [Density coefficients and reported concentration coverage](https://github.com/CalebBell/chemicals/blob/e79047588b30cfabc564c79fb26d760c746877d7/chemicals/Electrolytes/Laliberte2009.tsv) · [USGS TEI-821 Table 2.3](https://pubs.usgs.gov/tei/0821/report.pdf#page=24)

## Evidence and limits

| Comparison | Result and test tolerance |
|---|---|
| Independent saturation observations at 298.15 and 303.15 K | Absolute mass fraction deviations are 0.0004 and 0.00137, within 0.0015. [IUPAC–NIST SDS 47 Table 2, references 142 and 175](https://srdata.nist.gov/solubility/IUPAC/SDS-47/SDS-47.pdf) |
| Independent DSC heat capacity at 298.15 K and 4.62 mol/kg | 67.185 J/(mol mixture K) versus 67.078 measured, a 0.16% difference. The test allows 0.3% at the measured point. [Toner and Catling Table 6 and ThermoML](https://trc.nist.gov/ThermoML/10.1021/acs.jced.6b00812.html) |
| Independent saturated density at 298.15 K | Approximately 1178 versus 1179.4 kg/m³, within 0.3%. [Thurmond et al., USGS OFR 84-253, Table 6](https://pubs.usgs.gov/of/1984/0253/report.pdf#page=9) |
| Independent material-boundary enthalpy at 298.15 K, 5.000 to 4.825 mol/kg | −2382.712 versus −2403.167 J/kg water, a 0.851% difference. The comparison allows 2% at these matched states. Dry crystal sensible enthalpy is zero at this temperature. [Independent Archer-based Hess calculation](../validation/solids/crystal-evidence/README.md) |
| Native result and persistence | TP→PH checks both component orders and temperature and concentration endpoints. The project test solves feed–valve–product, checks component and energy closure and rebuilds the saved project. |

The four independent cooling and sensible-duty fixtures extend beyond the package temperature or composition bounds. Their duty comparisons and dilute dissolution checks apply to the independent reference, with broader runtime qualification still open. Measured whole-process cooling duty, crystallizer heat transfer, and growth-limited operation require additional data.

Use `FlowsheetPackage::kcl_saturation_mass_fraction(t, p)` for the dissolved mass fraction at KCl solid–liquid equilibrium, `component_molar_masses_kg_mol()` for component conversions, and `solid_properties("potassium_chloride", None, t)` for dry crystals. The saturation result can exceed the allowed liquid concentration at the warm end. Then it remains a solubility limit, and a liquid calculation at that composition fails. Vapor equilibrium, fugacities, PS, formation properties for reactors, and transport return `UnsupportedCapability`.

```sh
cargo test --locked --offline -p thermo-models -p property-packages -p flowsheet-project --test kcl_water --test kcl_brine --test kcl_brine_package
```
