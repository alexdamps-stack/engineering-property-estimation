//! Simple and logical group: component splitter (#172), multiplier /
//! duplicator (#173), selector (#174), Virtual Stream, stream cutter (#175), tank (#178),
//! adjust (#212), set (#213), spreadsheet / calculator (#214), balance
//! (#215), recycle block (#216), control blocks (#217) and native User unit
//! modes (#218).
//!
//! Owned by the simple/logical work package (`docs/a17-architecture.md`).
//! Logical blocks (adjust, set, spreadsheet, control) have no material
//! ports; the variable links they need are part of this group's design.

mod adjust;
mod arithmetic;
pub use arithmetic::MAX_NESTING as MAX_EXPRESSION_NESTING;
mod balance;
mod balance_solve;
mod component_splitter;
mod equation_model;
pub mod module_assembly;
mod set;
mod spreadsheet;
mod stream_cutter;
mod tank;
mod user_unit;
mod virtual_stream;

pub use adjust::{AdjustResult, AdjustSpec};
pub(crate) use balance::audit;
pub use balance::{AuditDirection, AuditReference, AuditSource, BalanceSpec};
pub use balance_solve::{BalanceSolveResult, BalanceSolveSpec};
pub use component_splitter::ComponentSplitterSpec;
pub use equation_model::EquationModelSpec;
pub use module_assembly::ModuleAssemblySpec;
pub(crate) use set::LinkPlan;
pub use set::{SetQuantity, SetSource, SetSpec, SetStreamProperty, SetTarget, SetTargetField};
pub use spreadsheet::*;
pub(crate) use stream_cutter::audit_closure as audit_cutter_closure;
pub(crate) use stream_cutter::calculate as calculate_stream_cutter;
pub use stream_cutter::check_contract as check_package_compatibility;
pub use stream_cutter::{
    CutterDestination, PackageAssignments, PackageId, PackageLibrary, PackageScope,
    PackageTransition, StreamCutterSpec,
};
pub(crate) use stream_cutter::{PackageRegions, check_mass_closure as check_cutter_mass_closure};
pub use tank::{
    TankCylinderDimensions, TankGeometry, TankSizing, TankSizingSpec, TankSizingValues, TankSpec,
};
pub use user_unit::{CalculatorSpec, CustomThermal, CustomUnitSpec, UserUnitSpec};
pub use virtual_stream::{MAX_VIRTUAL_STREAM_PORTS, VirtualStreamSpec};

use super::{CalcContext, DRAWN_ONLY, GroupSpec, UnitInputs, UnitOutput, kind_info, numbered};
use crate::engine::{MaterialExchange, MaterialStream, empty};
use crate::unit::{
    CalculationStatus, KindInfo, PaletteCategory, PortSpec, Sign, SpecIssue, SpecProblem, UnitKind,
    check_optional,
};

const SINGLE: [PortSpec; 2] = [PortSpec::inlet("in"), PortSpec::outlet("out")];

/// Metadata of a simple/logical kind.
pub(crate) fn info(kind: UnitKind) -> KindInfo {
    use PaletteCategory::{
        Extensibility as X, Logical as L, MixingSplitting as M, Separators as S,
    };
    const SPLIT: [PortSpec; 3] = [
        PortSpec::inlet("in"),
        PortSpec::outlet("overhead"),
        PortSpec::outlet("bottoms"),
    ];
    const DUTY: [PortSpec; 1] = [PortSpec::energy_inlet("duty")];
    // Selector inlets are variable ports (see `SelectorSpec`).
    const SELECTED: [PortSpec; 1] = [PortSpec::outlet("out")];
    match kind {
        UnitKind::ComponentSplitter => kind_info("Component splitter", "X", M, &SPLIT, &DUTY, 172),
        UnitKind::Multiplier => kind_info("Stream multiplier", "MULT", M, &SINGLE, &[], 173),
        UnitKind::Selector => kind_info("Stream selector", "SEL", M, &SELECTED, &[], 174),
        UnitKind::VirtualStream => KindInfo {
            label: "Virtual Stream",
            tag_series: "VS",
            category: M,
            ports: &[],
            energy_ports: &[],
            issue: None,
        },
        UnitKind::StreamCutter => kind_info("Stream cutter", "CUT", M, &SINGLE, &[], 175),
        UnitKind::Tank => kind_info("Tank", "TK", S, &SINGLE, &DUTY, 178),
        UnitKind::Adjust => kind_info("Adjust", "ADJ", L, &[], &[], 212),
        UnitKind::Set => kind_info("Set", "SET", L, &[], &[], 213),
        UnitKind::Spreadsheet => kind_info("Spreadsheet", "SPRDSHT", L, &[], &[], 214),
        UnitKind::Balance => kind_info("Balance", "BAL", L, &[], &[], 215),
        UnitKind::RecycleBlock => kind_info("Recycle", "RCY", L, &SINGLE, &[], 216),
        UnitKind::ControlBlock => kind_info("Control block", "CTL", L, &[], &[], 217),
        UnitKind::UserUnit => kind_info("User unit", "UOP", X, &SINGLE, &DUTY, 218),
        _ => unreachable!("{kind:?} is not a simple/logical kind"),
    }
}

