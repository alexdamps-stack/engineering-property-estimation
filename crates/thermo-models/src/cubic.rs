use std::cell::RefCell;
use std::f64::consts::SQRT_2;
use std::rc::Rc;
use std::sync::{Arc, Weak};
use thermo_data::{Component, ComponentDatabase, REFERENCE_PRESSURE};
use thermo_types::{
    CalculationError as Error, CaloricReference, Composition, CompositionBasis, DataMetadata,
    InputError, MOLAR_GAS_CONSTANT as R, ModelMetadata, Pressure, Temperature, ValidityStatus,
};

pub const OMEGA_A: f64 = 0.457_235_528_921_382_2;
pub const OMEGA_B: f64 = 0.077_796_073_903_888_46;
const SRK_OMEGA_A: f64 = 0.427_480_233_540_341_4;
const SRK_OMEGA_B: f64 = 0.086_640_349_964_957_72;
/// Temperature envelope of the homogeneous cubic evaluators, in K.
pub const CUBIC_TEMPERATURE_RANGE_K: [f64; 2] = [200.0, 600.0];
/// Pressure part of the homogeneous cubic envelope, in Pa (absolute).
pub const CUBIC_PRESSURE_RANGE_PA: [f64; 2] = [0.01, 100_000_000.0];
/// Temperature envelope of `CubicModel::pressure_derivatives` (K).
pub const MECHANICAL_TEMPERATURE_RANGE_K: [f64; 2] = [100.0, 1000.0];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CubicVariant {
    PengRobinson,
    PengRobinsonBostonMathias,
    SoaveRedlichKwong,
}

impl CubicVariant {
    /// Identifier reported in model provenance.
    pub const fn identifier(self) -> &'static str {
        match self {
            Self::PengRobinson => "PR-exact-1976",
            Self::PengRobinsonBostonMathias => "PR-exact-BM",
            Self::SoaveRedlichKwong => "SRK-1972",
        }
    }

    fn constants(self) -> (f64, f64) {
        match self {
            Self::SoaveRedlichKwong => (SRK_OMEGA_A, SRK_OMEGA_B),
            _ => (OMEGA_A, OMEGA_B),
        }
    }
}

/// Root request by volume, deliberately without a stable-phase assertion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RootSelection {
    SmallestVolume,
    LargestVolume,
    MinimumGibbs,
}

/// All quantities are molar SI unless named otherwise. Vector order matches input.
#[derive(Debug, Clone)]
pub struct HomogeneousState {
    pub temperature_k: f64,
    pub pressure_pa: f64,
    pub compressibility: f64,
    pub molar_volume: f64,
    pub mass_density: f64,
    pub ln_fugacity_coefficients: Vec<f64>,
    /// J/mol relative to ideal gas at the same T,p,x.
    pub residual_enthalpy: f64,
    /// J/(mol K) relative to ideal gas at the same T,p,x.
    pub residual_entropy: f64,
    pub enthalpy: f64,
    pub entropy: f64,
    pub internal_energy: f64,
    pub cp: f64,
    pub cv: f64,
    pub speed_of_sound: f64,
    /// Pa/K at fixed molar volume.
    pub dp_dt: f64,
    /// Pa/(m³/mol) at fixed T.
    pub dp_dv: f64,
    pub model: ModelMetadata,
    pub data: DataMetadata,
    pub caloric_reference: CaloricReference,
    /// Computational envelope only; physical phase validity is unassessed.
    pub validity: ValidityStatus,
    pub selection: RootSelection,
}

/// Volumetric root and fugacity coefficients only; no caloric or stability claim.
#[derive(Debug, Clone)]
pub struct FugacityState {
    pub compressibility: f64,
    /// m³/mol
    pub molar_volume: f64,
    pub ln_fugacity_coefficients: Vec<f64>,
    /// sum x_i ln(phi_i) = g_res/(RT) at this T,p,x.
    pub reduced_residual_gibbs: f64,
    /// Number of roots located at this T,p,x. Cubics: 1 or 3. The polynomial is
    /// negative at Z = B, so an odd number of roots lies above B; coalescent
    /// (double/triple) roots are rejected by `compressibility_roots` instead.
    /// The GERG equilibrium adapter reports sampled exterior roots only.
    pub root_count: usize,
}

#[derive(Debug, Clone)]
pub struct CubicModel {
    variant: CubicVariant,
    fractions: Vec<f64>,
    mixture: Arc<CubicMixture>,
}

/// Immutable data shared by all compositions of the same model.
#[derive(Debug)]
struct CubicMixture {
    components: Vec<Component>,
    kij: Vec<Vec<f64>>,
    bounded_interactions: bool,
    interaction_source: String,
    data: DataMetadata,
}

// Flash iterations change composition while holding temperature fixed.
// Only these pure-species terms are invariant across those iterations.
#[derive(Debug)]
struct TemperatureTerms {
    bi: Vec<f64>,
    g: Vec<f64>,
    dg: Vec<f64>,
    d2g: Vec<f64>,
    bounded_derivatives: bool,
}

struct TemperatureEntry {
    // Weak keeps the allocation address unique without retaining the database.
    mixture: Weak<CubicMixture>,
    variant: CubicVariant,
    kelvin_bits: u64,
    terms: Rc<TemperatureTerms>,
}

thread_local! {
    static LAST_TEMPERATURE: RefCell<Option<TemperatureEntry>> = const { RefCell::new(None) };
}

#[derive(Debug)]
struct Parameters {
    variant: CubicVariant,
    a: f64,
    b: f64,
    terms: Rc<TemperatureTerms>,
    cross: Vec<f64>,
}

impl Parameters {
    fn attraction_denominator(&self, v: f64) -> f64 {
        match self.variant {
            CubicVariant::SoaveRedlichKwong => v * (v + self.b),
            _ => v * v + 2.0 * self.b * v - self.b * self.b,
        }
    }

    fn attraction_integral(&self, v: f64) -> f64 {
        match self.variant {
            CubicVariant::SoaveRedlichKwong => (self.b / v).ln_1p() / self.b,
            _ => {
                // Form the small increment directly to preserve the dilute limit.
                let scale = 2.0 * SQRT_2 * self.b;
                (scale / (v + (1.0 - SQRT_2) * self.b)).ln_1p() / scale
            }
        }
    }
}

