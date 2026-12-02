# CO₂–water caloric audit (#286)

The Gibbs–Helmholtz derivative of the deployed IAPWS Henry standard gives
**−19.064 kJ/mol** at 298.15 K. Berg and Vanderzee give **−19.748 ± 0.167 kJ/mol**.
The estimated standard-state and pressure-path effects leave roughly
**0.675 kJ/mol** of the original gap. Weiss's low-pressure correlation gives
**−19.795 kJ/mol** and passes the ambient dissolution enthalpy and heat-capacity
screens. Other caloric checks still gate PH. The audit is independent of the
Rust engine, and its models are evaluated offline.

## Standard-state reconciliation

- **Dissolution observable.** Berg and Vanderzee measured heat of solution
  into excess NaOH and used a Hess cycle and their companion dilution and
  ionization study to reduce the results to dissolution from CO₂ gas to
  non-ionized CO₂(aq) in water. The publisher's primary abstract gives
  `−(4720 ± 40) cal_th/mol`, with `1 cal_th = 4.184 J`. The accessible primary
  abstract supplies the final result and procedure, while the full calorimeter
  reduction remains outside this audit. Carroll et al. print −19.57 kJ/mol
  for Berg and Vanderzee. This audit uses the original value. ATcT v1.222
  also identifies −4.720 kcal/mol and a source record of −4.717 kcal/mol.
  Carroll and ATcT give an additional −19.67 kJ/mol traced to Gill and Wadsö,
  whose paper is titled for oxygen. The audit treats it as a cross-citation
  pending verification of its CO₂ measurement details.
  [Berg and Vanderzee](https://doi.org/10.1016/0021-9614(78)90029-0) ·
  [Companion calibration study](https://doi.org/10.1016/0021-9614(78)90080-0) ·
  [Carroll et al., §3.2](https://srd.nist.gov/jpcrdreprint/1.555900.pdf#page=6) ·
  [ATcT v1.222](https://atct.anl.gov/Thermochemical%20Data/version%201.222/species/?species_number=1889) ·
  [Gill and Wadsö](https://doi.org/10.1016/0021-9614(82)90001-5)

- **Composition scale and hydrated fraction.** G7-04 gives true solute
  `lim(f/x)` at pure-water saturation. On the catalog's `1 mol/kg` scale use
  `f° = H_x M_w (1 mol/kg)`. The conversion and the fixed 1 atm/1 bar pressure
  unit factors change Gibbs and entropy zeros, with zero effect on enthalpy
  because the factors are constant. If the reduced neutral pool includes
  molecular H₂CO₃, its enthalpy differs from strict CO₂(aq) by
  `K_hyd/(1+K_hyd) × ΔH_hyd`. Wang et al. give a 25 °C ratio of about 0.0015
  and a van't Hoff hydration enthalpy near +10 kJ/mol, which implies
  **+15 J/mol** for the pool. This is a scale estimate for the lumped
  convention. Ionic bicarbonate and carbonate are separate reaction products.
  [IAPWS G7-04, §1–2](https://iapws.org/technical-guidance/release/HenGuide) ·
  [Wang et al., Tables 1–2](https://doi.org/10.1021/jp909019u)

- **Pressure path.** For constant partial molar volume `V` at fixed
  composition, add `V[p−p_sat(T)]` to the G7 standard Gibbs energy.
  The resulting enthalpy shift is `V[p−p_sat+T p_sat′]`. At 298.15 K
  with `V_CO₂ = 34.2 cm³/mol`, the total shift from the uncorrected slope to
  1 atm is **+5.28 J/mol**, including about 1.93 J/mol from the moving
  saturation pressure. The shift stays under 23 J/mol at the 100 and 600 kPa
  corners. The pressure derivative of volume has little influence over the
  pressure span. A neglected `dV/dT` of order **23 cm³/(mol K)** would be
  needed to account for the original gap at 1 atm, comparable to the full
  partial molar volume in under two kelvin. The 34.2 value is a near-ambient
  estimate based on experimental values of 33.9 and 34.4 cm³/mol, with
  2 cm³/mol allowance for the measurements and unknown temperature
  dependence. [Harvey et al., Table IV](https://doi.org/10.1007/s10765-005-8099-0)

- **Derivative information in the fits.** Analytic first and second
  derivatives agree with five-point differences of the existing independent
  TP equations within 0.02 J/mol and 0.02 J/(mol K). The G7 source reports
  RMS scatter of 0.0189 in `ln H` over 30 accepted low-temperature CO₂
  points. This statistic describes value residuals. The correlation paper
  supplies no slope covariance for this use. A slope correction closing even
  the original gap while holding `H(298.15 K)` fixed would change `ln H` by
  about 0.0046 across the present 5.05 K window. Its small magnitude compared
  with value scatter explains how substantially different derivatives can
  coexist with close phase compositions. It does not establish a statistical
  uncertainty on the derivative. [Fernández-Prini et al., §§3–5 and Table 4](https://doi.org/10.1063/1.1564818)

## Results against predeclared budgets

The ambient screens are ±334.72 J/mol in dissolution enthalpy and
±14 J/(mol K) in aqueous CO₂ heat capacity. Each allowance is twice
the source's quoted spread. These are engineering screening limits, including
for results whose uncertainty convention is unspecified in the accessible
source. The aqueous heat-capacity measurement by Barbero et al. is
243 ± 7 J/(mol K) as quoted by Carroll et al. It is an ambient scalar
comparison. [Barbero et al.](https://doi.org/10.1139/v83-433) ·
[Carroll et al., p. 1205](https://srd.nist.gov/jpcrdreprint/1.555900.pdf#page=6)

| Equilibrium standard at 298.15 K | Δh of dissolution (kJ/mol) | Aqueous CO₂ Cp (J/(mol K)) | Ambient screen |
|---|---:|---:|---|
| IAPWS G7-04 with constant-volume 1 atm correction | −19.058 | 193.84 | Both fail |
| Carroll Eq. (4), pressure correction omitted as in the fit | −19.426 | 177.66 | Δh passes, Cp fails |
| Weiss Eq. (12), gravimetric zero-salinity form at 1 atm | −19.795 | 231.35 | Both pass |

Weiss corrected Murray–Riley solubility for CO₂ gas nonideality and
dissociation. For its gravimetric `K₀` in mol/(kg atm),
`H_x = 101325 Pa/(M_w K₀)` with unit magnitudes on the stated scales. The kg
of liquid converges to the kg of solvent as concentration tends to zero.
Its pressure reference is 1 atm and its fitted heat capacity follows
from the same temperature-dependent equilibrium constant. This is a viable
paired equilibrium and caloric alternative. Both G7-04 and Weiss use
Murray–Riley data, so agreement in Henry values is partly shared evidence.
At the envelope corners, Weiss with a 34.2 cm³/mol pressure term changes
`H_x` by −0.31% to +0.79% from the current TP standard. In an isolated
liquid-standard substitution that keeps vapor ideal, the two existing
Skylogianni rows stay within 0.22 reported uncertainties of measured
bulk dissolution under the same 1.5 allowance. A coupled humid-gas
qualification still needs both phase compositions. [Weiss, §§2–3](https://doi.org/10.1016/0304-4203(74)90015-2) ·
[Skylogianni et al.](https://doi.org/10.1016/j.jct.2020.106176)

The pure-water Gibbs increment built from `RT ln(p_sat/p°)` and
`V_w[p−p_sat(T)]` uses `V_w` from the IAPWS 298.15 K, 100 kPa density.
Against selected NIST reference-EOS values at the envelope ends, the
constant-volume increment at 600 kPa agrees within **0.120%** in volume
(budget 0.15%) and **1.93 J/(mol K)** in Cp (budget 2). The ideal-vapor
approximation to water's latent heat differs by **77–92 J/mol** (budget 150).
The liquid sensible rise from 298.15 to 303.2 K misses by **−9.19 J/mol**
(budget 5). This identifies a water standard limitation even if the CO₂
transfer standard is replaced. [IAPWS SR6-08](https://iapws.org/technical-guidance/release/LiquidWater) ·
[NIST Chemistry WebBook](https://doi.org/10.18434/T4D303)

For pure CO₂ vapor the ideal model misses low-density volume by up to
**3.14%** (budget 2%) and the 100-to-600 kPa isothermal enthalpy change
by **201–210 J/mol** (budget 50). Weiss's pure CO₂ pressure virial
with `g^R = pB(T)` improves those errors to **0.060%** and **8–11 J/mol**.
That increment derives `V^R = B`, `h^R = p(B−T B′)` and
`ln φ = pB/RT` from the same potential. The comparison qualifies
these pure-component increments at the screened points against the
independent Span–Wagner EOS. These are pure-fluid equation comparisons,
with no observed mixture caloric or volume values implied.
[Weiss, Eqs. (6)–(8)](https://doi.org/10.1016/0304-4203(74)90015-2) ·
[Span and Wagner](https://doi.org/10.1063/1.555991)

## Paired model and remaining PH gate

Use the common engine ideal-gas convention `gᵢ^ig = hᵢ^ig − T sᵢ^ig`,
with NASA7 `hᵢ^ig=sᵢ^ig=0` for pure water and CO₂ vapor at 298.15 K,
100000 Pa. For a low-density gas with all binary virials on the same
temperature basis, its molar Gibbs energy is
`Σᵢ yᵢ gᵢ^ig + RT Σᵢ yᵢ ln(yᵢp/p°) + p B_mix`,
where `B_mix = ΣᵢΣⱼ yᵢ yⱼ Bᵢⱼ(T)`. This yields the vapor fugacities
and the pressure corrections to volume, enthalpy and entropy together.
Qualify `B_CO₂,H₂O(T)` and its temperature derivatives if taking this
route. The published dimer work has an erratum, and the water virial
fit is based mainly on temperatures from about 310 K upward. Another
candidate is the existing native EOS-CG-2021 homogeneous model, which
contains both species. Its current flowsheet temperature envelope starts
at 330 K and its embedded caloric offsets require alignment and an
independent humid-gas comparison before reuse here.
[Wheatley and Harvey](https://doi.org/10.1063/1.3574345) ·
[Erratum](https://doi.org/10.1063/1.4967488) ·
[Harvey and Lemmon](https://doi.org/10.1063/1.1587731) ·
[EOS-CG-2021](https://doi.org/10.1007/s10765-023-03263-6)

For the liquid, a matched water standard needs `g_w° = g_w^ig +
RT ln(f_w,sat^V/p°) + ∫ V_w dp`. Taking saturated vapor fugacity from a
qualified pure-water EOS and integrating the liquid volume from the same
water formulation provides an alternative to the failed sensible-heat
screen. A Weiss CO₂ liquid standard uses the 1 atm `H_x(T)` from the
comparison and the solute volume integral, with the fixed molal scale
factor in `f°`. A Berg-anchored local fit is also possible by fitting
both the level and the first two temperature derivatives of the same
`ln H(T)`. Berg and Barbero would then be calibration points and new
held-out caloric evidence would be required. [IAPWS-95](https://iapws.org/technical-guidance/release/IAPWS-95)

On the present ideal true-species mixing basis, set a charge gauge
`g°_H+=0` and set `ψᵣ = −RT ln Kᵣ` for each catalog reaction as written.
Then `g°_OH = g°_w+ψ_water`,
`g°_CO3 = g°_CO₂+g°_w−ψ_CO₂_association`, and
`g°_HCO3 = g°_CO3+ψ_bicarbonate_association`.
The resulting true-species potential `G_L = Σᵢ nᵢ [gᵢ°+RT ln(aᵢ)]`
gives liquid fugacities and reaction affinities from composition
derivatives. Set `hᵢ° = gᵢ°−T(∂gᵢ°/∂T)_p` and
`Vᵢ° = (∂gᵢ°/∂p)_T`. Sum their extensive contributions over
true species and divide by apparent moles for package properties.
This keeps sensible heat and transfer offsets on one basis and includes
reaction enthalpy once. A temperature-independent ideal mixing term
contributes entropy and zero excess enthalpy. If the pressure-invariant
`Kᵣ` approximation is retained, these equations imply zero reaction
volumes. For example, an evaluated sum of H⁺ and HCO₃⁻ partial volumes
of 24.6 cm³/mol implies roughly −28 cm³/mol for first ionization. That
would shift `ln K₁` by about +0.006 at 600 kPa versus 1 atm. It supplies
a separate pressure sensitivity to qualify when adopting the volume
model. [USGS PHREEQC.DAT](https://pubs.usgs.gov/wri/1995/4227/report.pdf#page=144) ·
[Harvey et al., ionization volumes](https://doi.org/10.1007/s10765-005-8099-0)

**PH and package registration remain disabled.** The next integration
gate is a matched water standard that closes the sensible-rise budget,
a humid vapor free energy with qualified fugacity and caloric derivatives,
and independent in-envelope mixture evidence for the paired potential.
After those pass, test phase-crossing TP-to-PH inversion, component and
energy closure and package/project integration. This audit qualifies
individual increments as recorded above and leaves the native TP
inputs, fixture and budgets intact.

## Data provenance and verification

The input file records the source locators, isolated numerical parameters,
and selected NIST SRD 69 numerical outputs. The WebBook entries are
reference EOS calculations, credited to NIST, retrieved 2026-12-02 and
converted or differenced as stated. Enthalpy comparisons use differences
to cancel the WebBook defaults. The audit retains factual parameter and
benchmark values with attribution. Publisher documents and whole source
tables remain at their sources. [NIST data and SRD terms](https://www.nist.gov/open/copyright-fair-use-and-licensing-statements-srd-data-software-and-technical-series-publications)

AquaSolDB v2.1 indexes gas solubilities and composition observations.
GasBrineBench also indexes solution enthalpy and supplies source records.
Their CC BY 4.0 compilation notices are distinct from the original study
terms. ThermoML provides Koschel et al.'s supercritical CO₂ mixing
calorimetry at higher temperature/pressure than this flash. No source
identified in this screen supplies an in-envelope wet-gas and aqueous
mixture caloric benchmark on matching pressure and composition bases.
[AquaSolDB](https://doi.org/10.5281/zenodo.23470595) ·
[GasBrineBench](https://doi.org/10.5281/zenodo.22834145) ·
[ThermoML Koschel record](https://trc.nist.gov/ThermoML/10.1016/j.fluid.2006.06.006.html)

The audit fixture stores source, script and upstream input hashes and
records passed and failed screening criteria with the original budgets.
Run its checker with Python 3.10+ without network access.

```sh
python3 validation/electrolytes/audit-reactive-co2-water-calorics.py --check
python3 validation/electrolytes/generate-reactive-co2-water-reference.py --check
python3 validation/consolidate-tolerances.py
cargo fmt --all -- --check
cargo test -p thermo-solvers --locked --test reactive_co2_water
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
julia --project=validation/julia -e 'using Pkg; Pkg.instantiate()'
julia --project=validation/julia validation/julia/check.jl
```

The hosted Rust and locked Julia 1.11.7 commands retain the verification
requirements of the preceding native TP commit. This audit adds no runtime
or Rust model data dependencies.
