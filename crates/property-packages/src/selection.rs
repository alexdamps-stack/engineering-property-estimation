//! Shared construction of packages from engineering application inputs.

use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use thermo_data::{
    ChemsepLiquidDensityDatabase, ComponentDatabase, CostaldDatabase, LiquidDatabase, LocalCatalog,
    PseudoComponentInput,
};
use thermo_models::{
    ActivityModel, CUBIC_TEMPERATURE_RANGE_K, CubicModel, CubicVariant, GERG_CALORIC_REFERENCE_ID,
    GERG_DATA_REVISION, GERG_MODEL_VERSION, GergModel, HENRY_TEMPERATURE_RANGE_K, VaporModel,
};
use thermo_solvers::PhFlashOptions;
use thermo_types::{ComponentId, Composition, CompositionBasis, DataMetadata, NormalizationPolicy};

use crate::{
    AminePackage, CostaldLiquidDensity, CubicPackage, EosCgKnockoutPackage, EosCgPackage,
    FlowsheetPackage, GergPackage, KclBrinePackage, NrtlPackage, ReactiveMeaPackage,
    RefrigerantPackage,
};

/// Property model available to the Engineering Tools applications.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PackageChoice {
    /// Peng–Robinson (1976).
    #[serde(rename = "PR")]
    PengRobinson,
    /// Peng–Robinson with the Boston–Mathias alpha extrapolation.
    #[serde(rename = "PR-BM")]
    PengRobinsonBostonMathias,
    #[serde(rename = "SRK")]
    SoaveRedlichKwong,
    #[serde(rename = "GERG-2008")]
    Gerg2008,
    #[serde(rename = "EOS-CG-2021")]
    EosCg2021,
    #[serde(rename = "EOS-CG-2021-Water")]
    EosCg2021Water,
    #[serde(rename = "NRTL-IG")]
    NrtlIdealGas,
    #[serde(rename = "Aqueous-Henry-IG")]
    AqueousHenryIdealGas,
    #[serde(rename = "KCl-Brine")]
    KclBrine,
    /// Experimental aqueous MEA equilibrium CO₂ partial-pressure estimate.
    #[serde(rename = "Amine")]
    Amine,
    /// Reactive aqueous MEA with ideal vapor at pilot operating pressures.
    #[serde(rename = "Reactive-MEA")]
    ReactiveMea,
    #[serde(rename = "Pure-Refrigerant")]
    Refrigerant,
}

