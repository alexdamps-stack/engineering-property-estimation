use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use crate::{
    Document, EnergyKind, EnergySpec, Evaluation, FlowSpec, Id, Quantity, Role, SankeyAppearance,
    SankeyColor, Status,
};

const NODE_WIDTH: f32 = 13.0;

#[derive(Debug)]
pub struct ChartBlock {
    pub id: Id,
    pub name: String,
    pub role: Role,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug)]
pub struct Ribbon {
    pub id: Id,
    pub name: String,
    pub value: f64,
    /// Endpoints in the drawn direction, including reversed energy flows.
    pub from: Id,
    pub to: Id,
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
    pub label_width: f32,
    export_blocker: Option<&'static str>,
    appearance: SankeyAppearance,
    energy_reference: String,
    property_sources: BTreeSet<String>,
}

struct Link<'a> {
    id: Id,
    name: &'a str,
    from: Id,
    to: Id,
    value: f64,
    energy_kind: Option<EnergyKind>,
}

impl Chart {
    pub fn new(document: &Document, evaluation: &Evaluation, quantity: Quantity) -> Self {
        let appearance = &document.sankey_appearance;
        let [column_spacing, row_spacing] = appearance.spacing.spacing();
        let label_width = column_spacing - NODE_WIDTH - 18.0;
        let links: Vec<_> = document
            .flows
            .iter()
            .filter_map(|flow| {
                let value = evaluation.rate(quantity, flow.id).value()?;
                if value == 0.0 {
                    return None;
                }
                let (from, to) = if value < 0.0 {
                    (flow.to, flow.from)
                } else {
                    (flow.from, flow.to)
                };
                Some(Link {
                    id: flow.id,
                    name: &flow.name,
                    from,
                    to,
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
        let return_count = links
            .iter()
            .filter(|link| columns[&link.from] >= columns[&link.to])
            .count();
        let top_margin = 62.0 + return_count as f32 * 15.0;
        let mut rows = BTreeMap::<usize, usize>::new();
        let mut anchors = BTreeMap::new();
        let mut blocks = Vec::new();
        let mut max_x: f32 = 280.0;
        let mut max_y: f32 = 170.0;
        for block in &document.blocks {
            let Some(&column) = columns.get(&block.id) else {
                continue;
            };
            let row = rows.entry(column).or_default();
            let [incoming, outgoing] = totals[&block.id].map(|total| (total * scale) as f32);
            let height = incoming.max(outgoing).max(5.0);
            let x = 56.0 + column as f32 * column_spacing;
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
                x,
                y,
                width: NODE_WIDTH,
                height,
            });
            let name_width =
                block.name.chars().count() as f32 * f32::from(appearance.label_size) * 0.66;
            max_x = max_x.max(x + name_width.min(label_width).max(80.0) + 32.0);
            max_y = max_y.max(y + height + 24.0);
        }
        let mut lane = 0;
        let mut ribbons = Vec::new();
        for link in links {
            let width = (link.value.abs() / max_rate * scale) as f32;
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
                lane += 1;
                let top = 35.0 + lane as f32 * 15.0;
                vec![
                    start,
                    [start[0] + 25.0, start[1]],
                    [start[0] + 29.0, top],
                    [end[0] - 29.0, top],
                    [end[0] - 25.0, end[1]],
                    end,
                ]
            };
            ribbons.push(Ribbon {
                id: link.id,
                name: link.name.into(),
                value: link.value,
                from: link.from,
                to: link.to,
                is_return,
                energy_kind: link.energy_kind,
                points,
                width,
            });
        }
        Self {
            quantity,
            status: evaluation.status(quantity),
            width: max_x,
            height: max_y,
            blocks,
            ribbons,
            label_width,
            export_blocker: evaluation.sankey_blocker(document, quantity),
            appearance: appearance.clone(),
            energy_reference: document.energy_reference.clone(),
            property_sources: property_sources(document, evaluation, quantity),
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
        let title = format!(
            "{} Sankey ({})",
            self.quantity.label(),
            self.quantity.unit()
        );
        let appearance = &self.appearance;
        let color = |target| svg_color(appearance.color(target, system_dark));
        let background = color(SankeyColor::Background);
        let text = color(SankeyColor::Text);
        let nodes = color(SankeyColor::Blocks);
        let opacity = appearance.ribbon_opacity();
        let block_radius = appearance.block_radius();
        let label_size = appearance.label_size;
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
                    self.quantity.format_rate(ribbon.value)
                )
            })
            .collect();
        let block_labels: Vec<_> = self
            .blocks
            .iter()
            .map(|block| truncate_label(&block.name, self.label_width, label_size))
            .collect();
        let flow_table_y = self.height + if legend.is_empty() { 0.0 } else { 23.0 };
        let height =
            flow_table_y + ((self.ribbons.len() + self.property_sources.len()) as f32 + 2.0) * 18.0;
        let text_width = [(title.as_str(), 16.0)]
            .into_iter()
            .chain(reference.iter().map(|row| (row.as_str(), 11.0)))
            .chain(flow_rows.iter().map(|row| (row.as_str(), 12.0)))
            .chain(self.property_sources.iter().map(|row| (row.as_str(), 11.0)))
            .map(|(row, size)| 36.0 + svg_text_width(row, size))
            .fold(0.0, f32::max);
        let node_label_width = self
            .blocks
            .iter()
            .zip(&block_labels)
            .filter(|_| appearance.show_labels)
            .map(|(block, label)| {
                block.x + block.width + 23.0 + svg_text_width(label, f32::from(label_size))
            })
            .fold(0.0, f32::max);
        let width = self
            .width
            .max(legend_width + 36.0)
            .max(text_width)
            .max(node_label_width);
        let mut svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {} {}\">\n<title>{title}</title>\n<rect width=\"100%\" height=\"100%\" fill=\"{background}\"/>\n<g fill=\"{text}\" font-family=\"sans-serif\">\n<text x=\"18\" y=\"23\" font-size=\"16\">{title}</text>\n",
            width, height, width, height,
        );
        if let Some(reference) = reference {
            let _ = writeln!(
                svg,
                "<text x=\"18\" y=\"41\" font-family=\"sans-serif\" font-size=\"11\">{}</text>",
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
        for (block, label) in self.blocks.iter().zip(&block_labels) {
            let _ = writeln!(
                svg,
                "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"{block_radius}\" fill=\"{nodes}\"><title>{}</title></rect>",
                block.x,
                block.y,
                block.width,
                block.height,
                xml(&block.name)
            );
            if appearance.show_labels {
                let _ = writeln!(
                    svg,
                    "<text x=\"{}\" y=\"{}\" font-size=\"{label_size}\">{}</text>",
                    block.x + block.width + 5.0,
                    block.y - 5.0,
                    xml(label)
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
        for (index, source) in self.property_sources.iter().enumerate() {
            let _ = writeln!(
                svg,
                "<text x=\"18\" y=\"{}\" font-family=\"sans-serif\" font-size=\"11\">{}</text>",
                flow_table_y + (self.ribbons.len() as f32 + index as f32 + 2.0) * 18.0 - 4.0,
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

fn truncate_label(name: &str, width: f32, font_size: u8) -> String {
    let limit = (width / (f32::from(font_size) * 0.66)).floor() as usize;
    if name.chars().count() <= limit {
        return name.to_owned();
    }
    name.chars()
        .take(limit.saturating_sub(1))
        .chain(['…'])
        .collect()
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
