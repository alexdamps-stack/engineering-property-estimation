//! Fixed-composition pressure inversion for the CO₂-rich EOS-CG-2021 binary.

use thermo_models::{EosCg2021, EosCg2021State, RootSelection};
use thermo_types::{CalculationError, Pressure, Temperature};

const COMPONENTS: [&str; 2] = ["carbon-dioxide", "water"];
const MIN_DENSITY: f64 = 1.0;
const MAX_DENSITY: f64 = 30_000.0;
const DENSITY_INTERVALS: u32 = 256;
const GIBBS_TIE_J_PER_MOL: f64 = 4e-5;

#[derive(Debug, Clone)]
pub struct EosCgCo2RichRoot {
    pub molar_density_mol_m3: f64,
    pub dp_drho_pa_m3_mol: f64,
    /// State on the embedded EOS-CG pure-fluid caloric offsets.
    pub state: EosCg2021State,
}

/// Solve the wet CO₂ homogeneous state at 323.1–373.1 K, 2–20 MPa
/// absolute, and water mole fraction from zero through 0.001. Fugacity
/// coefficients are ordered CO₂ then H₂O, including the dry water limit.
///
/// The bounded isotherm scan ranks physical exterior roots at fixed
/// composition. It does not assess stability against other compositions
/// or predict whether an aqueous phase appears.
pub fn eos_cg_co2_rich_root(
    temperature: Temperature,
    pressure: Pressure,
    water_mole_fraction: f64,
    selection: RootSelection,
) -> Result<EosCgCo2RichRoot, CalculationError> {
    let temperature = temperature.value();
    let pressure = pressure.value();
    if !(323.1..=373.1).contains(&temperature)
        || !(2e6..=20e6).contains(&pressure)
        || !(0.0..=0.001).contains(&water_mole_fraction)
    {
        return Err(CalculationError::OutsideValidityDomain(
            "EOS-CG CO₂-rich roots require 323.1–373.1 K, 2–20 MPa absolute and at most 0.001 water mole fraction".into(),
        ));
    }

    let model = EosCg2021::new(
        &COMPONENTS,
        &[1.0 - water_mole_fraction, water_mole_fraction],
    )?;
    select_root(
        exterior_roots(&model, temperature, pressure)?,
        temperature,
        selection,
    )
}

fn exterior_roots(
    model: &EosCg2021,
    temperature: f64,
    pressure: f64,
) -> Result<Vec<EosCgCo2RichRoot>, CalculationError> {
    let isotherm = |density| model.isotherm(temperature, density);
    let stiffness = |density| isotherm(density).map(|(_, slope, _)| slope);
    let mut previous_density = MIN_DENSITY;
    let mut previous_slope = stiffness(MIN_DENSITY)?;
    if previous_slope <= 0.0 {
        return Err(unresolved_exteriors());
    }
    let mut first_spinodal = None;
    let mut last_spinodal = None;
    for step in 1..=DENSITY_INTERVALS {
        let fraction = f64::from(step) / f64::from(DENSITY_INTERVALS);
        let density = MIN_DENSITY + fraction * (MAX_DENSITY - MIN_DENSITY);
        let slope = stiffness(density)?;
        if first_spinodal.is_none() && previous_slope > 0.0 && slope <= 0.0 {
            first_spinodal = Some([previous_density, density]);
        }
        if previous_slope <= 0.0 && slope > 0.0 {
            last_spinodal = Some([previous_density, density]);
        }
        previous_density = density;
        previous_slope = slope;
    }
    if previous_slope <= 0.0 {
        return Err(unresolved_exteriors());
    }

    let exteriors = match (first_spinodal, last_spinodal) {
        (None, None) => vec![[MIN_DENSITY, MAX_DENSITY]],
        (Some(low), Some(high)) => {
            let [low_stable, _] =
                refine_upward_crossing(low, |density| stiffness(density).map(|slope| -slope))?;
            let [_, high_stable] = refine_upward_crossing(high, stiffness)?;
            vec![[MIN_DENSITY, low_stable], [high_stable, MAX_DENSITY]]
        }
        _ => return Err(unresolved_exteriors()),
    };

    let pressure_error = |density| isotherm(density).map(|(value, _, _)| value - pressure);
    let mut roots = Vec::with_capacity(exteriors.len());
    for [lower, upper] in exteriors {
        if pressure_error(lower)? > 0.0 || pressure_error(upper)? < 0.0 {
            continue;
        }
        let [lower, upper] = refine_upward_crossing([lower, upper], pressure_error)?;
        let density = if pressure_error(lower)?.abs() <= pressure_error(upper)?.abs() {
            lower
        } else {
            upper
        };
        let state = model.evaluate(temperature, density)?;
        let (_, slope, _) = isotherm(density)?;
        if (state.pressure - pressure).abs() > (5e-12 * pressure).max(2e-7) {
            return Err(CalculationError::NonConvergence(
                "EOS-CG CO₂-rich density root did not close the pressure balance".into(),
            ));
        }
        roots.push(EosCgCo2RichRoot {
            molar_density_mol_m3: density,
            dp_drho_pa_m3_mol: slope,
            state,
        });
    }
    if roots.is_empty() {
        return Err(unresolved_exteriors());
    }
    Ok(roots)
}

fn refine_upward_crossing(
    [mut lower, mut upper]: [f64; 2],
    evaluate: impl Fn(f64) -> Result<f64, CalculationError>,
) -> Result<[f64; 2], CalculationError> {
    for _ in 0..64 {
        let midpoint = f64::midpoint(lower, upper);
        if midpoint == lower || midpoint == upper {
            break;
        }
        if evaluate(midpoint)? < 0.0 {
            lower = midpoint;
        } else {
            upper = midpoint;
        }
    }
    Ok([lower, upper])
}

fn select_root(
    mut roots: Vec<EosCgCo2RichRoot>,
    temperature: f64,
    selection: RootSelection,
) -> Result<EosCgCo2RichRoot, CalculationError> {
    let index = match selection {
        RootSelection::LargestVolume => 0,
        RootSelection::SmallestVolume => roots.len() - 1,
        RootSelection::MinimumGibbs if roots.len() == 1 => 0,
        RootSelection::MinimumGibbs => {
            let gibbs =
                |root: &EosCgCo2RichRoot| root.state.enthalpy - temperature * root.state.entropy;
            let difference = gibbs(&roots[0]) - gibbs(&roots[1]);
            if difference.abs() <= GIBBS_TIE_J_PER_MOL {
                return Err(CalculationError::NonConvergence(
                    "EOS-CG CO₂-rich exterior roots are indistinguishable by Gibbs energy at this resolution".into(),
                ));
            }
            usize::from(difference > 0.0)
        }
    };
    Ok(roots.swap_remove(index))
}

fn unresolved_exteriors() -> CalculationError {
    CalculationError::OutsideValidityDomain(
        "EOS-CG CO₂-rich exterior pressure roots could not be resolved inside the bounded isotherm search".into(),
    )
}

#[cfg(test)]
mod tests;
