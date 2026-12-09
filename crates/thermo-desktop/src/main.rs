//! Native flowsheet editor. See the library crate docs.
//!
//! Usage:
//!
//! - `thermo-desktop` opens an empty editor.
//! - `thermo-desktop <file.flowsheet.json>` opens a project file.
//! - `thermo-desktop --self-test <report.json>` runs the headless A9
//!   acceptance workflow (solve, invalidate, save, reload, recalculate,
//!   failure and cancellation) without opening a window, writes a JSON
//!   report and exits with status 0 on success and 1 on failure. Release
//!   builds have no console on Windows, so the report file is the output;
//!   if it cannot be written the exit status is 1 even when the test passed.
//! - `thermo-desktop --version` writes the version to the report path given
//!   after it (exit status 1 if that file cannot be written), or to
//!   standard output.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::process::ExitCode;

use thermo_desktop::FlowsheetApp;

#[cfg(target_os = "linux")]
mod window_geometry;

fn self_test(report: PathBuf) -> ExitCode {
    let dir = std::env::temp_dir().join(format!("thermo-desktop-self-test-{}", std::process::id()));
    let outcome = std::fs::create_dir_all(&dir)
        .map_err(|e| e.to_string())
        .and_then(|()| flowsheet_project::run_acceptance(&dir));
    let _ = std::fs::remove_dir_all(&dir);
    let (json, code) = match outcome {
        Ok(r) => (
            serde_json::json!({ "status": "passed", "version": env!("CARGO_PKG_VERSION"), "report": r }),
            ExitCode::SUCCESS,
        ),
        Err(e) => (
            serde_json::json!({ "status": "failed", "version": env!("CARGO_PKG_VERSION"), "error": e }),
            ExitCode::FAILURE,
        ),
    };
    let text = serde_json::to_string_pretty(&json).unwrap_or_default();
    if let Err(e) = std::fs::write(&report, format!("{text}\n")) {
        // Release builds have no console on Windows, so a report that cannot
        // be written is lost: never report success in that case.
        eprintln!("thermo-desktop: cannot write {}: {e}", report.display());
        println!("{text}");
        return ExitCode::FAILURE;
    }
    code
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--study-worker") => {
            return if thermo_desktop::study::worker() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            };
        }
        Some("--self-test") => {
            let report = args.get(1).map_or_else(
                || PathBuf::from("thermo-desktop-self-test.json"),
                PathBuf::from,
            );
            return self_test(report);
        }
        Some("--version") => {
            let text = format!("thermo-desktop {}\n", env!("CARGO_PKG_VERSION"));
            match args.get(1) {
                Some(path) => {
                    if let Err(e) = std::fs::write(path, text) {
                        eprintln!("thermo-desktop: cannot write {path}: {e}");
                        return ExitCode::FAILURE;
                    }
                }
                None => print!("{text}"),
            }
            return ExitCode::SUCCESS;
        }
        _ => {}
    }
    let file = args
        .iter()
        .find(|a| !a.starts_with("--"))
        .map(PathBuf::from);
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Property Estimation Flowsheet")
            .with_inner_size([1280.0, 800.0]),
        persist_window: true,
        ..Default::default()
    };
    let result = eframe::run_native(
        "thermo-desktop",
        options,
        Box::new(move |cc| {
            // egui viewport sizes are scaled. Keep the native minimum stable across zoom levels.
            use eframe::egui::{ThemePreference, ViewportCommand, vec2};
            cc.egui_ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(
                vec2(800.0, 500.0) / cc.egui_ctx.zoom_factor(),
            ));
            cc.egui_ctx.set_theme(ThemePreference::System);
            #[cfg(target_os = "linux")]
            window_geometry::recover_x11_position(cc);
            let app = file.map(FlowsheetApp::with_file).unwrap_or_default();
            Ok(Box::new(app.with_saved_workspace_layout(cc.storage)))
        }),
    );
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("thermo-desktop: {e}");
            ExitCode::FAILURE
        }
    }
}
