//! Optional, machine-local catalog prepared from the user's source databases.

use std::{
    fmt,
    path::{Path, PathBuf},
    sync::OnceLock,
};

use serde::Deserialize;
use thermo_types::CalculationError;

use crate::{Component, ComponentDatabase, Extension, Record};

#[derive(Debug, Deserialize)]
pub struct CatalogReaction {
    pub name: String,
    pub source: String,
    pub coefficients: Vec<(String, f64)>,
    #[serde(default)]
    pub kinetics: Option<CatalogKinetics>,
    #[serde(default)]
    pub equilibrium: Option<CatalogEquilibrium>,
}

impl CatalogReaction {
    pub fn matches(&self, components: &[String]) -> bool {
        self.component_ids()
            .all(|id| components.iter().any(|component| component == id))
    }

    /// Includes species appearing only in rate orders, such as a catalyst.
    pub fn component_ids(&self) -> impl Iterator<Item = &str> {
        self.coefficients.iter().map(|(id, _)| id.as_str()).chain(
            self.kinetics
                .iter()
                .flat_map(CatalogKinetics::terms)
                .flat_map(|term| term.orders.iter().map(|(id, _)| id.as_str())),
        )
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogKinetics {
    pub phase: CatalogReactingPhase,
    pub basis: CatalogConcentrationBasis,
    pub rate_basis: CatalogRateBasis,
    pub forward: CatalogRateTerm,
    #[serde(default)]
    pub reverse: Option<CatalogRateTerm>,
}

impl CatalogKinetics {
    fn terms(&self) -> impl Iterator<Item = &CatalogRateTerm> {
        std::iter::once(&self.forward).chain(self.reverse.iter())
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalogReactingPhase {
    Vapor,
    Liquid,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalogConcentrationBasis {
    MolarConcentration,
    MassConcentration,
    MoleFraction,
    MassFraction,
    PartialPressure,
    Fugacity,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalogRateBasis {
    ReactorVolume,
    CatalystMass,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogRateTerm {
    pub pre_exponential: f64,
    pub activation_energy_j_mol: f64,
    pub temperature_exponent: f64,
    #[serde(default)]
    pub reference_temperature_k: Option<f64>,
    pub orders: Vec<(String, f64)>,
}

/// ln K = a + b/T + c ln(T) + d T, with T in kelvin and a 1 bar standard state.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogEquilibrium {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
}

fn validate_kinetics(
    reaction: &CatalogReaction,
    db: &ComponentDatabase,
) -> Result<(), CalculationError> {
    for term in reaction.kinetics.iter().flat_map(CatalogKinetics::terms) {
        if !term.pre_exponential.is_finite()
            || term.pre_exponential < 0.0
            || !term.activation_energy_j_mol.is_finite()
            || !term.temperature_exponent.is_finite()
            || term
                .reference_temperature_k
                .is_some_and(|t| !t.is_finite() || t <= 0.0)
        {
            return Err(invalid(format!(
                "invalid rate constant in {}",
                reaction.name
            )));
        }
        let mut ids = std::collections::BTreeSet::new();
        for (id, order) in &term.orders {
            db.get(id)?;
            if !order.is_finite() || !ids.insert(id) {
                return Err(invalid(format!("invalid rate order in {}", reaction.name)));
            }
        }
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
pub struct LocalCatalog {
    schema: String,
    pub(crate) version: String,
    components: Vec<Record>,
    pub reactions: Vec<CatalogReaction>,
}

/// Health of the optional catalog sampled once per process.
#[derive(Debug)]
pub enum LocalCatalogHealth {
    NotConfigured,
    Unavailable(CalculationError),
    Loaded { path: PathBuf, version: String },
}

impl fmt::Display for LocalCatalogHealth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotConfigured => {
                f.write_str("No local catalog configured. Built-in data is active.")
            }
            Self::Unavailable(error) => write!(
                f,
                "{error}. Built-in data is active. Restart after correcting the catalog."
            ),
            Self::Loaded { path, version } => write!(
                f,
                "Local catalog {version} loaded from {}. Restart to pick up changes.",
                path.display()
            ),
        }
    }
}

struct CatalogSnapshot {
    health: LocalCatalogHealth,
    loaded: Option<(LocalCatalog, ComponentDatabase)>,
}

impl CatalogSnapshot {
    fn load(path: Option<&Path>, explicitly_configured: bool) -> Self {
        let absent = || Self {
            health: LocalCatalogHealth::NotConfigured,
            loaded: None,
        };
        let Some(path) = path else {
            return absent();
        };
        let unavailable = |cause: &dyn fmt::Display| Self {
            health: LocalCatalogHealth::Unavailable(invalid(format!(
                "{}: {cause}",
                path.display()
            ))),
            loaded: None,
        };
        let content = match std::fs::read_to_string(path) {
            Ok(content) => content,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return if explicitly_configured {
                    unavailable(&"configured file is missing")
                } else {
                    absent()
                };
            }
            Err(error) => return unavailable(&error),
        };
        match LocalCatalog::parse(&content) {
            Ok((catalog, database)) => Self {
                health: LocalCatalogHealth::Loaded {
                    path: path.into(),
                    version: catalog.version.clone(),
                },
                loaded: Some((catalog, database)),
            },
            Err(error) => unavailable(&error),
        }
    }
}

fn snapshot() -> &'static CatalogSnapshot {
    static CATALOG: OnceLock<CatalogSnapshot> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let configured = std::env::var_os("FLOWSHEET_LOCAL_CATALOG").map(PathBuf::from);
        if let Some(path) = &configured {
            return CatalogSnapshot::load(Some(path), true);
        }
        CatalogSnapshot::load(default_catalog_path().as_deref(), false)
    })
}

impl LocalCatalog {
    pub fn load() -> Result<Option<&'static Self>, CalculationError> {
        match Self::health() {
            LocalCatalogHealth::Unavailable(error) => Err(error.clone()),
            _ => Ok(snapshot().loaded.as_ref().map(|(catalog, _)| catalog)),
        }
    }

