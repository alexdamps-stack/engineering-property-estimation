# Methanol/water NRTL with Peng–Robinson vapor

The native Rust milestone covers homogeneous liquid and vapor, bubble pressure,
and binary TP flash with at most one liquid. The API fixes the order to
methanol, water. The calculation bounds are 337.69–373.13 K, 20–400 kPa
absolute, and the dilute PR vapor root (`Z ≥ 0.75`). The temperature bounds
are the inferred interval for the existing ChemSep 1 atm pair. Published
measurements here sample 342.41–363.15 K and 101.3–238 kPa.

## Audit and formulation

| Existing path | Real-vapor milestone |
|---|---|
| NRTL-IG uses directed ChemSep NRTL, CoolProp pure-liquid correlations and modified Raoult equilibrium. | Reuses the same NRTL and ancillary data. Native PR76 supplies mixture vapor fugacity and the pure saturated vapor fugacity correction. |
| NRTL-IG pure-liquid calorics use the saturation-pressure slope with ideal vapor. | Anchors each liquid standard to the PR vapor Gibbs energy evaluated on the saturation-pressure correlation. Both phases use the existing NASA7 ideal-gas datum, with pure ideal `h = s = 0` at 298.15 K and 1 bar. |
| NRTL-IG locates TP branches using ideal-vapor bubble and dew pressures. It has PH/PS, saturation and a separate VLLE path. | Solves the two real-vapor fugacity equations on the fixed binary VLE branch and applies the molar lever rule. Reuses the NRTL liquid tangent-plane trials and the inferred-interval warning. |
| The liquid database extends its explicit pair matrix with ChemSep records and reports missing pairs. The flowsheet selection stores NRTL-IG. | Uses the existing methanol/water pair only. The test data contain published observations for validation. The Rust API is outside flowsheet package selection. |

`fᵛᵢ = yᵢ φᵛᵢ p` and `fˡᵢ = xᵢ γᵢ φᵛᵢ(T, pˢᵃᵗᵢ, pure i) pˢᵃᵗᵢ`.
PR uses the largest-volume mechanically stable root, conventional van der
Waals mixing, and an explicit, unfitted `kij = 0` dilute-vapor approximation.
The liquid model omits Poynting and uses pressure-independent liquid Gibbs
energy. Reported liquid volume is the Amagat mixture of pure saturated-liquid
volumes. It is an uncoupled density correlation. Vapor association is outside
the formulation. [Existing NRTL data and equations](a7-status.md)

For each pure liquid, `gˡ(T) = gᵛ(T, pˢᵃᵗ(T))`. The curve derivative gives
`sˡ = sᵛ − vᵛ dpˢᵃᵗ/dT` and `hˡ = hᵛ − T vᵛ dpˢᵃᵗ/dT`. The heat capacity
is the temperature derivative of this enthalpy, using PR volume derivatives
and the first and second saturation-pressure derivatives. The liquid mixes
these reference states with ideal entropy of mixing and NRTL excess
properties. Liquid and vapor Gibbs energies agree at each pure saturation
point.

The solver iterates the normalized incipient vapor at fixed liquid composition
and evaluates the remaining fugacity normalization residual. Bubble pressure
brackets that residual in pressure. TP brackets it in liquid composition
between the pure-component endpoints. It uses the single, methanol-enriching
VLE branch of this binary and rejects an unexpected reversed split. It records
fugacity and component closure and runs finite near-pure TPD trials for each
reported liquid. The branch and trials constitute bounded stability evidence.
A general multicomponent phase-stability search remains a separate capability.

## Published observations

The only fitted liquid interaction parameters are the existing directed
ChemSep/DECHEMA values, `τ₁₂ = −95.13209 K/T`, `τ₂₁ = 398.95345 K/T` and
`α = 0.2999`. Their complete historical fit rows and vapor-correction
convention are unavailable. The measurements below were held out of all
development fits for this milestone. Historical overlap with the ChemSep
regression is unverified. No binary coefficients were added. [Measurement extract](../data/source-extracts/methanol-water-nrtl-pr-validation-v1.json)

