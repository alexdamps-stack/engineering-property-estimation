//! Property package selection stored in a project.

use std::sync::{Arc, OnceLock};

pub use property_packages::PackageChoice;
use property_packages::{
    AminePackage, EosCgKnockoutPackage, FlowsheetPackage, KclBrinePackage, PackageInput,
    ReactiveMeaPackage, RefrigerantPackage,
};
use serde::{Deserialize, Serialize};
use thermo_data::{COMPONENT_DATASET_ID, PseudoComponentInput};
use thermo_models::{CUBIC_TEMPERATURE_RANGE_K, CubicVariant};

use crate::{Fingerprint, ProjectError};

const LEGACY_PR_BM_ID: &str = "PR-exact-BM-Clapeyron-0.6.30";
const LEGACY_COMPONENT_DATASET_ID: &str = "coolprop-7.2-cubic-cantera-3.2-nasa7";

/// Existing name for the PR and PR-BM selection API.
pub type CubicVariantChoice = PackageChoice;

/// The project package and component roster. Stream cutters can assign
/// a compatible alternate model downstream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackageSelection {
    pub variant: PackageChoice,
    /// Ordered component identifiers from the embedded database.
    pub components: Vec<String>,
    /// Full symmetric cubic interaction matrix in component order. Empty for embedded packages.
    #[serde(default)]
    pub kij: Vec<Vec<f64>>,
    /// Source of the interaction values, or an explicit approximation note.
    #[serde(default)]
    pub interaction_source: String,
    /// Lower PH search temperature, K. For Amine, the fixed screening lower bound.
    pub ph_minimum_temperature_k: f64,
    /// Upper PH search temperature, K. For Amine, the fixed screening upper bound.
    pub ph_maximum_temperature_k: f64,
    /// Characterisation inputs of the petroleum pseudo-components (#229)
    /// listed in `components`, cubic packages only. Every derived constant is
    /// recomputed from these inputs when the package is built.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pseudo_components: Vec<PseudoComponentInput>,
}

/// Model, data and engine identity recorded with results. The fingerprint
/// treats aliases of the same model and dataset as the same identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Provenance {
    /// [`crate::ENGINE_REVISION`] of the producing program.
    pub engine: String,
    /// Model identifier, for example `PR-exact-BM`.
    pub model: String,
    /// Model implementation version.
    pub model_version: String,
    /// Component dataset identifier.
    pub data: String,
    /// Component dataset version.
    pub data_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caloric_reference: Option<String>,
}

impl Provenance {
    pub(crate) fn update_identifiers(&mut self) {
        if self.model == LEGACY_PR_BM_ID {
            self.model = CubicVariant::PengRobinsonBostonMathias.identifier().into();
        }
        if self.data == LEGACY_COMPONENT_DATASET_ID {
            self.data = COMPONENT_DATASET_ID.into();
        }
    }

    /// Use the original identifiers in the serialized hash input so a label
    /// change alone does not make existing results stale.
    pub(crate) fn fingerprint_identity(&self) -> Self {
        let mut identity = self.clone();
        if self.model == CubicVariant::PengRobinsonBostonMathias.identifier() {
            identity.model = LEGACY_PR_BM_ID.into();
        }
        if self.data == COMPONENT_DATASET_ID {
            identity.data = LEGACY_COMPONENT_DATASET_ID.into();
        }
        identity
    }
}

impl PackageSelection {
    /// A selection with an explicitly chosen all-zero interaction matrix.
    /// `source` must say that this is an approximation and why it was chosen.
    pub fn zero_interactions(
        variant: CubicVariantChoice,
        components: Vec<String>,
        source: impl Into<String>,
    ) -> Self {
        let n = components.len();
        Self {
            variant,
            components,
            kij: vec![vec![0.0; n]; n],
            interaction_source: source.into(),
            ph_minimum_temperature_k: CUBIC_TEMPERATURE_RANGE_K[0],
            ph_maximum_temperature_k: CUBIC_TEMPERATURE_RANGE_K[1],
            pseudo_components: Vec::new(),
        }
    }

    /// Identifiers of all components in the embedded database.
    pub fn available_components() -> Result<Vec<String>, ProjectError> {
        property_packages::available_components().map_err(|error| ProjectError::Package(error.0))
    }

    pub fn available_components_for(variant: PackageChoice) -> Result<Vec<String>, ProjectError> {
        property_packages::available_components_for(variant)
            .map_err(|error| ProjectError::Package(error.0))
    }

