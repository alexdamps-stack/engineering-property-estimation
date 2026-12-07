use std::ops::ControlFlow;
use std::path::Path;
use std::process::ExitCode;

use flowsheet_project::{
    GibbsReactorSizingBasis, GibbsVolumetricBasis, Project, size_gibbs_reactor, solve_project,
};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [path, tag, volume_basis, time_s, margin] = args.as_slice() else {
        return Err("Usage: gibbs_reactor_sizing <project> <unit tag> <inlet_vapor|inlet_liquid> <residence time, s> <capacity margin, fraction>".into());
    };
    let basis = GibbsReactorSizingBasis {
        volumetric_basis: match volume_basis.as_str() {
            "inlet_vapor" => GibbsVolumetricBasis::InletVapor,
            "inlet_liquid" => GibbsVolumetricBasis::InletLiquid,
            _ => return Err("Choose inlet_vapor or inlet_liquid for the volume basis.".into()),
        },
        residence_time_s: time_s.parse().map_err(|_| "Enter residence time in s.")?,
        capacity_margin_fraction: margin.parse().map_err(|_| "Enter margin as a fraction.")?,
    };
    let project = Project::load(Path::new(path)).map_err(|err| err.to_string())?;
    let mut matching_units = project.flowsheet.units().filter(|unit| unit.name == *tag);
    let unit = matching_units
        .next()
        .ok_or_else(|| format!("Unit tag {tag:?} was not found."))?;
    if matching_units.next().is_some() {
        return Err(format!("Unit tag {tag:?} must identify exactly one unit."));
    }
    let package = project.package.prepare().map_err(|err| err.to_string())?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| err.to_string())?
        .as_secs();
    let results = solve_project(&project, &package, |_| ControlFlow::Continue(()), now)
        .map_err(|err| err.message)?;
    let report = size_gibbs_reactor(&project, &results, unit.id, basis)
        .map_err(|err| serde_json::to_string_pretty(&err).unwrap_or_else(|_| format!("{err:?}")))?;
    println!(
        "{}",
        serde_json::to_string_pretty(&report).map_err(|err| err.to_string())?
    );
    Ok(())
}
