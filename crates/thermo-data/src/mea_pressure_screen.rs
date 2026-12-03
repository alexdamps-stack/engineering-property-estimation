//! Inputs for the experimental nominal 30 wt% unloaded MEA pressure screen.
//! Sources, plot reading allowance and holdouts: `docs/mea-pressure-estimate.md`.

/// Nominal temperatures of the pressure curves, K.
pub const TEMPERATURES_K: [f64; 3] = [313.15, 353.15, 393.15];
/// Loading endpoints of the HYSYS readings, mol total CO₂/mol total MEA.
pub const LOADING_RANGE: [f64; 2] = [0.30, 0.40];
/// AspenTech HYSYS Figure 4 partial pressure reads, Pa, at the two loading endpoints.
pub const HYSYS_PRESSURES_PA: [[f64; 2]; 3] =
    [[25.0, 130.0], [1_200.0, 6_300.0], [32_000.0, 140_000.0]];
/// CCSI Table 1 rows 5 and 7 (CO₂ feed, mol/h; CO₂ partial pressure, kPa).
pub const CCSI_COLD_ROWS: [(f64, f64); 2] = [(0.013611, 0.02339), (0.020167, 0.21295)];
/// CCSI Table 1 MEA feed, g/h.
pub const CCSI_MEA_FEED_G_PER_HOUR: f64 = 3.0;
/// Molar mass used for the CCSI loading conversion, g/mol.
pub const MEA_MOLAR_MASS_G_PER_MOL: f64 = 61.08308;
