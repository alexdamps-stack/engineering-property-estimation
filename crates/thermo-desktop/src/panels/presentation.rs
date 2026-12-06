//! Shared formatting and table data for the stream and reactor results and
//! their tab-separated exports.

use flowsheet_core::{PortMedium, Stream, StreamId};
use flowsheet_project::{Fingerprints, ReactionResult, StreamResult};

use crate::editor::{Editor, ItemStatus};
use crate::units::{
    DisplayUnits, DisplayUnitsExt, Quantity, format_quantity, format_residual, format_value,
};

/// A scalar stream property shown in the properties panel and the stream table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum StreamProperty {
    Temperature,
    Pressure,
    MolarFlow,
    MassFlow,
    VaporFraction,
    MolarEnthalpy,
    MolarEntropy,
}

impl StreamProperty {
    /// Row order of the stream table and its export.
    pub(super) const TABLE: [StreamProperty; 7] = [
        StreamProperty::Temperature,
        StreamProperty::Pressure,
        StreamProperty::MolarFlow,
        StreamProperty::MassFlow,
        StreamProperty::VaporFraction,
        StreamProperty::MolarEnthalpy,
        StreamProperty::MolarEntropy,
    ];

    /// Flow rows of the stream properties panel, shown for every result.
    pub(super) const PANEL_FLOWS: [StreamProperty; 2] =
        [StreamProperty::MolarFlow, StreamProperty::MassFlow];

    /// State rows of the stream properties panel, shown when the stream has
    /// a thermodynamic state.
    pub(super) const PANEL_STATE: [StreamProperty; 5] = [
        StreamProperty::Temperature,
        StreamProperty::Pressure,
        StreamProperty::VaporFraction,
        StreamProperty::MolarEnthalpy,
        StreamProperty::MolarEntropy,
    ];

    /// Row label.
    pub(super) fn label(self) -> &'static str {
        match self {
            StreamProperty::Temperature => "Temperature",
            StreamProperty::Pressure => "Pressure",
            StreamProperty::MolarFlow => "Molar flow",
            StreamProperty::MassFlow => "Mass flow",
            StreamProperty::VaporFraction => "Vapor fraction",
            StreamProperty::MolarEnthalpy => "Molar enthalpy",
            StreamProperty::MolarEntropy => "Molar entropy",
        }
    }

    /// Quantity that sets the display unit; `None` for dimensionless values
    /// shown as stored.
    pub(super) fn quantity(self) -> Option<Quantity> {
        match self {
            StreamProperty::Temperature => Some(Quantity::Temperature),
            StreamProperty::Pressure => Some(Quantity::Pressure),
            StreamProperty::MolarFlow => Some(Quantity::MolarFlow),
            StreamProperty::MassFlow => Some(Quantity::MassFlow),
            StreamProperty::VaporFraction => None,
            StreamProperty::MolarEnthalpy => Some(Quantity::MolarEnthalpy),
            StreamProperty::MolarEntropy => Some(Quantity::MolarEntropy),
        }
    }

    /// Unit symbol in the display set, or `–` for dimensionless values.
    pub(super) fn unit_symbol(self, u: DisplayUnits) -> &'static str {
        self.quantity().map_or("–", |q| u.symbol(q))
    }

    /// Stored SI value, if the result has one.
    pub(super) fn si_value(self, r: &StreamResult) -> Option<f64> {
        let state = r.state.as_ref();
        match self {
            StreamProperty::Temperature => state.map(|s| s.temperature_k),
            StreamProperty::Pressure => state.map(|s| s.pressure_pa),
            StreamProperty::MolarFlow => Some(r.molar_flow_mol_s),
            StreamProperty::MassFlow => Some(r.mass_flow_kg_s),
            StreamProperty::VaporFraction => state.and_then(|s| s.vapor_fraction),
            StreamProperty::MolarEnthalpy => state.map(|s| s.enthalpy_j_mol),
            StreamProperty::MolarEntropy => state.map(|s| s.entropy_j_mol_k),
        }
    }

    /// Value converted to the display set, without a unit.
    pub(super) fn display_value(self, r: &StreamResult, u: DisplayUnits) -> Option<f64> {
        self.si_value(r)
            .map(|v| self.quantity().map_or(v, |q| u.si_to_display(q, v)))
    }

    /// Value with its unit as shown in the stream properties panel.
    pub(super) fn panel_text(self, r: &StreamResult, u: DisplayUnits) -> String {
        match (self.si_value(r), self.quantity()) {
            (Some(v), Some(q)) => format_quantity(u, q, v),
            (Some(v), None) => format_value(v),
            (None, _) if self == StreamProperty::VaporFraction => "— (supercritical)".into(),
            (None, _) => "—".into(),
        }
    }
}

