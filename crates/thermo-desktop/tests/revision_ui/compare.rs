use eframe::egui::{self, accesskit::Role};
use egui_kittest::kittest::Queryable;
use flowsheet_core::{UnitKind, UnitSpec};
use flowsheet_project::Project;
use thermo_desktop::{FlowsheetApp, units::DisplayUnits};

use super::super::{LayoutStorage, RENDER, harness, snapshot_options};
use super::{TestDraft, back, button, enter, menu};

fn revisions() -> TestDraft {
    let draft = TestDraft::new();
    let store = draft.store();
    let mut project = Project::load(&draft.0).unwrap();
    store
        .save_revision(None, &project, "Engineer", "Original", None)
        .unwrap();
    let old = project.flowsheet.add_unit(UnitKind::Product);
    project.flowsheet.rename_unit(old, "Old outlet");
    set_feed_conditions(&mut project, 298.15, 200_000.0);
    store
        .save_revision(Some(1), &project, "Engineer", "One addition", None)
        .unwrap();
    project.flowsheet.remove_unit(old).unwrap();
    let new = project.flowsheet.add_unit(UnitKind::Product);
    project.flowsheet.rename_unit(new, "New outlet");
    set_feed_conditions(&mut project, 323.15, 300_000.0);
    store
        .save_revision(Some(2), &project, "Engineer", "Outlet replaced", None)
        .unwrap();
    draft
}

fn set_feed_conditions(project: &mut Project, kelvin: f64, pascal: f64) {
    let feed = project
        .flowsheet
        .units()
        .find(|unit| unit.kind == UnitKind::Feed)
        .unwrap();
    let mut spec = feed.spec.clone();
    let UnitSpec::Feed {
        temperature_k,
        pressure_pa,
        ..
    } = &mut spec
    else {
        unreachable!("feed specification")
    };
    *temperature_k = Some(kelvin);
    *pressure_pa = Some(pascal);
    project.flowsheet.set_spec(feed.id, spec);
}

fn open_comparison(h: &mut egui_kittest::Harness<FlowsheetApp>) {
    menu(h, "Revision history…");
    button(h, "Compare");
    button(h, "With revision…");
}

fn select(h: &mut egui_kittest::Harness<FlowsheetApp>, picker: &str, choice: &str) {
    h.get_by_role_and_label(Role::ComboBox, picker).click();
    h.run();
    h.get_by_label(choice).click();
    h.run();
}

#[test]
fn scope_revision_ui_shows_package_block_and_project_methods() {
    use flowsheet_project::{LibraryPackage, PackageId, Subflowsheet};
    let draft = TestDraft::new();
    let store = draft.store();
    let mut project = Project::load(&draft.0).unwrap();
    project.package_library.insert(
        PackageId(2),
        LibraryPackage {
            name: Some("Cooling model".into()),
            selection: project.package.clone(),
        },
    );
    project.subflowsheets.push(Subflowsheet {
        tag: 1,
        units: project.flowsheet.units().take(2).map(|u| u.id).collect(),
        name: Some("Cooling".into()),
        minimized: false,
        parent: None,
        package: None,
        solve_as_block: Some(Default::default()),
    });
    store
        .save_revision(None, &project, "Engineer", "Original", None)
        .unwrap();
    project.subflowsheets[0].package = Some(PackageId(2));
    project.subflowsheets[0]
        .solve_as_block
        .as_mut()
        .unwrap()
        .tolerance *= 2.0;
    project.recycle_solver = flowsheet_core::RecycleSolver::Broyden;
    store
        .save_revision(Some(1), &project, "Engineer", "Updated", None)
        .unwrap();
    let mut h = draft.window();
    open_comparison(&mut h);
    h.get_by_label("Changed: Recycle method");
    h.get_by_label("Broyden");
    h.get_by_label("Cooling model (package 2)");
    h.get_by_label("Changed: Block tolerance");
}

#[test]
fn revision_ui_compares_older_to_newer_and_supports_explicit_swap() {
    let draft = revisions();
    let mut h = draft.window();
    open_comparison(&mut h);
    h.get_by_label("Changes from revision 2 to revision 3");
    h.get_by_label("4 changes");
    h.get_by_label("(2 changes)");
    h.get_by_label("Added: New outlet (Product)");
    h.get_by_label("Removed: Old outlet (Product)");
    assert!(h.query_by_label_contains("Presence").is_none());
    assert!(h.query_by_label_contains("Present (").is_none());
    assert!(h.query_by_label("Absent").is_none());
    h.get_by_label("Changed: Temperature");
    h.get_by_label("25 °C");
    h.get_by_label("50 °C");
    h.get_by_label("2 bar(a)");
    h.get_by_label("3 bar(a)");

    button(&mut h, "Swap direction");
    h.get_by_label("Changes from revision 3 to revision 2");
    h.get_by_label("Removed: New outlet (Product)");
    h.get_by_label("Added: Old outlet (Product)");
    button(&mut h, "Swap direction");

    select(&mut h, "From", "Revision 1");
    h.get_by_label("Changes from revision 1 to revision 3");
    h.get_by_label("3 changes");
    select(&mut h, "To", "Current draft");
    h.get_by_label("Changes from revision 1 to the current draft");
    h.get_by_label("No differences.");
    button(&mut h, "Swap direction");
    h.get_by_label("Changes from the current draft to revision 1");
    back(&mut h);
    h.get_by_label("Revision 3 details");
    assert_eq!(h.get_all_by_label("Outlet replaced").count(), 2);
}

