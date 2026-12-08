use engineering_units::DecimalSeparator;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use crate::{
    Balance, Document, EnergyKind, EnergySpec, Evaluation, FlowSpec, Id, LinkedUtilityDuty,
    Quantity, Rate, Role, SankeyAppearance, SankeyColor, StageLayout, Status,
};

const NODE_WIDTH: f32 = 13.0;
const RETURN_GAP: f32 = 10.0;
const RETURN_TOP: f32 = 54.0;

#[derive(Debug)]
pub struct ChartBlock {
    pub id: Id,
    pub name: String,
    pub role: Role,
    pub stage_name: Option<String>,
    pub stage_balance: Option<Balance>,
    /// Signed totals in the declared flow directions, with an independent completeness flag
    /// (None) for each side.
    pub balance_rates: [Option<f64>; 2],
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub label: Option<ChartLabel>,
}

impl ChartBlock {
    pub fn caption(&self) -> String {
        if self.stage_balance.is_some() {
            format!("{} · Stage", self.name)
        } else if let Some(stage) = &self.stage_name {
            format!("{} · {stage}", self.name)
        } else {
            self.name.clone()
        }
    }

    pub fn kind(&self) -> String {
        if self.stage_balance.is_some() {
            "Stage".into()
        } else {
            format!("{} block", self.role.label())
        }
    }
}

#[derive(Debug)]
pub struct ChartLabel {
    pub text: String,
    pub position: [f32; 2],
}

#[derive(Debug)]
pub struct Ribbon {
    pub id: Id,
    pub name: String,
    pub value: f64,
    /// Endpoints in the drawn direction, including reversed energy flows.
    pub from: Id,
    pub to: Id,
    pub original_endpoints: Option<[String; 2]>,
    pub is_return: bool,
    pub energy_kind: Option<EnergyKind>,
    pub points: Vec<[f32; 2]>,
    pub width: f32,
}

impl Ribbon {
    pub fn energy_label(&self) -> &'static str {
        self.energy_kind
            .map_or(EnergyKind::MATERIAL_LABEL, EnergyKind::label)
    }

    pub fn flow_endpoints(&self) -> [Id; 2] {
        if self.value < 0.0 {
            [self.to, self.from]
        } else {
            [self.from, self.to]
        }
    }

    pub fn category_tag(&self) -> &'static str {
        self.energy_kind
            .map_or(EnergyKind::MATERIAL_TAG, EnergyKind::tag)
    }

    pub fn marker_position(&self) -> [f32; 2] {
        if self.is_return {
            let [a, b] = [self.points[2], self.points[3]];
            return [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
        }
        self.points[self.points.len() / 2]
    }
}

#[derive(Debug)]
pub struct Chart {
    pub quantity: Quantity,
    pub status: Status,
    pub width: f32,
    pub height: f32,
    pub blocks: Vec<ChartBlock>,
    pub ribbons: Vec<Ribbon>,
    export_blocker: Option<&'static str>,
    appearance: SankeyAppearance,
    units: crate::ProjectUnits,
    decimal: DecimalSeparator,
    energy_reference: String,
    property_sources: BTreeSet<String>,
    calculation_provenance_json: Option<String>,
    duty_diagnostics: Vec<DutyDiagnostics>,
    stage_balances: Vec<(Id, String, Balance)>,
}

#[derive(Debug)]
struct DutyDiagnostics {
    id: Id,
    name: String,
    rate: Rate,
    calculation: Option<(&'static str, String)>,
    linked: Option<LinkedUtilityDuty>,
}

struct Link<'a> {
    id: Id,
    name: &'a str,
    from: Id,
    to: Id,
    original_endpoints: Option<[Id; 2]>,
    value: f64,
    energy_kind: Option<EnergyKind>,
}

impl Chart {
    pub fn with_decimal(mut self, decimal: DecimalSeparator) -> Self {
        self.decimal = decimal;
        self
    }

