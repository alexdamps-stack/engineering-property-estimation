# Reactive MEA liquid volume and pressure standard

The bounded flowsheet liquid uses an incompressible apparent-mole volume
fit, in cm³/mol, of the form
`x_water A(T) + x_mea B(T) + x_co2 C + x_water x_mea D(T)`.
The temperature coordinate is `(T - 298.15 K) / 100 K`. The fitted
coefficients are in `thermo_data::reactive_mea::LIQUID_VOLUME_COEFFICIENTS`.

The binary fit used unweighted least squares in molar volume with 125
unloaded rows from Han et al. (2012), ThermoML mixture datasets 4 and 5,
and Amundsen et al. (2009), dataset 4. It included rows with at most
70 wt% MEA on the unloaded water/MEA basis. The CO₂ coefficient used a
zero-intercept fit of the remaining volume residual against apparent
CO₂ mole fraction in 68 Amundsen rows from dataset 6. These rows had
19–44 wt% unloaded MEA and positive loading up to 0.61 mol/mol, using
the reported ThermoML mole fractions directly. Molar volumes were
calculated with molar masses of 18.01528, 61.083, and 44.0095 g/mol.
The source archive labels Han's loaded rows as nominally 30 wt% across
both datasets, while the article identifies several MEA concentrations.
Only the unloaded Han rows enter the regression.

The mean and largest absolute relative density deviations were 0.04%
and 0.15% across the 55 fitted binary rows at 19–41 wt% MEA, and 0.34%
and 0.86% across the 68 fitted ternary rows. Hartono et al. (2014),
ThermoML dataset 1, provided an independent density check. Across 36
held-out rows with T ≥ 303.15 K, unloaded MEA 19–41 wt%, and loading
≤ 0.60, using the reported solvent mass fraction to convert to an
apparent MEA mole fraction, the deviations were 0.64% mean and 1.19%
maximum. The loaded volume increment is temperature independent.
Above the 353.15 K loaded fit limit it is an engineering extension
using the measured unloaded temperature trend. The fit ignores the
density change with pressure from the 101 and 700 kPa source isobars.

The phase Gibbs energy adds `(p - p_sat,water(T)) V(T,x)` per apparent
mole to the original pressure-independent eNRTL and volatility
standards. This supplies `V = ∂g/∂p`, uses the derivative of
`n V` at fixed other inventories for the liquid chemical potentials,
and contributes to entropy and enthalpy through its fixed-pressure
temperature derivative. Because all reactions conserve the apparent
inventories, the pressure term leaves the native speciation equations
unchanged. At the water saturation pressure it preserves the native
liquid fugacities. The pilot calculation still uses its original
molecular CO₂ Poynting term.

The package liquid is limited to 303.15–403.15 K, 7–210 kPa,
20–40 wt% unloaded MEA, and 0–0.60 mol CO₂/mol MEA. The ideal-vapor
handler extends to 283.15 K for amine-free equilibrium vapor,
and for explicit homogeneous vapor evaluations. The results are
experimental; the liquid volume checks quantify density accuracy
for the stated rows and do not qualify bulk equilibrium or calorics.

- [Han et al. ThermoML](https://trc.nist.gov/ThermoML/10.1021/je2010038.html)
- [Amundsen et al. ThermoML](https://trc.nist.gov/ThermoML/10.1021/je900188m.html)
- [Hartono et al. ThermoML](https://trc.nist.gov/ThermoML/10.1021/je401081e.html)
