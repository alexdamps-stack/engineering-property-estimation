//! Data for the bounded reactive MEA phase model.

/// Coefficients in cm³/mol, ascending in (T - 298.15 K)/(100 K).
/// The first three rows multiply apparent water, MEA and CO₂ fractions.
/// The last row multiplies the product of apparent water and MEA fractions.
/// See `data/source-extracts/reactive-mea-volume-v1.md`.
pub const LIQUID_VOLUME_COEFFICIENTS: [[f64; 3]; 4] = [
    [18.086_314, 0.511_674, 0.585_795],
    [59.714_107, 4.953_691, 0.777_174],
    [1.413_242, 0.0, 0.0],
    [-1.697_798, -0.264_871, 0.0],
];

/// Upper temperature of the loaded CO₂ volume fit. The unloaded part of
/// the volume fit includes higher-temperature data.
pub const LOADED_VOLUME_FIT_MAX_K: f64 = 353.15;

/// Reid ideal MEA Cp, J/(mol K), ascending powers of temperature in K.
/// See `data/source-extracts/reduced-mea-capture-screen-v1.md`.
pub const MEA_IDEAL_CP: [f64; 4] = [9.311, 0.3009, -0.0001818, 4.656e-8];