/// Calculation status of a simple/logical kind.
pub(crate) fn status(kind: UnitKind) -> CalculationStatus {
    match kind {
        UnitKind::ComponentSplitter
        | UnitKind::Multiplier
        | UnitKind::Selector
        | UnitKind::Spreadsheet
        | UnitKind::VirtualStream
        | UnitKind::Adjust
        | UnitKind::StreamCutter
        | UnitKind::Set
        | UnitKind::Tank
        | UnitKind::Balance
        | UnitKind::UserUnit
        | UnitKind::RecycleBlock => CalculationStatus::Calculated,
        _ => DRAWN_ONLY,
    }
}

/// Specifications of the simple/logical kinds.
#[derive(Debug, Clone, PartialEq)]
pub enum SimpleLogicalSpec {
    /// Component splitter (#172).
    ComponentSplitter(ComponentSplitterSpec),
    /// Stream multiplier / duplicator (#173).
    Multiplier(MultiplierSpec),
    /// Stream selector (#174).
    Selector(SelectorSpec),
    /// Source selection and independently scaled material copies.
    VirtualStream(VirtualStreamSpec),
    /// Stream cutter (#175).
    StreamCutter(StreamCutterSpec),
    /// Tank (#178).
    Tank(TankSpec),
    /// Adjust (#212).
    Adjust(AdjustSpec),
    /// Set (#213).
    Set(SetSpec),
    /// Spreadsheet / calculator (#214).
    Spreadsheet(SpreadsheetSpec),
    /// Balance (#215).
    Balance(BalanceSpec),
    /// Recycle block (#216).
    RecycleBlock(RecycleBlockSpec),
    /// Control block (#217).
    ControlBlock(ControlBlockSpec),
    /// Custom Unit, Equation Model, Module Assembly or Calculator.
    UserUnit(UserUnitSpec),
}

/// Stream multiplier / duplicator specification (#173).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MultiplierSpec {
    /// A finite nonnegative factor applied to total molar flow. Material
    /// added or removed is accounted for at the inlet state.
    pub factor: Option<f64>,
}

/// Largest number of selector inlets.
pub const MAX_SELECTOR_INLETS: u16 = 12;

/// Stream selector specification (#174). Inlet `k` is the variable port
/// `in k`.
#[derive(Debug, Clone, PartialEq)]
pub struct SelectorSpec {
    /// Number of inlets, 2 to [`MAX_SELECTOR_INLETS`].
    pub inlets: u16,
    /// One-based index of the inlet to forward, including when its flow is zero.
    pub selected_inlet: Option<u16>,
}

impl Default for SelectorSpec {
    fn default() -> Self {
        Self {
            inlets: 2,
            selected_inlet: None,
        }
    }
}

/// Recycle block specification (#216). Placement on a loop selects its
/// outlet as a tear for the network solver, using the default start and limits.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RecycleBlockSpec {}

/// Control block specification (#217).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ControlBlockSpec {}

/// Default specification of a simple/logical kind.
pub(crate) fn default_spec(kind: UnitKind) -> SimpleLogicalSpec {
    use SimpleLogicalSpec as S;
    match kind {
        UnitKind::ComponentSplitter => S::ComponentSplitter(Default::default()),
        UnitKind::Multiplier => S::Multiplier(Default::default()),
        UnitKind::Selector => S::Selector(Default::default()),
        UnitKind::VirtualStream => S::VirtualStream(Default::default()),
        UnitKind::StreamCutter => S::StreamCutter(Default::default()),
        UnitKind::Tank => S::Tank(Default::default()),
        UnitKind::Adjust => S::Adjust(Default::default()),
        UnitKind::Set => S::Set(Default::default()),
        UnitKind::Spreadsheet => S::Spreadsheet(Default::default()),
        UnitKind::Balance => S::Balance(Default::default()),
        UnitKind::RecycleBlock => S::RecycleBlock(Default::default()),
        UnitKind::ControlBlock => S::ControlBlock(Default::default()),
        UnitKind::UserUnit => S::UserUnit(Default::default()),
        _ => unreachable!("{kind:?} has no SimpleLogicalSpec"),
    }
}

