# Reduced MEA pressure and reaction-constant audit

**Keep the current constants.** Separate adjustments to the carbamate
and bicarbonate equilibrium constants improved the Wagner pressure
comparison and the selected pilot points. They reduced the number of
Moioli observations within the existing allowance from seven to five.
The reduced model remains a screening calculation.

## Data and comparison

[Wagner et al. (2013)](https://doi.org/10.1021/je301030z) measured CO₂
solubility in aqueous MEA at two nominal solvent strengths and three
temperatures. Use the [NIST ThermoML record](https://trc.nist.gov/ThermoML/10.1021/je301030z.html)
and its [data notice](https://www.nist.gov/open/license). The
[audit script](audit-mea-wagner.py) checks the source SHA-256 before
processing it. The data file stays external.

Dataset 2 repeats the 54 high-pressure observations of dataset 1 with
molality and pressure interchanged as input and output. The script
verifies the overlap and excludes these rows. Dataset 2 rows 55–81 and
82–112 are the low-pressure series at nominal 15 and 30 wt% respectively.
For each point, take one kg of water and the recorded molalities of MEA
and CO₂. Calculate unloaded MEA mass fraction as
`0.061083 m_MEA / (1 + 0.061083 m_MEA)` and loading as `m_CO2 / m_MEA`.
Use the individual temperature in K and convert gas CO₂ partial pressure
from kPa to Pa. The uncertainty on the liquid molality in ThermoML is
not an uncertainty on pressure.

Compare the reported partial pressure with the ideal-vapor bubble
calculation at the specified liquid loading. This uses a calculated
total pressure without carrier gas. It does not reconstruct the
experimental headspace. Ten hot points give bubble pressures above
210 kPa and remain excluded for both trials. The table gives signed
mean relative pressure errors for the original constants.

| Nominal temperature | 15 wt% | 30 wt% |
|---|---:|---:|
| 313 K | −17.72% (8/8) | −22.52% (8/8) |
| 353 K | −9.44% (9/9) | +15.41% (11/11) |
| 393 K | −12.53% (4/10) | −3.83% (8/12) |

The sign changes even within the 353 K campaign. Loading ranges also
differ between temperatures. These measurements alone cannot identify
a temperature correction independent of loading and solvent strength.

## Two trials on the same training rows

The [source equations](../../data/source-extracts/reduced-mea-capture-screen-v1.md)
use the pure-liquid MEA reference. The molality conversion terms for
reactions 15 and 17 cancel in the difference, leaving the negative
infinite-dilution log activity coefficient of MEA. Reaction 18 already
uses the mole fraction scale. The trials retain these conventions.

Add constants to the natural logs of the two forward reaction constants
in the order carbamate, bicarbonate. Fit only the 27 supported Wagner
30 wt% points, weighting each row equally. The common shift sets the
mean log pressure ratio to zero. The separate shifts minimize squared
log pressure errors by Gauss–Newton iteration. Each evaluation resolves
the liquid and the pressure correction. Wagner 15 wt% tests transfer
within one laboratory. The [Moioli comparison](../../docs/mixed-enrtl-status.md#measured-pressure-holdout)
uses a separate source and its original row selection and tolerances.
Neither series enters the fits. These are exploratory comparisons.

| Case | Shifts | Wagner 30 wt% | Wagner 15 wt% | Moioli 30 wt% | Moioli within budget |
|---|---|---:|---:|---:|---:|
| Base | 0, 0 | 17.33% | 14.25% | 53.39% | 7/11 |
| Common | −0.03499606, −0.03499606 | 18.33% | 12.53% | 51.73% | 7/11 |
| Separate | +0.05861058, −0.07387015 | 15.80% | 10.75% | 54.36% | 5/11 |

Percentages here are mean absolute relative errors on the same supported
rows for each model. Eight more Moioli rows remain outside the pressure
limits. The two additional misses are Table 3 rows 3 and 8.

## Heat and pilot checks

Constant shifts keep the explicit temperature derivatives of ln K
unchanged. The species amounts and their reaction enthalpy contributions
can still change. The Python calculation takes the temperature derivative
of ln CO₂ fugacity at fixed liquid composition and 102.3 kPa, using
353.15 ± 0.1 K. Multiplying by RT² gives differential heat released
relative to ideal gas. The Rust test independently differentiates
extensive liquid departure enthalpy with respect to apparent CO₂ moles.
The two methods agree for the base model within 0.005%. This checks
internal consistency. The [calorimetry and speciation audit](mea-heat-species.md)
compares the same trial parameters with experimental observations.

| Loading at 30 wt% | Base (kJ/mol CO₂) | Common | Separate |
|---|---:|---:|---:|
| 0.20 | 94.097 | 94.097 | 94.342 |
| 0.40 | 84.759 | 84.751 | 85.816 |
| 0.50 | 58.859 | 58.827 | 58.451 |

The isolated pilot replay used the [documented operating points](../../docs/aqueous-amine-status.md#temperature-specified-shortcut-across-two-pilot-plants).
Mongstad uses the single 37 °C stage with measured reflux. Lysekil
uses two stages with calculated reflux. Each cell gives capture and
reboiler duty in kW.

| Case | Measured | Base | Common | Separate |
|---|---:|---:|---:|---:|
| Mongstad C3-4 | 83.70% / 3323.06 | 84.36% / 3176.96 | 84.64% / 3186.37 | 83.94% / 3178.09 |
| Lysekil A-004f | 88.60% / 119.60 | 90.23% / 122.70 | 90.49% / 123.13 | 89.13% / 121.92 |
| Lysekil C-001a | 61.10% / 81.90 | 66.05% / 85.60 | 66.41% / 86.07 | 64.62% / 84.54 |

The example also runs a two-stage Mongstad variant before reporting
the single-stage result. With the common shift its scaled gas-transfer
residual was 1.54 × 10⁻¹⁰ at the former limit of 80 iterations. It
reached 8.34 × 10⁻¹¹ on iteration 83. The example now permits up to
160 iterations with the same 10⁻¹⁰ stopping criterion and 10⁻⁸
component balance check.

The better pilot agreement for the separate shifts depends on equipment
assumptions. Before changing the model, compare measured carbamate and
bicarbonate fractions at similar temperatures and loadings, alongside
independent differential heats. Those measurements can help distinguish
changes in the reaction split from changes in molecular CO₂ activity.

## Reproduction

From the repository root with Python 3.10 or later, run

```sh
curl -fsSL https://trc.nist.gov/ThermoML/10.1021/je301030z.json -o je301030z.json
python3 validation/electrolytes/audit-mea-wagner.py je301030z.json
cargo test --locked -p thermo-solvers --test mea_capture_screen
cargo run --release --locked -p thermo-solvers --example mea_pilot_shortcut
```

The final command runs the original parameters. To repeat a trial, use
an isolated source copy and add the two tabulated shifts respectively
to `reactions[0][0]` and `reactions[1][0]` immediately after the call to
`reduced_mea_reaction_terms` in `MeaCaptureScreen::liquid_phase`. Preserve
both derivative entries and all stage and balance tolerances. Neither
trial is a selectable property package.
