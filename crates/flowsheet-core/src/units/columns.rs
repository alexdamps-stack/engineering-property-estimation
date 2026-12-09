//! Columns group: shortcut distillation (#185), rigorous distillation
//! (#186), absorber / stripper (#187) and petroleum fractionator (#190),
//! with equilibrium-stage and packed / rate-based sections
//! (`docs/a17-implementation-brief.md`).
//!
//! Owned by the columns work package (`docs/a17-architecture.md`). Column
//! feeds and side draws are variable, numbered ports.

use super::{CalcContext, DRAWN_ONLY, GroupSpec, UnitInputs, UnitOutput, kind_info, numbered};
use crate::unit::{
    CalculationStatus, KindInfo, PaletteCategory, PortSpec, SpecIssue, SpecProblem, UnitKind,
};

mod absorber;
mod distillation;
mod distillation_sizing;
mod mesh;
mod petroleum;
mod petroleum_curves;
mod petroleum_sizing;
mod shortcut;
mod shortcut_sizing;
mod side_sections;

pub use absorber::{AbsorberResult, AbsorberSpec};
pub use distillation::{
    BottomSpecification, ColumnPressureDrop, ComponentTarget, DistillationColumnResult,
    DistillationColumnSpec, DistillationCondenser, LiquidSideDraw, TopSpecification, VaporSideDraw,
};
pub use distillation_sizing::{
    DistillationHeightBasis, DistillationShellEstimate, DistillationSizingResult,
    DistillationSizingSpec,
};
pub use petroleum::{
    DrawRate, FractionatorBottom, FractionatorTop, PetroleumFractionatorSpec, PumpAround,
    PumpAroundCooling, SideProduct, SideStripper, SideStripperBottom, WATER_DENSITY_60F_KG_M3,
};
pub use petroleum_curves::{
    CUT_POINT_TOLERANCE_K, CurveBasis, CutPoint, GapOverlap, GapProduct, ProductCurve,
};
pub use petroleum_sizing::{
    PetroleumPumpAroundDemand, PetroleumSideStripperDemand, PetroleumSizingBasis,
    PetroleumSizingDiagnostic, PetroleumSizingHeight, PetroleumSizingIssue, PetroleumSizingLoad,
    PetroleumSizingPhase, PetroleumSizingResult,
};
pub use shortcut::{ShortcutColumnResult, ShortcutColumnSpec, ShortcutCondenser, ShortcutReflux};
pub use shortcut_sizing::{ShortcutTraySizing, ShortcutTraySizingEstimate, ShortcutTraySizingSpec};
pub use side_sections::SideStripperProfile;

// Packed sections resolved to theoretical stages (#186, #187, #190).
pub mod packing;
// Packing library, mass-transfer and hydraulic correlations (#241).
pub mod packing_data;
// Rate-based packed absorber / stripper segments (#241).
mod rate_based;

/// Experimental single-pass sieve-tray hydraulic and film calculations.
pub mod sieve_tray;
pub use rate_based::RateBasedProfile;
// Equilibrium-stage (MESH) foundation for #186 and #187.
pub mod stages;

/// Maximum number of contacting stages in the equilibrium column solvers.
pub const MAX_COLUMN_STAGES: u16 = 24;
/// Maximum number of distillation stages excluding the condenser and reboiler.
pub const MAX_DISTILLATION_INTERNAL_STAGES: u16 = MAX_COLUMN_STAGES;

/// Ideal contacting stages, excluding any condenser and reboiler.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ColumnInternals {
    /// Number of ideal trays.
    Trays(u16),
    /// One packed bed spanning the contacting stages.
    Packed(packing::PackedSectionSpec),
}

impl ColumnInternals {
    fn resolve(self) -> Result<(usize, Option<packing::PackedStages>), String> {
        let (count, bed) = match self {
            Self::Trays(count) => (count, None),
            Self::Packed(spec) => {
                let packed = spec.resolve()?;
                if !packed.packed_height_m.is_finite() {
                    return Err("calculated packed height is not finite".into());
                }
                (packed.stages, Some(packed))
            }
        };
        if !(1..=MAX_COLUMN_STAGES).contains(&count) {
            return Err("contacting stage count is outside the supported range".into());
        }
        Ok((usize::from(count), bed))
    }

    fn issues(self) -> Vec<SpecIssue> {
        if let Self::Packed(packed) = self {
            let issues = packed.issues();
            if !issues.is_empty() {
                return issues;
            }
        }
        if self.resolve().is_err() {
            vec![SpecIssue {
                field: "internals",
                problem: SpecProblem::OutOfRange,
            }]
        } else {
            Vec::new()
        }
    }
}

/// Condenser duty leaves the column; reboiler duty enters it.
const CONDENSER_REBOILER: [PortSpec; 2] = [
    PortSpec::energy_outlet("condenser duty"),
    PortSpec::energy_inlet("reboiler duty"),
];