impl CubicModel {
    /// Matrix order MUST match composition. No missing-pair defaults are provided.
    pub fn new(
        database: &ComponentDatabase,
        composition: &Composition,
        variant: CubicVariant,
        kij: Vec<Vec<f64>>,
        interaction_source: impl Into<String>,
    ) -> Result<Self, Error> {
        if composition.basis() != CompositionBasis::Mole {
            return Err(Error::UnsupportedCapability(
                "convert mass composition explicitly before EOS evaluation".into(),
            ));
        }
        let components: Vec<_> = composition
            .entries()
            .iter()
            .map(|(id, _)| database.get(id.as_str()).cloned())
            .collect::<Result<_, _>>()?;
        let n = components.len();
        if kij.len() != n || kij.iter().any(|row| row.len() != n) {
            return Err(Error::MissingParameter(
                "complete interaction matrix required".into(),
            ));
        }
        let interaction_source = interaction_source.into();
        if interaction_source.trim().is_empty() {
            return Err(Error::MissingParameter(
                "interaction source or explicit approximation description required".into(),
            ));
        }
        for (i, row) in kij.iter().enumerate() {
            for (j, _) in row.iter().enumerate() {
                if !kij[i][j].is_finite()
                    || kij[i][j] != kij[j][i]
                    || (i == j && kij[i][j] != 0.0)
                    || kij[i][j] >= 1.0
                {
                    return Err(Error::UnsupportedCapability(
                        "kij must be finite, symmetric, <1, with zero diagonal".into(),
                    ));
                }
            }
        }
        Ok(Self {
            variant,
            fractions: composition.entries().iter().map(|(_, x)| *x).collect(),
            mixture: Arc::new(CubicMixture {
                components,
                bounded_interactions: kij.iter().flatten().all(|k| k.abs() <= 1e80),
                kij,
                interaction_source,
                data: database
                    .metadata_for(composition.entries().iter().map(|(id, _)| id.as_str())),
            }),
        })
    }

    pub fn component_ids(&self) -> Vec<&str> {
        self.mixture.components.iter().map(Component::id).collect()
    }

    pub fn metadata(&self) -> ModelMetadata {
        let (omega_a, omega_b) = self.variant.constants();
        ModelMetadata {
            identifier: self.variant.identifier().into(),
            implementation_version: if self.variant == CubicVariant::SoaveRedlichKwong {
                "srk-v1"
            } else {
                "a3-v1"
            }
            .into(),
            formulation: format!(
                "OmegaA={omega_a}; OmegaB={omega_b}; R={R}; quadratic attraction; linear b; no translation; caloric EOS departures at same T,p,x; constant symmetric kij: {}; ordered components={:?}; kij={:?}",
                self.mixture.interaction_source,
                self.component_ids(),
                self.mixture.kij
            ),
        }
    }

    fn parameters(&self, t: f64) -> Result<(Parameters, [f64; 2]), Error> {
        self.mix::<true>(self.temperature_terms(t)?)
    }

    fn isothermal(&self, t: f64) -> Result<Parameters, Error> {
        let terms = self.temperature_terms(t)?;
        // For normalized fractions, each derivative summand is bounded by
        // 32 * (1e80)^3, even before cancellation. Even usize::MAX terms
        // cannot overflow f64. Outside these sufficient bounds keep the
        // original explicit derivative checks, including NaNs.
        if self.mixture.bounded_interactions && terms.bounded_derivatives {
            self.mix::<false>(terms).map(|(par, _)| par)
        } else {
            self.mix::<true>(terms).map(|(par, _)| par)
        }
    }

    fn temperature_terms(&self, t: f64) -> Result<Rc<TemperatureTerms>, Error> {
        let cached = LAST_TEMPERATURE.try_with(|slot| {
            let entry = slot.borrow();
            let entry = entry.as_ref()?;
            (entry.kelvin_bits == t.to_bits()
                && entry.variant == self.variant
                && entry.mixture.as_ptr() == Arc::as_ptr(&self.mixture))
            .then(|| Rc::clone(&entry.terms))
        });
        if let Ok(Some(terms)) = cached {
            return Ok(terms);
        }
        let terms = Rc::new(self.build_temperature_terms(t)?);
        // A thread in teardown can still calculate without a cache.
        let _ = LAST_TEMPERATURE.try_with(|slot| {
            slot.replace(Some(TemperatureEntry {
                mixture: Arc::downgrade(&self.mixture),
                variant: self.variant,
                kelvin_bits: t.to_bits(),
                terms: Rc::clone(&terms),
            }));
        });
        Ok(terms)
    }

    fn build_temperature_terms(&self, t: f64) -> Result<TemperatureTerms, Error> {
        let (omega_a, omega_b) = self.variant.constants();
        let n = self.mixture.components.len();
        let mut bi = Vec::with_capacity(n);
        let mut g = Vec::with_capacity(n);
        let mut dg = Vec::with_capacity(n);
        let mut d2g = Vec::with_capacity(n);
        for c in &self.mixture.components {
            let (alpha, d, d2) = alpha_derivatives(
                self.variant,
                t / c.critical_temperature(),
                c.acentric_factor(),
            )?;
            let ac = omega_a * R * R * c.critical_temperature().powi(2) / c.critical_pressure();
            let tc = c.critical_temperature();
            let root = (ac * alpha).sqrt();
            g.push(root);
            dg.push(ac * d / tc / (2.0 * root));
            d2g.push(
                ac * d2 / (tc * tc) / (2.0 * root)
                    - ac * ac * d * d / (tc * tc) / (4.0 * root.powi(3)),
            );
            bi.push(omega_b * R * tc / c.critical_pressure());
        }
        let bounded_derivatives = g.iter().chain(&dg).chain(&d2g).all(|v| v.abs() <= 1e80);
        Ok(TemperatureTerms {
            bi,
            g,
            dg,
            d2g,
            bounded_derivatives,
        })
    }

