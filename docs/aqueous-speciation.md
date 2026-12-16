# Single-liquid aqueous speciation

The experimental [Aqueous MEA capture property package](aqueous-amine-status.md#package-work)
uses reduced eNRTL speciation in its liquid phase during a flowsheet TP or PH
solve. Its true species are reported on an apparent liquid mole basis.

The explicit aqueous path calls
`thermo_data::aqueous::recognize_aqueous_electrolyte` with apparent
`(ComponentId, mol)` pairs. A feed of known components without a positive salt
trigger returns `Ok(None)`. Water, aqueous-path carbon dioxide and other
ordinary neutral components do not trigger construction. A positive
`sodium-chloride`, `sodium-bicarbonate` or `sodium-carbonate` triggers
construction and requires positive apparent water. Carbon-bearing mappings
then select both carbonate reactions, and every constructed system selects
water dissociation. NaCl maps directly to dissolved sodium and chloride.
Call `assemble_reactive_aqueous_system` to select this same reaction network
explicitly for a water and dissolved CO₂ feed without a salt trigger.

The [versioned extract](../data/source-extracts/aqueous-speciation-v1.json)
contains exact aliases, apparent-to-true coefficients, integer element counts
and charges, and explicit reaction dependencies. The loader checks charge and
element closure of each reaction and mapping. Thermo-data's existing `water`
and `carbon-dioxide` IDs are used for their apparent entries. The salts belong
to the aqueous catalog. True species use `aqueous:` IDs. An alias and its
canonical ID in the same feed are duplicate inputs. Zero amount rows remain in
the apparent feed, and selected species and reactions are sorted independently
by their canonical IDs. The apparent amounts, selected records and dataset
metadata are available from the assembled `AqueousSystem`.

Unknown positive IDs and missing catalog records return `MissingParameter`.
An assembled electrolyte request containing a known neutral without a
supported mapping, a direct true-species input, or a request without apparent
water returns `UnsupportedCapability`.

## Reactive activity provider

Call `thermo_solvers::speciation::speciate_aqueous(system, temperature,
pressure, activity)` with a caller-selected provider. Each `AqueousLiquid`
contains true-species moles per kg of original feed water, a water index, and
solute molalities based on the current water mass. A provider with a
mole-fraction formulation can normalize the true amounts and convert its
activities to the requested standard states. For an activity coefficient
`gamma_x` on a mole-fraction basis, subtract `ln(gamma_x_infinite_dilution)`
and `ln(M_water × 1 mol/kg)` from `ln(x × gamma_x)` for each solute. Return
`AqueousActivities` with dimensionless natural-log solute
activities in species order with water omitted, plus the natural log of
water activity separately. Solute activities use the 1 mol/kg infinite
dilution standard in water and solvent activity uses pure liquid water at
the given state. The provider can return `CalculationError` directly.

The solver closes oxygen through the solvent inventory, carbon through a
partition over the selected carbonate species, and the proton condition
`H - 2 O + 4 C` through a bracketed solve. With sodium and chloride fixed by
the apparent feed, this also enforces electroneutrality. It updates the
activity corrections until every `ln(Q/K)` residual is at most `1e-10`. The
result gives extensive true-species amounts, molalities, activities, mass
action and balance residuals, and iteration count.

## Fully dissociated NaCl with eNRTL

Call `thermo_data::aqueous::recognize_aqueous_enrtl_nacl` on apparent water and
NaCl, then pass the detected system to
`thermo_solvers::speciation::speciate_aqueous_enrtl_nacl`.
The catalog fixes the inventories of H₂O, Na⁺ and Cl⁻ directly from the feed and
retains the mapping and parameter provenance. This published binary
formulation assumes complete dissociation and fixed water inventory, so the
solver evaluates one liquid composition with zero reaction iterations.

The adapter passes true mole fractions to eNRTL in the catalog's species order.
It converts each ion's infinite-dilution mole-fraction activity to the 1 mol/kg
infinite-dilution standard by subtracting `ln(M_water × 1 mol/kg)`. Water activity
uses the pure-liquid water standard directly. The domain is 298.15 K and 101325 Pa
through 6 mol NaCl/kg water. Positive NaCl triggers recognition. The model
evaluator supplies the pure-water limit at zero NaCl.

The reactive NaCl network includes hydrogen and hydroxide in each trial and would
require interaction parameters for those ions. The eNRTL entry points reject
that network, carbonate chemistry, and additional solutes. This boundary also
precludes pH from the binary eNRTL result. [Model formulation and limits](enrtl-status.md)

## Dataset limits

The reactive catalog uses three 25 °C PHREEQC.DAT constants from Parkhurst (1995),
evaluated at 298.15 K and 101325 Pa. The computation accepts up to 1 mol of
total apparent solute per kg of feed water and uses a natural-log hydrogen
molality bracket of `[-42, 3]`. These limits describe the reduced chemical
system. The activity provider can impose tighter bounds. This slice covers
one prescribed liquid with free sodium, chloride, hydrogen ion, hydroxide,
and optional dissolved carbon dioxide, bicarbonate and carbonate. Ion
association with sodium, solids, vapor equilibrium, phase stability and
caloric properties require additional models and data. A successful solve
establishes numerical closure for this chemical system.
[USGS PHREEQC.DAT, Attachment B](https://pubs.usgs.gov/wri/1995/4227/report.pdf#page=144)

The explicit aqueous MEA chemistry dataset also uses
`speciate_aqueous`, with its own standard states, inventory bounds and
activity provider requirements. [MEA dataset and qualification status](aqueous-amine-status.md)

## Reactive CO₂–water TP equilibrium

`thermo_solvers::reactive_co2_water::reactive_co2_water_tp` couples the same
carbonate chemistry to an ideal vapor at 298.15 K and 101325 Pa. It accepts
apparent water and CO₂ in moles and returns apparent phase inventories and,
when liquid is present, true aqueous species and pH. At the bubble and dew
boundaries it omits the zero-amount phase.

The liquid uses ideal molal solute activities and unit water activity. The
water saturation pressure is fixed at 3169.8 Pa. The neutral dissolved CO₂
molality uses the pinned freshwater Henry solubility coefficient, 0.00033
mol/(m³ Pa), divided by the fixed water density of 997.0474 kg/m³. The flash
uses this coefficient for the catalog's neutral CO₂* pool, which includes
hydrated carbonic acid in its effective dissociation constant. The carbonate
solver partitions total dissolved carbon among this pool, bicarbonate and
carbonate. The saturated liquid contains
about 0.03261 mol of apparent CO₂ per kg of apparent water, within the catalog's
1 mol/kg limit.

The independent Decimal fixture covers phase appearance, both pure feeds,
phase amounts and aqueous speciation. [Reference reproduction](../validation/electrolytes/README.md#reactive-co₂water-tp-reference)

## Temperature-dependent reactive CO₂–water TP and PH equilibrium

`reactive_co2_water_thermal_tp` and `reactive_co2_water_ph` solve the
salt-free binary from 288 to 313 K at 101325 Pa. TP accepts temperature,
pressure and apparent feed moles. PH accepts pressure, total enthalpy in
J per apparent feed mole and the same feed amounts. PH brackets the solution
between the feed's two endpoint enthalpies. Both return temperature, phase
inventories, liquid speciation, pH when liquid is present, and phase
enthalpies in J on the feed scale.

The liquid uses ideal molal solute activities with
`ln(a_water) = −M_water Σ m_i`, where the sum runs over all solutes and uses
the current solvent mass. The vapor is ideal. Water transfer uses the
embedded CoolProp saturation pressure and the liquid water activity. Neutral
CO₂* transfer uses the freshwater Henry coefficient above, with the pinned
2300 K temperature slope. The analytical PHREEQC expressions supply the
carbonate equilibrium constants and their derivatives via a separate
[versioned data extract](../data/source-extracts/aqueous-reactive-co2-water-v1.json).
The fixed-state TP API retains its original point constants and unit water
activity.

The enthalpy reference sets the ideal gases to zero at 298.15 K and uses
a zero H⁺ ionic gauge. The water and neutral CO₂* dissolution enthalpies are
derivatives of their phase-transfer standards. Ionic standard enthalpies
follow from the three reaction enthalpies, obtained by differentiating the
same equilibrium constants used for speciation. Phase enthalpy is the sum
over species on that common reference.

The solver APIs have a formulation-matched numerical reference. A comparison
with 14 near-atmospheric measurements found up to 3.03% relative difference
in pressure-normalized liquid uptake. At 298.15 K the model predicts
0.625 kJ/mol less standard dissolution heat release than the calorimetric
reference, outside its reported uncertainty. Flowsheet package selection,
validation of finite-feed duty and extension to salts or MEA remain open.
[Numerical reference reproduction](../validation/electrolytes/README.md#reactive-co₂water-ph-reference) ·
[Experimental comparison](../validation/electrolytes/README.md#comparison-with-measured-co₂-uptake-and-dissolution-heat) ·
[PHREEQC equilibrium constants](https://water.usgs.gov/water-resources/software/PHREEQC/documentation/phreeqc3-html/phreeqc3-50.htm) ·
[CO₂ dissolution calorimetry](https://doi.org/10.1016/0021-9614(78)90029-0)