#[test]
fn revision_ui_compare_filters_and_displays_active_project_units() {
    let draft = revisions();
    let mut project = Project::load(&draft.0).unwrap();
    project.display_units = DisplayUnits::Si;
    project.save(&draft.0).unwrap();
    let mut h = draft.window();
    open_comparison(&mut h);
    for (point, comma) in [("298.15 K", "298,15 K"), ("323.15 K", "323,15 K")] {
        assert!(h.query_by_label(point).is_some() || h.query_by_label(comma).is_some());
    }
    assert!(h.query_by_label("25 °C").is_none());

    enter(&mut h, "Filter changes", "old OUTLET");
    h.get_by_label("Showing 1 of 4 changes");
    h.get_by_label("Removed: Old outlet (Product)");
    assert!(h.query_by_label("(1 change)").is_none());
    assert!(h.query_by_label("Added: New outlet (Product)").is_none());
    assert!(h.query_by_label("Changed: Temperature").is_none());

    enter(&mut h, "Filter changes", " never matches");
    h.get_by_label("No changes match the filter.");
}

#[test]
fn revision_ui_compare_uses_the_destination_tag_and_shows_both_names() {
    let draft = revisions();
    let store = draft.store();
    let mut renamed = store.load_revision(3).unwrap();
    let feed = renamed
        .flowsheet
        .units()
        .find(|unit| unit.kind == UnitKind::Feed)
        .unwrap();
    let (id, old_name) = (feed.id, feed.name.clone());
    assert!(renamed.flowsheet.rename_unit(id, "Fresh feed"));
    store
        .save_revision(Some(3), &renamed, "Engineer", "Renamed feed", None)
        .unwrap();

    let mut h = draft.window();
    open_comparison(&mut h);
    let assert_names = |h: &egui_kittest::Harness<FlowsheetApp>, heading, previous| {
        let dialog = h.get_by_role_and_label(Role::Dialog, "Compare saved revisions");
        assert_eq!(dialog.get_all_by_label(heading).count(), 2);
        dialog.get_by_label("Changed: Name");
        dialog.get_by_label(previous);
        assert!(
            dialog
                .query_by_label_contains(&format!("Unit {}", id.0))
                .is_none()
        );
    };
    assert_names(&h, "Fresh feed", old_name.as_str());
    button(&mut h, "Swap direction");
    assert_names(&h, &old_name, "Fresh feed");
}

#[test]
fn snapshot_revision_compare_light() {
    snapshot_compare(egui::Theme::Light, "revision_compare_light");
}

#[test]
fn snapshot_revision_compare_dark() {
    snapshot_compare(egui::Theme::Dark, "revision_compare_dark");
}

fn snapshot_compare(theme: egui::Theme, name: &str) {
    let draft = revisions();
    let mut h = draft.window_with_theme(theme);
    open_comparison(&mut h);
    h.event(egui::Event::PointerGone);
    h.run();
    // Keep comparisons independent of the status bar behind the modal.
    let bounds = h
        .ctx
        .memory(|memory| memory.area_rect(egui::Id::unique("project revisions")))
        .expect("comparison dialog bounds")
        .shrink(4.0);
    let _gpu = RENDER.lock().unwrap_or_else(|e| e.into_inner());
    let mut image = h.render().unwrap();
    let scale = h.ctx.pixels_per_point();
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        if !bounds.contains(egui::pos2(x as f32, y as f32) / scale) {
            pixel.0 = [0; 4];
        }
    }
    egui_kittest::try_image_snapshot_options(&image, name, &snapshot_options()).unwrap();
}

#[test]
fn revision_ui_compare_remains_operable_in_other_theme_presets() {
    let draft = revisions();
    for preset in ["Blueprint", "DraftingPaper", "HighContrast"] {
        let storage = LayoutStorage(std::collections::BTreeMap::from([(
            "desktop_theme_v1".into(),
            preset.into(),
        )]));
        let mut app =
            FlowsheetApp::with_file(draft.0.clone()).with_saved_workspace_layout(Some(&storage));
        app.editor_mut().status = None;
        let mut h = harness(app, egui::Theme::Dark);
        open_comparison(&mut h);
        h.get_by_label("Added: New outlet (Product)");
        h.get_by_label("Removed: Old outlet (Product)");
        h.get_by_label("Changed: Temperature");
        button(&mut h, "Swap direction");
        h.get_by_label("Changes from revision 3 to revision 2");
    }
}
