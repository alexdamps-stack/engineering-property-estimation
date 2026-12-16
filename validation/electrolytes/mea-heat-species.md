# Reduced MEA checks against calorimetry and NMR

**Keep the base model for screening.** Separate shifts of the two reaction
constants reduce the average heat error by 0.15 kJ/mol CO₂. They also
increase the error in the fraction of MEA bound as carbamate and lose
two [Moioli pressure comparisons](mea-wagner.md). These observations
give no consistent reason to change the constants.

The [audit](audit-mea-heat-species.py) uses the base formulation and the
two frozen Wagner trials. Neither the heat nor the NMR observations enter
these fits. The underlying [guide parameters](../../data/source-extracts/reduced-mea-capture-screen-v1.md)
already used some literature calorimetry. The comparisons below are
exploratory. No new experimental acceptance tolerance is assigned.

## Heat per addition of CO₂

[Kim, Hoff and Mejdell (2014), §2 and Table A1-1, p. 1455](https://doi.org/10.1016/j.egypro.2014.11.154)
report sequential CO₂ additions in a reaction calorimeter. The audit
uses eleven selected increments from the 30 wt% series. Each increment
starts at the preceding printed loading in the same temperature series.
Use the reported **kJ per mol CO₂** column for the step. The cumulative
kJ per mol MEA column and the earlier Kim and Svendsen measurements
are excluded. The article carries a [CC BY-NC-ND 3.0 notice](https://creativecommons.org/licenses/by-nc-nd/3.0/).
The script identifies the selected numerical observations and the paper
remains external.

Hold water and apparent MEA fixed, adding ideal CO₂ at the liquid
temperature. For positive heat released, calculate
`(H_initial + Δn_CO₂ h_CO₂,gas − H_final) / Δn_CO₂`. The two equilibrium
liquid enthalpies include redistribution of species and changes in
mixing enthalpy. The Python calculation differentiates the extensive
equilibrium Gibbs departure with a centered 0.1 K step at each endpoint.
The native test uses the TP stage enthalpies and the database ideal-gas
enthalpy directly. This checks the sign, feed basis and energy datum.

The source derives CO₂ pressure from the change in total pressure
relative to the initial solvent. Several low-loading differences are
negative. Preserve them in the audit and never use them as absolute
pressures. The individual total pressures are unavailable. Use 210 kPa
absolute, the screening ceiling, for all liquid calculations. Reject a
dose if either endpoint's summed volatile fugacity exceeds that ceiling.
The 393.15 K step from loading 0.25 to 0.33 fails this check in all
three variants. A feasible calculation at the ceiling does not establish
the actual pressure in the cell.

Within this formulation the only explicit pressure contribution to
liquid enthalpy is the CO₂ Poynting term. At fixed endpoint compositions
changing the common pressure across the entire 7–210 kPa range changes
the heat by at most `34 × 10⁻⁶ m³/mol × 203000 Pa = 6.902 J/mol`.
This bound describes the model only. The calculation does not reconstruct
headspace accumulation, evaporation, gas feed conditioning or unrounded
dose sizes.

| Model | Mean absolute heat error, kJ/mol CO₂ | Supported doses |
|---|---:|---:|
| Base | 7.753 | 10/11 |
| Common shift | 7.755 | 10/11 |
| Separate shifts | 7.600 | 10/11 |

The largest base discrepancy is at 313.15 K, loading 0.51 to 0.56.
The model gives 64.71 kJ/mol CO₂ against 48.60 measured. At 393.15 K,
loading 0.16 to 0.25, it gives 89.47 against 100.77. A constant
correction to the heat would move these two errors in opposite directions.

## Species at 313.15 K

[Sadegh (2013), §5.6.3.4, Figure 5-41](https://www.cere.dtu.dk/-/media/centre/cere/publications/phd-thesis/2013/negar_sadegh_2013.pdf#page=141)
replots experimental symbols attributed to [Böttinger, Maiwald and
Hasse (2008)](https://doi.org/10.1016/j.fluid.2007.09.017) at 30 wt% MEA.
Use the concentration identified in the figure. The original run table
and individual pressures have not been verified. This is a secondary
graph comparison. The script checks the thesis file hash, plot bounds,
marker sizes and horizontal alignment before reading centers of the
four series of 13 symbols. It excludes the fitted lines and Figure 5-42.

The model reports true species mole fractions. Compare the circles to
the sum of free and protonated MEA because fast proton exchange prevents
separate quantification. Squares, triangles and diamonds represent
carbamate, bicarbonate and dissolved molecular CO₂ as labeled in the
figure. The reduced model omits carbonate. Treat apparent zeros near the
axis as resolution limited. Liquid speciation is pressure independent
here, but the pressure feasibility check still excludes loadings near
0.683 and 0.762. The same eleven rows remain for each model.

| Model | MEA + MEAH⁺ | Carbamate | Bicarbonate | CO₂ | Carbamate share of total MEA |
|---|---:|---:|---:|---:|---:|
| Base | 0.002262 | 0.001507 | 0.001437 | 0.000108 | 0.721 pp |
| Common shift | 0.002264 | 0.001509 | 0.001442 | 0.000110 | 0.722 pp |
| Separate shifts | 0.002433 | 0.001444 | 0.001509 | 0.000121 | 0.819 pp |

The first four metrics are mean absolute errors in mole fraction.
The last uses carbamate divided by the sum of carbamate and the grouped
amine signal, in percentage points. Retain the plotted values without
forcing closure. The reconstructed CO₂/MEA ratio differs from the
horizontal coordinate by up to 0.039 mol/mol on the supported rows.
Shifting all carbamate marker readings by ±0.0005 mole fraction changes
the base carbamate error from 0.001507 to 0.001188–0.001825. This
sensitivity exceeds the difference between models. It is not a measured
uncertainty. Obtain primary numerical speciation data before regression.

## Replay

The heat calculation uses the Python standard library. The optional
figure reader was tested with pypdfium2 5.13.0. Run from the repository root.

```sh
python3 validation/electrolytes/audit-mea-heat-species.py
curl -fsSL https://www.cere.dtu.dk/-/media/centre/cere/publications/phd-thesis/2013/negar_sadegh_2013.pdf -o sadegh.pdf
python3 validation/electrolytes/audit-mea-heat-species.py --sadegh sadegh.pdf
cargo test --locked -p thermo-solvers --test mea_capture_screen
```

The native tests replay ten heat increments and independently check
the four grouped species at loadings 0.20, 0.46, 0.50 and 0.66. The
0.005% numerical allowance applies to agreement with Python only.