impl PackageChoice {
    pub const ALL: [Self; 12] = [
        Self::PengRobinsonBostonMathias,
        Self::PengRobinson,
        Self::SoaveRedlichKwong,
        Self::Gerg2008,
        Self::EosCg2021,
        Self::EosCg2021Water,
        Self::NrtlIdealGas,
        Self::AqueousHenryIdealGas,
        Self::KclBrine,
        Self::Amine,
        Self::ReactiveMea,
        Self::Refrigerant,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::PengRobinson => "PR",
            Self::PengRobinsonBostonMathias => "PR-BM",
            Self::SoaveRedlichKwong => "SRK",
            Self::Gerg2008 => "GERG-2008",
            Self::EosCg2021 => "EOS-CG-2021",
            Self::EosCg2021Water => EosCgKnockoutPackage::LABEL,
            Self::NrtlIdealGas => "NRTL-IG",
            Self::AqueousHenryIdealGas => "Aqueous-Henry-IG",
            Self::KclBrine => KclBrinePackage::LABEL,
            Self::Amine => AminePackage::LABEL,
            Self::ReactiveMea => ReactiveMeaPackage::LABEL,
            Self::Refrigerant => RefrigerantPackage::LABEL,
        }
    }

    pub fn temperature_range(self) -> [f64; 2] {
        match self {
            Self::Gerg2008 => GergPackage::TEMPERATURE_RANGE_K,
            Self::EosCg2021 => EosCgPackage::TEMPERATURE_RANGE_K,
            Self::EosCg2021Water => EosCgKnockoutPackage::TEMPERATURE_RANGE_K,
            Self::NrtlIdealGas => NrtlPackage::TEMPERATURE_RANGE_K,
            Self::AqueousHenryIdealGas => HENRY_TEMPERATURE_RANGE_K,
            Self::KclBrine => KclBrinePackage::TEMPERATURE_RANGE_K,
            Self::Amine => AminePackage::TEMPERATURE_RANGE_K,
            Self::ReactiveMea => ReactiveMeaPackage::TEMPERATURE_RANGE_K,
            Self::Refrigerant => RefrigerantPackage::TEMPERATURE_RANGE_K,
            _ => CUBIC_TEMPERATURE_RANGE_K,
        }
    }

    fn cubic_model(self) -> Option<CubicVariant> {
        match self {
            Self::PengRobinson => Some(CubicVariant::PengRobinson),
            Self::PengRobinsonBostonMathias => Some(CubicVariant::PengRobinsonBostonMathias),
            Self::SoaveRedlichKwong => Some(CubicVariant::SoaveRedlichKwong),
            Self::Gerg2008
            | Self::EosCg2021
            | Self::EosCg2021Water
            | Self::Refrigerant
            | Self::NrtlIdealGas
            | Self::AqueousHenryIdealGas
            | Self::KclBrine
            | Self::Amine
            | Self::ReactiveMea => None,
        }
    }

    pub fn uses_kij(self) -> bool {
        self.cubic_model().is_some()
    }

    /// Whether the package can carry petroleum pseudo-components (#229).
    /// Only the cubic packages characterise them; the others have fixed
    /// component sets with embedded data.
    pub fn supports_pseudo_components(self) -> bool {
        self.cubic_model().is_some()
    }
}

/// Identifiers of the built-in cubic components and any local imports.
pub fn available_components() -> Result<Vec<String>, PackageBuildError> {
    let db = ComponentDatabase::simulation().map_err(|e| PackageBuildError(e.to_string()))?;
    Ok(db.components().iter().map(|c| c.id().to_string()).collect())
}

pub fn available_components_for(variant: PackageChoice) -> Result<Vec<String>, PackageBuildError> {
    match variant {
        PackageChoice::Gerg2008 => Ok(GergPackage::COMPONENTS.map(String::from).to_vec()),
        PackageChoice::Refrigerant => Ok(RefrigerantPackage::COMPONENTS.map(String::from).to_vec()),
        PackageChoice::EosCg2021 => Ok(EosCgPackage::COMPONENTS.map(String::from).to_vec()),
        PackageChoice::EosCg2021Water => {
            Ok(EosCgKnockoutPackage::COMPONENTS.map(String::from).to_vec())
        }
        PackageChoice::NrtlIdealGas => Ok(NrtlPackage::COMPONENTS.map(String::from).to_vec()),
        PackageChoice::AqueousHenryIdealGas => NrtlPackage::aqueous_henry_components()
            .map_err(|error| PackageBuildError(error.to_string())),
        PackageChoice::Amine => Ok(AminePackage::COMPONENTS.map(String::from).to_vec()),
        PackageChoice::ReactiveMea => Ok(ReactiveMeaPackage::COMPONENTS.map(String::from).to_vec()),
        PackageChoice::KclBrine => Ok(KclBrinePackage::COMPONENTS.map(String::from).to_vec()),
        _ => available_components(),
    }
}

/// Invalid package inputs or unavailable package data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageBuildError(pub String);

impl fmt::Display for PackageBuildError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for PackageBuildError {}

/// The implementation and data identity of a prepared package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageMetadata {
    pub model: String,
    pub model_version: String,
    pub data: String,
    pub data_version: String,
    pub caloric_reference: Option<String>,
}

/// Inputs shared by the flowsheet app and standalone property consumers.
pub struct PackageInput<'a> {
    pub variant: PackageChoice,
    pub components: &'a [String],
    pub kij: &'a [Vec<f64>],
    pub interaction_source: &'a str,
    pub ph_minimum_temperature_k: f64,
    pub ph_maximum_temperature_k: f64,
    pub pseudo_components: &'a [PseudoComponentInput],
}