/// The stored result and its display status for the current inputs.
pub(super) fn stream_result<'a>(
    ed: &'a Editor,
    id: StreamId,
    fps: &Fingerprints,
) -> Option<(ItemStatus, &'a StreamResult)> {
    let status = ed.stream_status(id, fps)?;
    let result = ed.result_values()?.streams.get(&id)?;
    Some((status, result))
}

pub(super) fn duty_text(duty_w: f64, units: DisplayUnits) -> String {
    format_quantity(units, Quantity::Duty, duty_w)
}

/// The canvas only presents values that are current. A missing status means
/// there are no available results for this readout.
pub(crate) struct StreamReadout {
    pub(crate) status: Option<ItemStatus>,
    pub(crate) values: Vec<(&'static str, String)>,
}

pub(crate) fn stream_readout(ed: &Editor, stream: &Stream, fps: &Fingerprints) -> StreamReadout {
    let id = stream.id;
    let energy = ed.fs.stream_medium(id) == Some(PortMedium::Energy);
    let status = if ed.unit_failed(stream.from.unit, fps)
        || (energy && ed.unit_failed(stream.to.unit, fps))
    {
        Some(ItemStatus::Failed)
    } else {
        ed.stream_status(id, fps)
    };
    let Some(current @ (ItemStatus::Solved | ItemStatus::Warning)) = status else {
        return StreamReadout {
            status,
            values: Vec::new(),
        };
    };
    let values = if energy {
        ed.result_values()
            .and_then(|values| values.energy_streams.get(&id))
            .map(|result| vec![("Duty", duty_text(result.duty_w, ed.units))])
    } else {
        ed.result_values()
            .and_then(|values| values.streams.get(&id))
            .filter(|result| result.state.is_some())
            .map(|result| {
                [
                    StreamProperty::Temperature,
                    StreamProperty::Pressure,
                    StreamProperty::MolarFlow,
                ]
                .map(|property| (property.label(), property.panel_text(result, ed.units)))
                .into()
            })
    };
    StreamReadout {
        status: values.as_ref().map(|_| current),
        values: values.unwrap_or_default(),
    }
}

/// One stream of the stream table.
pub(super) struct StreamColumn<'a> {
    pub(super) name: &'a str,
    pub(super) status: Option<ItemStatus>,
    pub(super) result: Option<&'a StreamResult>,
}

/// Every material stream in flowsheet order with its status and, when it has a
/// status, its stored result.
pub(super) fn stream_columns<'a>(
    ed: &'a Editor,
    fps: &Fingerprints,
) -> Vec<(StreamId, StreamColumn<'a>)> {
    ed.fs
        .material_streams()
        .map(|stream| {
            (
                stream.id,
                StreamColumn {
                    name: &stream.name,
                    status: ed.stream_status(stream.id, fps),
                    result: ed.result_values().and_then(|r| r.streams.get(&stream.id)),
                },
            )
        })
        .collect()
}

/// Component names of the current package, in package order.
pub(super) fn component_names(ed: &Editor) -> Vec<String> {
    ed.package
        .as_ref()
        .map(|p| p.components.clone())
        .unwrap_or_default()
}

/// Mole fraction `i`, if present in the stored result.
pub(super) fn fraction_value(fractions: &[f64], i: usize) -> Option<f64> {
    fractions.get(i).copied()
}

/// Mole fraction `i` as display text, with a dash for a missing entry.
pub(super) fn fraction_text(fractions: &[f64], i: usize) -> String {
    fraction_value(fractions, i).map_or_else(|| "—".to_string(), format_value)
}

pub(super) struct ReactorTable {
    pub(super) title: &'static str,
    pub(super) headers: Vec<String>,
    pub(super) rows: Vec<Vec<String>>,
}

