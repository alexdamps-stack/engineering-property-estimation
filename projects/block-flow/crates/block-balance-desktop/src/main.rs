#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod canvas;
mod diagram;
mod numbers;
mod preferences;
mod release_check;
mod sankey;
mod sankey_appearance;
mod templates;
mod thermo;

use std::path::PathBuf;
use std::process::ExitCode;

use block_balance::{
    BuiltinTemplate, Chart, Document, EnergySpec, Evaluation, FlowSpec, ProcessExample,
    ProcessPackage, Quantity, StreamState, UtilityEntry, UtilityService, UtilitySpec, UtilityState,
    write_atomically,
};

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    if first.as_deref() == Some(std::ffi::OsStr::new("--performance-check")) {
        let Some(report) = args.next().map(PathBuf::from) else {
            eprintln!("Usage: block-balance-desktop --performance-check <report-file>");
            return ExitCode::FAILURE;
        };
        return match release_check::performance_check(&report) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        };
    }
    if first.as_deref() == Some(std::ffi::OsStr::new("--self-test")) {
        let Some(directory) = args.next().map(PathBuf::from) else {
            eprintln!("Usage: block-balance-desktop --self-test <output-directory>");
            return ExitCode::FAILURE;
        };
        return match self_test(&directory) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        };
    }
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Block Flow & Sankey")
            .with_inner_size([1240.0, 770.0])
            .with_min_inner_size([800.0, 530.0]),
        ..Default::default()
    };
    match eframe::run_native(
        "block-balance-desktop",
        options,
        Box::new(move |context| {
            Ok(Box::new(
                app::App::new(first.map(PathBuf::from))
                    .with_saved_workspace_layout(context.storage),
            ))
        }),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn self_test(directory: &std::path::Path) -> Result<(), String> {
    std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    let input = directory.join("example.balance.json");
    let example = Document::example();
    example.save(&input)?;
    let loaded = Document::open(&input)?;
    if loaded != example {
        return Err("The example changed when saved and reopened.".into());
    }
    let evaluation = loaded.evaluate();
    for (quantity, file, expected) in [
        (Quantity::Mass, "mass.svg", 950.0),
        (Quantity::Energy, "energy.svg", 107.5),
    ] {
        let product = loaded
            .flows
            .iter()
            .find(|flow| flow.name == "Product")
            .ok_or("Missing example product")?;
        let actual = evaluation
            .rate(quantity, product.id)
            .value()
            .ok_or("Missing product result")?;
        if (quantity.to_display(actual) - expected).abs() > 1e-8 {
            return Err(format!("Unexpected {} result.", quantity.label()));
        }
        let svg = Chart::new(&loaded, &evaluation, quantity).svg()?;
        write_atomically(&directory.join(file), svg.as_bytes())
            .map_err(|error| error.to_string())?;
    }
    write_atomically(
        &directory.join("balances.csv"),
        evaluation.csv(&loaded).as_bytes(),
    )
    .map_err(|error| error.to_string())?;
    property_self_test(directory)?;
    template_self_test(directory)?;
    process_self_test(
        &directory.join("ptl-examples"),
        ProcessExample::power_to_liquid(),
    )?;
    process_self_test(&directory.join("plant-examples"), ProcessExample::PLANTS)?;
    write_atomically(
        &directory.join("status.txt"),
        b"Block balance self-test passed.\n",
    )
    .map_err(|error| error.to_string())
}

fn process_self_test(
    directory: &std::path::Path,
    examples: impl IntoIterator<Item = ProcessExample>,
) -> Result<(), String> {
    std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    for example in examples {
        let name = example.file_stem();
        let path = directory.join(format!("{name}.balance.json"));
        example.document().save(&path)?;
        let document = Document::open(&path)?;
        let evaluation = document.evaluate();
        export_sankeys(directory, name, &document, &evaluation)?;
        write_atomically(
            &directory.join(format!("{name}-balances.csv")),
            evaluation.csv(&document).as_bytes(),
        )
        .map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn template_self_test(directory: &std::path::Path) -> Result<(), String> {
    let examples = directory.join("unit-examples");
    std::fs::create_dir_all(&examples).map_err(|error| error.to_string())?;
    for template in BuiltinTemplate::ALL {
        let name = template.label().to_lowercase().replace(' ', "-");
        let path = examples.join(format!("{name}.balance.json"));
        template.example().save(&path)?;
        let example = Document::open(&path)?;
        let evaluation = example.evaluate();
        export_sankeys(&examples, &name, &example, &evaluation)?;
    }
    let mut custom = BuiltinTemplate::Cooler.template();
    custom.name = "Cooling stage".into();
    custom.save(&examples.join("cooling-stage.block-template.json"))
}

fn export_sankeys(
    directory: &std::path::Path,
    name: &str,
    document: &Document,
    evaluation: &Evaluation,
) -> Result<(), String> {
    for (quantity, suffix) in [(Quantity::Mass, "mass"), (Quantity::Energy, "energy")] {
        let svg = Chart::new(document, evaluation, quantity).svg()?;
        write_atomically(
            &directory.join(format!("{name}-{suffix}.svg")),
            svg.as_bytes(),
        )
        .map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn property_self_test(directory: &std::path::Path) -> Result<(), String> {
    let mut document = Document::example();
    let mut package = ProcessPackage {
        components: vec!["methane".into()],
        ..ProcessPackage::default()
    };
    package.use_zero_interactions();
    document.process_package = Some(package);
    for flow in &mut document.flows {
        if matches!(flow.name.as_str(), "Feed" | "Waste")
            && let FlowSpec::Material { energy, .. } = &mut flow.spec
        {
            *energy = Some(EnergySpec::FromState);
            flow.state = Some(StreamState {
                temperature_k: Some(350.0),
                pressure_pa: Some(200_000.0),
                mole_fractions: [("methane".into(), 1.0)].into(),
            });
        }
        if flow.name == "Utility heat" {
            flow.spec = FlowSpec::Energy {
                energy: Some(EnergySpec::FromUtility),
            };
            flow.utility = Some(UtilityEntry {
                spec: UtilitySpec {
                    service: UtilityService::SteamLp,
                    supply: UtilityState::SaturatedSteam {
                        pressure_pa: 300_000.0,
                    },
                    return_state: UtilityState::SaturatedCondensate {
                        pressure_pa: 300_000.0,
                    },
                    glycol_mass_fraction: None,
                },
                mass_rate_kg_s: Some(0.005),
            });
        }
    }
    let feed = document
        .flows
        .iter()
        .find(|flow| flow.name == "Feed")
        .ok_or("Missing example feed")?;
    let properties = document.property_request().calculate();
    let state = properties
        .state(feed.id)
        .ok_or("Missing example property state")?
        .as_ref()
        .map_err(Clone::clone)?;
    document.energy_reference = state.caloric_reference.clone();
    let input = directory.join("properties.balance.json");
    document.save(&input)?;
    let document = Document::open(&input)?;
    let evaluation = document.evaluate();
    let svg = Chart::new(&document, &evaluation, Quantity::Energy).svg()?;
    write_atomically(&directory.join("properties-energy.svg"), svg.as_bytes())
        .map_err(|error| error.to_string())?;
    write_atomically(
        &directory.join("properties-balances.csv"),
        evaluation.csv(&document).as_bytes(),
    )
    .map_err(|error| error.to_string())
}