impl GroupSpec for SimpleLogicalSpec {
    fn kind(&self) -> UnitKind {
        use SimpleLogicalSpec as S;
        match self {
            S::ComponentSplitter(_) => UnitKind::ComponentSplitter,
            S::Multiplier(_) => UnitKind::Multiplier,
            S::Selector(_) => UnitKind::Selector,
            S::VirtualStream(_) => UnitKind::VirtualStream,
            S::StreamCutter(_) => UnitKind::StreamCutter,
            S::Tank(_) => UnitKind::Tank,
            S::Adjust(_) => UnitKind::Adjust,
            S::Set(_) => UnitKind::Set,
            S::Spreadsheet(_) => UnitKind::Spreadsheet,
            S::Balance(_) => UnitKind::Balance,
            S::RecycleBlock(_) => UnitKind::RecycleBlock,
            S::ControlBlock(_) => UnitKind::ControlBlock,
            S::UserUnit(_) => UnitKind::UserUnit,
        }
    }

    fn issues(&self) -> Vec<SpecIssue> {
        match self {
            SimpleLogicalSpec::ComponentSplitter(s) => s.issues(),
            SimpleLogicalSpec::Multiplier(s) => {
                let mut issues = Vec::new();
                check_optional(&mut issues, "flow factor", s.factor, Sign::NonNegative);
                issues
            }
            SimpleLogicalSpec::Selector(s) => {
                let mut issues = Vec::new();
                if !(2..=MAX_SELECTOR_INLETS).contains(&s.inlets) {
                    issues.push(SpecIssue {
                        field: "inlets",
                        problem: SpecProblem::CountOutOfRange,
                    });
                }
                match s.selected_inlet {
                    None => issues.push(SpecIssue {
                        field: "selected inlet",
                        problem: SpecProblem::Missing,
                    }),
                    Some(n) if !(1..=s.inlets).contains(&n) => issues.push(SpecIssue {
                        field: "selected inlet",
                        problem: SpecProblem::CountOutOfRange,
                    }),
                    Some(_) => {}
                }
                issues
            }
            SimpleLogicalSpec::Tank(s) => s.issues(),
            SimpleLogicalSpec::StreamCutter(s) if s.destination.is_none() => vec![SpecIssue {
                field: "destination package",
                problem: SpecProblem::Missing,
            }],
            SimpleLogicalSpec::VirtualStream(s) => s.issues(),
            SimpleLogicalSpec::Adjust(s) => s.issues(),
            SimpleLogicalSpec::Set(s) => s.issues(),
            SimpleLogicalSpec::UserUnit(s) => s.issues(),
            SimpleLogicalSpec::Balance(BalanceSpec::Audit { references })
                if references.is_empty() =>
            {
                vec![SpecIssue {
                    field: "balance references",
                    problem: SpecProblem::Missing,
                }]
            }
            SimpleLogicalSpec::Balance(BalanceSpec::SolveTotalMolarFlow(s)) => s.issues(),
            _ => Vec::new(),
        }
    }

    fn variable_ports(&self) -> Vec<PortSpec> {
        match self {
            SimpleLogicalSpec::Selector(s) => numbered(PortSpec::inlet("in"), s.inlets).collect(),
            SimpleLogicalSpec::VirtualStream(s) => s.ports(),
            SimpleLogicalSpec::Balance(BalanceSpec::Legacy) => SINGLE.to_vec(),
            _ => Vec::new(),
        }
    }
}

