use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::stage::StageGraph;
use crate::{
    BlockTemplate, Direction, ProcessPackage, ProjectUnits, SankeyAppearance, Stage, StreamState,
    TemplatePort, UtilityEntry,
};

pub type Id = u64;
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_ID: Id = (1 << 53) - 1;
const MANUAL_REFERENCE_VERSION: u32 = 6;
const DISPLAY_UNITS_VERSION: u32 = 7;
const STAGE_FORMAT_VERSION: u32 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Process,
    Source,
    Sink,
}

impl Role {
    pub fn label(self) -> &'static str {
        match self {
            Self::Process => "Process block",
            Self::Source => "Source",
            Self::Sink => "Sink",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Block {
    pub id: Id,
    pub name: String,
    pub role: Role,
    pub position: [f32; 2],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<BlockTemplate>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MassSpec {
    Fixed(f64),
    Share(f64),
    Remainder,
}

impl MassSpec {
    pub fn is_outlet_rule(self) -> bool {
        matches!(self, Self::Share(_) | Self::Remainder)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnergySpec {
    Fixed(f64),
    SpecificEnthalpy(f64),
    FromState,
    FromUtility,
    InletShare(f64),
    FollowMassSplit,
    Remainder,
}

impl EnergySpec {
    pub fn is_outlet_rule(self) -> bool {
        matches!(
            self,
            Self::InletShare(_) | Self::FollowMassSplit | Self::Remainder
        )
    }
}

/// Describes energy transferred on a duty link. All rates are stored in watts.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnergyKind {
    ElectricalPower,
    ShaftWork,
    Heat,
    Cooling,
    #[default]
    Unspecified,
}

impl EnergyKind {
    pub const MATERIAL_LABEL: &str = "Material energy";
    pub const MATERIAL_TAG: &str = "ME";
    pub const ALL: [Self; 5] = [
        Self::ElectricalPower,
        Self::ShaftWork,
        Self::Heat,
        Self::Cooling,
        Self::Unspecified,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::ElectricalPower => "Electrical power",
            Self::ShaftWork => "Shaft work",
            Self::Heat => "Heat",
            Self::Cooling => "Cooling",
            Self::Unspecified => "Unspecified",
        }
    }

    pub fn tag(self) -> &'static str {
        match self {
            Self::ElectricalPower => "EP",
            Self::ShaftWork => "SW",
            Self::Heat => "H",
            Self::Cooling => "C",
            Self::Unspecified => "E",
        }
    }

    pub fn legend_entry(kind: Option<Self>) -> String {
        let tag = kind.map_or(Self::MATERIAL_TAG, Self::tag);
        let label = kind.map_or(Self::MATERIAL_LABEL, Self::label);
        format!("{tag} · {label}")
    }

    pub fn allows_thermal_utility(self) -> bool {
        matches!(self, Self::Heat | Self::Cooling | Self::Unspecified)
    }

    pub(crate) fn is_unspecified(&self) -> bool {
        *self == Self::Unspecified
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlowMedium {
    Material,
    Energy,
}

impl FlowMedium {
    pub fn label(self) -> &'static str {
        match self {
            Self::Material => "Material",
            Self::Energy => "Energy",
        }
    }

    pub fn empty_spec(self) -> FlowSpec {
        match self {
            Self::Material => FlowSpec::Material {
                mass: None,
                energy: None,
            },
            Self::Energy => FlowSpec::Energy { energy: None },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum FlowSpec {
    Material {
        mass: Option<MassSpec>,
        energy: Option<EnergySpec>,
    },
    Energy {
        energy: Option<EnergySpec>,
    },
}

impl FlowSpec {
    pub fn medium(&self) -> FlowMedium {
        match self {
            Self::Material { .. } => FlowMedium::Material,
            Self::Energy { .. } => FlowMedium::Energy,
        }
    }

    pub fn energy(&self) -> Option<EnergySpec> {
        match *self {
            Self::Material { energy, .. } | Self::Energy { energy } => energy,
        }
    }

    pub fn has_manual_material_energy(&self) -> bool {
        matches!(
            self,
            Self::Material {
                energy: Some(EnergySpec::Fixed(_) | EnergySpec::SpecificEnthalpy(_)),
                ..
            }
        )
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        validate_spec(self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Endpoint {
    pub block: Id,
    pub port: Option<usize>,
}

impl Endpoint {
    pub fn block(block: Id) -> Self {
        Self { block, port: None }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UtilityMaterialPair {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supply: Option<Id>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub return_flow: Option<Id>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Flow {
    pub id: Id,
    pub name: String,
    pub from: Id,
    pub to: Id,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_port: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_port: Option<usize>,
    pub spec: FlowSpec,
    #[serde(default, skip_serializing_if = "EnergyKind::is_unspecified")]
    pub energy_kind: EnergyKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<StreamState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub utility: Option<UtilityEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirmed_energy_reference: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub utility_material_pair: Option<UtilityMaterialPair>,
}

impl Flow {
    pub fn confirm_material_energy(&mut self, reference: &str) {
        self.confirmed_energy_reference = (self.spec.has_manual_material_energy()
            && !reference.trim().is_empty())
        .then(|| reference.trim().to_owned());
    }

    /// Energy carried by a material stream has no duty classification.
    pub fn duty_kind(&self) -> Option<EnergyKind> {
        (self.spec.medium() == FlowMedium::Energy).then_some(self.energy_kind)
    }

    pub fn energy_label(&self) -> &'static str {
        self.duty_kind()
            .map_or(EnergyKind::MATERIAL_LABEL, EnergyKind::label)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Document {
    document_type: String,
    format_version: u32,
    next_id: Id,
    pub blocks: Vec<Block>,
    pub flows: Vec<Flow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) stages: Vec<Stage>,
    pub energy_enabled: bool,
    pub energy_reference: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process_package: Option<ProcessPackage>,
    #[serde(default, skip_serializing_if = "SankeyAppearance::is_default")]
    pub sankey_appearance: SankeyAppearance,
    #[serde(default, skip_serializing_if = "ProjectUnits::is_default")]
    pub display_units: ProjectUnits,
}

impl Default for Document {
    fn default() -> Self {
        Self {
            document_type: "block_balance".into(),
            format_version: Self::FORMAT_VERSION,
            next_id: 1,
            blocks: Vec::new(),
            flows: Vec::new(),
            stages: Vec::new(),
            energy_enabled: false,
            energy_reference: String::new(),
            process_package: None,
            sankey_appearance: SankeyAppearance::default(),
            display_units: ProjectUnits::default(),
        }
    }
}

impl Document {
    /// The format written by Save.
    pub const FORMAT_VERSION: u32 = STAGE_FORMAT_VERSION;

    pub(crate) fn assign_id(&mut self) -> Result<Id, String> {
        if self.next_id >= MAX_ID {
            return Err("The document has exhausted its identifiers.".into());
        }
        let id = self.next_id;
        self.next_id += 1;
        Ok(id)
    }

    pub fn add_block(
        &mut self,
        role: Role,
        name: String,
        position: [f32; 2],
    ) -> Result<Id, String> {
        if !valid_position(position) {
            return Err("Block position is outside the diagram.".into());
        }
        let id = self.assign_id()?;
        self.blocks.push(Block {
            id,
            name,
            role,
            position,
            template: None,
        });
        Ok(id)
    }

    pub fn can_connect(&self, from: Id, to: Id) -> bool {
        let Some(source) = self.blocks.iter().find(|block| block.id == from) else {
            return false;
        };
        let Some(target) = self.blocks.iter().find(|block| block.id == to) else {
            return false;
        };
        from != to && valid_roles(source.role, target.role)
    }

    pub fn place_template(
        &mut self,
        template: BlockTemplate,
        position: [f32; 2],
    ) -> Result<Id, String> {
        template.validate()?;
        let name = template.name.trim().to_owned();
        let id = self.add_block(Role::Process, name, position)?;
        self.energy_enabled |= template
            .ports
            .iter()
            .any(|port| port.specification.medium() == FlowMedium::Energy);
        self.blocks.last_mut().expect("new block").template = Some(template);
        Ok(id)
    }

    pub fn port(&self, endpoint: Endpoint) -> Option<&TemplatePort> {
        self.blocks
            .iter()
            .find(|block| block.id == endpoint.block)?
            .template
            .as_ref()?
            .ports
            .get(endpoint.port?)
    }

    pub fn port_is_free(&self, endpoint: Endpoint, direction: Direction) -> bool {
        endpoint.port.is_none_or(|port| {
            !self.flows.iter().any(|flow| match direction {
                Direction::Inlet => flow.to == endpoint.block && flow.to_port == Some(port),
                Direction::Outlet => flow.from == endpoint.block && flow.from_port == Some(port),
            })
        })
    }

    pub fn can_connect_ports(&self, from: Endpoint, to: Endpoint, medium: FlowMedium) -> bool {
        self.can_connect(from.block, to.block)
            && [(from, Direction::Outlet), (to, Direction::Inlet)]
                .into_iter()
                .all(|(endpoint, direction)| {
                    let block = self
                        .blocks
                        .iter()
                        .find(|block| block.id == endpoint.block)
                        .expect("checked block");
                    valid_port(block, endpoint.port, direction, medium)
                        && self.port_is_free(endpoint, direction)
                })
    }

    pub fn connect_ports(
        &mut self,
        from: Endpoint,
        to: Endpoint,
        medium: FlowMedium,
    ) -> Result<Id, String> {
        let mut spec = self
            .port(from)
            .map_or_else(|| medium.empty_spec(), |port| port.specification.clone());
        let name = self.port(from).or_else(|| self.port(to)).map_or_else(
            || format!("Flow {}", self.flows.len() + 1),
            |port| port.name.clone(),
        );
        if spec.medium() != medium {
            return Err("The selected outlet carries a different quantity.".into());
        }
        let energy_kind = [from, to]
            .into_iter()
            .filter_map(|endpoint| self.port(endpoint).map(|port| port.energy_kind))
            .find(|kind| !kind.is_unspecified())
            .unwrap_or_default();
        if spec.energy() == Some(EnergySpec::FromUtility)
            && (!energy_kind.allows_thermal_utility()
                || self
                    .blocks
                    .iter()
                    .any(|block| block.id == to.block && block.role == Role::Process))
        {
            spec = medium.empty_spec();
        }
        let id = self.add_flow_at(from, to, name, spec, energy_kind)?;
        self.energy_enabled |= medium == FlowMedium::Energy;
        Ok(id)
    }

    pub fn add_flow(
        &mut self,
        from: Id,
        to: Id,
        name: String,
        spec: FlowSpec,
    ) -> Result<Id, String> {
        self.add_flow_at(
            Endpoint::block(from),
            Endpoint::block(to),
            name,
            spec,
            EnergyKind::Unspecified,
        )
    }

    pub fn add_energy_flow(
        &mut self,
        from: Id,
        to: Id,
        name: String,
        kind: EnergyKind,
        spec: EnergySpec,
    ) -> Result<Id, String> {
        let id = self.add_flow_at(
            Endpoint::block(from),
            Endpoint::block(to),
            name,
            FlowSpec::Energy { energy: Some(spec) },
            kind,
        )?;
        self.energy_enabled = true;
        Ok(id)
    }

    fn add_flow_at(
        &mut self,
        from: Endpoint,
        to: Endpoint,
        name: String,
        spec: FlowSpec,
        energy_kind: EnergyKind,
    ) -> Result<Id, String> {
        if !self.can_connect_ports(from, to, spec.medium()) {
            return Err("Choose available endpoints with compatible direction and medium.".into());
        }
        spec.validate()?;
        let id = self.assign_id()?;
        let mut flow = Flow {
            id,
            name,
            from: from.block,
            from_port: from.port,
            to: to.block,
            to_port: to.port,
            spec,
            energy_kind,
            state: None,
            utility: None,
            confirmed_energy_reference: None,
            utility_material_pair: None,
        };
        flow.confirm_material_energy(&self.energy_reference);
        self.flows.push(flow);
        Ok(id)
    }

    pub fn remove(&mut self, id: Id) {
        self.blocks.retain(|block| block.id != id);
        self.flows
            .retain(|flow| flow.id != id && flow.from != id && flow.to != id);
        if !self.stages.is_empty() {
            let graph = StageGraph::new(self);
            self.stages.retain_mut(|stage| {
                stage.members.remove(&id);
                stage.id != id && graph.validate_members(&stage.members).is_ok()
            });
        }
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        Self::from_json_with_source_version(text).map(|(document, _)| document)
    }

    fn from_json_with_source_version(text: &str) -> Result<(Self, u32), String> {
        if text.len() as u64 > MAX_FILE_BYTES {
            return Err("The balance document exceeds 8 MiB.".into());
        }
        let mut document: Self = serde_json::from_str(text).map_err(|error| error.to_string())?;
        let source_version = document.format_version;
        if document.format_version < STAGE_FORMAT_VERSION {
            #[derive(Deserialize)]
            struct LegacyFields {
                stages: Option<serde::de::IgnoredAny>,
            }
            let fields: LegacyFields =
                serde_json::from_str(text).map_err(|error| error.to_string())?;
            if fields.stages.is_some() {
                return Err(format!(
                    "Stage groups require format {STAGE_FORMAT_VERSION}."
                ));
            }
        }
        let original_format = document.format_version == 1
            && document.process_package.is_none()
            && document.flows.iter().all(|flow| {
                flow.state.is_none()
                    && flow.utility.is_none()
                    && !matches!(
                        flow.spec,
                        FlowSpec::Material {
                            energy: Some(EnergySpec::FromState),
                            ..
                        }
                    )
                    && !matches!(
                        flow.spec,
                        FlowSpec::Energy {
                            energy: Some(EnergySpec::FromUtility)
                        }
                    )
            });
        let pre_template_format = (original_format || document.format_version == 2)
            && document.blocks.iter().all(|block| block.template.is_none())
            && document.flows.iter().all(|flow| {
                flow.from_port.is_none()
                    && flow.to_port.is_none()
                    && !matches!(
                        flow.spec.energy(),
                        Some(EnergySpec::InletShare(_) | EnergySpec::FollowMassSplit)
                    )
            });
        if pre_template_format || (3..MANUAL_REFERENCE_VERSION).contains(&document.format_version) {
            for flow in &mut document.flows {
                if flow.utility_material_pair.is_some() || flow.confirmed_energy_reference.is_some()
                {
                    return Err("Manual reference confirmations and utility material pairs require format 6.".into());
                }
                flow.confirm_material_energy(&document.energy_reference);
            }
            document.format_version = MANUAL_REFERENCE_VERSION;
        }
        if (MANUAL_REFERENCE_VERSION..DISPLAY_UNITS_VERSION).contains(&document.format_version) {
            if !document.display_units.is_default() {
                return Err(
                    "Display unit settings require a newer balance document format.".into(),
                );
            }
            document.format_version = DISPLAY_UNITS_VERSION;
        }
        if document.format_version == DISPLAY_UNITS_VERSION {
            document.format_version = STAGE_FORMAT_VERSION;
        }
        document.validate()?;
        Ok((document, source_version))
    }

    pub fn to_json(&self) -> Result<String, String> {
        self.validate()?;
        let text = serde_json::to_string_pretty(self).map_err(|error| error.to_string())?;
        if text.len() as u64 > MAX_FILE_BYTES {
            return Err("The balance document exceeds 8 MiB.".into());
        }
        Ok(text)
    }

    pub fn open(path: &Path) -> Result<Self, String> {
        Self::open_with_source_version(path).map(|(document, _)| document)
    }

    /// Opens a document and reports its on-disk format before migration.
    pub fn open_with_source_version(path: &Path) -> Result<(Self, u32), String> {
        let file = File::open(path).map_err(|error| error.to_string())?;
        let mut text = String::new();
        file.take(MAX_FILE_BYTES + 1)
            .read_to_string(&mut text)
            .map_err(|error| error.to_string())?;
        Self::from_json_with_source_version(&text)
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        write_atomically(path, self.to_json()?.as_bytes()).map_err(|error| error.to_string())
    }

    fn validate(&self) -> Result<(), String> {
        if self.document_type != "block_balance" || self.format_version != Self::FORMAT_VERSION {
            return Err("Unsupported balance document type or version.".into());
        }
        self.sankey_appearance.validate()?;
        self.display_units.validate()?;
        if !(1..=MAX_ID).contains(&self.next_id) {
            return Err("Invalid document identifier counter.".into());
        }
        if self
            .process_package
            .as_ref()
            .is_some_and(|package| package.kij.iter().flatten().any(|value| !value.is_finite()))
        {
            return Err("The interaction matrix contains a nonfinite value.".into());
        }
        let mut seen = BTreeSet::new();
        for block in &self.blocks {
            if block.id == 0 || block.id >= self.next_id || !seen.insert(block.id) {
                return Err("Invalid or duplicate block identifier.".into());
            }
            if !valid_position(block.position) {
                return Err(format!("Invalid position for block {}.", block.id));
            }
            if let Some(template) = &block.template {
                if block.role != Role::Process {
                    return Err(format!(
                        "An external boundary cannot have a template (#{})",
                        block.id
                    ));
                }
                template.validate()?;
            }
        }
        let blocks: BTreeMap<_, _> = self.blocks.iter().map(|block| (block.id, block)).collect();
        let mut occupied = BTreeSet::new();
        for flow in &self.flows {
            if flow.id == 0 || flow.id >= self.next_id || !seen.insert(flow.id) {
                return Err("Invalid or duplicate flow identifier.".into());
            }
            let (Some(source), Some(target)) = (blocks.get(&flow.from), blocks.get(&flow.to))
            else {
                return Err(format!("Invalid connection for flow {}.", flow.id));
            };
            if flow.from == flow.to || !valid_roles(source.role, target.role) {
                return Err(format!("Invalid connection for flow {}.", flow.id));
            }
            for (block, port, direction) in [
                (source, flow.from_port, Direction::Outlet),
                (target, flow.to_port, Direction::Inlet),
            ] {
                if !valid_port(block, port, direction, flow.spec.medium())
                    || port.is_some_and(|port| !occupied.insert((block.id, port)))
                {
                    return Err(format!("Invalid or occupied port for flow {}.", flow.id));
                }
            }
            flow.spec.validate()?;
            if flow.spec.medium() == FlowMedium::Material && !flow.energy_kind.is_unspecified() {
                return Err(format!(
                    "A material flow cannot set an energy duty type (#{})",
                    flow.id
                ));
            }
            if let Some(state) = &flow.state
                && (!matches!(flow.spec, FlowSpec::Material { .. }) || !state.is_finite())
            {
                return Err(format!("Invalid property inputs for flow {}.", flow.id));
            }
            if let Some(utility) = &flow.utility
                && (!matches!(flow.spec, FlowSpec::Energy { .. })
                    || !utility.spec.has_finite_inputs()
                    || utility
                        .mass_rate_kg_s
                        .is_some_and(|rate| !rate.is_finite() || rate < 0.0))
            {
                return Err(format!("Invalid utility inputs for flow {}.", flow.id));
            }
        }
        if !self.stages.is_empty() {
            let graph = StageGraph::new(self);
            let mut members = BTreeSet::new();
            for stage in &self.stages {
                if stage.id == 0 || stage.id >= self.next_id || !seen.insert(stage.id) {
                    return Err("Invalid or duplicate stage identifier.".into());
                }
                if stage.name.trim().is_empty() {
                    return Err("Enter a stage name.".into());
                }
                graph.validate_members(&stage.members)?;
                if !stage.members.iter().all(|id| members.insert(id)) {
                    return Err("A block can belong to only one stage.".into());
                }
            }
        }
        Ok(())
    }

    pub fn example() -> Self {
        let mut doc = Self {
            energy_enabled: true,
            energy_reference: "Demonstration reference".into(),
            ..Self::default()
        };
        let mut block = |role, name: &str, x, y| {
            doc.add_block(role, name.into(), [x, y])
                .expect("example block")
        };
        let feed = block(Role::Source, "Feed", 35.0, 100.0);
        let utility = block(Role::Source, "Utility", 35.0, 240.0);
        let preheat = block(Role::Process, "Preheat", 255.0, 110.0);
        let split = block(Role::Process, "Product split", 475.0, 100.0);
        let loss = block(Role::Sink, "Heat loss", 475.0, 240.0);
        let product = block(Role::Sink, "Product", 695.0, 45.0);
        let waste = block(Role::Sink, "Waste", 695.0, 175.0);
        let mut flow = |from, to, name: &str, spec| {
            doc.add_flow(from, to, name.into(), spec)
                .expect("example flow");
        };
        flow(
            feed,
            preheat,
            "Feed",
            FlowSpec::Material {
                mass: Some(MassSpec::Fixed(1000.0 / 3600.0)),
                energy: Some(EnergySpec::SpecificEnthalpy(360_000.0)),
            },
        );
        flow(
            utility,
            preheat,
            "Utility heat",
            FlowSpec::Energy {
                energy: Some(EnergySpec::Fixed(15_000.0)),
            },
        );
        flow(
            preheat,
            loss,
            "Heat loss",
            FlowSpec::Energy {
                energy: Some(EnergySpec::Fixed(2500.0)),
            },
        );
        flow(
            preheat,
            split,
            "Heated feed",
            FlowSpec::Material {
                mass: Some(MassSpec::Remainder),
                energy: Some(EnergySpec::Remainder),
            },
        );
        flow(
            split,
            waste,
            "Waste",
            FlowSpec::Material {
                mass: Some(MassSpec::Share(0.05)),
                energy: Some(EnergySpec::SpecificEnthalpy(360_000.0)),
            },
        );
        flow(
            split,
            product,
            "Product",
            FlowSpec::Material {
                mass: Some(MassSpec::Remainder),
                energy: Some(EnergySpec::Remainder),
            },
        );
        for flow in &mut doc.flows {
            if flow.duty_kind().is_some() {
                flow.energy_kind = EnergyKind::Heat;
            }
        }
        doc
    }
}

fn valid_roles(source: Role, target: Role) -> bool {
    matches!(
        (source, target),
        (Role::Source | Role::Process, Role::Process) | (Role::Process, Role::Sink)
    )
}

fn valid_port(
    block: &Block,
    index: Option<usize>,
    direction: Direction,
    medium: FlowMedium,
) -> bool {
    match (&block.template, index) {
        (None, None) => true,
        (Some(template), Some(index)) => template.ports.get(index).is_some_and(|port| {
            port.direction == direction && port.specification.medium() == medium
        }),
        _ => false,
    }
}

fn valid_position(position: [f32; 2]) -> bool {
    position
        .into_iter()
        .all(|coordinate| (0.0..=50_000.0).contains(&coordinate))
}

fn validate_spec(spec: &FlowSpec) -> Result<(), String> {
    let (mass_ok, energy_ok) = match *spec {
        FlowSpec::Material { mass, energy } => {
            let mass_ok = match mass {
                Some(MassSpec::Fixed(value)) => value.is_finite() && value >= 0.0,
                Some(MassSpec::Share(value)) => (0.0..=1.0).contains(&value),
                _ => true,
            };
            let energy_ok = match energy {
                Some(EnergySpec::Fixed(value) | EnergySpec::SpecificEnthalpy(value)) => {
                    value.is_finite()
                }
                Some(EnergySpec::InletShare(value)) => (0.0..=1.0).contains(&value),
                Some(EnergySpec::FromUtility) => false,
                _ => true,
            };
            (mass_ok, energy_ok)
        }
        FlowSpec::Energy { energy } => (
            true,
            match energy {
                Some(EnergySpec::Fixed(value)) => value.is_finite() && value >= 0.0,
                Some(EnergySpec::InletShare(value)) => (0.0..=1.0).contains(&value),
                Some(
                    EnergySpec::SpecificEnthalpy(_)
                    | EnergySpec::FromState
                    | EnergySpec::FollowMassSplit,
                ) => false,
                _ => true,
            },
        ),
    };
    if mass_ok && energy_ok {
        Ok(())
    } else {
        Err("Invalid flow specification.".into())
    }
}

pub fn write_atomically(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    let dir = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(dir)?;
    temporary.write_all(contents)?;
    temporary.as_file().sync_all()?;
    temporary.persist(path).map_err(|error| error.error)?;
    Ok(())
}
