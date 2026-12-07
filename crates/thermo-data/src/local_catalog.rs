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
}

impl CatalogReaction {
    pub fn matches(&self, components: &[String]) -> bool {
        self.coefficients
            .iter()
            .all(|(id, _)| components.contains(id))
    }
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
        if catalog.schema != "local-aspen-catalog-v1" || catalog.version.is_empty() {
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
}
