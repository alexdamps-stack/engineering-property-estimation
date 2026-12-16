# Petroleum assay characterization and association model scope

## Cubic pseudocomponents and the petroleum fractionator

PR, PR-BM and SRK accept characterized cuts with an explicit, sourced
interaction matrix. A cut carries a representative normal boiling point
and 60/60 °F specific gravity, with optional measured molar mass. The
correlations provide critical properties and ideal-gas heat capacity. Their
declared input ranges are 300–850 K for the representative boiling point,
0.60–1.00 for SG and 70–700 g/mol for molar mass. The cubic package's PH/PS
temperature search is limited to 250–600 K. Assay SG supplies standard liquid
volumes for curve and draw calculations. EOS density and caloric results
remain properties of the selected cubic model. [Pseudo-component model status](pseudo-components-status.md)

The fractionator uses the rigorous MESH column with condenser and reboiler
or stripping steam, liquid side draws, pump-arounds and side strippers. It
reports TBP from the product's standard liquid volume shares and estimates
D86 by inverse API conversion on the pseudo-component basis. Reported
product TBP boundaries are inferred from neighboring pseudo boiling points.
Unequal assay cut widths therefore cannot be recovered exactly by the
product curve. Existing teqp fixtures qualify numerical agreement on
synthetic cases. The free-water overhead requires a qualified wet property
method and coupled organic reflux. Symmetric PR interaction parameters
for hot stripping have given strongly biased cold water/decane mutual
solubilities. [Petroleum column](a17-columns-petroleum.md) · [Decant qualification](petroleum-decant-qualification.md)

## Same-assay benchmark

