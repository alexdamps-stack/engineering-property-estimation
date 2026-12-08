use std::collections::BTreeMap;

use flowsheet_core::{
    DryConstituentSpec, ParticleFeedSpec, ParticlePopulationSpec, SolidPropertyInput,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ParticleFeedRecord {
    pub carrier_temperature_k: Option<f64>,
    pub pressure_pa: Option<f64>,
    pub carrier_molar_flow_mol_s: f64,
    pub populations: Vec<ParticlePopulationRecord>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParticlePopulationRecord {
    pub name: String,
    pub temperature_k: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mesh_edges_m: Vec<f64>,
    pub dry_constituents: Vec<DryConstituentRecord>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub retained_liquid_kg_s: BTreeMap<String, f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DryConstituentRecord {
    pub component: String,
    pub class_mass_kg_s: Vec<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub properties: Option<SolidPropertyInput>,
}

impl ParticleFeedRecord {
    pub(crate) fn numbers(&self) -> impl Iterator<Item = f64> + '_ {
        [self.carrier_molar_flow_mol_s]
            .into_iter()
            .chain(self.carrier_temperature_k)
            .chain(self.pressure_pa)
            .chain(
                self.populations
                    .iter()
                    .flat_map(ParticlePopulationRecord::numbers),
            )
    }
}

impl ParticlePopulationRecord {
    pub(crate) fn numbers(&self) -> impl Iterator<Item = f64> + '_ {
        [self.temperature_k]
            .into_iter()
            .chain(self.mesh_edges_m.iter().copied())
            .chain(self.retained_liquid_kg_s.values().copied())
            .chain(self.dry_constituents.iter().flat_map(|c| {
                c.class_mass_kg_s
                    .iter()
                    .copied()
                    .chain(c.properties.iter().flat_map(SolidPropertyInput::numbers))
            }))
    }
}

impl From<&ParticleFeedSpec> for ParticleFeedRecord {
    fn from(s: &ParticleFeedSpec) -> Self {
        Self {
            carrier_temperature_k: s.carrier_temperature_k,
            pressure_pa: s.pressure_pa,
            carrier_molar_flow_mol_s: s.carrier_molar_flow_mol_s,
            populations: s.populations.iter().map(Into::into).collect(),
        }
    }
}

impl From<ParticleFeedRecord> for ParticleFeedSpec {
    fn from(s: ParticleFeedRecord) -> Self {
        Self {
            carrier_temperature_k: s.carrier_temperature_k,
            pressure_pa: s.pressure_pa,
            carrier_molar_flow_mol_s: s.carrier_molar_flow_mol_s,
            populations: s.populations.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<&ParticlePopulationSpec> for ParticlePopulationRecord {
    fn from(s: &ParticlePopulationSpec) -> Self {
        Self {
            name: s.name.clone(),
            temperature_k: s.temperature_k,
            mesh_edges_m: s.mesh_edges_m.clone(),
            dry_constituents: s
                .dry_constituents
                .iter()
                .map(|c| DryConstituentRecord {
                    component: c.component.clone(),
                    class_mass_kg_s: c.class_mass_kg_s.clone(),
                    properties: c.properties.clone(),
                })
                .collect(),
            retained_liquid_kg_s: s.retained_liquid_kg_s.clone(),
        }
    }
}

impl From<ParticlePopulationRecord> for ParticlePopulationSpec {
    fn from(s: ParticlePopulationRecord) -> Self {
        Self {
            name: s.name,
            temperature_k: s.temperature_k,
            mesh_edges_m: s.mesh_edges_m,
            dry_constituents: s
                .dry_constituents
                .into_iter()
                .map(|c| DryConstituentSpec {
                    component: c.component,
                    class_mass_kg_s: c.class_mass_kg_s,
                    properties: c.properties,
                })
                .collect(),
            retained_liquid_kg_s: s.retained_liquid_kg_s,
        }
    }
}