/// Metadata of a column kind.
pub(crate) fn info(kind: UnitKind) -> KindInfo {
    use PaletteCategory::Columns as C;
    const SHORTCUT: [PortSpec; 3] = [
        PortSpec::inlet("feed"),
        PortSpec::outlet("distillate"),
        PortSpec::outlet("bottoms"),
    ];
    // Feeds and side draws are variable ports (see `DistillationColumnSpec`).
    const PRODUCTS: [PortSpec; 2] = [PortSpec::outlet("distillate"), PortSpec::outlet("bottoms")];
    const ABSORBER: [PortSpec; 4] = [
        PortSpec::inlet("gas in"),
        PortSpec::inlet("liquid in"),
        PortSpec::outlet("gas out"),
        PortSpec::outlet("liquid out"),
    ];
    const FRACTIONATOR: [PortSpec; 3] = [
        PortSpec::inlet("feed"),
        PortSpec::outlet("overhead"),
        PortSpec::outlet("bottoms"),
    ];
    const CONDENSER: [PortSpec; 1] = [PortSpec::energy_outlet("condenser duty")];
    match kind {
        UnitKind::ShortcutColumn => kind_info(
            "Shortcut column",
            "T",
            C,
            &SHORTCUT,
            &CONDENSER_REBOILER,
            185,
        ),
        UnitKind::DistillationColumn => kind_info(
            "Distillation column",
            "T",
            C,
            &PRODUCTS,
            &CONDENSER_REBOILER,
            186,
        ),
        UnitKind::Absorber => kind_info("Absorber", "T", C, &ABSORBER, &[], 187),
        UnitKind::PetroleumFractionator => kind_info(
            "Petroleum fractionator",
            "T",
            C,
            &FRACTIONATOR,
            &CONDENSER,
            190,
        ),
        _ => unreachable!("{kind:?} is not a column kind"),
    }
}

/// Calculation status of a column kind.
pub(crate) fn status(kind: UnitKind) -> CalculationStatus {
    match kind {
        UnitKind::ShortcutColumn
        | UnitKind::DistillationColumn
        | UnitKind::Absorber
        | UnitKind::PetroleumFractionator => CalculationStatus::Calculated,
        _ => DRAWN_ONLY,
    }
}

/// Specifications of the column kinds.
#[derive(Debug, Clone, PartialEq)]
pub enum ColumnSpec {
    /// Shortcut column (#185).
    Shortcut(ShortcutColumnSpec),
    /// Rigorous distillation column (#186).
    Distillation(DistillationColumnSpec),
    /// Absorber / stripper (#187).
    Absorber(AbsorberSpec),
    /// Petroleum fractionator (#190).
    PetroleumFractionator(PetroleumFractionatorSpec),
}

/// Largest number of feeds or side draws of a column.
pub const MAX_COLUMN_PORTS: u16 = 20;

/// Default specification of a column kind.
pub(crate) fn default_spec(kind: UnitKind) -> ColumnSpec {
    match kind {
        UnitKind::ShortcutColumn => ColumnSpec::Shortcut(Default::default()),
        UnitKind::DistillationColumn => ColumnSpec::Distillation(Default::default()),
        UnitKind::Absorber => ColumnSpec::Absorber(Default::default()),
        UnitKind::PetroleumFractionator => ColumnSpec::PetroleumFractionator(Default::default()),
        _ => unreachable!("{kind:?} has no ColumnSpec"),
    }
}

/// Port number of the `k`-th pump-around or side stripper.
fn port_number(k: usize) -> u16 {
    u16::try_from(k).unwrap_or(u16::MAX)
}

fn count_issue(out: &mut Vec<SpecIssue>, field: &'static str, n: u16, min: u16) {
    if !(min..=MAX_COLUMN_PORTS).contains(&n) {
        out.push(SpecIssue {
            field,
            problem: SpecProblem::CountOutOfRange,
        });
    }
}

impl GroupSpec for ColumnSpec {
    fn kind(&self) -> UnitKind {
        match self {
            ColumnSpec::Shortcut(_) => UnitKind::ShortcutColumn,
            ColumnSpec::Distillation(_) => UnitKind::DistillationColumn,
            ColumnSpec::Absorber(_) => UnitKind::Absorber,
            ColumnSpec::PetroleumFractionator(_) => UnitKind::PetroleumFractionator,
        }
    }

    fn issues(&self) -> Vec<SpecIssue> {
        match self {
            ColumnSpec::Shortcut(s) => s.issues(),
            ColumnSpec::Distillation(s) => s.issues(),
            ColumnSpec::Absorber(s) => s.issues(),
            ColumnSpec::PetroleumFractionator(s) => s.issues(),
        }
    }