    /// Why this selection cannot switch to `variant` without losing or
    /// invalidating inputs, or `None` if it can. A package that cannot use
    /// the stored pseudo-components, or that has no data for a selected
    /// component, is refused; nothing is removed to make a switch possible.
    pub fn model_change_refusal(&self, variant: PackageChoice) -> Option<String> {
        if variant == self.variant {
            return None;
        }
        if !self.pseudo_components.is_empty() && !variant.supports_pseudo_components() {
            return Some(format!(
                "{} does not support petroleum pseudo-components, and this project carries {} \
                 ({}). Choose PR, PR-BM or SRK.",
                variant.label(),
                self.pseudo_components.len(),
                self.pseudo_components
                    .iter()
                    .map(|p| p.id.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if variant == PackageChoice::Amine && !self.has_amine_roster() {
            return Some(AminePackage::ROSTER_REQUIREMENT.into());
        }
        if variant == PackageChoice::Refrigerant
            && !RefrigerantPackage::accepts_roster(&self.components)
        {
            return Some(RefrigerantPackage::ROSTER_REQUIREMENT.into());
        }
        if variant == PackageChoice::EosCg2021Water
            && !EosCgKnockoutPackage::accepts_roster(&self.components)
        {
            return Some(EosCgKnockoutPackage::ROSTER_REQUIREMENT.into());
        }
        if variant == PackageChoice::ReactiveMea
            && !ReactiveMeaPackage::accepts_roster(&self.components)
        {
            return Some(ReactiveMeaPackage::ROSTER_REQUIREMENT.into());
        }
        if variant == PackageChoice::KclBrine && !KclBrinePackage::accepts_roster(&self.components)
        {
            return Some(KclBrinePackage::ROSTER_REQUIREMENT.into());
        }
        // The cubic packages share the embedded component database.
        if variant.uses_kij() {
            if self
                .components
                .iter()
                .any(|id| id == thermo_data::kcl_water::KCL_COMPONENT_ID)
            {
                return Some(format!(
                    "{} has no cubic or ideal-gas data for potassium_chloride.",
                    variant.label(),
                ));
            }
            if self.components.iter().any(|id| id == "monoethanolamine") {
                return Some(format!(
                    "{} has no cubic or ideal-gas data for monoethanolamine.",
                    variant.label(),
                ));
            }
            return None;
        }
        match Self::available_components_for(variant) {
            Ok(ids) => {
                let missing: Vec<&str> = self
                    .components
                    .iter()
                    .filter(|id| !ids.contains(id))
                    .map(String::as_str)
                    .collect();
                if missing.is_empty()
                    && variant == PackageChoice::AqueousHenryIdealGas
                    && !self.components.iter().any(|id| id == "water")
                {
                    return Some("Aqueous-Henry-IG requires water in the component roster.".into());
                }
                (!missing.is_empty()).then(|| {
                    format!(
                        "{} has no data for {}. It supports {}.",
                        variant.label(),
                        missing.join(", "),
                        ids.join(", ")
                    )
                })
            }
            Err(error) => Some(error.to_string()),
        }
    }

    fn has_amine_roster(&self) -> bool {
        self.components.len() == AminePackage::COMPONENTS.len()
            && AminePackage::COMPONENTS.iter().all(|id| {
                self.components
                    .iter()
                    .any(|component| component.as_str() == *id)
            })
    }

    /// The selection with another model. Pseudo-components are always kept:
    /// a package that cannot use them fails to build with an explicit error
    /// instead of dropping them (check [`Self::model_change_refusal`] first).
    pub fn with_model(&self, variant: PackageChoice, zero_kij_source: &str) -> Self {
        use PackageChoice::{PengRobinson, PengRobinsonBostonMathias};
        if variant == self.variant
            || matches!(
                (self.variant, variant),
                (PengRobinson, PengRobinsonBostonMathias)
                    | (PengRobinsonBostonMathias, PengRobinson)
            )
        {
            return Self {
                variant,
                ..self.clone()
            };
        }
        let mut selection = Self::default_for(variant, self.components.clone(), zero_kij_source);
        // Pseudo-components are never dropped. With a cubic model the new
        // zero matrix carries the caller's explicit approximation note and
        // the PH interval stays within the pseudo-component cp domain; with
        // any other model the build refuses them explicitly.
        selection.pseudo_components = self.pseudo_components.clone();
        if !selection.pseudo_components.is_empty() && variant.supports_pseudo_components() {
            selection.ph_minimum_temperature_k = self.ph_minimum_temperature_k;
            selection.ph_maximum_temperature_k = self.ph_maximum_temperature_k;
        }
        selection
    }

    /// A cubic selection of database components followed by characterised
    /// pseudo-components, with a complete interaction matrix in that order
    /// and its source (or explicit approximation note). The PH search
    /// interval is set to [`property_packages::PSEUDO_CUBIC_TEMPERATURE_RANGE_K`],
    /// the cubic envelope within the Kesler–Lee ideal-gas domain.
    pub fn with_pseudo_components(
        variant: PackageChoice,
        database_components: Vec<String>,
        pseudo_components: Vec<PseudoComponentInput>,
        kij: Vec<Vec<f64>>,
        interaction_source: impl Into<String>,
    ) -> Self {
        let mut components = database_components;
        components.extend(pseudo_components.iter().map(|p| p.id.clone()));
        let [lo, hi] = property_packages::PSEUDO_CUBIC_TEMPERATURE_RANGE_K;
        Self {
            variant,
            components,
            kij,
            interaction_source: interaction_source.into(),
            ph_minimum_temperature_k: lo,
            ph_maximum_temperature_k: hi,
            pseudo_components,
        }
    }

    pub fn default_for(
        variant: PackageChoice,
        components: Vec<String>,
        zero_kij_source: &str,
    ) -> Self {
        if variant.uses_kij() {
            return Self::zero_interactions(variant, components, zero_kij_source);
        }
        let [lo, hi] = variant.temperature_range();
        Self {
            variant,
            components,
            kij: Vec::new(),
            interaction_source: String::new(),
            ph_minimum_temperature_k: lo,
            ph_maximum_temperature_k: hi,
            pseudo_components: Vec::new(),
        }
    }

    /// Builds the immutable package. Each call creates a new package
    /// identity; result currency in this crate is decided by fingerprints.
    pub fn build(&self) -> Result<Arc<dyn FlowsheetPackage>, ProjectError> {
        Ok(self.build_with_model()?.0)
    }

    /// Builds the package once together with its provenance and package
    /// fingerprint, for [`crate::solve_project`]. The prepared package
    /// remembers the selection it was built from, so a solve refuses a
    /// package that does not belong to the project being solved.
    pub fn prepare(&self) -> Result<PreparedPackage, ProjectError> {
        let (package, provenance) = self.build_with_model()?;
        let fingerprint = crate::fingerprint::package_fingerprint(self, &provenance);
        Ok(PreparedPackage {
            selection: self.clone(),
            package,
            provenance,
            fingerprint,
            cutter_alternate: Arc::new(OnceLock::new()),
        })
    }

    /// Model/data/engine identity of results computed with this selection.
    pub fn provenance(&self) -> Result<Provenance, ProjectError> {
        Ok(self.build_with_model()?.1)
    }

    fn build_with_model(&self) -> Result<(Arc<dyn FlowsheetPackage>, Provenance), ProjectError> {
        let (package, metadata) = PackageInput {
            variant: self.variant,
            components: &self.components,
            kij: &self.kij,
            interaction_source: &self.interaction_source,
            ph_minimum_temperature_k: self.ph_minimum_temperature_k,
            ph_maximum_temperature_k: self.ph_maximum_temperature_k,
            pseudo_components: &self.pseudo_components,
        }
        .build()
        .map_err(|error| ProjectError::Package(error.0))?;
        Ok((
            package,
            Provenance {
                engine: crate::ENGINE_REVISION.into(),
                model: metadata.model,
                model_version: metadata.model_version,
                data: metadata.data,
                data_version: metadata.data_version,
                caloric_reference: metadata.caloric_reference,
            },
        ))
    }
}

/// A package built from one [`PackageSelection`], with the provenance and
/// package fingerprint of the results it produces. Prepare it once per
/// selection with [`PackageSelection::prepare`] and reuse it for every solve
/// of that selection; [`crate::solve_project`] builds nothing itself.
#[derive(Debug, Clone)]
pub struct PreparedPackage {
    selection: PackageSelection,
    package: Arc<dyn FlowsheetPackage>,
    provenance: Provenance,
    fingerprint: Fingerprint,
    cutter_alternate: Arc<OnceLock<Result<Self, ProjectError>>>,
}

impl PreparedPackage {
    /// The other PR variant, with the same components, interactions, and PH
    /// interval. Construct it only for projects that contain a stream cutter.
    pub fn cutter_alternate(&self) -> Result<&Self, ProjectError> {
        self.cutter_alternate
            .get_or_init(|| {
                use PackageChoice::{PengRobinson, PengRobinsonBostonMathias};
                let variant = match self.selection.variant {
                    PengRobinson => PengRobinsonBostonMathias,
                    PengRobinsonBostonMathias => PengRobinson,
                    _ => return Err(cutter_package_error()),
                };
                if self.package.stream_cutter_basis().is_none() {
                    return Err(cutter_package_error());
                }
                PackageSelection {
                    variant,
                    ..self.selection.clone()
                }
                .prepare()
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    /// The selection this package was built from.
    pub fn selection(&self) -> &PackageSelection {
        &self.selection
    }

    /// The built property package.
    pub fn package(&self) -> &dyn FlowsheetPackage {
        self.package.as_ref()
    }

    /// Provenance recorded with results of this package.
    pub fn provenance(&self) -> &Provenance {
        &self.provenance
    }

    /// Package fingerprint; equal to [`crate::Fingerprints::package`] of
    /// the selection.
    pub fn fingerprint(&self) -> Fingerprint {
        self.fingerprint
    }
}

fn cutter_package_error() -> ProjectError {
    ProjectError::Package(
        "stream cutters require PR or PR-BM with canonical database components".into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fingerprint::package_fingerprint;
    use crate::{Currency, Fingerprints, Project, demonstration, solve_project};
    use std::ops::ControlFlow;

    #[test]
    fn previous_engine_results_load_as_stale() {
        let mut project = demonstration(CubicVariantChoice::PengRobinson);
        let package = project.package.prepare().unwrap();
        let mut results =
            solve_project(&project, &package, |_| ControlFlow::Continue(()), 0).unwrap();
        results.provenance.engine = "flowsheet-core a10-tears-v1".into();
        let old_package = package_fingerprint(&project.package, &results.provenance);
        let old = Fingerprints::compute_with(&project.flowsheet, &project.feeds, Some(old_package));
        for (id, result) in &mut results.units {
            result.fingerprint = old.units[id];
        }
        for (id, result) in &mut results.streams {
            result.fingerprint = old.stream(&project.flowsheet, *id).unwrap();
        }
        project.results = Some(results);

        let loaded = Project::from_json(&project.to_json().unwrap()).unwrap();
        let results = loaded.results.as_ref().unwrap();
        let current = loaded.fingerprints();
        for unit in loaded.flowsheet.units() {
            assert_eq!(results.unit_currency(unit.id, &old), Currency::Current);
            assert_eq!(results.unit_currency(unit.id, &current), Currency::Stale);
        }
        for stream in loaded.flowsheet.streams() {
            assert_eq!(
                results.stream_currency(&loaded.flowsheet, stream.id, &old),
                Currency::Current
            );
            assert_eq!(
                results.stream_currency(&loaded.flowsheet, stream.id, &current),
                Currency::Stale
            );
        }
    }

    #[test]
    fn invalid_selections_are_rejected_without_defaults() {
        let ok = PackageSelection::zero_interactions(
            CubicVariantChoice::PengRobinson,
            vec!["methane".into(), "ethane".into()],
            "test approximation",
        );
        assert!(ok.build().is_ok());

        let mut empty = ok.clone();
        empty.components.clear();
        empty.kij.clear();
        assert!(empty.build().is_err());

        let mut missing_pair = ok.clone();
        missing_pair.kij = vec![vec![0.0; 2]];
        assert!(missing_pair.build().is_err());

        let mut no_source = ok.clone();
        no_source.interaction_source = " ".into();
        assert!(no_source.build().is_err());

        let mut unknown = ok.clone();
        unknown.components[1] = "unobtainium".into();
        assert!(unknown.build().is_err());

        let mut bounds = ok.clone();
        bounds.ph_maximum_temperature_k = 700.0;
        assert!(bounds.build().is_err());
        bounds.ph_maximum_temperature_k = 150.0;
        assert!(bounds.build().is_err());
    }

    #[test]
    fn provenance_names_model_and_data() {
        let sel = PackageSelection::zero_interactions(
            CubicVariantChoice::PengRobinsonBostonMathias,
            vec!["methane".into()],
            "test approximation",
        );
        let p = sel.provenance().unwrap();
        assert_eq!(p.engine, crate::ENGINE_REVISION);
        assert!(p.model.contains("BM"));
        assert!(!p.data_version.is_empty());
        assert!(
            PackageSelection::available_components()
                .unwrap()
                .contains(&"methane".to_string())
        );
    }
}
