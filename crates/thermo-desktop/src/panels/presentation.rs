//! Shared formatting and table data for the stream and reactor results and
//! their tab-separated exports.

use flowsheet_core::{Stream, StreamId};
use flowsheet_project::{Fingerprints, ReactionResult, StreamResult};

use crate::editor::{Editor, ItemStatus, StreamPresentation};
use crate::units::{Quantity, UnitDisplay, format_quantity, format_residual};

/// A scalar stream property shown in the properties panel and the stream table.
#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum StreamProperty {
    Temperature,
    Pressure,
    MolarFlow,
    MassFlow,
    DrySolidsMassFlow,
    RetainedLiquidMassFlow,
    FreeCarrierMassFlow,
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

    pub(super) const PARTICLE_MASS_ROWS: [Self; 3] = [
        Self::DrySolidsMassFlow,
        Self::RetainedLiquidMassFlow,
        Self::FreeCarrierMassFlow,
    ];

    pub(super) fn table_label(self) -> &'static str {
        match self {
            Self::MolarFlow => "Free-carrier molar flow",
            Self::MassFlow => "Total mass flow",
            _ => self.label(),
        }
    }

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
            StreamProperty::DrySolidsMassFlow => "Dry-solids mass flow",
            StreamProperty::RetainedLiquidMassFlow => "Retained-liquid mass flow",
            StreamProperty::FreeCarrierMassFlow => "Free-carrier mass flow",
            StreamProperty::VaporFraction => "Vapor mole fraction",
            StreamProperty::MolarEnthalpy => "Molar enthalpy",
            StreamProperty::MolarEntropy => "Molar entropy",
        }
    }

    /// Quantity that sets the display unit.
    pub(super) fn quantity(self) -> Quantity {
        match self {
            StreamProperty::Temperature => Quantity::Temperature,
            StreamProperty::Pressure => Quantity::Pressure,
            StreamProperty::MolarFlow => Quantity::MolarFlow,
            Self::MassFlow
            | Self::DrySolidsMassFlow
            | Self::RetainedLiquidMassFlow
            | Self::FreeCarrierMassFlow => Quantity::MassFlow,
            StreamProperty::VaporFraction => Quantity::Fraction,
            StreamProperty::MolarEnthalpy => Quantity::MolarEnthalpy,
            StreamProperty::MolarEntropy => Quantity::MolarEntropy,
        }
    }

    /// Unit symbol in the display set, including the mole-fraction basis.
    pub(super) fn unit_symbol(self, u: UnitDisplay) -> &'static str {
        if self == Self::VaporFraction {
            u.mole_fraction_symbol()
        } else {
            u.symbol(self.quantity())
        }
    }

    /// Stored SI value, if the result has one.
    pub(super) fn si_value(self, r: &StreamResult) -> Option<f64> {
        let state = r.state.as_ref();
        match self {
            StreamProperty::Temperature => state.map(|s| s.temperature_k),
            StreamProperty::Pressure => state.map(|s| s.pressure_pa),
            StreamProperty::MolarFlow => Some(r.molar_flow_mol_s),
            StreamProperty::MassFlow => Some(r.mass_flow_kg_s),
            Self::DrySolidsMassFlow => Some(
                r.particle_populations
                    .iter()
                    .map(|p| p.dry_mass_flow_kg_s)
                    .sum(),
            ),
            Self::RetainedLiquidMassFlow => Some(
                r.particle_populations
                    .iter()
                    .map(|p| p.retained_mass_flow_kg_s)
                    .sum(),
            ),
            Self::FreeCarrierMassFlow if r.molar_flow_mol_s == 0.0 => Some(0.0),
            Self::FreeCarrierMassFlow => {
                // Use the same grouping as MaterialStream::mass_flow_kg_s.
                let particle_mass: f64 = r
                    .particle_populations
                    .iter()
                    .map(|p| p.dry_mass_flow_kg_s + p.retained_mass_flow_kg_s)
                    .sum();
                Some(r.mass_flow_kg_s - particle_mass)
            }
            StreamProperty::VaporFraction => state.and_then(|s| s.vapor_fraction),
            StreamProperty::MolarEnthalpy => state.map(|s| s.enthalpy_j_mol),
            StreamProperty::MolarEntropy => state.map(|s| s.entropy_j_mol_k),
        }
    }

    /// Value converted to the display set, without a unit.
    pub(super) fn display_value(self, r: &StreamResult, u: UnitDisplay) -> Option<f64> {
        self.si_value(r)
            .map(|v| u.si_to_display(self.quantity(), v))
    }

    /// Value with its unit as shown in the stream properties panel.
    pub(super) fn panel_text(self, r: &StreamResult, u: UnitDisplay) -> String {
        self.formatted_text(r, u, UnitDisplay::value)
    }

    pub(super) fn table_text(self, r: &StreamResult, u: UnitDisplay) -> String {
        self.formatted_text(r, u, UnitDisplay::table_scalar)
    }

    fn formatted_text(
        self,
        r: &StreamResult,
        u: UnitDisplay,
        format: fn(UnitDisplay, f64) -> String,
    ) -> String {
        match self.display_value(r, u) {
            Some(v) => format!("{} {}", format(u, v), self.unit_symbol(u)),
            None if self == StreamProperty::VaporFraction => "— (supercritical)".into(),
            None => "—".into(),
        }
    }
}