    fn variable_ports(&self) -> Vec<PortSpec> {
        let side_draws = |n| numbered(PortSpec::outlet("side draw"), n);
        match self {
            ColumnSpec::Distillation(s) => numbered(PortSpec::inlet("feed"), s.feeds)
                .chain(side_draws(s.side_draws))
                .chain(numbered(PortSpec::outlet("vapor draw"), s.vapor_side_draws))
                .chain(
                    matches!(
                        s.condenser,
                        DistillationCondenser::PartialVaporLiquid { .. }
                    )
                    .then_some(PortSpec::outlet("liquid distillate")),
                )
                .collect(),
            // Side draws first, so drawn-only fractionators keep their
            // side-draw connections; the fixed `feed` is feed 1.
            ColumnSpec::PetroleumFractionator(s) => {
                side_draws(s.side_draws)
                    .chain((2..=s.feeds).map(|n| PortSpec::inlet("feed").numbered(n)))
                    .chain(
                        matches!(
                            s.condenser,
                            DistillationCondenser::PartialVaporLiquid { .. }
                        )
                        .then_some(PortSpec::outlet("liquid distillate")),
                    )
                    .chain([match s.bottom {
                        FractionatorBottom::StrippingSteam => PortSpec::inlet("stripping steam"),
                        FractionatorBottom::Reboiler(_)
                        | FractionatorBottom::ReboilerCutPoint(_) => {
                            PortSpec::energy_inlet("reboiler duty")
                        }
                    }])
                    // Pump-arounds and side strippers (#190) follow, so existing
                    // connections keep their indices.
                    .chain((1..=s.pump_arounds.len()).map(|k| {
                        PortSpec::energy_outlet("pump-around duty").numbered(port_number(k))
                    }))
                    .chain(s.side_strippers.iter().enumerate().map(|(k, stripper)| {
                        match stripper.bottom {
                            SideStripperBottom::Steam => PortSpec::inlet("stripper steam"),
                            _ => PortSpec::energy_inlet("stripper reboiler duty"),
                        }
                        .numbered(port_number(k + 1))
                    }))
                    .collect()
            }
            _ => Vec::new(),
        }
    }
}

struct ColumnWarmStart {
    active: Vec<usize>,
    variables: Vec<f64>,
}

// Both starts go through the complete unit acceptance checks. Return the
// cold error if both fail, preserving the regular initialization diagnostics.
fn solve_with_warm_start<T>(
    ctx: &CalcContext<'_>,
    active: &[usize],
    solve: impl FnOnce(Vec<f64>) -> Result<(Vec<f64>, T), String>,
    cold: impl FnOnce() -> Result<(Vec<f64>, T), String>,
) -> Result<T, String> {
    let (variables, result) = match ctx.warm_start::<ColumnWarmStart>() {
        Some(start) if start.active == active => match solve(start.variables.clone()) {
            Ok(accepted) => accepted,
            Err(_) => cold()?,
        },
        _ => cold()?,
    };
    ctx.save_warm_start(|| ColumnWarmStart {
        active: active.to_vec(),
        variables,
    });
    Ok(result)
}

/// Calculates a column unit.
pub(crate) fn calculate(
    _kind: UnitKind,
    spec: &ColumnSpec,
    inputs: &UnitInputs,
    ctx: &CalcContext,
) -> Result<UnitOutput, String> {
    match spec {
        ColumnSpec::Shortcut(s) => {
            let (mut output, result) = shortcut::calculate(s, &inputs.material[0], ctx)?;
            output.shortcut_column = Some(result);
            Ok(output)
        }
        ColumnSpec::Distillation(s) => {
            let (mut output, result) = distillation::calculate(s, inputs.material, ctx)?;
            output.distillation_column = Some(result);
            Ok(output)
        }
        ColumnSpec::Absorber(s) => {
            let (mut output, result) = absorber::calculate(s, inputs.material, ctx)?;
            output.absorber = Some(result);
            Ok(output)
        }
        ColumnSpec::PetroleumFractionator(s) => {
            let (mut output, result) = petroleum::calculate(s, inputs.material, ctx)?;
            output.distillation_column = Some(result);
            Ok(output)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::UnitGroup;

    #[test]
    fn column_kinds_follow_the_scaffolding_contract() {
        super::super::testing::check_drawn_only_contract(UnitGroup::Columns);
    }

    #[test]
    fn feeds_and_side_draws_are_numbered_ports() {
        let spec = ColumnSpec::Distillation(DistillationColumnSpec {
            feeds: 2,
            side_draws: 1,
            ..Default::default()
        });
        let labels: Vec<_> = spec.variable_ports().iter().map(|p| p.label()).collect();
        assert_eq!(labels, ["feed 1", "feed 2", "side draw 1"]);
        let none = ColumnSpec::Distillation(DistillationColumnSpec {
            feeds: 0,
            side_draws: 0,
            ..Default::default()
        });
        assert_eq!(none.issues()[0].field, "feeds");
    }
}