    pub fn health() -> &'static LocalCatalogHealth {
        &snapshot().health
    }

    pub(crate) fn database() -> Option<&'static ComponentDatabase> {
        snapshot().loaded.as_ref().map(|(_, database)| database)
    }

    fn parse(content: &str) -> Result<(Self, ComponentDatabase), CalculationError> {
        let catalog: Self = serde_json::from_str(content).map_err(invalid)?;
        if !matches!(
            catalog.schema.as_str(),
            "local-aspen-catalog-v1" | "local-aspen-catalog-v2"
        ) || catalog.version.is_empty()
        {
            return Err(invalid("unexpected catalog schema or missing version"));
        }
        let mut db = ComponentDatabase::embedded()?;
        catalog.extend(&mut db)?;
        for reaction in &catalog.reactions {
            let mut positive = false;
            let mut negative = false;
            let mut balance = std::collections::BTreeMap::<String, f64>::new();
            for (index, (id, coefficient)) in reaction.coefficients.iter().enumerate() {
                if !coefficient.is_finite()
                    || *coefficient == 0.0
                    || reaction.coefficients[..index]
                        .iter()
                        .any(|(other, _)| other == id)
                {
                    return Err(invalid(format!("invalid coefficient in {}", reaction.name)));
                }
                positive |= *coefficient > 0.0;
                negative |= *coefficient < 0.0;
                for (element, count) in db.get(id)?.elements() {
                    *balance.entry(element).or_default() += coefficient * f64::from(count);
                }
            }
            if !positive || !negative || balance.values().any(|v| v.abs() > 1e-8) {
                return Err(invalid(format!("unbalanced equation in {}", reaction.name)));
            }
            validate_kinetics(reaction, &db)?;
        }
        Ok((catalog, db))
    }

    pub(crate) fn extend(&self, db: &mut ComponentDatabase) -> Result<(), CalculationError> {
        for mut record in self.components.iter().cloned() {
            let id = record.id.as_str();
            thermo_types::ComponentId::new(id)?;
            let constants = &record.constants;
            let [lo, join, hi] = record.ideal_gas.breaks;
            if !id.starts_with("aspen:")
                || db
                    .components
                    .iter()
                    // Existing projects may use a local ID for a compound
                    // that became available in the built-in catalog later.
                    .any(|c| c.id() == id || (c.is_local_catalog() && c.cas() == record.cas))
                || !(constants.tc.is_finite() && constants.tc > 0.0)
                || !(constants.pc.is_finite() && constants.pc > 0.0)
                || !constants.acentric_factor.is_finite()
                || !(0.0 < lo && lo <= 200.0 && lo < join && join < hi && hi >= 600.0)
                || !hi.is_finite()
                || record
                    .ideal_gas
                    .coefficients
                    .iter()
                    .flatten()
                    .any(|v| !v.is_finite())
            {
                return Err(invalid(format!("invalid or duplicate component {id}")));
            }
            thermo_types::MolarMass::new(constants.molar_mass_kg_per_mol)?;
            crate::parse_formula(&record.formula)?;
            record.extension = Extension::Local;
            db.components.push(Component(record));
        }
        db.local_version = Some(self.version.clone());
        Ok(())
    }
}

