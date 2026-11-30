# Published finned-bundle reference data (#179)

[The fixture](finned-bundle-v1.json) records paired hydraulic and thermal
observations from two fin families. Each observation keeps the conditions and
results from one published test. The sample covers low, middle, and high
flows for the two inline bundles and all three reported air speeds for one
slit-fin coil. These are reference cases for qualifying a future model.

## Six-row inline G-finned tubes

McIlwain tested square-pitch bundles 1 and 4 with steam in the tubes and air
at nominal atmospheric pressure and 20 °C. The bundles share 25.6 mm OD
tubes, 57.2 mm fin tips, six rows, and 60 mm pitch. The fin frequencies are
433 and 236 fins/m. Table 4.1 gives `f` and Colburn `j` with uncertainties
at each flow. `Re_max = G D_o / μ`, using the mass flux `G` through minimum
free-flow area and the tube OD `D_o`. Equation 3.23 gives
`f = 2 ρ Δp_core / (N_rows G²)`. Its equivalent loss coefficient on the
same velocity basis is `K_core = N_rows f`. Equation 3.21 gives
`j = h Pr^(2/3)/(G c_p)` using the air film coefficient before applying
surface effectiveness. `j` therefore supplies an air-side film reference.
Converting it to effective UA requires the other thermal resistances and
the flow arrangement. [McIlwain (2003), Tables 3.8 and 4.1 and §§3.6, 4.2](https://stax.strath.ac.uk/downloads/xw42n809t?locale=en)

Run the independent geometry and measurement checks with Node.js.

```sh
node validation/heat-transport/check-finned-bundle.mjs
```

The check computes exterior area as the exposed tube cylinder plus two
annular faces and one tip cylinder per fin, using mean fin thickness and
fin count per length. The estimates are 41.75299 and 23.57353 m², which
round to the published 41.75 and 23.57 m². Applying the projected blockage
in Figure 7.17 gives minimum areas of 0.115396 and 0.121116 m² for ideal
uniform in-line rows without bypass. These latter values are geometric
estimates. [McIlwain (2003), Table 3.8 and §7.5.1](https://stax.strath.ac.uk/downloads/xw42n809t?locale=en)

For bundle 1, `K_core` falls from 6.654 ± 0.815 at `Re_max = 4,630` to
3.510 ± 0.158 at `Re_max = 12,540`. For bundle 4 it falls from 3.480 ± 0.425
to 2.406 ± 0.071. The endpoint intervals are disjoint in both cases, so
one constant core loss coefficient cannot cover either full range within
the reported uncertainty. A calibrated fan calculation can still use a
locally supported installed-path coefficient over a narrower range. The
test sections measure bundle pressure loss. Fan rating needs the total
installed-path loss with plenum and discharge effects and any parallel
bypass accounted for. [McIlwain (2003), Table 4.1 and eq. 3.23](https://stax.strath.ac.uk/downloads/xw42n809t?locale=en)

## Three-row wavy slit-fin coil

Santosa et al. report pressure drop and heat rejection on the same rows of
Table 1 for CO₂ gas cooler A. At 1.7 m/s, Test 1 reports 24.1 Pa and
9.4 ± 0.60 kW. The 2.0 and 2.4 m/s rows have different refrigerant inlet
states and mass flows, which the fixture records with each result. The
8 mm round tubes and common wavy slit fins require a different correlation
from the individually finned tubes above. The measured duty represents the
whole coil. The paper's local film coefficients come from CFD and are
separate from the measured pairs in the fixture. [Santosa et al. (2017), Figure 1, Table 1 and §§2, 3.3, 4](https://bura.brunel.ac.uk/bitstream/2438/14097/1/FullText.pdf)

## Qualification gap

- ESDU 86022 is a candidate for turbulent single-phase flow across staggered
  round tubes with solid circular high fins. Its public summary gives
  Reynolds ranges of 2,000–40,000 for heat transfer and 5,000–50,000 for
  pressure drop, along with fin and tube geometry ranges. The inline steam-coil
  cases have a different layout, and both low-flow points also fall below
  the stated pressure range. The wavy slit-fin coil has a different fin
  form. To qualify the ESDU pair, obtain the full equations and worked
  example, then check them against independent staggered solid-fin data
  with known geometry and matched `j` or `Nu` and pressure loss at common
  flow conditions. [ESDU 86022 summary](https://www.esdu.com/cgi-bin/ps.pl?p=esdu_86022a&t=doc)
- For the inline family, McIlwain's §4.3 compares measured `f` and `j` with
  leading correlations. PFR and Weierman gave conservative pressure loss
  for the square-pitch bundles but consistently overpredicted their heat
  transfer. The thesis uses the new inline tests in developing its own
  inline method. Qualifying that method needs held-out inline measurements
  with matching geometry and definitions. To reproduce the selected runs
  in Pa and W, obtain the run-level air mass flux, density, viscosity,
  air and steam state, and heat balance underlying Table 4.1. The tabulated
  nominal inlet conditions and dimensionless results cannot supply all of
  these inputs. [McIlwain (2003), §§4.2–4.3 and Chapter 7](https://stax.strath.ac.uk/downloads/xw42n809t?locale=en)
- Coupling either bundle family to a fan also needs a pressure loss closure
  between the installed fan/system boundaries. For a thermal prediction,
  supply tube-side heat transfer, wall and fin contact resistance, fin
  efficiency, and the appropriate crossflow circuit calculation or
  correction. The published exterior area alone supplies only the area
  term in that calculation.
