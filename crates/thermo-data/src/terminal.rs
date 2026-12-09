//! Property-family provenance from the embedded terminal component extract.

use serde::Deserialize;
use std::sync::OnceLock;

pub(super) const EXTRACT: &str =
    include_str!("../../../data/source-extracts/components-terminal.provisional.json");

#[derive(Deserialize)]
struct Extract {
    sources: Vec<Source>,
    components: Vec<TerminalComponentReference>,
}

#[derive(Deserialize)]
struct Source {
    id: String,
    notice: String,
}

/// Recorded source and bounds for a single terminal component.
#[derive(Deserialize)]
pub struct TerminalComponentReference {
    id: String,
    constants: Option<SourceId>,
    pub ideal_gas: Option<TerminalIdealGasReference>,
}

#[derive(Deserialize)]
struct SourceId {
    source: String,
}

/// The source fit and the narrower interval used by the simulator.
#[derive(Deserialize)]
pub struct TerminalIdealGasReference {
    source: String,
    pub correlation: String,
    #[serde(rename = "temperature_breaks_K")]
    pub temperature_breaks_k: [f64; 3],
    pub source_correlation: Option<TerminalHeatCapacityFit>,
    pub formation: Option<TerminalFormationReference>,
}

#[derive(Deserialize)]
pub struct TerminalHeatCapacityFit {
    pub name: String,
    #[serde(rename = "temperature_range_K")]
    pub temperature_range_k: [f64; 2],
}

#[derive(Deserialize)]
pub struct TerminalFormationReference {
    source: String,
    #[serde(rename = "temperature_K")]
    pub temperature_k: f64,
    #[serde(rename = "pressure_Pa")]
    pub pressure_pa: f64,
}

fn extract() -> &'static Extract {
    static SOURCE: OnceLock<Extract> = OnceLock::new();
    SOURCE.get_or_init(|| serde_json::from_str(EXTRACT).expect("valid embedded terminal metadata"))
}

fn notice(id: &str) -> Option<&'static str> {
    extract()
        .sources
        .iter()
        .find(|source| source.id == id)
        .map(|source| source.notice.as_str())
}

impl TerminalComponentReference {
    pub fn constants_source(&self) -> Option<&'static str> {
        notice(&self.constants.as_ref()?.source)
    }
}

impl TerminalIdealGasReference {
    pub fn source(&self) -> Option<&'static str> {
        notice(&self.source)
    }
}

impl TerminalFormationReference {
    pub fn source(&self) -> Option<&'static str> {
        notice(&self.source)
    }
}

pub(super) fn reference(id: &str) -> Option<&'static TerminalComponentReference> {
    extract().components.iter().find(|record| record.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_property_sources_resolve_to_the_recorded_data() {
        let db = crate::ComponentDatabase::embedded().unwrap();
        for record in &extract().components {
            let component = db.get(&record.id).unwrap();
            let record = component.terminal_reference().unwrap();
            assert!(record.constants_source().is_some(), "{}", component.id());
            let cp = record.ideal_gas.as_ref().unwrap();
            assert!(cp.source().unwrap().starts_with("Poling"));
            let fit = cp.source_correlation.as_ref().unwrap();
            let [lo, _, hi] = cp.temperature_breaks_k;
            assert!(fit.temperature_range_k[0] <= lo && hi <= fit.temperature_range_k[1]);
            assert!(
                cp.formation
                    .as_ref()
                    .unwrap()
                    .source()
                    .unwrap()
                    .starts_with("Yaws")
            );
        }
    }
}
