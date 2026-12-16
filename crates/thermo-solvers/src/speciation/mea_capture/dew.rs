use thermo_types::{CalculationError as Error, Pressure, Temperature};

use super::MeaCaptureScreen;

impl MeaCaptureScreen {
    /// Test the ideal vapor against the lowest liquid tangent-plane distance
    /// on the package's bounded solvent basis. Positive distances allow a
    /// vapor-only state; numerical equality is the incipient-liquid limit.
    pub fn bounded_vapor_stable(
        &self,
        vapor: [f64; 5],
        t: Temperature,
        p: Pressure,
    ) -> Result<bool, Error> {
        Self::validate_bounded_feed(vapor)?;
        if vapor[0] == 0.0 || vapor[1] == 0.0 {
            return Err(Error::OutsideValidityDomain(
                "The reactive MEA dew-side test requires both vapor water and MEA".into(),
            ));
        }
        let ln_p = p.value().ln();
        let gas = [vapor[0], vapor[1], vapor[2]].map(|y| y.ln() + ln_p);
        let carbon_present = vapor[2] > 0.0;
        // Along each line of constant unloaded MEA fraction, add CO₂ to
        // minimize the tangent distance in loading. Then vary the water/MEA
        // ratio along the resulting minimum. Each step uses the apparent
        // chemical potentials; the normalization term is the distance itself.
        let at = |ratio: f64, loading: f64| {
            let moles = [1.0, ratio, loading * ratio];
            let (liquid, _) = self.bounded_liquid_phase(moles, t, p)?;
            let n: f64 = moles.iter().sum();
            let residual = std::array::from_fn::<_, 3, _>(|i| {
                liquid.ln_fugacity_pa[i].map_or(0.0, |ln_f| ln_f - gas[i])
            });
            let distance = moles.iter().zip(residual).map(|(x, d)| x * d).sum::<f64>() / n;
            Ok::<_, Error>((distance, residual))
        };
        let optimum_loading = |ratio| -> Result<(f64, f64), Error> {
            if !carbon_present {
                let (d, residual) = at(ratio, 0.0)?;
                return Ok((residual[1] - d, d));
            }
            let [_, max] = Self::LIQUID_CO2_LOADING;
            // At zero loading ln(f_CO₂) tends to -infinity. The lower
            // derivative need not be sampled there.
            let (d, r) = at(ratio, max)?;
            let (loading, distance, residual) = if r[2] <= d {
                (max, d, r)
            } else {
                let (mut lo, mut hi): (f64, f64) = (0.0, max);
                for _ in 0..15 {
                    let trial = lo.midpoint(hi);
                    let (d, r) = at(ratio, trial)?;
                    if r[2] < d {
                        lo = trial;
                    } else {
                        hi = trial;
                    }
                }
                let loading = lo.midpoint(hi);
                let (d, r) = at(ratio, loading)?;
                (loading, d, r)
            };
            Ok((
                residual[1] - distance + loading * (residual[2] - distance),
                distance,
            ))
        };
        let [mut lo, mut hi] = Self::UNLOADED_MEA_MASS_FRACTION
            .map(|w| Self::WATER_MOLAR_MASS_KG_MOL / Self::MEA_MOLAR_MASS_KG_MOL * w / (1.0 - w));
        const DEW_TOLERANCE: f64 = 2e-8;
        let (slope_lo, distance_lo) = optimum_loading(lo)?;
        let (slope_hi, distance_hi) = optimum_loading(hi)?;
        if distance_lo.min(distance_hi) < -DEW_TOLERANCE {
            return Ok(false);
        }
        if slope_lo >= 0.0 || slope_hi <= 0.0 {
            return Ok(true);
        }
        for _ in 0..14 {
            let ratio = lo.midpoint(hi);
            let (slope, distance) = optimum_loading(ratio)?;
            if distance < -DEW_TOLERANCE {
                return Ok(false);
            }
            if slope < 0.0 {
                lo = ratio;
            } else {
                hi = ratio;
            }
        }
        Ok(optimum_loading(lo.midpoint(hi))?.1 >= -DEW_TOLERANCE)
    }
}
