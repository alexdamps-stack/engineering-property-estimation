//! Pure refrigerant flashes. Saturation is the common tangent of the two
//! exterior Helmholtz branches. Intermediate pressure crossings are excluded.
use thermo_data::refrigerant::{R717_SEEDS, R744_SEEDS};
use thermo_models::{EosCg2021State as Point, RootSelection, refrigerant::Refrigerant};
use thermo_types::{CalculationError as Error, Phase};

#[derive(Debug, Clone)]
pub struct Saturation {
    pub temperature: f64,
    pub pressure: f64,
    pub liquid: Point,
    pub vapor: Point,
    pub iterations: usize,
}

impl Saturation {
    pub fn residual(&self) -> f64 {
        (self.liquid.ln_fugacity_coefficients[0] - self.vapor.ln_fugacity_coefficients[0]).abs()
    }
}

#[derive(Debug, Clone)]
pub struct Flash {
    pub temperature: f64,
    pub phases: Vec<(Phase, f64, Point)>,
    pub iterations: usize,
    pub fugacity_residual: f64,
}

#[derive(Clone, Copy)]
pub enum Target {
    Enthalpy(f64),
    Entropy(f64),
}

impl Target {
    fn value(self) -> f64 {
        match self {
            Self::Enthalpy(h) => h,
            Self::Entropy(s) => s,
        }
    }
    fn property(self, state: &Point) -> f64 {
        match self {
            Self::Enthalpy(_) => state.enthalpy,
            Self::Entropy(_) => state.entropy,
        }
    }
}

/// Saturation density estimates only seed the nonlinear solve.
fn seeds(fluid: Refrigerant) -> &'static [[f64; 3]] {
    match fluid {
        Refrigerant::R744 => R744_SEEDS,
        Refrigerant::R717 => R717_SEEDS,
    }
}

pub fn saturation_at_temperature(fluid: Refrigerant, t: f64) -> Result<Saturation, Error> {
    let pair = seeds(fluid)
        .windows(2)
        .find(|rows| (rows[0][0]..=rows[1][0]).contains(&t))
        .ok_or_else(|| {
            Error::OutsideValidityDomain(format!(
                "{fluid:?} saturation temperature outside the supported range"
            ))
        })?;
    let [t0, l0, v0] = pair[0];
    let [t1, l1, v1] = pair[1];
    let fraction = (t - t0) / (t1 - t0);
    let mut liquid = l0 + fraction * (l1 - l0);
    let mut vapor = v0 * (v1 / v0).powf(fraction);
    for iterations in 1..=16 {
        let l = fluid.isotherm(t, liquid)?;
        let v = fluid.isotherm(t, vapor)?;
        if l.dp_drho <= 0.0
            || v.dp_drho <= 0.0
            || vapor >= fluid.critical_density()
            || liquid <= fluid.critical_density()
        {
            break;
        }
        let dp = l.pressure - v.pressure;
        let dg = l.chemical_potential - v.chemical_potential;
        if dp.abs() <= 2e-10 * v.pressure && dg.abs() < 1e-7 {
            let sat = Saturation {
                temperature: t,
                pressure: v.pressure,
                liquid: fluid.evaluate(t, liquid)?,
                vapor: fluid.evaluate(t, vapor)?,
                iterations,
            };
            if sat.residual() < 1e-9 && sat.vapor.enthalpy > sat.liquid.enthalpy {
                return Ok(sat);
            }
            break;
        }
        // dμ = dp/ρ along each isotherm. Eliminate the liquid correction.
        let vapor_pressure_step = (dg - dp / liquid) / (vapor.recip() - liquid.recip());
        vapor += vapor_pressure_step / v.dp_drho;
        liquid += (vapor_pressure_step - dp) / l.dp_drho;
    }
    Err(Error::NonConvergence(format!(
        "{fluid:?} coexistence did not converge at {t} K"
    )))
}

#[derive(Debug, Clone)]
pub struct RefrigerantSolver {
    fluid: Refrigerant,
    interval: [f64; 2],
    min_sat: Saturation,
    max_sat: Saturation,
}

impl RefrigerantSolver {
    pub fn new(fluid: Refrigerant, interval: [f64; 2]) -> Result<Self, Error> {
        let [lo, hi] = Refrigerant::TEMPERATURE_RANGE_K;
        if !(lo..hi).contains(&interval[0]) || !(interval[0] < interval[1] && interval[1] <= hi) {
            return Err(Error::OutsideValidityDomain(
                "Order the refrigerant temperature bounds within 220–500 K".into(),
            ));
        }
        let max_t = seeds(fluid).last().unwrap()[0];
        Ok(Self {
            fluid,
            interval,
            min_sat: saturation_at_temperature(fluid, lo)?,
            max_sat: saturation_at_temperature(fluid, max_t)?,
        })
    }

