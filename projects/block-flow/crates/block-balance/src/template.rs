use std::collections::BTreeSet;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{
    Document, Endpoint, EnergyKind, EnergySpec, FlowMedium, FlowSpec, MassSpec, Role,
    write_atomically,
};

const MAX_TEMPLATE_BYTES: u64 = 128 * 1024;
const MAX_PORTS: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Inlet,
    Outlet,
}

impl Direction {
    pub fn label(self) -> &'static str {
        match self {
            Self::Inlet => "Inlet",
            Self::Outlet => "Outlet",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TemplatePort {
    pub name: String,
    pub direction: Direction,
    pub required: bool,
    /// Medium and default outlet specifications. Inlets use an empty specification.
    pub specification: FlowSpec,
    #[serde(default, skip_serializing_if = "EnergyKind::is_unspecified")]
    pub energy_kind: EnergyKind,
}

impl TemplatePort {
    pub fn new(name: &str, direction: Direction, medium: FlowMedium) -> Self {
        Self {
            name: name.into(),
            direction,
            required: true,
            specification: medium.empty_spec(),
            energy_kind: EnergyKind::Unspecified,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BlockTemplate {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    pub ports: Vec<TemplatePort>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct TemplateFile {
    document_type: String,
    format_version: u32,
    template: BlockTemplate,
}

impl BlockTemplate {
    pub const MAX_PORTS: usize = MAX_PORTS;

    pub fn blank() -> Self {
        Self {
            name: "Custom block".into(),
            description: String::new(),
            ports: vec![
                TemplatePort::new("Feed", Direction::Inlet, FlowMedium::Material),
                material_out(
                    "Product",
                    Some(MassSpec::Remainder),
                    Some(EnergySpec::Remainder),
                ),
            ],
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("Enter a template name.".into());
        }
        if self.ports.len() > MAX_PORTS {
            return Err(format!("A block supports up to {MAX_PORTS} named ports."));
        }
        if !self
            .ports
            .iter()
            .any(|port| port.direction == Direction::Inlet)
            || !self
                .ports
                .iter()
                .any(|port| port.direction == Direction::Outlet)
        {
            return Err("Add at least one inlet and one outlet.".into());
        }
        let mut names = BTreeSet::new();
        let mut mass_remainders = 0;
        let mut energy_remainders = 0;
        for port in &self.ports {
            let name = port.name.trim();
            if name.is_empty() || !names.insert(name.to_lowercase()) {
                return Err("Every port needs a unique name.".into());
            }
            port.specification.validate()?;
            if port.specification.medium() == FlowMedium::Material
                && !port.energy_kind.is_unspecified()
            {
                return Err(format!(
                    "Material port {name} cannot set an energy duty type."
                ));
            }
            if port.specification.energy() == Some(EnergySpec::FromUtility)
                && !port.energy_kind.allows_thermal_utility()
            {
                return Err(format!(
                    "Port {name} needs a thermal energy type to use a utility."
                ));
            }
            if port.direction == Direction::Inlet
                && port.specification != port.specification.medium().empty_spec()
            {
                return Err(format!("Inlet {name} cannot set an outlet rule."));
            }
            mass_remainders += usize::from(matches!(
                port.specification,
                FlowSpec::Material {
                    mass: Some(MassSpec::Remainder),
                    ..
                }
            ));
            energy_remainders +=
                usize::from(port.specification.energy() == Some(EnergySpec::Remainder));
        }
        if mass_remainders > 1 || energy_remainders > 1 {
            return Err("Specify at most one remaining outlet per quantity.".into());
        }
        Ok(())
    }

    pub fn open(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|error| error.to_string())?;
        let mut text = String::new();
        file.take(MAX_TEMPLATE_BYTES + 1)
            .read_to_string(&mut text)
            .map_err(|error| error.to_string())?;
        if text.len() as u64 > MAX_TEMPLATE_BYTES {
            return Err("The block template exceeds 128 KiB.".into());
        }
        let file: TemplateFile = serde_json::from_str(&text).map_err(|error| error.to_string())?;
        if file.document_type != "block_template" || !matches!(file.format_version, 1 | 2) {
            return Err("Unsupported template type or version.".into());
        }
        file.template.validate()?;
        Ok(file.template)
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        self.validate()?;
        let text = serde_json::to_string_pretty(&TemplateFile {
            document_type: "block_template".into(),
            format_version: 2,
            template: self.clone(),
        })
        .map_err(|error| error.to_string())?;
        if text.len() as u64 > MAX_TEMPLATE_BYTES {
            return Err("The block template exceeds 128 KiB.".into());
        }
        write_atomically(path, text.as_bytes()).map_err(|error| error.to_string())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuiltinTemplate {
    Mixer,
    Splitter,
    Heater,
    Cooler,
    Pump,
    BulkSeparator,
}

impl BuiltinTemplate {
    pub const ALL: [Self; 6] = [
        Self::Mixer,
        Self::Splitter,
        Self::Heater,
        Self::Cooler,
        Self::Pump,
        Self::BulkSeparator,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Mixer => "Mixer",
            Self::Splitter => "Splitter",
            Self::Heater => "Heater",
            Self::Cooler => "Cooler",
            Self::Pump => "Pump",
            Self::BulkSeparator => "Bulk separator",
        }
    }

    pub fn template(self) -> BlockTemplate {
        let inlet = |name| TemplatePort::new(name, Direction::Inlet, FlowMedium::Material);
        let duty = |name, direction, kind| {
            let mut port = TemplatePort::new(name, direction, FlowMedium::Energy);
            port.energy_kind = kind;
            port
        };
        let product = || {
            material_out(
                "Product",
                Some(MassSpec::Remainder),
                Some(EnergySpec::Remainder),
            )
        };
        let (description, ports) = match self {
            Self::Mixer => (
                "Combines two feeds into one outlet.",
                vec![inlet("Feed A"), inlet("Feed B"), product()],
            ),
            Self::Splitter => (
                "Splits a feed by mass and gives both outlets the same specific enthalpy.",
                vec![
                    inlet("Feed"),
                    material_out(
                        "Branch A",
                        Some(MassSpec::Share(0.5)),
                        Some(EnergySpec::FollowMassSplit),
                    ),
                    material_out(
                        "Branch B",
                        Some(MassSpec::Remainder),
                        Some(EnergySpec::Remainder),
                    ),
                ],
            ),
            Self::Heater => (
                "Adds a supplied heating duty to the material energy balance.",
                vec![
                    inlet("Feed"),
                    duty("Heat input", Direction::Inlet, EnergyKind::Heat),
                    product(),
                ],
            ),
            Self::Cooler => (
                "Subtracts a specified cooling duty from the material energy balance.",
                vec![
                    inlet("Feed"),
                    product(),
                    duty("Heat removed", Direction::Outlet, EnergyKind::Cooling),
                ],
            ),
            Self::Pump => (
                "Adds supplied shaft work to the material energy balance. Specify the work rate.",
                vec![
                    inlet("Feed"),
                    duty("Shaft work", Direction::Inlet, EnergyKind::ShaftWork),
                    product(),
                ],
            ),
            Self::BulkSeparator => (
                "Allocates bulk mass by a specified yield. Supply product or waste enthalpy to close energy.",
                vec![
                    inlet("Feed"),
                    product(),
                    material_out("Waste", Some(MassSpec::Share(0.1)), None),
                ],
            ),
        };
        BlockTemplate {
            name: self.label().into(),
            description: description.into(),
            ports,
        }
    }

    pub fn example(self) -> Document {
        let mut document = Document::default();
        document.energy_enabled = true;
        document.energy_reference = "Illustrative material enthalpy reference".into();
        let template = self.template();
        let block = document
            .place_template(template.clone(), [260.0, 100.0])
            .expect("built-in template");
        let mut inputs = 0;
        let mut outputs = 0;
        for (port_index, port) in template.ports.iter().enumerate() {
            let medium = port.specification.medium();
            let (role, x, row) = match port.direction {
                Direction::Inlet => {
                    inputs += 1;
                    (Role::Source, 35.0, inputs)
                }
                Direction::Outlet => {
                    outputs += 1;
                    (Role::Sink, 485.0, outputs)
                }
            };
            let end_block = document
                .add_block(
                    role,
                    port.name.clone(),
                    [x, 30.0 + (row - 1) as f32 * 105.0],
                )
                .expect("example boundary");
            let block = Endpoint {
                block,
                port: Some(port_index),
            };
            let boundary = Endpoint {
                block: end_block,
                port: None,
            };
            let (from, to) = if role == Role::Source {
                (boundary, block)
            } else {
                (block, boundary)
            };
            let flow_id = document
                .connect_ports(from, to, medium)
                .expect("example flow");
            let flow = document
                .flows
                .iter_mut()
                .find(|flow| flow.id == flow_id)
                .expect("added flow");
            match (role, &mut flow.spec) {
                (Role::Source, FlowSpec::Material { mass, energy }) => {
                    *mass = Some(MassSpec::Fixed(
                        if self == Self::Mixer { 500.0 } else { 1000.0 } / 3600.0,
                    ));
                    *energy = Some(EnergySpec::SpecificEnthalpy(360_000.0));
                }
                (_, FlowSpec::Energy { energy }) => {
                    *energy = Some(EnergySpec::Fixed(if self == Self::Pump {
                        2500.0
                    } else {
                        15_000.0
                    }));
                }
                (Role::Sink, FlowSpec::Material { energy, .. }) if port.name == "Waste" => {
                    *energy = Some(EnergySpec::SpecificEnthalpy(360_000.0));
                }
                _ => {}
            }
            flow.confirm_material_energy(&document.energy_reference);
        }
        document
    }
}

fn material_out(name: &str, mass: Option<MassSpec>, energy: Option<EnergySpec>) -> TemplatePort {
    TemplatePort {
        name: name.into(),
        direction: Direction::Outlet,
        required: true,
        specification: FlowSpec::Material { mass, energy },
        energy_kind: EnergyKind::Unspecified,
    }
}