fn invalid(err: impl std::fmt::Display) -> CalculationError {
    CalculationError::MissingParameter(format!("local Aspen catalog: {err}"))
}

fn default_catalog_path() -> Option<PathBuf> {
    let data_dir = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
            })
    };
    data_dir.map(|dir| {
        dir.join("property-estimation-prototype")
            .join("local-catalog.json")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picker_requires_all_species_and_rejects_unbalanced_catalog_entries() {
        let input = r#"{
            "schema":"local-aspen-catalog-v1", "version":"test", "components":[],
            "reactions":[{
                "name":"Water–gas shift", "source":"test",
                "coefficients":[["carbon-monoxide",-1],["water",-1],["carbon-dioxide",1],["hydrogen",1]]
            }]
        }"#;
        let (catalog, _) = LocalCatalog::parse(input).unwrap();
        assert!(catalog.reactions[0].kinetics.is_none());
        assert!(catalog.reactions[0].equilibrium.is_none());
        let components = [
            "nitrogen",
            "hydrogen",
            "water",
            "carbon-dioxide",
            "carbon-monoxide",
        ]
        .map(String::from);
        assert!(catalog.reactions[0].matches(&components));
        assert!(!catalog.reactions[0].matches(&components[..4]));
        assert!(
            LocalCatalog::parse(&input.replace(r#"["hydrogen",1]"#, r#"["hydrogen",2]"#)).is_err()
        );
    }

    #[test]
    fn rate_order_species_must_exist_and_belong_to_the_project() {
        let input = r#"{
            "schema":"local-aspen-catalog-v2", "version":"test", "components":[],
            "reactions":[{
                "name":"Hydrogen oxidation", "source":"synthetic rate-order fixture",
                "coefficients":[["hydrogen",-2],["oxygen",-1],["water",2]],
                "kinetics":{
                    "phase":"vapor", "basis":"partial_pressure", "rate_basis":"reactor_volume",
                    "forward":{
                        "pre_exponential":1, "activation_energy_j_mol":0, "temperature_exponent":0,
                        "orders":[["argon",1]]
                    }
                }
            }]
        }"#;
        let (catalog, _) = LocalCatalog::parse(input).unwrap();
        let project = ["hydrogen", "oxygen", "water", "argon"].map(String::from);
        assert!(!catalog.reactions[0].matches(&project[..3]));
        assert!(catalog.reactions[0].matches(&project));
        assert!(LocalCatalog::parse(&input.replace("argon", "unknown-species")).is_err());
        assert!(
            LocalCatalog::parse(&input.replace(r#"["argon",1]"#, r#"["argon",1],["argon",2]"#))
                .is_err()
        );
    }
}
