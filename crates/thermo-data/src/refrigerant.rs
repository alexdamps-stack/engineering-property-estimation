//! Rounded starting guesses for Newton iteration only. Temperature in K,
//! liquid and vapor molar densities in mol/m³. CoolProp 8.1.0 HEOS,
//! PropsSI("Dmolar", "T", T, "Q", 0 or 1, fluid), rounded outwards.
//! Source equations and independent checks in docs/refrigerants-status.md.
pub const R744_SEEDS: &[[f64; 3]] = &[
    [220., 26500., 359.],
    [235., 25210., 634.],
    [250., 23770., 1059.],
    [265., 22120., 1714.],
    [280., 20080., 2766.],
    [290., 18290., 3907.],
    [295., 17100., 4765.],
    [300., 15440., 6102.],
    [302., 14400., 7001.],
    [303.15, 13490., 7841.],
];

pub const R717_SEEDS: &[[f64; 3]] = &[
    [220., 41430., 18.],
    [240., 40020., 52.],
    [260., 38530., 124.],
    [280., 36950., 257.],
    [300., 35250., 484.],
    [320., 33380., 851.],
    [340., 31270., 1432.],
    [360., 28800., 2360.],
    [363.15, 28360., 2553.],
];
