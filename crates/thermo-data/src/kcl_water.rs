//! Transcribed binary potassium chloride/water data.

pub const KCL_MOLAR_MASS_KG_MOL: f64 = 0.074_551;
pub const WATER_MOLAR_MASS_KG_MOL: f64 = 0.018_015_268;
pub const KCL_COMPONENT_ID: &str = "potassium_chloride";
pub const KCL_BRINE_TEMPERATURE_RANGE_K: [f64; 2] = [298.15, 308.15];
pub const KCL_BRINE_PRESSURE_RANGE_PA: [f64; 2] = [95_000.0, 105_000.0];
pub const KCL_BRINE_MOLALITY_RANGE: [f64; 2] = [4.5, 5.0];
pub const KCL_BRINE_DATA_VERSION: &str = "kcl-brine-v1";
pub const KCL_WATER_SATURATION_SOURCE: &str =
    "IUPAC-NIST SDS 47 (25 C); Potter and Clynne (1978), USGS 70162702, Table 1";
pub const KCL_WATER_CALORIC_SOURCE: &str =
    "Parker, NBS NSRDS 2 (1965), Table XV A; Kilday (1980), NBS SRM 1655";

/// Temperature in K and anhydrous KCl mass fraction of saturated solution.
pub const KCL_WATER_SATURATION: [(f64, f64); 7] = [
    (298.15, 0.2646),
    (303.21, 0.2703),
    (313.09, 0.2850),
    (323.64, 0.3000),
    (334.43, 0.3140),
    (345.59, 0.3271),
    (356.33, 0.3391),
];

/// Molality and relative apparent molar enthalpy in thermochemical cal/mol at 298.15 K.
pub const KCL_WATER_CONCENTRATED_ENTHALPY: [(f64, f64); 3] =
    [(4.5, -440.0), (4.6255, -450.0), (5.0, -480.0)];

/// Kilday's standard-state solution enthalpy at 298.15 K, J/mol.
pub const KCL_WATER_INFINITE_DILUTION_ENTHALPY: f64 = 17_241.0;

/// Archer (1999), Eq. 23 and Table 4. In order of increasing powers of T (K).
/// The result is J/(kg water K) for a solution at 5 mol KCl/kg water.
pub const KCL_BRINE_HEAT_CAPACITY_COEFFICIENTS: [f64; 3] = [
    5000.0 * 0.392_752_231_164_169,
    50.0 * 0.238_245_380_035_212,
    0.05 * -0.332_010_848_757_757,
];

/// Laliberté (2009), supplemental KCl apparent-density coefficients c0 to c4.
pub const KCL_BRINE_DENSITY_COEFFICIENTS: [f64; 5] = [
    -0.855_928_945_959_145,
    6.040_735_713_064_02,
    2.817_874_162_171_66,
    0.025_392_464_587_733_8,
    2_681.617_234_658_86,
];
pub const KCL_BRINE_DENSITY_FIT_MAX_MASS_FRACTION: f64 = 0.264_280_379_722_009;
