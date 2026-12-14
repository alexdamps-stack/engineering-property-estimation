//! Frozen Kim–Kwon PySCF profiles. See data/source-extracts/cosmo-sac-pyscf-v1/README.md.

use serde::Deserialize;
use thermo_types::{CalculationError, DataMetadata};

pub const BINS_PER_PROFILE: usize = 51;
pub const PROFILE_BINS: usize = 3 * BINS_PER_PROFILE;
const REFIT: &str = include_str!("../../../data/source-extracts/cosmo-sac-pyscf-v1/params.json");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum DispersionClass {
    #[serde(rename = "NHB")]
    NonHydrogenBonding,
    #[serde(rename = "H2O")]
    Water,
    #[serde(rename = "COOH")]
    CarboxylicAcid,
    #[serde(rename = "HB-ACCEPTOR")]
    Acceptor,
    #[serde(rename = "HB-DONOR-ACCEPTOR")]
    DonorAcceptor,
}

#[derive(Debug)]
pub struct PyScfProfile {
    pub area_a2: f64,
    pub volume_a3: f64,
    pub area_bins_a2: [f64; PROFILE_BINS],
    pub dispersion_class: DispersionClass,
    pub epsilon_over_k_k: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct ProfileHeader {
    #[serde(rename = "area [A^2]")]
    area: f64,
    #[serde(rename = "volume [A^3]")]
    volume: f64,
    #[serde(rename = "disp. flag")]
    dispersion_class: DispersionClass,
    #[serde(rename = "disp. e/kB [K]")]
    epsilon_over_k: Option<f64>,
}

#[derive(Debug, Deserialize)]
pub struct ExchangeParameters {
    #[serde(rename = "A_ES")]
    pub electrostatic: f64,
    #[serde(rename = "B_ES")]
    pub electrostatic_k2: f64,
    #[serde(rename = "c_OH_OH")]
    pub hydroxyl_hydroxyl: f64,
    #[serde(rename = "c_OH_OT")]
    pub hydroxyl_other: f64,
    #[serde(rename = "c_OT_OT")]
    pub other_other: f64,
}

pub fn metadata() -> DataMetadata {
    DataMetadata {
        identifier: "kim-kwon-pyscf-cosmo-sac".into(),
        version: "zenodo.20672192-v1.1-extract".into(),
        source: "https://doi.org/10.5281/zenodo.20672192 (CC BY 4.0)".into(),
    }
}

pub fn exchange_parameters() -> Result<ExchangeParameters, CalculationError> {
    #[derive(Deserialize)]
    struct Release {
        final_params: ExchangeParameters,
    }
    serde_json::from_str::<Release>(REFIT)
        .map(|release| release.final_params)
        .map_err(|error| CalculationError::MissingParameter(format!("COSMO-SAC refit: {error}")))
}

/// Screening identities use embedded database names where available, with
/// dedicated identities for the additional screening compounds.
pub fn profile(id: &str) -> Result<PyScfProfile, CalculationError> {
    macro_rules! source {
        ($cid:literal) => {
            include_str!(concat!(
                "../../../data/source-extracts/cosmo-sac-pyscf-v1/",
                $cid,
                ".sigma"
            ))
        };
    }
    let raw = match id {
        "benzene" => source!("241"),
        "n-hexane" => source!("8058"),
        "sulfolane" => source!("31347"),
        "n-formylmorpholine" => source!("20417"),
        "methanol" => source!("887"),
        "water" => source!("962"),
        "furfural" => source!("7362"),
        "2-methyltetrahydrofuran" => source!("7301"),
        "cyclopentyl-methyl-ether" => source!("138539"),
        _ => {
            return Err(CalculationError::MissingParameter(format!(
                "PySCF profile for {id}"
            )));
        }
    };
    let invalid = || CalculationError::MissingParameter(format!("invalid PySCF profile for {id}"));
    let mut lines = raw.lines();
    let header: ProfileHeader = serde_json::from_str(
        lines
            .next()
            .and_then(|line| line.strip_prefix("# meta: "))
            .ok_or_else(invalid)?,
    )
    .map_err(|_| invalid())?;
    let mut bins = [0.0; PROFILE_BINS];
    let mut data = lines.filter(|line| !line.starts_with('#'));
    for (index, bin) in bins.iter_mut().enumerate() {
        let mut fields = data.next().ok_or_else(invalid)?.split_whitespace();
        let sigma: f64 = fields
            .next()
            .ok_or_else(invalid)?
            .parse()
            .map_err(|_| invalid())?;
        *bin = fields
            .next()
            .ok_or_else(invalid)?
            .parse::<f64>()
            .map_err(|_| invalid())?;
        let expected = ((index % BINS_PER_PROFILE) as f64 - 25.0) * 0.001;
        if (sigma - expected).abs() > 1e-12
            || !sigma.is_finite()
            || !bin.is_finite()
            || *bin < 0.0
            || fields.next().is_some()
        {
            return Err(invalid());
        }
    }
    // cCOSMO DirectImport normalizes by the integrated binned area.
    let binned_area: f64 = bins.iter().sum();
    if data.next().is_some()
        || !header.area.is_finite()
        || header.area <= 0.0
        || !header.volume.is_finite()
        || header.volume <= 0.0
        || (binned_area - header.area).abs() > 1e-3
        || header
            .epsilon_over_k
            .is_some_and(|value| !value.is_finite() || value <= 0.0)
    {
        return Err(invalid());
    }
    Ok(PyScfProfile {
        area_a2: binned_area,
        volume_a3: header.volume,
        area_bins_a2: bins,
        dispersion_class: header.dispersion_class,
        epsilon_over_k_k: header.epsilon_over_k,
    })
}
