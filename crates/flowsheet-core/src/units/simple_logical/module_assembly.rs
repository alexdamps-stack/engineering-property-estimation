//! Composable steady-state User units. The first graph contract preserves one
//! process stream and couples a heat-transfer law with a material/energy
//! balance and a TP property calculation.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::PortDirection;

mod program;
mod solve;

pub const MODULE_INTERFACE_VERSION: u16 = 1;
pub const MAX_MODULES: usize = 32;
pub const MAX_MODULE_LINKS: usize = 64;
pub const MAX_MODULE_DEFINITIONS: usize = 32;
pub const MAX_MODULE_SOURCE_BYTES: usize = super::EquationModelSpec::MAX_SOURCE_BYTES;
const MAX_NAME_BYTES: usize = 96;

/// Semantic graph data with assembly-local IDs. UI layout is stored separately.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ModuleAssemblySpec {
    pub modules: Vec<ModuleInstance>,
    pub links: Vec<ModuleLink>,
    pub definitions: Vec<ModuleDefinition>,
    /// Instance parameters selected for editing from the enclosing User unit.
    pub exposed_parameters: Vec<ModuleParameterRef>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModuleInstance {
    pub id: u32,
    pub name: String,
    pub kind: ModuleKind,
    #[serde(default)]
    pub parameter_overrides: BTreeMap<String, f64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModuleDefinition {
    pub id: u32,
    pub name: String,
    pub interface_version: u16,
    pub implementation: ModuleImplementation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ModuleImplementation {
    /// A native arithmetic equation of the form `Q = expression`.
    Equation { source: String },
    /// Ordered `let name = expression` bindings followed by zero or more
    /// `if left < right => expression` branches and a final `else => expression`.
    /// The first matching branch evaluates its duty expression in W or
    /// reports a domain failure with `error message`.
    Routine { source: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ModuleKind {
    ProcessInlet,
    ProcessOutlet,
    HeatTransferLaw,
    MaterialEnergyBalance,
    OutletProperties,
    Authored { definition: u32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModulePort {
    Feed,
    Outlet,
    TIn,
    TOut,
    POut,
    Duty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModuleQuantity {
    Material,
    Temperature,
    Pressure,
    Power,
    ThermalConductance,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModuleMedium {
    Material,
    Energy,
    Scalar,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModuleEndpoint {
    pub module: u32,
    pub port: ModulePort,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModuleLink {
    pub from: ModuleEndpoint,
    pub to: ModuleEndpoint,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModuleParameterRef {
    pub module: u32,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModulePortSpec {
    pub port: ModulePort,
    pub direction: PortDirection,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModuleParameterSpec {
    pub name: &'static str,
    pub quantity: ModuleQuantity,
    pub default: f64,
    pub min: f64,
    pub max: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleDiagnostic {
    pub target: Option<ModuleTarget>,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModuleTarget {
    pub module: u32,
    pub field: ModuleField,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModuleField {
    Module,
    Port(ModulePort),
    Parameter(&'static str),
    SourceLine(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceDiagnostic {
    pub line: Option<usize>,
    /// UTF-8 byte range of the failing expression in the whole source.
    pub expression: Option<Range<usize>>,
    pub message: String,
}

impl fmt::Display for SourceDiagnostic {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(&self.message)
    }
}

impl From<&str> for SourceDiagnostic {
    fn from(message: &str) -> Self {
        Self {
            line: None,
            expression: None,
            message: message.into(),
        }
    }
}

impl SourceDiagnostic {
    fn at(line: usize, message: impl fmt::Display) -> Self {
        Self {
            line: Some(line),
            expression: None,
            message: format!("Line {line}: {message}"),
        }
    }
}

impl fmt::Display for ModuleDiagnostic {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(target) = self.target {
            write!(out, "Module {}", target.module)?;
            if let ModuleField::Port(port) = target.field {
                write!(out, " port {}", port.label())?;
            }
            write!(out, ": ")?;
        }
        out.write_str(&self.message)
    }
}

impl std::error::Error for ModuleDiagnostic {}

impl ModuleDiagnostic {
    fn graph(message: impl Into<String>) -> Self {
        Self {
            target: None,
            message: message.into(),
        }
    }

    fn endpoint(endpoint: ModuleEndpoint, message: impl Into<String>) -> Self {
        Self {
            target: Some(ModuleTarget {
                module: endpoint.module,
                field: ModuleField::Port(endpoint.port),
            }),
            message: message.into(),
        }
    }

    fn instance(instance: &ModuleInstance, message: impl fmt::Display) -> Self {
        Self::field(instance, ModuleField::Module, message)
    }

    fn field(instance: &ModuleInstance, field: ModuleField, message: impl fmt::Display) -> Self {
        Self {
            target: Some(ModuleTarget {
                module: instance.id,
                field,
            }),
            message: format!("{}: {message}", instance.name),
        }
    }
}

impl ModulePort {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Feed => "feed",
            Self::Outlet => "outlet",
            Self::TIn => "T_in",
            Self::TOut => "T_out",
            Self::POut => "p_out",
            Self::Duty => "Q",
        }
    }

    pub const fn quantity(self) -> ModuleQuantity {
        match self {
            Self::Feed | Self::Outlet => ModuleQuantity::Material,
            Self::TIn | Self::TOut => ModuleQuantity::Temperature,
            Self::POut => ModuleQuantity::Pressure,
            Self::Duty => ModuleQuantity::Power,
        }
    }

    pub const fn medium(self) -> ModuleMedium {
        match self {
            Self::Feed | Self::Outlet => ModuleMedium::Material,
            Self::Duty => ModuleMedium::Energy,
            Self::TIn | Self::TOut | Self::POut => ModuleMedium::Scalar,
        }
    }
}

impl ModuleQuantity {
    pub const fn unit(self) -> &'static str {
        match self {
            Self::Material => "",
            Self::Temperature => "K",
            Self::Pressure => "Pa",
            Self::Power => "W",
            Self::ThermalConductance => "W/K",
        }
    }
}

impl ModulePortSpec {
    const fn input(port: ModulePort) -> Self {
        Self {
            port,
            direction: PortDirection::Inlet,
        }
    }

    const fn output(port: ModulePort) -> Self {
        Self {
            port,
            direction: PortDirection::Outlet,
        }
    }
}

impl ModuleKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::ProcessInlet => "Process inlet",
            Self::ProcessOutlet => "Process outlet",
            Self::HeatTransferLaw => "Heat-transfer law",
            Self::MaterialEnergyBalance => "Material/energy balance",
            Self::OutletProperties => "Outlet properties",
            Self::Authored { .. } => "Authored heat-transfer law",
        }
    }

    pub const fn ports(self) -> &'static [ModulePortSpec] {
        use ModulePort::*;
        use ModulePortSpec as P;
        const PROCESS_INLET: &[P] = &[P::output(Feed), P::output(TIn)];
        const PROCESS_OUTLET: &[P] = &[P::input(Outlet)];
        const LAW: &[P] = &[
            P::input(TIn),
            P::input(TOut),
            P::input(POut),
            P::output(Duty),
        ];
        const BALANCE: &[P] = &[P::input(Feed), P::input(Outlet), P::input(Duty)];
        const PROPERTIES: &[P] = &[
            P::input(Feed),
            P::output(Outlet),
            P::output(TOut),
            P::output(POut),
        ];
        match self {
            Self::ProcessInlet => PROCESS_INLET,
            Self::ProcessOutlet => PROCESS_OUTLET,
            Self::HeatTransferLaw | Self::Authored { .. } => LAW,
            Self::MaterialEnergyBalance => BALANCE,
            Self::OutletProperties => PROPERTIES,
        }
    }

    /// Parameter definitions for this interface. User-authored laws inherit
    /// the same parameters as the native heat-transfer law.
    pub const fn parameters(self) -> &'static [ModuleParameterSpec] {
        match self {
            Self::HeatTransferLaw | Self::Authored { .. } => &[
                ModuleParameterSpec {
                    name: "UA",
                    quantity: ModuleQuantity::ThermalConductance,
                    default: 100.0,
                    min: 0.0,
                    max: 1e12,
                },
                ModuleParameterSpec {
                    name: "T_utility",
                    quantity: ModuleQuantity::Temperature,
                    default: 450.0,
                    min: 1.0,
                    max: 1e4,
                },
            ],
            Self::OutletProperties => &[ModuleParameterSpec {
                name: "dp",
                quantity: ModuleQuantity::Pressure,
                default: 0.0,
                min: 0.0,
                max: 1e10,
            }],
            _ => &[],
        }
    }

    fn role(self) -> Self {
        match self {
            Self::Authored { .. } => Self::HeatTransferLaw,
            kind => kind,
        }
    }
}

impl ModuleInstance {
    pub fn new(id: u32, kind: ModuleKind) -> Self {
        Self {
            id,
            name: kind.label().into(),
            kind,
            parameter_overrides: BTreeMap::new(),
        }
    }

    /// Effective SI value for a declared parameter.
    pub fn parameter(&self, name: &str) -> Option<f64> {
        let spec = self
            .kind
            .parameters()
            .iter()
            .find(|spec| spec.name == name)?;
        Some(
            self.parameter_overrides
                .get(name)
                .copied()
                .unwrap_or(spec.default),
        )
    }
}

impl ModuleImplementation {
    pub fn source(&self) -> &str {
        match self {
            Self::Equation { source } | Self::Routine { source } => source,
        }
    }
}

impl ModuleDefinition {
    /// Check the version and compile the definition against its native
    /// interface, independent of placement, links and instance values.
    pub fn validate(&self) -> Result<(), String> {
        self.validate_source().map_err(|error| error.to_string())
    }

    pub fn validate_source(&self) -> Result<(), SourceDiagnostic> {
        program::CompiledLaw::compile(Some(self)).map(|_| ())
    }
}

impl ModuleAssemblySpec {
    /// Canonical one-stream heater with a linear mean-temperature law.
    pub fn heater_starter() -> Self {
        use ModuleKind::*;
        use ModulePort::*;
        let modules = [
            ProcessInlet,
            HeatTransferLaw,
            MaterialEnergyBalance,
            OutletProperties,
            ProcessOutlet,
        ]
        .into_iter()
        .zip(1..)
        .map(|(kind, id)| ModuleInstance::new(id, kind))
        .collect();
        let links = [
            (1, 3, Feed),
            (1, 4, Feed),
            (1, 2, TIn),
            (4, 3, Outlet),
            (4, 5, Outlet),
            (4, 2, TOut),
            (4, 2, POut),
            (2, 3, Duty),
        ]
        .into_iter()
        .map(|(from, to, port)| ModuleLink {
            from: ModuleEndpoint { module: from, port },
            to: ModuleEndpoint { module: to, port },
        })
        .collect();
        let exposed_parameters = [(2, "UA"), (2, "T_utility"), (4, "dp")]
            .into_iter()
            .map(|(module, name)| ModuleParameterRef {
                module,
                name: name.into(),
            })
            .collect();
        Self {
            modules,
            links,
            exposed_parameters,
            ..Self::default()
        }
    }

    /// Validate bounded records and identity references on save/load. Drafts
    /// may have incomplete topology, out-of-bounds finite parameters or code
    /// that still needs editing.
    pub fn check_storage(&self) -> Result<(), String> {
        self.storage_diagnostic().map_err(|error| error.to_string())
    }

    fn storage_diagnostic(&self) -> Result<(), ModuleDiagnostic> {
        use ModuleDiagnostic as D;
        if self.modules.len() > MAX_MODULES
            || self.links.len() > MAX_MODULE_LINKS
            || self.definitions.len() > MAX_MODULE_DEFINITIONS
            || self.exposed_parameters.len() > 2 * MAX_MODULES
        {
            return Err(D::graph(format!(
                "assembly exceeds its limits ({MAX_MODULES} modules, {MAX_MODULE_LINKS} links, {} exposed parameters, {MAX_MODULE_DEFINITIONS} definitions)",
                2 * MAX_MODULES
            )));
        }
        let mut definitions = BTreeSet::new();
        for definition in &self.definitions {
            if definition.id == 0 || !definitions.insert(definition.id) {
                return Err(D::graph(format!(
                    "invalid or duplicate definition ID {}",
                    definition.id
                )));
            }
            if !valid_name(&definition.name)
                || definition.implementation.source().len() > MAX_MODULE_SOURCE_BYTES
            {
                return Err(D::graph(format!(
                    "definition {} needs a name of at most {MAX_NAME_BYTES} bytes and source of at most {MAX_MODULE_SOURCE_BYTES} bytes",
                    definition.id
                )));
            }
        }
        let mut modules = BTreeSet::new();
        for module in &self.modules {
            if module.id == 0 || !modules.insert(module.id) {
                return Err(D::instance(
                    module,
                    "module IDs must be positive and unique",
                ));
            }
            if !valid_name(&module.name) {
                return Err(D::instance(
                    module,
                    format!("provide a name of at most {MAX_NAME_BYTES} bytes"),
                ));
            }
            if let ModuleKind::Authored { definition } = module.kind
                && !definitions.contains(&definition)
            {
                return Err(D::instance(
                    module,
                    format!("definition {definition} does not exist"),
                ));
            }
            if module.parameter_overrides.len() > 2
                || module
                    .parameter_overrides
                    .iter()
                    .any(|(name, value)| !valid_name(name) || !value.is_finite())
            {
                return Err(D::instance(
                    module,
                    "expected at most two finite parameter overrides with valid names",
                ));
            }
        }
        for link in &self.links {
            self.port(link.from)?;
            self.port(link.to)?;
        }
        let mut exposed = BTreeSet::new();
        for parameter in &self.exposed_parameters {
            let module = self.instance(parameter.module)?;
            if module.parameter(&parameter.name).is_none() {
                return Err(D::instance(
                    module,
                    format!("unknown exposed parameter {}", parameter.name),
                ));
            }
            if !exposed.insert(parameter) {
                return Err(D::instance(
                    module,
                    format!("duplicate exposed parameter {}", parameter.name),
                ));
            }
        }
        Ok(())
    }

    fn instance(&self, id: u32) -> Result<&ModuleInstance, ModuleDiagnostic> {
        self.modules
            .iter()
            .find(|module| module.id == id)
            .ok_or_else(|| ModuleDiagnostic {
                target: Some(ModuleTarget {
                    module: id,
                    field: ModuleField::Module,
                }),
                message: "module does not exist".into(),
            })
    }

    fn port(&self, endpoint: ModuleEndpoint) -> Result<ModulePortSpec, ModuleDiagnostic> {
        let module = self.instance(endpoint.module)?;
        module
            .kind
            .ports()
            .iter()
            .copied()
            .find(|spec| spec.port == endpoint.port)
            .ok_or_else(|| {
                ModuleDiagnostic::endpoint(endpoint, format!("{} has no such port", module.name))
            })
    }

    /// Validate a proposed additional connection before editing the graph.
    pub fn check_link(&self, link: ModuleLink) -> Result<(), ModuleDiagnostic> {
        self.check_connection(link)?;
        if self.links.iter().any(|other| other.to == link.to) {
            return Err(ModuleDiagnostic::endpoint(
                link.to,
                "input already has a source",
            ));
        }
        Ok(())
    }

    fn check_connection(&self, link: ModuleLink) -> Result<(), ModuleDiagnostic> {
        use ModuleDiagnostic as D;
        let from = self.port(link.from)?;
        let to = self.port(link.to)?;
        if from.direction != PortDirection::Outlet || to.direction != PortDirection::Inlet {
            return Err(D::endpoint(link.to, "connect an output to an input"));
        }
        if from.port.medium() != to.port.medium() || from.port.quantity() != to.port.quantity() {
            return Err(D::endpoint(
                link.to,
                format!(
                    "source module {} port {} carries {:?}, expected {:?}",
                    link.from.module,
                    from.port.label(),
                    from.port.quantity(),
                    to.port.quantity()
                ),
            ));
        }
        // Feed and outlet streams belong to distinct sides of the balance.
        // Wiring the outlet into the feed port would make the TP trial
        // evaluate its own output instead of the external feed composition.
        if to.port.medium() == ModuleMedium::Material && from.port != to.port {
            return Err(D::endpoint(
                link.to,
                format!("connect a {} stream here", to.port.label()),
            ));
        }
        Ok(())
    }

    pub fn diagnostic(&self) -> Option<ModuleDiagnostic> {
        solve::Assembly::compile(self).err()
    }

    /// Check degrees of freedom, parameters, links and active authored code
    /// before running the assembly.
    pub fn validate(&self) -> Result<(), String> {
        self.diagnostic()
            .map_or(Ok(()), |error| Err(error.to_string()))
    }
}

fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && name.len() <= MAX_NAME_BYTES && !name.chars().any(char::is_control)
}