    pub fn unit(&self) -> &'static str {
        self.units.rate_symbol(self.quantity)
    }

    pub fn format_rate(&self, value: f64) -> String {
        self.units.format_rate(self.quantity, value, self.decimal)
    }

    pub fn new(document: &Document, evaluation: &Evaluation, quantity: Quantity) -> Self {
        let appearance = &document.sankey_appearance;
        let stage_layout = StageLayout::new(document);
        let [mut column_spacing, row_spacing] = appearance.spacing.spacing();
        let mut boundary_rates = BTreeMap::<Id, [Option<f64>; 2]>::new();
        let links: Vec<_> = document
            .flows
            .iter()
            .filter_map(|flow| {
                let rate = evaluation.rate(quantity, flow.id);
                if rate == Rate::NotApplicable {
                    return None;
                }
                let [from, to] = stage_layout.endpoints(flow)?.map(|endpoint| endpoint.block);
                for (id, side) in [(from, 1), (to, 0)] {
                    let total = &mut boundary_rates.entry(id).or_insert([Some(0.0); 2])[side];
                    *total = total
                        .zip(rate.value())
                        .map(|(total, value)| total + value)
                        .filter(|value| quantity.to_display(*value).is_finite());
                }
                let value = rate.value()?;
                if value == 0.0 {
                    return None;
                }
                let original_endpoints =
                    ((from, to) != (flow.from, flow.to)).then_some([flow.from, flow.to]);
                let (from, to) = if value < 0.0 { (to, from) } else { (from, to) };
                Some(Link {
                    id: flow.id,
                    name: &flow.name,
                    from,
                    to,
                    original_endpoints,
                    value,
                    energy_kind: flow.duty_kind(),
                })
            })
            .collect();
        let columns = layers(&links);
        let max_rate = links
            .iter()
            .map(|link| link.value.abs())
            .fold(0.0, f64::max);
        let mut totals = BTreeMap::<Id, [f64; 2]>::new();
        for link in &links {
            let width = link.value.abs() / max_rate;
            totals.entry(link.from).or_default()[1] += width;
            totals.entry(link.to).or_default()[0] += width;
        }
        let largest_node = totals.values().flatten().copied().fold(1.0, f64::max);
        let scale = 78.0 / largest_node;
        let ribbon_width = |value: f64| (value.abs() / max_rate * scale) as f32;
        let mut return_bands = BTreeMap::<usize, [f32; 2]>::new();
        let mut return_bottom = RETURN_TOP;
        for link in &links {
            let [from, to] = [columns[&link.from], columns[&link.to]];
            if from >= to {
                let band = ribbon_width(link.value) + RETURN_GAP;
                return_bottom += band;
                return_bands.entry(from).or_default()[1] += band;
                return_bands.entry(to).or_default()[0] += band;
            }
        }
        for (&column, &[_, right]) in &return_bands {
            let left = return_bands
                .get(&(column + 1))
                .map_or(0.0, |[left, _]| *left);
            column_spacing = column_spacing.max(NODE_WIDTH + left + right + 36.0);
        }
        let left_margin = 56.0 + return_bands.get(&0).map_or(0.0, |[left, _]| *left);
        let top_margin =
            62.0_f32.max(return_bottom + f32::from(appearance.effective_label_size()) + 10.0);
        let label_width = column_spacing - NODE_WIDTH - 18.0;
        let mut rows = BTreeMap::<usize, usize>::new();
        let mut anchors = BTreeMap::new();
        let mut blocks = Vec::new();
        let mut max_x: f32 = 280.0;
        let mut max_y: f32 = 170.0;
        for block in stage_layout.blocks() {
            let stage_balance = evaluation.stage(quantity, block.id);
            let balance_rates = stage_balance
                .or_else(|| evaluation.block(quantity, block.id))
                .map_or_else(
                    || {
                        boundary_rates
                            .get(&block.id)
                            .copied()
                            .unwrap_or([Some(0.0); 2])
                    },
                    |balance| [balance.inlet, balance.outlet],
                );
            let Some(column) = columns.get(&block.id).copied().or(stage_balance.map(|_| 0)) else {
                continue;
            };
            let row = rows.entry(column).or_default();
            let [incoming, outgoing] = totals
                .get(&block.id)
                .copied()
                .unwrap_or_default()
                .map(|total| (total * scale) as f32);
            let height = incoming.max(outgoing).max(5.0);
            let x = left_margin + column as f32 * column_spacing;
            let y = top_margin + *row as f32 * row_spacing;
            *row += 1;
            anchors.insert(
                block.id,
                (
                    x,
                    y + (height - incoming) * 0.5,
                    y + (height - outgoing) * 0.5,
                ),
            );
            blocks.push(ChartBlock {
                id: block.id,
                name: block.name.clone(),
                role: block.role,
                stage_name: stage_layout
                    .stage_of(block.id)
                    .map(|stage| stage.name.clone()),
                stage_balance,
                balance_rates,
                x,
                y,
                width: NODE_WIDTH,
                height,
                label: None,
            });
            max_x = max_x.max(x + label_width + 32.0);
            max_y =
                max_y.max(y + height + 3.0 * f32::from(appearance.effective_label_size()) + 25.0);
        }
        let mut next_top = RETURN_TOP;
        let mut next_sides = BTreeMap::<_, [f32; 2]>::new();
        let mut ribbons = Vec::new();
        let original_names: BTreeMap<_, _> = document
            .blocks
            .iter()
            .map(|block| (block.id, &block.name))
            .collect();
        for link in links {
            let width = ribbon_width(link.value);
            let (source_x, _, outgoing) = anchors.get_mut(&link.from).expect("chart source");
            let start = [*source_x + NODE_WIDTH, *outgoing + width * 0.5];
            *outgoing += width;
            let (target_x, incoming, _) = anchors.get_mut(&link.to).expect("chart target");
            let end = [*target_x, *incoming + width * 0.5];
            *incoming += width;
            let is_return = end[0] <= start[0];
            let points = if !is_return {
                curve(start, end)
            } else {
                let band = width + RETURN_GAP;
                let top = next_top + width * 0.5;
                next_top += band;
                let outgoing = &mut next_sides.entry(columns[&link.from]).or_insert([12.0; 2])[1];
                let right = start[0] + *outgoing + width * 0.5;
                *outgoing += band;
                let incoming = &mut next_sides.entry(columns[&link.to]).or_insert([12.0; 2])[0];
                let left = end[0] - *incoming - width * 0.5;
                *incoming += band;
                max_x = max_x.max(right + width * 0.5 + 16.0);
                vec![
                    start,
                    [right, start[1]],
                    [right, top],
                    [left, top],
                    [left, end[1]],
                    end,
                ]
            };
            ribbons.push(Ribbon {
                id: link.id,
                name: link.name.into(),
                value: link.value,
                from: link.from,
                to: link.to,
                original_endpoints: link
                    .original_endpoints
                    .map(|ids| ids.map(|id| original_names[&id].clone())),
                is_return,
                energy_kind: link.energy_kind,
                points,
                width,
            });
        }
        if appearance.show_labels {
            place_labels(
                &mut blocks,
                &ribbons,
                label_width,
                appearance.effective_label_size(),
                [max_x, max_y],
            );
        }
        let duty_diagnostics = if quantity == Quantity::Energy && document.energy_enabled {
            document
                .flows
                .iter()
                .filter_map(|flow| {
                    let linked = evaluation.linked_utility_duty(flow.id).copied();
                    let calculation = evaluation
                        .utility_calculation(flow)
                        .map(|(status, diagnostic)| (status, diagnostic.to_owned()));
                    (linked.is_some() || calculation.is_some()).then(|| DutyDiagnostics {
                        id: flow.id,
                        name: flow.name.clone(),
                        rate: linked.map_or_else(
                            || evaluation.rate(quantity, flow.id),
                            |duty| duty.declared,
                        ),
                        calculation,
                        linked,
                    })
                })
                .collect()
        } else {
            Vec::new()
        };
        Self {
            quantity,
            status: evaluation.status(quantity),
            width: max_x,
            height: max_y,
            blocks,
            ribbons,
            export_blocker: evaluation.sankey_blocker(document, quantity),
            appearance: appearance.clone(),
            units: document.display_units.clone(),
            decimal: DecimalSeparator::default(),
            energy_reference: document.energy_reference.clone(),
            property_sources: property_sources(document, evaluation, quantity),
            duty_diagnostics,
            stage_balances: document
                .stages()
                .iter()
                .filter_map(|stage| {
                    evaluation
                        .stage(quantity, stage.id)
                        .map(|balance| (stage.id, stage.name.clone(), balance))
                })
                .collect(),
            calculation_provenance_json: (quantity == Quantity::Energy)
                .then(|| {
                    document
                        .flows
                        .iter()
                        .filter_map(|flow| {
                            evaluation
                                .calculation_provenance(flow)
                                .map(|record| (flow.id, record))
                        })
                        .collect::<BTreeMap<_, _>>()
                })
                .filter(|records| !records.is_empty())
                .map(|records| serde_json::to_string(&records).expect("serializable provenance")),
        }
    }

    pub fn energy_kinds(&self) -> BTreeSet<Option<EnergyKind>> {
        if self.quantity == Quantity::Energy {
            self.ribbons
                .iter()
                .map(|ribbon| ribbon.energy_kind)
                .collect()
        } else {
            BTreeSet::new()
        }
    }

    pub fn appearance(&self) -> &SankeyAppearance {
        &self.appearance
    }

    pub fn energy_reference(&self) -> &str {
        &self.energy_reference
    }

    /// Subtotals of visible ribbons, in the plotted direction.
    pub fn block_rates(&self, id: Id) -> [f64; 2] {
        self.ribbons.iter().fold([0.0; 2], |mut rates, ribbon| {
            if ribbon.to == id {
                rates[0] += ribbon.value.abs();
            }
            if ribbon.from == id {
                rates[1] += ribbon.value.abs();
            }
            rates
        })
    }

    pub fn format_balance_rate(&self, value: Option<f64>) -> String {
        value.map_or_else(|| "Incomplete".into(), |value| self.format_rate(value))
    }

    pub fn export_blocker(&self) -> Option<&'static str> {
        self.export_blocker
    }

    pub fn svg(&self) -> Result<String, &'static str> {
        self.svg_for_theme(false)
    }

    pub fn svg_for_theme(&self, system_dark: bool) -> Result<String, &'static str> {
        if let Some(reason) = self.export_blocker() {
            return Err(reason);
        }
        let title = format!("{} Sankey ({})", self.quantity.label(), self.unit());
        let appearance = &self.appearance;
        let color = |target| svg_color(appearance.color(target, system_dark));
        let background = color(SankeyColor::Background);
        let text = color(SankeyColor::Text);
        let nodes = color(SankeyColor::Blocks);
        let opacity = appearance.ribbon_opacity();
        let block_radius = appearance.block_radius();
        let label_size = appearance.effective_label_size();
        let energy_kinds = if appearance.show_legend {
            self.energy_kinds()
        } else {
            BTreeSet::new()
        };
        let legend: Vec<_> = energy_kinds
            .into_iter()
            .map(|kind| (kind, EnergyKind::legend_entry(kind)))
            .collect();
        let legend_width: f32 = legend
            .iter()
            .map(|(_, label)| legend_item_width(label))
            .sum();
        let reference = (self.quantity == Quantity::Energy
            && !self.energy_reference.trim().is_empty())
        .then(|| format!("Material energy reference: {}", self.energy_reference));
        let flow_rows: Vec<_> = self
            .ribbons
            .iter()
            .map(|ribbon| {
                let category = if self.quantity == Quantity::Energy {
                    format!(" · {}", ribbon.category_tag())
                } else {
                    String::new()
                };
                format!(
                    "{} (#{}) · {}{category}",
                    ribbon.name,
                    ribbon.id,
                    self.format_rate(ribbon.value)
                )
            })
            .collect();
        let block_rows: Vec<_> = self
            .blocks
            .iter()
            .filter(|block| block.stage_balance.is_none())
            .map(|block| {
                let [incoming, outgoing] = block.balance_rates;
                format!(
                    "{} (#{}) · In {} · Out {}",
                    block.caption(),
                    block.id,
                    self.format_balance_rate(incoming),
                    self.format_balance_rate(outgoing)
                )
            })
            .chain(self.stage_balances.iter().map(|(id, name, balance)| {
                let rate = |value: Option<f64>| {
                    value.map_or_else(
                        || "Incomplete".into(),
                        |value| {
                            let number = self.units.csv_value(self.quantity, value, self.decimal);
                            format!("{number} {}", self.unit())
                        },
                    )
                };
                format!(
                    "{name} · Stage (#{id}), {} · In {} · Out {} · Residual {}",
                    balance.status.label(),
                    rate(balance.inlet),
                    rate(balance.outlet),
                    rate(balance.residual)
                )
            }))
            .collect();
        let mut diagnostic_rows = Vec::new();
        for duty in &self.duty_diagnostics {
            let name = &duty.name;
            let id = duty.id;
            let rate = duty
                .rate
                .value()
                .map_or_else(|| duty.rate.status().into(), |rate| self.format_rate(rate));
            if let Some((status, diagnostic)) = &duty.calculation {
                let mut row =
                    format!("{name} (#{id}) · Duty {rate} · Utility calculation {status}");
                if !diagnostic.is_empty() {
                    let _ = write!(row, " · {diagnostic}");
                }
                diagnostic_rows.push(row);
            }
            if let Some(linked) = duty.linked {
                let comparison = linked.comparison(&self.units, self.decimal);
                let material = self.format_balance_rate(linked.material_rate);
                diagnostic_rows.push(format!(
                    "{name} (#{id}) · Linked duty {rate} · Material enthalpy change {material} · {comparison}"
                ));
            }
        }
        let flow_table_y = self.height + if legend.is_empty() { 0.0 } else { 23.0 };
        let block_table_y = flow_table_y + (flow_rows.len() as f32 + 1.0) * 18.0;
        let diagnostics_y = block_table_y + (block_rows.len() as f32 + 1.0) * 18.0;
        let source_y = diagnostics_y
            + if diagnostic_rows.is_empty() {
                0.0
            } else {
                (diagnostic_rows.len() as f32 + 1.0) * 18.0
            };
        let height = source_y + (self.property_sources.len() as f32 + 1.0) * 18.0;
        let text_width = [(title.as_str(), 16.0)]
            .into_iter()
            .chain(reference.iter().map(|row| (row.as_str(), 12.0)))
            .chain(flow_rows.iter().map(|row| (row.as_str(), 12.0)))
            .chain(block_rows.iter().map(|row| (row.as_str(), 12.0)))
            .chain(diagnostic_rows.iter().map(|row| (row.as_str(), 12.0)))
            .chain(self.property_sources.iter().map(|row| (row.as_str(), 12.0)))
            .map(|(row, size)| 36.0 + svg_text_width(row, size))
            .fold(0.0, f32::max);
        let width = self.width.max(legend_width + 36.0).max(text_width);
        let mut svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {} {}\">\n<title>{title}</title>\n",
            width, height, width, height,
        );
        if let Some(provenance) = &self.calculation_provenance_json {
            let _ = writeln!(
                svg,
                "<metadata id=\"calculation-provenance\">{}</metadata>",
                xml(provenance)
            );
        }
        let _ = writeln!(
            svg,
            "<rect width=\"100%\" height=\"100%\" fill=\"{background}\"/>\n<g fill=\"{text}\" font-family=\"sans-serif\">\n<text x=\"18\" y=\"23\" font-size=\"16\">{title}</text>"
        );
        if let Some(reference) = reference {
            let _ = writeln!(
                svg,
                "<text x=\"18\" y=\"41\" font-family=\"sans-serif\" font-size=\"12\">{}</text>",
                xml(&reference)
            );
        }
        for (ribbon, row) in self.ribbons.iter().zip(&flow_rows) {
            let stroke = color(SankeyColor::for_ribbon(self.quantity, ribbon.energy_kind));
            let category = if self.quantity == Quantity::Energy {
                format!(" · {}", ribbon.energy_label())
            } else {
                String::new()
            };
            let _ = write!(
                svg,
                "<polyline fill=\"none\" stroke=\"{stroke}\" stroke-opacity=\"{opacity}\" stroke-width=\"{}\" points=\"",
                ribbon.width
            );
            for [x, y] in &ribbon.points {
                let _ = write!(svg, "{x},{y} ");
            }
            let _ = writeln!(svg, "\"><title>{}{category}</title></polyline>", xml(row));
        }
        if self.quantity == Quantity::Energy {
            for ribbon in &self.ribbons {
                let [x, y] = ribbon.marker_position();
                let tag = ribbon.category_tag();
                let _ = writeln!(
                    svg,
                    "<text x=\"{x}\" y=\"{}\" font-size=\"12\" font-weight=\"bold\" text-anchor=\"middle\" stroke=\"{background}\" stroke-width=\"4\" paint-order=\"stroke\">{tag}</text>",
                    y + 4.0
                );
            }
        }
        for block in &self.blocks {
            let _ = writeln!(
                svg,
                "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"{block_radius}\" fill=\"{nodes}\"><title>{}</title></rect>",
                block.x,
                block.y,
                block.width,
                block.height,
                xml(&block.caption())
            );
            if block.stage_balance.is_some() {
                let center = block.x + block.width * 0.5;
                let _ = writeln!(
                    svg,
                    "<line x1=\"{center}\" x2=\"{center}\" y1=\"{}\" y2=\"{}\" stroke=\"{background}\"/>",
                    block.y,
                    block.y + block.height
                );
            }
            if let Some(label) = &block.label {
                let _ = writeln!(
                    svg,
                    "<text x=\"{}\" y=\"{}\" font-size=\"{label_size}\">{}</text>",
                    label.position[0],
                    label.position[1] + f32::from(label_size),
                    xml(&label.text)
                );
            }
        }
        let mut x = 18.0;
        for (kind, label) in legend {
            let fill = color(SankeyColor::for_ribbon(self.quantity, kind));
            let _ = writeln!(
                svg,
                "<rect x=\"{x}\" y=\"{}\" width=\"14\" height=\"5\" rx=\"2\" fill=\"{fill}\"/><text x=\"{}\" y=\"{}\" font-family=\"sans-serif\" font-size=\"12\">{label}</text>",
                self.height + 5.0,
                x + 20.0,
                self.height + 12.0
            );
            x += legend_item_width(&label);
        }
        let _ = writeln!(
            svg,
            "<text x=\"18\" y=\"{}\" font-family=\"sans-serif\" font-size=\"13\" font-weight=\"bold\">Flow rates</text>",
            flow_table_y + 13.0
        );
        for (index, row) in flow_rows.iter().enumerate() {
            let _ = writeln!(
                svg,
                "<text x=\"18\" y=\"{}\" font-family=\"sans-serif\" font-size=\"12\">{}</text>",
                flow_table_y + (index as f32 + 2.0) * 18.0 - 4.0,
                xml(row)
            );
        }
        let _ = writeln!(
            svg,
            "<text x=\"18\" y=\"{}\" font-size=\"13\" font-weight=\"bold\">Block records</text>",
            block_table_y + 13.0
        );
        for (index, row) in block_rows.iter().enumerate() {
            let _ = writeln!(
                svg,
                "<text x=\"18\" y=\"{}\" font-size=\"12\">{}</text>",
                block_table_y + (index as f32 + 2.0) * 18.0 - 4.0,
                xml(row)
            );
        }
        if !diagnostic_rows.is_empty() {
            let _ = writeln!(
                svg,
                "<text x=\"18\" y=\"{}\" font-size=\"13\" font-weight=\"bold\">Utility diagnostics</text>",
                diagnostics_y + 13.0
            );
            for (index, row) in diagnostic_rows.iter().enumerate() {
                let _ = writeln!(
                    svg,
                    "<text x=\"18\" y=\"{}\" font-size=\"12\">{}</text>",
                    diagnostics_y + (index as f32 + 2.0) * 18.0 - 4.0,
                    xml(row)
                );
            }
        }
        for (index, source) in self.property_sources.iter().enumerate() {
            let _ = writeln!(
                svg,
                "<text x=\"18\" y=\"{}\" font-family=\"sans-serif\" font-size=\"12\">{}</text>",
                source_y + (index as f32 + 1.0) * 18.0 - 4.0,
                xml(source)
            );
        }
        svg.push_str("</g>\n</svg>\n");
        Ok(svg)
    }
}