    pub fn saturation_interval(&self) -> Result<[f64; 2], Error> {
        let [lo, hi] = self.interval;
        if lo > self.max_sat.temperature {
            return Err(Error::OutsideValidityDomain(
                "No saturation temperatures inside the selected interval".into(),
            ));
        }
        Ok([lo, hi.min(self.max_sat.temperature)])
    }

    fn check(&self, t: f64, p: f64) -> Result<(), Error> {
        if !(self.interval[0]..=self.interval[1]).contains(&t) {
            return Err(Error::OutsideValidityDomain(
                "Temperature outside the selected refrigerant interval".into(),
            ));
        }
        let low = match self.fluid {
            Refrigerant::R744 => 550_000.,
            Refrigerant::R717 => 30_000.,
        };
        if (low..=self.max_sat.pressure).contains(&p)
            || (self.fluid == Refrigerant::R744 && (7.6e6..=14e6).contains(&p))
        {
            return Ok(());
        }
        Err(Error::OutsideValidityDomain(format!(
            "{:?} requires {low}–{:.2} Pa{}",
            self.fluid,
            self.max_sat.pressure,
            if self.fluid == Refrigerant::R744 {
                " or 7.6–14 MPa"
            } else {
                ""
            }
        )))
    }

    pub fn saturation_at_pressure(&self, p: f64) -> Result<Saturation, Error> {
        let mut lo = self.min_sat.temperature;
        let mut hi = self.max_sat.temperature;
        if !(self.min_sat.pressure..=self.max_sat.pressure).contains(&p) {
            return Err(Error::OutsideValidityDomain(
                "Pressure outside the refrigerant saturation interval".into(),
            ));
        }
        let ratio =
            (p / self.min_sat.pressure).ln() / (self.max_sat.pressure / self.min_sat.pressure).ln();
        let mut t = lo + ratio * (hi - lo);
        let mut iterations = 0;
        for _ in 0..48 {
            let mut sat = saturation_at_temperature(self.fluid, t)?;
            iterations += sat.iterations;
            let error = sat.pressure - p;
            if error.abs() <= 2e-11 * p {
                sat.iterations = iterations;
                return Ok(sat);
            }
            if error > 0.0 {
                hi = t;
            } else {
                lo = t;
            }
            // Clapeyron slope for a safeguarded Newton step.
            let delta_volume = self.fluid.molar_mass()
                * (sat.vapor.mass_density.recip() - sat.liquid.mass_density.recip());
            let slope = (sat.vapor.enthalpy - sat.liquid.enthalpy) / (t * delta_volume);
            t = interior(t - error / slope, lo, hi);
        }
        Err(Error::NonConvergence(
            "Refrigerant saturation temperature".into(),
        ))
    }

