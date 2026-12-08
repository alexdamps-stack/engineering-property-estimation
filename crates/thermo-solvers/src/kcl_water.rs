//! Pressure-enthalpy inversion on the homogeneous KCl brine branch.

use thermo_models::kcl_water::{BrineIsobar, BrineLiquid};
use thermo_types::CalculationError as Error;

pub fn brine_ph(
    isobar: BrineIsobar,
    temperature_range_k: [f64; 2],
    target_enthalpy_j_mol: f64,
) -> Result<(BrineLiquid, usize), Error> {
    let target = target_enthalpy_j_mol;
    let tolerance = 1e-12 * target.abs().max(1.0);
    let [minimum, maximum] = temperature_range_k;
    let [mut low, mut high] = [isobar.at(minimum)?, isobar.at(maximum)?];
    if !target.is_finite()
        || !(low.enthalpy_j_mol - tolerance..=high.enthalpy_j_mol + tolerance).contains(&target)
    {
        return Err(Error::OutsideValidityDomain(format!(
            "KCl brine PH target {target} J/mol is outside {:.6}–{:.6} J/mol at this composition ({minimum}–{maximum} K)",
            low.enthalpy_j_mol, high.enthalpy_j_mol,
        )));
    }
    for endpoint in [low, high] {
        if (endpoint.enthalpy_j_mol - target).abs() <= tolerance {
            return Ok((endpoint, 0));
        }
    }
    // At fixed composition the positive solution heat capacity makes h(T) monotonic.
    for iterations in 1..=64 {
        let state = isobar.at(low.temperature_k.midpoint(high.temperature_k))?;
        let residual = state.enthalpy_j_mol - target;
        if residual.abs() <= tolerance {
            return Ok((state, iterations));
        }
        if residual < 0.0 {
            low = state;
        } else {
            high = state;
        }
    }
    Err(Error::NonConvergence(
        "KCl brine liquid PH temperature".into(),
    ))
}