/// Shared palette for on-screen diagrams and their SVG exports.
pub fn flow_color(quantity: Quantity, kind: Option<EnergyKind>, dark_mode: bool) -> [u8; 3] {
    let (light, dark) = match (quantity, kind) {
        (Quantity::Mass, _) | (Quantity::Energy, None) => ([22, 125, 128], [96, 207, 204]),
        (_, Some(EnergyKind::ElectricalPower)) => ([100, 64, 174], [184, 155, 247]),
        (_, Some(EnergyKind::ShaftWork)) => ([55, 119, 60], [131, 203, 123]),
        (_, Some(EnergyKind::Heat)) => ([172, 89, 15], [238, 170, 95]),
        (_, Some(EnergyKind::Cooling)) => ([29, 111, 178], [101, 178, 246]),
        (_, Some(EnergyKind::Unspecified)) => ([92, 99, 112], [168, 178, 194]),
    };
    if dark_mode { dark } else { light }
}

fn svg_color([red, green, blue]: [u8; 3]) -> String {
    format!("#{red:02x}{green:02x}{blue:02x}")
}

fn truncate_label(name: &str, width: f32, font_size: f32) -> String {
    if svg_text_width(name, font_size) <= width {
        return name.to_owned();
    }
    let mut remaining = width - svg_text_width("…", font_size);
    name.chars()
        .take_while(|character| {
            remaining -= if character.is_ascii() {
                font_size
            } else {
                font_size * 1.5
            };
            remaining >= 0.0
        })
        .chain(['…'])
        .collect()
}