    pub fn tp(&self, t: f64, p: f64, root: RootSelection) -> Result<Flash, Error> {
        self.check(t, p)?;
        thermo_types::performance::Work::TpSample.record();
        let mut lo = 0.001;
        let mut hi = self.fluid.maximum_density();
        let mut iterations = 0;
        let phase = if t <= self.max_sat.temperature {
            let sat = saturation_at_temperature(self.fluid, t)?;
            iterations += sat.iterations;
            if (sat.pressure - p).abs() <= 2e-10 * p {
                let (phase, point) =
                    match root {
                        RootSelection::SmallestVolume => (Phase::Liquid, sat.liquid),
                        RootSelection::LargestVolume => (Phase::Vapor, sat.vapor),
                        RootSelection::MinimumGibbs => return Err(Error::OutsideValidityDomain(
                            "Pure-fluid saturation requires enthalpy, entropy or an explicit phase"
                                .into(),
                        )),
                    };
                return Ok(Flash {
                    temperature: t,
                    phases: vec![(phase, 1.0, point)],
                    iterations,
                    fugacity_residual: 0.0,
                });
            }
            if p > sat.pressure {
                lo = sat.liquid.mass_density / self.fluid.molar_mass();
                Phase::Liquid
            } else {
                hi = sat.vapor.mass_density / self.fluid.molar_mass();
                Phase::Vapor
            }
        } else if t < self.fluid.critical_temperature() {
            // The allowed pressure bands lie entirely outside the remaining
            // near-critical saturation interval.
            if p > self.fluid.critical_pressure() {
                lo = self.fluid.critical_density();
                Phase::Liquid
            } else {
                hi = self.fluid.critical_density();
                Phase::Vapor
            }
        } else if p >= self.fluid.critical_pressure() {
            Phase::Supercritical
        } else {
            Phase::Vapor
        };
        if matches!(
            (phase, root),
            (Phase::Vapor, RootSelection::SmallestVolume)
                | (Phase::Liquid, RootSelection::LargestVolume)
        ) {
            return Err(Error::OutsideValidityDomain(
                "Requested refrigerant phase is absent. Metastable roots are excluded.".into(),
            ));
        }
        let mut rho = lo.midpoint(hi);
        for _ in 0..72 {
            iterations += 1;
            let iso = self.fluid.isotherm(t, rho)?;
            let error = iso.pressure - p;
            // Tight pressure closure prevents Cp amplification from masking
            // the PH/PS residual close to the CO2 pseudocritical maximum.
            if error.abs() <= (p * 2e-13).max(2e-6) {
                let point = self.fluid.evaluate(t, rho)?;
                return Ok(Flash {
                    temperature: t,
                    phases: vec![(phase, 1.0, point)],
                    iterations,
                    fugacity_residual: 0.0,
                });
            }
            if error > 0. {
                hi = rho;
            } else {
                lo = rho;
            }
            rho = interior(rho - error / iso.dp_drho, lo, hi);
        }
        Err(Error::NonConvergence(format!(
            "Refrigerant density inversion at {t} K and {p} Pa in {lo}..{hi} mol/m³"
        )))
    }

    pub fn flash(&self, p: f64, target: Target) -> Result<Flash, Error> {
        let [mut lo, mut hi] = self.interval;
        self.check(lo, p)?;
        let value = target.value();
        if !value.is_finite() {
            return Err(Error::OutsideValidityDomain(
                "A finite refrigerant flash target is required".into(),
            ));
        }
        let mut iterations = 0;
        let tol = 2e-10 * value.abs().max(1.);
        if (self.min_sat.pressure..=self.max_sat.pressure).contains(&p) {
            let sat = self.saturation_at_pressure(p)?;
            iterations += sat.iterations;
            let t = sat.temperature;
            if t >= lo - 1e-9 && t <= hi + 1e-9 {
                let liquid = target.property(&sat.liquid);
                let vapor = target.property(&sat.vapor);
                if value >= liquid - tol && value <= vapor + tol {
                    let beta = if (value - liquid).abs() <= tol {
                        0.
                    } else if (value - vapor).abs() <= tol {
                        1.
                    } else {
                        (value - liquid) / (vapor - liquid)
                    };
                    let fugacity_residual = sat.residual();
                    let mut phases = Vec::with_capacity(2);
                    if beta < 1. {
                        phases.push((Phase::Liquid, 1. - beta, sat.liquid));
                    }
                    if beta > 0. {
                        phases.push((Phase::Vapor, beta, sat.vapor));
                    }
                    return Ok(Flash {
                        temperature: t.clamp(lo, hi),
                        phases,
                        iterations,
                        fugacity_residual,
                    });
                }
                if value < liquid {
                    hi = t.clamp(lo, hi);
                } else {
                    lo = t.clamp(lo, hi);
                }
            }
        }
        let mut t = lo.midpoint(hi);
        for _ in 0..64 {
            let mut state = self.tp(t, p, RootSelection::MinimumGibbs)?;
            iterations += state.iterations;
            let point = &state.phases[0].2;
            let error = target.property(point) - value;
            if error.abs() <= tol {
                state.iterations = iterations;
                return Ok(state);
            }
            let slope = match target {
                Target::Enthalpy(_) => point.cp,
                Target::Entropy(_) => point.cp / t,
            };
            if error > 0. {
                hi = t;
            } else {
                lo = t;
            }
            // A Newton step spanning nearly the whole interval can bounce
            // between opposite sides of the supercritical heat-capacity peak.
            let step = error / slope;
            let next = if step.abs() > 0.8 * (hi - lo) {
                lo.midpoint(hi)
            } else {
                interior(t - step, lo, hi)
            };
            if next == t {
                break;
            }
            t = next;
        }
        Err(Error::OutsideValidityDomain(
            "Refrigerant flash target outside the selected temperature interval".into(),
        ))
    }
}

fn interior(candidate: f64, lo: f64, hi: f64) -> f64 {
    if candidate > lo && candidate < hi {
        candidate
    } else {
        lo.midpoint(hi)
    }
}
