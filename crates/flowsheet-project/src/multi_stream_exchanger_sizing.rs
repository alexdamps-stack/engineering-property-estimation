//! Report-only thermal sizing for solved project exchangers.

use std::collections::BTreeMap;
use std::ops::ControlFlow;

use flowsheet_core::{SolveProgress, UnitId};

pub use flowsheet_core::units::heat_transport::{
    MultiStreamExchangerSizing, MultiStreamExchangerSizingBasis, MultiStreamExchangerSizingError,
    MultiStreamExchangerZoneSizing,
};

use crate::project::solve_with_postprocessing;
use crate::{PreparedPackage, Project, ResultSet, SolveFailure};

/// One thermal sizing report or diagnostic per requested unit.
pub type MultiStreamExchangerSizingResults =
    BTreeMap<UnitId, Result<MultiStreamExchangerSizing, MultiStreamExchangerSizingError>>;

/// Run the normal project solve, then size the requested multi-stream
/// exchangers using the final process states. A sizing error belongs to its
/// unit's report. Reports are transient and use the explicit basis supplied
/// for this run.
pub fn solve_project_with_multi_stream_exchanger_sizing(
    project: &Project,
    package: &PreparedPackage,
    progress: impl FnMut(SolveProgress) -> ControlFlow<()>,
    solved_at_unix_s: u64,
    bases: &BTreeMap<UnitId, MultiStreamExchangerSizingBasis>,
) -> Result<(ResultSet, MultiStreamExchangerSizingResults), SolveFailure> {
    solve_with_postprocessing(
        project,
        package,
        progress,
        solved_at_unix_s,
        |calc, alternate| {
            bases
                .iter()
                .map(|(&unit, &basis)| {
                    let active = if calc.unit_uses_alternate_package(unit) {
                        alternate.expect("an alternate-region unit has an alternate package")
                    } else {
                        package
                    };
                    (
                        unit,
                        calc.size_multi_stream_exchanger(unit, active.package(), basis),
                    )
                })
                .collect()
        },
    )
}