#[derive(Clone, Copy)]
struct LabelRect {
    min: [f32; 2],
    max: [f32; 2],
}

impl LabelRect {
    fn at([x, y]: [f32; 2], width: f32, height: f32) -> Self {
        Self {
            min: [x, y],
            max: [x + width, y + height],
        }
    }

    fn intersects(self, other: Self) -> bool {
        (0..2).all(|axis| self.min[axis] < other.max[axis] && self.max[axis] > other.min[axis])
    }
}

fn place_labels(
    blocks: &mut [ChartBlock],
    ribbons: &[Ribbon],
    max_width: f32,
    font_size: u8,
    [width, height]: [f32; 2],
) {
    let size = f32::from(font_size);
    let mut occupied: Vec<_> = blocks
        .iter()
        .map(|block| LabelRect::at([block.x, block.y], block.width, block.height))
        .collect();
    for ribbon in ribbons {
        let padding = ribbon.width * 0.5 + 2.0;
        occupied.extend(ribbon.points.windows(2).map(|pair| {
            let [a, b] = [pair[0], pair[1]];
            LabelRect {
                min: [a[0].min(b[0]) - padding, a[1].min(b[1]) - padding],
                max: [a[0].max(b[0]) + padding, a[1].max(b[1]) + padding],
            }
        }));
        let [x, y] = ribbon.marker_position();
        occupied.push(LabelRect::at([x - 15.0, y - 9.0], 30.0, 18.0));
    }
    'blocks: for block in blocks {
        let above = block.y - size - 7.0;
        let below = block.y + block.height + 5.0;
        let caption = block.caption();
        for available in [max_width, max_width * 0.75, max_width * 0.5] {
            let text = truncate_label(&caption, available, size);
            let text_width = svg_text_width(&text, size);
            for y in [above, below, below + size, below + 2.0 * size] {
                for x in [
                    block.x + block.width + 5.0,
                    block.x,
                    block.x - text_width - 5.0,
                ] {
                    let position = [x, y];
                    let rect = LabelRect::at(position, text_width, size + 4.0);
                    if rect.min[0] >= 12.0
                        && rect.min[1] >= 48.0
                        && rect.max[0] <= width - 8.0
                        && rect.max[1] <= height - 8.0
                        && !occupied.iter().any(|other| rect.intersects(*other))
                    {
                        occupied.push(rect);
                        block.label = Some(ChartLabel { text, position });
                        continue 'blocks;
                    }
                }
            }
        }
    }
}

