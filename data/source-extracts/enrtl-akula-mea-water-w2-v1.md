# MEA–water molecular eNRTL limit, Akula et al. W2

The `akula-mea-water-w2` version `1.0.0` record in `thermo-data` contains
five numerical facts. The interaction form is `τᵢⱼ = Aᵢⱼ + Bᵢⱼ/T` with
temperature in kelvin and constant `α = 0.2`, as used for molecular interactions
in Akula et al. Tables 1 and B3. Table 4 identifies MEA as component 1 and water
as component 2. Written in the engine's water-first order, the directed rows
are water→MEA `A = −0.5897`, `B = 250.6 K` and MEA→water
`A = 1.998`, `B = −1030 K`. These W2 rows originate with Hessen et al.
Both components are solvents with pure-liquid reference states. [Akula et al.,
AIChE Journal 69 (2023), e17935](https://doi.org/10.1002/aic.17935) · [DOE
author manuscript, Table 4](https://www.osti.gov/pages/servlets/purl/1963954#page=28)
· [Hessen et al.](https://doi.org/10.1016/j.ces.2010.03.010)

The model operates from 298.15 to 363.15 K and at nominal 101,325 Pa. This is
an evaluation interval based on the 25 °C mixing-enthalpy and 60/90 °C VLE
examples in Akula's Figures 1 and 2, using the local-composition term's
pressure-independent form. The evidence in this repository is a numerical
implementation comparison. Hessen used Touhara's and Posey's excess enthalpy
in the fit. Akula used Touhara's 298.15 K observations to compare W1–W4 and
select W2. Those series belong to calibration or model selection.

The papers and authors' supplement retain their publisher notices. Only the
small numerical parameter extract and an original implementation of the
equations are included. No facsimile, source code, measured data table or
ternary ionic parameter set is redistributed with this extract.