    fn mix<const CALORIC: bool>(
        &self,
        terms: Rc<TemperatureTerms>,
    ) -> Result<(Parameters, [f64; 2]), Error> {
        let fractions = &self.fractions;
        let TemperatureTerms { bi, g, dg, d2g, .. } = terms.as_ref();
        let mut a = 0.0;
        let mut da = 0.0;
        let mut d2a = 0.0;
        let mut cross = vec![0.0; g.len()];
        for i in 0..g.len() {
            for j in 0..g.len() {
                let weight = fractions[i] * fractions[j] * (1.0 - self.mixture.kij[i][j]);
                a += weight * g[i] * g[j];
                if CALORIC {
                    da += weight * (dg[i] * g[j] + g[i] * dg[j]);
                    d2a += weight * (d2g[i] * g[j] + 2.0 * dg[i] * dg[j] + g[i] * d2g[j]);
                }
                cross[i] += fractions[j] * (1.0 - self.mixture.kij[i][j]) * g[i] * g[j];
            }
        }
        let b = bi.iter().zip(fractions).map(|(b, x)| b * x).sum();
        if ![a, da, d2a, b].iter().all(|v| v.is_finite()) || a <= 0.0 || b <= 0.0 {
            return Err(Error::NumericalFailure(
                "invalid mixed cubic parameters".into(),
            ));
        }
        Ok((
            Parameters {
                variant: self.variant,
                a,
                b,
                terms,
                cross,
            },
            [da, d2a],
        ))
    }

    fn check_domain(t: f64, p: f64) -> Result<(), Error> {
        let [t_lo, t_hi] = CUBIC_TEMPERATURE_RANGE_K;
        let [p_lo, p_hi] = CUBIC_PRESSURE_RANGE_PA;
        if !(t_lo..=t_hi).contains(&t) || !(p_lo..=p_hi).contains(&p) {
            return Err(Error::OutsideValidityDomain(format!(
                "homogeneous EOS envelope: {t_lo}..={t_hi} K, {p_lo}..={p_hi:e} Pa; no phase/stability qualification"
            )));
        }
        Ok(())
    }

    /// Temperature part of `check_domain`, for T,V entry points without a pressure.
    fn check_temperature(t: f64) -> Result<(), Error> {
        let [lo, hi] = CUBIC_TEMPERATURE_RANGE_K;
        if !(lo..=hi).contains(&t) {
            return Err(Error::OutsideValidityDomain(format!(
                "homogeneous EOS envelope: {lo}..={hi} K; no phase/stability qualification"
            )));
        }
        Ok(())
    }

    /// All admissible real Z roots, in increasing volume order, including unstable roots.
    /// Near-coalescent roots return a diagnostic error instead of an accuracy claim.
    pub fn compressibility_roots(
        &self,
        temperature: Temperature,
        pressure: Pressure,
    ) -> Result<Vec<f64>, Error> {
        let (t, p) = (temperature.value(), pressure.value());
        Self::check_domain(t, p)?;
        let par = self.isothermal(t)?;
        Ok(Self::roots_with(&par, t, p)?.to_vec())
    }

    fn roots_with(par: &Parameters, t: f64, p: f64) -> Result<CubicRoots, Error> {
        let a = par.a * p / (R * t).powi(2);
        let b = par.b * p / (R * t);
        let (c2, c1, c0) = match par.variant {
            CubicVariant::SoaveRedlichKwong => (-1.0, a - b - b * b, -a * b),
            _ => (
                b - 1.0,
                a - 3.0 * b * b - 2.0 * b,
                -a * b + b * b + b.powi(3),
            ),
        };
        let roots = real_roots(c2, c1, c0, b, 128)?;
        if roots.is_empty() {
            return Err(Error::NumericalFailure("no admissible Z > B root".into()));
        }
        Ok(roots)
    }

    /// Evaluate a mechanically stable homogeneous root. MinimumGibbs compares
    /// roots at this composition only, and does not establish mixture stability.
    pub fn evaluate(
        &self,
        temperature: Temperature,
        pressure: Pressure,
        selection: RootSelection,
    ) -> Result<HomogeneousState, Error> {
        let (t, p) = (temperature.value(), pressure.value());
        Self::check_domain(t, p)?;
        let (par, [da, d2a]) = self.parameters(t)?;
        let roots = Self::roots_with(&par, t, p)?;
        if self.variant == CubicVariant::PengRobinsonBostonMathias
            && self
                .mixture
                .components
                .iter()
                .zip(&self.fractions)
                .any(|(c, x)| *x > 0.0 && t == c.critical_temperature())
        {
            return Err(Error::UnsupportedCapability("BM second temperature derivative has one-sided values at T=Tc; cp/cv not defined there".into()));
        }
        let (z, ln_phi) = self.select_root(&roots, selection, &par, t, p);
        let v = z * R * t / p;
        let pv = accepted_root_slope(&par, t, v)?;
        let denom = par.attraction_denominator(v);
        let pt = R / (v - par.b) - da / denom;
        let q = par.attraction_integral(v);
        let hr = R * t * (z - 1.0) + (t * da - par.a) * q;
        let sr = R * (z - par.b * p / (R * t)).ln() + da * q;
        let mut h0 = 0.0;
        let mut s0 = -R * (p / REFERENCE_PRESSURE).ln();
        let mut cp0 = 0.0;
        let mut mass = 0.0;
        for (c, x) in self.mixture.components.iter().zip(&self.fractions) {
            let ideal = c.ideal_gas(temperature)?;
            h0 += x * ideal.enthalpy;
            s0 += x * ideal.entropy;
            if *x > 0.0 {
                s0 -= R * x * x.ln();
            }
            cp0 += x * ideal.heat_capacity;
            mass += x * c.molar_mass().value();
        }
        let cv = cp0 - R + t * d2a * q;
        let cp = cv - t * pt * pt / pv;
        let sound = (-v * v * pv * cp / (mass * cv)).sqrt();
        if cv <= 0.0
            || cp <= 0.0
            || ![hr, sr, h0, s0, cp, cv, sound, pt, pv, mass / v]
                .iter()
                .chain(ln_phi.iter())
                .all(|v| v.is_finite())
        {
            return Err(Error::NumericalFailure(
                "nonfinite or calorically unstable root".into(),
            ));
        }
        Ok(HomogeneousState {
            temperature_k: t,
            pressure_pa: p,
            compressibility: z,
            molar_volume: v,
            mass_density: mass / v,
            ln_fugacity_coefficients: ln_phi,
            residual_enthalpy: hr,
            residual_entropy: sr,
            enthalpy: h0 + hr,
            entropy: s0 + sr,
            internal_energy: h0 + hr - p * v,
            cp,
            cv,
            speed_of_sound: sound,
            dp_dt: pt,
            dp_dv: pv,
            model: self.metadata(),
            data: self.mixture.data.clone(),
            caloric_reference: Self::caloric_reference(),
            validity: ValidityStatus::Unassessed,
            selection,
        })
    }