fn legend_item_width(label: &str) -> f32 {
    svg_text_width(label, 12.0) + 32.0
}

fn svg_text_width(text: &str, font_size: f32) -> f32 {
    // SVG viewers select their own fallback fonts. Allow room for wide glyphs.
    text.chars()
        .map(|character| if character.is_ascii() { 1.0 } else { 1.5 })
        .sum::<f32>()
        * font_size
}

fn property_sources(
    document: &Document,
    evaluation: &Evaluation,
    quantity: Quantity,
) -> BTreeSet<String> {
    if quantity != Quantity::Energy {
        return BTreeSet::new();
    }
    let properties = evaluation.properties();
    let mut sources = BTreeSet::new();
    for flow in &document.flows {
        if evaluation
            .rate(quantity, flow.id)
            .value()
            .is_none_or(|value| value == 0.0)
        {
            continue;
        }
        match flow.spec {
            FlowSpec::Material {
                energy: Some(EnergySpec::FromState),
                ..
            } => {
                if let Some(package) = &properties.package {
                    sources.insert(format!(
                        "{} {} · {} {}",
                        package.model, package.model_version, package.data, package.data_version
                    ));
                }
            }
            FlowSpec::Energy {
                energy: Some(EnergySpec::FromUtility),
            } => {
                if let Some(Ok(utility)) = properties.utility(flow.id) {
                    sources.insert(format!(
                        "{} {} · {} {}",
                        utility.model.identifier,
                        utility.model.implementation_version,
                        utility.data.identifier,
                        utility.data.version
                    ));
                }
            }
            _ => {}
        }
    }
    sources
}