pub(super) struct ReactorTables {
    pub(super) reactions: ReactorTable,
    pub(super) components: ReactorTable,
    pub(super) element_residual: Option<String>,
}

impl ReactorTables {
    pub(super) fn new(r: &ReactionResult, u: DisplayUnits) -> Self {
        let quantity = |label, q| format!("{}\n{}", label, u.symbol(q));
        let value = |q, si| format_value(u.si_to_display(q, si));
        let optional = |q, si: Option<f64>| si.map_or_else(|| "—".into(), |si| value(q, si));
        let reactions = r.details.as_ref().map(|d| d.reactions.as_slice());
        let has_conversion =
            reactions.is_some_and(|rows| rows.iter().any(|row| row.key_reactant.is_some()));
        let mut reaction_headers = vec!["Reaction".into(), quantity("Extent", Quantity::MolarFlow)];
        if has_conversion {
            reaction_headers.push(quantity("Key\nconversion", Quantity::Fraction));
        }
        reaction_headers.extend([
            quantity("ΔH° per\nextent", Quantity::MolarEnthalpy),
            quantity("ΔH° total", Quantity::Duty),
        ]);
        let reaction_rows = r
            .extents_mol_s
            .iter()
            .enumerate()
            .map(|(i, &extent)| {
                let detail = reactions.and_then(|rows| rows.get(i));
                let mut name = format!("Reaction {}", i + 1);
                if let Some(key) = detail.and_then(|row| row.key_reactant.as_deref()) {
                    name.push('\n');
                    name.push_str(key);
                }
                let mut row = vec![name, value(Quantity::MolarFlow, extent)];
                if has_conversion {
                    row.push(optional(
                        Quantity::Fraction,
                        detail.and_then(|row| row.key_conversion),
                    ));
                }
                let heat = detail.and_then(|row| row.standard_enthalpy_j_mol);
                row.push(optional(Quantity::MolarEnthalpy, heat));
                row.push(optional(Quantity::Duty, heat.map(|h| h * extent)));
                row
            })
            .collect();
        let component_rows = r
            .details
            .iter()
            .flat_map(|d| &d.components)
            .zip(&r.generation_mol_s)
            .map(|(flow, &generation)| {
                vec![
                    flow.component.clone(),
                    value(Quantity::MolarFlow, flow.inlet_mol_s),
                    value(Quantity::MolarFlow, flow.outlet_mol_s),
                    value(Quantity::MolarFlow, generation),
                ]
            })
            .collect();
        Self {
            reactions: ReactorTable {
                title: "Reaction results",
                headers: reaction_headers,
                rows: reaction_rows,
            },
            components: ReactorTable {
                title: "Component balance",
                headers: vec![
                    "Component".into(),
                    quantity("In", Quantity::MolarFlow),
                    quantity("Out", Quantity::MolarFlow),
                    quantity("Generated", Quantity::MolarFlow),
                ],
                rows: component_rows,
            },
            element_residual: r
                .details
                .as_ref()
                .map(|d| format_residual(d.max_scaled_element_residual)),
        }
    }

    pub(super) fn tsv(&self, status: &str) -> String {
        let mut text = format!("Status\t{status}\n");
        for table in [&self.reactions, &self.components] {
            if table.rows.is_empty() {
                continue;
            }
            text.push('\n');
            for row in std::iter::once(&table.headers).chain(&table.rows) {
                text.push_str(&row.join("\t").replace('\n', " "));
                text.push('\n');
            }
        }
        if let Some(residual) = &self.element_residual {
            text.push_str(&format!("Element balance residual\t{residual}\n"));
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn out_of_range_mole_fractions_render_as_a_dash() {
        assert_eq!(fraction_text(&[0.25, 0.75], 1), format_value(0.75));
        assert_eq!(fraction_text(&[0.25], 3), "—");
    }

    #[test]
    fn panel_rows_cover_every_table_row_once() {
        let mut panel: Vec<_> = StreamProperty::PANEL_FLOWS
            .iter()
            .chain(&StreamProperty::PANEL_STATE)
            .map(|p| p.label())
            .collect();
        let mut table: Vec<_> = StreamProperty::TABLE.iter().map(|p| p.label()).collect();
        panel.sort_unstable();
        table.sort_unstable();
        assert_eq!(panel, table);
    }
}
