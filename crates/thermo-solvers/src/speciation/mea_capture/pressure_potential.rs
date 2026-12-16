use thermo_data::{REFERENCE_TEMPERATURE, reactive_mea::LIQUID_VOLUME_COEFFICIENTS};
use thermo_types::Temperature;

/// Gibbs pressure term for the flowsheet liquid is
/// (p - p_sat,water(T)) V(T,x). Its composition derivatives use apparent
/// partial volumes, so the term leaves the internal reactions unchanged.
/// See data/source-extracts/reactive-mea-volume-v1.md for fit and provenance.
pub(super) struct LiquidPressurePotential {
    pub volume: f64,
    pub d_volume_dt: f64,
    pub partial_molar_volume: [f64; 3],
}

impl LiquidPressurePotential {
    pub fn new(temperature: Temperature, amounts: [f64; 3]) -> Self {
        let total: f64 = amounts.iter().sum();
        let [water, mea, carbon] = amounts.map(|n| n / total);
        let t = (temperature.value() - REFERENCE_TEMPERATURE) / 100.0;
        let [vw, va, vc, b] = LIQUID_VOLUME_COEFFICIENTS.map(|[a, b, c]| a + t * (b + t * c));
        let [dvw, dva, dvc, db] = LIQUID_VOLUME_COEFFICIENTS.map(|[_, b, c]| b + 2.0 * t * c);
        let excess = water * mea * b;
        // Partial derivatives of n V: the excess term is b n_w n_a / n.
        Self {
            volume: 1e-6 * (water * vw + mea * va + carbon * vc + excess),
            d_volume_dt: 1e-8 * (water * dvw + mea * dva + carbon * dvc + water * mea * db),
            partial_molar_volume: [vw + b * mea - excess, va + b * water - excess, vc - excess]
                .map(|v| v * 1e-6),
        }
    }
}