fn layers(links: &[Link<'_>]) -> BTreeMap<Id, usize> {
    let mut incoming = BTreeMap::<Id, usize>::new();
    let mut outgoing = BTreeMap::<Id, Vec<Id>>::new();
    for link in links {
        incoming.entry(link.from).or_default();
        *incoming.entry(link.to).or_default() += 1;
        outgoing.entry(link.from).or_default().push(link.to);
    }
    let mut ready: BTreeSet<_> = incoming
        .iter()
        .filter_map(|(&id, &count)| (count == 0).then_some(id))
        .collect();
    let mut columns = BTreeMap::new();
    let mut prior = BTreeMap::<Id, usize>::new();
    while let Some(id) = ready
        .pop_first()
        .or_else(|| incoming.keys().next().copied())
    {
        incoming.remove(&id);
        let column = prior.remove(&id).unwrap_or_default();
        columns.insert(id, column);
        for target in outgoing.get(&id).into_iter().flatten() {
            if let Some(count) = incoming.get_mut(target) {
                let next_column = prior.entry(*target).or_default();
                *next_column = (*next_column).max(column + 1);
                *count -= 1;
                if *count == 0 {
                    ready.insert(*target);
                }
            }
        }
    }
    columns
}

pub fn curve(start: [f32; 2], end: [f32; 2]) -> Vec<[f32; 2]> {
    (0..=24)
        .map(|step| {
            let t = step as f32 / 24.0;
            let s = 1.0 - t;
            let x =
                start[0] + (end[0] - start[0]) * (1.5 * s * s * t + 1.5 * s * t * t + t * t * t);
            let y = start[1] + (end[1] - start[1]) * t * t * (3.0 - 2.0 * t);
            [x, y]
        })
        .collect()
}

fn xml(value: &str) -> String {
    value
        .chars()
        .filter(|c| {
            (!c.is_control() || matches!(c, '\t' | '\r' | '\n'))
                && !matches!(c, '\u{fffe}' | '\u{ffff}')
        })
        .collect::<String>()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