    /// Caloric reference shared by the cubic variants.
    pub fn caloric_reference() -> CaloricReference {
        crate::ideal_gas_caloric_reference()
    }

    /// The same model and interactions at another mole-fraction vector in model order.
    /// Fractions must be finite, nonnegative and sum to one within 1e-10; zero entries
    /// keep the component present at infinite dilution for fugacity evaluation.
    pub fn with_fractions(&self, fractions: &[f64]) -> Result<Self, Error> {
        if fractions.len() != self.mixture.components.len() {
            return Err(InputError::ComponentMismatch.into());
        }
        if fractions.iter().any(|x| !x.is_finite()) {
            return Err(InputError::NonFinite("mole fraction").into());
        }
        if fractions.iter().any(|x| *x < 0.0) {
            return Err(InputError::Negative("mole fraction").into());
        }
        if (fractions.iter().sum::<f64>() - 1.0).abs() > 1e-10 {
            return Err(InputError::NotNormalized.into());
        }
        Ok(Self {
            variant: self.variant,
            fractions: fractions.to_vec(),
            mixture: Arc::clone(&self.mixture),
        })
    }

    pub fn components(&self) -> &[Component] {
        &self.mixture.components
    }

    /// Common temperature range of the EOS and the roster's ideal-gas data.
    pub fn caloric_temperature_range(&self) -> [f64; 2] {
        self.components()
            .iter()
            .fold(CUBIC_TEMPERATURE_RANGE_K, |[lo, hi], component| {
                let [minimum, maximum] = component.ideal_gas_temperature_range();
                [lo.max(minimum), hi.min(maximum)]
            })
    }

    /// Mole fractions in model order.
    pub fn fractions(&self) -> &[f64] {
        &self.fractions
    }

    pub fn variant(&self) -> CubicVariant {
        self.variant
    }

    /// Constant binary interaction matrix in component order.
    pub fn binary_interactions(&self) -> &[Vec<f64>] {
        &self.mixture.kij
    }

    pub fn binary_interaction_source(&self) -> &str {
        &self.mixture.interaction_source
    }

    /// Mixture covolume b in m³/mol at the model fractions (temperature independent).
    pub fn covolume(&self) -> f64 {
        let (_, omega_b) = self.variant.constants();
        self.mixture
            .components
            .iter()
            .zip(&self.fractions)
            .map(|(c, x)| x * omega_b * R * c.critical_temperature() / c.critical_pressure())
            .sum()
    }

    /// Z and ln(phi) of the requested root, without caloric evaluation. Intended for
    /// stability and flash iterations. MinimumGibbs compares roots at this composition
    /// only. The selected root must pass the same mechanical acceptance test as
    /// `evaluate` (see `accepted_root_slope`), so a flash cannot converge on a root
    /// that `evaluate` would refuse on mechanical grounds.
    pub fn ln_fugacity(
        &self,
        temperature: Temperature,
        pressure: Pressure,
        selection: RootSelection,
    ) -> Result<FugacityState, Error> {
        let (t, p) = (temperature.value(), pressure.value());
        Self::check_domain(t, p)?;
        let par = self.isothermal(t)?;
        let roots = Self::roots_with(&par, t, p)?;
        let (z, ln_fugacity_coefficients) = self.select_root(&roots, selection, &par, t, p);
        let v = z * R * t / p;
        accepted_root_slope(&par, t, v)?;
        if !ln_fugacity_coefficients.iter().all(|v| v.is_finite()) {
            return Err(Error::NumericalFailure("nonfinite ln(phi)".into()));
        }
        Ok(FugacityState {
            compressibility: z,
            molar_volume: v,
            root_count: roots.len(),
            reduced_residual_gibbs: self.reduced_residual_gibbs(&ln_fugacity_coefficients),
            ln_fugacity_coefficients,
        })
    }

    /// Jacobian of ln φ on a mechanically stable root at fixed T and p.
    /// Row i, column j differentiates in the mole-fraction direction e_j - x.
    /// This equals n_total times the derivative with respect to n_j at fixed
    /// amounts of the other components. At zero x_j it is a one-sided limit.
    ///
    /// For minimum Gibbs selection this is the local derivative of the
    /// selected branch. A change of branch need not be differentiable.
    pub fn ln_fugacity_composition_derivatives(
        &self,
        temperature: Temperature,
        pressure: Pressure,
        selection: RootSelection,
    ) -> Result<Vec<Vec<f64>>, Error> {
        let (par, v, pv, _) = self.derivative_root(temperature, pressure, selection)?;
        self.composition_derivatives_at_root(&par, temperature.value(), pressure.value(), v, pv)
    }

    /// Same composition Jacobian at a previously evaluated local root.
    /// The caller must pass the root at this composition, temperature and
    /// pressure. The volume must satisfy the EOS and mechanical acceptance.
    pub fn ln_fugacity_composition_derivatives_at_volume(
        &self,
        temperature: Temperature,
        pressure: Pressure,
        molar_volume: f64,
    ) -> Result<Vec<Vec<f64>>, Error> {
        let (t, p) = (temperature.value(), pressure.value());
        Self::check_domain(t, p)?;
        let par = self.isothermal(t)?;
        let v = molar_volume;
        if !v.is_finite() || v <= par.b {
            return Err(InputError::NotPositive("molar volume minus b").into());
        }
        let repulsion = R * t / (v - par.b);
        let attraction = par.a / par.attraction_denominator(v);
        if (repulsion - attraction - p).abs() > 1e-8 * repulsion.abs().max(p) {
            return Err(Error::NumericalFailure(
                "volume does not satisfy the cubic EOS".into(),
            ));
        }
        let pv = accepted_root_slope(&par, t, v)?;
        self.composition_derivatives_at_root(&par, t, p, v, pv)
    }

