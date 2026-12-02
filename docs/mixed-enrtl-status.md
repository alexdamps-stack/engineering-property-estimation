# Mixed-solvent eNRTL equation layer

[Item 81 and the aqueous MEA package](aqueous-amine-status.md) · [#284 activity model](https://github.com/alexdamps-stack/engineering-property-estimation/issues/284) · [#286 reactive flash](https://github.com/alexdamps-stack/engineering-property-estimation/issues/286) · [#287 solvent package](https://github.com/alexdamps-stack/engineering-property-estimation/issues/287)

`thermo_models::MixedEnrtlModel` evaluates one prescribed liquid from normalized
true-species mole fractions and a complete explicit parameter set. It returns
excess Gibbs energy, natural-log activities, and fixed-true-composition excess
enthalpy and heat capacity. It uses Akula et al. Appendix A and the Table 2
interaction structure. The only embedded parameter set is the W2 unloaded
MEA–water molecular limit. It evaluates at 298.15–363.15 K and nominal
101,325 Pa. The multielectrolyte equation tests use synthetic parameters.
[Akula et al., version of record](https://doi.org/10.1002/aic.17935) · [Author
manuscript, including Appendices A–E](https://www.osti.gov/pages/servlets/purl/1963954)
· [W2 source extract](../data/source-extracts/enrtl-akula-mea-water-w2-v1.md)

## Formulation and limits

- Appendix A3 weights true fractions by absolute ionic charge for ions and
  by one for molecules. The molecular, cation and anion neighborhoods use
  the Table 2 Boltzmann and nonrandomness averages. Each directed
  molecule–molecule, molecule–pair and applicable pair–pair row is explicit,
  including pair self nonrandomness. Molecular self energy is structurally
  zero, as is pair self energy. Same-sign ionic neighbors are excluded by
  the local-composition formulation. Missing rows, solvent mass/dielectric/
  density parameters or electrostatic inputs produce `MissingParameter`.
- The local short-range potential uses A2/B9 to reference ions and Henry
  solutes to infinite dilution in pure water. Each solvent uses its pure
  liquid state. The long-range term uses true mole-fraction ionic strength,
  the mass-weighted solvent dielectric, and the solvent-mole-weighted
  molar volume of A4–A9. The Born term shifts the electrostatic reference
  from mixed solvent to water with an explicit prefactor in kelvin.
  At zero ionic strength the active system reduces exactly to the molecular
  potential. Ionic log coefficients at that endpoint are unavailable
  because the proportions of the approaching salts would have to be
  specified. Positive solute-free solvent inventory and an electroneutral
  ionic inventory are required.
- Activities come from differentiating the **extensive** A1 potential at
  fixed T and p. The directional derivatives retain the composition
  dependence of charge fractions in A2/A3, and of the solvent dielectric
  and molar density in PDH and Born. Appendix B6–B8 display local
  derivatives with effective interactions held fixed, B12 omits the
  derivative of the solvent-dependent PDH coefficient, and B1 omits the
  solvent contribution from differentiating the Born potential. This
  implementation follows the potential and its derivatives. Agreement
  with that potential cannot establish equivalence to the activity
  equations used by the authors' fitted ternary calculation.
- For `f = gᴱ/(RT)`, excess enthalpy is `−RT² ∂f/∂T` and excess heat
  capacity is `−R(2T ∂f/∂T + T² ∂²f/∂T²)`. Derivatives use the same
  potential and B14 dielectric correlation throughout. The printed C4–C6
  expansion should be checked against B14 before attempting an independent
  port of its derivative formulas. These fixed-composition excess terms do
  not include standard-state sensible enthalpy, phase transfer or changes
  in reacting species amounts.

Physical ionic mixtures need a parameterization matched to these derivative
conventions and its own pressure, temperature and composition bounds.
For returned aqueous solute activities, `ln a_m = ln a_x − ln(M_water ×
1 mol/kg)` where both scales share an infinite-dilution reference. The
corresponding standard-state conversion is `μ°_x = μ°_m − RT ln(M_water ×
1 mol/kg)`. Pure-solvent MEA also needs the pure-to-dilute standard-state
conversion to enter a uniform molal solute activity basis. The earlier
Sadegh extract has fitted extended UNIQUAC ion standard-state values and
includes hydroxide, hydrogen ion and carbonate. Akula uses pure-solvent
MEA and reduced six-species chemistry in D14–D15, with fitted MEAH⁺ and
MEACOO⁻ standards in Table 6. The standard-state scale conversion does not
reconcile these fits or reaction networks. The shared speciation solver
still requires the earlier chemistry's explicit provider. There is no
Akula adapter, reactive TP/PH implementation or package registration.

## Evidence and bounds of the source audit

| Evidence | Finding and remaining decision |
|---|---|
| Akula manuscript and supplement | OSTI author manuscript 1963954, SHA-256 `2985ed09076512ec4473385507c96adb7cdae3c3db904c24b83c54f84a669142`. Pages 59–82 contain Appendices A–E. The Wiley record lists a separate 320.4 KB supplement and says underlying data came from public domain resources. Public manuscript access and the data-availability statement do not establish redistribution terms for the full article, supplement, fitting files or compiled measurements. Verify the matched fitted implementation or independent solver before importing a full ternary parameter set. [OSTI manuscript](https://www.osti.gov/pages/servlets/purl/1963954) · [Wiley supplement listing](https://doi.org/10.1002/aic.17935) |
| Ternary parameter trace | Table 6 provides the refit carbamate-pair/water directions and the fitted MEAH⁺ and MEACOO⁻ Gibbs, enthalpy and heat-capacity constants. B3 and B4 specify the source defaults and inherited Zhang interactions. B1 lists two MEA dielectric alternatives. D2 lists three aqueous Henry correlations. Confirm the selected rows and any additional overrides against the authors' regression input, the Born prefactor in A10 with the units of the stated radius, and whether the fitted activities include the composition derivatives described above. Resolve the phase standard states, D2–D8 mixed-solvent Henry and pure solvent fugacity paths, D22–D31 formation standard conversions, and E1–E8 caloric bookkeeping as one versioned set. [Tables B3–B4](https://www.osti.gov/pages/servlets/purl/1963954#page=67) · [Table 6](https://www.osti.gov/pages/servlets/purl/1963954#page=34) · [Appendix D](https://www.osti.gov/pages/servlets/purl/1963954#page=72) |
| Fitting versus validation | Akula Table 3 fits 263 partial-pressure rows across Aronu, Hilliard, Jou, Xu and Kim et al. (2014), and 93 absorption-heat rows from Kim et al. (2014) and Kim/Svendsen (2007). The heat sets in the earlier Zhang/Sadegh audit cannot be reclassified as independent for this fit. Akula reports 4.5% pressure MAPE (30 wt%, 40–120 °C, loading 0.003–0.5 mol/mol), plus 5.9% heat MAPE on their reported comparison. Figure 7 compares Böttinger and Jakobsen NMR at 30 wt% and 40 °C without including speciation in regression. Verify the original NMR peak groupings and rights. Keep Moioli's newer CC BY 4.0 pressure series as a held-out candidate. No measured fixture is consumed here because the ternary parameterization and matched phase/caloric calculations are pending. [Table 3](https://www.osti.gov/pages/servlets/purl/1963954#page=26) · [Results and NMR comparison](https://www.osti.gov/pages/servlets/purl/1963954#page=38) · [Moioli](https://doi.org/10.3390/gases6010001) |
| Independent numerical verification | The offline [Decimal generator](../validation/electrolytes/generate-mixed-enrtl-reference.py) evaluates a scalar extensive potential in 55-digit arithmetic and obtains reference derivatives by finite differences. Three W2 cases use the explicit two-molecule reduction. Two synthetic cases exercise two solvents, a Henry solute, two cations including a divalent ion, and two anions. The fixture fixes absolute tolerances of `1e-12` on `gᴱ/(RT)`, `1e-11` on ln coefficients, `1e-7 J/mol` on excess enthalpy and `1e-8 J/(mol K)` on excess heat capacity. The native tests also check Gibbs–Duhem along charge-balanced directions, water and neutral-solvent limits, the trace salt mean coefficient, caloric derivatives and error paths. [Expected values](../validation/fixtures/mixed-enrtl-akula-v1.json) |

The [earlier evidence matrix](aqueous-amine-status.md#evidence-and-gaps)
records Zhang, Mongstad, HS3 Zenodo 10200790 and binary-density/acoustics
Zenodo 17208811. The Zenodo datasets remain methodology and side-property
evidence. The next qualification gate is a matched liquid, vapor,
chemical and caloric parameterization with independent numerical reference
cases and frozen measured holdouts. Integrate and verify TP/PH, phase
appearance, energy/material closure and project reload before exposing a
package. Hosted Rust workspace checks and the Julia 1.11.7 Clapeyron standard
check remain required. [Property model requirements](property-model-requirements.md)
