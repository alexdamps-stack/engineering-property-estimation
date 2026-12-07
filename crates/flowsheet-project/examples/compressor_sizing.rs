use std::collections::BTreeMap;
use std::ops::ControlFlow;
use std::path::Path;
use std::process::ExitCode;

use flowsheet_project::{CompressorSizingBasis, Project, solve_project_with_compressor_sizing};

fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [project_path, compressor_tag, basis_path] = args.as_slice() else {
        return Err(
            "Usage: compressor_sizing <project.flowsheet.json> <compressor tag> <basis.json>"
                .into(),
        );
    };
    let project = Project::load(Path::new(project_path)).map_err(|error| error.to_string())?;
    let tag = compressor_tag
        .to_str()
        .ok_or("Compressor tag must be valid UTF-8.")?;
    let mut matching_units = project.flowsheet.units().filter(|unit| unit.name == tag);
    let unit = matching_units
        .next()
        .ok_or("Compressor tag does not exist.")?
        .id;
    if matching_units.next().is_some() {
        return Err("Compressor tag is ambiguous.".into());
    }
    let basis_text = std::fs::read_to_string(basis_path).map_err(|error| error.to_string())?;
    let basis: CompressorSizingBasis =
        serde_json::from_str(&basis_text).map_err(|error| error.to_string())?;
    let package = project
        .package
        .prepare()
        .map_err(|error| error.to_string())?;
    let (results, mut reports) = solve_project_with_compressor_sizing(
        &project,
        &package,
        |_| ControlFlow::Continue(()),
        0,
        &BTreeMap::from([(unit, basis)]),
    )
    .map_err(|failure| failure.message)?;
    let report = reports.remove(&unit).ok_or("Sizing report is missing.")?;
    match report {
        Ok(report) => {
            let provenance = results.units[&unit]
                .provenance
                .as_ref()
                .unwrap_or(&results.provenance);
            let output = serde_json::json!({
                "compressor_tag": tag,
                "provenance": provenance,
                "compressor_sizing": report,
            });
            println!("{output:#}");
            Ok(())
        }
        Err(error) => Err(serde_json::to_string(&error).map_err(|error| error.to_string())?),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