    /// Temperature derivative of ln φ on the selected root at fixed p and x.
    pub fn ln_fugacity_temperature_derivatives(
        &self,
        temperature: Temperature,
        pressure: Pressure,
        selection: RootSelection,
    ) -> Result<Vec<f64>, Error> {
        let (par, v, pv, da) = self.derivative_root(temperature, pressure, selection)?;
        self.temperature_derivatives_at_root(&par, da, temperature.value(), pressure.value(), v, pv)
    }

    /// Composition derivatives of ln φ and molar enthalpy in the e_j - x
    /// basis at fixed T and p.
    pub fn phase_composition_derivatives(
        &self,
        temperature: Temperature,
        pressure: Pressure,
        selection: RootSelection,
    ) -> Result<crate::PhaseCompositionDerivatives, Error> {
        let (par, v, pv, da) = self.derivative_root(temperature, pressure, selection)?;
        let t = temperature.value();
        let p = pressure.value();
        let ln_fugacity = self.composition_derivatives_at_root(&par, t, p, v, pv)?;
        // Gibbs–Helmholtz gives the residual partial molar enthalpies.
        let partial_h = self
            .temperature_derivatives_at_root(&par, da, t, p, v, pv)?
            .into_iter()
            .zip(&self.mixture.components)
            .map(|(slope, component)| {
                Ok(component.ideal_gas(temperature)?.enthalpy - R * t * t * slope)
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let h: f64 = partial_h
            .iter()
            .zip(&self.fractions)
            .map(|(h, x)| h * x)
            .sum();
        let enthalpy: Vec<_> = partial_h.iter().map(|hi| hi - h).collect();
        check_derivatives(enthalpy.iter().copied())?;
        Ok(crate::PhaseCompositionDerivatives {
            ln_fugacity,
            enthalpy,
        })
    }

    fn derivative_root(
        &self,
        temperature: Temperature,
        pressure: Pressure,
        selection: RootSelection,
    ) -> Result<(Parameters, f64, f64, f64), Error> {
        let (t, p) = (temperature.value(), pressure.value());
        Self::check_domain(t, p)?;
        let (par, [da, _]) = self.parameters(t)?;
        let roots = Self::roots_with(&par, t, p)?;
        let z = match selection {
            RootSelection::SmallestVolume => roots[0],
            RootSelection::LargestVolume => roots[roots.len() - 1],
            RootSelection::MinimumGibbs if roots.len() == 1 => roots[0],
            RootSelection::MinimumGibbs => self.select_root(&roots, selection, &par, t, p).0,
        };
        let v = z * R * t / p;
        let pv = accepted_root_slope(&par, t, v)?;
        Ok((par, v, pv, da))
    }

    fn composition_derivatives_at_root(
        &self,
        par: &Parameters,
        t: f64,
        p: f64,
        v: f64,
        pv: f64,
    ) -> Result<Vec<Vec<f64>>, Error> {
        let n = self.fractions.len();
        let rt = R * t;
        let denom = par.attraction_denominator(v);
        let q = par.attraction_integral(v);
        let z = p * v / rt;
        let denom_b = match par.variant {
            CubicVariant::SoaveRedlichKwong => v,
            _ => 2.0 * (v - par.b),
        };
        let pressure_b = rt / (v - par.b).powi(2) + par.a * denom_b / denom.powi(2);
        let mut jacobian = vec![vec![0.0; n]; n];
        for j in 0..n {
            let db = par.terms.bi[j] - par.b;
            let da = 2.0 * (par.cross[j] - par.a);
            // Implicit root sensitivity from p(T, v, x) = p_spec. The
            // attraction integral is homogeneous of degree -1 in (v,b).
            let dv = (da / denom - pressure_b * db) / pv;
            let dz = p * dv / rt;
            let dq = -dv / denom + (v / denom - q) * (db / par.b);
            let log_free_volume_slope = (dv - db) / (v - par.b);
            for (i, row) in jacobian.iter_mut().enumerate() {
                let bi_over_b = par.terms.bi[i] / par.b;
                let db_ratio = -bi_over_b * db / par.b;
                let dcross =
                    (1.0 - self.mixture.kij[i][j]) * par.terms.g[i] * par.terms.g[j] - par.cross[i];
                let attraction = 2.0 * par.cross[i] - par.a * bi_over_b;
                let d_attraction = 2.0 * dcross - da * bi_over_b - par.a * db_ratio;
                row[j] = db_ratio * (z - 1.0) + bi_over_b * dz
                    - log_free_volume_slope
                    - (d_attraction * q + attraction * dq) / rt;
            }
        }
        check_derivatives(jacobian.iter().flatten().copied())?;
        Ok(jacobian)
    }

    fn temperature_derivatives_at_root(
        &self,
        par: &Parameters,
        da: f64,
        t: f64,
        p: f64,
        v: f64,
        pv: f64,
    ) -> Result<Vec<f64>, Error> {
        let rt = R * t;
        let denom = par.attraction_denominator(v);
        let q = par.attraction_integral(v);
        let dv = -(R / (v - par.b) - da / denom) / pv;
        let dz = p * (dv - v / t) / rt;
        let dq_over_rt = (-dv / denom - q / t) / rt;
        let log_free_volume_slope = dv / (v - par.b) - 1.0 / t;
        let derivatives = (0..self.fractions.len())
            .map(|i| {
                let d_cross: f64 = self
                    .fractions
                    .iter()
                    .enumerate()
                    .map(|(j, x)| {
                        x * (1.0 - self.mixture.kij[i][j])
                            * (par.terms.dg[i] * par.terms.g[j] + par.terms.g[i] * par.terms.dg[j])
                    })
                    .sum();
                let bi_over_b = par.terms.bi[i] / par.b;
                bi_over_b * dz
                    - log_free_volume_slope
                    - (2.0 * d_cross - da * bi_over_b) * q / rt
                    - (2.0 * par.cross[i] - par.a * bi_over_b) * dq_over_rt
            })
            .collect::<Vec<_>>();
        check_derivatives(derivatives.iter().copied())?;
        Ok(derivatives)
    }

    fn reduced_residual_gibbs(&self, ln_phi: &[f64]) -> f64 {
        ln_phi.iter().zip(&self.fractions).map(|(l, x)| l * x).sum()
    }

    /// The requested root and its ln(phi) vector. For `MinimumGibbs`, ln(phi) is
    /// computed once per root rather than once per comparison.
    fn select_root(
        &self,
        roots: &[f64],
        selection: RootSelection,
        par: &Parameters,
        t: f64,
        p: f64,
    ) -> (f64, Vec<f64>) {
        let z = match selection {
            RootSelection::SmallestVolume => roots[0],
            RootSelection::LargestVolume => roots[roots.len() - 1],
            RootSelection::MinimumGibbs if roots.len() == 1 => roots[0],
            RootSelection::MinimumGibbs => {
                let mut best: Option<(f64, Vec<f64>, f64)> = None;
                for &z in roots {
                    let phi = ln_phi(par, t, p, z);
                    let g = self.reduced_residual_gibbs(&phi);
                    if best.as_ref().is_none_or(|(_, _, b)| g.total_cmp(b).is_lt()) {
                        best = Some((z, phi, g));
                    }
                }
                let (z, phi, _) = best.expect("compressibility_roots returns at least one root");
                return (z, phi);
            }
        };
        (z, ln_phi(par, t, p, z))
    }

    /// EOS pressure and first/second volume derivatives; useful for critical constraints.
    ///
    /// The temperature envelope (`MECHANICAL_TEMPERATURE_RANGE_K`, 100..=1000 K) is
    /// deliberately wider than the 200..=600 K homogeneous T,p envelope of `evaluate`:
    /// these are purely volumetric derivatives at a given V, with no pressure bound and
    /// no caloric (NASA7) evaluation, and are used for pure critical-point constraints
    /// (e.g. water, Tc = 647 K) and spinodal searches. They make no phase claim.
    pub fn pressure_derivatives(
        &self,
        temperature: Temperature,
        molar_volume: f64,
    ) -> Result<(f64, f64, f64), Error> {
        let [lo, hi] = MECHANICAL_TEMPERATURE_RANGE_K;
        if !(lo..=hi).contains(&temperature.value()) {
            return Err(Error::OutsideValidityDomain(format!(
                "mechanical derivatives: {lo}..={hi} K"
            )));
        }
        let par = self.isothermal(temperature.value())?;
        let v = molar_volume;
        if !v.is_finite() || v <= par.b {
            return Err(InputError::NotPositive("molar volume minus b").into());
        }
        let d = par.attraction_denominator(v);
        let dd = match par.variant {
            CubicVariant::SoaveRedlichKwong => 2.0 * v + par.b,
            _ => 2.0 * (v + par.b),
        };
        let rt = R * temperature.value();
        let result = (
            rt / (v - par.b) - par.a / d,
            -rt / (v - par.b).powi(2) + par.a * dd / d.powi(2),
            2.0 * rt / (v - par.b).powi(3) + 2.0 * par.a / d.powi(2)
                - 2.0 * par.a * dd * dd / d.powi(3),
        );
        if ![result.0, result.1, result.2].iter().all(|v| v.is_finite()) {
            return Err(Error::NumericalFailure(
                "pressure derivative overflow".into(),
            ));
        }
        Ok(result)
    }

    /// Extensive residual Helmholtz energy in J for volume in m³ and amount in mol.
    /// Accepts 200–600 K and finite V/n > b, independently of the TP pressure bounds.
    pub fn residual_helmholtz(
        &self,
        temperature: Temperature,
        volume: f64,
        moles: f64,
    ) -> Result<f64, Error> {
        Self::check_temperature(temperature.value())?;
        if !volume.is_finite() || volume <= 0.0 || !moles.is_finite() || moles <= 0.0 {
            return Err(InputError::NotPositive("volume and moles").into());
        }
        let par = self.isothermal(temperature.value())?;
        let v = volume / moles;
        if !v.is_finite() {
            return Err(Error::NumericalFailure("molar volume overflow".into()));
        }
        if v <= par.b {
            return Err(Error::OutsideValidityDomain("V/n must exceed b".into()));
        }
        let q = par.attraction_integral(v);
        let result = moles * (-R * temperature.value() * (-par.b / v).ln_1p() - par.a * q);
        if !result.is_finite() {
            return Err(Error::NumericalFailure("Helmholtz overflow".into()));
        }
        Ok(result)
    }
}

fn check_derivatives(values: impl IntoIterator<Item = f64>) -> Result<(), Error> {
    if values.into_iter().any(|value| !value.is_finite()) {
        return Err(Error::NumericalFailure(
            "nonfinite cubic phase derivative".into(),
        ));
    }
    Ok(())
}

fn ln_phi(par: &Parameters, t: f64, p: f64, z: f64) -> Vec<f64> {
    thermo_types::performance::Work::FugacityEvaluation.record();
    let b_red = par.b * p / (R * t);
    let q = par.attraction_integral(z * R * t / p);
    let bi = &par.terms.bi;
    (0..bi.len())
        .map(|i| {
            bi[i] / par.b * (z - 1.0)
                - (z - b_red).ln()
                - (2.0 * par.cross[i] - par.a * bi[i] / par.b) * q / (R * t)
        })
        .collect()
}

/// Minimum reduced bulk modulus −(∂p/∂v)_T v²/(RT) for an accepted root. Shared by
/// `evaluate` and `ln_fugacity`. Ideal gas gives 1; the bound only excludes roots
/// within roundoff of a spinodal, which `compressibility_roots` already rejects as
/// coalescent in practice, so sharing it does not change converged flash results.
pub const MIN_REDUCED_BULK_MODULUS: f64 = 1e-8;

/// (∂p/∂v)_T at the selected root if it is mechanically acceptable.
fn accepted_root_slope(par: &Parameters, t: f64, v: f64) -> Result<f64, Error> {
    let denom = par.attraction_denominator(v);
    let dd = match par.variant {
        CubicVariant::SoaveRedlichKwong => 2.0 * v + par.b,
        _ => 2.0 * v + 2.0 * par.b,
    };
    let pv = -R * t / (v - par.b).powi(2) + par.a * dd / denom.powi(2);
    if !pv.is_finite() || pv >= 0.0 || -pv * v * v / (R * t) < MIN_REDUCED_BULK_MODULUS {
        return Err(Error::NumericalFailure(
            "selected root is mechanically unstable or at a spinodal".into(),
        ));
    }
    Ok(pv)
}

/// Alpha, d(alpha)/dTr and d²(alpha)/dTr². Low branch owns Tr=1;
/// BM's second derivative there is a one-sided value, not a two-sided derivative.
pub fn alpha_derivatives(
    variant: CubicVariant,
    tr: f64,
    omega: f64,
) -> Result<(f64, f64, f64), Error> {
    if !tr.is_finite() || !omega.is_finite() {
        return Err(InputError::NonFinite("alpha input").into());
    }
    if tr <= 0.0 {
        return Err(InputError::NotPositive("reduced temperature").into());
    }
    if !(0.01..=100.0).contains(&tr) || !(-0.5..=1.5).contains(&omega) {
        return Err(Error::OutsideValidityDomain(
            "alpha: 0.01<=Tr<=100, -0.5<=omega<=1.5".into(),
        ));
    }
    let m = match variant {
        CubicVariant::SoaveRedlichKwong => 0.48 + 1.574 * omega - 0.176 * omega * omega,
        _ => 0.37464 + 1.54226 * omega - 0.26992 * omega * omega,
    };
    let result = if variant == CubicVariant::PengRobinsonBostonMathias && tr > 1.0 {
        let d = 1.0 + m / 2.0;
        let c = 2.0 * (1.0 - 1.0 / d);
        let alpha = (c * (1.0 - tr.powf(d))).exp();
        let log_d = -c * d * tr.powf(d - 1.0);
        (
            alpha,
            alpha * log_d,
            alpha * (log_d * log_d - c * d * (d - 1.0) * tr.powf(d - 2.0)),
        )
    } else {
        let f = 1.0 + m * (1.0 - tr.sqrt());
        (
            f * f,
            -m * f / tr.sqrt(),
            m * m / (2.0 * tr) + m * f / (2.0 * tr.powf(1.5)),
        )
    };
    if ![result.0, result.1, result.2].iter().all(|v| v.is_finite()) || result.0 <= 0.0 {
        return Err(Error::NumericalFailure(
            "alpha outside representable positive range".into(),
        ));
    }
    Ok(result)
}

// Two stationary points partition the search into at most three monotone
// intervals. Keep the roots inline throughout the flash iteration.
#[derive(Debug, Default)]
struct CubicRoots {
    values: [f64; 3],
    len: usize,
}

impl std::ops::Deref for CubicRoots {
    type Target = [f64];

    fn deref(&self) -> &[f64] {
        &self.values[..self.len]
    }
}

// Isolate every root above B, avoiding Cardano's cancellation near the ideal-gas limit.
fn real_roots(c2: f64, c1: f64, c0: f64, lower: f64, limit: usize) -> Result<CubicRoots, Error> {
    let poly = |z: f64| ((z + c2) * z + c1) * z + c0;
    let mut boundaries = [lower; 4];
    let mut last = 0;
    let derivative_disc = c2 * c2 - 3.0 * c1;
    // At the triple root, roundoff can make the derivative discriminant
    // slightly negative and otherwise hide the stationary inflection.
    if derivative_disc.abs() <= 1e-14 * (c2 * c2 + 3.0 * c1.abs()) {
        let z = -c2 / 3.0;
        let scale = z.abs().powi(3) + c2.abs() * z * z + c1.abs() * z + c0.abs();
        if z > lower && poly(z).abs() <= 1e-12 * scale {
            return Err(Error::NumericalFailure(
                "coalescent triple cubic root: critical diagnostic".into(),
            ));
        }
    }
    if derivative_disc >= 0.0 {
        let q = -c2 - derivative_disc.sqrt().copysign(c2);
        let mut stationary = if q == 0.0 {
            [-c2 / 3.0; 2]
        } else {
            [q / 3.0, c1 / q]
        };
        stationary.sort_by(f64::total_cmp);
        for z in stationary {
            if z <= lower || z == boundaries[last] {
                continue;
            }
            let scale = z.abs().powi(3) + c2.abs() * z * z + c1.abs() * z + c0.abs();
            if poly(z).abs() <= 1e-12 * scale {
                return Err(Error::NumericalFailure(
                    "coalescent admissible cubic roots: critical/spinodal diagnostic".into(),
                ));
            }
            last += 1;
            boundaries[last] = z;
        }
    }
    boundaries[last + 1] = 1.0 + c2.abs().max(c1.abs()).max(c0.abs());
    let mut roots = CubicRoots::default();
    for pair in boundaries[..=last + 1].windows(2) {
        let (mut lo, mut hi) = (pair[0], pair[1]);
        let sign_lo = poly(lo).signum();
        if sign_lo == poly(hi).signum() {
            continue;
        }
        let mut remaining = limit;
        if let Some([guard_lo, guard_hi]) = halley_guide([c2, c1, c0], [lo, hi], sign_lo, limit) {
            // Replay the original midpoint updates. Outside the guide, the sign
            // and the fact that the bracket is still wide are already known.
            while remaining > 0 {
                let mid = lo + (hi - lo) / 2.0;
                if mid < guard_lo {
                    lo = mid;
                } else if mid > guard_hi {
                    hi = mid;
                } else {
                    break;
                }
                remaining -= 1;
            }
        }
        let mut root = None;
        for _ in 0..remaining {
            let mid = lo + (hi - lo) / 2.0;
            let fm = poly(mid);
            if fm == 0.0 || hi - lo <= 2e-14 * mid.abs().max(lower) || mid == lo || mid == hi {
                root = Some(mid);
                break;
            }
            if fm.signum() == sign_lo {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let Some(root) = root else {
            return Err(Error::NonConvergence(format!(
                "cubic bisection exhausted {limit} iterations"
            )));
        };
        let scale = root.abs().powi(3) + c2.abs() * root * root + c1.abs() * root + c0.abs();
        if !root.is_finite() || poly(root).abs() > 1e-11 * scale {
            return Err(Error::NumericalFailure("cubic root residual failed".into()));
        }
        if root > lower {
            roots.values[roots.len] = root;
            roots.len += 1;
        }
    }
    Ok(roots)
}

// Estimate the root and certify an interval outside of which the rounded
// Horner evaluation has a known, nonzero sign. The returned guard also leaves
// enough room for the original relative-width stopping rule.
fn halley_guide(
    [c2, c1, c0]: [f64; 3],
    [left, right]: [f64; 2],
    sign_left: f64,
    limit: usize,
) -> Option<[f64; 2]> {
    let poly = |z: f64| ((z + c2) * z + c1) * z + c0;
    let (mut lo, mut hi) = (left, right);
    let mut trial = lo + (hi - lo) / 2.0;
    let scale_z = left.abs().max(right.abs());
    // Horner has six rounded operations. Bound their combined error with
    // the absolute polynomial over the whole initial bracket.
    let magnitude = ((scale_z + c2.abs()) * scale_z + c1.abs()) * scale_z + c0.abs();
    let roundoff = 16.0 * (f64::EPSILON * magnitude + f64::MIN_POSITIVE);
    let stop_width = 4e-14 * scale_z;
    for _ in 0..limit.min(12) {
        let f = poly(trial);
        let slope = (3.0 * trial + 2.0 * c2) * trial + c1;
        let curvature = 3.0 * trial + c2;
        if f == 0.0 || f.abs() <= 1e-14 * trial.abs() * slope.abs() {
            let radius = 4.0 * roundoff / slope.abs();
            let (a, b) = (trial - radius, trial + radius);
            return (left < a
                && a < b
                && b < right
                && poly(a) * sign_left > 2.0 * roundoff
                && poly(b) * sign_left < -2.0 * roundoff)
                .then_some([a - stop_width, b + stop_width]);
        }
        if f.signum() == sign_left {
            lo = trial;
        } else {
            hi = trial;
        }
        // Clear both inner divisions in Halley's correction. Degenerate
        // or out-of-range trials still fall back to the bracket midpoint.
        let candidate = trial - f * slope / (slope * slope - f * curvature);
        trial = if lo < candidate && candidate < hi {
            candidate
        } else {
            lo + (hi - lo) / 2.0
        };
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn temperature_reuse_is_exact_and_local_to_the_mixture() {
        use thermo_types::{ComponentId, NormalizationPolicy};
        let db = ComponentDatabase::embedded().unwrap();
        let composition = Composition::new(
            CompositionBasis::Mole,
            ["methane", "propane"]
                .into_iter()
                .map(|id| (ComponentId::new(id).unwrap(), 0.5))
                .collect(),
            NormalizationPolicy::RequireUnitSum,
        )
        .unwrap();
        for variant in [
            CubicVariant::PengRobinson,
            CubicVariant::PengRobinsonBostonMathias,
            CubicVariant::SoaveRedlichKwong,
        ] {
            let make = || {
                CubicModel::new(
                    &db,
                    &composition,
                    variant,
                    vec![vec![0.0; 2]; 2],
                    "temperature reuse test",
                )
                .unwrap()
            };
            let model = make();
            let t = 310.0_f64;
            let (first, _) = model.parameters(t).unwrap();
            let fast = model.isothermal(t).unwrap();
            assert_eq!(
                (fast.a, fast.b, &fast.cross),
                (first.a, first.b, &first.cross)
            );
            let changed = model.with_fractions(&[0.0, 1.0]).unwrap();
            let (second, warm_derivatives) = changed.parameters(t).unwrap();
            assert!(Rc::ptr_eq(&first.terms, &second.terms));
            assert_ne!(first.a, second.a);
            assert_ne!(first.b, second.b);
            let neighbor = changed.isothermal(t.next_up()).unwrap();
            assert!(!Rc::ptr_eq(&second.terms, &neighbor.terms));
            let independent = make().with_fractions(&[0.0, 1.0]).unwrap();
            let (cold, cold_derivatives) = independent.parameters(t).unwrap();
            assert_eq!(warm_derivatives, cold_derivatives);
            let reloaded = changed.isothermal(t).unwrap();
            assert!(!Rc::ptr_eq(&cold.terms, &reloaded.terms));
            assert_eq!(
                (second.a, second.b, second.cross),
                (cold.a, cold.b, cold.cross)
            );
        }
    }

    #[test]
    fn cubic_intervals_preserve_order_and_exclude_lower_roots() {
        // (z - 1)(z - 2)(z - 3), with zero, one or both extrema above B.
        for (lower, expected) in [
            (0.0, &[1.0, 2.0, 3.0][..]),
            (1.5, &[2.0, 3.0]),
            (2.5, &[3.0]),
            (3.5, &[]),
        ] {
            let roots = real_roots(-6.0, 11.0, -6.0, lower, 128).unwrap();
            assert_eq!(roots.len(), expected.len());
            for (root, exact) in roots.iter().zip(expected) {
                assert!((root - exact).abs() <= 2e-14 * exact);
            }
        }
    }

    #[test]
    fn bounded_root_solver_reports_exhaustion() {
        assert!(matches!(
            real_roots(-1.0, 0.1, -0.01, 0.0, 0),
            Err(Error::NonConvergence(_))
        ));
    }

    #[test]
    fn out_of_bracket_halley_step_falls_back_to_bisection() {
        // The first trial is 1.5 and its Halley proposal is negative, outside
        // the updated [0, 1.5] bracket. The next trial must bisect it.
        let expected = 0.005_f64;
        let c0 = -((expected - 2.0) * expected + 2.0) * expected;
        let guide = halley_guide([-2.0, 2.0, c0], [0.0, 3.0], -1.0, 12).unwrap();
        assert!(guide[0] < expected && expected < guide[1]);
        let roots = real_roots(-2.0, 2.0, c0, 0.0, 128).unwrap();
        assert_eq!(roots.len(), 1);
        assert!((roots[0] - expected).abs() <= 2e-14 * expected);
    }
}
