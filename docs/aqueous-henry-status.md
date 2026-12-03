# Molecular gas solubility in dilute water

`Aqueous-Henry-IG` is a freshwater property package for low-pressure physical
partitioning. The component roster must include water. The calculation range is
300–320 K and 1–120 kPa absolute. Any reported liquid must contain at least
99 mol% water. The stated range is an implementation domain for a local
constant-slope approximation, with experimental qualification still pending.

| Species | Molecular Henry data in the engine |
|---|---|
| N₂, O₂, CO₂, CO, Ar, H₂, CH₄ | Embedded, usable for molecular phase equilibrium |
| NO, NO₂, N₂O, SO₂ | Embedded, usable for molecular phase equilibrium |
| HCl | Reference-only Marsh and McElroy molecular estimate. Dissociation and disagreement among source values require an electrolyte model for process equilibrium. |
| HF | Reference-only measurement at 298.15 K. The selected row has no temperature slope. |
| SO₃, HBr, HI | Component records available. The selected compilation only offers hydrolysis, composite acid equilibria, or uncertain molecular estimates for these species. The aqueous Henry lookup returns `UnsupportedCapability`. |

NOₓ and SOₓ are reporting groups. The component catalog uses molecular
identifiers. The hydrogen halides are gas components, while the corresponding
ions belong in a reactive liquid model. Values for CO₂, NO₂ and SO₂ describe
dissolved molecules. Total uptake also depends on reaction and speciation,
including pH, NO₂ hydrolysis and bisulfite/sulfite formation. The molecular
package is a physical partitioning baseline for flue gas, and cannot predict
removal performance for a reactive acid-gas scrubber.

## Formulation and available calculations

The vapor is ideal. Water uses the existing CoolProp saturation-pressure
standard. Each solute uses `yᵢp = xᵢHᵢ`, where
`Hᵢ = c_water / Hscpᵢ` in Pa and the concentration-to-mole-fraction conversion
uses the fixed 298.15 K water molar density (997.047 kg/m³ divided by
0.01801528 kg/mol). The Sander records store `Hscp = cᵢ/pᵢ` in mol/(m³ Pa)
and, where available, a slope in K for
`ln(Hscp(T)/Hscp(298.15 K)) = slope × (1/T − 1/298.15 K)`.
The lookup uses a local 278.15–323.15 K window for rows with slopes.

The liquid reference Gibbs energy uses `RT ln(Hᵢ/p°)` for the solutes.
Its derivatives set enthalpy, entropy and heat capacity on the same ideal-gas
caloric reference used by the rest of the activity package. Liquid volume follows
the saturated liquid water correlation. The solver supports TP, PH and PS
flashes, homogeneous vapor and dilute liquid, fugacities, and bubble/dew states
in the declared range. Reactive operations and three-phase flash are unsupported.
No surface tension or liquid transport qualification is provided by this work.

The new pure-component records combine PSRK Revision 4 critical constants and
acentric factors with gas-phase Cantera NASA7 caloric data. Where the source
polynomial starts at 300 K, states below 300 K are outside its caloric domain.
The source polynomial is used for the conventional 298.15 K integration zero.
The cubic packages use explicit interaction parameters and intersect PH/PS
search intervals with the component caloric range. The new constants do not
qualify cubic VLE for these mixtures. Cubic packages with a component outside
the COSTALD roster have no separate engineering liquid-density capability.

## Sources and checks

- [Sander v5.0.0](https://doi.org/10.5194/acp-23-10901-2023) and its
  [SQL release](https://www.henrys-law.org/henry/download.html) are the sources
  for the versioned [Henry extract](../data/source-extracts/aqueous-henry-flue-gas-v1.json).
  Row types and reference keys follow Sander. Duplicate seawater rows are excluded.
- The [component extract](../data/source-extracts/components-flue-gas.provisional.json)
  records pinned PSRK and Cantera sources and CAS-based molecular mass links.
  The [chemicals notice](../data/source-extracts/chemicals-LICENSE.txt) and
  [Cantera notice](../data/source-extracts/Cantera-License.txt) are retained.
- [Project tests](../crates/flowsheet-project/tests/property_models.rs) compare
  molecular partitioning with the Sander equation independently of the solver,
  check component and energy closure, recover a TP state by PH, and reload a saved
  flowsheet. These comparisons establish implementation consistency.
- CLI cases cover a [flue-gas TP flash](../examples/aqueous-henry-flue-gas-tp.json),
  [homogeneous dilute liquid](../examples/aqueous-henry-liquid.json) and
  [reference-only HCl](../examples/aqueous-henry-hcl-reference.json).