Five Sentenac et al. bubble pressures at 363.15 K. The authors report
a pressure accuracy of ±10 kPa. All pressures below are absolute.
[Sentenac et al., Table 2](https://doi.org/10.1021/je970297p)

| Liquid methanol mole fraction | Measured kPa | NRTL-PR kPa | NRTL-IG kPa | NRTL-PR relative error |
|---:|---:|---:|---:|---:|
| 0.1061 | 117 | 111.50 | 112.28 | −4.70% |
| 0.2872 | 153 | 153.43 | 154.53 | +0.28% |
| 0.4980 | 181 | 186.47 | 187.51 | +3.02% |
| 0.6876 | 219 | 212.62 | 213.40 | −2.91% |
| 0.9061 | 238 | 242.51 | 242.80 | +1.89% |

Mean absolute relative bubble-pressure error is **2.56%** for NRTL-PR and
**2.64%** for NRTL-IG. The largest errors are **4.70%** and **4.03%**,
respectively. The real-vapor correction shifts calculated pressures by
0.29–1.10 kPa across these rows.

Four Kurihara et al. tie lines at 101.3 kPa. The feed mole fraction is set to
the midpoint of each measured tie line. Its benchmark mole vapor fraction
is therefore 0.5000 by the lever rule. The measurements are the two phase
compositions, with the vapor fraction derived from them.
[Kurihara et al., Table II](https://doi.org/10.1021/je00011a031)

| T (K) | Feed methanol | Liquid measured / model | Vapor measured / model | Model vapor fraction | Relative vapor-fraction error |
|---:|---:|---:|---:|---:|---:|
| 358.38 | 0.3125 | 0.133 / 0.13546 | 0.492 / 0.48957 | 0.49996 | −0.01% |
| 352.45 | 0.4535 | 0.260 / 0.26040 | 0.647 / 0.63811 | 0.51123 | +2.25% |
| 346.38 | 0.6440 | 0.501 / 0.49094 | 0.787 / 0.77887 | 0.53159 | +6.32% |
| 342.41 | 0.7995 | 0.717 / 0.70371 | 0.882 / 0.87445 | 0.56102 | +12.20% |

Mean absolute relative error is **1.47%** in liquid methanol, **0.94%** in
vapor methanol and **5.19%** in vapor fraction. Two rows exceed 5% relative
error in vapor fraction. The narrower rich-methanol tie line amplifies
composition errors in the lever rule.

## Independent reproduction and remaining gates

Julia 1.11.7 with Clapeyron 0.6.30 evaluates matched PR/NRTL/ancillary
properties and solves both component fugacity equations by two-variable
Newton iteration. It differentiates the liquid caloric curve independently
of the Rust PR derivative assembly. A fresh Julia run reproduced the fixture
byte for byte. The fixture records source, generator and manifest hashes, and
the Rust test verifies them offline. The numerical
budgets follow the existing A7 and PR homogeneous budgets. These are
implementation agreement checks for phase enthalpy, entropy, heat capacity,
volume, and fugacity, alongside the experimental VLE and phase-split evidence.
At 358.38 K and 101.3 kPa, the matched reference gives −38.47146 kJ/mol liquid
and +2.29293 kJ/mol vapor on the common ideal-gas datum. The vapor has
`Z = 0.98782` and an enthalpy departure of −0.10281 kJ/mol from the ideal gas
at the same state and composition. Experimental mixture caloric accuracy
remains unqualified.

```sh
julia --project=validation/julia validation/julia/generate_nrtl_pr.jl --output /tmp/nrtl-pr-candidate.json
cargo test -p thermo-solvers --locked --test nrtl_pr
```

PH with pure and narrow-boiling saturation, broader dew and temperature
saturation coverage, and an engine unit with component and energy closure and
project reload remain package-registration gates. The current model also
needs a qualification basis for richer methanol, pure extrapolation beyond
the stated bounds, and any extension to LLE, VLLE or new components.
[Property-model requirements](property-model-requirements.md)

UNIQUAC should follow with a versioned pure `r,q` set and temperature-dependent
directed interaction parameters. Qualify its excess Gibbs derivatives and fit
VLE and caloric data together before combining it with the same vapor standard
state and broader solver interface. Reserve independent tie lines and caloric
series for validation. UNIFAC should then pin a specific formulation, initially
original UNIFAC or Dortmund UNIFAC with its own parameter release. Store
verified component group assignments and directed group interactions, reject
missing groups or pairs, and qualify held-out mixtures before exposing
selection. Both extensions should share the `gᴱ` derivative contract and the
common real-vapor coupling.
