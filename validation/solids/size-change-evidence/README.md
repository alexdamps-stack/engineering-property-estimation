# Physical evidence for solids size change

## Comparison protocol

The crusher check uses piecewise-linear interpolation in closed-side setting (CSS) independently at each original sieve. CSS 5.9, 7.2, and 8.5 mm are calibration settings; CSS 6.5 and 7.9 mm are held out. The criterion is at most 0.03 absolute error in cumulative mass passing at every sieve at both settings. A three-percentage-point discrepancy is the screening limit for a bounded gradation re-rating and is larger than image reading resolution. It does not represent a published confidence interval.

The granulator check uses the glass-bead batch only. Use the source seed volume and infer an effective count ratio from the measured number-mean diameter at 750 s. Check every other positive-time number-mean diameter, and all positive-time number-based diameter standard deviations, including 750 s. Require absolute errors of at most 25 µm in the mean and 30 µm in the standard deviation. These engineering screening limits exceed the graphical readout resolution and are approximately one tenth of the seed size. The count ratio is inferred under the compact monodisperse model, with no measured outlet count ratio in this dataset.

## Jaw crusher gradation re-rating

The measurements are from Ciężkowski et al., *Materials* 19 (2026), 2366, §2 and Figure 4. The reference feed is Jaźwica dolomite, pre-crushed by impact and screened to 16–25 mm, with approximately 2 kg per test, density about 2.85 g/cm³, and uniaxial compressive strength about 97 MPa. The laboratory double-toggle jaw had straight jaw motion, a 60 × 130 mm inlet, a 175 mm working chamber height, a 5 mm stroke and a 375 rpm shaft. Its fixed set of C45 plates had a 6.5 mm tooth pitch, 4.5 mm tooth height, 90° apex angle and about 44 HRC hardness. Installed motor rating was 1.5 kW. Products were sieved for 10 minutes with a Morek Multiserw Type 1 PzE-3e shaker per EN 933-1:2000. [Ciężkowski et al.](https://doi.org/10.3390/ma19112366)

[Figure 4 pixel readings](dolomite-figure-4.csv) are centers of the five colored curves on the 2817 × 1820 original PNG. The original image SHA-256 is `e49b4d345ee2a022f7be0dc2325754d958c8cef86cca3707420f16f2cc62056d`. The top-left pixel is the origin. The 0 and 1 ordinates are y = 1537 and 170. The six sampled x columns are 508, 705, 1099, 1552, 1887 and 2281. The plotted ordinate is cumulative mass fraction. The point drawn at x = 0 represents the pan in the source plot and is omitted as a physical aperture. Use a pan below 1 mm and an overflow at or above 10 mm. Those two classes and the five intermediate classes sum to one. [Original Figure 4 PNG](https://mdpi-res.com/materials/materials-19-02366/article_deploy/html/images/materials-19-02366-g004.png)

The text describes Figure 4 as replicate means and the curves are labeled “Sample 1.” The plotted 8.5 mm curve agrees with the cumulative sums for Test 1 in [Table 2](dolomite-table-2.csv) within 0.035 percentage points across the six apertures. The CSV retains all ten raw Table 2 replicate columns in the source's row order. For this plot check, sum Test 1 from the 0 label through each matching aperture label and divide by 100. Treat the other curves as individual plotted results with unknown between-run uncertainty. The same-setting Table 2 comparison only checks digitization.

The largest held-out passing errors were **1.60 percentage points at 6.5 mm CSS** and **1.29 at 7.9 mm CSS**. The interpolation is supported within 5.9–8.5 mm CSS at the six reported cuts for the reference feed and crusher above. Each reported fraction is a whole-feed product fraction on the sieve basis. Fixed geometry, feed preparation and speed are part of the calibration. The measurements supply no crusher load, capacity curve, motor draw, size-specific breakage rates, or independently resolved daughter distributions for multiple feed classes.

Select **Calibrated jaw gradation** on the native Crusher and enter the closed-side setting. The project saves the calibration identity `ciezkowski-2026-jazwica-dolomite-jaw-v1` with confirmations that the reference apparatus and feed preparation apply. Connect one flowing dry population with sole constituent ID `jazwica_dolomite`, mesh edges at 16 and 25 mm, and no free carrier. The feed specification requires user-supplied solid caloric data. The rating preserves those stream calorics and uses only the measured gradation. The native mesh records the measured overflow above 10 mm in a single 10–25 mm class, with 25 mm carried over from the upper feed bound.

The existing specified matrix method continues to accept user-supplied parent-to-daughter rows. One whole-feed gradation observation cannot populate other matrix rows. Machine sizing or power would require measured throughput and load data over controlled changes of CSS and feed, plus geometry or scale evidence for sizing a different machine.

## Glass-bead fluidized-bed granulation

The measurements are from Cronin et al., *Powder Technology* 379 (2021), 321–334, §3.2, Table 2a/b, Figures 2a and 3a. The run used a Procept Mini-Airpro batch fluidized bed, a 200 g glass-bead charge, 0.65 m³/min air at 35 °C, and 15 g of a 60% aqueous PEG 1500 binder sprayed over 1500 s. The seed volume in Table 2a is 0.01008 mm³, equivalent to a compact spherical diameter of 268.01 µm. Table 2b reports an initial number concentration of 7.9 × 10⁹ m⁻³ in a fluidized bed volume of 1.57 × 10⁻³ m³. The experiment used 10 g intermediate samples and the whole remaining batch at the end for size measurements with a Retsch Camsizer. The source cites Çatak et al. for equipment and method details. The earlier paper describes a 10 g binder charge, so its outputs are not pooled with the 15 g series. [Cronin et al.](https://doi.org/10.1016/j.powtec.2020.10.083) · [Çatak et al.](https://doi.org/10.1016/j.cej.2010.02.022)

[Experimental marker centers](glass-beads-figures-2a-3a.csv) were read from the upper panels on printed pages 30 and 31 of the [Seville repository manuscript](https://idus.us.es/server/api/core/bitstreams/5f460000-cbf4-4bdc-95fe-c9b09b355453/content), SHA-256 `f9c0eaad57f3fd904baa51c57f66ab4c1380bf6c05991031149cfe9b89560e8a`. Render each PDF page at 144 dpi with its full page box and read the blue circle centers. The mean ordinate maps y = 507 to 0 µm and y = 165 to 900 µm. The standard deviation maps y = 590.5 to 0 µm and y = 165 to 250 µm. Use the stated sampling times. The orange curves are author model outputs and were excluded. The initial markers read about 261 µm and 22 µm. The initial spread is one departure from the simulator's single-diameter seed.

For comparison with the number-based observations, the compact constant-kernel solution has number fraction `r × (1-r)^(k-1)` among surviving particles for a cluster of `k` seeds. Multiplication by cluster diameter and summation gives the arithmetic number mean. The central second moment gives the number-based variance. Use the 750 s measurement only to fit `r = 0.0773413` and effective exposure rate `0.0159063 s⁻¹`. This is a one-point model fit to a diameter measurement. Number count, concentration dependence and kinetics are separate quantities.

The largest held-out error in mean diameter was **68.6 µm at 1500 s**. The largest error in standard deviation was **66.4 µm at 1350 s**. The experiment therefore gives no qualified time range for the constant-kernel implementation. It measures batch size over time for one fixed recipe, with progressive wetting, finite seed spread and potential breakage. Size-based counts calibrated on its measured mean do not establish population count closure. Physical qualification for the existing model needs independent initial and outlet particle counts or sufficiently resolved number PSD with solid-volume or porosity measurements, a narrow dry seed feed and measured size/time at multiple independent conditions with controlled concentration. Hardware design would also need residence-time or bed inventory data and experimentally established throughput, binder and scale dependencies.

## Offline reproduction

From the repository root, run:

```sh
python3 validation/solids/size-change-evidence/check.py
cargo test --locked --offline -p flowsheet-core --lib size_change
cargo test --locked --offline -p flowsheet-project --test jaw_crusher
cargo test --locked --offline -p thermo-desktop --test ui jaw_crusher_ui
```

The Python check returns 1 for the recorded physical granulator rejection and prints each residual. The Rust suite exercises the bounded crusher function against the held-out source observations and retains the synthetic population-balance and matrix-behavior checks.
