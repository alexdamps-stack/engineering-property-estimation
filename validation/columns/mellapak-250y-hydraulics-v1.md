# Mellapak 250Y air–water pressure-drop benchmark (#241)

The 1993 Rocha–Bravo–Fair hydraulic correlation reproduces five dry
Mellapak 250Y measurements within 9.7%. With measured liquid hold-up
as an input, it overpredicts the five lower-gas-load irrigated drops
by 31.6–40.8% and underpredicts the two highest included drops by
21.8–22.7%. These comparisons use an independent atmospheric dataset.

## Measurements

Tsai's Table B.9, printed pp. 324–325, identifies the data as
M250Y, SRP 0617, baseline, packing configuration 1. The bed was
3.1 m high in a 0.427 m inside-diameter column. Table 6.1 lists the
standard M250Y geometry with 250 m²/m³ specific area, a 45°
corrugation angle from horizontal, 17 mm channel sides, a 24.1 mm
channel base, an 11.9 mm crimp height, and 0.95 void fraction.
Section 4.2.1 describes wall wipers and 90° rotation between
successive packing elements. The gas was ambient air. The irrigated
baseline used process water under the protocol in §4.2.2.
[Tsai (2010), Fig. 4.6, §§4.2.1–4.2.2, Tables 6.1 and B.9](https://sites.utexas.edu/rochelle/wp-content/uploads/sites/3310/2015/02/Mass_Transfer_Area_of_Structured_Packing.pdf)

The reported gas factor is \(F_G=u_G\sqrt{\rho_G}\) with superficial
velocity \(u_G\). The liquid load is volumetric flow divided by the
empty column cross section. Differential transmitters across the bed
recorded the pressure drop, which the source tabulates per metre of
packing. Hold-up is liquid volume per total packed-bed volume, estimated
from the change in sump inventory with corrections in Eq. 4.9. Baseline
drift in that inventory and liquid in the pressure tap lines were
identified sources of error. Table B.9 gives no run-level uncertainty
for pressure drop or hold-up.
[Tsai (2010), §§4.2.1–4.2.2, 4.2.6 and 7.1](https://sites.utexas.edu/rochelle/wp-content/uploads/sites/3310/2015/02/Mass_Transfer_Area_of_Structured_Packing.pdf)

The selected points cover dry flow, approximately 24.4 m³/(m²·h) of
irrigation, and the sharp increase in drop and hold-up as the gas load
rises. The protocol used approximately 815 Pa/m or higher as a general
near-flood or flood indication. Table B.9 gives no separately identified
flood point for these observations. The table's last point at this
irrigation rate, \(F_G=3.361\) Pa½ and 2089.2 Pa/m, is excluded from
the comparison because applying the stated bed height implies a 6.48 kPa
drop, above the 6.215 kPa high-range transmitter calibration described
in §4.2.1. The two highest included points imply 2.94 and 3.15 kPa.
[Tsai (2010), §§4.2.1–4.2.2 and 7.1, Table B.9](https://sites.utexas.edu/rochelle/wp-content/uploads/sites/3310/2015/02/Mass_Transfer_Area_of_Structured_Packing.pdf)

## Offline comparison

Run from the repository root with Node.js.

~~~sh
node validation/columns/compare-mellapak-250y-hydraulics.mjs
~~~

The script evaluates Rocha, Bravo and Fair (1993), Eqs. 20–23 and 29
in SI. It computes the channel velocity
\(u_{Ge}=u_G/(\varepsilon\sin\alpha)\) and
\(Re_{Ge}=\rho_G u_{Ge}S/\mu_G\), then the dry gradient
\((0.177+88.774/Re_{Ge})\rho_G u_{Ge}^2/S\). The irrigated gradient
equals the dry gradient divided by \([1-(0.614+71.35S)h_L]^5\), where
\(S=0.017\) m and \(h_L\) is the reported fraction after dividing the
percent by 100. This is the measured-hold-up substitution of Tsai
Fig. 7.32 applied to absolute gradients. The calculation uses the
published coefficients without fitting.
[Rocha, Bravo and Fair (1993)](https://doi.org/10.1021/ie00016a010)
[Tsai (2010), Eqs. 3.33–3.37 and Fig. 7.32](https://sites.utexas.edu/rochelle/wp-content/uploads/sites/3310/2015/02/Mass_Transfer_Area_of_Structured_Packing.pdf)

The air properties use nominal 101325 Pa absolute and the arithmetic
mean of the measured inlet and outlet air temperatures. The source
table supplies neither measured absolute pressure nor humidity. Density
uses the ideal-gas law with dry air's specific gas constant, 287.05
J/(kg·K). Viscosity uses the Sutherland coefficients for air
\(\mu_0=1.716\times10^{-5}\) Pa·s, \(T_0=273\) K, and \(C=111\) K.
The comparison uses the tabulated gas factor and pressure gradient
directly. The signed error is \(100[(\Delta p/Z)_\mathrm{calc}/(\Delta
p/Z)_\mathrm{meas}-1]\).
[40 CFR §1066.625, Eq. 1066.625-9 and Table 3](https://www.govinfo.gov/content/pkg/CFR-2020-title40-vol37/pdf/CFR-2020-title40-vol37-sec1066-625.pdf)

| L (m³/m²·h) | F_G (Pa½) | Air in (°C) | Water in (°C) | Air out (°C) | h_L (%) | Measured (Pa/m) | Calculated (Pa/m) | Error (%) |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 0.00 | 0.532 | 24.5 | 25.2 | 25.1 | 0.00 | 9.7 | 10.6 | 9.7 |
| 0.00 | 1.067 | 24.5 | 24.6 | 25.0 | 0.00 | 34.6 | 34.5 | -0.3 |
| 0.00 | 1.783 | 25.2 | 25.0 | 24.9 | 0.00 | 92.4 | 87.1 | -5.7 |
| 0.00 | 2.849 | 28.0 | 25.1 | 25.3 | 0.00 | 222.2 | 209.4 | -5.7 |
| 0.00 | 3.914 | 32.4 | 24.9 | 25.7 | 0.00 | 396.9 | 384.2 | -3.2 |
| 24.45 | 0.530 | 27.0 | 27.2 | 27.0 | 6.17 | 13.7 | 19.3 | 40.8 |
| 24.44 | 1.065 | 27.4 | 27.7 | 27.2 | 6.25 | 45.9 | 63.2 | 37.7 |
| 24.44 | 1.775 | 29.0 | 28.2 | 27.5 | 6.50 | 122.9 | 162.9 | 32.6 |
| 24.43 | 2.126 | 29.7 | 28.1 | 27.5 | 6.68 | 175.9 | 231.9 | 31.8 |
| 24.46 | 2.483 | 31.0 | 28.6 | 27.4 | 6.85 | 239.9 | 315.7 | 31.6 |
| 24.43 | 2.838 | 32.3 | 28.5 | 27.5 | 7.74 | 421.7 | 446.3 | 5.8 |
| 24.44 | 3.194 | 34.7 | 28.5 | 27.4 | 10.31 | 946.8 | 740.1 | -21.8 |
| 24.46 | 3.197 | 31.0 | 24.6 | 26.0 | 10.83 | 1016.8 | 785.6 | -22.7 |

Even with the measured rise in hold-up, the irrigated closure
understates the rise in pressure drop at the highest included loads.
The calculation covers only the pressure-drop equations conditional on
the imposed hold-up. Quantitative flood capacity needs run-level flood
observations and an independently tested predictive hold-up closure.
Pressurized structured packing needs matched measurements on the same
geometry and rate-based distillation also needs separation and energy
balance data for a specified column run.
