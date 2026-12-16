# COSMO-SAC for process screening

COSMO-SAC 2010 with the Kim–Kwon PySCF profiles and refit is the first
candidate for screening neutral solvents where binary interaction data are
sparse. Evaluate the dispersion extension as a second configuration. Keep the
same profiles, base activity calculation, pure-component properties and vapor
model when isolating its effect. Use each published parameter set with its
matched profiles when comparing complete predictive methods.
[Kim and Kwon](https://doi.org/10.1002/aic.70652) ·
[Hsieh, Lin and Vrabec](https://doi.org/10.1016/j.fluid.2014.01.032)

The [native Rust example](cosmo-sac-status.md#numerical-references-and-reproduction)
runs the refinery, furfural and methanol–water comparisons. The exploratory
analysis below uses a separate numerical implementation. The native
furfural contacts reproduce its conclusions and are tested against
independently generated cCOSMO/SciPy references.

A literature comparison spanning 139,921 VLE observations reported a combined
mean absolute deviation of 4.77% for COSMO-SAC 2010, 4.63% for COSMO-SAC-dsp,
and 3.51% for Dortmund modified UNIFAC on the common dataset. These combine
pressure, temperature and vapor-composition errors. The choice for a process
depends on the errors in its own operating window and on which model has
parameters for the feed and solvent.
[Fingerhut et al., Tables 5 and 6](https://mb.uni-paderborn.de/fileadmin-mb/tdy/Publikationen/Veroeffentlichungen/2017_COSMOSAC-DDB.pdf)

## Processes worth benchmarking

| Process | Decision informed by COSMO-SAC | Benchmark and next qualification |
|---|---|---|
| Refinery aromatics recovery from reformate or pyrolysis gasoline | Which solvent retains benzene and toluene while rejecting paraffins, and how much solvent is required to meet the recovery target. | Start with measured benzene/n-hexane contacts using sulfolane and N-formylmorpholine. Check the two-liquid split, aromatics recovery, hexane carryover and selectivity. Extend to water-containing solvent and a measured reformate contactor before predicting a full recovery section. [Tie lines](https://doi.org/10.1016/j.jct.2009.10.010) · [Packed reformate contactor](https://doi.org/10.1627/jpi.52.180) |
| Biorefinery extraction of furfural from aqueous liquor | Whether 2-methyltetrahydrofuran or cyclopentyl methyl ether provides the desired recovery at a lower solvent circulation and water carryover. | Measured ternary LLE spans 298–343 K. Check the solvent ranking and furfural extraction at a common feed and solvent ratio. With a solvent-recovery section and validated calorics, compare the reboiler duty per tonne recovered. [Measured LLE](https://doi.org/10.1016/j.jct.2017.02.016) · [Published conceptual process screen](https://doi.org/10.1016/j.compchemeng.2024.108835) |
| Extractive distillation of close-boiling petrochemical cuts | How a solvent changes relative volatility at finite loading. Industrial examples include aqueous N-methylpyrrolidone for butadiene from a C4 cut and N-formylmorpholine for light aromatics. | Screen solvent loading with VLE. Validate product recovery, purity and solvent rate with the actual vapor model and cut composition before using the result to size a column. [BASF butadiene extraction](https://energy-resources.basf.com/global/en/gas-treatment/gas-treatment-oase/butadiene-extraction) · [thyssenkrupp Uhde aromatics extraction](https://www.thyssenkrupp-uhde.com/en/products-and-technologies/refining-and-petrochemicals/aromatics) |
| Physical CO₂ absorption in high-pressure syngas | Which candidate solvents offer a useful CO₂/H₂ selectivity and capacity trade-off for a subsequent pressure-swing test. | Compare with measured Henry or pressurized uptake data and a gas EOS first. Pilot process qualification needs water co-absorption, solvent circulation and regeneration. [NETL pilot study](https://www.sciencedirect.com/science/article/pii/S1750583623000336) |

Use the refinery and biorefinery cases to test the ranking at finite solvent
loading. Dilute selectivity alone can miss low capacity, water carryover and
the cost of recovering the solvent. For a first equilibrium-stage result, use
a 5% relative target for named material KPIs and confirm the observed phase
appearance. Keep separately measured unit duty and mass transfer as evidence
for subsequent flowsheet qualification.

The original dispersion atom table lacks sulfur, so sulfolane can benchmark
the 2010 path without establishing dispersion coverage for that solvent.
N-formylmorpholine gives a second refinery benchmark. Reactive aqueous amine
capture needs reaction equilibria and ionic activities. Crude assay
pseudo-components need a separate characterization because their cut
properties do not define molecular surface profiles.
[Bell et al., dispersion parameter table](https://pmc.ncbi.nlm.nih.gov/articles/PMC7675222/#T3) ·
[Reactive MEA status](aqueous-amine-status.md) ·
[Petroleum assay scope](petroleum-assay-priority-5.md)

## Independent methanol–water flash comparison

This exploratory calculation solves Bell et al.'s COSMO-SAC equations with
symmetric OH–OT interactions, a 7.25 Å² effective segment area and the
published Kim–Kwon refit. It uses methanol and water profiles 887 and 962
from PySCF revision
`764075efc3943bc74666def74ad49e66cf143e62`.
The second calculation adds the Bell form of the Hsieh dispersion term with
the dispersion values in those same profile headers. This combination tests
the incremental effect of dispersion on the PySCF refit. The original
dispersion parameterization was evaluated with DMol³ profiles.
NRTL-IG uses the existing ChemSep binary coefficients. All three calculations
use modified Raoult equilibrium and the same CoolProp vapor-pressure
ancillaries.
[Equations and constants](https://pmc.ncbi.nlm.nih.gov/articles/PMC7675222/) ·
[PySCF refit and sample profiles](https://github.com/Danny-Taehyun-Kim/PySCF-Sigmaprofile-COSMO-SAC/tree/764075efc3943bc74666def74ad49e66cf143e62) ·
[Local ancillary and NRTL data](../data/source-extracts/liquid-nrtl.provisional.json)

Across five Sentenac bubble-pressure measurements at 363.15 K, mean absolute
relative pressure errors were 2.21% for COSMO-SAC 2010, 2.27% with the additive
dispersion term and 2.64% for NRTL-IG. The pressure screen assesses an
equilibrium property. The flash comparison below assesses a material yield.
[Sentenac et al., Table 2](https://doi.org/10.1021/je970297p)

At 101.300 kPa, use the four measured Kurihara tie lines to construct an
equimolar phase split by setting the feed methanol fraction to the midpoint
of each measured liquid and vapor composition. The reference methanol vapor
recovery is `0.5 y_measured / z`. For each model solve the tie line at the
same temperature and pressure, apply the lever rule for the same feed, and
calculate `beta y / z`. Recovery is a material balance derived from measured
phase compositions. This comparison covers isothermal material yield.
Historical overlap with the ChemSep or published COSMO regression
datasets was unverified.
[Kurihara et al., Table II](https://doi.org/10.1021/je00011a031) ·
[Local measurement extract](../data/source-extracts/methanol-water-nrtl-pr-validation-v1.json)

| Temperature (K) | Reference vapor methanol recovery | COSMO-SAC 2010 relative error | With additive dispersion relative error | NRTL-IG relative error |
|---:|---:|---:|---:|---:|
| 358.38 | 78.72% | +1.89% | +2.74% | +0.24% |
| 352.45 | 71.33% | +1.07% | +2.57% | +1.90% |
| 346.38 | 61.10% | +2.60% | +5.002% | +6.77% |
| 342.41 | 55.16% | +7.71% | +10.69% | +13.05% |
| Within 5% | | 3 of 4 | 2 of 4 | 2 of 4 |

COSMO-SAC 2010 with the PySCF refit gives the lowest mean recovery error of the
three configurations in this flash screen. The cold, methanol-rich tie line
exceeds the target for each configuration. The result supports comparing
both configurations in the refinery and biorefinery cases. Process
qualification depends on the selected feed, solvent and measured KPIs.

## Refinery equilibrium-stage reference

The ThermoML record for Mahmoudi and Lotfollahi has 13 sulfolane tie lines at
308.15–318.15 K and 17 N-formylmorpholine tie lines at 303.15–313.15 K, at
atmospheric pressure. Phase 2 is solvent-rich. The phase compositions are mass
fractions. Reconstruct n-hexane by closure, and convert the phase amounts and
compositions to a common mole basis before passing a feed to a molar solver.
Form the reference feed with a stated phase mass split. After solving that
feed, calculate extraction recovery as the extract mass times the extract
solute mass fraction, divided by the feed solute mass. Use the ratio of
benzene and n-hexane distribution coefficients for selectivity.
[ThermoML record and numerical data](https://trc.nist.gov/ThermoML/10.1016/j.jct.2009.10.010.html)

For illustration, the first sulfolane row at 308.15 K yields **38.95% benzene
recovery**, **6.06% n-hexane carryover to extract**, and **9.89 benzene/hexane
selectivity** when the feed is constructed from equal phase masses. The
published packed reformate study is a separate equipment case. It measured
benzene selectivity near 20 at 9 wt% solvent-phase water and found that the
continuous-phase flow affected mass transfer.
[Sulfolane measurements](https://doi.org/10.1016/j.jct.2009.10.010) ·
[Packed reformate measurements](https://doi.org/10.1627/jpi.52.180)

## Independent liquid extraction comparison

The same exploratory calculation evaluated three rows per solvent with phase
appearance established experimentally. For each row, equal phase masses
define the overall feed. The numerical solve adjusts the component amounts
in both liquid phases until the activities are equal and the feed material
balance closes. It starts with the measured phase compositions, tries
additional separated initial compositions if needed, and accepts a distinct
split with lower total Gibbs energy than the homogeneous feed. This is
local equilibrium evidence. Global phase stability remains unverified.

The additional profiles come from the PySCF Zenodo deposit, using
`sigma_profiles_main.parquet`, SHA-256
`8e1c4d21acee25b04ad5e63b0c846f98524b0b5d1554d1426b9616de5a62da2c`.
Refinery profile CIDs are 241 (benzene), 8058 (n-hexane), 31347 (sulfolane)
and 20417 (N-formylmorpholine). Biorefinery CIDs are 962 (water), 7362
(furfural), 7301 (2-MTHF) and 138539 (CPME). The 2-MTHF row represents one
enantiomer, used here for its molecular surface profile in an achiral
mixture. The deposit supplies molar masses and flags a missing sulfolane
dispersion parameter. Dispersion is evaluated where the three parameter
values are available.
[PySCF profile deposit](https://doi.org/10.5281/zenodo.20672192)

| Measured solvent contact | Reference target-component recovery | COSMO-SAC 2010 recovery | 2010 refit with additive dispersion recovery |
|---|---:|---:|---:|
| Sulfolane, benzene | 33.3–37.6% | 67.1–69.0% | Sulfolane dispersion parameter unavailable |
| N-formylmorpholine, benzene | 39.5–42.8% | Distinct split unresolved on all three rows | 89.4% on the 303.15 K row, split unresolved on the other two |
| 2-MTHF, furfural | 89.6–90.7% | 77.8–82.2% | 75.6–80.3% |
| CPME, furfural | 88.6–90.4% | 73.1–75.2% | 69.6–70.7% |

Refinery cases use sulfolane ThermoML block 1 rows 2, 7 and 12 and
N-formylmorpholine block 2 rows 3, 9 and 15, with one-based row indexing.
For sulfolane, calculated selectivity is 3.41–3.56 versus 10.73–13.26
derived from the measured phase compositions. The weak dispersion split
found for N-formylmorpholine gives selectivity 1.68 versus 6.21 at 303.15 K.
These differences are large enough to affect the solvent circulation or
staging decision.
[Refinery tie lines](https://trc.nist.gov/ThermoML/10.1016/j.jct.2009.10.010.html)

Biorefinery cases use rows 8, 19 and 30 of ThermoML blocks 10 and 11. Both
configurations give a lower extract water carryover for CPME than for
2-MTHF on these sampled states, consistent with the direction in the
measured rows. Feed compositions differ across the two solvents. A solvent
selection for a particular process needs a matched feed and solvent ratio.
Additive dispersion raises calculated water carryover for both solvents and
moves their furfural recoveries further away from the reference values in
this screen. The established VLE and LLE measurements provide the basis
for process design after shortlisting.
[Furfural tie lines](https://trc.nist.gov/ThermoML/10.1016/j.jct.2017.02.016.html)

### Common-feed solvent comparison

An illustrative one-stage contact uses 1 kg of a 5 wt% aqueous furfural
feed and 1 kg of pure solvent at 298.15 K. The calculated water and solvent
crossflows are on a per-kg-aqueous-feed basis. These are exploratory
predictions at an assumed feed and solvent ratio.

| Solvent and model | Furfural recovery to extract | Water in extract (g/kg feed) | Solvent in raffinate (g/kg feed) |
|---|---:|---:|---:|
| 2-MTHF, COSMO-SAC 2010 | 85.7% | 111 | 22.3 |
| CPME, COSMO-SAC 2010 | 78.2% | 17.9 | 5.1 |
| 2-MTHF, with additive dispersion | 84.2% | 253 | 31.1 |
| CPME, with additive dispersion | 74.5% | 67.4 | 9.0 |

Both calculations favor 2-MTHF for single-stage yield and CPME for limiting
water carryover and solvent loss. That trade-off is the process use of this
screen. A recovery and recycle study can compare CPME at a greater solvent
rate or with more stages against the water-removal and solvent-recovery costs
of 2-MTHF. The observed carryover errors in the measured tie-line screen
limit confidence in the magnitudes in this table.
