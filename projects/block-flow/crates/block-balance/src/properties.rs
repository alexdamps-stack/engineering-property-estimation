use std::collections::BTreeMap;

use property_packages::utility::{
    UtilityEvaluation, UtilityService, UtilitySpec, UtilityState, evaluate_utility,
};
use property_packages::{FlowsheetPackage, PackageInput, PackageMetadata};
use serde::{Deserialize, Serialize};

use crate::{Document, EnergySpec, FlowSpec, Id};

pub use property_packages::{PackageChoice, available_components_for};

pub const PROCESS_MODELS: [PackageChoice; 7] = [
    PackageChoice::PengRobinsonBostonMathias,
    PackageChoice::PengRobinson,
    PackageChoice::SoaveRedlichKwong,
    PackageChoice::NrtlIdealGas,
    PackageChoice::AqueousHenryIdealGas,
    PackageChoice::Gerg2008,
    PackageChoice::EosCg2021,
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessPackage {
    pub model: PackageChoice,
    pub components: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kij: Vec<Vec<f64>>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub interaction_source: String,
}

impl Default for ProcessPackage {
    fn default() -> Self {
        Self {
            model: PackageChoice::PengRobinsonBostonMathias,
            components: Vec::new(),
            kij: Vec::new(),
            interaction_source: String::new(),
        }
    }
}

impl ProcessPackage {
    pub fn clear_interactions(&mut self) {
        self.kij.clear();
        self.interaction_source.clear();
    }

    pub fn use_zero_interactions(&mut self) {
        self.kij = vec![vec![0.0; self.components.len()]; self.components.len()];
        self.interaction_source =
            "Explicit zero interaction approximation selected in Block Flow & Sankey".into();
    }

    fn with_package(
        &self,
        run: impl FnOnce(&dyn FlowsheetPackage, PackageMetadata) -> PropertyResults,
    ) -> Result<PropertyResults, String> {
        if !PROCESS_MODELS.contains(&self.model) {
            return Err(format!(
                "{} does not provide material enthalpy in this app.",
                self.model.label()
            ));
        }
        if self.model.uses_kij() && self.interaction_source.trim().is_empty() {
            return Err(
                "Supply cubic interaction parameters or explicitly choose zero interactions."
                    .into(),
            );
        }
        let [lo, hi] = self.model.temperature_range();
        let (package, metadata) = PackageInput {
            variant: self.model,
            components: &self.components,
            kij: &self.kij,
            interaction_source: &self.interaction_source,
            ph_minimum_temperature_k: lo,
            ph_maximum_temperature_k: hi,
            pseudo_components: &[],
        }
        .build()
        .map_err(|error| error.to_string())?;
        Ok(run(package.as_ref(), metadata))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StreamState {
    pub temperature_k: Option<f64>,
    pub pressure_pa: Option<f64>,
    pub mole_fractions: BTreeMap<String, f64>,
}

impl StreamState {
    pub(crate) fn is_finite(&self) -> bool {
        self.temperature_k.is_none_or(f64::is_finite)
            && self.pressure_pa.is_none_or(f64::is_finite)
            && self.mole_fractions.values().all(|value| value.is_finite())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UtilityEntry {
    pub spec: UtilitySpec,
    pub mass_rate_kg_s: Option<f64>,
}

impl UtilityEntry {
    pub fn new(service: UtilityService) -> Self {
        use UtilityService::*;
        let tp = UtilityState::TemperaturePressure {
            temperature_k: 0.0,
            pressure_pa: 0.0,
        };
        let humid = UtilityState::HumidAir {
            temperature_k: 0.0,
            pressure_pa: 0.0,
            humidity_ratio_kg_kg_dry_air: 0.0,
        };
        let (supply, return_state) = match service {
            SteamLp | SteamMp | SteamHp => (
                UtilityState::SaturatedSteam { pressure_pa: 0.0 },
                UtilityState::SaturatedCondensate { pressure_pa: 0.0 },
            ),
            HumidAir => (humid, humid),
            _ => (tp, tp),
        };
        Self {
            spec: UtilitySpec {
                service,
                supply,
                return_state,
                glycol_mass_fraction: None,
            },
            mass_rate_kg_s: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PropertyRequest {
    package: Option<ProcessPackage>,
    states: Vec<(Id, Option<StreamState>)>,
    utilities: Vec<(Id, UtilitySpec)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StreamEnthalpy {
    pub molar_enthalpy_j_mol: f64,
    pub molar_mass_kg_mol: f64,
    pub specific_enthalpy_j_kg: f64,
    pub caloric_reference: String,
    pub phases: usize,
    pub diagnostics: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct PropertyResults {
    request: Option<PropertyRequest>,
    pub package: Option<PackageMetadata>,
    pub setup_error: Option<String>,
    states: BTreeMap<Id, Result<StreamEnthalpy, String>>,
    utilities: BTreeMap<Id, Result<UtilityEvaluation, String>>,
}

impl PropertyResults {
    pub fn state(&self, id: Id) -> Option<&Result<StreamEnthalpy, String>> {
        self.states.get(&id)
    }

    pub fn utility(&self, id: Id) -> Option<&Result<UtilityEvaluation, String>> {
        self.utilities.get(&id)
    }

    pub(crate) fn is_current(&self, request: &PropertyRequest) -> bool {
        self.request.as_ref() == Some(request)
    }

    pub(crate) fn process_inputs(
        &self,
        id: Id,
        mass_rate_kg_s: Option<f64>,
    ) -> Option<CalculationInputs<'_>> {
        let request = self.request.as_ref()?;
        let package = request.package.as_ref()?;
        let state = request
            .states
            .iter()
            .find(|(flow, _)| *flow == id)?
            .1
            .as_ref()?;
        Some(CalculationInputs::Process {
            state,
            components: &package.components,
            kij: &package.kij,
            interaction_source: if package.model.uses_kij() {
                &package.interaction_source
            } else {
                "Embedded package interactions"
            },
            mass_rate_kg_s,
        })
    }

    pub(crate) fn utility_inputs(
        &self,
        id: Id,
        mass_rate_kg_s: Option<f64>,
    ) -> Option<CalculationInputs<'_>> {
        let (_, spec) = self
            .request
            .as_ref()?
            .utilities
            .iter()
            .find(|(flow, _)| *flow == id)?;
        Some(CalculationInputs::Utility {
            spec,
            interaction_source: "Embedded utility formulation",
            mass_rate_kg_s,
        })
    }
}

#[derive(Serialize)]
#[serde(tag = "operation", rename_all = "snake_case")]
pub(crate) enum CalculationInputs<'a> {
    Process {
        state: &'a StreamState,
        components: &'a [String],
        kij: &'a [Vec<f64>],
        interaction_source: &'a str,
        mass_rate_kg_s: Option<f64>,
    },
    Utility {
        spec: &'a UtilitySpec,
        interaction_source: &'static str,
        mass_rate_kg_s: Option<f64>,
    },
}

impl Document {
    pub fn property_request(&self) -> PropertyRequest {
        let states = self
            .flows
            .iter()
            .filter(|flow| {
                self.energy_enabled
                    && matches!(
                        flow.spec,
                        FlowSpec::Material {
                            energy: Some(EnergySpec::FromState),
                            ..
                        }
                    )
            })
            .map(|flow| (flow.id, flow.state.clone()))
            .collect();
        PropertyRequest {
            package: self.process_package.clone(),
            states,
            utilities: self
                .flows
                .iter()
                .filter(|_| self.energy_enabled)
                .filter_map(|flow| flow.utility.as_ref().map(|utility| (flow.id, utility.spec)))
                .collect(),
        }
    }
}

impl PropertyRequest {
    pub fn is_empty(&self) -> bool {
        self.states.is_empty() && self.utilities.is_empty()
    }

    pub fn calculate(self) -> PropertyResults {
        let calculated = match (&self.package, self.states.is_empty()) {
            (_, true) => Ok(PropertyResults::default()),
            (Some(configuration), false) => {
                configuration.with_package(|package, metadata| PropertyResults {
                    states: self
                        .states
                        .iter()
                        .map(|(id, state)| {
                            let result = state
                                .as_ref()
                                .ok_or_else(|| {
                                    "Enter a temperature, pressure and composition.".into()
                                })
                                .and_then(|state| calculate_state(package, &metadata, state));
                            (*id, result)
                        })
                        .collect(),
                    package: Some(metadata),
                    ..PropertyResults::default()
                })
            }
            (None, false) => Err("Select a process property package.".into()),
        };
        let mut results = calculated.unwrap_or_else(|error| PropertyResults {
            setup_error: Some(error),
            ..PropertyResults::default()
        });
        results.utilities = self
            .utilities
            .iter()
            .map(|(id, specification)| {
                (
                    *id,
                    evaluate_utility(specification).map_err(|error| error.to_string()),
                )
            })
            .collect();
        results.request = Some(self);
        results
    }
}

fn calculate_state(
    package: &dyn FlowsheetPackage,
    metadata: &PackageMetadata,
    state: &StreamState,
) -> Result<StreamEnthalpy, String> {
    let temperature = state.temperature_k.ok_or("Enter the stream temperature.")?;
    let pressure = state
        .pressure_pa
        .ok_or("Enter the absolute stream pressure.")?;
    let ids = package.component_ids();
    for (id, fraction) in &state.mole_fractions {
        if !fraction.is_finite() || !(0.0..=1.0).contains(fraction) {
            return Err(format!("Invalid mole fraction for {id}."));
        }
        if *fraction != 0.0 && !ids.contains(&id.as_str()) {
            return Err(format!(
                "{id} has a nonzero mole fraction and is outside the package roster."
            ));
        }
    }
    let fractions: Vec<_> = ids
        .iter()
        .map(|id| state.mole_fractions.get(*id).copied().unwrap_or_default())
        .collect();
    package
        .validate_composition(&fractions)
        .map_err(|error| error.to_string())?;
    let equilibrium = package
        .tp(&fractions, temperature, pressure)
        .map_err(|error| error.to_string())?;
    let first = equilibrium
        .phases
        .first()
        .ok_or("The package returned no phase.")?;
    let caloric_reference = &first.state.caloric_reference.identifier;
    if caloric_reference.trim().is_empty()
        || equilibrium
            .phases
            .iter()
            .any(|phase| phase.state.caloric_reference.identifier != *caloric_reference)
        || metadata
            .caloric_reference
            .as_ref()
            .is_some_and(|reference| reference != caloric_reference)
    {
        return Err("The package returned an incompatible caloric reference.".into());
    }
    let molar_mass_kg_mol = equilibrium.molar_mass_kg_mol();
    let molar_enthalpy_j_mol = equilibrium.enthalpy();
    let specific_enthalpy_j_kg = molar_enthalpy_j_mol / molar_mass_kg_mol;
    if !(molar_mass_kg_mol.is_finite()
        && molar_mass_kg_mol > 0.0
        && specific_enthalpy_j_kg.is_finite())
    {
        return Err("The package did not return a finite specific enthalpy.".into());
    }
    Ok(StreamEnthalpy {
        molar_mass_kg_mol,
        molar_enthalpy_j_mol,
        specific_enthalpy_j_kg,
        caloric_reference: caloric_reference.clone(),
        phases: equilibrium.phases.len(),
        diagnostics: equilibrium
            .diagnostics
            .iter()
            .map(|diagnostic| format!("{}: {}", diagnostic.code, diagnostic.message))
            .collect(),
    })
}
