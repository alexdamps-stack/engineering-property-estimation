# Metal Pall-ring hydraulic measurements (#241)

The public 50 mm metal Pall-ring data support a pressure-drop comparison
through loading at 1.65 bar absolute and a flood-capacity comparison at
1.60 and 11.6 bar absolute. Stichlmair overpredicts the 11.6 bar flood gas
flux by 23–28% on the two documented liquid-load bases. The available
evidence leaves the pressurized pressure-drop curve and the general
predictive envelope open.

## Pressure drop at 1.65 bar absolute

FRI cyclohexane/n-heptane distillation at total reflux, with 50 mm metal
Pall rings and a nominal 1.22 m column diameter. The crosses are earlier FRI
Pall-ring measurements published by Schultes (2001), p. 57, Fig. 1, and
replotted in the 2002 paper, PDF page 5, Fig. 5. The plot reports
\(L/V=1\). The comparison uses representative mid-bed FRI test-system
properties at 1.655 bar from Olujić (2008), p. 44, Table A3b. These are
\(\rho_V=5.44\), \(\rho_L=658\) kg/m³, \(\mu_V=8.33\times10^{-6}\)
and \(\mu_L=2.48\times10^{-4}\) Pa·s. Run-specific properties and the
details of the Pall-ring pressure measurements are absent from the plot.
[Schultes (2001)](https://raschig-usa.com/wp-content/uploads/2020/pdf/RASCHIG%20SUPER-RING%20-%20Researching%20rings.pdf#page=1)
[Schultes (2002)](https://skoge.folk.ntnu.no/prost/proceedings/distillation02/dokument/21-6.pdf#page=5)
[Olujić (2008), Appendix A](https://www.academia.edu/128061943/Standardization_of_Structured_Packing_Efficiency_Measurements)

Read the seven cross centers on the log-log axes in Fig. 5. Calibrate to
\(F_V=1,2\) and \(\Delta p/H=1,10\) mbar/m. Convert mbar/m to Pa/m
by multiplying by 100 and convert each \(F_V\) to gas mass flux as
\(G=F_V\sqrt{\rho_V}\). Set liquid mass flux \(L=G\) at each point.
Use the plotted packed-bed pressure gradient directly, with no gas-head
correction applied in this comparison. The source gives no run-level
measurement uncertainty. The final cross is on the steep loading rise
toward the indicated limit, with no explicit hydraulic-flood label.

Predicted values are in Pa/m, with signed error relative to the plotted
point in parentheses. The Billet–Schultes comparison selects Stichlmair as
its flood criterion and applies the same 0.70 cutoff as the column.

| \(F_V\), Pa½ | Measured | Robbins | Billet–Schultes | Stichlmair | \(G/G_\mathrm{flood}\), Kister–Gill / Stichlmair |
|---:|---:|---:|---:|---:|---:|
| 0.25 | 7.0 | 4.9 (−29%) | 3.3 (−54%) | 3.1 (−56%) | 0.079 / 0.046 |
| 0.49 | 34.5 | 19.7 (−43%) | 12.2 (−65%) | 13.1 (−62%) | 0.159 / 0.104 |
| 0.73 | 55.2 | 45.4 (−18%) | 27.1 (−51%) | 31.8 (−42%) | 0.242 / 0.171 |
| 0.97 | 75.6 | 83.2 (+10%) | 48.5 (−36%) | 60.7 (−20%) | 0.328 / 0.245 |
| 1.44 | 187 | 198 (+6%) | 111 (−41%) | 152 (−19%) | 0.506 / 0.407 |
| 1.82 | 434 | 342 (−21%) | 183 (−58%) | 269 (−38%) | 0.659 / 0.554 |
| 2.18 | 1000 | 549 (−45%) | Above 0.70 | 431 (−57%) | 0.813 / 0.704 |

The 434-to-1000 Pa/m rise occurs over a 20% increase in \(F_V\).
Robbins and Stichlmair underpredict the last point by 45% and 57%,
respectively. Their local fixed-liquid flood criteria still show headroom.
The last-point Billet–Schultes exclusion is close to its nominal cutoff
and depends on the property and digitization basis.

## Flood capacity from Billet’s measurements

Maćkowiak (2010), Fig. 2-4b on p. 39 (PDF page 16), reproduces Billet's
1967 measurements as the checked square for cyclohexane/n-heptane and the
rightmost solid square for isobutane/n-butane. Both are total-reflux
distillation in a 1.2 m column with a 5.5 m bed of 50 mm metal Pall rings
at 6100 rings/m³. Read the marker centers on the logarithmic axes, using
\(X_\mathrm{flood}\,100=10,20\) and \(F^*_{V,\mathrm{flood}}\,100=8,10\)
for calibration. The marker ordinates are about 9.2 and 7.3, respectively.
The plotted data have been reported on the standard packing density basis.
The original run sheets and flood-event definition were unavailable.
[Maćkowiak (2010), Fig. 2-4b](https://beckassets.blob.core.windows.net/product/readingsample/10075882/9783642262067_excerpt_001.pdf#page=16)

Use Table 2-2b, p. 51 (PDF page 28), rows 25 and 26, for densities and
liquid viscosity. The cyclohexane/n-heptane row is labeled 1.69 bar and
serves as the approximate property basis for the figure's 1.60 bar point.
The table leaves both gas viscosities blank. Use the representative
values from Olujić (2008), p. 44, Table A3b (8.33 µPa·s at 1.655 bar)
and p. 46, the isobutane/n-butane table (9.62 µPa·s at 11.4 bar).
[Maćkowiak (2010), Table 2-2b](https://beckassets.blob.core.windows.net/product/readingsample/10075882/9783642262067_excerpt_001.pdf#page=28)
[Olujić (2008), Appendix A](https://www.academia.edu/128061943/Standardization_of_Structured_Packing_Efficiency_Measurements)

Convert the chart ordinate using Eq. (2-15),
\(F_{V,\mathrm{flood}}=F^*_{V,\mathrm{flood}}\sqrt{\rho_L-\rho_V}\),
then \(G_\mathrm{flood}=F_{V,\mathrm{flood}}\sqrt{\rho_V}\). Evaluate
each capacity prediction at the liquid mass flux corresponding to the
measured flood point and hold that flux fixed during the gas-load solve.
At 11.6 bar, the labeled \(L/V=1\) and the tabulated densities give
\(X_\mathrm{flood}=0.260\). The square's abscissa reads about 0.233.
The sensitivity row uses the chart abscissa with the same properties and
ordinate, giving \(L/V\approx0.897\). It is a second interpretation of
the same measurement.

| System and bar abs. | Liquid flux, kg/(m²·s) | Observed flood gas flux, kg/(m²·s) | Kister–Gill | Stichlmair |
|---|---:|---:|---:|---:|
| Cyclohexane/n-heptane, 1.60 | 5.22 | 5.22 | 6.01 (+15%) | 6.90 (+32%) |
| Isobutane/n-butane, 11.6, labeled L/V | 8.74 | 8.74 | 3 bar guard | 10.70 (+23%) |
| Isobutane/n-butane, 11.6, chart X | 7.83 | 8.74 | 3 bar guard | 11.23 (+28%) |

Robbins and Kister–Gill apply their 3 bar absolute guard at 11.6 bar.
The vapor density of 32.2 kg/m³ exceeds the Billet–Schultes 28 kg/m³
drop guard. The implementation offers no Billet–Schultes flood method.
The supplied total-drop and flood-flow inputs still support independent
selection and require a rating for the intended packing, fluids and
loads. See the [rate-based column contract](../../docs/a17-columns-rate-based.md).

In the segment solve, the 3 bar guard uses the hydraulic midpoint and
names the selected method and segment. The 20 bar Fuller guard uses the
bulk vapor outlet at that segment's upper boundary. Billet–Schultes
checks the local vapor density and the selected flood fraction.
Stichlmair evaluates the local film properties and loads and requires
a sub-flood solution for the irrigated drop. The tests at 8 and 19.5 bar
in `flowsheet-project/tests/rate_based_absorber.rs` exercise the coupled
solver with synthetic cases. The measurement comparison takes the phase
properties as inputs.

## Coverage still needed

- A matched wet pressure-drop sweep and flood series above 3 bar for
  the supported 25 or 50 mm metal Pall rings remains unavailable in the
  public sources reviewed. The 11.6 bar flood citation leads to Billet,
  *Recent Investigations of Metal Pall Rings*, Chem. Eng. Prog. 63(9),
  53–65 (1967). Maćkowiak's pressure-drop compilation covers 13–1016 mbar
  for the metal Pall-ring row of Table 4-4b, with data including Billet's
  *Industrielle Destillation* (1973). The 11.6 bar point appears in the
  separate flood chart. Maćkowiak (2018), Table 4, reports stage
  density for the 50 mm rings at 11.4 bar. Table 1 specifies total reflux
  for isobutane/n-butane, a gas capacity factor of 0.85 Pa½, and a
  measured 2.44 theoretical stages per metre (about 0.410 m HETP).
  This is a separation-efficiency reference below loading. The cited
  2014 paper's Fig. 7 compares pressure-drop curves for Super-Ring
  No. 2 with two distributors. The Pall-ring hydraulic comparison
  still needs its own run records and observed flood criterion.
  [Maćkowiak (2010), Fig. 2-4b and Table 4-4b](https://ndl.ethernet.edu.et/bitstream/123456789/23765/1/190.pdf)
  [Maćkowiak (2018), Tables 1 and 4](https://www.aidic.it/cet/18/69/133.pdf)
  [Schultes (2014), Fig. 7](https://doi.org/10.1002/cite.201300166)
- Cai and King, FRI, *Report of Raschig Super-Ring No. 0.3 Test*, April
  1, 2009, gives a matched pressurized campaign for that packing. The
  isobutane/n-butane tests use a 4 ft ID column, 8 ft bed and DT-S
  distributor. Table IV at 11.4 bar and Table V at 6.9 bar contain
  run-level loads, densities and pressure drops. In the SI Table IV,
  low-load run 23507 (p. 104) gives 1.16 mbar/m at a below-bed vapor rate
  of 2.587 kg/s, and flood run 23528 (p. 108) gives 16.26 mbar/m at
  8.324 kg/s. The summary reports total-reflux flood factors \(C_s\)
  of 0.063 and 0.066 m/s at 11.4 and 6.9 bar, respectively. A benchmark
  using these runs needs Super-Ring No. 0.3 hydraulic constants and an
  explicit pressure measurement basis. The Raschig brochure's 6.89 and
  11.4 bar curves refer to a separate Super-Ring No. 2 geometry and the
  brochure reports a plant capacity limit for those tests.
  [FRI report, pp. 1–5 and SI Tables IV–V](https://raschig-usa.com/wp-content/uploads/2020/pdf/RASCHIG%20SUPER-RING%200_3%20-%20FRI%20Test%20Results.pdf)
  [Raschig Super-Ring No. 2 brochure, Fig. 2](https://raschig-usa.com/wp-content/uploads/2020/pdf/Fractionation%20Res%20Ins%20RSR%20Test%20Results%20w%20TM.pdf#page=4)
- Krehenwinkel and Knapp (1987), Chem. Eng. Technol. 10(1), 231–242,
  report pressure-drop and flood experiments up to 100 bar. The original
  run-level tables could not be verified. Maćkowiak (2010), Fig. 4-27 and
  Table 4-4e, identify 112 pressure-drop points at 5–30 bar for 15 mm
  polypropylene Pall rings in methanol/nitrogen. The plotted pressure-drop
  deviations do not give the row-level phase loads needed for this test.
  [Krehenwinkel and Knapp (1987)](https://doi.org/10.1002/ceat.270100128)
  [Maćkowiak (2010), Fig. 4-27 and Table 4-4e](https://ndl.ethernet.edu.et/bitstream/123456789/23765/1/190.pdf)

The data needed to close the hydraulic gap are a same-packing sweep at
known liquid loads through stable, loading and flooded gas rates, with
phase properties, distributor and bed geometry, a flood criterion and
the pressure tap and vapor-head basis. The 11.6 bar Billet run sheets or
a matched independently rated vendor series remain leads. The current
measurements do not qualify the predictive methods for pressurized service.
[Cai and Resetarits (2011), FRI pressure-drop measurement methods](https://doi.org/10.1016/S1004-9541(11)60056-6)

### Other development dependencies

- Dense-gas mixture diffusion needs a documented mapping from local
  \(T,p,\mathbf{y}\) to the correction's reduced variables, composition
  rules for pair or mixture coefficients, and a low-pressure limit check.
  The [dense-gas diffusivity reference](../transport/dense-gas-diffusivity-v1.md)
  compares the Takahashi chart against held-out trace CO₂ measurements in
  pure nitrogen and describes the finite-composition measurements and
  companion properties needed for an end-to-end run above 20 bar.
- For a first structured packing, fix the Mellapak 250Y geometry and
  surface version. Source channel dimensions, corrugation angle, voidage,
  area and surface texture before implementing the Rocha–Bravo–Fair
  hydraulic and transfer equations. Tsai (2010), Table 7.1 and Appendix
  B.3, supplies an independent ambient hydraulic dataset, and Chapter 6
  supplies interfacial-area measurements. A pressurized dataset for the
  same geometry with documented flood observations is a separate need.
  [Rocha–Bravo–Fair hydraulics](https://doi.org/10.1021/ie00016a010)
  [Rocha–Bravo–Fair mass transfer](https://doi.org/10.1021/ie940406i)
  [Tsai measurements](https://sites.utexas.edu/rochelle/wp-content/uploads/sites/3310/2015/02/Mass_Transfer_Area_of_Structured_Packing.pdf)
- Rate-based distillation (#186) needs a bed interface for both
  countercurrent material and enthalpy streams and for pressure at each
  boundary. Couple it to the equilibrium condenser and reboiler and to
  feed and draw locations while the column solves its operating specs.
  Qualify liquid-film diffusivities for two substantial liquid components
  since the absorber's Wilke–Chang basis treats one as a dilute solute.
  Start with a total-reflux binary against independent pressure-drop and
  separation measurements, then add a fed case with material and energy
  closure, segment refinement, and loading and flooding failures. The
  1.65 bar FRI series has companion HETP measurements (Schultes 2001,
  Fig. 2) that could anchor the first calculation if supported phase
  transport and boundary data are established.
  [Schultes (2001), Fig. 2](https://raschig-usa.com/wp-content/uploads/2020/pdf/RASCHIG%20SUPER-RING%20-%20Researching%20rings.pdf#page=2)

## Reproduction

The `flowsheet-core` library tests store readings independently of the
predictions and call the production hydraulic functions directly. The
comparison prints deviations for review and checks the high-pressure
method guards. The hosted Linux and Windows workspace jobs include both
tests in `cargo test --workspace --locked`. This targeted command shows the
comparison tables when run from the repository root.

```sh
cargo test -p flowsheet-core --lib --locked pall_ring_hydraulics -- --show-output
```

The documented numerical tables were calculated from the merged equations
with Python, solving the Stichlmair turning condition in liquid holdup.
The tests print differences against those published measurements without
setting a new model accuracy tolerance.
