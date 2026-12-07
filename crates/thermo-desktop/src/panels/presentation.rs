//! Shared formatting and table data for the stream and reactor results and
//! their tab-separated exports.

use flowsheet_core::{PortMedium, Stream, StreamId};
use flowsheet_project::{Fingerprints, ReactionResult, StreamResult};

use crate::editor::{Editor, ItemStatus};
use crate::units::{
    Quantity, UnitDisplay, format_quantity, format_residual, format_table_value, table_decimals,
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
    pub(super) fn unit_symbol(self, u: UnitDisplay) -> &'static str {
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
    pub(super) fn display_value(self, r: &StreamResult, u: UnitDisplay) -> Option<f64> {
        self.si_value(r)
            .map(|v| self.quantity().map_or(v, |q| u.si_to_display(q, v)))
    }

    /// Value with its unit as shown in the stream properties panel.
    pub(super) fn panel_text(self, r: &StreamResult, u: UnitDisplay) -> String {
        match (self.si_value(r), self.quantity()) {
            (Some(v), Some(q)) => format_quantity(u, q, v),
            (Some(v), None) => u.value(v),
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

pub(super) fn duty_text(duty_w: f64, units: UnitDisplay) -> String {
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
            .map(|result| vec![("Duty", duty_text(result.duty_w, ed.display()))])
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
                .map(|property| (property.label(), property.panel_text(result, ed.display())))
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
pub(super) fn fraction_text(fractions: &[f64], i: usize, units: UnitDisplay) -> String {
    fraction_value(fractions, i).map_or_else(|| "—".to_string(), |v| units.value(v))
}

pub(super) struct ReactorTable {
    pub(super) title: &'static str,
    pub(super) name_header: &'static str,
    pub(super) names: Vec<String>,
    pub(super) columns: Vec<ReactorColumn>,
}

pub(super) struct ReactorColumn {
    pub(super) heading: &'static str,
    pub(super) export_heading: &'static str,
    pub(super) unit: &'static str,
    pub(super) values: Vec<String>,
    pub(super) keys: Option<Vec<String>>,
}

impl ReactorColumn {
    fn new(
        heading: &'static str,
        export_heading: &'static str,
        q: Quantity,
        u: UnitDisplay,
        significant_figures: u8,
        values: impl Iterator<Item = Option<f64>>,
    ) -> Self {
        let values = values
            .map(|si| si.map(|si| u.si_to_display(q, si)))
            .collect::<Vec<_>>();
        let decimals = table_decimals(values.iter().flatten().copied(), significant_figures);
        Self {
            heading,
            export_heading,
            unit: u.symbol(q),
            values: values
                .into_iter()
                .map(|value| {
                    value.map_or_else(
                        || "—".into(),
                        |v| u.decimal().format(format_table_value(v, decimals)),
                    )
                })
                .collect(),
            keys: None,
        }
    }
}

pub(super) struct ReactorTables {
    pub(super) reactions: ReactorTable,
    pub(super) components: ReactorTable,
    pub(super) element_residual: Option<String>,
}

impl ReactorTables {
    pub(super) fn new(r: &ReactionResult, u: UnitDisplay, current_names: &[String]) -> Self {
        const REACTION_FIGURES: u8 = 4;
        const COMPONENT_FIGURES: u8 = 5;
        let reactions = r.details.as_ref().map(|d| d.reactions.as_slice());
        let extents = || r.extents_mol_s.iter().copied();
        let details = || (0..r.extents_mol_s.len()).map(|i| reactions.and_then(|rows| rows.get(i)));
        let heat = || details().map(|row| row.and_then(|row| row.standard_enthalpy_j_mol));
        let mut reaction_columns = vec![ReactorColumn::new(
            "Extent",
            "Extent",
            Quantity::MolarFlow,
            u,
            REACTION_FIGURES,
            extents().map(Some),
        )];
        if details().flatten().any(|row| row.key_reactant.is_some()) {
            let mut conversion = ReactorColumn::new(
                "Conv.",
                "Key conversion",
                Quantity::Fraction,
                u,
                REACTION_FIGURES,
                details().map(|row| row.and_then(|row| row.key_conversion)),
            );
            conversion.keys = Some(
                details()
                    .map(|row| {
                        row.and_then(|row| row.key_reactant.clone())
                            .unwrap_or_default()
                    })
                    .collect(),
            );
            reaction_columns.push(conversion);
        }
        reaction_columns.extend([
            ReactorColumn::new(
                "ΔH°",
                "ΔH° per extent",
                Quantity::MolarEnthalpy,
                u,
                REACTION_FIGURES,
                heat(),
            ),
            ReactorColumn::new(
                "Total",
                "ΔH° total",
                Quantity::Duty,
                u,
                REACTION_FIGURES,
                heat()
                    .zip(extents())
                    .map(|(h, extent)| h.map(|h| h * extent)),
            ),
        ]);
        let components = || r.details.iter().flat_map(|d| &d.components);
        Self {
            reactions: ReactorTable {
                title: "Reaction results",
                name_header: "Reaction",
                names: (0..r.extents_mol_s.len())
                    .map(|i| {
                        current_names
                            .get(i)
                            .or_else(|| r.reaction_names.get(i))
                            .cloned()
                            .unwrap_or_else(|| format!("Reaction {}", i + 1))
                    })
                    .collect(),
                columns: reaction_columns,
            },
            components: ReactorTable {
                title: "Component balance",
                name_header: "Component",
                names: components().map(|flow| flow.component.clone()).collect(),
                columns: vec![
                    ReactorColumn::new(
                        "In",
                        "In",
                        Quantity::MolarFlow,
                        u,
                        COMPONENT_FIGURES,
                        components().map(|f| Some(f.inlet_mol_s)),
                    ),
                    ReactorColumn::new(
                        "Out",
                        "Out",
                        Quantity::MolarFlow,
                        u,
                        COMPONENT_FIGURES,
                        components().map(|f| Some(f.outlet_mol_s)),
                    ),
                    ReactorColumn::new(
                        "Generated",
                        "Generated",
                        Quantity::MolarFlow,
                        u,
                        COMPONENT_FIGURES,
                        r.generation_mol_s.iter().copied().map(Some),
                    ),
                ],
            },
            element_residual: r.details.as_ref().map(|d| {
                u.decimal()
                    .format(format_residual(d.max_scaled_element_residual))
            }),
        }
    }

    pub(super) fn tsv(&self, status: &str) -> String {
        let mut text = format!("Status\t{status}\n");
        for table in [&self.reactions, &self.components] {
            if table.names.is_empty() {
                continue;
            }
            text.push('\n');
            text.push_str(table.name_header);
            for column in &table.columns {
                if column.keys.is_some() {
                    text.push_str("\tKey reactant");
                }
                text.push_str(&format!("\t{} {}", column.export_heading, column.unit));
            }
            text.push('\n');
            for (i, name) in table.names.iter().enumerate() {
                text.push_str(name);
                for column in &table.columns {
                    if let Some(keys) = &column.keys {
                        text.push('\t');
                        text.push_str(&keys[i]);
                    }
                    text.push('\t');
                    text.push_str(&column.values[i]);
                }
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
        let units = UnitDisplay::default();
        assert_eq!(fraction_text(&[0.25, 0.75], 1, units), units.value(0.75));
        assert_eq!(fraction_text(&[0.25], 3, units), "—");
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