impl PackageInput<'_> {
    pub fn build(&self) -> Result<(Arc<dyn FlowsheetPackage>, PackageMetadata), PackageBuildError> {
        let package = |e: &dyn std::fmt::Display| PackageBuildError(e.to_string());
        if self.components.is_empty() {
            return Err(PackageBuildError("select at least one component".into()));
        }
        let local_database = self
            .components
            .iter()
            .any(|id| id.starts_with("aspen:"))
            .then(ComponentDatabase::simulation)
            .transpose()
            .map_err(|error| package(&error))?;
        if let Some(db) = &local_database {
            let missing: Vec<_> = self
                .components
                .iter()
                .filter(|id| id.starts_with("aspen:") && db.get(id).is_err())
                .map(String::as_str)
                .collect();
            if !missing.is_empty() {
                return Err(PackageBuildError(format!(
                    "Unavailable local components: {}. {}",
                    missing.join(", "),
                    LocalCatalog::health()
                )));
            }
        }
        if !self.pseudo_components.is_empty() && !self.variant.supports_pseudo_components() {
            return Err(PackageBuildError(format!(
                "{} does not support petroleum pseudo-components; select PR, PR-BM or SRK",
                self.variant.label()
            )));
        }
        let (lo, hi) = (self.ph_minimum_temperature_k, self.ph_maximum_temperature_k);
        let [t_lo, t_hi] = self.variant.temperature_range();
        if self.variant == PackageChoice::Amine {
            if !self.kij.is_empty()
                || !self.interaction_source.is_empty()
                || [lo, hi] != [t_lo, t_hi]
            {
                return Err(PackageBuildError(format!(
                    "{} uses a fixed screening interval of {t_lo}–{t_hi} K and accepts no cubic interactions.",
                    self.variant.label()
                )));
            }
            let amine = AminePackage::new(self.components.to_vec()).map_err(|e| package(&e))?;
            let model = AminePackage::model_metadata();
            let data = AminePackage::data_metadata();
            return Ok((
                Arc::new(amine),
                PackageMetadata {
                    model: model.identifier,
                    model_version: model.implementation_version,
                    data: data.identifier,
                    data_version: data.version,
                    caloric_reference: None,
                },
            ));
        }
        if !(lo.is_finite() && hi.is_finite() && (t_lo..=t_hi).contains(&lo))
            || !(t_lo..=t_hi).contains(&hi)
            || lo >= hi
        {
            return Err(PackageBuildError(format!(
                "PH search interval must be ordered and within {t_lo}..{t_hi} K"
            )));
        }
        if self.variant == PackageChoice::ReactiveMea {
            if !self.kij.is_empty() || !self.interaction_source.is_empty() {
                return Err(PackageBuildError(
                    "Reactive MEA uses embedded electrolyte parameters. Clear the cubic matrix and source."
                        .into(),
                ));
            }
            let amine = ReactiveMeaPackage::new(self.components.to_vec(), [lo, hi])
                .map_err(|error| package(&error))?;
            let model = ReactiveMeaPackage::model_metadata();
            let data = ReactiveMeaPackage::data_metadata();
            return Ok((
                Arc::new(amine),
                PackageMetadata {
                    model: model.identifier,
                    model_version: model.implementation_version,
                    data: data.identifier,
                    data_version: data.version,
                    caloric_reference: Some(ReactiveMeaPackage::REFERENCE.into()),
                },
            ));
        }
        if self.variant == PackageChoice::KclBrine {
            if !self.kij.is_empty() || !self.interaction_source.is_empty() {
                return Err(PackageBuildError(
                    "KCl-Brine uses embedded binary data. Clear the cubic matrix and source."
                        .into(),
                ));
            }
            let brine = KclBrinePackage::new(self.components.to_vec(), [lo, hi])
                .map_err(|e| package(&e))?;
            let model = KclBrinePackage::model_metadata();
            let data = KclBrinePackage::data_metadata();
            return Ok((
                Arc::new(brine),
                PackageMetadata {
                    model: model.identifier,
                    model_version: model.implementation_version,
                    data: data.identifier,
                    data_version: data.version,
                    caloric_reference: Some(KclBrinePackage::REFERENCE.into()),
                },
            ));
        }
        let entries = self
            .components
            .iter()
            .map(|id| Ok((ComponentId::new(id.clone()).map_err(|e| package(&e))?, 1.0)))
            .collect::<Result<Vec<_>, PackageBuildError>>()?;
        // The fractions only seed the model; each calculation supplies its own.
        let composition = Composition::new(
            CompositionBasis::Mole,
            entries,
            NormalizationPolicy::Normalize,
        )
        .map_err(|e| package(&e))?;
        let Some(cubic_variant) = self.variant.cubic_model() else {
            if !self.kij.is_empty() || !self.interaction_source.is_empty() {
                return Err(PackageBuildError(format!(
                    "{} uses embedded interactions. Clear the cubic matrix and source.",
                    self.variant.label()
                )));
            }
            if self.variant == PackageChoice::Refrigerant {
                let model =
                    RefrigerantPackage::new(self.components, [lo, hi]).map_err(|e| package(&e))?;
                let provenance = PackageMetadata {
                    model: RefrigerantPackage::LABEL.into(),
                    model_version: RefrigerantPackage::VERSION.into(),
                    data: model.data().identifier,
                    data_version: RefrigerantPackage::DATA_VERSION.into(),
                    caloric_reference: Some(model.reference().identifier),
                };
                return Ok((Arc::new(model), provenance));
            }
            if self.variant == PackageChoice::EosCg2021Water {
                let model = EosCgKnockoutPackage::new(self.components.to_vec(), [lo, hi])
                    .map_err(|e| package(&e))?;
                let provenance = PackageMetadata {
                    model: EosCgKnockoutPackage::LABEL.into(),
                    model_version: EosCgKnockoutPackage::VERSION.into(),
                    data: EosCgKnockoutPackage::DATA.into(),
                    data_version: EosCgKnockoutPackage::DATA_VERSION.into(),
                    caloric_reference: Some(EosCgKnockoutPackage::REFERENCE.into()),
                };
                return Ok((Arc::new(model), provenance));
            }
            if self.variant == PackageChoice::EosCg2021 {
                let model = EosCgPackage::new(self.components.to_vec(), [lo, hi])
                    .map_err(|e| package(&e))?;
                let provenance = PackageMetadata {
                    model: self.variant.label().into(),
                    model_version: EosCgPackage::VERSION.into(),
                    data: EosCgPackage::DATA.into(),
                    data_version: EosCgPackage::DATA_VERSION.into(),
                    caloric_reference: Some(EosCgPackage::REFERENCE.into()),
                };
                return Ok((Arc::new(model), provenance));
            }
            if self.variant == PackageChoice::AqueousHenryIdealGas {
                let model = ActivityModel::aqueous_henry(&composition).map_err(|e| package(&e))?;
                let provenance = PackageMetadata {
                    model: self.variant.label().into(),
                    model_version: model.metadata().implementation_version,
                    data: model.data_metadata().identifier.clone(),
                    data_version: model.data_metadata().version.clone(),
                    caloric_reference: Some(ActivityModel::caloric_reference().identifier),
                };
                let package_model = NrtlPackage::new(model, [lo, hi]).map_err(|e| package(&e))?;
                return Ok((Arc::new(package_model), provenance));
            }
            if self.variant == PackageChoice::NrtlIdealGas {
                let components = ComponentDatabase::embedded().map_err(|e| package(&e))?;
                let liquids = LiquidDatabase::embedded().map_err(|e| package(&e))?;
                let model = ActivityModel::from_databases(
                    &components,
                    &liquids,
                    &composition,
                    VaporModel::IdealGas,
                )
                .map_err(|e| package(&e))?;
                let metadata = model.metadata();
                let component_data =
                    components.metadata_for(self.components.iter().map(String::as_str));
                let liquid_data = liquids.metadata();
                let provenance = PackageMetadata {
                    model: self.variant.label().into(),
                    model_version: metadata.implementation_version,
                    data: format!("{} + {}", component_data.identifier, liquid_data.identifier),
                    data_version: format!("{} + {}", component_data.version, liquid_data.version),
                    caloric_reference: Some(ActivityModel::caloric_reference().identifier),
                };
                let nrtl = NrtlPackage::new(model, [lo, hi]).map_err(|e| package(&e))?;
                return Ok((Arc::new(nrtl), provenance));
            }
            let model = GergModel::new(&composition).map_err(|e| package(&e))?;
            let gerg = GergPackage::new(model, [lo, hi]).map_err(|e| package(&e))?;
            let provenance = PackageMetadata {
                model: self.variant.label().into(),
                model_version: GERG_MODEL_VERSION.into(),
                data: "NIST AGA8 GERG2008 2.01".into(),
                data_version: GERG_DATA_REVISION.into(),
                caloric_reference: Some(GERG_CALORIC_REFERENCE_ID.into()),
            };
            return Ok((Arc::new(gerg), provenance));
        };
        let options = PhFlashOptions {
            minimum_temperature_k: lo,
            maximum_temperature_k: hi,
            ..Default::default()
        };
        if !self.pseudo_components.is_empty()
            || self
                .components
                .iter()
                .any(|id| id.starts_with(thermo_data::PSEUDO_COMPONENT_PREFIX))
        {
            let cubic = crate::cubic_package_with_pseudo_components(
                cubic_variant,
                self.components,
                self.pseudo_components,
                self.kij.to_vec(),
                self.interaction_source.to_owned(),
                options,
            )
            .map_err(|e| package(&e))?;
            let db = crate::pseudo_component_database(self.components, self.pseudo_components)
                .map_err(|e| package(&e))?;
            let data = db.metadata_for(self.components.iter().map(String::as_str));
            let provenance = provenance_of(cubic.model(), data);
            return Ok((Arc::new(cubic), provenance));
        }
        let db = local_database
            .map_or_else(ComponentDatabase::embedded, Ok)
            .map_err(|e| package(&e))?;
        let model = CubicModel::new(
            &db,
            &composition,
            cubic_variant,
            self.kij.to_vec(),
            self.interaction_source.to_owned(),
        )
        .map_err(|e| package(&e))?;
        let data = db.metadata_for(self.components.iter().map(String::as_str));
        let [minimum, maximum] = model.caloric_temperature_range();
        if lo.max(minimum) >= hi.min(maximum) {
            return Err(PackageBuildError(format!(
                "PH search bounds do not overlap the component caloric interval {minimum}..={maximum} K"
            )));
        }
        let provenance = provenance_of(&model, data);
        // Separately labelled engineering liquid density (#228). It does not
        // change any EOS result, so the provenance and fingerprints of the
        // equilibrium results are unchanged; each density carries its own
        // model and data versions.
        let ids: Vec<&str> = self.components.iter().map(String::as_str).collect();
        let costald = CostaldDatabase::embedded().map_err(|e| package(&e))?;
        let mut cubic = CubicPackage::new(model, options);
        if ids.iter().all(|id| costald.get(id).is_ok()) {
            let density = CostaldLiquidDensity::from_databases(
                &db,
                &costald,
                &ChemsepLiquidDensityDatabase::embedded().map_err(|e| package(&e))?,
                &ids,
            )
            .map_err(|e| package(&e))?;
            cubic = cubic
                .with_engineering_liquid_density(density)
                .map_err(|e| package(&e))?;
        }
        Ok((Arc::new(cubic), provenance))
    }
}

fn provenance_of(model: &CubicModel, data: DataMetadata) -> PackageMetadata {
    let m = model.metadata();
    PackageMetadata {
        model: m.identifier,
        model_version: m.implementation_version,
        data: data.identifier,
        data_version: data.version,
        caloric_reference: None,
    }
}
