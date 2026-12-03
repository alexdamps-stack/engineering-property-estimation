//! Standard-air data transcribed from Lemmon et al. (2000), DOI 10.1063/1.1285884.
//! See `data/source-extracts/utility-air.md` for the source register.

/// Table 3: fixed mole fractions as (component, fraction).
pub const DRY_AIR_COMPOSITION: [(&str, f64); 3] =
    [("nitrogen", 0.7812), ("oxygen", 0.2096), ("argon", 0.0092)];
/// Fixed-point table and nomenclature.
pub const DRY_AIR_MOLAR_MASS_KG_PER_MOL: f64 = 0.028_958_6;
pub const DRY_AIR_GAS_CONSTANT: f64 = 8.314_510;
pub const DRY_AIR_REDUCING_TEMPERATURE_K: f64 = 132.6312;
pub const DRY_AIR_REDUCING_DENSITY_MOL_PER_M3: f64 = 10_447.7;
/// Eq. (24), Table 12, in publication order.
pub const DRY_AIR_IDEAL_COEFFICIENTS: [f64; 13] = [
    0.605_719_400e-7,
    -0.210_274_769e-4,
    -0.158_860_716e-3,
    -13.841_928_076,
    17.275_266_575,
    -0.195_363_420e-3,
    2.490_888_032,
    0.791_309_509,
    0.212_236_768,
    -0.197_938_904,
    25.363_65,
    16.907_41,
    87.312_79,
];
/// Eq. (26), Table 13: (coefficient, density power, inverse temperature
/// power, exponential damping power). Zero damping power means undamped.
pub const DRY_AIR_RESIDUAL_TERMS: [(f64, i32, f64, i32); 19] = [
    (0.118_160_747_229, 1, 0.0, 0),
    (0.713_116_392_079, 1, 0.33, 0),
    (-1.618_241_920_67, 1, 1.01, 0),
    (0.071_414_017_897_1, 2, 0.0, 0),
    (-0.086_542_139_664_6, 3, 0.0, 0),
    (0.134_211_176_704, 3, 0.15, 0),
    (0.011_262_670_421_8, 4, 0.0, 0),
    (-0.042_053_322_884_2, 4, 0.2, 0),
    (0.034_900_843_198_2, 4, 0.35, 0),
    (0.000_164_957_183_186, 6, 1.35, 0),
    (-0.101_365_037_912, 1, 1.6, 1),
    (-0.173_813_690_970, 3, 0.8, 1),
    (-0.047_210_318_373_1, 5, 0.95, 1),
    (-0.012_252_355_425_3, 6, 1.25, 1),
    (-0.146_629_609_713, 1, 3.6, 2),
    (-0.031_605_587_982_1, 3, 6.0, 2),
    (0.000_233_594_806_142, 11, 3.25, 2),
    (0.014_828_789_197_8, 1, 3.5, 3),
    (-0.009_387_828_846_67, 3, 15.0, 3),
];