pub(super) fn duty_text(duty_w: f64, units: UnitDisplay) -> String {
    format_quantity(units, Quantity::Duty, duty_w)
}

pub(super) struct MaterialReadout<'a> {
    pub(super) material: &'a StreamResult,
    pub(super) properties: &'static [StreamProperty],
    pub(super) detail: Option<&'static str>,
    has_particles: bool,
}

pub(super) fn material_readout<'a>(result: &StreamPresentation<'a>) -> Option<MaterialReadout<'a>> {
    use StreamProperty::{MassFlow, MolarFlow, Pressure, Temperature};

    let material = result.material?;
    let has_particles = material.particle_populations.iter().any(|population| {
        population.dry_mass_flow_kg_s > 0.0 || population.retained_mass_flow_kg_s > 0.0
    });
    let (properties, detail): (&[_], _) = match (material.state.is_some(), has_particles) {
        (true, false) => (&[Temperature, Pressure, MolarFlow], None),
        (true, true) => (
            &[Temperature, Pressure, MolarFlow, MassFlow],
            Some("Carrier and particles."),
        ),
        (false, true) => (&[MassFlow], Some("Particle-only stream.")),
        (false, false) => (
            &StreamProperty::PANEL_FLOWS,
            Some("Absent phase. Temperature and pressure are unavailable."),
        ),
    };
    Some(MaterialReadout {
        material,
        properties,
        detail,
        has_particles,
    })
}

impl MaterialReadout<'_> {
    pub(super) fn label(&self, property: StreamProperty) -> &'static str {
        if !self.has_particles {
            return property.label();
        }
        match property {
            StreamProperty::MolarFlow => "Carrier molar flow",
            StreamProperty::MassFlow => "Total mass flow",
            _ => property.label(),
        }
    }
}

/// The canvas only presents values that are current. A missing status means
/// there are no available results for this readout.
pub(crate) struct StreamReadout<'a> {
    pub(crate) status: Option<ItemStatus>,
    pub(crate) values: Vec<(&'static str, String)>,
    pub(crate) detail: Option<&'a str>,
}

pub(crate) fn stream_readout<'a>(
    ed: &'a Editor,
    stream: &Stream,
    fps: &Fingerprints,
) -> StreamReadout<'a> {
    let result = ed.stream_presentation(stream.id, fps);
    let mut readout = StreamReadout {
        status: result.status,
        values: Vec::new(),
        detail: result.diagnostic,
    };
    if matches!(
        result.status,
        Some(ItemStatus::Solved | ItemStatus::Warning)
    ) {
        if let Some(energy) = result.energy {
            readout
                .values
                .push(("Duty", duty_text(energy.duty_w, ed.display())));
        } else if let Some(material) = material_readout(&result) {
            readout.detail = material.detail;
            readout
                .values
                .extend(material.properties.iter().map(|&property| {
                    (
                        material.label(property),
                        property.panel_text(material.material, ed.display()),
                    )
                }));
        }
    }
    readout
}

/// One stream of the stream table.
pub(super) struct StreamColumn<'a> {
    pub(super) name: String,
    pub(super) result: StreamPresentation<'a>,
    pub(super) composition: Option<crate::editor::ResultComposition<'a>>,
    pub(super) speciation: Option<&'static property_packages::LiquidSpeciationDescriptor>,
}

impl StreamColumn<'_> {
    pub(super) fn liquid(&self) -> Option<super::liquid_speciation::LiquidReadings<'_>> {
        let descriptor = self.speciation?;
        let stream = self.result.material?;
        let phase = stream
            .state
            .as_ref()?
            .phases
            .iter()
            .find(|p| p.speciation.is_some())?;
        super::liquid_speciation::LiquidReadings::new(descriptor, stream, phase)
    }
}