Use the DOE Big Hill Sweet assay, sample MLI 009 from 1998-05-04. Fractions
2–4 span 175–530 °F (352.59–549.82 K) and represent 38.1 mass % and 40.7
liquid volume % of the published whole assay. This basis excludes the cut
below 175 °F and the heavier cuts. Normalize the individual mass and volume
yield rows over these three fractions separately. Their rounded cumulative
columns differ slightly from sums of the individual rows. The comparison
uses the 5% relative yield target per cut. A 1e-12 relative check verifies
the mass-to-moles-to-mass conversion. [DOE analysis, printed p. 238](https://www.govinfo.gov/content/pkg/CFR-2000-title10-vol4/pdf/CFR-2000-title10-vol4-part625-appA.pdf#page=49) · [Versioned source extract](../data/source-extracts/doe-big-hill-sweet-1998-v1.json)

The original path takes the published volume curve, makes three equal-width
cuts across the same range and uses the published whole-crude UOP K of
11.88. For comparison, distribute volume uniformly inside each resulting
bin, as the petroleum TBP curve does, and rebin the volume, mass and moles
at the published temperatures. The new path uses the published cut limits,
mass yields, SG and molar masses. The volume conversion is proportional
to mass yield divided by SG. The implied moles use the existing
`cut_mole_fractions` path. The DOE assay procedure derives volume yields
from mass and density, so volume agreement checks the basis and the effect
of source rounding. [DOE assay manual, 5th ed.](https://www.spr.doe.gov/reports/docs/CrudeOilAssayManual.pdf)

The source reports molecular weight without a test method on the assay
page. The measured-cut path uses the reported values as inputs.

| Published cut, °F | Published mass % | Original mass % | New mass % | Published vol % | Original vol % | New vol % |
|---|---:|---:|---:|---:|---:|---:|
| 175–250 | 22.5722 | 22.4937 | 22.5722 | 24.0786 | 23.5748 | 24.0009 |
| 250–375 | 37.5328 | 36.4042 | 37.5328 | 37.8378 | 36.8992 | 37.5538 |
| 375–530 | 39.8950 | 41.1021 | 39.8950 | 38.0835 | 39.5260 | 38.4453 |

| Published cut, °F | Published SG | Original SG | Published M, g/mol | Original M, g/mol |
|---|---:|---:|---:|---:|
| 175–250 | 0.7815 | 0.7452 | 133 | 107.19 |
| 250–375 | 0.8305 | 0.7705 | 183 | 128.69 |
| 375–530 | 0.8623 | 0.8121 | 245 | 176.31 |

Original yields are already within 5% relative. The largest errors are
3.03% for mass and 3.79% for volume. Original SG is low by up to 7.22%
and molar mass by up to 29.68%, affecting the mole feed passed to the cubic
model. That property loss motivated a direct measured-cut path. The new
path preserves reported SG, molar mass and normalized mass yields by
construction. Its largest discrepancy against the published volume
fractions is 0.95% relative.

A sensitivity check derived a single Watson K of 11.166 by scaling the
original cut gravities to match the aggregate SG of the same three
published cuts, `sum(mass) / sum(mass / SG)`. The normalized yield
errors are independent of this common scaling. The rebinned molar masses
are still 21.3–31.8% below the reported values, so correcting the bulk
gravity alone does not recover the column's mole feed.

`thermo_data::characterise_assay_cuts` accepts adjacent light-to-heavy
cuts with finite atmospheric-equivalent endpoints and positive mass yields
on a common basis. It represents Tb by each cut midpoint, uses the supplied
SG and uses Riazi–Daubert for molar mass only when a reported value is absent.
It returns `AssayCut` values and validates the existing cubic cut
correlations. The caller passes the resulting `PseudoComponentInput`
values and mole feed to the project as usual. The source cut limits are
available on `AssayCut`, while the saved package stores the representative
properties. Correlation parameters, equation-of-state and caloric model
versions and project serialization follow the existing cubic path. [Offline benchmark and project regression](../crates/flowsheet-project/tests/big_hill_assay.rs)

The project regression feeds the three cuts to a dry PR fractionator at
440 K and 101.325 kPa with four trays, a total condenser, a reflux ratio of
2 and a specified molar distillate fraction of 0.5. It checks component
and energy closure, relative enrichment of the light and heavy cuts, and
save/reload. The solved overhead and bottoms are at 386.29 K and
459.49 K, respectively. The assay supplies the feed characterization evidence. The
column operating point is an integration case with no measured operating
data. Full-crude products, hot/vacuum fractions and wet overhead remain
outside this benchmark. Qualifying industrial product yields requires a
matched plant or pilot material and operating balance with common product
cutpoints or measured curves. Persisting unequal cut limits would let a
subsequent change use them directly in reported TBP curves.

Formatting, workspace Clippy with warnings denied, and the full workspace
test suite passed. The WSL test run reported 1,734 passed and three ignored.
The live standard check under Julia 1.11.7 reproduced all seven locked
Clapeyron fixtures within their existing tolerances.

## CPA for glycol and gas dehydration

- **Available formulation and inputs.** Clapeyron 0.6.30 is already pinned
  under Julia 1.11.7. Its `sCPA` tables contain pure water, TEG (4C) and
  methane rows, plus water and TEG self-association. The default unlike
  table lacks the three ternary pairs. Freeze one published sCPA-SRK
  formulation with its radial-distribution convention, pure constants,
  association sites, cross rule and temperature-dependent binary
  coefficients. Start with the Derawi 4C parameter set used by Trancoso et
  al. (2023). Their Table 2 gives the pure parameters and their Table 4
  gives the binary interactions, including the TEG–water rows continued
  onto the next page. Use the simplified radial-distribution function in
  Eq. 5. The CC BY Qvistgaard et al. (2023) Tables 1–2 also document
  4C/CR-1. Confirm data reuse terms for a committed extract, then
  reproduce the source variant with explicit inputs in Clapeyron before
  translating it to Rust. [Clapeyron 0.6.30](https://github.com/ClapeyronThermo/Clapeyron.jl/releases/tag/v0.6.30) · [Trancoso et al. manuscript](https://backend.orbit.dtu.dk/ws/portalfiles/portal/302532321/Manuscript_File.pdf) · [Qvistgaard et al.](https://backend.orbit.dtu.dk/ws/files/293185696/1_s2.0_S0378381222002795_main.pdf)
- **Bounded first milestone.** Use the 18 measured methane/water/TEG VLE
  states at 6 and 12.5 MPa, approximately 288–323 K and glycol above
  95 wt %. Check vapor water and TEG mole fractions and dissolved methane
  in the glycol liquid for the rows with a reported value. The source's CPA
  AARD is 9–43%, so the available
  fit does not qualify a 5% process claim. Use methane solubility data at
  298–323 K and 0.17–2.5 MPa as a separate transfer screen. Separate
  implementation agreement with Clapeyron from experimental error. Gate a
  flowsheet package on matched-domain stability and TP/PH, independently
  checked enthalpies, and an absorption-stage balance before considering
  regeneration, mixed gases or phase extensions. [Trancoso et al. (2023)](https://orbit.dtu.dk/en/publications/vapor-liquid-equilibrium-measurements-and-cubic-plus-association-/) · [Zvawanda et al. (2024)](https://doi.org/10.1016/j.fluid.2024.114114)
- **Wet gas and decant evidence.** Alassi (2023), Tables 4.5 and 4.21,
  gives MIX 9 at 12 MPa with dry methane/ethane/propane 94.9/4.1/1.0 mol %
  and 64/95/141/206/290 ppm measured water at 273.15/278.15/283.15/288.15/
  293.15 K. The tuned published sCPA-SRK AAD is 2.4%. Table 4.21 leaves
  equilibrium phase unspecified on all five rows. Section 4.4.1 explicitly
  labels MIX 3–7 as vapor–hydrate, with no corresponding MIX 9 statement.
  Keep all five MIX 9 rows pending phase confirmation before using them to
  qualify fluid-only CPA. The locked `sCPA` pure table also lacks ethane.
  Oliveira et al. (2007), Tables 1–2, offer a separate water/defined-alkane
  mutual-solubility screen for a future cold decanter. Their average
  deviations across the n-alkanes are about 26% and 30% for the two
  directions, which does not establish a 5% wet-overhead claim. [Alassi thesis](https://www.ros.hw.ac.uk/bitstream/handle/10399/4943/AlassiA_1123_egisSS.pdf?isAllowed=y&sequence=1) · [Oliveira et al.](https://path.web.ua.pt/file/fluid7633.pdf)

## PC-SAFT for heavy associating mixtures

Clapeyron 0.6.30 supplies versioned PC-SAFT pure, binary and association
tables for defined fluids, independently executable in the locked Julia
environment. Its standard PC-SAFT table includes toluene and n-heptane.
It supplies no assay-independent association parameters for asphaltenes,
resins or generic cubic cuts. The separate polar and critical-point-based
variants require their own parameter sets. Saajanlehto's 2015 thesis gives
an open heavy-oil characterization and hydrogen-solubility reference with
measured density and saturation data. It is suitable for a separate heavy
hydrocarbon comparison. [Clapeyron PC-SAFT tables](https://github.com/ClapeyronThermo/Clapeyron.jl/tree/v0.6.30/database/SAFT/PCSAFT) · [Saajanlehto thesis](https://urn.fi/URN:ISBN:978-952-60-6072-9)

For an explicit association screen, Arya's 2016 thesis, Chapter 5,
defines Fluid 3 as 0.04 wt % asphaltene in a 60/40 mol % toluene/n-heptane
solvent blend, and publishes with-association parameters (Table 5.7) and the
upper onset/bubble pressure comparison during CO₂ addition (Fig. 5.7).
Prioritize a reference-only reproduction of that single model
oil after the glycol work. Freeze the compound mapping, association
conventions and temperature-dependent interactions first. Reproduce the
20 wt % CO₂ fit and use the 10 and 15 wt % rows as transfer checks. Table
5.12 reports mean relative deviations of 16.44% for bubble pressure and
24.80% for upper onset with association across all three CO₂ levels. A
5% onset claim needs stronger held-out evidence. The thesis reports that
the studied models could fit precipitated yield with oil-specific
parameters. A generic
heavy-assay package needs independently tested oil characterization and
association parameters, phase-stability and caloric evidence, and measured
onset or yield cases outside the regression set. [Predictive COSMO solvent
screening](cosmo-sac-status.md) is last in the
follow-on order. [Arya thesis, chapter 5](https://backend.orbit.dtu.dk/ws/files/167237695/PhD_Thesis_Modeling_of_Asphaltene_Systems_with_Association_Models_samlet.pdf#page=95)