/// Calculates a simple/logical unit.
pub(crate) fn calculate(
    kind: UnitKind,
    spec: &SimpleLogicalSpec,
    inputs: &UnitInputs,
    ctx: &CalcContext,
    cancelled: &mut dyn FnMut() -> bool,
) -> Result<UnitOutput, crate::engine::UnitCalculationError> {
    if let SimpleLogicalSpec::UserUnit(UserUnitSpec::ModuleAssembly(assembly)) = spec {
        return assembly
            .calculate(&inputs.material[0], ctx, cancelled)
            .map_err(Into::into);
    }
    match spec {
        SimpleLogicalSpec::ComponentSplitter(s) => {
            component_splitter::calculate(s, &inputs.material[0], ctx)
        }
        SimpleLogicalSpec::Tank(s) => tank::calculate(s, &inputs.material[0], ctx),
        SimpleLogicalSpec::UserUnit(UserUnitSpec::Custom(s)) => {
            s.calculate(&inputs.material[0], ctx)
        }
        SimpleLogicalSpec::UserUnit(UserUnitSpec::EquationModel(s)) => {
            s.calculate(&inputs.material[0], ctx)
        }
        SimpleLogicalSpec::UserUnit(UserUnitSpec::Calculator(_)) => {
            Ok(UnitOutput::new(vec![], 0.0, vec![]))
        }
        SimpleLogicalSpec::StreamCutter(_) => {
            Err("stream cutter requires a package boundary".into())
        }
        SimpleLogicalSpec::VirtualStream(s) => s.calculate(inputs.material, ctx.component_count()),
        // Its dependency and specification write are handled by the engine.
        SimpleLogicalSpec::Set(_) => Ok(UnitOutput::new(vec![], 0.0, vec![])),
        // The report-only cell calculation runs once solved streams are available.
        SimpleLogicalSpec::Spreadsheet(_) => Ok(UnitOutput::new(vec![], 0.0, vec![])),
        SimpleLogicalSpec::Multiplier(s) => {
            let factor = s.factor.ok_or("missing flow factor")?;
            let inlet = &inputs.material[0];
            let flow = inlet.molar_flow_mol_s * factor;
            let outlet = if flow == 0.0 {
                empty()
            } else {
                MaterialStream {
                    particles: Vec::new(),
                    molar_flow_mol_s: flow,
                    state: inlet.state.clone(),
                }
            };
            let exchange = material_exchange([(inlet, factor - 1.0)], ctx.component_count());
            Ok(UnitOutput {
                material_exchange: Some(exchange),
                ..UnitOutput::new(vec![outlet], 0.0, vec![])
            })
        }
        SimpleLogicalSpec::Selector(s) => {
            let selected = s
                .selected_inlet
                .and_then(|n| n.checked_sub(1))
                .map(usize::from)
                .ok_or("select an inlet")?;
            let outlet = inputs
                .material
                .get(selected)
                .ok_or("selected inlet is out of range")?;
            let unselected = inputs
                .material
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != selected)
                .map(|(_, inlet)| (inlet, -1.0));
            let exchange = material_exchange(unselected, ctx.component_count());
            Ok(UnitOutput {
                material_exchange: Some(exchange),
                ..UnitOutput::new(vec![outlet.clone()], 0.0, vec![])
            })
        }
        SimpleLogicalSpec::RecycleBlock(_) => Ok(UnitOutput::new(
            vec![inputs.material[0].clone()],
            0.0,
            vec![],
        )),
        _ => Err(super::not_implemented(kind)),
    }
    .map_err(Into::into)
}

/// Accounts for each boundary stream at its own phase state.
fn material_exchange<'a>(
    streams: impl IntoIterator<Item = (&'a MaterialStream, f64)>,
    count: usize,
) -> MaterialExchange {
    let mut exchange = MaterialExchange {
        molar_flow_mol_s: 0.0,
        component_flows_mol_s: vec![0.0; count],
        enthalpy_flow_w: 0.0,
    };
    for (stream, scale) in streams {
        exchange.molar_flow_mol_s += scale * stream.molar_flow_mol_s;
        exchange.enthalpy_flow_w += scale * stream.enthalpy_flow_w();
        for (total, flow) in exchange
            .component_flows_mol_s
            .iter_mut()
            .zip(stream.component_flows_mol_s(count))
        {
            *total += scale * flow;
        }
    }
    exchange
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::UnitGroup;

    #[test]
    fn simple_logical_kinds_follow_the_scaffolding_contract() {
        super::super::testing::check_drawn_only_contract(UnitGroup::SimpleLogical);
    }

    #[test]
    fn selector_inlets_are_numbered() {
        let spec = SimpleLogicalSpec::Selector(SelectorSpec {
            inlets: 3,
            ..SelectorSpec::default()
        });
        let labels: Vec<_> = spec.variable_ports().iter().map(|p| p.label()).collect();
        assert_eq!(labels, ["in 1", "in 2", "in 3"]);
    }
}
