//! Inspector for a selected sub-flowsheet.
use eframe::egui::Ui;
use flowsheet_core::PackageId;
use flowsheet_project::SubflowsheetTree;

use crate::editor::{Editor, Selection};
use crate::symbols::Theme;
use crate::ui_style::section_heading;

pub(super) fn show(ui: &mut Ui, ed: &mut Editor, index: usize, focus: bool) {
    let window = &ed.subflowsheets[index];
    ui.heading(window.title());
    let tag = window.tag;
    let before = window.package;
    let tree = SubflowsheetTree::new(&ed.subflowsheets);
    let inherited = tree
        .parent(index)
        .and_then(|parent| tree.package_scope(parent))
        .and_then(|scope| scope.package)
        .unwrap_or(PackageId::DEFAULT);
    let selected = ui
        .push_id(tag, |ui| {
            let options = std::iter::once((None, None))
                .chain(
                    ed.package
                        .as_ref()
                        .map(|_| (Some(PackageId::DEFAULT), None)),
                )
                .chain(ed.package_library.keys().map(|&id| (Some(id), None)));
            let id = "scope_package";
            if focus {
                ui.memory_mut(|mem| mem.request_focus(crate::dropdown::trigger_id(ui, id)));
            }
            crate::dropdown::dropdown(
                ui,
                id,
                "Property package",
                before,
                |id| match id {
                    None => "Inherit".into(),
                    Some(PackageId::DEFAULT) => {
                        format!("Project default ({})", ed.package_name(PackageId::DEFAULT))
                    }
                    Some(id) => ed.package_name(id).to_owned(),
                },
                options,
            )
            .unwrap_or(before)
        })
        .inner;
    let theme = Theme::for_ui(ui);
    if selected != before {
        ed.edit_infallible(
            "Set sub-flowsheet property package".into(),
            None,
            |inputs| {
                inputs.subflowsheets[index].package = selected;
            },
        );
    }

    let fingerprints = ed.fingerprints();
    let tree = SubflowsheetTree::new(&ed.subflowsheets);
    if selected.is_none() {
        let effective = tree
            .package_scope(index)
            .and_then(|scope| scope.package)
            .unwrap_or(PackageId::DEFAULT);
        ui.label(format!("Inherited package: {}", ed.package_name(effective)));
    }
    if !ed.package_library.is_empty()
        && let Some(source) = ed.package_selection(inherited)
    {
        let name = ed.package_name(inherited);
        ui.collapsing(format!("Compatibility with {name}"), |ui| {
            for package in
                std::iter::once(PackageId::DEFAULT).chain(ed.package_library.keys().copied())
            {
                let Some(destination) = ed.package_selection(package) else {
                    continue;
                };
                let status = if package == inherited {
                    "Same package".into()
                } else {
                    flowsheet_project::package_compatibility(source, destination).map_or_else(
                        |reason| format!("Incompatible · {reason}"),
                        |()| "Compatible".into(),
                    )
                };
                ui.label(format!("{} · {status}", ed.package_name(package)));
            }
        });
    }
    section_heading(ui, "Boundary transitions");
    let mut stream_to_select = None;
    match ed.package_transitions() {
        Ok(transitions) => {
            let mut shown = false;
            for stream in tree.boundary_streams(index, &ed.fs) {
                if let Some(transition) = transitions.get(&stream.id) {
                    shown = true;
                    let stream_label = crate::canvas::stream_full_label(&ed.fs, stream);
                    let source = ed.package_name(transition.source);
                    let target = ed.package_name(transition.destination);
                    if ui
                        .link(format!("{stream_label}: {source} to {target}"))
                        .clicked()
                    {
                        stream_to_select = Some(stream.id);
                    }
                }
            }
            if !shown {
                ui.label("No package transitions.");
            }
        }
        Err(error) => {
            ui.colored_label(theme.error, error);
        }
    }

    let members: Vec<_> = tree.units(index).collect();
    ui.collapsing("Sub-flowsheet solve settings", |ui| {
        crate::subflowsheet_solve::show_settings(ui, ed, index);
    });
    section_heading(ui, "Duty and power");
    let issues = ed.input_issues();
    let statuses = members
        .iter()
        .map(|&id| (id, ed.unit_status(id, &fingerprints, &issues)))
        .collect();
    let (lines, _) = crate::canvas::windows::summary_lines(ed, &members, &statuses, &theme);
    if lines.len() < 3 {
        ui.label("Solve to see net heat duty and shaft power.");
    }
    for line in lines.into_iter().skip(1) {
        ui.label(line);
    }
    if let Some(id) = stream_to_select {
        ed.select(Some(Selection::Stream(id)));
    }
}