/// Every material stream in flowsheet order with its status and, when it has a
/// status, its stored result.
pub(super) fn stream_columns<'a>(
    ed: &'a Editor,
    fps: &Fingerprints,
) -> Vec<(StreamId, StreamColumn<'a>)> {
    let mut tags = crate::canvas::stream_tag_names(&ed.fs);
    ed.fs
        .material_streams()
        .map(|stream| {
            let result = ed.stream_presentation(stream.id, fps);
            (
                stream.id,
                StreamColumn {
                    name: crate::canvas::stream_label(
                        tags.remove(&stream.id).unwrap(),
                        &stream.name,
                    ),
                    composition: result.material.and_then(|s| ed.composition(s)),
                    speciation: super::liquid_speciation::descriptor(ed, result.material),
                    result,
                },
            )
        })
        .collect()
}

/// Keep default row order, appending species used by other stream packages.
pub(super) fn component_names(ed: &Editor) -> Vec<String> {
    let mut names = ed
        .package
        .as_ref()
        .map(|p| p.components.clone())
        .unwrap_or_default();
    let mut seen = std::collections::BTreeSet::new();
    if let Some(results) = ed.result_values() {
        for s in results.streams.values() {
            if let Some(id) = s.package_id
                && seen.insert(id)
                && let Some(package) = ed.package_selection(id)
            {
                for name in &package.components {
                    if !names.contains(name) {
                        names.push(name.clone());
                    }
                }
            }
        }
    }
    names
}

/// Mole fraction `i`, if present in the stored result.
pub(super) fn fraction_value(fractions: &[f64], i: usize, units: UnitDisplay) -> Option<f64> {
    fractions
        .get(i)
        .map(|&v| units.si_to_display(Quantity::Fraction, v))
}

pub(super) fn dry_mass_share(fraction: f64, units: UnitDisplay) -> String {
    format!(
        "{} {}",
        units.value(units.si_to_display(Quantity::Fraction, fraction)),
        units.fraction_symbol("kg/kg"),
    )
}

pub(super) fn mole_fraction_list(units: UnitDisplay, fractions: &[f64]) -> String {
    let values = fractions
        .iter()
        .map(|&value| units.si_to_display(Quantity::Fraction, value));
    let decimals = units.table_decimals(values.clone());
    values
        .map(|value| units.table_value(value, decimals))
        .collect::<Vec<_>>()
        .join("; ")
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
    export_values: Vec<String>,
    pub(super) keys: Option<Vec<String>>,
}

impl ReactorColumn {
    fn new(
        heading: &'static str,
        export_heading: &'static str,
        q: Quantity,
        u: UnitDisplay,
        values: impl Iterator<Item = Option<f64>>,
    ) -> Self {
        let values = values
            .map(|si| si.map(|si| u.si_to_display(q, si)))
            .collect::<Vec<_>>();
        let decimals = u.table_decimals(values.iter().flatten().copied());
        Self {
            heading,
            export_heading,
            unit: if q == Quantity::Fraction {
                u.fraction_symbol("mol/mol")
            } else {
                u.symbol(q)
            },
            export_values: values
                .iter()
                .map(|value| {
                    value.map_or_else(|| "—".into(), |v| u.decimal().format(v.to_string()))
                })
                .collect(),
            values: values
                .into_iter()
                .map(|value| value.map_or_else(|| "—".into(), |v| u.table_value(v, decimals)))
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
        let reactions = r.details.as_ref().map(|d| d.reactions.as_slice());
        let extents = || r.extents_mol_s.iter().copied();
        let details = || (0..r.extents_mol_s.len()).map(|i| reactions.and_then(|rows| rows.get(i)));
        let heat = || details().map(|row| row.and_then(|row| row.standard_enthalpy_j_mol));
        let mut reaction_columns = vec![ReactorColumn::new(
            "Extent",
            "Extent",
            Quantity::MolarFlow,
            u,
            extents().map(Some),
        )];
        if details().flatten().any(|row| row.key_reactant.is_some()) {
            let mut conversion = ReactorColumn::new(
                "Conv.",
                "Key conversion",
                Quantity::Fraction,
                u,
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
            ReactorColumn::new("ΔH°", "ΔH° per extent", Quantity::MolarEnthalpy, u, heat()),
            ReactorColumn::new(
                "Total",
                "ΔH° total",
                Quantity::Duty,
                u,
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
                        components().map(|f| Some(f.inlet_mol_s)),
                    ),
                    ReactorColumn::new(
                        "Out",
                        "Out",
                        Quantity::MolarFlow,
                        u,
                        components().map(|f| Some(f.outlet_mol_s)),
                    ),
                    ReactorColumn::new(
                        "Generated",
                        "Generated",
                        Quantity::MolarFlow,
                        u,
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
                    text.push_str(&column.export_values[i]);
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
    fn component_mole_fractions_convert_to_display_units_when_present() {
        let units = UnitDisplay::default();
        assert_eq!(
            fraction_value(&[0.25, 0.75], 1, units),
            Some(units.si_to_display(Quantity::Fraction, 0.75))
        );
        assert_eq!(fraction_value(&[0.25], 3, units), None);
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
