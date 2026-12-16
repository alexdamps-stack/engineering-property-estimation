//! Headless UI tests for the flowsheet editor.
//!
//! The whole application runs inside `egui_kittest`: no window is opened and
//! the real mouse and keyboard are never touched. Interaction tests inject
//! pointer and key events; snapshot tests render the UI off-screen with wgpu
//! and compare it with the PNG files in `tests/snapshots/`.
//!
//! Update snapshots after an intended visual change with
//! `UPDATE_SNAPSHOTS=1 cargo test -p thermo-desktop --test ui` and review the
//! changed PNGs before committing. CI compares the snapshots on both platforms
//! (Mesa lavapipe on Linux; egui_kittest prefers a CPU adapter on every platform)
//! with a per-pixel
//! tolerance and a small allowed count of differing pixels that absorb
//! anti-aliasing differences between renderers (see [`PIXEL_THRESHOLD`] and
//! [`MAX_FAILED_PIXELS`]). A failing comparison writes `<name>.new.png` and
//! `<name>.diff.png` next to the baseline; CI uploads them as an artifact.
//! Snapshot content must not depend on solver round-off: values that are
//! round-off by nature, such as balance residuals, are displayed as a bound.

use std::collections::BTreeMap;

use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2, Vec2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{By, Queryable};
use flowsheet_core::{
    PaletteCategory, PortRef, PressureSpec, StreamId, UnitId, UnitKind, UnitSpec,
};
use thermo_desktop::FlowsheetApp;
use thermo_desktop::editor::{ItemStatus, Selection};
use thermo_desktop::view::{line_crosses_rect, port_exit, port_pos, stream_route, unit_block_rect};

const WINDOW: Vec2 = vec2(1280.0, 800.0);

mod jaw_crusher_ui;
mod review_cycle;
mod revision_ui;

fn dense_streams() -> FlowsheetApp {
    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    for (row, name) in [
        "recycle_vapor_export",
        "recycle_vapor_export",
        "S1",
        "gas",
        "GAS",
    ]
    .into_iter()
    .enumerate()
    {
        let y = row as f32 * 45.0;
        let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(0.0, y));
        let product = ed.add_unit_at(UnitKind::Product, egui::pos2(1060.0, y));
        let id = ed
            .fs
            .connect(PortRef::new(feed, 0), PortRef::new(product, 0))
            .unwrap();
        ed.fs.rename_stream(id, name);
    }
    ed.selection = None;
    ed.fit_requested = true;
    app
}

// Read the actual diamond bounds and hit position from the canvas draw list.
fn diamond(h: &Harness<FlowsheetApp>, label: &str) -> egui::Rect {
    diamond_bounds(h, label).unwrap_or_else(|| panic!("missing diamond {label}"))
}

fn diamond_bounds(h: &Harness<FlowsheetApp>, label: &str) -> Option<egui::Rect> {
    h.output().shapes.windows(2).find_map(|pair| {
        let (egui::Shape::Path(path), egui::Shape::Text(text)) = (&pair[0].shape, &pair[1].shape)
        else {
            return None;
        };
        (path.closed && path.points.len() == 4 && text.galley.text() == label)
            .then(|| egui::Rect::from_points(&path.points))
    })
}

fn straight_stream_midpoint(h: &Harness<FlowsheetApp>, id: StreamId) -> Pos2 {
    let stream = h.state().editor().fs.stream(id).unwrap();
    nozzle(h, stream.from).lerp(nozzle(h, stream.to), 0.5)
}

fn zoom_to_separator(h: &mut Harness<FlowsheetApp>) {
    let sep = unit_of_kind(h, UnitKind::Separator);
    let anchor = to_screen(h, h.state().editor().layout[&sep]);
    h.event(Event::PointerMoved(anchor));
    h.step();
    h.event(Event::Zoom(1.0 / h.state().editor().viewport.zoom));
    h.step();
    h.event(Event::PointerGone);
    h.run();
}

#[test]
fn theme_presets_follow_both_tabs_and_survive_relaunch() {
    use egui::{Color32, Shape, accesskit::Role};

    let example = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/demonstration.flowsheet.json");
    let mut h = harness_at_scale(
        FlowsheetApp::with_file(example)
            .with_saved_workspace_layout(Some(&LayoutStorage::default())),
        egui::Theme::Dark,
        vec2(800.0, 500.0),
        1.25,
    );
    assert_eq!(h.ctx.theme(), egui::Theme::Dark);
    let project = h.state().editor().to_project().unwrap().to_json().unwrap();
    let choose = |h: &mut Harness<FlowsheetApp>, label: &str| {
        open_menu_path(h, &["View", "Theme"]);
        let radio = h.get_by_role_and_label(Role::MenuItemRadio, label);
        assert!(h.ctx.content_rect().contains_rect(radio.rect()));
        radio.focus();
        h.run();
        key(h, Key::Enter);
    };
    let fill = |h: &Harness<FlowsheetApp>, canvas: bool, color: Color32| {
        h.output().shapes.iter().any(|entry| {
            (!canvas || entry.clip_rect == h.state().editor().canvas_rect)
                && matches!(&entry.shape, Shape::Rect(rect) if rect.fill == color)
        })
    };
    h.get_by_label("Stream table").click();
    h.run();
    let stream = h.state().editor().fs.material_streams().next().unwrap().id;
    for (name, panel, canvas) in [
        (
            "Light Classic",
            egui::Visuals::light().panel_fill,
            Color32::WHITE,
        ),
        (
            "Dark Classic",
            egui::Visuals::dark().panel_fill,
            Color32::from_rgb(33, 40, 48),
        ),
        (
            "Blueprint",
            Color32::from_rgb(20, 36, 51),
            Color32::from_rgb(16, 31, 47),
        ),
        (
            "Drafting Paper",
            Color32::from_rgb(245, 239, 225),
            Color32::from_rgb(252, 247, 234),
        ),
        (
            "High Contrast",
            Color32::from_rgb(10, 11, 13),
            Color32::from_rgb(8, 10, 12),
        ),
    ] {
        h.get_by_role_and_label(Role::Tab, "Properties").click();
        h.run();
        choose(&mut h, name);
        h.get_by_role_and_label(Role::TabPanel, "Properties");
        assert_eq!(h.ctx.global_style().visuals.panel_fill, panel, "{name}");
        assert!(fill(&h, false, panel), "{name} Properties");

        h.get_by_role_and_label(Role::Tab, "Flowsheet").click();
        h.run();
        assert_eq!(h.ctx.global_style().visuals.panel_fill, panel, "{name}");
        assert!(fill(&h, true, canvas), "{name} CAD canvas");
        h.state_mut().editor_mut().selection = None;
        h.get_by_role_and_label(Role::Pane, "Flowsheet canvas")
            .focus();
        h.run();
        key(&mut h, Key::Menu);
        assert!(
            h.get_by_role_and_label(Role::MenuItem, "Add unit here")
                .is_focused()
        );
        key(&mut h, Key::Escape);
        h.state_mut().editor_mut().selection = Some(Selection::Stream(stream));
        h.run();
        let header = h.get_by_role_and_label(Role::ColumnHeader, "A").rect();
        let selection = h.ctx.global_style().visuals.selection.bg_fill;
        assert!(
            h.output().shapes.iter().any(|entry| {
                entry.clip_rect.contains(header.center())
                    && matches!(&entry.shape, Shape::Rect(rect)
                    if rect.fill == selection && rect.rect.height() > 100.0
                        && rect.rect.contains_rect(header))
            }),
            "{name} selected stream column"
        );
    }
    assert_eq!(
        project,
        h.state().editor().to_project().unwrap().to_json().unwrap()
    );
    assert!(!h.state().editor().is_modified());

    let mut storage = LayoutStorage::default();
    eframe::App::save(h.state_mut(), &mut storage);
    let reopened = harness(
        FlowsheetApp::with_demonstration().with_saved_workspace_layout(Some(&storage)),
        egui::Theme::Light,
    );
    assert_eq!(reopened.ctx.theme(), egui::Theme::Dark);
    assert!(fill(&reopened, true, Color32::from_rgb(8, 10, 12)));
}

fn choose_preference(h: &mut Harness<FlowsheetApp>, label: &str, choice: &str) {
    use egui::accesskit::Role;

    dropdown_trigger(h, label).focus();
    h.run();
    key(h, Key::Enter);
    dropdown_trigger(h, label)
        .get_by_role_and_label(Role::ListBoxOption, choice)
        .focus();
    h.run();
    key(h, Key::Enter);
    h.run();
}

fn open_preferences(h: &mut Harness<FlowsheetApp>) {
    key_with_modifiers(h, Key::Comma, Modifiers::COMMAND);
    h.run();
}

#[test]
fn preferences_pages_open_from_file_and_keyboard_and_restore_focus() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Light);
    h.get_by_role_and_label(Role::MenuItem, "File").click();
    h.run();
    let preferences = h.get_by_role_and_label(Role::MenuItem, "Preferences…");
    assert_eq!(
        preferences.accesskit_node().data().keyboard_shortcut(),
        Some("Ctrl+,")
    );
    preferences.focus();
    h.run();
    key(&mut h, Key::Enter);
    let pages = h.get_by_role_and_label(Role::TabList, "Preferences pages");
    assert!(
        pages
            .get_by_role_and_label(Role::Tab, "Appearance")
            .is_focused()
    );
    for page in ["Units and numbers", "Canvas", "Behaviour", "Keyboard"] {
        key(&mut h, Key::ArrowRight);
        let tab = h.get_by_role_and_label(Role::Tab, page);
        assert!(tab.is_focused(), "{page}");
        assert_eq!(tab.accesskit_node().is_selected(), Some(true));
        h.get_by_role_and_label(Role::TabPanel, page);
    }
    key(&mut h, Key::ArrowLeft);
    let behaviour = h.get_by_role_and_label(Role::TabPanel, "Behaviour");
    behaviour.get_by_label("Parallel property sweeps");
    behaviour.get_by_label(
        "Property analysis and phase envelopes evaluate samples serially by default.",
    );
    behaviour.get_by_label("The study setting Concurrent workers controls how many independent study points can run at once.");
    key(&mut h, Key::ArrowRight);
    for shortcut in ["Ctrl+,", "Ctrl+= / Ctrl++", "Ctrl+−", "Ctrl+0", "F2"] {
        h.get_by_role_and_label(Role::TabPanel, "Keyboard")
            .get_by_label(shortcut);
    }
    key(&mut h, Key::Escape);
    assert!(h.query_by_role(Role::Dialog).is_none());
    assert!(h.get_by_role_and_label(Role::MenuItem, "File").is_focused());

    h.get_by_label("Fit view").focus();
    h.run();
    open_preferences(&mut h);
    h.get_by_role_and_label(Role::Dialog, "Preferences");
    key(&mut h, Key::Escape);
    assert!(h.query_by_role(Role::Dialog).is_none());
    assert!(h.get_by_label("Fit view").is_focused());
}

#[test]
fn new_project_restores_menu_and_command_search_openers() {
    use egui::accesskit::Role;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Light);
    open_menu_path(&mut h, &["File"]);
    h.get_by_role_and_label(Role::MenuItem, "New project…")
        .focus();
    h.run();
    key(&mut h, Key::Enter);
    assert!(
        h.get_by_role_and_label(Role::Dialog, "New project")
            .get_by_role_and_label(Role::TextInput, "Filter components")
            .is_focused()
    );
    key(&mut h, Key::Escape);
    assert!(h.get_by_role_and_label(Role::MenuItem, "File").is_focused());

    h.get_by_label("Fit view").focus();
    h.run();
    open_command_search(&mut h);
    search_for(&mut h, "new project");
    key(&mut h, Key::Enter);
    h.run();
    assert!(
        h.get_by_role_and_label(Role::Dialog, "New project")
            .get_by_role_and_label(Role::TextInput, "Filter components")
            .is_focused()
    );
    key(&mut h, Key::Escape);
    assert!(h.get_by_label("Fit view").is_focused());

    // With no initiating widget, the workspace tab is the return target.
    h.ctx.memory_mut(|mem| {
        if let Some(id) = mem.focused() {
            mem.surrender_focus(id);
        }
    });
    open_command_search(&mut h);
    search_for(&mut h, "new project");
    key(&mut h, Key::Enter);
    h.run();
    key(&mut h, Key::Escape);
    assert!(h.get_by_role_and_label(Role::Tab, "Flowsheet").is_focused());
}

#[test]
fn ordered_continuation_controls_are_available_only_for_flowsheet_studies() {
    use egui::accesskit::Role;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Dark);
    open_menu_path(&mut h, &["Tools"]);
    h.get_by_role_and_label(Role::MenuItem, "Sensitivity and case studies…")
        .click();
    h.run();

    h.get_by_label("Run study");
    h.get_by_label("Point timeout (s)");
    h.get_by_label("Ordered continuation").click();
    h.run();
    h.get_by_label("Run study");
    h.get_by_label("Attempt timeout (s)");
    h.get_by_label("Continue with last accepted seed");
    h.get_by_label("Stop the run");

    h.get_by_role_and_label(Role::Dialog, "Sensitivity and case studies")
        .get_by_label("Properties")
        .click();
    h.run();
    h.get_by_label("Run study");
    h.get_by_label("Point timeout (s)");
    assert!(h.query_by_label("Ordered continuation").is_none());
    assert!(h.query_by_label("Stop the run").is_none());
}

#[test]
fn pi_inventory_study_names_and_returns_focus_to_the_tools_menu() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Dark);
    open_menu_path(&mut h, &["Tools"]);
    h.get_by_role_and_label(Role::MenuItem, "PI inventory study…")
        .focus();
    h.run();
    key(&mut h, Key::Enter);
    assert!(
        h.get_by_role_and_label(Role::Dialog, "PI inventory study")
            .get_by_label("Add PI inventory example")
            .is_focused()
    );
    key(&mut h, Key::Enter);
    let study = h.state().editor().inventory_control.unwrap();
    let dialog = h.get_by_role_and_label(Role::Dialog, "PI inventory study");
    let field = dialog.get_by_role_and_label(Role::SpinButton, "Setpoint (mol)");
    assert!(dialog.get_by_label("Step once").is_focused());
    let node = field.accesskit_node();
    assert_eq!(node.data().min_numeric_value(), Some(0.0));
    assert_eq!(
        node.data().max_numeric_value(),
        Some(study.spec().full_scale_inventory_mol.mol())
    );
    h.event(Event::PointerGone);
    h.run();
    check_snapshot(&mut h, "pi_inventory_study_dark");
    key_with_modifiers(&mut h, Key::Tab, Modifiers::SHIFT);
    assert!(
        h.get_by_role_and_label(Role::SpinButton, "Setpoint (mol)")
            .is_focused()
    );
    key(&mut h, Key::Escape);
    assert!(
        h.query_by_role_and_label(Role::Dialog, "PI inventory study")
            .is_none()
    );
    assert!(
        h.get_by_role_and_label(Role::MenuItem, "Tools")
            .is_focused()
    );
}

#[test]
fn appearance_preferences_survive_relaunch_and_can_be_reset() {
    use egui::accesskit::Role;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Light);
    open_preferences(&mut h);
    choose_preference(&mut h, "Theme", "Blueprint");
    choose_preference(&mut h, "Density", "Comfortable");
    choose_preference(&mut h, "Smallest text size", "14 px");
    choose_preference(&mut h, "Interface scale", "150 %");
    assert_eq!(h.ctx.zoom_factor(), 1.5);
    assert_eq!(h.ctx.global_style().spacing.interact_size.y, 28.0);
    assert_eq!(
        h.ctx.global_style().text_styles[&egui::TextStyle::Small].size,
        14.0
    );

    let mut storage = LayoutStorage::default();
    eframe::App::save(h.state_mut(), &mut storage);
    let mut reopened = harness(
        FlowsheetApp::with_demonstration().with_saved_workspace_layout(Some(&storage)),
        egui::Theme::Light,
    );
    assert_eq!(reopened.ctx.zoom_factor(), 1.5);
    assert_eq!(reopened.ctx.theme(), egui::Theme::Dark);
    assert_eq!(reopened.ctx.global_style().spacing.interact_size.y, 28.0);
    assert_eq!(
        reopened.ctx.global_style().text_styles[&egui::TextStyle::Small].size,
        14.0
    );
    open_menu_path(&mut reopened, &["View", "Theme"]);
    reopened
        .get_by_role_and_label(Role::MenuItemRadio, "Follow system")
        .click();
    reopened.run();
    assert_eq!(
        reopened.ctx.options(|options| options.theme_preference),
        egui::ThemePreference::System
    );
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        reopened.input_mut().system_theme = Some(theme);
        reopened.run();
        assert_eq!(reopened.ctx.theme(), theme);
    }
    eframe::App::save(reopened.state_mut(), &mut storage);
    assert!(!storage.0.contains_key("desktop_theme_v1"));

    open_preferences(&mut reopened);
    reopened
        .get_by_role_and_label(Role::Button, "Restore defaults")
        .click();
    reopened.run();
    assert_eq!(reopened.ctx.zoom_factor(), 1.0);
    assert_eq!(reopened.ctx.global_style().spacing.interact_size.y, 22.0);
    assert_eq!(
        reopened.ctx.global_style().text_styles[&egui::TextStyle::Small].size,
        12.0
    );
}

#[test]
fn interface_scale_keeps_canvas_visible_at_two_hundred_percent() {
    use egui::accesskit::Role;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Light);
    open_menu_path(&mut h, &["View", "Interface scale"]);
    h.get_by_role_and_label(Role::MenuItemRadio, "150 %")
        .focus();
    h.run();
    key(&mut h, Key::Enter);
    assert_eq!(h.ctx.zoom_factor(), 1.5);
    key_with_modifiers(&mut h, Key::Equals, Modifiers::COMMAND);
    assert_eq!(h.ctx.zoom_factor(), 2.0);
    h.set_size(WINDOW / 2.0).run();
    let canvas = h.state().editor().canvas_rect;
    assert!(h.ctx.content_rect().contains_rect(canvas), "{canvas:?}");
    assert!(
        canvas.width() >= 240.0 && canvas.height() >= 150.0,
        "{canvas:?}"
    );
    key_with_modifiers(&mut h, Key::Minus, Modifiers::COMMAND);
    assert_eq!(h.ctx.zoom_factor(), 1.5);
    key_with_modifiers(&mut h, Key::Num0, Modifiers::COMMAND);
    assert_eq!(h.ctx.zoom_factor(), 1.0);
}

#[test]
fn behaviour_default_applies_to_new_projects_only() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let mut h = harness(FlowsheetApp::default(), egui::Theme::Dark);
    open_preferences(&mut h);
    h.get_by_role_and_label(Role::Tab, "Behaviour").click();
    h.run();
    h.get_by_role_and_label(Role::CheckBox, "Auto-solve after edits in new projects")
        .click();
    h.run();
    assert!(!h.state().editor().auto_solve);
    let mut storage = LayoutStorage::default();
    eframe::App::save(h.state_mut(), &mut storage);
    let mut reopened = harness(
        FlowsheetApp::default().with_saved_workspace_layout(Some(&storage)),
        egui::Theme::Dark,
    );
    key_with_modifiers(&mut reopened, Key::N, Modifiers::COMMAND);
    reopened.get_by_label("methane").click();
    reopened.run();
    reopened.get_by_label("Choose property package").click();
    reopened.run();
    reopened.get_by_label("PR-BM").click();
    reopened.run();
    reopened.get_by_label("Create").click();
    reopened.step();
    assert!(reopened.state().editor().package.is_some());
    assert!(reopened.state().editor().auto_solve);
    reopened.state_mut().editor_mut().cancel_solve();
    open_preferences(&mut reopened);
    reopened
        .get_by_role_and_label(Role::Tab, "Behaviour")
        .click();
    reopened.run();
    reopened.get_by_label("Restore defaults").click();
    reopened.run();
    assert!(reopened.state().editor().auto_solve);
    assert_eq!(
        reopened
            .get_by_role_and_label(Role::CheckBox, "Auto-solve after edits in new projects")
            .accesskit_node()
            .data()
            .toggled(),
        Some(egui::accesskit::Toggled::False)
    );
}

#[test]
fn snapshot_preferences_at_150_percent_interface_scale() {
    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Light);
    open_preferences(&mut h);
    choose_preference(&mut h, "Interface scale", "150 %");
    h.set_size(WINDOW / 1.5).run();
    check_snapshot(&mut h, "preferences_light_150_percent");
}

fn open_units_preferences(h: &mut Harness<FlowsheetApp>) {
    use egui::accesskit::Role;

    open_preferences(h);
    h.get_by_role_and_label(Role::Tab, "Units and numbers")
        .click();
    h.run();
}

#[test]
fn units_preferences_keep_the_saved_project_set_and_apply_the_default_to_new_projects() {
    use egui_kittest::kittest::NodeT;
    use flowsheet_project::DisplayUnitSet::{ProcessMetric, Si};

    let path = std::env::temp_dir().join(format!("thermo-unit-set-{}.json", std::process::id()));
    let mut app = FlowsheetApp::with_demonstration();
    app.editor_mut().save_to(&path).unwrap();
    let mut h = harness(app, egui::Theme::Light);
    open_units_preferences(&mut h);
    choose_preference(&mut h, "Default unit set for new projects", "SI");
    assert_eq!(h.state().editor().units, ProcessMetric);
    assert!(!h.state().editor().is_modified());

    let mut storage = LayoutStorage::default();
    eframe::App::save(h.state_mut(), &mut storage);
    let mut reopened = harness(
        FlowsheetApp::with_file(path.clone()).with_saved_workspace_layout(Some(&storage)),
        egui::Theme::Light,
    );
    assert_eq!(
        reopened.state().editor().path.as_deref(),
        Some(path.as_path())
    );
    std::fs::remove_file(path).unwrap();
    assert_eq!(reopened.state().editor().units, ProcessMetric);
    key_with_modifiers(&mut reopened, Key::N, Modifiers::COMMAND);
    reopened.get_by_label("methane").click();
    reopened.run();
    reopened.get_by_label("Choose property package").click();
    reopened.run();
    reopened.get_by_label("PR-BM").click();
    reopened.run();
    reopened.get_by_label("Create").click();
    reopened.run();
    assert_eq!(reopened.state().editor().units, Si);

    open_units_preferences(&mut reopened);
    reopened.get_by_label("Restore defaults").focus();
    reopened.run();
    key(&mut reopened, Key::Enter);
    assert_eq!(reopened.state().editor().units, Si);
    assert_eq!(
        dropdown_trigger(&reopened, "Default unit set for new projects")
            .accesskit_node()
            .data()
            .value(),
        Some("Process metric")
    );
}

#[test]
fn units_preferences_apply_to_stream_results_clipboard_and_si_specs() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let mut app = FlowsheetApp::with_demonstration();
    solve_now(&mut app);
    let mut h = harness(app, egui::Theme::Light);
    open_units_preferences(&mut h);
    choose_preference(&mut h, "Decimal separator", "Dot (.)");
    choose_preference(&mut h, "Display unit", "kPa(a)");
    choose_preference(&mut h, "Result table significant figures", "3");
    h.get_by_label("Close").click();
    h.run();
    h.get_by_label("Stream table").click();
    h.run();
    h.get_by_role_and_label(
        Role::GridCell,
        "Stream A, Pressure, 5000 kPa(a). Current result",
    );
    h.get_by_role_and_label(
        Role::GridCell,
        "Stream A, Temperature, 56.9 °C. Current result",
    );

    open_units_preferences(&mut h);
    choose_preference(&mut h, "Quantity", "Temperature");
    choose_preference(&mut h, "Display unit", "K");
    choose_preference(&mut h, "Quantity", "Pressure");
    choose_preference(&mut h, "Display unit", "bar(g)");
    choose_preference(&mut h, "Result table significant figures", "8");
    choose_preference(&mut h, "Decimal separator", "Comma (,)");
    let field = h
        .get_by_role_and_label(Role::SpinButton, "Atmospheric pressure")
        .rect()
        .center();
    click_at(&mut h, field);
    key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
    h.event(Event::Text("98,5".into()));
    key(&mut h, Key::Enter);
    h.get_by_label("Close").click();
    h.run();

    h.get_by_role_and_label(
        Role::GridCell,
        "Stream A, Pressure, 49,015000 bar(g). Current result",
    );
    h.get_by_role_and_label(
        Role::GridCell,
        "Stream A, Temperature, 330,00000 K. Current result",
    );
    h.get_by_role_and_label(Role::Button, "Copy").click();
    h.step();
    assert!(h.output().platform_output.commands.iter().any(|command| {
        matches!(command, egui::OutputCommand::CopyText(text)
            if text.contains("Pressure\tbar(g)\t49,015\t"))
    }));

    let valve = unit_of_kind(&h, UnitKind::Valve);
    let center = to_screen(&h, h.state().editor().layout[&valve]);
    click_at(&mut h, center);
    let field = h
        .get_by_role_and_label(Role::SpinButton, "Outlet pressure")
        .rect()
        .center();
    click_at(&mut h, field);
    key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
    h.event(Event::Text("-0,5".into()));
    key(&mut h, Key::Enter);
    assert_eq!(
        h.state().editor().fs.unit(valve).unwrap().spec,
        UnitSpec::Valve {
            pressure: PressureSpec::OutletPressure(Some(48_500.0))
        }
    );

    open_units_preferences(&mut h);
    let mut storage = LayoutStorage::default();
    eframe::App::save(h.state_mut(), &mut storage);
    let mut reopened = harness(
        FlowsheetApp::with_demonstration().with_saved_workspace_layout(Some(&storage)),
        egui::Theme::Dark,
    );
    open_units_preferences(&mut reopened);
    for (label, selected) in [
        ("Display unit", "bar(g)"),
        ("Decimal separator", "Comma (,)"),
        ("Result table significant figures", "8"),
    ] {
        assert_eq!(
            dropdown_trigger(&reopened, label)
                .accesskit_node()
                .data()
                .value(),
            Some(selected)
        );
    }
    assert_eq!(
        reopened
            .get_by_role_and_label(Role::SpinButton, "Atmospheric pressure")
            .accesskit_node()
            .data()
            .numeric_value(),
        Some(98.5)
    );
    reopened.get_by_label("Restore defaults").focus();
    reopened.run();
    key(&mut reopened, Key::Enter);
    for (label, selected) in [
        ("Display unit", "Use unit set (bar(a))"),
        ("Decimal separator", "Follow system"),
        ("Result table significant figures", "5"),
    ] {
        assert_eq!(
            dropdown_trigger(&reopened, label)
                .accesskit_node()
                .data()
                .value(),
            Some(selected)
        );
    }
    assert_eq!(
        reopened
            .get_by_role_and_label(Role::SpinButton, "Atmospheric pressure")
            .accesskit_node()
            .data()
            .numeric_value(),
        Some(101.325)
    );
}

#[test]
fn units_preferences_controls_fit_in_each_theme() {
    use egui::accesskit::Role;

    for theme in [
        "Light Classic",
        "Dark Classic",
        "Blueprint",
        "Drafting Paper",
        "High Contrast",
    ] {
        let mut h = harness(FlowsheetApp::default(), egui::Theme::Light);
        open_preferences(&mut h);
        choose_preference(&mut h, "Theme", theme);
        h.get_by_role_and_label(Role::Tab, "Units and numbers")
            .click();
        h.run();
        add_unit_overrides(&mut h);
        let viewport = h.ctx.content_rect();
        for label in [
            "Default unit set for new projects",
            "Quantity",
            "Display unit",
            "Decimal separator",
        ] {
            assert!(
                viewport.contains_rect(dropdown_trigger(&h, label).rect()),
                "{theme}: {label}"
            );
        }
        for label in [
            "Clear Temperature override (K)",
            "Clear Pressure override (bar(g))",
            "Clear all overrides",
            "Restore defaults",
        ] {
            assert!(
                viewport.contains_rect(h.get_by_label(label).rect()),
                "{theme}: {label}"
            );
        }
    }
}

#[test]
fn units_preferences_list_and_clear_overrides_without_resetting_other_settings() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Light);
    open_units_preferences(&mut h);
    choose_preference(&mut h, "Default unit set for new projects", "SI");
    choose_preference(&mut h, "Decimal separator", "Comma (,)");
    choose_preference(&mut h, "Result table significant figures", "8");
    h.get_by_role_and_label(Role::SpinButton, "Atmospheric pressure")
        .set_value_accesskit(97.0);
    h.run();
    add_unit_overrides(&mut h);
    h.get_by_label("Close").click();
    h.run();

    open_units_preferences(&mut h);
    let temperature = "Clear Temperature override (K)";
    let pressure = "Clear Pressure override (bar(g))";
    h.get_by_label("Temperature (K)");
    h.get_by_label("Pressure (bar(g))");
    dropdown_trigger(&h, "Display unit").focus();
    h.run();
    key(&mut h, Key::Tab);
    assert!(
        h.get_by_role_and_label(Role::Button, temperature)
            .is_focused()
    );
    key(&mut h, Key::Tab);
    assert!(h.get_by_role_and_label(Role::Button, pressure).is_focused());
    key(&mut h, Key::Enter);
    assert!(h.query_by_label(pressure).is_none());
    h.get_by_label(temperature);

    let assert_settings = |h: &Harness<FlowsheetApp>| {
        for (label, value) in [
            ("Default unit set for new projects", "SI"),
            ("Decimal separator", "Comma (,)"),
            ("Result table significant figures", "8"),
        ] {
            assert_eq!(
                dropdown_trigger(h, label).accesskit_node().data().value(),
                Some(value)
            );
        }
        assert_eq!(
            h.get_by_role_and_label(Role::SpinButton, "Atmospheric pressure")
                .accesskit_node()
                .data()
                .numeric_value(),
            Some(97.0)
        );
    };
    assert_settings(&h);

    choose_preference(&mut h, "Quantity", "Pressure");
    choose_preference(&mut h, "Display unit", "bar(g)");
    h.get_by_label(pressure).focus();
    h.run();
    key(&mut h, Key::Tab);
    assert!(h.get_by_label("Clear all overrides").is_focused());
    key(&mut h, Key::Enter);
    h.get_by_label("No active overrides.");
    assert!(h.query_by_label(temperature).is_none());
    assert!(h.query_by_label(pressure).is_none());
    assert!(dropdown_trigger(&h, "Quantity").is_focused());
    assert_settings(&h);
}

fn add_unit_overrides(h: &mut Harness<FlowsheetApp>) {
    choose_preference(h, "Quantity", "Pressure");
    choose_preference(h, "Display unit", "bar(g)");
    choose_preference(h, "Quantity", "Temperature");
    choose_preference(h, "Display unit", "K");
}

#[test]
fn snapshot_preferences_units_light() {
    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Light);
    open_units_preferences(&mut h);
    add_unit_overrides(&mut h);
    check_snapshot(&mut h, "preferences_units_light");
}

#[test]
fn snapshot_preferences_units_dark() {
    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Dark);
    open_units_preferences(&mut h);
    add_unit_overrides(&mut h);
    check_snapshot(&mut h, "preferences_units_dark");
}

#[test]
fn snapshot_comfortable_density_light() {
    snapshot_comfortable_density(egui::Theme::Light, "demonstration_comfortable_light");
}

#[test]
fn snapshot_comfortable_density_dark() {
    snapshot_comfortable_density(egui::Theme::Dark, "demonstration_comfortable_dark");
}

fn snapshot_comfortable_density(theme: egui::Theme, name: &str) {
    let mut h = harness(FlowsheetApp::with_demonstration(), theme);
    open_preferences(&mut h);
    choose_preference(&mut h, "Density", "Comfortable");
    key(&mut h, Key::Escape);
    h.run();
    let cooler = unit_of_kind(&h, UnitKind::Cooler);
    let center = to_screen(&h, h.state().editor().layout[&cooler]);
    click_at(&mut h, center);
    h.run();
    check_snapshot(&mut h, name);
}

#[test]
fn required_energy_connection_can_be_solved_and_labelled_with_a_utility() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_core::{EnergySourceDuty, ThermalSpec, UnitStatus, UtilityService};
    use flowsheet_project::{CubicVariantChoice, PackageSelection, Project, UtilityAssignment};

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["methane".into()],
        "Energy stream utility test",
    ));
    let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(-140.0, 0.0));
    let heater = ed.add_unit_at(UnitKind::Heater, egui::pos2(0.0, 0.0));
    let product = ed.add_unit_at(UnitKind::Product, egui::pos2(140.0, 0.0));
    let source = ed.add_unit_at(UnitKind::EnergySource, egui::pos2(0.0, -120.0));
    assert!(ed.fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(300.0),
            pressure_pa: Some(5.0e6),
            molar_flow_mol_s: Some(10.0),
        }
    ));
    ed.feeds.insert(feed, vec![1.0]);
    assert!(ed.fs.set_spec(
        heater,
        UnitSpec::HeatExchange {
            thermal: ThermalSpec::EnergyStream,
            pressure_drop_pa: 0.0,
        }
    ));
    assert!(ed.fs.set_spec(
        source,
        UnitSpec::EnergySource {
            duty: EnergySourceDuty::Specified(Some(5_000.0)),
        }
    ));
    let material = ed
        .fs
        .connect(PortRef::new(feed, 0), PortRef::new(heater, 0))
        .unwrap();
    ed.fs
        .connect(PortRef::new(heater, 1), PortRef::new(product, 0))
        .unwrap();
    let heater_port = PortRef::new(heater, 2);
    assert_eq!(ed.fs.unit_status(heater), Some(UnitStatus::Underspecified));
    ed.selection = Some(Selection::Unit(heater));

    let mut h = harness(app, egui::Theme::Dark);
    let connect = h.get_by_role_and_label(Role::Link, "Q: Required · connect energy…");
    connect.focus();
    h.run();
    key(&mut h, Key::Enter);
    h.get_by_role_and_label(Role::Dialog, "Connect energy stream");
    let source_field = dropdown_trigger(&h, "Source outlet");
    assert!(source_field.is_focused());
    key(&mut h, Key::Enter);
    assert!(
        h.query_by_role_and_label(Role::ListBoxOption, "Feed 1 out (material)")
            .is_none()
    );
    key(&mut h, Key::ArrowDown);
    key(&mut h, Key::Enter);
    key(&mut h, Key::Tab);
    key(&mut h, Key::Tab);
    assert!(
        h.get_by_role_and_label(Role::Button, "Connect")
            .is_focused()
    );
    key(&mut h, Key::Enter);

    let ed = h.state().editor();
    let stream = ed.fs.stream_at(heater_port).unwrap();
    let id = stream.id;
    assert_eq!(
        (stream.from, stream.to),
        (PortRef::new(source, 0), heater_port)
    );
    assert_eq!(ed.fs.unit_status(heater), Some(UnitStatus::Ready));
    assert_eq!(ed.selection, Some(Selection::Stream(id)));
    h.get_by_label("Solve (F5)").click();
    h.step();
    finish_solve(&mut h);

    h.get_by_label("Fit view").click();
    h.run();
    let energy_tag = format!("Q{}", id.0);
    h.hover_at(diamond(&h, &energy_tag).center());
    h.run_steps(90);
    let tooltip = h.get_by_role(Role::Tooltip);
    tooltip.get_by_label("✔ Solved");
    tooltip.get_by_label("Duty");
    tooltip.get_by_label("5.00000 kW");
    assert!(tooltip.query_by_label("Molar flow").is_none());

    dropdown_trigger(&h, "Service").click();
    h.run();
    h.get_by_role_and_label(Role::ListBoxOption, "LP steam")
        .click();
    h.run();
    h.get_by_label("Required package · IAPWS-IF97 water and steam");
    h.get_by_label("Assign a profile to evaluate its utility states.");

    let ed = h.state().editor();
    assert_eq!(
        ed.fs.stream(id).unwrap().utility,
        Some(UtilityService::SteamLp)
    );
    assert_eq!(
        ed.results.as_ref().unwrap().energy_streams[&id].duty_w,
        5_000.0
    );
    let project = ed.to_project().unwrap();
    let json = project.to_json().unwrap();
    let saved = Project::from_json(&json).unwrap();
    assert_eq!(
        saved.flowsheet.stream(id).unwrap().utility,
        Some(UtilityService::SteamLp)
    );
    let mut invalid: serde_json::Value = serde_json::from_str(&json).unwrap();
    let record = invalid["streams"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|record| record["id"] == material.0)
        .unwrap();
    record["utility"] = "steam_lp".into();
    assert!(Project::from_json(&invalid.to_string()).is_err());

    h.get_by_label("Energy streams").click();
    h.run();
    h.state_mut().editor_mut().select(None);
    h.run();
    let tag = h.get_by_role_and_label(Role::RowHeader, &energy_tag);
    let node = tag.accesskit_node();
    assert_eq!(node.data().is_selected(), Some(false));
    assert!(node.data().supports_action(egui::accesskit::Action::Click));
    tag.focus();
    h.run();
    key(&mut h, Key::Enter);
    assert_eq!(h.state().editor().selection, Some(Selection::Stream(id)));
    assert_eq!(
        h.get_by_role_and_label(Role::RowHeader, &energy_tag)
            .accesskit_node()
            .data()
            .is_selected(),
        Some(true)
    );
    let results = h.get_by_role_and_label(Role::Table, "Energy stream results");
    results.get_by_label("LP steam");
    for heading in ["From", "To"] {
        results.get_by_role_and_label(Role::ColumnHeader, heading);
    }
    let duty = results.get_by_role_and_label(Role::ColumnHeader, "Duty (kW, + along stream)");
    assert_eq!(
        duty.accesskit_node().data().description(),
        Some("Duty in kW. Positive in the stream direction, from source to destination.")
    );
    assert_eq!(
        results
            .get_by_label("5.0000")
            .accesskit_node()
            .data()
            .description(),
        Some("Specified")
    );
    results.get_by_label_contains("Solved");
    for (figures, expected) in [("3", "5,00"), ("8", "5,0000000")] {
        open_units_preferences(&mut h);
        choose_preference(&mut h, "Decimal separator", "Comma (,)");
        choose_preference(&mut h, "Result table significant figures", figures);
        h.get_by_label("Close").click();
        h.run();
        h.get_by_role_and_label(Role::Table, "Energy stream results")
            .get_by_label(expected);
    }
    h.get_by_label("Copy").focus();
    h.run();
    key(&mut h, Key::Enter);
    feedback_text(&h, "Energy streams copied");

    h.get_by_role_and_label(Role::Button, "Open utilities")
        .focus();
    h.run();
    key(&mut h, Key::Enter);
    let click = |h: &mut Harness<FlowsheetApp>, role, label: &str| {
        h.get_by_role_and_label(role, label).scroll_to_me();
        h.run();
        h.get_by_role_and_label(role, label).click();
        h.run();
    };
    click(
        &mut h,
        Role::DisclosureTriangle,
        "Utility package requirements",
    );
    h.get_by_label("LP, MP and HP steam");
    h.get_by_label("Lemmon standard dry-air equation of state");
    h.get_by_label("ASHRAE RP-1485 humid-air psychrometrics");
    click(
        &mut h,
        Role::DisclosureTriangle,
        "Utility package requirements",
    );

    click(&mut h, Role::Button, "New profile");
    h.get_by_label("Profile inputs");
    h.get_by_label("Supply state");
    h.get_by_label("Return state");
    click(&mut h, Role::TextInput, "Profile name");
    h.event(Event::Text("Site steam".into()));
    h.run();
    dropdown_trigger(&h, "Profile service").scroll_to_me();
    h.run();
    dropdown_trigger(&h, "Profile service").click();
    h.run();
    h.get_by_role_and_label(Role::ListBoxOption, "LP steam")
        .click();
    h.run();
    dropdown_trigger(&h, "Supply condition").click_accesskit();
    h.run();
    h.get_by_role_and_label(Role::ListBoxOption, "Wet steam (specified quality)")
        .click_accesskit();
    h.run();
    click(&mut h, Role::Button, "Save profile");
    h.get_by_label("Supply absolute pressure is required.");
    h.get_by_label("Supply quality is required.");
    h.get_by_label("Return absolute pressure is required.");
    assert!(
        h.get_by_role_and_label(Role::TextInput, "Supply absolute pressure (bar(a))")
            .is_focused()
    );
    assert_eq!(
        h.get_by_role_and_label(Role::TextInput, "Profile name")
            .accesskit_node()
            .data()
            .value(),
        Some("Site steam")
    );
    assert!(h.state().editor().utilities.profiles().next().is_none());
    for (field, value) in [
        ("Supply absolute pressure (bar(a))", "300000 Pa"),
        ("Return absolute pressure (bar(a))", "150000 Pa"),
        ("Supply quality (kg vapor/kg steam)", "1"),
    ] {
        click(&mut h, Role::TextInput, field);
        h.event(Event::Text(value.into()));
        h.run();
    }
    click(&mut h, Role::Button, "Save profile");
    h.get_by_label("Supply quality must be greater than 0 and less than 1.");
    let quality = h.get_by_role_and_label(Role::TextInput, "Supply quality (kg vapor/kg steam)");
    assert!(quality.is_focused());
    key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
    h.event(Event::Text("0,9".into()));
    h.run();
    click(
        &mut h,
        Role::CheckBox,
        "Use as project default for this service",
    );
    click(&mut h, Role::Button, "Save profile");
    let ed = h.state().editor();
    let profile = ed.utilities.default_for(UtilityService::SteamLp).unwrap();
    assert_eq!(ed.utilities.effective_profile(&ed.fs, id), Some(profile));
    let delete = h.get_by_role_and_label(Role::Button, "Delete Site steam");
    assert!(delete.accesskit_node().is_disabled());
    assert!(
        delete
            .accesskit_node()
            .data()
            .description()
            .unwrap()
            .contains("Change that stream's profile first")
    );

    click(&mut h, Role::Tab, "Flowsheet");
    let results = h.get_by_role_and_label(Role::Table, "Energy stream results");
    results.get_by_label("Site steam");
    results.get_by_label("5,0000000");
    results.get_by_label_contains("Solved");
    h.get_by_label("Utility results");
    h.get_by_label("Quality (kg vapor/kg fluid)");
    h.get_by_label_contains("Utility mass rate ·");
    h.get_by_label("Absolute pressure (bar(a))");
    assert_eq!(
        h.get_by_label("3,0000000")
            .accesskit_node()
            .data()
            .description(),
        Some("Specified")
    );
    assert_eq!(
        h.get_by_label("0,90000000")
            .accesskit_node()
            .data()
            .description(),
        Some("Specified")
    );
    for (figures, pressure) in [("3", "3,00"), ("8", "3,0000000")] {
        open_units_preferences(&mut h);
        choose_preference(&mut h, "Result table significant figures", figures);
        h.get_by_label("Close").click();
        h.run();
        h.get_by_label(pressure);
    }
    dropdown_trigger(&h, "Utility profile").scroll_to_me();
    h.run();
    dropdown_trigger(&h, "Utility profile").click();
    h.run();
    h.get_by_role_and_label(Role::ListBoxOption, "Site steam")
        .click();
    h.run();
    let ed = h.state().editor();
    assert_eq!(
        ed.utilities.assignment(id),
        UtilityAssignment::Profile(profile)
    );
    // A profile may no longer agree with the stream service when an action
    // is submitted. The catalog rejection reaches the shared error strip.
    h.state_mut()
        .editor_mut()
        .fs
        .set_stream_utility(id, Some(UtilityService::SteamMp));
    h.run();
    dropdown_trigger(&h, "Service").click_accesskit();
    h.run();
    h.get_by_role_and_label(Role::ListBoxOption, "MP steam")
        .click_accesskit();
    h.run();
    let message = "clear the explicit utility profile before changing the service";
    feedback_text(&h, message);
    let error = h.get(By::new().role(Role::Status).label_contains("Error."));
    assert!(
        error
            .accesskit_node()
            .data()
            .label()
            .unwrap()
            .contains(message)
    );
    assert_eq!(
        error.accesskit_node().data().live(),
        Some(egui::accesskit::Live::Assertive)
    );
    h.get_by_role_and_label(
        Role::Button,
        &format!("Dismiss feedback for {id} utility service"),
    )
    .click_accesskit();
    h.state_mut()
        .editor_mut()
        .fs
        .set_stream_utility(id, Some(UtilityService::SteamLp));
    h.run();
    let path = std::env::temp_dir().join(format!(
        "thermo-utility-profile-{}.json",
        std::process::id()
    ));
    let ed = h.state_mut().editor_mut();
    ed.save_to(&path).unwrap();
    assert!(!ed.is_modified());
    let reopened = Project::load(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(reopened.utilities, ed.utilities);
    dropdown_trigger(&h, "Utility profile").click();
    h.run();
    h.get_by_role_and_label(Role::ListBoxOption, "No profile")
        .click();
    h.run();
    assert!(h.state().editor().is_modified());
    click(&mut h, Role::Tab, "Properties");
    click(&mut h, Role::Button, "Delete Site steam");
    assert!(h.state().editor().utilities.profiles().next().is_none());
    click(&mut h, Role::Button, "New profile");
    dropdown_trigger(&h, "Profile service").click_accesskit();
    h.run();
    h.get_by_role_and_label(Role::ListBoxOption, "Humid air")
        .click_accesskit();
    h.run();
    dropdown_trigger(&h, "Return condition").click_accesskit();
    h.run();
    h.get_by_role_and_label(
        Role::ListBoxOption,
        "Equilibrium cooling at supply pressure",
    )
    .click_accesskit();
    h.run();
    h.get_by_label(
        "Return pressure comes from the supply. Return humidity and any condensate are calculated.",
    );
    assert!(
        h.get_by_role_and_label(Role::TextInput, "Return dry-bulb temperature (°C)")
            .accesskit_node()
            .data()
            .is_required()
    );
    assert!(
        h.query_by_role_and_label(
            Role::TextInput,
            "Return humidity ratio (kg water/kg dry air)"
        )
        .is_none()
    );
    click(&mut h, Role::Button, "Cancel");
    click(&mut h, Role::Tab, "Flowsheet");

    // The energy stream comes from a working source, but its receiving unit fails.
    h.state_mut().editor_mut().fs.set_spec(
        heater,
        UnitSpec::HeatExchange {
            thermal: ThermalSpec::EnergyStream,
            pressure_drop_pa: 6.0e6,
        },
    );
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    let ed = h.state().editor();
    let failure = ed.failure.as_ref().unwrap();
    assert_eq!(failure.unit, Some(heater));
    assert_eq!(
        ed.results.as_ref().unwrap().energy_streams[&id].duty_w,
        5_000.0
    );
    let reason = failure.message.clone();
    h.get_by_role_and_label(Role::Label, "✖ Failed");
    h.get_by_label(&reason);
    assert!(h.query_by_label("Duty (positive along stream)").is_none());
    assert!(h.query_by_label("Utility results").is_none());
    let results = h.get_by_role_and_label(Role::Table, "Energy stream results");
    results.get_by_label(&format!("Failed. {reason}"));
    assert!(results.query_by_label("5,0000000").is_none());
    h.get_by_label("Fit view").click();
    h.run();
    h.hover_at(diamond(&h, &energy_tag).center());
    h.run_steps(90);
    let tooltip = h.get_by_role(Role::Tooltip);
    tooltip.get_by_label("✖ Failed");
    tooltip.get_by_label(&reason);
    assert!(tooltip.query_by_label("Duty").is_none());
    let canvas = h.get_by_role_and_label(Role::Pane, "Flowsheet canvas");
    assert_eq!(
        canvas.accesskit_node().data().description(),
        Some(format!("{energy_tag}. Failed. {reason}").as_str()),
    );
    h.get_by_role_and_label(Role::Button, "Copy").click();
    h.step();
    assert!(h.output().platform_output.commands.iter().any(|command| {
        matches!(command, egui::OutputCommand::CopyText(text)
            if text.contains(&format!("\t\tFailed\t{reason}\n")))
    }));
}

#[test]
fn pressure_overlay_shows_current_absolute_pressure_and_stale_status() {
    use egui::accesskit::{Live, Role};
    use egui_kittest::kittest::NodeT;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Dark);
    open_menu_path(&mut h, &["View", "Stream overlay"]);
    h.get_by_role_and_label(Role::MenuItemRadio, "Pressure overlay")
        .click();
    h.run();
    h.get_by_label("No current pressures (bar(a))");

    h.get_by_label("Solve (F5)").click();
    h.step();
    finish_solve(&mut h);
    let project = h.state().editor().to_project().unwrap().to_json().unwrap();
    h.get_by_label("50.0000 bar(a)");

    let last_unit = *h.state().editor().fs.flow_order().last().unwrap();
    h.state_mut()
        .editor_mut()
        .select(Some(Selection::Unit(last_unit)));
    h.run();
    h.get_by_role_and_label(Role::Pane, "Flowsheet canvas")
        .focus();
    h.run();
    key(&mut h, Key::Tab);
    h.get_by_role_and_label(Role::Label, "A · 50.0000 bar(a) · Solved");
    let reading = h.get_by_role_and_label(Role::Status, "A. Pressure. 50.0000 bar(a) · Solved");
    assert_eq!(reading.accesskit_node().data().live(), Some(Live::Polite));
    assert_eq!(
        project,
        h.state().editor().to_project().unwrap().to_json().unwrap()
    );
    switch_to_si(&mut h);
    h.get_by_role_and_label(Role::Label, "A · 5.0000e6 Pa(a) · Solved");
    h.get_by_role_and_label(Role::Pane, "Flowsheet canvas")
        .focus();
    h.run();
    key(&mut h, Key::Tab);
    h.get_by_label_contains("B. Pressure.");

    let valve = unit_of_kind(&h, UnitKind::Valve);
    h.state_mut().editor_mut().selection = Some(Selection::Stream(StreamId(5)));
    h.run();
    h.state_mut().editor_mut().fs.set_spec(
        valve,
        UnitSpec::Valve {
            pressure: PressureSpec::OutletPressure(Some(6.0e6)),
        },
    );
    h.run();
    h.get_by_role_and_label(Role::Label, "S5 · Stale (recalculate)");
    h.get_by_role_and_label(Role::Status, "S5. Pressure. Stale (recalculate)");
    h.get_by_role_and_label(Role::Button, "Drafting view")
        .click();
    h.run();
    assert!(h.query_by_label("Pressure overlay").is_none());
}

#[test]
fn specified_inputs_overlay_marks_feeds_and_units_and_remembers_the_toggle() {
    use egui::accesskit::{Role, Toggled};
    use egui_kittest::kittest::NodeT;
    use engineering_desktop_style::theme::{ThemePreset, ValueRole};

    let legend = "Outline marks feeds and units with specified inputs";
    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Light);
    let project = h.state().editor().to_project().unwrap();
    assert!(h.query_by_label(legend).is_none());
    open_menu_path(&mut h, &["View"]);
    let toggle = h.get_by_role_and_label(Role::MenuItemCheckBox, "Specified inputs");
    assert_eq!(
        toggle.accesskit_node().data().toggled(),
        Some(Toggled::False)
    );
    toggle.focus();
    h.run();
    key(&mut h, Key::Enter);
    h.get_by_label(legend);

    let (feed, feed_stream) = {
        let fs = &h.state().editor().fs;
        let feed = fs
            .units()
            .find(|unit| unit.kind == UnitKind::Feed)
            .unwrap()
            .id;
        let feed_stream = fs
            .material_streams()
            .find(|stream| stream.from.unit == feed)
            .unwrap()
            .id;
        (feed, feed_stream)
    };
    let cooler = unit_of_kind(&h, UnitKind::Cooler);
    let separator = unit_of_kind(&h, UnitKind::Separator);
    let mixer = unit_of_kind(&h, UnitKind::Mixer);
    for (item, outlined) in [
        (Selection::Unit(feed), true),
        (Selection::Unit(cooler), true),
        (Selection::Unit(separator), true),
        (Selection::Unit(mixer), false),
        (Selection::Stream(feed_stream), false),
    ] {
        h.state_mut().editor_mut().select(Some(item));
        h.run();
        assert_eq!(
            h.query_by_label_contains("Has specified inputs").is_some(),
            outlined
        );
    }

    open_menu_path(&mut h, &["View", "Stream overlay"]);
    h.get_by_role_and_label(Role::MenuItemRadio, "Pressure overlay")
        .click_accesskit();
    h.run();
    h.get_by_label("No current pressures (bar(a))");
    h.get_by_label(legend);
    h.get_by_role_and_label(Role::Button, "Drafting view")
        .click();
    h.run();
    h.get_by_label(legend);
    assert_eq!(h.state().editor().to_project().unwrap(), project);
    h.state_mut().editor_mut().select(None);
    h.event(Event::PointerGone);
    h.run();
    for tag in ["A", "B", "mix", "cool", "S5", "S6", "S7"] {
        diamond(&h, tag);
    }
    check_snapshot(&mut h, "specified_inputs_overlay_light");

    let mut storage = LayoutStorage::default();
    eframe::App::save(h.state_mut(), &mut storage);
    let mut reopened = harness(
        FlowsheetApp::with_demonstration().with_saved_workspace_layout(Some(&storage)),
        egui::Theme::Light,
    );
    reopened.get_by_label(legend);
    open_command_search(&mut reopened);
    search_for(&mut reopened, "Specified inputs");
    reopened.get_by_role_and_label(Role::ListItem, "Specified inputs");
    key(&mut reopened, Key::Enter);
    assert!(reopened.query_by_label(legend).is_none());

    for theme in ThemePreset::ALL {
        ThemePreset::save(Some(theme), &mut storage);
        let themed = harness(
            FlowsheetApp::with_demonstration().with_saved_workspace_layout(Some(&storage)),
            theme.base(),
        );
        themed.get_by_label(legend);
        let mut visuals = if theme.base() == egui::Theme::Light {
            egui::Visuals::light()
        } else {
            egui::Visuals::dark()
        };
        let specified = theme
            .style(&mut visuals)
            .value_colors(ValueRole::Specified)
            .border;
        let canvas = themed.state().editor().canvas_rect;
        let outlines = themed.output().shapes.iter().filter(|entry| {
            entry.clip_rect == canvas
                && matches!(&entry.shape, egui::Shape::Rect(rect) if rect.stroke.color == specified)
        }).count();
        assert_eq!(outlines, 5, "{theme:?}");
    }
}

#[test]
fn snapshot_specified_inputs_overlay_dark() {
    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Dark);
    open_menu_path(&mut h, &["View"]);
    h.get_by_role_and_label(egui::accesskit::Role::MenuItemCheckBox, "Specified inputs")
        .click_accesskit();
    h.event(Event::PointerGone);
    h.run();
    check_snapshot(&mut h, "specified_inputs_overlay_dark");
}

#[test]
fn stream_overlays_show_current_values_and_keep_project_data_unchanged() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::By;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Light);
    let open = |h: &mut Harness<FlowsheetApp>, label| {
        open_menu_path(h, &["View", "Stream overlay"]);
        h.get_by_role_and_label(Role::MenuItemRadio, label).click();
        h.run();
    };
    let drafting = "Drafting view";
    let temperature = "Temperature overlay";
    let phase = "Phase overlay";
    let canvas_text = |h: &Harness<FlowsheetApp>, label: &str| {
        h.output().shapes.iter().any(|entry| {
            entry.clip_rect == h.state().editor().canvas_rect
                && matches!(&entry.shape, egui::Shape::Text(t) if t.galley.text() == label)
        })
    };

    assert!(h.query_by_label(drafting).is_none());
    // Enter the View menu and select Temperature without using the pointer.
    key(&mut h, Key::Tab);
    key(&mut h, Key::ArrowRight);
    key(&mut h, Key::ArrowRight);
    key(&mut h, Key::Enter);
    for _ in 0..5 {
        key(&mut h, Key::ArrowDown);
    }
    key(&mut h, Key::ArrowRight);
    key(&mut h, Key::ArrowDown);
    assert!(
        h.get_by_role_and_label(Role::MenuItemRadio, temperature)
            .is_focused()
    );
    key(&mut h, Key::Enter);
    h.get_by_label("No current temperatures (°C)");
    assert!(canvas_text(&h, "?"));

    h.get_by_label("Solve (F5)").click();
    h.step();
    finish_solve(&mut h);
    h.get_by_label("76.8500 °C");
    let project = h.state().editor().to_project().unwrap().to_json().unwrap();
    let feed = diamond(&h, "A").center();
    click_at(&mut h, feed);
    h.get_by_role_and_label(Role::Label, "A · 56.8500 °C · Solved");
    h.get_by_role_and_label(Role::Button, drafting).click();
    h.run();
    assert!(h.query_by_label(temperature).is_none());
    assert_eq!(
        h.state().editor().selection,
        Some(Selection::Stream(StreamId(1)))
    );

    open(&mut h, phase);
    assert!(canvas_text(&h, "M"));
    let expanded = straight_stream_midpoint(&h, StreamId(5));
    click_at(&mut h, expanded);
    h.get_by_role_and_label(Role::Label, "S5 · Mixed phase · Solved");
    assert_eq!(
        h.state().editor().to_project().unwrap().to_json().unwrap(),
        project
    );
    assert!(!h.state().editor().is_solving());
    h.get_by_role_and_label(Role::Button, drafting).focus();
    h.run();
    key(&mut h, Key::Enter);
    assert!(h.query_by_label(phase).is_none());
    assert_eq!(
        h.state().editor().selection,
        Some(Selection::Stream(StreamId(5)))
    );

    open(&mut h, temperature);
    switch_to_si(&mut h);
    h.get_by_label("350.000 K");
    h.get(By::new().role(Role::Label).label_contains(" K · Solved"));
    open(&mut h, phase);
    zoom_to_separator(&mut h);
    assert!((h.state().editor().viewport.zoom - 1.0).abs() < 1e-5);
    h.get_by_label("S5 · Mixed phase · Solved");
    h.get_by_label("Fit view").click();
    h.set_size(vec2(800.0, 500.0)).run();
    for label in [
        drafting,
        phase,
        "Vapor",
        "Liquid",
        "Mixed phase",
        "Supercritical",
    ] {
        let rect = h.get_by_label(label).rect();
        assert!(
            h.ctx.content_rect().contains_rect(rect),
            "{label} at {rect:?}"
        );
    }

    let valve = unit_of_kind(&h, UnitKind::Valve);
    h.state_mut().editor_mut().fs.set_spec(
        valve,
        UnitSpec::Valve {
            pressure: PressureSpec::OutletPressure(Some(6.0e6)),
        },
    );
    h.run();
    h.get_by_label("S5 · Stale (recalculate)");
    assert!(canvas_text(&h, "--"));
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    h.get_by_label("S5 · Failed");
    h.get_by_label("✖ Latest flowsheet solve failed. See Messages.");
    assert!(canvas_text(&h, "✖"));
    h.state_mut().editor_mut().selection = Some(Selection::Stream(StreamId(1)));
    h.run();
    h.get_by_label("A · Supercritical · Solved");
}

#[test]
fn stream_readout_follows_result_status_and_display_units() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use thermo_desktop::units::{Quantity, format_quantity};

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Dark);
    let hover_expand = |h: &mut Harness<FlowsheetApp>| {
        h.hover_at(straight_stream_midpoint(h, StreamId(5)));
        h.run_steps(90);
    };
    let assert_readout = |h: &Harness<FlowsheetApp>, status, values: bool| {
        let tooltip = h.get_by_role(Role::Tooltip);
        tooltip.get_by_label("S5");
        tooltip.get_by_label("expand");
        tooltip.get_by_label(status);
        for label in ["Temperature", "Pressure", "Molar flow"] {
            assert_eq!(tooltip.query_by_label(label).is_some(), values, "{label}");
        }
        assert!(tooltip.query_by_label("Duty").is_none());
    };
    hover_expand(&mut h);
    assert_readout(&h, "? Unavailable", false);

    key(&mut h, Key::F5);
    finish_solve(&mut h);
    hover_expand(&mut h);
    assert_readout(&h, "✔ Solved", true);
    let ed = h.state().editor();
    let result = &ed.results.as_ref().unwrap().streams[&StreamId(5)];
    let state = result.state.as_ref().unwrap();
    let quantities = [
        (Quantity::Temperature, state.temperature_k),
        (Quantity::Pressure, state.pressure_pa),
        (Quantity::MolarFlow, result.molar_flow_mol_s),
    ];
    for (quantity, value) in quantities {
        h.get_by_role(Role::Tooltip)
            .get_by_label(&format_quantity(ed.units, quantity, value));
    }

    // Hover the process line beside the diamond, then travel to the stream
    // from the keyboard with the pointer removed.
    let stream = h.state().editor().fs.stream(StreamId(5)).unwrap();
    let ed = h.state().editor();
    let from = ed.fs.unit(stream.from.unit).unwrap();
    let to = ed.fs.unit(stream.to.unit).unwrap();
    let route = stream_route(
        port_pos(from.kind, ed.layout[&from.id], stream.from.port),
        port_exit(from.kind, stream.from.port),
        port_pos(to.kind, ed.layout[&to.id], stream.to.port),
    );
    let line = route
        .windows(2)
        .max_by(|a, b| a[0].distance_sq(a[1]).total_cmp(&b[0].distance_sq(b[1])))
        .unwrap();
    let at = to_screen(&h, line[0].lerp(line[1], 0.25));
    assert!(!diamond(&h, "S5").contains(at));
    h.hover_at(at);
    h.run_steps(90);
    assert_readout(&h, "✔ Solved", true);

    switch_to_si(&mut h);
    hover_expand(&mut h);
    let ed = h.state().editor();
    for (quantity, value) in quantities {
        h.get_by_role(Role::Tooltip)
            .get_by_label(&format_quantity(ed.units, quantity, value));
    }
    let previous = straight_stream_midpoint(&h, StreamId(4));
    click_at(&mut h, previous);
    h.event(Event::PointerGone);
    key(&mut h, Key::Tab);
    assert_eq!(
        h.state().editor().selection,
        Some(Selection::Stream(StreamId(5)))
    );
    let canvas = h.get_by_role_and_label(Role::Pane, "Flowsheet canvas");
    let description = canvas.accesskit_node().data().description().unwrap();
    assert!(description.starts_with("S5 · expand. Solved. Temperature "));
    assert!(description.contains("Pressure"));
    assert!(description.contains("Molar flow"));
    assert!(h.query_by_role(Role::Tooltip).is_none());

    let valve = unit_of_kind(&h, UnitKind::Valve);
    h.state_mut().editor_mut().fs.set_spec(
        valve,
        UnitSpec::Valve {
            pressure: PressureSpec::OutletPressure(Some(6.0e6)),
        },
    );
    h.run();
    hover_expand(&mut h);
    assert_readout(&h, "-- Stale (recalculate)", false);
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    hover_expand(&mut h);
    assert_readout(&h, "✖ Failed", false);
    let reason = &h.state().editor().failure.as_ref().unwrap().message;
    h.get_by_role(Role::Tooltip).get_by_label(reason);
    let canvas = h.get_by_role_and_label(Role::Pane, "Flowsheet canvas");
    let description = canvas.accesskit_node().data().description().unwrap();
    assert_eq!(description, format!("S5 · expand. Failed. {reason}"));

    let at = straight_stream_midpoint(&h, StreamId(5));
    right_click_at(&mut h, at);
    h.get_by_role_and_label(Role::Menu, "Stream context menu");
    assert!(h.query_by_role(Role::Tooltip).is_none());
}

#[test]
fn snapshot_solved_stream_readout_dark() {
    let mut app = FlowsheetApp::with_demonstration();
    solve_now(&mut app);
    let mut h = harness(app, egui::Theme::Dark);
    let at = diamond(&h, "S5").center();
    h.hover_at(at);
    h.run_steps(90);
    h.get_by_role(egui::accesskit::Role::Tooltip)
        .get_by_label("✔ Solved");
    check_snapshot(&mut h, "stream_readout_dark");
}

#[test]
fn solved_separator_diamonds_keep_full_names_available() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let mut app = FlowsheetApp::with_demonstration();
    solve_now(&mut app);
    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_label("Fit view").click();
    h.run();
    let fit = h.state().editor().viewport.zoom;
    assert!(fit < 1.0);
    for tag in ["A", "B", "mix", "cool", "S5", "S6", "S7"] {
        diamond(&h, tag);
        assert!(canvas_text_size(&h, tag).is_some_and(|size| size >= 12.0));
    }
    for unit in h.state().editor().fs.units() {
        assert!(canvas_text_size(&h, &unit.name).is_some_and(|size| size >= 12.0));
    }

    zoom_to_separator(&mut h);
    assert!((h.state().editor().viewport.zoom - 1.0).abs() < 1e-5);
    for (id, tag, name) in [
        (StreamId(6), "S6", "separator_vapor"),
        (StreamId(7), "S7", "separator_liquid"),
    ] {
        assert!(canvas_text_size(&h, tag).is_some_and(|size| size >= 12.0));
        let position = diamond(&h, tag).center();
        h.hover_at(position);
        h.run_steps(90);
        h.get_by_role(Role::Tooltip).get_by_label(name);
        click_at(&mut h, position);
        assert_eq!(h.state().editor().selection, Some(Selection::Stream(id)));
        assert_eq!(
            h.get_by_role_and_label(Role::TextInput, "Stream")
                .accesskit_node()
                .data()
                .value(),
            Some(name)
        );
        h.get_by_label(&format!("{tag} · {name}"));
    }

    let separator = unit_of_kind(&h, UnitKind::Separator);
    h.state_mut()
        .editor_mut()
        .select(Some(Selection::Unit(separator)));
    h.run();
    h.get_by_role_and_label(Role::Group, "S6 · separator_vapor");
    let vapor = h.get_by_role_and_label(Role::Link, "S6 · separator_vapor");
    vapor.focus();
    h.run();
    key(&mut h, Key::Enter);
    assert_eq!(
        h.state().editor().selection,
        Some(Selection::Stream(StreamId(6)))
    );
    h.get_by_label("S6 · separator_vapor");

    h.get_by_label("Stream table").click();
    h.run();
    let ed = h.state_mut().editor_mut();
    let tsv = thermo_desktop::panels::stream_table_tsv(ed);
    let project =
        flowsheet_project::Project::from_json(&ed.to_project().unwrap().to_json().unwrap())
            .unwrap();
    for (id, name, label) in [
        (StreamId(6), "separator_vapor", "S6 · separator_vapor"),
        (StreamId(7), "separator_liquid", "S7 · separator_liquid"),
    ] {
        assert!(
            tsv.lines()
                .next()
                .unwrap()
                .split('\t')
                .any(|cell| cell == label)
        );
        assert_eq!(project.flowsheet.stream(id).unwrap().name, name);
        h.get_by_role_and_label(Role::ColumnHeader, label);
    }
}

fn canvas_text_size(h: &Harness<FlowsheetApp>, label: &str) -> Option<f32> {
    h.output().shapes.iter().find_map(|entry| {
        if entry.clip_rect == h.state().editor().canvas_rect
            && let egui::Shape::Text(text) = &entry.shape
            && text.galley.text() == label
        {
            return Some(text.galley.job.sections[0].format.font_id.size);
        }
        None
    })
}

#[test]
fn crowded_unit_names_defer_to_hover_and_keyboard_focus_in_each_theme() {
    use egui::accesskit::Role;

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(100.0, 100.0));
    ed.add_unit_at(UnitKind::Product, egui::pos2(100.0, 150.0));
    ed.select(None);
    ed.fit_requested = false;
    ed.viewport.zoom = thermo_desktop::view::ZOOM_RANGE.0;
    let mut h = harness(app, egui::Theme::Light);
    for theme in [
        "Light Classic",
        "Dark Classic",
        "Blueprint",
        "Drafting Paper",
        "High Contrast",
    ] {
        open_menu_path(&mut h, &["View", "Theme"]);
        h.get_by_role_and_label(Role::MenuItemRadio, theme).click();
        h.run();
        assert_eq!(canvas_text_size(&h, "Feed 1"), None, "{theme}");
        assert!(
            canvas_text_size(&h, "Product 1").is_some_and(|size| size >= 12.0),
            "{theme}"
        );
        let at = to_screen(&h, h.state().editor().layout[&feed]);
        h.hover_at(at);
        h.run_steps(90);
        h.get_by_role(Role::Tooltip).get_by_label("Feed 1");
        h.event(Event::PointerGone);
        h.get_by_role_and_label(Role::Pane, "Flowsheet canvas")
            .focus();
        h.run();
        key(&mut h, Key::Tab);
        assert_eq!(
            h.state().editor().selection,
            Some(Selection::Unit(feed)),
            "{theme}"
        );
        assert!(
            canvas_text_size(&h, "Feed 1").is_some_and(|size| size >= 12.0),
            "{theme}"
        );
        key(&mut h, Key::Escape);
    }
}

#[test]
fn dense_stream_diamonds_are_distinct_and_clear_of_routes() {
    use egui::accesskit::Role;

    let mut h = harness(dense_streams(), egui::Theme::Dark);
    let ed = h.state().editor();
    let routes: Vec<_> = ed
        .fs
        .streams()
        .map(|stream| [nozzle(&h, stream.from), nozzle(&h, stream.to)])
        .collect();
    let mut others = Vec::<egui::Rect>::new();
    let mut deferred = None;
    for id in 1..=5 {
        let Some(rect) = diamond_bounds(&h, &format!("S{id}")) else {
            deferred = Some(StreamId(id));
            continue;
        };
        assert!(others.iter().all(|other| !other.intersects(rect)));
        assert!(routes.iter().all(|route| !line_crosses_rect(route, rect)));
        for unit in h.state().editor().fs.units() {
            let world = unit_block_rect(unit, h.state().editor().layout[&unit.id]);
            let block =
                egui::Rect::from_min_max(to_screen(&h, world.min), to_screen(&h, world.max));
            assert!(!block.intersects(rect));
        }
        others.push(rect);
        click_at(&mut h, rect.center());
        assert_eq!(
            h.state().editor().selection,
            Some(Selection::Stream(StreamId(id)))
        );
    }
    assert!(!others.is_empty());
    let id = deferred.expect("some readable diamonds do not fit at this zoom");
    let stream = h.state().editor().fs.stream(id).unwrap();
    let name = stream.name.clone();
    let at = straight_stream_midpoint(&h, id);
    h.hover_at(at);
    h.run_steps(90);
    h.get_by_role(Role::Tooltip).get_by_label(&name);
    h.event(Event::PointerGone);
    h.state_mut().editor_mut().select(None);
    h.get_by_role_and_label(Role::Pane, "Flowsheet canvas")
        .focus();
    h.run();
    for _ in 0..15 {
        key(&mut h, Key::Tab);
        if h.state().editor().selection == Some(Selection::Stream(id)) {
            break;
        }
    }
    assert_eq!(h.state().editor().selection, Some(Selection::Stream(id)));
    assert!(canvas_text_size(&h, &name).is_some_and(|size| size >= 12.0));
}

#[test]
fn local_catalog_failures_keep_builtin_components_available() {
    use std::{fs, process::Command};

    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_project::{PackageChoice, PackageSelection, Project};

    const SCENARIO: &str = "THERMO_UI_TEST_CATALOG_SCENARIO";
    const LOCAL_ID: &str = "aspen:test-methane";
    let built_in = PackageSelection::zero_interactions(
        PackageChoice::PengRobinson,
        vec!["methane".into()],
        "test",
    );
    let imported = PackageSelection::zero_interactions(
        PackageChoice::PengRobinson,
        vec![LOCAL_ID.into(), "aspen:another-missing-id".into()],
        "test",
    );
    if let Ok(case) = std::env::var(SCENARIO) {
        let mut h = harness(FlowsheetApp::default(), egui::Theme::Light);
        h.get_by_label("New").click();
        h.run();
        h.get_by_role_and_label(Role::Link, "Configure local catalog");
        match case.as_str() {
            "absent" => {
                h.get_by_label_contains("No local catalog configured. Built-in data is active.");
            }
            "repaired" => {
                h.get_by_label_contains("Local catalog test loaded from");
                h.get_by_label_contains("Restart to pick up changes");
                let check_local_row = |h: &mut Harness<FlowsheetApp>| {
                    for query in ["calibration tracer", "CH4", LOCAL_ID, "Local Aspen catalog"] {
                        h.get_by_role_and_label(Role::TextInput, "Filter components")
                            .focus();
                        h.run();
                        key_with_modifiers(h, Key::A, Modifiers::COMMAND);
                        h.event(Event::Text(query.into()));
                        h.run();
                        let row = h.get_by_role_and_label(Role::Button, LOCAL_ID);
                        let node = row.accesskit_node();
                        let description = node.data().description().unwrap();
                        for label in [
                            "Imported calibration tracer",
                            "CH₄",
                            LOCAL_ID,
                            "Local Aspen catalog",
                        ] {
                            assert!(description.contains(label), "{query}: {description}");
                        }
                    }
                };
                check_local_row(&mut h);
                h.get_by_label(LOCAL_ID).click();
                h.run();
                h.get_by_label("Remove Imported calibration tracer");

                let mut local = FlowsheetApp::default();
                local
                    .editor_mut()
                    .new_project(PackageSelection::zero_interactions(
                        PackageChoice::PengRobinson,
                        vec![LOCAL_ID.into()],
                        "test",
                    ));
                let mut local = harness(local, egui::Theme::Light);
                local.get_by_role_and_label(Role::Tab, "Properties").click();
                local.run();
                let properties = local.get_by_role_and_label(Role::TabPanel, "Components");
                for label in [
                    "Imported calibration tracer",
                    "CH₄",
                    LOCAL_ID,
                    "Local Aspen catalog",
                ] {
                    properties.get_by_label(label);
                }

                let mut editor = harness(FlowsheetApp::with_demonstration(), egui::Theme::Dark);
                editor
                    .get_by_role_and_label(Role::Tab, "Properties")
                    .click();
                editor.run();
                editor.get_by_label("Edit components").click();
                editor.run();
                editor.get_by_label_contains("Local catalog test loaded from");
                editor.get_by_role_and_label(Role::Link, "Configure local catalog");
                check_local_row(&mut editor);
                PackageSelection::zero_interactions(
                    PackageChoice::PengRobinson,
                    vec![LOCAL_ID.into()],
                    "test",
                )
                .build()
                .unwrap();
                return;
            }
            _ => {
                let path = std::env::var("FLOWSHEET_LOCAL_CATALOG").unwrap();
                h.get_by_label_contains(&path);
                h.get_by_label_contains("Restart after correcting the catalog");
                match case.as_str() {
                    "missing" => h.get_by_label_contains("configured file is missing"),
                    "malformed" => h.get_by_label_contains("line 1 column"),
                    "unreadable" => {
                        assert!(thermo_data::LocalCatalog::load().is_err());
                        h.get_by_label_contains("Built-in data is active")
                    }
                    _ => panic!("unknown catalog test case {case}"),
                };
            }
        }
        built_in.build().unwrap();
        let mut project = FlowsheetApp::with_demonstration()
            .editor()
            .to_project()
            .unwrap();
        project.package = imported;
        let error = Project::from_json(&project.to_json().unwrap())
            .err()
            .unwrap()
            .to_string();
        assert!(error.contains("Unavailable local components"));
        assert!(error.contains(LOCAL_ID) && error.contains("aspen:another-missing-id"));
        h.event(Event::Text("methane".into()));
        h.run();
        h.get_by_label("methane").click();
        h.run();
        h.get_by_label("Remove methane");
        return;
    }

    // The catalog is sampled once per process. Isolate environment and cache
    // state, and exercise an actual restart after repairing the same file.
    let dir = std::env::temp_dir().join(format!("thermo-ui-catalog-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("local-catalog.json");
    let run = |case, configured: Option<&std::path::Path>| {
        let mut child = Command::new(std::env::current_exe().unwrap());
        child
            .args([
                "--exact",
                "local_catalog_failures_keep_builtin_components_available",
            ])
            .env(SCENARIO, case)
            .env("XDG_DATA_HOME", &dir)
            .env("LOCALAPPDATA", &dir);
        if let Some(configured) = configured {
            child.env("FLOWSHEET_LOCAL_CATALOG", configured);
        } else {
            child.env_remove("FLOWSHEET_LOCAL_CATALOG");
        }
        let result = child.output().unwrap();
        assert!(
            result.status.success(),
            "{case}: {}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
    };
    run("absent", None);
    run("missing", Some(&path));
    run("unreadable", Some(&dir));
    fs::write(&path, "broken json").unwrap();
    run("malformed", Some(&path));

    let embedded: serde_json::Value = serde_json::from_str(include_str!(
        "../../../data/source-extracts/components.provisional.json"
    ))
    .unwrap();
    let mut record = embedded["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|record| record["id"] == "methane")
        .unwrap()
        .clone();
    record["id"] = LOCAL_ID.into();
    record["source_name"] = "Imported calibration tracer".into();
    let catalog = serde_json::json!({
        "schema": "local-aspen-catalog-v1", "version": "test",
        "components": [record], "reactions": []
    });
    fs::write(&path, catalog.to_string()).unwrap();
    run("repaired", Some(&path));
    fs::remove_file(path).unwrap();
    fs::remove_dir(dir).unwrap();
}

#[test]
fn screening_package_keeps_drafting_available_with_auto_solve_off() {
    use egui::accesskit::{Role, Toggled};
    use egui_kittest::SnapshotResults;
    use egui_kittest::kittest::NodeT;
    use engineering_desktop_style::theme::ThemePreset;
    use flowsheet_project::{PackageChoice, PackageSelection, Project};

    let package = PackageSelection::default_for(
        PackageChoice::Amine,
        ["water", "monoethanolamine", "carbon-dioxide"]
            .map(str::to_owned)
            .into(),
        "",
    );
    let project = Project::new(package);
    let mut snapshots = SnapshotResults::new();
    for theme in ThemePreset::ALL {
        let mut storage = LayoutStorage(BTreeMap::from([
            ("desktop_theme_v1".into(), format!("{theme:?}")),
            ("desktop_behaviour_v1".into(), "true".into()),
        ]));
        let app = FlowsheetApp::with_demonstration().with_saved_workspace_layout(Some(&storage));
        let mut h = harness(app, theme.base());
        h.get_by_label("Auto-solve").click_accesskit();
        h.step(); // The background solve can keep repainting until the project changes.
        assert!(h.state().editor().auto_solve);
        h.state_mut().editor_mut().load_project(project.clone());
        h.run();
        assert!(!h.state().editor().auto_solve);

        let solve = h.get_by_label("Solve (F5)");
        assert!(solve.accesskit_node().is_disabled());
        let reason = solve
            .accesskit_node()
            .data()
            .description()
            .unwrap()
            .to_owned();
        assert!(reason.contains("CO₂ partial-pressure screening only"));
        assert!(!reason.starts_with("unsupported:"));
        let auto = h.get_by_label("Auto-solve");
        assert!(auto.accesskit_node().is_disabled());
        assert_eq!(
            auto.accesskit_node().data().description(),
            Some(reason.as_str())
        );
        assert_eq!(auto.accesskit_node().data().toggled(), Some(Toggled::False));
        auto.click();
        h.run();
        key(&mut h, Key::F5);
        assert!(!h.state().editor().is_solving());
        assert!(!h.state().editor().auto_solve);

        open_menu_path(&mut h, &["Flowsheet"]);
        let menu = h.get_by_role_and_label(Role::Menu, "Flowsheet");
        let auto = menu.get_by_role_and_label(Role::MenuItemCheckBox, "Auto-solve after edits");
        assert!(auto.accesskit_node().is_disabled());
        assert_eq!(
            auto.accesskit_node().data().description(),
            Some(reason.as_str())
        );
        assert_eq!(auto.accesskit_node().data().toggled(), Some(Toggled::False));
        auto.click();
        h.run();
        assert!(!h.state().editor().auto_solve);
        key(&mut h, Key::Escape);

        h.get_by_label(&format!("! {reason}"));
        h.get_by_label("This property package supports property analysis only.");
        let feed = h.get_by_role_and_label(Role::Button, "Feed");
        assert!(!feed.accesskit_node().is_disabled());
        assert_eq!(
            feed.accesskit_node().data().description(),
            Some(format!("Drawn only. {reason}").as_str())
        );
        feed.focus();
        h.run();
        key(&mut h, Key::Enter);
        unit_of_kind(&h, UnitKind::Feed);
        let recent = h.get_by_role_and_label(Role::Button, "Recent Feed");
        assert!(!recent.accesskit_node().is_disabled());
        assert_eq!(
            recent.accesskit_node().data().description(),
            Some(format!("Drawn only. {reason}").as_str())
        );

        let snapshot = match theme {
            ThemePreset::LightClassic => Some("screening_package_light"),
            ThemePreset::DarkClassic => Some("screening_package_dark"),
            _ => None,
        };
        if let Some(snapshot) = snapshot {
            h.event(Event::PointerGone);
            h.run();
            check_snapshot(&mut h, snapshot);
            snapshots.extend_harness(&mut h);
        }
        h.get_by_role_and_label(Role::Button, "Open property analysis")
            .focus();
        h.run();
        key(&mut h, Key::Enter);
        h.get_by_role_and_label(Role::TabPanel, "Property analysis")
            .get_by_label("MEA CO₂ pressure screen");
        eframe::App::save(h.state_mut(), &mut storage);
        assert_eq!(
            storage.0.get("desktop_behaviour_v1").map(String::as_str),
            Some("true")
        );
    }
    snapshots.unwrap();
}

#[test]
fn experimental_amine_is_a_selectable_model_and_uses_apparent_composition() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_project::PackageChoice;

    let mut h = harness_at_size(
        FlowsheetApp::default(),
        egui::Theme::Dark,
        vec2(1024.0, 640.0),
    );
    let fill = |h: &mut Harness<FlowsheetApp>, label, value: &str| {
        h.get_by_role_and_label(Role::TextInput, label).focus();
        h.step();
        key_with_modifiers(h, Key::A, Modifiers::COMMAND);
        h.event(Event::Text(value.into()));
        h.step();
    };
    h.get_by_label("New").click();
    h.run();
    for id in ["water", "monoethanolamine", "carbon-dioxide"] {
        fill(&mut h, "Filter components", id);
        h.get_by_label(id).click();
        h.run();
    }
    h.get_by_label("Choose property package").click();
    h.run();
    select_setup_package(&mut h, "MEA CO₂ pressure screen");
    h.get_by_label("Aqueous and electrolyte");
    h.get_by_label_contains("Amine · ");
    assert!(h.query_all_by_label("Experimental").count() >= 2);
    h.get_by_label_contains("Flowsheet solve requires TP and PH");
    assert!(h.query_by_label("PH search interval").is_none());
    h.event(Event::PointerGone);
    h.run();
    check_snapshot(&mut h, "setup_property_package_dark");
    h.get_by_label("Create").click();
    h.run();
    let project = h.state().editor().to_project().unwrap();
    assert_eq!(project.package.variant, PackageChoice::Amine);

    h.get_by_role_and_label(Role::Tab, "Flowsheet").click();
    h.run();
    assert_eq!(
        h.query_all_by_label("Default package · MEA CO₂ pressure screen")
            .count(),
        2
    );
    h.get_by_role_and_label(Role::Tab, "Properties").click();
    h.run();
    let table = h.get_by_role_and_label(Role::Table, "Project components");
    table.get_by_label("Solvent");
    table.get_by_label("Amine");
    table.get_by_label("Solute");
    select_property_section(&mut h, "Property package");
    let properties = h.get_by_role_and_label(Role::TabPanel, "Property package");
    properties.get_by_label("MEA CO₂ pressure screen");
    properties.get_by_label("Experimental");
    h.get_by_role_and_label(Role::Tab, "Flowsheet").click();
    h.run();
    assert!(h.get_by_label("Solve (F5)").accesskit_node().is_disabled());
    h.get_by_role_and_label(Role::MenuItem, "Flowsheet").click();
    h.run();
    assert!(
        h.query_by_label("MEA CO₂ pressure — Experimental…")
            .is_none()
    );
    key(&mut h, Key::Escape);

    open_menu_path(&mut h, &["Tools"]);
    h.get_by_role_and_label(Role::MenuItem, "Property analysis…")
        .click();
    h.run();
    h.get_by_role_and_label(Role::TabPanel, "Property analysis")
        .get_by_label("MEA CO₂ pressure screen");
    open_units_preferences(&mut h);
    choose_preference(&mut h, "Decimal separator", "Comma (,)");
    choose_preference(&mut h, "Display unit", "kPa(a)");
    h.get_by_label("Close").click();
    h.run();
    assert!(h.query_by_label("Experimental result").is_none());
    fill(&mut h, "Temperature (°C)", "80");
    for (field, value) in [
        ("water mole fraction (mol%)", "85,4234703366011"),
        ("monoethanolamine mole fraction (mol%)", "10,7974293802955"),
        ("carbon dioxide mole fraction (mol%)", "3,7791002831034"),
    ] {
        h.get_by_role_and_label(Role::SpinButton, field).focus();
        h.run();
        type_and_accept(&mut h, value);
    }
    open_command_search(&mut h);
    search_for(&mut h, "estimate co");
    key(&mut h, Key::Enter);
    h.run();
    h.get_by_label("Experimental result");
    assert_eq!(
        h.get_by_label_contains("Equilibrium CO₂ partial pressure · 2,7")
            .accesskit_node()
            .data()
            .description(),
        Some("Calculated")
    );
    h.get_by_label_contains("1,5× engineering screening bounds · 1,833");

    fill(&mut h, "Temperature (°C)", "20");
    h.get_by_label("Previous analysis results");
    h.get_by_label("Estimate CO₂ partial pressure").click();
    h.run();
    h.get_by_label_contains("Temperature must be 313.15–393.15 K.");
    h.get_by_label("Previous analysis results");
    assert_eq!(h.state().editor().to_project().unwrap(), project);
}

fn select_setup_package(h: &mut Harness<FlowsheetApp>, name: &str) {
    h.get_by_role_and_label(egui::accesskit::Role::RadioButton, name)
        .focus();
    h.run();
    key(h, Key::Space);
    h.run();
}

#[test]
fn pure_refrigerants_can_be_selected_by_number() {
    use egui::accesskit::Role;
    use flowsheet_project::PackageChoice;

    for (number, component) in [("R744", "carbon-dioxide"), ("R717", "ammonia")] {
        let mut h = harness(FlowsheetApp::default(), egui::Theme::Light);
        h.get_by_label("New").click();
        h.run();
        h.get_by_role_and_label(Role::TextInput, "Filter components")
            .focus();
        h.step();
        h.event(Event::Text(number.into()));
        h.run();
        h.get_by_label(component).click();
        h.run();
        h.get_by_label("Choose property package").click();
        h.run();
        select_setup_package(&mut h, PackageChoice::Refrigerant.descriptor().display_name);
        h.get_by_label("Create").click();
        h.run();
        let package = h.state().editor().package.as_ref().unwrap();
        assert_eq!(package.variant, PackageChoice::Refrigerant);
        assert_eq!(package.components, [component]);
    }
}

#[test]
fn reactive_mea_can_be_selected_for_a_flowsheet() {
    use egui::accesskit::Role;
    use flowsheet_project::PackageChoice;
    use property_packages::ReactiveMeaPackage;

    let mut h = harness(FlowsheetApp::default(), egui::Theme::Dark);
    h.get_by_label("New").click();
    h.run();
    for id in ReactiveMeaPackage::COMPONENTS {
        h.get_by_role_and_label(Role::TextInput, "Filter components")
            .focus();
        h.step();
        key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
        h.event(Event::Text(id.into()));
        h.step();
        h.get_by_label(id).click();
        h.run();
    }
    h.get_by_label("Choose property package").click();
    h.run();
    let choice = PackageChoice::ReactiveMea;
    select_setup_package(&mut h, choice.descriptor().display_name);
    h.get_by_label("PH search interval");
    h.get_by_label("Create").click();
    h.run();
    let project = h.state().editor().to_project().unwrap();
    assert_eq!(project.package.variant, choice);
    assert!(ReactiveMeaPackage::accepts_roster(
        &project.package.components
    ));
    project
        .package
        .build()
        .unwrap()
        .require_flowsheet_equilibrium()
        .unwrap();
}

#[test]
fn property_package_picker_groups_descriptors_and_keeps_incompatible_packages_reachable() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use engineering_desktop_style::theme::ThemePreset;
    use flowsheet_project::PackageChoice;

    for theme in ThemePreset::ALL {
        let storage = LayoutStorage(BTreeMap::from([(
            "desktop_theme_v1".into(),
            format!("{theme:?}"),
        )]));
        let mut h = harness_at_size(
            FlowsheetApp::default().with_saved_workspace_layout(Some(&storage)),
            theme.base(),
            vec2(1024.0, 640.0),
        );
        h.get_by_label("New").click();
        h.run();
        h.get_by_label("methane").click();
        h.run();
        h.get_by_label("Choose property package").click();
        h.run();
        let groups = [
            "Cubic EOS",
            "Reference EOS",
            "Activity coefficient",
            "Aqueous and electrolyte",
        ];
        assert!(groups.windows(2).all(
            |pair| h.get_by_label(pair[0]).rect().top() < h.get_by_label(pair[1]).rect().top()
        ));
        for choice in PackageChoice::ALL {
            let descriptor = choice.descriptor();
            let entry = h.get_by_role_and_label(Role::RadioButton, descriptor.display_name);
            let description = entry.accesskit_node().data().description().unwrap();
            assert!(description.contains(descriptor.maturity.label()));
            assert!(description.contains("°C"));
            assert!(!entry.accesskit_node().is_disabled());
        }
        let first = h.get_by_role_and_label(Role::RadioButton, "PR-BM");
        assert!(first.is_focused(), "{theme:?}");
        for name in [
            "PR",
            "SRK",
            "GERG-2008",
            "Gas mixtures",
            "CO₂ water knockout",
            "Pure refrigerant (R744 or R717)",
            "Methanol–water (NRTL)",
        ] {
            key(&mut h, Key::Tab);
            h.run();
            let radio = h.get_by_role_and_label(Role::RadioButton, name);
            assert!(radio.is_focused(), "{name}, {theme:?}");
            assert!(
                h.ctx.content_rect().contains_rect(radio.rect()),
                "{name}, {theme:?}"
            );
        }
        h.get_by_label("Incompatible · No component data for methane (CH₄).");
        key(&mut h, Key::Space);
        h.run();
        let nrtl = PackageChoice::NrtlIdealGas.descriptor();
        h.get_by_label(nrtl.limitations);
        h.get_by_label(nrtl.embedded_data);
        let create = h.get_by_role_and_label(Role::Button, "Create");
        assert!(create.accesskit_node().is_disabled());
        assert!(h.ctx.content_rect().contains_rect(create.rect()));
        let brine = h.get_by_role_and_label(Role::RadioButton, "KCl brine");
        assert!(
            brine
                .accesskit_node()
                .data()
                .description()
                .unwrap()
                .contains(
                    "Incompatible · KCl brine requires exactly water and potassium chloride."
                )
        );
    }
}

#[test]
fn property_package_setup_edits_ph_limits_in_project_display_units() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    for override_to_kelvin in [false, true] {
        let mut h = harness_at_size(
            FlowsheetApp::default(),
            egui::Theme::Light,
            vec2(1024.0, 640.0),
        );
        open_units_preferences(&mut h);
        choose_preference(&mut h, "Quantity", "Pressure");
        choose_preference(&mut h, "Display unit", "bar(g)");
        choose_preference(&mut h, "Decimal separator", "Comma (,)");
        if override_to_kelvin {
            choose_preference(&mut h, "Quantity", "Temperature");
            choose_preference(&mut h, "Display unit", "K");
        }
        h.get_by_label("Close").click();
        h.run();
        h.get_by_label("New").click();
        h.run();
        h.get_by_label("methane").click();
        h.run();
        h.get_by_label("Choose property package").click();
        h.run();
        let first = h.get_by_role_and_label(Role::RadioButton, "PR-BM");
        let description = first.accesskit_node().data().description().unwrap();
        let envelope = if override_to_kelvin {
            "200–600 K · 0–1000 bar(a)"
        } else {
            "-73,15–326,85 °C · 0–1000 bar(a)"
        };
        assert!(description.contains(envelope));
        assert!(!description.contains("bar(g)"));
        key(&mut h, Key::Space);
        h.run();
        h.get_by_label("PH search interval");
        let minimum = h.get_by_role_and_label(Role::SpinButton, "Minimum temperature");
        let unit = if override_to_kelvin { "K" } else { "°C" };
        assert!(
            minimum
                .accesskit_node()
                .data()
                .value()
                .unwrap()
                .ends_with(unit)
        );
        if !override_to_kelvin {
            h.event(Event::PointerGone);
            h.run();
            check_snapshot(&mut h, "setup_property_package_light");
        }
        let edit = |h: &mut Harness<FlowsheetApp>, label, kelvin, celsius| {
            h.get_by_role_and_label(Role::SpinButton, label).click();
            h.run();
            key_with_modifiers(h, Key::A, Modifiers::COMMAND);
            type_and_accept(h, if override_to_kelvin { kelvin } else { celsius });
            h.run();
        };
        edit(&mut h, "Minimum temperature", "253,15", "-20");
        edit(&mut h, "Maximum temperature", "240", "-33,15");
        h.get_by_label("Minimum temperature must be below maximum temperature.");
        assert!(
            h.get_by_role_and_label(Role::Button, "Create")
                .accesskit_node()
                .is_disabled()
        );
        edit(&mut h, "Maximum temperature", "400,65", "127,5");
        h.get_by_role_and_label(Role::Button, "Create").click();
        h.run();
        let package = h.state().editor().package.as_ref().unwrap();
        assert!((package.ph_minimum_temperature_k - 253.15).abs() < 1e-10);
        assert!((package.ph_maximum_temperature_k - 400.65).abs() < 1e-10);
        let status_package = h
            .query_all_by_label("Default package · PR-BM")
            .find(|node| node.accesskit_node().data().description().is_some())
            .expect("package label in the status bar");
        assert_eq!(
            status_package.accesskit_node().data().description(),
            Some(envelope)
        );
        h.get_by_role_and_label(Role::Tab, "Properties").click();
        h.run();
        select_property_section(&mut h, "Property package");
        h.get_by_label_contains(&format!("Operating scope · {envelope}."));
    }
}

#[test]
fn utility_profile_draft_preserves_si_inputs_and_invalid_text_across_unit_changes() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_project::UtilityState;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Light);
    open_units_preferences(&mut h);
    choose_preference(&mut h, "Decimal separator", "Comma (,)");
    choose_preference(&mut h, "Display unit", "kPa(a)");
    h.get_by_label("Close").click();
    h.run();
    h.get_by_role_and_label(Role::Tab, "Properties").click();
    h.run();
    select_property_section(&mut h, "Utilities");
    h.get_by_label("New profile").click();
    h.run();
    let fill = |h: &mut Harness<FlowsheetApp>, label, value: &str| {
        h.get_by_role_and_label(Role::TextInput, label).focus();
        h.step();
        key_with_modifiers(h, Key::A, Modifiers::COMMAND);
        h.event(Event::Text(value.into()));
        h.run();
    };
    for (field, input) in [
        ("Profile name", "Cooling water"),
        ("Supply absolute pressure (kPa(a))", "3,125 bara"),
        ("Supply temperature (°C)", "293,15 K"),
        ("Return absolute pressure (kPa(a))", "300,5"),
        ("Return temperature (°C)", "invalid"),
    ] {
        fill(&mut h, field, input);
    }
    open_units_preferences(&mut h);
    choose_preference(&mut h, "Display unit", "bar(g)");
    choose_preference(&mut h, "Quantity", "Temperature");
    choose_preference(&mut h, "Display unit", "K");
    h.get_by_label("Close").click();
    h.run();
    for (field, expected) in [
        ("Supply absolute pressure (bar(a))", "3,125"),
        ("Supply temperature (K)", "293,15"),
        ("Return temperature (K)", "invalid"),
    ] {
        let field = h.get_by_role_and_label(Role::TextInput, field);
        assert_eq!(field.accesskit_node().data().value(), Some(expected));
    }
    fill(&mut h, "Return temperature (K)", "26,5 °C");
    h.get_by_label("Save profile").scroll_to_me();
    h.run();
    h.get_by_label("Save profile").click();
    h.run();
    let (_, profile) = h.state().editor().utilities.profiles().next().unwrap();
    assert_eq!(
        profile.supply,
        UtilityState::TemperaturePressure {
            temperature_k: 293.15,
            pressure_pa: 312_500.0
        }
    );
    assert_eq!(
        profile.return_state,
        UtilityState::TemperaturePressure {
            temperature_k: 299.65,
            pressure_pa: 300_500.0
        }
    );
}

#[test]
fn desktop_pi_inventory_edits_share_the_topology_history() {
    use egui::accesskit::Role;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Dark);
    let before = h
        .state_mut()
        .editor_mut()
        .add_unit_at(UnitKind::Product, Pos2::ZERO);
    open_menu_path(&mut h, &["Tools"]);
    h.get_by_label("PI inventory study…").click();
    h.run();
    h.get_by_label("Add PI inventory example").click();
    h.run();
    let study = |h: &Harness<FlowsheetApp>| h.state().editor().inventory_control;
    let initial = study(&h).unwrap();
    let undo = |h: &mut Harness<FlowsheetApp>| {
        key_with_modifiers(h, Key::Z, Modifiers::COMMAND);
    };
    let redo = |h: &mut Harness<FlowsheetApp>| {
        key_with_modifiers(h, Key::Y, Modifiers::COMMAND);
    };
    undo(&mut h);
    h.get_by_label("Add PI inventory example");
    assert!(h.state().editor().fs.unit(before).is_some());
    redo(&mut h);
    assert_eq!(study(&h), Some(initial));

    open_units_preferences(&mut h);
    choose_preference(&mut h, "Decimal separator", "Comma (,)");
    h.get_by_label("Close").click();
    h.run();
    h.get_by_label("Step once").click();
    h.run();
    let advanced = study(&h);
    h.get_by_label("Committed steps: 1 / 20");
    let run = advanced.unwrap().resume().unwrap();
    let sample = run.history().last().unwrap();
    h.get_by_label_contains(&format!("{:.6}", sample.time_s).replace('.', ","));
    undo(&mut h);
    assert_eq!(study(&h), Some(initial));
    redo(&mut h);
    assert_eq!(study(&h), advanced);

    type_number(&mut h, "Setpoint (mol)", "101,5");
    h.get_by_label_contains("Enter a value from 0");
    assert_eq!(study(&h), advanced);
    type_number(&mut h, "Setpoint (mol)", "45,5");
    assert_eq!(study(&h).unwrap().spec().setpoint_mol.mol(), 45.5);
    undo(&mut h);
    assert_eq!(study(&h), advanced);
    let setpoint = h
        .get_by_role_and_label(Role::SpinButton, "Setpoint (mol)")
        .rect()
        .center();
    drag(&mut h, setpoint, setpoint + vec2(20.0, 0.0));
    let changed = study(&h).unwrap();
    assert_ne!(changed.spec().setpoint_mol, initial.spec().setpoint_mol);
    h.get_by_label("Committed steps: 0 / 20");
    let after = h
        .state_mut()
        .editor_mut()
        .add_unit_at(UnitKind::Product, egui::pos2(230.0, 0.0));
    h.run();
    undo(&mut h);
    assert!(h.state().editor().fs.unit(after).is_none());
    assert_eq!(study(&h), Some(changed));
    undo(&mut h);
    assert_eq!(study(&h), advanced);
    redo(&mut h);
    assert_eq!(study(&h), Some(changed));
    redo(&mut h);
    assert!(h.state().editor().fs.unit(after).is_some());

    h.get_by_label("Run study").click();
    h.step();
    h.get_by_label("Pause study").click();
    h.run();
    let paused = study(&h);
    assert_ne!(paused, Some(changed));
    assert!(!paused.unwrap().resume().unwrap().progress().is_complete());
    undo(&mut h);
    assert_eq!(study(&h), Some(changed));
    redo(&mut h);
    assert_eq!(study(&h), paused);

    h.get_by_label("Run study").click();
    h.run();
    let complete = study(&h);
    h.get_by_label("Committed steps: 20 / 20");
    undo(&mut h);
    assert_eq!(study(&h), paused);
    redo(&mut h);
    assert_eq!(study(&h), complete);
    h.get_by_label("Reset study").click();
    h.run();
    assert_eq!(study(&h), Some(changed));
    undo(&mut h);
    assert_eq!(study(&h), complete);
    redo(&mut h);
    assert_eq!(study(&h), Some(changed));
}

#[test]
fn desktop_pi_inventory_study_steps_saves_reopens_and_resumes() {
    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Dark);
    h.get_by_role_and_label(egui::accesskit::Role::MenuItem, "Tools")
        .click();
    h.run();
    h.get_by_label("PI inventory study…").click();
    h.run();
    h.get_by_label("Add PI inventory example").click();
    h.run();
    h.get_by_label("Committed steps: 0 / 20");
    h.get_by_label("Step once").click();
    h.run();
    h.get_by_label("Committed steps: 1 / 20");

    let path = std::env::temp_dir().join(format!(
        "thermo-pi-study-ui-{}.flowsheet.json",
        std::process::id()
    ));
    h.state_mut().editor_mut().save_to(&path).unwrap();
    h.get_by_label("Step once").click();
    h.run();
    assert!(h.state().editor().is_modified());
    h.state_mut().editor_mut().open_path(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    h.run();
    h.get_by_label("Committed steps: 1 / 20");
    assert!(!h.state().editor().is_modified());

    h.get_by_label("Step once").click();
    h.run();
    h.get_by_label("Committed steps: 2 / 20");
    let run = h
        .state()
        .editor()
        .inventory_control
        .unwrap()
        .resume()
        .unwrap();
    assert!((run.history()[2].inventory.mol() - 34.375).abs() < 2e-13);
}

#[test]
fn recycle_method_commands_are_keyboard_accessible_and_undoable() {
    use egui::accesskit::Role;
    use flowsheet_core::RecycleSolver;

    let mut h = harness(
        FlowsheetApp::with_recycle_demonstration(),
        egui::Theme::Light,
    );
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    assert!(
        statuses(&mut h)
            .iter()
            .all(|(_, status)| *status == ItemStatus::Solved)
    );

    open_menu_path(&mut h, &["Flowsheet", "Recycle method"]);
    h.get_by_role_and_label(Role::MenuItemRadio, "Broyden")
        .focus();
    h.run();
    key(&mut h, Key::Enter);
    assert_eq!(h.state().editor().recycle_solver, RecycleSolver::Broyden);
    assert!(
        statuses(&mut h)
            .iter()
            .all(|(_, status)| *status == ItemStatus::Stale)
    );

    key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
    assert_eq!(h.state().editor().recycle_solver, RecycleSolver::Wegstein);
    key_with_modifiers(&mut h, Key::Y, Modifiers::COMMAND);
    assert_eq!(h.state().editor().recycle_solver, RecycleSolver::Broyden);

    open_command_search(&mut h);
    search_for(&mut h, "recycle method");
    for label in ["Direct substitution", "Wegstein", "Broyden"] {
        h.get_by_role_and_label(Role::ListItem, label);
    }
    search_for(&mut h, "direct substitution");
    key(&mut h, Key::Enter);
    assert_eq!(
        h.state().editor().recycle_solver,
        RecycleSolver::DirectSubstitution
    );
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    h.get_by_label_contains("Messages, ").click();
    h.run();
    h.get_by_label_contains("Requested Direct substitution. Final method Direct substitution.");
}

#[test]
fn desktop_recycle_block_places_connects_solves_and_reloads() {
    let mut h = harness(
        FlowsheetApp::with_recycle_demonstration(),
        egui::Theme::Dark,
    );
    let ed = h.state_mut().editor_mut();
    let original = ed
        .fs
        .streams()
        .find(|s| s.name == "recycle")
        .unwrap()
        .clone();
    ed.selection = Some(Selection::Stream(original.id));
    let canvas_center = ed.canvas_rect.center();
    h.event(Event::PointerMoved(canvas_center));
    h.step();
    key(&mut h, Key::Delete);
    assert!(h.state().editor().fs.stream(original.id).is_none());
    for category in PaletteCategory::ALL {
        h.state_mut()
            .set_palette_category_open(category, category == PaletteCategory::Logical);
    }
    h.run();
    h.get_by_label("Recycle").scroll_to_me();
    h.run();
    h.get_by_label("Recycle").click();
    h.run();
    let block = unit_of_kind(&h, UnitKind::RecycleBlock);
    assert_eq!(h.state().editor().selection, Some(Selection::Unit(block)));
    h.get_by_label("Place on a recycle loop to use the outlet stream as the tear. The block passes the inlet through unchanged.");
    h.get_by_label("Fit view").click();
    h.run();
    let layout = &h.state().editor().layout;
    let center = to_screen(&h, layout[&block]);
    let below_loop = to_screen(&h, layout[&original.to.unit] + vec2(200.0, 170.0));
    drag(&mut h, center, below_loop);
    h.get_by_label("Fit view").click();
    h.run();
    let (inlet, outlet) = (PortRef::new(block, 0), PortRef::new(block, 1));
    let (start, end) = (nozzle(&h, original.from), nozzle(&h, inlet));
    drag(&mut h, start, end);
    assert!(h.state().editor().fs.stream_at(inlet).is_some());
    let (start, end) = (nozzle(&h, outlet), nozzle(&h, original.to));
    drag(&mut h, start, end);
    let ed = h.state().editor();
    let tear = ed
        .fs
        .stream_at(outlet)
        .unwrap_or_else(|| panic!("Recycle outlet failed to connect: {:?}", ed.status))
        .id;

    key(&mut h, Key::F5);
    finish_solve(&mut h);
    assert!(
        statuses(&mut h)
            .iter()
            .all(|(_, status)| *status == ItemStatus::Solved)
    );
    h.get_by_label_contains("Messages, ").click();
    h.run();
    let results = h.state().editor().results.as_ref().unwrap();
    let closure = results.recycle.as_ref().unwrap();
    h.get_by_label_contains(&format!(
        "Recycle converged in {} iterations. Max scaled residual {:.2e}.",
        closure.iterations, closure.max_scaled_residual,
    ));
    let tag = &h.state().editor().fs.stream(tear).unwrap().name;
    h.get_by_label(&format!("Locate tear stream {tag}"));
    assert!((results.streams[&tear].molar_flow_mol_s - 100.0).abs() < 1e-7);

    let path = std::env::temp_dir().join(format!(
        "thermo-explicit-recycle-ui-{}.flowsheet.json",
        std::process::id()
    ));
    h.state_mut().editor_mut().save_to(&path).unwrap();
    h.state_mut().editor_mut().open_path(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(unit_of_kind(&h, UnitKind::RecycleBlock), block);
    assert_eq!(h.state().editor().fs.automatic_tears(), [tear].into());
    assert!(
        statuses(&mut h)
            .iter()
            .all(|(_, status)| *status == ItemStatus::Solved)
    );
}

#[test]
fn recycle_demo_solves_invalidates_reloads_and_reports_failure() {
    let example = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/recycle.flowsheet.json");
    let mut h = harness(FlowsheetApp::with_file(example), egui::Theme::Dark);
    assert!(h.state_mut().editor_mut().solve_blocker().is_none());
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    assert!(
        statuses(&mut h)
            .iter()
            .all(|(_, s)| *s == ItemStatus::Solved)
    );
    assert!(
        h.state()
            .editor()
            .results
            .as_ref()
            .unwrap()
            .recycle
            .as_ref()
            .unwrap()
            .max_scaled_residual
            <= 1e-10
    );
    let heater = unit_of_kind(&h, UnitKind::Heater);
    h.state_mut().editor_mut().fs.set_spec(
        heater,
        UnitSpec::HeatExchange {
            thermal: flowsheet_core::ThermalSpec::OutletTemperature(Some(360.0)),
            pressure_drop_pa: 0.0,
        },
    );
    let fps = h.state_mut().editor_mut().fingerprints();
    let ed = h.state().editor();
    for u in ed.fs.units() {
        assert_eq!(
            ed.unit_status(u.id, &fps, &[]),
            if u.kind == UnitKind::Feed {
                ItemStatus::Solved
            } else {
                ItemStatus::Stale
            }
        );
    }
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    assert!(
        statuses(&mut h)
            .iter()
            .all(|(_, s)| *s == ItemStatus::Solved)
    );
    let path = std::env::temp_dir().join(format!(
        "thermo-recycle-ui-{}.flowsheet.json",
        std::process::id()
    ));
    h.state_mut().editor_mut().save_to(&path).unwrap();
    h.state_mut().editor_mut().open_path(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(
        statuses(&mut h)
            .iter()
            .all(|(_, s)| *s == ItemStatus::Solved)
    );
    // A valid specification with an impossible enthalpy target must leave the
    // previous loop values stale and show the actual failing heater.
    h.state_mut().editor_mut().fs.set_spec(
        heater,
        UnitSpec::HeatExchange {
            thermal: flowsheet_core::ThermalSpec::Duty(Some(1e20)),
            pressure_drop_pa: 0.0,
        },
    );
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    assert_eq!(
        h.state().editor().failure.as_ref().unwrap().unit,
        Some(heater)
    );
    assert!(
        statuses(&mut h)
            .iter()
            .any(|(_, s)| *s == ItemStatus::Failed)
    );
    assert!(
        statuses(&mut h)
            .iter()
            .any(|(_, s)| *s == ItemStatus::Stale)
    );
}

#[test]
fn snapshot_solved_recycle_demonstration() {
    let mut app = FlowsheetApp::with_recycle_demonstration();
    solve_now(&mut app);
    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_label("Stream table").click();
    h.run();
    check_snapshot(&mut h, "recycle_solved_dark");
}

#[test]
fn recycle_message_links_to_the_tagged_tear_stream() {
    use egui::accesskit::Role;
    use flowsheet_core::{RecycleFailure, RecycleSolver};
    use thermo_desktop::editor::Failure;

    let mut app = FlowsheetApp::with_recycle_demonstration();
    app.editor_mut().recycle_solver = RecycleSolver::Broyden;
    solve_now(&mut app);
    let tear = app
        .editor()
        .results
        .as_ref()
        .unwrap()
        .recycle
        .as_ref()
        .unwrap()
        .tears[0]
        .0;
    let tear = flowsheet_core::StreamId(tear);
    let name = &app.editor().fs.stream(tear).unwrap().name;
    let tag = format!("{tear} · {name}");
    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_label_contains("Messages, ").click();
    h.run();
    let link = format!("Locate tear stream {tag}");
    h.get_by_role_and_label(Role::Link, &link).focus();
    h.run();
    key(&mut h, Key::Enter);
    assert_eq!(h.state().editor().selection, Some(Selection::Stream(tear)));

    let editor = h.state_mut().editor_mut();
    editor.failure = Some(Failure {
        unit: None,
        field: None,
        module_target: None,
        unit_fingerprint: None,
        message: "Recycle did not converge after 6 iterations.".into(),
        inputs: editor.fingerprints().combined(),
        completed_at_unix_s: None,
        recycle: Some(Box::new(RecycleFailure {
            requested: RecycleSolver::Broyden,
            solver: RecycleSolver::DirectSubstitution,
            fallbacks: vec![RecycleSolver::Wegstein, RecycleSolver::DirectSubstitution],
            tears: vec![tear],
            block: None,
        })),
    });
    h.run();
    h.get_by_label_contains("Requested Broyden. Final method Direct substitution. Fallbacks to Wegstein, then Direct substitution.");
    assert!(h.query_by_label_contains("Recycle converged").is_none());
    h.get_by_role_and_label(Role::Link, &link);
}

#[test]
fn energy_stream_diagnostics_show_the_canvas_tag_and_name() {
    let mut app = FlowsheetApp::with_demonstration();
    let ed = app.editor_mut();
    let source = ed.add_unit_at(UnitKind::EnergySource, egui::pos2(100.0, 100.0));
    let heater = ed.add_unit_at(UnitKind::Heater, egui::pos2(240.0, 100.0));
    ed.fs.set_spec(
        source,
        UnitSpec::EnergySource {
            duty: flowsheet_core::EnergySourceDuty::Specified(Some(5000.0)),
        },
    );
    let stream = ed
        .fs
        .connect(PortRef::new(source, 0), PortRef::new(heater, 2))
        .unwrap();
    ed.fs.rename_stream(stream, "heating duty");

    let mut h = harness(app, egui::Theme::Light);
    let label = format!("Q{} · heating duty", stream.0);
    let diagnostic = format!("Energy stream {label}: both");
    h.get_by_label_contains(&diagnostic);
    h.get_by_label("Copy").click();
    h.step();
    assert!(h.output().platform_output.commands.iter().any(|command| {
        matches!(command, egui::OutputCommand::CopyText(text) if text.contains(&diagnostic))
    }));
}

fn harness(app: FlowsheetApp, theme: egui::Theme) -> Harness<'static, FlowsheetApp> {
    harness_at_size(app, theme, WINDOW)
}

fn harness_at_size(
    app: FlowsheetApp,
    theme: egui::Theme,
    window: Vec2,
) -> Harness<'static, FlowsheetApp> {
    harness_at_scale(app, theme, window, 1.0)
}

fn harness_at_scale(
    app: FlowsheetApp,
    theme: egui::Theme,
    window: Vec2,
    scale: f32,
) -> Harness<'static, FlowsheetApp> {
    let mut h = Harness::builder()
        .with_size(window / scale)
        .with_pixels_per_point(scale)
        .with_theme(theme)
        .with_max_steps(8)
        .build_eframe(move |_cc| app);
    h.run();
    h
}

fn unit_of_kind(h: &Harness<FlowsheetApp>, kind: UnitKind) -> UnitId {
    h.state()
        .editor()
        .fs
        .units()
        .find(|u| u.kind == kind)
        .map(|u| u.id)
        .expect("unit of kind")
}

#[test]
fn property_setup_preserves_a_connected_sketch_on_cancel_apply_and_reopen() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use thermo_desktop::units::DisplayUnits;

    let mut h = harness(FlowsheetApp::default(), egui::Theme::Light);
    for label in ["Feed", "Product"] {
        h.get_by_role_and_label(Role::Button, label).click();
        h.run();
    }
    let feed = unit_of_kind(&h, UnitKind::Feed);
    let product = unit_of_kind(&h, UnitKind::Product);
    let (from, to) = (PortRef::new(feed, 0), PortRef::new(product, 0));
    let (start, end) = (nozzle(&h, from), nozzle(&h, to));
    drag(&mut h, start, end);

    let ed = h.state().editor();
    let layout = ed.layout.clone();
    let tags: Vec<_> = ed.fs.units().map(|unit| unit.name.clone()).collect();
    let stream = ed.fs.stream_at(from).unwrap().id;
    let check_sketch = |app: &FlowsheetApp| {
        let ed = app.editor();
        assert_eq!(ed.layout, layout);
        assert!(ed.fs.units().map(|unit| &unit.name).eq(&tags));
        let link = ed.fs.stream(stream).unwrap();
        assert_eq!((link.from, link.to), (from, to));
    };

    h.get_by_role_and_label(Role::Tab, "Properties").click();
    h.run();
    h.get_by_label("methane").click();
    h.run();
    h.get_by_label("Cancel").click();
    h.run();
    assert!(h.state().editor().package.is_none());
    check_sketch(h.state());

    h.get_by_label("New").click();
    h.run();
    h.get_by_label("methane").click();
    h.run();
    h.get_by_role_and_label(Role::Tab, "Flowsheet").click();
    h.run();
    let blank = h.state().editor().canvas_rect.right_bottom() - vec2(60.0, 40.0);
    click_at(&mut h, blank);
    choose_preference(&mut h, "Units:", "SI");
    h.get_by_role_and_label(Role::Button, "Set up property package")
        .click();
    h.run();
    for label in ["methane", "Choose property package", "PR-BM"] {
        h.get_by_label(label).click();
        h.run();
    }
    let minimum = h.get_by_role_and_label(Role::SpinButton, "Minimum temperature");
    assert!(
        minimum
            .accesskit_node()
            .data()
            .value()
            .unwrap()
            .ends_with(" K")
    );
    h.get_by_label("Apply package").click();
    h.run();
    assert_eq!(h.state().editor().units, DisplayUnits::Si);
    let package = h.state().editor().package.as_ref().unwrap();
    assert_eq!(
        package.variant,
        flowsheet_project::PackageChoice::PengRobinsonBostonMathias
    );
    assert_eq!(package.components, ["methane"]);
    check_sketch(h.state());

    let path =
        std::env::temp_dir().join(format!("thermo-package-sketch-{}.json", std::process::id()));
    h.state_mut().editor_mut().save_to(&path).unwrap();
    check_sketch(&FlowsheetApp::with_file(path.clone()));
    std::fs::remove_file(path).unwrap();
}

#[test]
fn ordinary_insert_reveals_the_new_unit_at_the_current_zoom_and_undo_removes_it() {
    use egui::accesskit::Role;

    for (size, scale) in [(WINDOW, 1.0), (vec2(800.0, 500.0), 1.25)] {
        let mut h = harness_at_scale(FlowsheetApp::default(), egui::Theme::Light, size, scale);
        for label in [
            "Feed",
            "Feed",
            "Mixer",
            "Cooler",
            "Valve",
            "Separator",
            "Product",
            "Product",
        ] {
            open_command_search(&mut h);
            search_for(&mut h, label);
            h.get_by_role_and_label(Role::ListItem, label).click();
            h.run();
            let ed = h.state().editor();
            let Some(Selection::Unit(id)) = ed.selection else {
                panic!("inserted unit was not selected")
            };
            let bounds = unit_block_rect(ed.fs.unit(id).unwrap(), ed.layout[&id]);
            assert!(
                ed.canvas_rect.contains(to_screen(&h, bounds.min)),
                "{label}"
            );
            assert!(
                ed.canvas_rect.contains(to_screen(&h, bounds.max)),
                "{label}"
            );
            assert_eq!(ed.viewport.zoom, 1.0);
        }
        let ed = h.state_mut().editor_mut();
        ed.viewport.pan = vec2(-1200.0, -900.0);
        h.run();
        h.get_by_role_and_label(Role::Button, "Feed").focus();
        h.run();
        h.run_steps(12);
        h.get_by_role_and_label(Role::Button, "Feed").click();
        h.run();
        let ed = h.state().editor();
        let Some(Selection::Unit(id)) = ed.selection else {
            panic!("inserted feed was not selected")
        };
        assert!(ed.canvas_rect.contains(to_screen(&h, ed.layout[&id])));
        assert_eq!(ed.viewport.zoom, 1.0);
        key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
        assert!(h.state().editor().fs.unit(id).is_none());
        assert_eq!(h.state().editor().fs.units().count(), 8);
    }
}

#[test]
fn canvas_connections_share_the_medium_check_in_both_drag_directions() {
    use egui::accesskit::Role;

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    let cooler = ed.add_unit_at(UnitKind::Cooler, egui::pos2(100.0, 80.0));
    let valve = ed.add_unit_at(UnitKind::Valve, egui::pos2(280.0, 80.0));
    let sink = ed.add_unit_at(UnitKind::EnergySink, egui::pos2(280.0, 180.0));
    let energy_out = PortRef::new(cooler, 2);
    let energy_in = PortRef::new(sink, 0);
    let material_out = PortRef::new(cooler, 1);
    let material_in = PortRef::new(valve, 0);
    let mut h = harness(app, egui::Theme::Dark);
    choose_layout(&mut h, "Canvas only");
    let ed = h.state().editor();
    assert!(ed.can_connect(energy_out, energy_in));
    assert!(!ed.can_connect(energy_out, material_in));
    let (start, end) = (nozzle(&h, energy_out), nozzle(&h, material_in));
    let mismatch = "The ports carry different media.";
    h.event(Event::PointerMoved(start));
    h.step();
    press(&mut h, start, true);
    h.event(Event::PointerMoved(end));
    h.step();
    assert!(h.output().shapes.iter().any(|entry| {
        matches!(&entry.shape, egui::Shape::Text(text) if text.galley.text().contains(mismatch))
    }));
    press(&mut h, end, false);
    h.run();
    feedback_text(&h, mismatch);
    assert_eq!(h.state().editor().fs.streams().count(), 0);
    h.get_by_role_and_label(Role::Button, "Dismiss project feedback")
        .click();
    h.run();

    for (from, to) in [(material_out, material_in), (energy_out, energy_in)] {
        for (start, end) in [(from, to), (to, from)] {
            let (start, end) = (nozzle(&h, start), nozzle(&h, end));
            drag(&mut h, start, end);
            let link = h.state().editor().fs.stream_at(from).unwrap();
            assert_eq!((link.from, link.to), (from, to));
            key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
            assert_eq!(h.state().editor().fs.streams().count(), 0);
        }
    }
}

#[test]
fn file_failures_stay_readable_across_workspaces_and_failed_save_keeps_project_dirty() {
    use egui::accesskit::Role;

    let prefix = format!("thermo-project-feedback-{}", std::process::id());
    let path = std::env::temp_dir().join(format!("{prefix}-{}.json", "long-path-".repeat(12)));
    let mut app = FlowsheetApp::with_demonstration();
    app.editor_mut().save_to(&path).unwrap();
    app.editor_mut().status = None;
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    app.editor_mut().add_unit_at(UnitKind::Product, Pos2::ZERO);

    for (size, scale) in [(WINDOW, 1.0), (vec2(800.0, 500.0), 2.0)] {
        let mut h = harness_at_scale(app, egui::Theme::Light, size, scale);
        for layout in ["Draw", "Canvas only"] {
            choose_layout(&mut h, layout);
            key_with_modifiers(&mut h, Key::S, Modifiers::COMMAND);
            feedback_text(&h, "Saving failed:");
            feedback_text(&h, path.to_str().unwrap());
        }
        h.get_by_role_and_label(Role::Tab, "Properties").click();
        h.run();
        feedback_text(&h, path.to_str().unwrap());
        key_with_modifiers(&mut h, Key::S, Modifiers::COMMAND);
        feedback_text(&h, "Saving failed:");
        let ed = h.state().editor();
        assert_eq!(ed.path.as_ref(), Some(&path));
        assert!(ed.is_modified());
        let dismiss = h.get_by_role_and_label(Role::Button, "Dismiss project feedback");
        assert!(h.ctx.content_rect().contains_rect(dismiss.rect()));
        dismiss.focus();
        h.run();
        key(&mut h, Key::Enter);
        assert!(h.query_by_label_contains("Saving failed:").is_none());
        h.get_by_role_and_label(Role::Tab, "Flowsheet").click();
        h.run();
        app = std::mem::take(h.state_mut());

        let mut bad = harness_at_scale(
            FlowsheetApp::with_file(path.clone()),
            egui::Theme::Dark,
            size,
            scale,
        );
        for layout in ["Draw", "Canvas only"] {
            choose_layout(&mut bad, layout);
            feedback_text(&bad, "Cannot open: file access failed");
            feedback_text(&bad, path.to_str().unwrap());
        }
        bad.get_by_role_and_label(Role::Tab, "Properties").click();
        bad.run();
        feedback_text(&bad, path.to_str().unwrap());
    }

    std::fs::remove_dir(path).unwrap();
}

fn feedback_text(h: &Harness<FlowsheetApp>, text: &str) {
    h.get(
        By::new()
            .role(egui::accesskit::Role::Label)
            .label_contains(text),
    );
}

#[test]
fn failed_save_survives_solving_cancelling_and_completing() {
    use egui::accesskit::{Live, Role};
    use egui_kittest::kittest::NodeT;

    let path = std::env::temp_dir().join(format!(
        "thermo-save-during-solve-{}.json",
        std::process::id()
    ));
    let mut app = FlowsheetApp::with_demonstration();
    app.editor_mut().save_to(&path).unwrap();
    app.editor_mut().status = None;
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    let mut h = harness(app, egui::Theme::Light);
    key_with_modifiers(&mut h, Key::S, Modifiers::COMMAND);
    let check_failure = |h: &Harness<FlowsheetApp>| {
        feedback_text(h, "Saving failed:");
        let error = h.get(
            By::new()
                .role(Role::Status)
                .label_contains("Error. Saving failed:"),
        );
        assert_eq!(error.accesskit_node().data().live(), Some(Live::Assertive));
    };
    check_failure(&h);
    let hold = start_held_solve(&mut h);
    h.run();
    let solving = h.get_by_role_and_label(Role::Status, "Solving flowsheet.");
    assert_eq!(solving.accesskit_node().data().live(), Some(Live::Polite));
    check_failure(&h);
    key(&mut h, Key::Escape);
    drop(hold);
    h.get_by_role_and_label(Role::Status, "Solve cancelled.");
    check_failure(&h);
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    h.get_by_role_and_label(Role::Status, "Flowsheet solved.");
    check_failure(&h);

    std::fs::remove_dir(&path).unwrap();
    key_with_modifiers(&mut h, Key::S, Modifiers::COMMAND);
    feedback_text(&h, "Project saved to");
    assert!(h.query_by_label_contains("Saving failed:").is_none());
    std::fs::remove_file(path).unwrap();
}

#[test]
fn snapshot_project_feedback_at_compact_scale() {
    let mut h = harness_at_scale(
        FlowsheetApp::default(),
        egui::Theme::Dark,
        vec2(800.0, 500.0),
        1.5,
    );
    choose_layout(&mut h, "Canvas only");
    key_with_modifiers(&mut h, Key::S, Modifiers::COMMAND);
    feedback_text(&h, "Choose a property package in Properties before saving.");
    h.event(Event::PointerGone);
    h.run();
    check_snapshot(&mut h, "project_feedback_compact_dark");
}

fn to_screen(h: &Harness<FlowsheetApp>, world: Pos2) -> Pos2 {
    let ed = h.state().editor();
    ed.viewport.to_screen(ed.canvas_rect, world)
}

fn nozzle(h: &Harness<FlowsheetApp>, port: PortRef) -> Pos2 {
    let ed = h.state().editor();
    let kind = ed.fs.unit(port.unit).expect("unit").kind;
    to_screen(h, port_pos(kind, ed.layout[&port.unit], port.port))
}

fn press(h: &mut Harness<FlowsheetApp>, pos: Pos2, pressed: bool) {
    h.event(Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::default(),
    });
    h.step();
}

fn drag(h: &mut Harness<FlowsheetApp>, from: Pos2, to: Pos2) {
    h.event(Event::PointerMoved(from));
    h.step();
    press(h, from, true);
    for i in 1..=10 {
        h.event(Event::PointerMoved(from + (to - from) * (i as f32 / 10.0)));
        h.step();
    }
    press(h, to, false);
    h.run();
}

fn click_at(h: &mut Harness<FlowsheetApp>, pos: Pos2) {
    h.event(Event::PointerMoved(pos));
    h.step();
    press(h, pos, true);
    press(h, pos, false);
    h.run();
}

#[test]
fn demonstration_stays_visible_with_inspector_at_desktop_window_sizes() {
    use egui::accesskit::Role;

    let assert_equipment_visible = |h: &Harness<FlowsheetApp>| {
        let ed = h.state().editor();
        for unit in ed.fs.units() {
            let bounds = unit_block_rect(unit, ed.layout[&unit.id]);
            let screen =
                egui::Rect::from_min_max(to_screen(h, bounds.min), to_screen(h, bounds.max));
            assert!(
                ed.canvas_rect.contains_rect(screen.expand(4.0)),
                "{} ({screen:?}) is clipped by {:?}",
                unit.name,
                ed.canvas_rect
            );
        }
    };

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Dark);
    let separator = unit_of_kind(&h, UnitKind::Separator);
    let center = to_screen(&h, h.state().editor().layout[&separator]);
    click_at(&mut h, center);
    assert_eq!(
        h.state().editor().selection,
        Some(Selection::Unit(separator))
    );
    assert_equipment_visible(&h);

    // Make a project edit through the inspector before resizing.
    h.get_by_role_and_label(Role::TextInput, "Tag").click();
    h.run();
    key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
    h.event(Event::Text("D-100A".into()));
    key(&mut h, Key::Enter);
    h.run();
    let assert_edit_retained = |h: &Harness<FlowsheetApp>| {
        let ed = h.state().editor();
        assert_eq!(ed.selection, Some(Selection::Unit(separator)));
        assert_eq!(ed.fs.unit(separator).unwrap().name, "D-100A");
        assert!(ed.is_modified());
    };
    assert_edit_retained(&h);

    h.set_size(vec2(800.0, 500.0)).run();
    assert_edit_retained(&h);
    assert!(dropdown_trigger(&h, "Units:").rect().right() <= 800.0);
    let narrow_canvas = h.state().editor().canvas_rect;

    // Tab from Fit view to the Inspector toggle and activate it by keyboard.
    h.get_by_label("Fit view").focus();
    h.run();
    for _ in 0..4 {
        key(&mut h, Key::Tab);
        if h.get_by_role_and_label(Role::Button, "Inspector")
            .is_focused()
        {
            break;
        }
    }
    assert!(
        h.get_by_role_and_label(Role::Button, "Inspector")
            .is_focused()
    );
    key(&mut h, Key::Space);
    h.run();
    assert!(h.query_by_role_and_label(Role::TextInput, "Tag").is_none());
    assert!(h.state().editor().canvas_rect.width() > narrow_canvas.width());
    assert_edit_retained(&h);

    // Manually zoom and pan the view, then show that Fit is still usable.
    let before = h.state().editor().viewport;
    let anchor = h.state().editor().canvas_rect.center();
    h.event(Event::PointerMoved(anchor));
    h.run();
    h.event(Event::Zoom(2.0));
    h.run();
    let zoomed = h.state().editor().viewport;
    assert!(zoomed.zoom > before.zoom);
    let corner = h.state().editor().canvas_rect.left_top() + vec2(15.0, 15.0);
    drag(&mut h, corner, corner + vec2(80.0, 0.0));
    let manual_view = h.state().editor().viewport;
    assert_ne!(manual_view.pan, zoomed.pan);
    let inspector = h.get_by_role_and_label(Role::Button, "Inspector").rect();
    click_at(&mut h, inspector.center());
    assert_eq!(h.state().editor().viewport, manual_view);
    h.get_by_role_and_label(Role::TextInput, "Tag");
    assert_edit_retained(&h);

    click_at(&mut h, inspector.center());
    h.get_by_role_and_label(Role::Button, "Inspector").focus();
    h.run();
    key_with_modifiers(&mut h, Key::Tab, Modifiers::SHIFT);
    assert!(dropdown_has_focus(&h, "Layout"));
    key_with_modifiers(&mut h, Key::Tab, Modifiers::SHIFT);
    assert!(dropdown_has_focus(&h, "Units:"));
    key_with_modifiers(&mut h, Key::Tab, Modifiers::SHIFT);
    assert!(h.get_by_label("Fit view").is_focused());
    key(&mut h, Key::Enter);
    h.run();
    assert_eq!(h.state().editor().viewport, before);
    assert_equipment_visible(&h);
    assert_edit_retained(&h);

    h.set_size(WINDOW).run();
    h.get_by_role_and_label(Role::Button, "Inspector").click();
    h.run();
    let fit = h.get_by_label("Fit view").rect();
    click_at(&mut h, fit.center());
    assert_equipment_visible(&h);
    assert_edit_retained(&h);
}

#[test]
fn palette_and_results_toggle_without_disturbing_the_project() {
    use egui::accesskit::Role;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Dark);
    let separator = unit_of_kind(&h, UnitKind::Separator);
    let center = to_screen(&h, h.state().editor().layout[&separator]);
    click_at(&mut h, center);
    h.get_by_role_and_label(Role::TextInput, "Tag").click();
    h.run();
    key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
    h.event(Event::Text("D-100A".into()));
    key(&mut h, Key::Enter);
    h.get_by_label("Stream table").click();
    h.run();

    for window in [WINDOW, vec2(800.0, 500.0)] {
        h.set_size(window).run();
        let open = h.state().editor().canvas_rect;
        // The toolbar exposes the panel controls in the normal tab sequence.
        h.get_by_role_and_label(Role::Button, "Inspector").focus();
        h.run();
        for label in ["Palette", "Results"] {
            key(&mut h, Key::Tab);
            assert!(h.get_by_role_and_label(Role::Button, label).is_focused());
            key(&mut h, Key::Space);
        }
        assert!(h.query_by_label("Unit operations").is_none());
        assert!(h.query_by_label("Stream table").is_none());
        let closed = h.state().editor().canvas_rect;
        assert!(closed.width() > open.width());
        assert!(closed.height() > open.height());

        for label in ["Palette", "Results"] {
            let control = h.get_by_role_and_label(Role::Button, label).rect();
            assert!(egui::Rect::from_min_size(Pos2::ZERO, window).contains_rect(control));
            click_at(&mut h, control.center());
        }
        h.get_by_label("Unit operations");
        h.get_by_role(Role::Grid);
        assert_eq!(h.state().editor().canvas_rect, open);
        h.get_by_label("Fit view").click();
        h.run();
        let ed = h.state().editor();
        assert_eq!(ed.selection, Some(Selection::Unit(separator)));
        assert_eq!(ed.fs.unit(separator).unwrap().name, "D-100A");
        assert!(ed.is_modified());
        for unit in ed.fs.units() {
            let bounds = unit_block_rect(unit, ed.layout[&unit.id]);
            assert!(ed.canvas_rect.contains_rect(egui::Rect::from_min_max(
                to_screen(&h, bounds.min),
                to_screen(&h, bounds.max),
            )));
        }
    }
}

#[derive(Default)]
struct LayoutStorage(BTreeMap<String, String>);

impl eframe::Storage for LayoutStorage {
    fn get_string(&self, key: &str) -> Option<String> {
        self.0.get(key).cloned()
    }

    fn set_string(&mut self, key: &str, value: String) {
        self.0.insert(key.to_owned(), value);
    }

    fn remove_string(&mut self, key: &str) {
        self.0.remove(key);
    }

    fn flush(&mut self) {}
}

#[test]
fn workspace_layout_survives_relaunch_and_smaller_window_clamping() {
    use egui::accesskit::Role;

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/recycle.flowsheet.json");
    let new_app = || FlowsheetApp::with_file(path.clone());
    let mut h = harness(new_app(), egui::Theme::Dark);
    let original = h.state().editor().canvas_rect;
    for (edge, grip, change) in [
        (original.left_center(), vec2(-2.0, 0.0), vec2(145.0, 0.0)),
        (original.right_center(), vec2(2.0, 0.0), vec2(-155.0, 0.0)),
        (original.center_bottom(), vec2(0.0, 2.0), vec2(0.0, -160.0)),
    ] {
        drag(&mut h, edge + grip, edge + change);
    }
    let resized = h.state().editor().canvas_rect;
    assert_eq!(resized.left(), original.left() + 145.0);
    assert_eq!(resized.right(), original.right() - 155.0);
    assert_eq!(resized.bottom(), original.bottom() - 160.0);
    assert!(!h.state().editor().is_modified());

    let mut storage = LayoutStorage::default();
    let controls = ["Palette", "Inspector", "Results"];
    for label in controls {
        h.get_by_role_and_label(Role::Button, label).click();
        h.run();
    }
    assert!(!h.state().editor().is_modified());
    eframe::App::save(h.state_mut(), &mut storage);
    drop(h);

    let reopen = |storage: &LayoutStorage, size| {
        harness_at_size(
            new_app().with_saved_workspace_layout(Some(storage)),
            egui::Theme::Dark,
            size,
        )
    };
    let mut h = reopen(&storage, vec2(800.0, 500.0));
    assert!(h.query_by_label("Unit operations").is_none());
    h.get_by_label("Default package · PR-BM");
    assert!(h.query_by_label("Stream table").is_none());
    for label in controls {
        h.get_by_role_and_label(Role::Button, label).click();
        h.run();
    }
    h.get_by_label("Unit operations");
    assert_eq!(h.query_all_by_label("Default package · PR-BM").count(), 2);
    h.get_by_label("Stream table");
    let small = h.state().editor().canvas_rect;
    assert_eq!(small.width(), 290.0);
    assert!(small.height() < resized.height());
    assert!(small.left() < resized.left());
    assert!(800.0 - small.right() < WINDOW.x - resized.right());
    eframe::App::save(h.state_mut(), &mut storage);
    drop(h);

    let h = reopen(&storage, WINDOW);
    assert_eq!(h.state().editor().canvas_rect, resized);
    drop(h);

    // Missing, obsolete and unreadable preferences all use the first-run layout.
    let (key, value) = storage.0.into_iter().next().unwrap();
    for storage in [
        LayoutStorage::default(),
        LayoutStorage(BTreeMap::from([("workspace_layout_v0".into(), value)])),
        LayoutStorage(BTreeMap::from([(key, "malformed".into())])),
    ] {
        assert_eq!(
            reopen(&storage, WINDOW).state().editor().canvas_rect,
            original
        );
    }
}

fn layout_name(h: &Harness<FlowsheetApp>) -> String {
    use egui_kittest::kittest::NodeT;

    dropdown_trigger(h, "Layout")
        .accesskit_node()
        .data()
        .value()
        .unwrap()
        .into()
}

fn choose_layout(h: &mut Harness<FlowsheetApp>, label: &str) {
    use egui::accesskit::Role;

    if !h
        .ctx
        .content_rect()
        .contains_rect(dropdown_trigger(h, "Layout").rect())
    {
        dropdown_trigger(h, "Layout").focus();
        h.run();
    }
    dropdown_trigger(h, "Layout").click();
    h.run();
    h.get_by_role_and_label(Role::ListBoxOption, label).click();
    h.run();
    assert_eq!(layout_name(h), label);
}

#[test]
fn layout_presets_set_panel_visibility_and_sizes() {
    use egui::accesskit::{Role, Toggled};
    use egui_kittest::kittest::NodeT;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Light);
    let inspect = h.state().editor().canvas_rect;
    assert_eq!(layout_name(&h), "Inspect");
    for (name, expected) in [
        ("Draw", [true, true, false]),
        ("Review", [true, false, true]),
        ("Canvas only", [false, false, false]),
        ("Inspect", [true, true, true]),
    ] {
        open_menu_path(&mut h, &["View", "Layout"]);
        h.get_by_role_and_label(Role::MenuItemRadio, name).click();
        h.run();
        assert_eq!(layout_name(&h), name);
        for (panel, shown) in ["Inspector", "Palette", "Results"]
            .into_iter()
            .zip(expected)
        {
            let button = h.get_by_role_and_label(Role::Button, panel);
            assert_eq!(
                button.accesskit_node().data().toggled(),
                Some(Toggled::from(shown))
            );
        }
        let canvas = h.state().editor().canvas_rect;
        match name {
            "Draw" => assert_eq!(canvas.bottom(), inspect.bottom() + 180.0),
            "Review" => assert_eq!(canvas.bottom(), inspect.bottom() - 140.0),
            "Canvas only" => assert_eq!(canvas.width(), h.ctx.content_rect().width()),
            _ => assert_eq!(canvas, inspect),
        }
        open_menu_path(&mut h, &["View", "Layout"]);
        let active = h.get_by_role_and_label(Role::MenuItemRadio, name);
        assert_eq!(
            active.accesskit_node().data().toggled(),
            Some(Toggled::True)
        );
        key(&mut h, Key::Escape);
    }
}

#[test]
fn keyboard_resizes_the_workspace_panels_and_persists_a_custom_layout() {
    use egui::accesskit::Role;

    let mut storage = LayoutStorage::default();
    let open = |storage: &LayoutStorage| {
        harness(
            FlowsheetApp::with_demonstration().with_saved_workspace_layout(Some(storage)),
            egui::Theme::Light,
        )
    };
    let mut h = open(&storage);
    for (name, grow, shrink, axis) in [
        ("Palette width", Key::ArrowRight, Key::ArrowLeft, 0),
        ("Inspector width", Key::ArrowLeft, Key::ArrowRight, 0),
        ("Results height", Key::ArrowUp, Key::ArrowDown, 1),
    ] {
        for _ in 0..150 {
            if h.get_by_role_and_label(Role::Splitter, name).is_focused() {
                break;
            }
            key(&mut h, Key::Tab);
        }
        assert!(
            h.get_by_role_and_label(Role::Splitter, name).is_focused(),
            "{name}"
        );
        let before = h.state().editor().canvas_rect.size()[axis];
        key(&mut h, grow);
        assert_eq!(h.state().editor().canvas_rect.size()[axis], before - 24.0);
        key(&mut h, shrink);
        assert_eq!(h.state().editor().canvas_rect.size()[axis], before);
        key(&mut h, grow);
        assert!(h.get_by_role_and_label(Role::Splitter, name).is_focused());
    }
    let resized = h.state().editor().canvas_rect;
    assert_eq!(layout_name(&h), "Custom");
    eframe::App::save(h.state_mut(), &mut storage);
    let mut h = open(&storage);
    assert_eq!(layout_name(&h), "Custom");
    assert_eq!(h.state().editor().canvas_rect, resized);
    for (name, grow) in [
        ("Palette width", Key::ArrowRight),
        ("Inspector width", Key::ArrowLeft),
        ("Results height", Key::ArrowUp),
    ] {
        h.get_by_role_and_label(Role::Splitter, name).focus();
        h.run();
        for _ in 0..40 {
            key(&mut h, grow);
        }
        let canvas = h.state().editor().canvas_rect;
        assert!(
            canvas.width() >= 290.0 && canvas.height() >= 225.0,
            "{canvas:?}"
        );
        assert!(h.get_by_role_and_label(Role::Splitter, name).is_focused());
    }
}

#[test]
fn keyboard_splitter_focus_is_visible_in_each_theme() {
    use egui::{Shape, accesskit::Role};
    use engineering_desktop_style::theme::ThemePreset;

    for theme in ThemePreset::ALL {
        let storage = LayoutStorage(BTreeMap::from([(
            "desktop_theme_v1".into(),
            format!("{theme:?}"),
        )]));
        let mut h = harness(
            FlowsheetApp::with_demonstration().with_saved_workspace_layout(Some(&storage)),
            theme.base(),
        );
        let splitter = h.get_by_role_and_label(Role::Splitter, "Palette width");
        splitter.focus();
        h.run();
        let rect = h
            .get_by_role_and_label(Role::Splitter, "Palette width")
            .rect();
        assert!(h.output().shapes.iter().any(|entry| {
            matches!(&entry.shape, Shape::Rect(shape) if shape.rect == rect && shape.stroke.width > 0.0)
        }), "{theme:?}");
    }
}

#[test]
fn layout_custom_reset_and_canvas_only_shortcut_restore() {
    use egui::accesskit::Role;

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/demonstration.flowsheet.json");
    let mut h = harness(FlowsheetApp::with_file(path), egui::Theme::Dark);
    let inspect = h.state().editor().canvas_rect;
    choose_layout(&mut h, "Review");
    let review = h.state().editor().canvas_rect;
    drag(
        &mut h,
        review.center_bottom() + vec2(0.0, 2.0),
        review.center_bottom() + vec2(0.0, 44.0),
    );
    let resized = h.state().editor().canvas_rect;
    assert!(resized.height() > review.height());
    assert_eq!(layout_name(&h), "Custom");
    dropdown_trigger(&h, "Layout").focus();
    h.run();
    key(&mut h, Key::Enter);
    assert!(
        h.get_by_role_and_label(Role::ListBoxOption, "Draw")
            .is_focused()
    );
    key(&mut h, Key::Escape);
    key(&mut h, Key::F11);
    assert_eq!(layout_name(&h), "Canvas only");
    assert!(h.state().editor().canvas_rect.height() > resized.height());
    key(&mut h, Key::F11);
    assert_eq!(layout_name(&h), "Custom");
    assert_eq!(h.state().editor().canvas_rect, resized);
    choose_layout(&mut h, "Review");
    assert_eq!(h.state().editor().canvas_rect, review);
    open_menu_path(&mut h, &["View"]);
    h.get_by_role_and_label(Role::MenuItem, "Reset layout")
        .click();
    h.run();
    assert_eq!(layout_name(&h), "Inspect");
    assert_eq!(h.state().editor().canvas_rect, inspect);
    assert!(!h.state().editor().is_modified());
}

#[test]
fn legacy_layout_loads_and_canvas_only_restores_it_after_relaunch() {
    let mut storage = LayoutStorage(BTreeMap::from([(
        "workspace_layout_v1".into(),
        "(palette: (visible: false, preferred_size: Some(212.0)), inspector: (visible: true, preferred_size: Some(268.0)), results: (visible: true, preferred_size: Some(240.0)))".into(),
    )]));
    let open = |storage: &LayoutStorage| {
        harness(
            FlowsheetApp::with_demonstration().with_saved_workspace_layout(Some(storage)),
            egui::Theme::Dark,
        )
    };
    let mut h = open(&storage);
    assert_eq!(layout_name(&h), "Custom");
    assert!(h.query_by_label("Unit operations").is_none());
    let legacy = h.state().editor().canvas_rect;
    assert_eq!(WINDOW.x - legacy.right(), 268.0);
    key(&mut h, Key::F11);
    eframe::App::save(h.state_mut(), &mut storage);
    assert!(storage.0.contains_key("workspace_layout_v2"));
    let mut h = open(&storage);
    assert_eq!(layout_name(&h), "Canvas only");
    key(&mut h, Key::F11);
    assert_eq!(layout_name(&h), "Custom");
    assert_eq!(h.state().editor().canvas_rect, legacy);
}

#[test]
fn layout_presets_leave_canvas_space_at_the_minimum_window_and_maximum_scale() {
    let storage = LayoutStorage(BTreeMap::from([(
        "desktop_appearance_v1".into(),
        "(density: Comfortable)".into(),
    )]));
    let mut h = harness_at_scale(
        FlowsheetApp::with_demonstration().with_saved_workspace_layout(Some(&storage)),
        egui::Theme::Dark,
        vec2(800.0, 500.0),
        2.0,
    );
    let inspect_height = h.state().editor().canvas_rect.height();
    choose_layout(&mut h, "Canvas only");
    let full = h.state().editor().canvas_rect;
    assert!(full.is_positive());
    for preset in ["Inspect", "Draw", "Review"] {
        choose_layout(&mut h, preset);
        let canvas = h.state().editor().canvas_rect;
        assert!(
            canvas.width() >= full.width() * 0.4 - 1.0,
            "{preset}: {canvas:?}"
        );
        // Review still reserves as much room as Inspect in a short window.
        let minimum_height = inspect_height.max(full.height() * 0.4);
        assert!(
            canvas.height() >= minimum_height - 1.0,
            "{preset}: {canvas:?}"
        );
        assert!(h.ctx.content_rect().contains_rect(canvas));
    }
}

#[test]
fn snapshot_review_layout_dark() {
    let mut app = FlowsheetApp::with_demonstration();
    solve_now(&mut app);
    let mut h = harness(app, egui::Theme::Dark);
    choose_layout(&mut h, "Review");
    h.get_by_label("Stream table").click();
    h.event(Event::PointerGone);
    h.run();
    check_snapshot(&mut h, "layout_review_dark");
}

fn key(h: &mut Harness<FlowsheetApp>, key: Key) {
    key_with_modifiers(h, key, Modifiers::default());
}

fn type_and_accept(h: &mut Harness<FlowsheetApp>, text: &str) {
    h.event(Event::Text(text.into()));
    key(h, Key::Enter);
}

fn key_with_modifiers(h: &mut Harness<FlowsheetApp>, key: Key, modifiers: Modifiers) {
    for pressed in [true, false] {
        h.event(Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        });
    }
    // Step instead of `run`: a started solve keeps requesting repaints.
    h.step();
    h.step();
}

// Keep the worker at a progress notification until the returned sender drops.
// The detached context keeps its repaint observer off the harness thread.
fn start_held_solve(h: &mut Harness<FlowsheetApp>) -> std::sync::mpsc::Sender<()> {
    let repaint = egui::Context::default();
    let (release, hold) = std::sync::mpsc::channel();
    let hold = std::sync::Mutex::new(hold);
    repaint.set_repaint_observer(move |_| {
        let _ = hold.lock().unwrap().recv();
    });
    h.state_mut().editor_mut().start_solve(Some(repaint));
    release
}

#[test]
fn menu_bar_arrows_move_between_triggers_and_open_menus() {
    use egui::accesskit::{HasPopup, Role};
    use egui_kittest::kittest::NodeT;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Dark);
    assert!(h.query_by_label("Demonstration").is_none());
    let bar = h.get_by_role(Role::MenuBar);
    let order = [
        "File",
        "Edit",
        "View",
        "Insert",
        "Flowsheet",
        "Tools",
        "Help",
    ];
    for label in order {
        let trigger = bar.get_by_role_and_label(Role::MenuItem, label);
        assert_eq!(trigger.accesskit_node().has_popup(), Some(HasPopup::Menu));
        assert_eq!(trigger.accesskit_node().data().is_expanded(), Some(false));
    }

    key(&mut h, Key::Tab);
    assert!(h.get_by_role_and_label(Role::MenuItem, "File").is_focused());
    key(&mut h, Key::ArrowLeft);
    assert!(h.get_by_role_and_label(Role::MenuItem, "Help").is_focused());
    key(&mut h, Key::ArrowRight);
    assert!(h.get_by_role_and_label(Role::MenuItem, "File").is_focused());
    assert!(h.query_by_role(Role::Menu).is_none());

    key(&mut h, Key::Enter);
    let file = h.get_by_role_and_label(Role::MenuItem, "File");
    assert_eq!(file.accesskit_node().data().is_expanded(), Some(true));
    let file_commands = file.get_by_role_and_label(Role::Menu, "File");
    assert!(file_commands.query_by_label("Load demonstration").is_none());
    assert!(
        file_commands
            .query_by_label("Load recycle demonstration")
            .is_none()
    );
    assert!(
        file_commands
            .get_by_role_and_label(Role::MenuItem, "New project…")
            .is_focused()
    );
    for label in &order[1..5] {
        key(&mut h, Key::ArrowRight);
        assert_eq!(
            h.get_by_role_and_label(Role::MenuItem, label)
                .accesskit_node()
                .data()
                .is_expanded(),
            Some(true),
        );
    }
    let flowsheet = h.get_by_role_and_label(Role::MenuItem, "Flowsheet");
    assert_eq!(flowsheet.accesskit_node().data().is_expanded(), Some(true));
    let commands = flowsheet.get_by_role_and_label(Role::Menu, "Flowsheet");
    assert!(commands.get_by_label("Solve").is_focused());
    assert!(
        commands
            .get_by_role_and_label(Role::MenuItem, "Cancel")
            .accesskit_node()
            .is_disabled()
    );
    assert_eq!(
        h.get_by_role_and_label(Role::MenuItem, "File")
            .accesskit_node()
            .data()
            .is_expanded(),
        Some(false)
    );
    key(&mut h, Key::ArrowDown);
    assert!(
        h.get_by_role_and_label(Role::MenuItemCheckBox, "Auto-solve after edits")
            .is_focused()
    );
    key(&mut h, Key::ArrowUp);
    assert!(h.get_by_label("Solve").is_focused());
    for label in &order[5..] {
        key(&mut h, Key::ArrowRight);
        assert!(h.query_by_role_and_label(Role::Menu, label).is_some());
    }
    key(&mut h, Key::ArrowRight);
    assert!(h.get_by_label("New project…").is_focused());
    key(&mut h, Key::ArrowRight);
    key(&mut h, Key::ArrowRight);
    assert!(
        h.get_by_role_and_label(Role::MenuItem, "Fit view")
            .is_focused()
    );
}

#[test]
fn menu_commands_activate_and_escape_restores_the_trigger() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Dark);
    let cooler = unit_of_kind(&h, UnitKind::Cooler);
    h.state_mut().editor_mut().selection = Some(Selection::Unit(cooler));
    key(&mut h, Key::Tab);
    key(&mut h, Key::ArrowRight);
    key(&mut h, Key::ArrowRight);
    key(&mut h, Key::Space);
    for _ in 0..4 {
        key(&mut h, Key::ArrowDown);
    }
    assert!(
        h.get_by_label("Copy stream table (tab-separated)")
            .is_focused()
    );
    key(&mut h, Key::Space);
    feedback_text(&h, "Stream table copied");
    assert!(h.get_by_role_and_label(Role::MenuItem, "View").is_focused());
    assert!(h.query_by_role(Role::Menu).is_none());

    key(&mut h, Key::ArrowRight);
    key(&mut h, Key::ArrowRight);
    key(&mut h, Key::ArrowDown);
    assert!(h.get_by_label("Solve").is_focused());
    key(&mut h, Key::Escape);
    let flowsheet = h.get_by_role_and_label(Role::MenuItem, "Flowsheet");
    assert!(flowsheet.is_focused());
    assert_eq!(flowsheet.accesskit_node().data().is_expanded(), Some(false));
    assert!(h.query_by_role(Role::Menu).is_none());
    let ed = h.state().editor();
    assert_eq!(ed.selection, Some(Selection::Unit(cooler)));
    assert!(!ed.is_solving());
    assert!(ed.results.is_none());

    for _ in 0..3 {
        key(&mut h, Key::ArrowRight);
    }
    key(&mut h, Key::Enter);
    key(&mut h, Key::Enter);
    h.get_by_role_and_label(Role::TabPanel, "Properties");
    h.get_by_label("Component database");
    assert!(h.query_by_role(Role::Menu).is_none());
}

fn open_menu_path(h: &mut Harness<FlowsheetApp>, path: &[&str]) {
    use egui::accesskit::Role;

    for (index, label) in path.iter().enumerate() {
        let trigger = h.get_by_role_and_label(Role::MenuItem, label);
        if index == 0 {
            trigger.click();
            h.run();
        } else {
            trigger.focus();
            h.run();
            key(h, Key::ArrowRight);
        }
    }
}

#[test]
fn view_submenu_arrows_return_to_the_parent_and_preserve_radio_state() {
    use egui::accesskit::{Role, Toggled};
    use egui_kittest::kittest::NodeT;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Light);
    open_menu_path(&mut h, &["View", "Stream overlay"]);
    let drafting = h.get_by_role_and_label(Role::MenuItemRadio, "Drafting view");
    assert!(drafting.is_focused());
    assert_eq!(
        drafting.accesskit_node().data().toggled(),
        Some(Toggled::True)
    );
    key(&mut h, Key::ArrowLeft);
    let overlay = h.get_by_role_and_label(Role::MenuItem, "Stream overlay");
    assert!(overlay.is_focused());
    assert_eq!(overlay.accesskit_node().data().is_expanded(), Some(false));
    assert!(h.query_by_role_and_label(Role::Menu, "View").is_some());

    key(&mut h, Key::ArrowDown);
    let specified = h.get_by_role_and_label(Role::MenuItemCheckBox, "Specified inputs");
    assert!(specified.is_focused());
    assert_eq!(
        specified.accesskit_node().data().toggled(),
        Some(Toggled::False)
    );
    key(&mut h, Key::ArrowDown);
    key(&mut h, Key::ArrowRight);
    let system = h.get_by_role_and_label(Role::MenuItemRadio, "Follow system");
    assert!(system.is_focused());
    assert_eq!(
        system.accesskit_node().data().toggled(),
        Some(Toggled::True)
    );
    key(&mut h, Key::ArrowLeft);
    assert!(
        h.get_by_role_and_label(Role::MenuItem, "Theme")
            .is_focused()
    );
}

#[test]
fn edit_menu_exposes_shortcuts_and_uses_the_same_rename_action_as_f2() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Dark);
    let feed = unit_of_kind(&h, UnitKind::Feed);
    let original = &h.state().editor().fs.unit(feed).unwrap().name;
    let undo = format!("Undo rename {original}");
    h.state_mut().editor_mut().selection = Some(Selection::Unit(feed));
    open_menu_path(&mut h, &["Edit"]);
    for (label, reason) in [
        ("Undo", "Nothing to undo."),
        ("Redo", "Nothing to redo."),
        ("Paste", "Copy or cut a unit first."),
    ] {
        let item = h.get_by_role_and_label(Role::MenuItem, label);
        assert!(item.accesskit_node().is_disabled());
        assert_eq!(item.accesskit_node().data().description(), Some(reason));
    }
    for (label, shortcut) in [
        ("Cut", "Ctrl+X"),
        ("Copy", "Ctrl+C"),
        ("Duplicate", "Ctrl+D"),
    ] {
        let item = h.get_by_role_and_label(Role::MenuItem, label);
        assert!(!item.accesskit_node().is_disabled());
        assert_eq!(
            item.accesskit_node().data().keyboard_shortcut(),
            Some(shortcut)
        );
    }
    let rename = h.get_by_role_and_label(Role::MenuItem, "Rename tag…");
    assert_eq!(
        rename.accesskit_node().data().keyboard_shortcut(),
        Some("F2")
    );
    rename.click();
    h.run();
    let dialog = h.get_by_role_and_label(Role::Dialog, "Rename tag");
    assert!(
        dialog
            .get_by_role_and_label(Role::TextInput, "Tag")
            .is_focused()
    );
    h.event(Event::Text("   Feed renamed  ".into()));
    h.run();
    key(&mut h, Key::Enter);
    assert_eq!(
        h.state().editor().fs.unit(feed).unwrap().name,
        "Feed renamed"
    );

    assert!(h.get_by_role_and_label(Role::MenuItem, "Edit").is_focused());
    key(&mut h, Key::F2);
    h.get_by_role_and_label(Role::Dialog, "Rename tag");
    key(&mut h, Key::Backspace);
    type_and_accept(&mut h, "   ");
    h.get_by_role_and_label(Role::Dialog, "Rename tag")
        .get_by_label("Enter a tag.");
    assert_eq!(
        h.state().editor().fs.unit(feed).unwrap().name,
        "Feed renamed"
    );
    key(&mut h, Key::Escape);
    open_menu_path(&mut h, &["Edit"]);
    h.get_by_role_and_label(Role::MenuItem, &undo);
    h.get_by_role_and_label(Role::MenuItem, "Delete").click();
    h.run();
    h.get_by_role_and_label(Role::Dialog, "Delete selection")
        .get_by_role_and_label(Role::Button, "Delete")
        .click();
    h.run();
    assert!(h.state().editor().fs.unit(feed).is_none());
}

#[test]
fn edit_menu_runs_history_and_clipboard_commands() {
    use egui::accesskit::Role;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Dark);
    let feed = unit_of_kind(&h, UnitKind::Feed);
    let ed = h.state().editor();
    let original = ed.fs.unit(feed).unwrap().clone();
    let fractions = ed.feeds[&feed].clone();
    let units = ed.fs.units().count();
    let streams = ed.fs.streams().count();
    h.state_mut().editor_mut().selection = Some(Selection::Unit(feed));
    let click = |h: &mut Harness<FlowsheetApp>, label: &str| {
        open_menu_path(h, &["Edit"]);
        h.get_by_role_and_label(Role::MenuItem, label).click();
        h.run();
    };

    click(&mut h, "Cut");
    assert!(h.state().editor().fs.unit(feed).is_none());
    click(&mut h, &format!("Undo cut {}", original.name));
    assert_eq!(h.state().editor().fs.unit(feed), Some(&original));
    assert_eq!(h.state().editor().fs.streams().count(), streams);
    click(&mut h, &format!("Redo cut {}", original.name));
    assert!(h.state().editor().fs.unit(feed).is_none());
    // Shift+Z with no redo available must leave the preceding cut in effect.
    key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
    assert!(h.state().editor().fs.unit(feed).is_none());

    click(&mut h, "Paste");
    let ed = h.state().editor();
    let Some(Selection::Unit(pasted)) = ed.selection else {
        panic!("pasted unit selected")
    };
    assert_eq!(ed.fs.unit(pasted).unwrap().spec, original.spec);
    assert_eq!(ed.feeds[&pasted], fractions);
    assert_eq!(ed.fs.streams().count(), streams - 1);

    click(&mut h, "Copy");
    click(&mut h, "Paste");
    click(&mut h, "Duplicate");
    assert_eq!(h.state().editor().fs.units().count(), units + 2);
    key_with_modifiers(&mut h, Key::X, Modifiers::COMMAND);
    assert_eq!(h.state().editor().fs.units().count(), units + 1);
    key_with_modifiers(&mut h, Key::V, Modifiers::COMMAND);
    assert_eq!(h.state().editor().fs.units().count(), units + 2);
}

#[test]
fn insert_menu_places_boundaries_and_units_from_palette_categories() {
    use egui::accesskit::Role;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Dark);
    open_menu_path(&mut h, &["Insert"]);
    let insert = h.get_by_role_and_label(Role::Menu, "Insert");
    for label in [
        "Feed",
        "Product",
        "Energy source",
        "Energy sink",
        "Connect…",
        "Connect energy stream…",
    ] {
        insert.get_by_role_and_label(Role::MenuItem, label);
    }
    insert
        .get_by_role_and_label(Role::MenuItem, "Energy sink")
        .click();
    h.run();
    unit_of_kind(&h, UnitKind::EnergySink);

    open_menu_path(&mut h, &["Insert", "Unit operation", "Pressure change"]);
    let pressure = h.get_by_role_and_label(Role::Menu, "Pressure change");
    pressure
        .get_by_role_and_label(Role::MenuItem, "Pump")
        .click();
    h.run();
    unit_of_kind(&h, UnitKind::Pump);
    assert!(h.query_by_role(Role::Menu).is_none());
}

#[test]
fn tools_groups_unique_commands_in_all_theme_presets() {
    use egui::accesskit::Role;
    use engineering_desktop_style::theme::ThemePreset;

    for theme in ThemePreset::ALL {
        let storage = LayoutStorage(BTreeMap::from([(
            "desktop_theme_v1".into(),
            format!("{theme:?}"),
        )]));
        let app = FlowsheetApp::with_demonstration().with_saved_workspace_layout(Some(&storage));
        let mut h = harness(app, theme.base());
        assert_eq!(h.query_all_by_label("Default package · PR-BM").count(), 2);
        h.get_by_role_and_label(Role::Button, "Change package");
        open_menu_path(&mut h, &["Tools"]);
        let tools = h.get_by_role_and_label(Role::Menu, "Tools");
        let mut previous = f32::NEG_INFINITY;
        for (heading, rows) in [
            (
                "Properties",
                [
                    "Components…",
                    "Property package…",
                    "Utilities…",
                    "Property analysis…",
                    "Calculate phase plot",
                ]
                .as_slice(),
            ),
            (
                "Studies",
                &["Sensitivity and case studies…", "PI inventory study…"],
            ),
            (
                "Catalogs",
                &["Browse packings", "Browse local catalog", "Worksheet"],
            ),
        ] {
            let top = tools
                .get_by_role_and_label(Role::Label, heading)
                .rect()
                .top();
            assert!(top > previous, "{theme:?} · {heading}");
            previous = top;
            for label in rows {
                let row = tools.get_by_role_and_label(Role::MenuItem, label);
                assert!(row.rect().top() > previous, "{theme:?} · {label}");
                previous = row.rect().top();
            }
        }
        for label in [
            "Edit components",
            "Property model…",
            "Change model",
            "Change package",
            "Utility profile actions",
            "Analysis actions",
            "Study actions",
            "Column catalogs",
        ] {
            assert!(
                tools
                    .query_by_role_and_label(Role::MenuItem, label)
                    .is_none()
            );
        }
    }
}

#[test]
fn tools_and_help_open_their_workspaces_and_dialogs() {
    use egui::accesskit::Role;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Dark);
    open_menu_path(&mut h, &["Tools"]);
    let tools = h.get_by_role_and_label(Role::Menu, "Tools");
    for label in ["Components…", "Property package…", "PI inventory study…"] {
        tools.get_by_role_and_label(Role::MenuItem, label);
    }
    tools
        .get_by_role_and_label(Role::MenuItem, "Utilities…")
        .click();
    h.run();
    assert!(property_section(&h, "Utilities").is_focused());
    open_menu_path(&mut h, &["Tools"]);
    h.get_by_role_and_label(Role::MenuItem, "Property analysis…")
        .click();
    h.run();
    assert!(property_section(&h, "Property analysis").is_focused());

    open_menu_path(&mut h, &["Help"]);
    let help = h.get_by_role_and_label(Role::Menu, "Help");
    for label in [
        "Keyboard shortcuts",
        "Symbol reference (ISO 10628)",
        "Units and conventions",
    ] {
        help.get_by_role_and_label(Role::MenuItem, label);
    }
    help.get_by_role_and_label(Role::MenuItem, "Units and conventions")
        .click();
    h.run();
    let units = h.get_by_role_and_label(Role::Dialog, "Units and conventions");
    for label in ["Specified", "Calculated", "Default", "Required"] {
        units.get_by_label_contains(label);
    }
    units.get_by_role_and_label(Role::Button, "Close").click();
    h.run();
    open_menu_path(&mut h, &["Help"]);
    h.get_by_role_and_label(Role::MenuItem, "About").click();
    h.run();
    let about = h.get_by_role_and_label(Role::Dialog, "About");
    about.get_by_label(concat!("Application version ", env!("CARGO_PKG_VERSION")));
    let package = h.state().editor().package.as_ref().unwrap();
    let prepared = package.prepare().unwrap();
    let provenance = prepared.provenance();
    about.get_by_label(&format!(
        "Property package · {}",
        package.variant.descriptor().display_name
    ));
    about.get_by_label(package.variant.descriptor().maturity.label());
    about.get_by_label(&format!(
        "Model · {} ({})",
        provenance.model, provenance.model_version
    ));
    about.get_by_label(&format!(
        "Data · {} ({})",
        provenance.data, provenance.data_version
    ));
    about.get_by_role_and_label(Role::Button, "Close").click();
    h.run();
    key_with_modifiers(&mut h, Key::Slash, Modifiers::COMMAND);
    let shortcuts = h.get_by_role_and_label(Role::Dialog, "Keyboard shortcuts");
    shortcuts.get_by_label("F2");
    for shortcut in [
        "Ctrl+= / Ctrl++",
        "Ctrl+−",
        "Ctrl+0",
        "Ctrl+Y / Ctrl+Shift+Z",
    ] {
        shortcuts.get_by_label(shortcut);
    }
    shortcuts.get_by_label("Filter units");
    shortcuts.get_by_label("Drag from an outlet to an inlet to connect.");
    key(&mut h, Key::Slash);
    h.get_by_role_and_label(Role::Dialog, "Keyboard shortcuts");
    assert!(
        h.query_by_role_and_label(Role::TextInput, "Filter units")
            .is_none()
    );
}

#[test]
fn tools_opens_independent_studies_for_both_workspaces() {
    use egui::accesskit::Role;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Dark);
    open_menu_path(&mut h, &["Tools"]);
    h.get_by_role_and_label(Role::MenuItem, "Sensitivity and case studies…")
        .click();
    h.run();
    let window = h.get_by_role_and_label(Role::Dialog, "Sensitivity and case studies");
    window.get_by_role_and_label(Role::ComboBox, "Input unit");
    window.get_by_label("Properties").click();
    h.run();
    let window = h.get_by_role_and_label(Role::Dialog, "Sensitivity and case studies");
    window.get_by_label("Baseline for TP equilibrium");
    window.get_by_label("Linear grid");
    window.get_by_label("Case rows");
    window.get_by_label("Concurrent workers");
}

#[test]
fn case_study_window_enters_and_returns_focus_from_tools_and_search() {
    use egui::accesskit::Role;

    let mut app = FlowsheetApp::with_demonstration();
    app.editor_mut().units = thermo_desktop::units::DisplayUnits::Si;
    let mut h = harness(app, egui::Theme::Dark);
    let title = "Sensitivity and case studies";
    let launcher = "Sensitivity and case studies…";
    let open = "Open saved study run…";
    open_menu_path(&mut h, &["Tools"]);
    h.get_by_role_and_label(Role::MenuItem, launcher).focus();
    h.run();
    key(&mut h, Key::Enter);
    assert!(
        h.get_by_role_and_label(Role::Dialog, title)
            .get_by_label(open)
            .is_focused()
    );

    h.get_by_role_and_label(Role::Dialog, title)
        .get_by_label("Properties")
        .click();
    h.run();
    h.get_by_role_and_label(Role::TextInput, "Temperature (K)")
        .focus();
    h.run();
    key(&mut h, Key::Escape);
    h.get_by_role_and_label(Role::Dialog, title);
    assert!(h.get_by_label(open).is_focused());
    key(&mut h, Key::Escape);
    assert!(h.query_by_role_and_label(Role::Dialog, title).is_none());
    assert!(
        h.get_by_role_and_label(Role::MenuItem, "Tools")
            .is_focused()
    );

    let canvas = "Flowsheet canvas";
    h.get_by_role_and_label(Role::Pane, canvas).focus();
    h.run();
    open_command_search(&mut h);
    search_for(&mut h, title);
    key(&mut h, Key::Enter);
    h.run();
    assert!(
        h.get_by_role_and_label(Role::Dialog, title)
            .get_by_label(open)
            .is_focused()
    );
    h.get_by_label("Input unit").click();
    h.run();
    assert!(egui::Popup::is_any_open(&h.ctx));
    key(&mut h, Key::Escape);
    h.get_by_role_and_label(Role::Dialog, title);
    assert!(!egui::Popup::is_any_open(&h.ctx));
    key(&mut h, Key::Escape);
    assert!(h.query_by_role_and_label(Role::Dialog, title).is_none());
    assert!(h.get_by_role_and_label(Role::Pane, canvas).is_focused());

    open_menu_path(&mut h, &["Tools"]);
    h.get_by_role_and_label(Role::MenuItem, launcher).click();
    h.run();
    h.get_by_role_and_label(Role::Dialog, title)
        .get_by_role_and_label(Role::Button, "Close window")
        .focus();
    h.run();
    key(&mut h, Key::Enter);
    assert!(h.query_by_role_and_label(Role::Dialog, title).is_none());
}

#[test]
fn study_actions_share_command_reasons_and_stay_docked_at_large_scale() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let mut h = harness_at_scale(
        FlowsheetApp::with_demonstration(),
        egui::Theme::Light,
        vec2(900.0, 550.0),
        2.0,
    );
    open_command_search(&mut h);
    search_for(&mut h, "Sensitivity and case studies");
    key(&mut h, Key::Enter);
    h.run();
    let run = h.get_by_role_and_label(Role::Button, "Run study");
    let reason = "Add an input to plan the study.";
    assert!(run.accesskit_node().is_disabled());
    assert_eq!(run.accesskit_node().data().description(), Some(reason));
    let dock = run.rect();
    assert!(h.ctx.content_rect().contains_rect(dock));
    assert!(
        h.ctx
            .content_rect()
            .contains_rect(h.get_by_label("Recent study runs").rect())
    );
    h.get_by_label("Point timeout (s)").scroll_to_me();
    h.run();
    assert_eq!(
        h.get_by_role_and_label(Role::Button, "Run study").rect(),
        dock
    );

    open_command_search(&mut h);
    for (label, disabled) in [
        ("Open saved study run…", None),
        ("Run study", Some(reason)),
        ("Cancel study", Some("No study is running.")),
        (
            "Resume ordered study",
            Some("Open a saved ordered study first."),
        ),
        (
            "Export study CSV…",
            Some("Run a study or open a saved study first."),
        ),
    ] {
        search_for(&mut h, label.trim_end_matches('…'));
        let item = h.get_by_role_and_label(Role::ListItem, label);
        assert_eq!(
            item.accesskit_node().is_disabled(),
            disabled.is_some(),
            "{label}"
        );
        if let Some(disabled) = disabled {
            assert_eq!(
                item.accesskit_node().data().description(),
                Some(format!("Commands. {disabled}").as_str())
            );
        }
    }
}

#[test]
fn study_case_cells_and_grid_endpoints_follow_their_bound_inputs() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use engineering_desktop_style::theme::ThemePreset;

    for theme in ThemePreset::ALL {
        let storage = LayoutStorage(BTreeMap::from([
            ("desktop_theme_v1".into(), format!("{theme:?}")),
            (
                "desktop_units_and_numbers_v1".into(),
                "(overrides: {pressure: bar_gauge}, decimal: Comma)".into(),
            ),
        ]));
        let app = FlowsheetApp::with_demonstration().with_saved_workspace_layout(Some(&storage));
        let mut h = harness(app, theme.base());
        open_menu_path(&mut h, &["Tools"]);
        h.get_by_role_and_label(Role::MenuItem, "Sensitivity and case studies…")
            .click();
        h.run();
        h.get_by_role_and_label(Role::Dialog, "Sensitivity and case studies")
            .get_by_label("Properties")
            .click();
        h.run();
        let choose = |h: &mut Harness<FlowsheetApp>, menu, item| {
            h.get_by_label(menu).scroll_to_me();
            h.run();
            h.get_by_label(menu).click_accesskit();
            h.run();
            h.get_by_role_and_label(Role::Button, item)
                .click_accesskit();
            h.run();
        };
        let type_value = |h: &mut Harness<FlowsheetApp>, name: &str, value: &str| {
            h.get_by_role_and_label(Role::TextInput, name).focus();
            h.run();
            h.event(Event::Text(value.into()));
            h.run();
        };
        let assert_value = |h: &Harness<FlowsheetApp>, name, expected| {
            let field = h.get_by_role_and_label(Role::TextInput, name);
            assert_eq!(field.accesskit_node().data().value(), Some(expected));
        };
        let temperature = "Temperature (°C)";
        let pressure = "Absolute pressure (bar(a))";
        type_value(&mut h, temperature, "27,1");
        type_value(&mut h, pressure, "1,5");
        let components = h
            .state()
            .editor()
            .package
            .as_ref()
            .unwrap()
            .components
            .clone();
        for (index, component) in components.iter().enumerate() {
            type_value(
                &mut h,
                &format!("{component} (mol%)"),
                if index == 0 { "100" } else { "0" },
            );
        }
        choose(&mut h, "Add input…", temperature);
        choose(&mut h, "Add output…", "Molar enthalpy (kJ/kmol)");
        type_value(&mut h, "Start", "27,1");
        type_value(&mut h, "End", "47,35");
        h.get_by_label("5 planned points");
        h.get_by_label("Remove input Temperature (°C)")
            .click_accesskit();
        h.run();
        choose(&mut h, "Add input…", pressure);
        h.get_by_label("Grid input · Absolute pressure (bar(a))");
        assert_value(&h, "Start", "");
        assert_value(&h, "End", "");
        h.get_by_label("Enter a finite number for Grid start.");

        h.get_by_label("Case rows").click();
        h.run();
        choose(&mut h, "Add input…", temperature);
        h.get_by_label("Add case").scroll_to_me();
        h.run();
        h.get_by_label("Add case").click_accesskit();
        h.run();
        type_value(&mut h, "Case 1 · Absolute pressure (bar(a))", "1,5");
        type_value(&mut h, "Case 1 · Temperature (°C)", "27,1");
        type_value(&mut h, "Case 2 · Temperature (°C)", "47,35");
        h.get_by_label("Remove input Absolute pressure (bar(a))")
            .click_accesskit();
        h.run();
        choose(&mut h, "Add input…", pressure);
        assert_value(&h, "Case 1 · Temperature (°C)", "27,1");
        assert_value(&h, "Case 2 · Temperature (°C)", "47,35");
        assert_value(&h, "Case 1 · Absolute pressure (bar(a))", "");
        assert_value(&h, "Case 2 · Absolute pressure (bar(a))", "");
        h.get_by_label("2 planned points");
        h.get_by_label("Add case").click_accesskit();
        h.run();
        h.get_by_label("3 planned points");
        let run = h.get_by_role_and_label(Role::Button, "Run study");
        assert!(!run.accesskit_node().is_disabled());
        assert!(h.ctx.content_rect().contains_rect(run.rect()));
        let dialog = h.get_by_role_and_label(Role::Dialog, "Sensitivity and case studies");
        let last = dialog.get_by_role_and_label(Role::TextInput, "Case 3 · Temperature (°C)");
        assert!(dialog.rect().contains_rect(last.rect()));
        assert_eq!(
            last.accesskit_node().data().description(),
            Some("Default. Uses the captured baseline")
        );
        assert_eq!(
            dialog
                .get_by_role_and_label(Role::TextInput, "Case 1 · Temperature (°C)")
                .accesskit_node()
                .data()
                .description(),
            Some("Specified")
        );
        if theme == ThemePreset::DarkClassic {
            h.get_by_label("Run study").scroll_to_me();
            h.event(Event::PointerGone);
            h.run();
            check_snapshot(&mut h, "study_case_inputs_dark");
        }
        h.state_mut().editor_mut().units = thermo_desktop::units::DisplayUnits::Si;
        h.run();
        assert_value(&h, "Temperature (K)", "300,25");
        assert_value(&h, "Absolute pressure (bar(a))", "1,5");
        assert_value(&h, "Case 1 · Temperature (K)", "300,25");
        assert_value(&h, "Case 2 · Temperature (K)", "320,5");
    }
}

fn open_canvas_command(h: &mut Harness<FlowsheetApp>, command: &str) {
    use egui::accesskit::Role;

    let menu = if command == "Connect…" {
        "Insert"
    } else {
        "Flowsheet"
    };
    if !h.get_by_role_and_label(Role::MenuItem, menu).is_focused() {
        h.get_by_role_and_label(Role::MenuItem, menu).focus();
        h.run();
    }
    key(h, Key::ArrowUp);
    for _ in 0..6 {
        if h.get_by_role_and_label(Role::MenuItem, command)
            .is_focused()
        {
            key(h, Key::Enter);
            return;
        }
        key(h, Key::ArrowUp);
    }
    panic!("{menu} menu did not focus {command}");
}

#[test]
fn keyboard_selects_equipment_and_streams_and_opens_their_inspectors() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Dark);
    let valve = unit_of_kind(&h, UnitKind::Valve);

    for (label, selection, inspector, tag) in [
        ("V-100 (Valve)", Selection::Unit(valve), "Tag", "V-100"),
        (
            "separator_vapor (Material stream)",
            Selection::Stream(StreamId(6)),
            "Stream",
            "separator_vapor",
        ),
        (
            "separator_liquid (Material stream)",
            Selection::Stream(StreamId(7)),
            "Stream",
            "separator_liquid",
        ),
    ] {
        open_canvas_command(&mut h, "Equipment and streams…");
        let dialog = h.get_by_role_and_label(Role::Dialog, "Equipment and streams");
        assert!(dialog.accesskit_node().data().is_modal());
        let list = dialog.get_by_role_and_label(Role::ListBox, "Equipment and streams");
        assert_eq!(
            list.get_by_role_and_label(Role::ListBoxOption, "V-100 (Valve)")
                .accesskit_node()
                .is_selected(),
            Some(h.state().editor().selection == Some(Selection::Unit(valve)))
        );
        for _ in 0..16 {
            if h.get_by_role_and_label(Role::ListBoxOption, label)
                .is_focused()
            {
                break;
            }
            key(&mut h, Key::ArrowDown);
        }
        assert!(
            h.get_by_role_and_label(Role::ListBoxOption, label)
                .is_focused()
        );
        key(&mut h, Key::Enter);
        assert!(h.query_by_role(Role::Dialog).is_none());
        assert!(
            h.get_by_role_and_label(Role::MenuItem, "Flowsheet")
                .is_focused()
        );

        assert_eq!(h.state().editor().selection, Some(selection));
        assert_eq!(
            h.get_by_role_and_label(Role::TextInput, inspector)
                .accesskit_node()
                .data()
                .value(),
            Some(tag)
        );
    }
}

fn open_command_search(h: &mut Harness<FlowsheetApp>) {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    key_with_modifiers(h, Key::K, Modifiers::COMMAND);
    h.run();
    let dialog = h.get_by_role_and_label(Role::Dialog, "Command search");
    assert!(dialog.accesskit_node().data().is_modal());
    let field = dialog.get_by_role(Role::TextInput);
    assert!(field.accesskit_node().is_focused_in_tree());
}

fn search_for(h: &mut Harness<FlowsheetApp>, query: &str) {
    key_with_modifiers(h, Key::A, Modifiers::COMMAND);
    h.event(Event::Text(query.into()));
    h.run();
}

#[test]
fn command_search_lists_layout_presets_and_reset() {
    use egui::accesskit::Role;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Light);
    open_command_search(&mut h);
    for label in ["Draw", "Inspect", "Canvas only", "Reset layout", "Review"] {
        search_for(&mut h, label);
        h.get_by_role_and_label(Role::ListItem, label);
    }
    key(&mut h, Key::Enter);
    assert_eq!(layout_name(&h), "Review");
}

#[test]
fn example_picker_opens_bundled_cases_and_saves_an_independent_copy() {
    use egui::accesskit::Role;

    let mut h = harness(FlowsheetApp::default(), egui::Theme::Light);
    open_menu_path(&mut h, &["File"]);
    h.get_by_role_and_label(Role::MenuItem, "Open example…")
        .click();
    h.run();
    h.get_by_role_and_label(Role::Dialog, "Open example");
    h.get_by_label_contains("In Dispatch routing");
    h.get_by_label_contains("99.588 mol%");
    h.get_by_role_and_label(Role::Link, "Read the full evidence");
    key(&mut h, Key::Escape);

    for (case, expected, target) in [
        (
            "Methanol synthesis and dispatch",
            "99.588 mol%",
            "Dispatch routing",
        ),
        ("Kerosene finishing", "48.44 t/h", "Interface cut"),
        ("Calcium looping", "95.102%", "Hydrogen supply"),
        (
            "KCl brine crystallizer",
            "0.01295 kg/s",
            "Isothermal KCl crystallizer",
        ),
    ] {
        open_command_search(&mut h);
        search_for(&mut h, "open example");
        h.get_by_role_and_label(Role::ListItem, "Open example…");
        key(&mut h, Key::Enter);
        h.run();
        dropdown_trigger(&h, "Case").focus();
        key(&mut h, Key::Enter);
        h.get_by_role_and_label(Role::ListBoxOption, case)
            .click_accesskit();
        h.run();
        h.get_by_label_contains(expected);
        if case == "Kerosene finishing" {
            dropdown_trigger(&h, "Operating mode").focus();
            key(&mut h, Key::Enter);
            h.get_by_role_and_label(Role::ListBoxOption, "Skid-priority finishing")
                .click_accesskit();
            h.run();
            h.get_by_label_contains("46.89 t/h");
        }
        h.get_by_role_and_label(Role::Button, "Open selected example")
            .focus();
        key(&mut h, Key::Enter);
        h.run();
        let ed = h.state().editor();
        assert!(ed.path.is_none());
        assert!(!ed.is_modified());
        assert!(ed.fs.units().any(|unit| unit.name == target));
    }

    let saved = std::env::temp_dir().join(format!(
        "thermo-ui-bundled-example-{}.flowsheet.json",
        std::process::id(),
    ));
    h.state_mut().editor_mut().save_to(&saved).unwrap();
    let copy = FlowsheetApp::with_file(saved.clone());
    std::fs::remove_file(saved).unwrap();
    assert!(
        copy.editor()
            .fs
            .units()
            .any(|unit| unit.name == "Isothermal KCl crystallizer")
    );
    assert!(copy.editor().path.is_some());
}

#[test]
fn example_picker_controls_fit_in_each_theme_at_large_interface_scale() {
    use egui::accesskit::Role;

    for theme in [
        "LightClassic",
        "DarkClassic",
        "Blueprint",
        "DraftingPaper",
        "HighContrast",
    ] {
        let storage = LayoutStorage(BTreeMap::from([("desktop_theme_v1".into(), theme.into())]));
        let app = FlowsheetApp::default().with_saved_workspace_layout(Some(&storage));
        let mut h = harness_at_scale(app, egui::Theme::Light, vec2(800.0, 500.0), 2.0);
        open_command_search(&mut h);
        search_for(&mut h, "open example");
        key(&mut h, Key::Enter);
        h.run();
        let dialog = h.get_by_role_and_label(Role::Dialog, "Open example");
        let case = dropdown_trigger(&h, "Case");
        assert!(case.is_focused(), "{theme}");
        let viewport = h.ctx.content_rect();
        assert!(viewport.contains_rect(case.rect()), "{theme}: Case");
        for label in ["Cancel", "Open selected example"] {
            let button = dialog.get_by_role_and_label(Role::Button, label);
            assert!(viewport.contains_rect(button.rect()), "{theme}: {label}");
        }
        key(&mut h, Key::Escape);
        assert!(
            h.query_by_role_and_label(Role::Dialog, "Open example")
                .is_none()
        );
    }
}

#[test]
fn canvas_only_toggle_matches_menu_search_and_f11() {
    use egui::accesskit::Role;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Light);
    choose_layout(&mut h, "Inspect");
    let inspect = h.state().editor().canvas_rect;
    key(&mut h, Key::F11);
    assert_eq!(layout_name(&h), "Canvas only");
    open_menu_path(&mut h, &["View"]);
    for label in ["Inspector", "Palette", "Results"] {
        h.get_by_role_and_label(Role::MenuItemCheckBox, label);
    }
    h.get_by_role_and_label(Role::MenuItemCheckBox, "Toggle canvas only")
        .click();
    h.run();
    assert_eq!(layout_name(&h), "Inspect");
    assert_eq!(h.state().editor().canvas_rect, inspect);

    for expected in ["Canvas only", "Inspect"] {
        open_command_search(&mut h);
        search_for(&mut h, "Toggle canvas only");
        key(&mut h, Key::Enter);
        assert_eq!(layout_name(&h), expected);
    }
    open_menu_path(&mut h, &["View", "Layout"]);
    h.get_by_role_and_label(Role::MenuItemRadio, "Canvas only")
        .click();
    h.run();
    open_command_search(&mut h);
    search_for(&mut h, "Canvas only");
    h.get_by_role_and_label(Role::ListItem, "Canvas only")
        .click_accesskit();
    h.run();
    assert_eq!(layout_name(&h), "Canvas only");
    key(&mut h, Key::F11);
    assert_eq!(layout_name(&h), "Inspect");
    open_menu_path(&mut h, &["View", "Interface scale"]);
    for label in [
        "Increase interface scale",
        "Decrease interface scale",
        "Reset interface scale",
    ] {
        h.get_by_role_and_label(Role::MenuItem, label);
    }
}

#[test]
fn connect_dialog_explains_unavailable_solids_power_in_each_theme() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let mut app = FlowsheetApp::with_demonstration();
    for (kind, name) in [
        (UnitKind::Centrifuge, "Centrifuge"),
        (UnitKind::ElectrostaticPrecipitator, "ESP"),
        (UnitKind::Crusher, "Crusher"),
        (UnitKind::Dryer, "Dryer"),
        (UnitKind::Crystallizer, "Crystallizer"),
    ] {
        let ed = app.editor_mut();
        let id = ed.add_unit_at(kind, egui::pos2(430.0, 350.0));
        ed.fs.rename_unit(id, name);
    }
    app.editor_mut().select(None);
    let mut h = harness(app, egui::Theme::Light);
    for theme in [
        "Light Classic",
        "Dark Classic",
        "Blueprint",
        "Drafting Paper",
        "High Contrast",
    ] {
        open_command_search(&mut h);
        search_for(&mut h, theme);
        h.get_by_role_and_label(Role::ListItem, theme)
            .click_accesskit();
        h.run();
        open_canvas_command(&mut h, "Connect…");
        dropdown_trigger(&h, "Destination inlet").click();
        h.run();
        for (port, reason) in [
            ("Centrifuge", "specified cake separation"),
            ("ESP", "specified grade efficiency and pressure drop"),
            ("Crusher", "breakage matrix and calibrated jaw gradation"),
        ] {
            let label = format!("{port} power (energy)");
            let option = h.get_by_role_and_label(Role::ListBoxOption, &label);
            let node = option.accesskit_node();
            assert!(node.is_disabled());
            assert!(node.data().description().unwrap().contains(reason));
        }
        for port in ["Dryer duty (energy)", "Crystallizer duty (energy)"] {
            assert!(
                !h.get_by_role_and_label(Role::ListBoxOption, port)
                    .accesskit_node()
                    .is_disabled()
            );
        }
        key(&mut h, Key::Escape);
        key(&mut h, Key::Escape);
    }
}

#[test]
fn unit_context_seeds_energy_connection_with_the_selected_port() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let mut app = FlowsheetApp::with_demonstration();
    let source = app
        .editor_mut()
        .add_unit_at(UnitKind::EnergySource, egui::pos2(230.0, -180.0));
    app.editor_mut()
        .add_unit_at(UnitKind::EnergySink, egui::pos2(390.0, -180.0));
    let tag = app.editor().fs.unit(source).unwrap().name.clone();
    app.editor_mut().select(Some(Selection::Unit(source)));
    let mut h = harness(app, egui::Theme::Light);
    h.get_by_role_and_label(Role::Pane, "Flowsheet canvas")
        .focus();
    h.run();
    key(&mut h, Key::Menu);
    h.get_by_role_and_label(Role::Menu, "Unit context menu")
        .get_by_role_and_label(Role::MenuItem, "Connect energy stream…")
        .click();
    h.run();
    h.get_by_role_and_label(Role::Dialog, "Connect energy stream");
    let outlet = dropdown_trigger(&h, "Source outlet");
    assert!(
        outlet
            .accesskit_node()
            .data()
            .value()
            .unwrap_or_default()
            .contains(&tag)
    );
}

#[test]
fn specialist_actions_use_search_and_selected_target_menus() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let mut app = FlowsheetApp::with_demonstration();
    let sheet = app
        .editor_mut()
        .add_unit_at(UnitKind::Spreadsheet, egui::pos2(360.0, 340.0));
    app.editor_mut().select(Some(Selection::Unit(sheet)));
    let mut h = harness(app, egui::Theme::Light);

    let reason = "Add a numeric cell that can be exported via Set.";
    let set = h.get_by_role_and_label(Role::ComboBox, "Export cell via Set");
    assert!(set.accesskit_node().is_disabled());
    assert_eq!(set.accesskit_node().data().description(), Some(reason));
    open_menu_path(&mut h, &["Tools", "Worksheet"]);
    assert_eq!(
        h.get_by_role_and_label(Role::MenuItem, "Export cell via Set")
            .accesskit_node()
            .data()
            .description(),
        Some(reason)
    );
    key(&mut h, Key::Escape);
    key(&mut h, Key::Escape);
    open_command_search(&mut h);
    search_for(&mut h, "export cell via set");
    assert_eq!(
        h.get_by_role_and_label(Role::ListItem, "Export cell via Set")
            .accesskit_node()
            .data()
            .description(),
        Some("Commands. Add a numeric cell that can be exported via Set.")
    );
    search_for(&mut h, "worksheet csv");
    assert!(
        !h.get_by_role_and_label(Role::ListItem, "Replace cells from CSV…")
            .accesskit_node()
            .is_disabled()
    );
    h.get_by_role_and_label(Role::ListItem, "Export values to CSV…");
    search_for(&mut h, "open worksheet");
    key(&mut h, Key::Enter);
    h.run();
    assert!(
        h.get_by_role_and_label(Role::Button, "Replace cells from CSV…")
            .is_focused()
    );
    key(&mut h, Key::Escape);
    h.get_by_role_and_label(Role::Button, "Inspector actions")
        .click();
    h.run();
    h.get_by_role_and_label(Role::MenuItem, "Replace cells from CSV…");
    key(&mut h, Key::Escape);

    open_command_search(&mut h);
    search_for(&mut h, "copy messages");
    key(&mut h, Key::Enter);
    feedback_text(&h, "Messages copied");
    open_command_search(&mut h);
    search_for(&mut h, "choose stream table rows");
    key(&mut h, Key::Enter);
    h.run();
    h.get_by_role_and_label(Role::CheckBox, "Status");
    key(&mut h, Key::Escape);

    open_command_search(&mut h);
    search_for(&mut h, "new utility profile");
    key(&mut h, Key::Enter);
    h.run();
    h.get_by_role_and_label(Role::Button, "Save profile");
    open_command_search(&mut h);
    search_for(&mut h, "cancel utility profile edit");
    key(&mut h, Key::Enter);
    h.run();
    assert!(
        h.query_by_role_and_label(Role::Button, "Save profile")
            .is_none()
    );
    open_command_search(&mut h);
    search_for(&mut h, "run analysis");
    key(&mut h, Key::Enter);
    assert!(
        h.query_all_by_label("Enter a mole fraction from 0 to 100 mol%.")
            .count()
            > 0
    );
}

#[test]
fn column_catalog_command_opens_a_collapsed_internals_section() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let mut app = FlowsheetApp::with_demonstration();
    let column = app
        .editor_mut()
        .add_unit_at(UnitKind::DistillationColumn, egui::pos2(360.0, 340.0));
    app.editor_mut().select(Some(Selection::Unit(column)));
    let mut h = harness(app, egui::Theme::Light);
    h.get_by_role_and_label(Role::Button, "Jump to Packing")
        .click();
    h.run();
    assert!(
        h.get_by_role_and_label(Role::Button, "Packing")
            .is_focused()
    );
    key(&mut h, Key::Enter);
    h.run();
    assert!(
        h.query_by_role_and_label(Role::Button, "Browse local catalog")
            .is_none()
    );
    open_command_search(&mut h);
    search_for(&mut h, "browse packings");
    let item = h.get_by_role_and_label(Role::ListItem, "Browse packings");
    assert!(item.accesskit_node().is_disabled());
    search_for(&mut h, "browse local catalog");
    key(&mut h, Key::Enter);
    h.run();
    h.get_by_role_and_label(Role::Dialog, "Local internals catalog");
}

#[test]
fn properties_commands_reveal_and_focus_stream_results() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let mut app = FlowsheetApp::with_demonstration();
    let ed = app.editor_mut();
    let material = ed.fs.material_streams().next().unwrap().id;
    let source = ed.add_unit_at(UnitKind::EnergySource, egui::pos2(0.0, -180.0));
    let sink = ed.add_unit_at(UnitKind::EnergySink, egui::pos2(160.0, -180.0));
    let energy = ed
        .connect(PortRef::new(source, 0), PortRef::new(sink, 0))
        .unwrap();
    let mut h = harness(app, egui::Theme::Light);
    for (id, label, tab, role, table) in [
        (
            material,
            "Show in stream table",
            "Stream table",
            Role::Grid,
            "Stream results",
        ),
        (
            energy,
            "Show in energy streams",
            "Energy streams",
            Role::Table,
            "Energy stream results",
        ),
    ] {
        h.state_mut()
            .editor_mut()
            .select(Some(Selection::Stream(id)));
        h.get_by_role_and_label(Role::Button, "Results").click();
        h.run();
        assert!(h.query_by_role_and_label(Role::Tab, tab).is_none());
        h.get_by_role_and_label(Role::Tab, "Properties").click();
        h.run();
        open_command_search(&mut h);
        for (label, query) in [("Delete", "delete"), ("Rename tag…", "rename")] {
            search_for(&mut h, query);
            let item = h.get_by_role_and_label(Role::ListItem, label);
            assert!(item.accesskit_node().is_disabled());
            assert_eq!(
                item.accesskit_node().data().description(),
                Some("Commands. Open the flowsheet to edit the selection.")
            );
            key(&mut h, Key::Enter);
            h.get_by_role_and_label(Role::Dialog, "Command search");
        }
        if id == energy {
            search_for(&mut h, "show in stream table");
            let item = h.get_by_role_and_label(Role::ListItem, "Show in stream table");
            assert!(item.accesskit_node().is_disabled());
            assert_eq!(
                item.accesskit_node().data().description(),
                Some("Commands. Use Show in energy streams for this selection.")
            );
        }
        search_for(&mut h, label);
        h.get_by_role_and_label(Role::ListItem, label)
            .click_accesskit();
        h.run();
        assert!(h.get_by_role_and_label(Role::Tab, tab).is_focused());
        h.get_by_role_and_label(role, table);
        assert_eq!(h.state().editor().selection, Some(Selection::Stream(id)));

        h.get_by_role_and_label(Role::Button, "Inspector").click();
        h.run();
        h.get_by_role_and_label(Role::Tab, "Properties").click();
        h.run();
        open_command_search(&mut h);
        let label = "Open inspector";
        search_for(&mut h, label);
        h.get_by_role_and_label(Role::ListItem, label)
            .click_accesskit();
        h.run();
        assert!(
            h.get_by_role_and_label(Role::Button, "Inspector actions")
                .is_focused()
        );
        h.get_by_role_and_label(Role::TextInput, "Stream");
    }
}

#[test]
fn command_search_filters_ranks_and_runs_a_shared_command_on_properties() {
    use egui::accesskit::{Live, Role, Toggled};
    use egui_kittest::kittest::NodeT;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Light);
    h.get_by_role_and_label(Role::Tab, "Properties").click();
    h.run();
    open_command_search(&mut h);
    search_for(&mut h, "zoom in");
    let zoom = h.get_by_role_and_label(Role::ListItem, "Zoom in");
    assert!(zoom.accesskit_node().is_disabled());
    assert_eq!(
        zoom.accesskit_node().data().description(),
        Some("Commands. Open the flowsheet first.")
    );
    search_for(&mut h, "SOLv");
    let count = h.get_by_role_and_label(Role::Status, "3 results");
    assert!(
        h.get_by_role_and_label(Role::ListItem, "Sub-flowsheet solve settings…")
            .accesskit_node()
            .is_disabled()
    );
    assert_eq!(count.accesskit_node().data().live(), Some(Live::Polite));
    let solve = h.get_by_role_and_label(Role::ListItem, "Solve");
    assert_eq!(
        solve.accesskit_node().data().keyboard_shortcut(),
        Some("F5")
    );
    assert_eq!(solve.accesskit_node().is_selected(), Some(true));
    assert!(solve.is_focused());
    assert!(h.query_by_role_and_label(Role::ListItem, "Save").is_none());
    let auto_solve = h.get_by_role_and_label(Role::ListItem, "Auto-solve after edits");
    assert_eq!(
        auto_solve.accesskit_node().data().description(),
        Some("Commands. Unchecked")
    );
    assert_eq!(
        auto_solve.accesskit_node().data().toggled(),
        Some(Toggled::False)
    );
    key(&mut h, Key::ArrowDown);
    assert_eq!(
        h.get_by_role_and_label(Role::ListItem, "Auto-solve after edits")
            .accesskit_node()
            .is_selected(),
        Some(true)
    );
    key(&mut h, Key::ArrowUp);
    assert_eq!(
        h.get_by_role_and_label(Role::ListItem, "Solve")
            .accesskit_node()
            .is_selected(),
        Some(true)
    );
    key(&mut h, Key::ArrowDown);
    key(&mut h, Key::Enter);
    h.run();
    assert!(h.state().editor().auto_solve);
    assert!(h.query_by_role(Role::Dialog).is_none());
    h.get_by_role_and_label(Role::TabPanel, "Properties");
}

#[test]
fn command_search_places_a_kind_and_reveals_offscreen_equipment_and_streams() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let mut app = two_units(UnitKind::Feed, UnitKind::Product);
    let ed = app.editor_mut();
    let feed = ed
        .fs
        .units()
        .find(|unit| unit.kind == UnitKind::Feed)
        .unwrap()
        .id;
    let product = ed
        .fs
        .units()
        .find(|unit| unit.kind == UnitKind::Product)
        .unwrap()
        .id;
    ed.layout.insert(feed, egui::pos2(3500.0, 0.0));
    ed.layout.insert(product, egui::pos2(4300.0, 0.0));
    let stream = ed
        .fs
        .connect(PortRef::new(feed, 0), PortRef::new(product, 0))
        .unwrap();
    ed.fs.rename_stream(stream, "Offscreen feed gas");
    let mut h = harness(app, egui::Theme::Dark);

    open_command_search(&mut h);
    search_for(&mut h, "valv");
    let valve = h.get_by_role_and_label(Role::ListItem, "Valve");
    assert_eq!(
        valve.accesskit_node().data().description(),
        Some("Unit kinds")
    );
    key(&mut h, Key::Enter);
    h.run();
    assert_eq!(
        h.state().editor().selection,
        Some(Selection::Unit(unit_of_kind(&h, UnitKind::Valve)))
    );
    h.get_by_role_and_label(Role::Button, "Recent Valve");

    h.get_by_role_and_label(Role::Button, "Inspector").click();
    h.run();
    let before = h.state().editor().viewport.pan;
    open_command_search(&mut h);
    search_for(&mut h, "fEed 1");
    let feed_result = h.get_by_role_and_label(Role::ListItem, "Feed 1 (Feed)");
    assert_eq!(
        feed_result.accesskit_node().data().description(),
        Some("Existing tags and streams")
    );
    key(&mut h, Key::Enter);
    h.run();
    let ed = h.state().editor();
    assert_eq!(ed.selection, Some(Selection::Unit(feed)));
    assert_ne!(ed.viewport.pan, before);
    assert!(ed.canvas_rect.contains(to_screen(&h, ed.layout[&feed])));
    assert_eq!(
        h.get_by_role_and_label(Role::TextInput, "Tag")
            .accesskit_node()
            .data()
            .value(),
        Some("Feed 1")
    );

    open_command_search(&mut h);
    search_for(&mut h, &format!("S{} offscreen", stream.0));
    h.get_by_role_and_label(
        Role::ListItem,
        &format!("Offscreen feed gas (S{} · Material stream)", stream.0),
    );
    key(&mut h, Key::Enter);
    h.run();
    assert_eq!(
        h.state().editor().selection,
        Some(Selection::Stream(stream))
    );
    assert_eq!(
        h.get_by_role_and_label(Role::TextInput, "Stream")
            .accesskit_node()
            .data()
            .value(),
        Some("Offscreen feed gas")
    );
}

#[test]
fn command_search_rejects_disabled_commands_and_restores_focus_at_large_scale() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let mut h = harness(FlowsheetApp::default(), egui::Theme::Dark);
    open_preferences(&mut h);
    choose_preference(&mut h, "Density", "Comfortable");
    choose_preference(&mut h, "Interface scale", "150 %");
    key_with_modifiers(&mut h, Key::K, Modifiers::COMMAND);
    assert!(
        h.query_by_role_and_label(Role::Dialog, "Command search")
            .is_none()
    );
    key(&mut h, Key::Escape);

    let label = "Flowsheet canvas";
    h.get_by_role_and_label(Role::Pane, label).focus();
    h.run();
    open_command_search(&mut h);
    search_for(&mut h, "delete");
    let result = h.get_by_role_and_label(Role::ListItem, "Delete");
    assert!(result.accesskit_node().is_disabled());
    assert_eq!(
        result.accesskit_node().data().description(),
        Some("Commands. Select equipment or a stream first.")
    );
    assert!(h.ctx.content_rect().contains_rect(result.rect()));
    key(&mut h, Key::Enter);
    h.run();
    h.get_by_role_and_label(Role::Dialog, "Command search");
    search_for(&mut h, "no such tag");
    h.get_by_role_and_label(Role::Status, "0 results");
    key(&mut h, Key::Escape);
    h.run();
    assert!(h.query_by_role(Role::Dialog).is_none());
    assert!(h.get_by_role_and_label(Role::Pane, label).is_focused());
}

#[test]
fn command_search_is_available_from_help_and_works_in_all_theme_presets() {
    use egui::accesskit::{Role, Toggled};
    use egui_kittest::kittest::NodeT;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Light);
    open_menu_path(&mut h, &["Help"]);
    let search = h.get_by_role_and_label(Role::MenuItem, "Command search…");
    assert_eq!(
        search.accesskit_node().data().keyboard_shortcut(),
        Some("Ctrl+K")
    );
    search.click();
    h.run();
    h.get_by_role_and_label(Role::Dialog, "Command search");
    key(&mut h, Key::Escape);
    h.run();

    key_with_modifiers(&mut h, Key::Slash, Modifiers::COMMAND);
    h.get_by_role_and_label(Role::Dialog, "Keyboard shortcuts")
        .get_by_label("Command search");
    key(&mut h, Key::Escape);
    h.run();

    for theme in [
        "Light Classic",
        "Dark Classic",
        "Blueprint",
        "Drafting Paper",
        "High Contrast",
    ] {
        open_command_search(&mut h);
        search_for(&mut h, theme);
        h.get_by_role_and_label(Role::ListItem, theme)
            .click_accesskit();
        h.run();
        assert!(h.query_by_role(Role::Dialog).is_none());
        open_command_search(&mut h);
        search_for(&mut h, theme);
        let result = h.get_by_role_and_label(Role::ListItem, theme);
        assert_eq!(
            result.accesskit_node().data().toggled(),
            Some(Toggled::True)
        );
        key(&mut h, Key::Escape);
        h.run();
    }
}

#[test]
fn command_search_keeps_previous_tools_entries_and_submenu_terms() {
    use egui::accesskit::Role;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Light);
    open_command_search(&mut h);
    for (query, labels) in [
        ("edit components", ["Edit components"].as_slice()),
        ("change model", &["Change package"]),
        ("change package", &["Change package"]),
        ("change property model", &["Change package"]),
        ("change property package", &["Change package"]),
        (
            "utility profile actions",
            &[
                "New utility profile",
                "Edit utility profile",
                "Delete utility profile",
                "Save utility profile",
                "Cancel utility profile edit",
            ],
        ),
        (
            "analysis actions",
            &[
                "Run analysis",
                "Estimate CO₂ partial pressure",
                "Calculate phase plot",
            ],
        ),
        (
            "study actions",
            &[
                "Open saved study run…",
                "Run study",
                "Cancel study",
                "Resume ordered study",
                "Export study CSV…",
            ],
        ),
        (
            "column catalogs",
            &["Browse packings", "Browse local catalog", "Clear packing"],
        ),
    ] {
        search_for(&mut h, query);
        for label in labels {
            h.get_by_role_and_label(Role::ListItem, label);
        }
    }
    search_for(&mut h, "property model");
    h.get_by_role_and_label(Role::ListItem, "Property package…");
    key(&mut h, Key::Enter);
    h.run();
    assert!(property_section(&h, "Property package").is_focused());

    open_command_search(&mut h);
    search_for(&mut h, "change model");
    key(&mut h, Key::Enter);
    h.run();
    assert!(dropdown_has_focus(&h, "Proposed package"));
}

#[test]
fn snapshot_command_search_light() {
    snapshot_command_search(egui::Theme::Light, "command_search_light", "stream");
}

#[test]
fn snapshot_command_search_dark() {
    snapshot_command_search(egui::Theme::Dark, "command_search_dark", "solv");
}

fn snapshot_command_search(theme: egui::Theme, name: &str, query: &str) {
    use egui::accesskit::Role;

    let mut h = harness(FlowsheetApp::with_demonstration(), theme);
    open_command_search(&mut h);
    search_for(&mut h, query);
    // Capture the modal interior independently of the workspace behind it.
    let bounds = h
        .get_by_role_and_label(Role::Dialog, "Command search")
        .rect()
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
fn keyboard_selects_a_unit_connects_ports_and_explains_unavailable_ports() {
    use egui::accesskit::{HasPopup, Role};
    use egui_kittest::kittest::NodeT;

    let mut app = two_units(UnitKind::Feed, UnitKind::Product);
    let ed = app.editor_mut();
    let product = ed.add_unit_at(UnitKind::Product, egui::pos2(430.0, 250.0));
    ed.add_unit_at(UnitKind::EnergySink, egui::pos2(430.0, 350.0));
    ed.select(None);
    let mut h = harness(app, egui::Theme::Dark);
    let source = PortRef::new(unit_of_kind(&h, UnitKind::Feed), 0);
    let destination = PortRef::new(product, 0);

    open_canvas_command(&mut h, "Equipment and streams…");
    assert!(
        h.get_by_role_and_label(Role::ListBoxOption, "Feed 1 (Feed)")
            .is_focused()
    );
    key(&mut h, Key::Enter);
    assert_eq!(
        h.state().editor().selection,
        Some(Selection::Unit(source.unit))
    );

    open_canvas_command(&mut h, "Connect…");
    let dialog = h.get_by_role_and_label(Role::Dialog, "Connect ports");
    assert!(dialog.accesskit_node().data().is_modal());
    assert!(
        dialog
            .get_by_role_and_label(Role::Button, "Connect")
            .accesskit_node()
            .is_disabled()
    );
    assert_eq!(
        dropdown_trigger(&h, "Source outlet")
            .accesskit_node()
            .data()
            .value(),
        Some("Feed 1 out (material)")
    );
    let selector = dropdown_trigger(&h, "Destination inlet");
    assert!(selector.is_focused());
    assert_eq!(
        selector.accesskit_node().has_popup(),
        Some(HasPopup::Listbox)
    );
    key(&mut h, Key::Enter);
    let incompatible = h.get_by_label_contains("(energy)");
    assert!(incompatible.accesskit_node().is_disabled());
    assert!(
        incompatible
            .accesskit_node()
            .data()
            .description()
            .unwrap()
            .contains("different media")
    );
    key(&mut h, Key::ArrowDown);
    key(&mut h, Key::ArrowDown);
    assert!(
        h.get_by_role_and_label(Role::ListBoxOption, "Product 2 in (material)")
            .is_focused()
    );
    key(&mut h, Key::Enter);
    key(&mut h, Key::Tab);
    assert!(
        h.get_by_role_and_label(Role::Button, "Connect")
            .is_focused()
    );
    key(&mut h, Key::Enter);
    let ed = h.state().editor();
    let stream = ed.fs.stream_at(source).expect("stream created");
    assert_eq!((stream.from, stream.to), (source, destination));
    assert_eq!(ed.fs.streams().count(), 1);
    assert_eq!(ed.selection, Some(Selection::Stream(stream.id)));

    open_canvas_command(&mut h, "Connect…");
    assert!(dropdown_has_focus(&h, "Source outlet"));
    key(&mut h, Key::Enter);
    key(&mut h, Key::ArrowDown);
    let occupied = h.get_by_role_and_label(
        Role::ListBoxOption,
        "Feed 1 out (material) · Connected to S1",
    );
    assert!(occupied.is_focused());
    assert!(occupied.accesskit_node().is_disabled());
    assert!(
        occupied
            .accesskit_node()
            .data()
            .description()
            .unwrap()
            .contains("already carries S1")
    );
    key(&mut h, Key::Enter);
    assert!(
        h.get_by_role_and_label(Role::Button, "Connect")
            .accesskit_node()
            .is_disabled()
    );
    key(&mut h, Key::Escape);
    key(&mut h, Key::Escape);
    assert!(h.query_by_role(Role::Dialog).is_none());
    assert!(
        h.get_by_role_and_label(Role::MenuItem, "Insert")
            .is_focused()
    );
}

#[test]
fn menu_pointer_and_keyboard_can_be_used_together() {
    use egui::accesskit::Role;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Dark);
    let view = h
        .get_by_role_and_label(Role::MenuItem, "View")
        .rect()
        .center();
    h.get_by_role_and_label(Role::MenuItem, "File").click();
    h.run();
    assert!(h.query_by_role_and_label(Role::Menu, "File").is_some());
    h.event(Event::PointerMoved(view));
    h.run();
    assert!(h.query_by_role_and_label(Role::Menu, "View").is_some());
    key(&mut h, Key::ArrowLeft);
    assert!(h.query_by_role_and_label(Role::Menu, "Edit").is_some());
    assert!(h.query_by_role_and_label(Role::Menu, "View").is_none());

    key(&mut h, Key::Escape);
    h.get_by_role_and_label(Role::MenuItem, "File").click();
    h.run();
    h.state_mut().editor_mut().start_solve(None);
    key(&mut h, Key::Escape);
    assert!(h.get_by_role_and_label(Role::MenuItem, "File").is_focused());
    assert!(h.query_by_role(Role::Menu).is_none());
    finish_solve(&mut h);
    assert!(
        h.state().editor().results.is_some(),
        "Escape cancelled the solve"
    );
}

fn dropdown_trigger<'a>(h: &'a Harness<FlowsheetApp>, label: &'a str) -> egui_kittest::Node<'a> {
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, label)
}

fn property_section<'a>(h: &'a Harness<FlowsheetApp>, label: &'a str) -> egui_kittest::Node<'a> {
    use egui::accesskit::Role;

    h.get_by_role_and_label(Role::TabList, "Property sections")
        .get_by_role_and_label(Role::Tab, label)
}

fn select_property_section(h: &mut Harness<FlowsheetApp>, label: &str) {
    use egui::accesskit::Role;

    if h.query_by_role_and_label(Role::TabList, "Property sections")
        .is_some()
    {
        property_section(h, label).click();
    } else {
        dropdown_trigger(h, "Property sections").click();
        h.run();
        h.get_by_role_and_label(Role::ListBoxOption, label).click();
    }
    h.run();
}

#[test]
fn property_sections_are_keyboard_operable_and_remembered() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Light);
    h.get_by_role_and_label(Role::Tab, "Properties").focus();
    h.run();
    key(&mut h, Key::Enter);
    for _ in 0..20 {
        if property_section(&h, "Components").is_focused() {
            break;
        }
        key(&mut h, Key::Tab);
    }
    assert!(property_section(&h, "Components").is_focused());
    for (direction, section) in [
        (Key::ArrowDown, "Property package"),
        (Key::ArrowDown, "Reactions"),
        (Key::ArrowDown, "Utilities"),
        (Key::ArrowDown, "Reference data"),
        (Key::ArrowDown, "Property analysis"),
        (Key::ArrowUp, "Reference data"),
    ] {
        key(&mut h, direction);
        let current = property_section(&h, section);
        assert!(current.is_focused());
        assert_eq!(current.accesskit_node().is_selected(), Some(true));
        h.get_by_role_and_label(Role::TabPanel, section);
    }
    assert_eq!(
        property_section(&h, "Components")
            .accesskit_node()
            .is_selected(),
        Some(false)
    );
    assert!(h.query_by_label("Edit components").is_none());
    h.get_by_role_and_label(Role::Tab, "Flowsheet").click();
    h.run();
    h.get_by_role_and_label(Role::Tab, "Properties").click();
    h.run();
    assert_eq!(
        property_section(&h, "Reference data")
            .accesskit_node()
            .is_selected(),
        Some(true)
    );
}

#[test]
fn tools_deep_links_open_sections_in_wide_and_narrow_properties() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Light);
    for size in [WINDOW, vec2(800.0, 500.0)] {
        h.set_size(size).run();
        for (command, section, control) in [
            ("Components…", "Components", "Edit components"),
            ("Property package…", "Property package", "Change package"),
            ("Utilities…", "Utilities", "Utilities"),
            (
                "Property analysis…",
                "Property analysis",
                "Property analysis",
            ),
        ] {
            h.get_by_role_and_label(Role::Tab, "Flowsheet").click();
            h.run();
            open_menu_path(&mut h, &["Tools"]);
            h.get_by_role_and_label(Role::MenuItem, command).click();
            h.run();
            let properties = h.get_by_role_and_label(Role::TabPanel, "Properties");
            if size == WINDOW {
                let tab = property_section(&h, section);
                assert!(tab.is_focused(), "{section}");
                assert_eq!(tab.accesskit_node().is_selected(), Some(true));
                let pane = properties.get_by_role_and_label(Role::TabPanel, section);
                assert!(
                    pane.get_by_role_and_label(Role::Label, section)
                        .rect()
                        .left()
                        > tab.rect().right()
                );
            } else {
                assert!(properties.query_by_role(Role::TabList).is_none());
                properties.get_by_role_and_label(Role::TabPanel, section);
                let focus = if matches!(section, "Components" | "Property package") {
                    properties.get_by_label(control)
                } else {
                    dropdown_trigger(&h, "Property sections")
                };
                assert!(focus.is_focused(), "{section}");
            }
            if matches!(section, "Components" | "Property package") {
                h.get_by_label(control).focus();
                h.run();
                key(&mut h, Key::Enter);
                h.get_by_label("Cancel");
                key(&mut h, Key::Escape);
                assert!(
                    h.get_by_label(control).is_focused(),
                    "{section} return focus"
                );
            }
        }
    }
    h.set_size(WINDOW).run();
    assert_eq!(
        property_section(&h, "Property analysis")
            .accesskit_node()
            .is_selected(),
        Some(true)
    );
}

#[test]
fn compact_property_picker_reaches_every_section_at_high_scale() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let storage = LayoutStorage(BTreeMap::from([(
        "desktop_appearance_v1".into(),
        "(density: Comfortable)".into(),
    )]));
    let mut h = harness_at_scale(
        FlowsheetApp::with_demonstration().with_saved_workspace_layout(Some(&storage)),
        egui::Theme::Dark,
        vec2(800.0, 500.0),
        2.0,
    );
    h.get_by_role_and_label(Role::Tab, "Properties").focus();
    h.run();
    key(&mut h, Key::Enter);
    tab_to_dropdown(&mut h, "Property sections");

    for (section, direction) in [
        ("Property package", Modifiers::NONE),
        ("Reactions", Modifiers::NONE),
        ("Utilities", Modifiers::NONE),
        ("Reference data", Modifiers::NONE),
        ("Property analysis", Modifiers::NONE),
        ("Reference data", Modifiers::SHIFT),
        ("Utilities", Modifiers::SHIFT),
        ("Reactions", Modifiers::SHIFT),
        ("Property package", Modifiers::SHIFT),
        ("Components", Modifiers::SHIFT),
    ] {
        key(&mut h, Key::Enter);
        key_with_modifiers(&mut h, Key::Tab, direction);
        assert!(
            h.get_by_role_and_label(Role::ListBoxOption, section)
                .is_focused(),
            "{section}"
        );
        key(&mut h, Key::Enter);
        assert!(dropdown_trigger(&h, "Property sections").is_focused());
        h.get_by_role_and_label(Role::TabPanel, section)
            .get_by_role_and_label(Role::Label, section);
    }

    for section in [
        "Property package",
        "Reactions",
        "Utilities",
        "Property analysis",
        "Components",
        "Reference data",
    ] {
        select_property_section(&mut h, section);
        h.get_by_role_and_label(Role::TabPanel, section);
    }
    h.set_size(vec2(1100.0, 450.0)).run();
    assert_eq!(
        property_section(&h, "Reference data")
            .accesskit_node()
            .is_selected(),
        Some(true)
    );
    h.set_size(vec2(400.0, 250.0)).run();
    h.get_by_role_and_label(Role::TabPanel, "Reference data");
}

fn dropdown_has_focus(h: &Harness<FlowsheetApp>, label: &str) -> bool {
    dropdown_trigger(h, label).is_focused()
}

fn tab_to_dropdown(h: &mut Harness<FlowsheetApp>, label: &str) {
    for _ in 0..150 {
        if dropdown_has_focus(h, label) {
            return;
        }
        key(h, Key::Tab);
    }
    panic!("Tab did not reach {label}");
}

fn switch_to_si(h: &mut Harness<FlowsheetApp>) {
    dropdown_trigger(h, "Units:").focus();
    h.run();
    key(h, Key::Enter);
    key(h, Key::ArrowDown);
    key(h, Key::Enter);
    assert_eq!(
        h.state().editor().units,
        thermo_desktop::units::DisplayUnits::Si
    );
}

fn check_equipment_sections(h: &Harness<FlowsheetApp>, kind: UnitKind) {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let tag = h.get_by_role_and_label(Role::TextInput, "Tag").rect();
    let collapsible = kind == UnitKind::ShortcutColumn;
    let kind = h.get_by_role_and_label(Role::Label, kind.label()).rect();
    let status = h
        .get_all_by_role(Role::Label)
        .find(|label| {
            label
                .accesskit_node()
                .data()
                .label()
                .is_some_and(|text| text.starts_with("Status: "))
        })
        .unwrap()
        .rect();
    let sections = ["Specifications", "Connections", "Results"].map(|name| {
        if collapsible {
            h.get_all_by_role_and_label(Role::Button, name)
                .find(|response| response.accesskit_node().data().is_expanded().is_some())
                .unwrap()
                .rect()
        } else {
            h.get_by_role_and_label(Role::Label, name).rect()
        }
    });
    assert!(tag.bottom() <= kind.top() && tag.bottom() <= status.top());
    assert!(status.bottom() <= sections[0].top());
    assert!(
        sections
            .windows(2)
            .all(|pair| pair[0].bottom() <= pair[1].top())
    );
}

#[test]
fn dropdowns_expose_current_values_expansion_and_selection() {
    use egui::accesskit::{Action, ActionRequest, HasPopup, Role};
    use egui_kittest::kittest::NodeT;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Dark);
    for (label, initial, alternative) in [
        ("Units:", "Process metric", "SI"),
        ("Proposed package", "PR-BM", "PR"),
    ] {
        if label == "Proposed package" {
            h.get_by_label("Change package").click();
            h.run();
        }
        let send_action = |h: &mut Harness<FlowsheetApp>, action| {
            let node = dropdown_trigger(h, label).accesskit_node();
            assert!(node.data().supports_action(action));
            let (target_node, target_tree) = node.locate();
            h.event(Event::AccessKitActionRequest(ActionRequest {
                action,
                target_node,
                target_tree,
                data: None,
            }));
            h.run();
        };
        let check_trigger = |h: &Harness<FlowsheetApp>, value: &str, expanded: bool| {
            let node = dropdown_trigger(h, label).accesskit_node();
            assert_eq!(node.data().value(), Some(value));
            assert_eq!(node.has_popup(), Some(HasPopup::Listbox));
            assert_eq!(node.data().is_expanded(), Some(expanded));
            #[cfg(target_os = "linux")]
            assert_eq!(
                node.description().as_deref(),
                Some(
                    format!(
                        "{value}. {}.",
                        if expanded { "Expanded" } else { "Collapsed" }
                    )
                    .as_str()
                )
            );
        };
        let check_selection = |h: &Harness<FlowsheetApp>, current, other| {
            let trigger = dropdown_trigger(h, label);
            let list = trigger.get_by_role(Role::ListBox);
            assert_eq!(
                list.get_by_role_and_label(Role::ListBoxOption, current)
                    .accesskit_node()
                    .is_selected(),
                Some(true)
            );
            assert_eq!(
                list.get_by_role_and_label(Role::ListBoxOption, other)
                    .accesskit_node()
                    .is_selected(),
                Some(false)
            );
        };

        check_trigger(&h, initial, false);
        send_action(&mut h, Action::Expand);
        check_trigger(&h, initial, true);
        check_selection(&h, initial, alternative);
        h.get_by_role_and_label(Role::ListBoxOption, alternative)
            .click_accesskit();
        h.run();
        check_trigger(&h, alternative, false);
        assert!(dropdown_has_focus(&h, label));

        send_action(&mut h, Action::Expand);
        check_selection(&h, alternative, initial);
        send_action(&mut h, Action::Collapse);
        check_trigger(&h, alternative, false);
        assert!(dropdown_has_focus(&h, label));
    }
}

#[test]
fn units_dropdown_commits_and_cancels_from_the_keyboard() {
    use thermo_desktop::units::DisplayUnits;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Dark);
    tab_to_dropdown(&mut h, "Units:");
    key(&mut h, Key::Enter);
    assert!(h.get_by_label("Process metric").is_focused());
    key(&mut h, Key::ArrowDown);
    assert!(h.get_by_label("SI").is_focused());
    assert_eq!(h.state().editor().units, DisplayUnits::ProcessMetric);
    key(&mut h, Key::Enter);
    assert_eq!(h.state().editor().units, DisplayUnits::Si);
    assert!(h.query_by_label("Process metric").is_none());
    assert!(dropdown_has_focus(&h, "Units:"));

    key(&mut h, Key::Tab);
    let next = h.ctx.memory(|m| m.focused()).expect("next toolbar focus");
    key_with_modifiers(&mut h, Key::Tab, Modifiers::SHIFT);
    assert!(dropdown_has_focus(&h, "Units:"));

    key(&mut h, Key::Enter);
    assert!(h.get_by_label("SI").is_focused());
    key(&mut h, Key::ArrowUp);
    assert!(h.get_by_label("Process metric").is_focused());
    key(&mut h, Key::Escape);
    assert_eq!(h.state().editor().units, DisplayUnits::Si);
    assert!(h.query_by_label("Process metric").is_none());
    assert!(dropdown_has_focus(&h, "Units:"));
    key(&mut h, Key::Tab);
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(next));
}

/// Serialises GPU rendering: concurrent wgpu renders from parallel test
/// threads crashed the Windows driver in a local run.
static RENDER: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Per-pixel tolerance: the weighted squared YIQ distance from which a pixel
/// counts as differing. Renderer drift between Windows and Mesa lavapipe
/// stays below it except for a few glyph edge pixels, and all
/// drift is gone at 3.0.
const PIXEL_THRESHOLD: f32 = 0.6;

/// Pixels allowed to exceed [`PIXEL_THRESHOLD`]. The Windows CI renderer
/// differed at 23–28 isolated edge pixels on three images (#168). Keep a
/// small margin for that renderer, with the original allowance elsewhere.
const MAX_FAILED_PIXELS: usize = if cfg!(windows) { 32 } else { 20 };

fn snapshot_options() -> egui_kittest::SnapshotOptions {
    egui_kittest::SnapshotOptions::new()
        .threshold(PIXEL_THRESHOLD)
        .max_failed_pixels(MAX_FAILED_PIXELS)
}

/// Renders and compares with the baseline (see module docs for tolerances).
fn check_snapshot(h: &mut Harness<FlowsheetApp>, name: &str) {
    let windows_name;
    let name = if cfg!(windows)
        && matches!(
            name,
            "comfortable_200_1280x800"
                | "inspector_roles_column_light_classic"
                | "inspector_roles_feed_light_classic"
                | "inspector_roles_heater_light_classic"
                | "mea_stream_table_light"
                | "palette_dark"
                | "particle_feed_distribution_light"
        ) {
        // The Windows renderer differs by more than the pixel budget on these views.
        windows_name = format!("{name}_windows");
        windows_name.as_str()
    } else {
        name
    };
    let _gpu = RENDER.lock().unwrap_or_else(|e| e.into_inner());
    h.snapshot_options(name, &snapshot_options());
}

#[test]
fn snapshot_menu_shortcuts_and_overlay_light() {
    let mut light = harness(FlowsheetApp::with_demonstration(), egui::Theme::Light);
    open_menu_path(&mut light, &["File"]);
    check_snapshot(&mut light, "menu_file_light");
    key(&mut light, Key::Escape);
    open_menu_path(&mut light, &["View", "Stream overlay"]);
    check_snapshot(&mut light, "menu_view_overlay_light");
}

#[test]
fn snapshot_tools_menu() {
    use egui_kittest::SnapshotResults;

    let mut snapshots = SnapshotResults::new();
    for (theme, name) in [
        (egui::Theme::Light, "menu_tools_light"),
        (egui::Theme::Dark, "menu_tools_dark"),
    ] {
        let mut h = harness(FlowsheetApp::with_demonstration(), theme);
        open_menu_path(&mut h, &["Tools"]);
        check_snapshot(&mut h, name);
        snapshots.extend_harness(&mut h);
    }
    snapshots.unwrap();
}

#[test]
fn snapshot_menu_theme_dark() {
    let mut dark = harness(FlowsheetApp::with_demonstration(), egui::Theme::Dark);
    open_menu_path(&mut dark, &["View", "Theme"]);
    key(&mut dark, Key::ArrowDown);
    check_snapshot(&mut dark, "menu_view_theme_dark");
}

fn two_units(a: UnitKind, b: UnitKind) -> FlowsheetApp {
    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.add_unit_at(a, egui::pos2(0.0, 0.0));
    ed.add_unit_at(b, egui::pos2(200.0, 0.0));
    ed.selection = None;
    app
}

fn minimap_flowsheet(chains: usize) -> FlowsheetApp {
    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    for chain in 0..chains {
        let x = (chain % 3) as f32 * 450.0;
        let y = (chain / 3) as f32 * 130.0;
        let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(x, y));
        let heater = ed.add_unit_at(UnitKind::Heater, egui::pos2(x + 140.0, y));
        let product = ed.add_unit_at(UnitKind::Product, egui::pos2(x + 300.0, y));
        ed.connect(PortRef::new(feed, 0), PortRef::new(heater, 0))
            .unwrap();
        ed.connect(PortRef::new(heater, 1), PortRef::new(product, 0))
            .unwrap();
    }
    ed.selection = None;
    ed.fit_requested = true;
    app
}

#[test]
fn minimap_uses_the_threshold_until_toggled_and_saves_the_choice() {
    use egui::accesskit::{Role, Toggled};
    use egui_kittest::kittest::NodeT;

    let mut h = harness(minimap_flowsheet(10), egui::Theme::Light);
    let menu_toggle = |h: &mut Harness<FlowsheetApp>, expected| {
        open_menu_path(h, &["View"]);
        let row = h.get_by_role_and_label(Role::MenuItemCheckBox, "Minimap");
        assert_eq!(row.accesskit_node().data().toggled(), Some(expected));
        row.focus();
        h.run();
        key(h, Key::Enter);
    };
    assert!(h.query_by_role_and_label(Role::Pane, "Minimap").is_none());
    let ed = h.state_mut().editor_mut();
    ed.add_unit_at(UnitKind::Product, egui::pos2(760.0, 390.0));
    h.run();
    h.get_by_role_and_label(Role::Pane, "Minimap");

    menu_toggle(&mut h, Toggled::True);
    assert!(h.query_by_role_and_label(Role::Pane, "Minimap").is_none());
    let mut storage = LayoutStorage::default();
    eframe::App::save(h.state_mut(), &mut storage);
    let mut reopened = harness(
        minimap_flowsheet(12).with_saved_workspace_layout(Some(&storage)),
        egui::Theme::Light,
    );
    assert!(
        reopened
            .query_by_role_and_label(Role::Pane, "Minimap")
            .is_none()
    );
    menu_toggle(&mut reopened, Toggled::False);
    reopened.get_by_role_and_label(Role::Pane, "Minimap");
    eframe::App::save(reopened.state_mut(), &mut storage);
    let small = harness(
        minimap_flowsheet(1).with_saved_workspace_layout(Some(&storage)),
        egui::Theme::Light,
    );
    small.get_by_role_and_label(Role::Pane, "Minimap");
}

#[test]
fn minimap_click_drag_and_keyboard_pan_the_canvas() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let mut h = harness(minimap_flowsheet(12), egui::Theme::Light);
    let center = |h: &Harness<FlowsheetApp>| {
        let ed = h.state().editor();
        ed.viewport
            .to_world(ed.canvas_rect, ed.canvas_rect.center())
    };
    let before = center(&h);
    let zoom = h.state().editor().viewport.zoom;
    let map = h.get_by_role_and_label(Role::Pane, "Minimap");
    assert!(
        map.accesskit_node()
            .data()
            .description()
            .unwrap()
            .starts_with("Geometry only.")
    );
    let rect = map.rect();
    let right = rect.center() + vec2(rect.width() * 0.25, 0.0);
    click_at(&mut h, right);
    let after_click = center(&h);
    assert!(after_click.x > before.x + 100.0);
    assert!((after_click.y - before.y).abs() < 1.0);
    assert!(h.get_by_role_and_label(Role::Pane, "Minimap").is_focused());

    let left = rect.center() - vec2(rect.width() * 0.25, 0.0);
    drag(&mut h, right, left);
    let after_drag = center(&h);
    assert!(after_drag.x < before.x);
    assert!(h.state().editor().drag.is_none());
    assert_eq!(h.state().editor().selection, None);
    key(&mut h, Key::ArrowDown);
    assert!(center(&h).y > after_drag.y);
    assert_eq!(h.state().editor().viewport.zoom, zoom);
}

#[test]
fn minimap_fits_all_themes_at_200_percent_with_the_overlay_legend() {
    use egui::accesskit::Role;

    for preset in [
        "LightClassic",
        "DarkClassic",
        "Blueprint",
        "DraftingPaper",
        "HighContrast",
    ] {
        let storage = LayoutStorage(BTreeMap::from([
            ("desktop_theme_v1".into(), preset.into()),
            (
                "desktop_appearance_v1".into(),
                "(scale:200,density:Comfortable,smallest_text:12)".into(),
            ),
        ]));
        let mut h = harness(
            minimap_flowsheet(12).with_saved_workspace_layout(Some(&storage)),
            egui::Theme::Light,
        );
        assert_eq!(h.ctx.zoom_factor(), 2.0);
        open_menu_path(&mut h, &["View", "Stream overlay"]);
        h.get_by_role_and_label(Role::MenuItemRadio, "Pressure overlay")
            .click();
        h.run();
        let map = h.get_by_role_and_label(Role::Pane, "Minimap").rect();
        assert!(
            h.state().editor().canvas_rect.contains_rect(map),
            "{preset}"
        );
        assert!(
            h.get_by_label("Pressure overlay").rect().bottom() < map.top(),
            "{preset}"
        );
    }
}

#[test]
fn snapshot_large_flowsheet_minimap_light() {
    let storage = LayoutStorage(BTreeMap::from([(
        "desktop_minimap_v1".into(),
        "Some(true)".into(),
    )]));
    let mut h = harness(
        minimap_flowsheet(12).with_saved_workspace_layout(Some(&storage)),
        egui::Theme::Light,
    );
    open_menu_path(&mut h, &["View"]);
    h.get_by_role_and_label(egui::accesskit::Role::MenuItem, "Zoom to 100 %")
        .click();
    h.event(Event::PointerGone);
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::Pane, "Minimap");
    check_snapshot(&mut h, "minimap_light");
}

#[test]
fn palette_click_places_and_selects_a_unit() {
    let mut h = harness(FlowsheetApp::default(), egui::Theme::Dark);
    // The grouped palette (A17) is taller than the window: scroll to the entry.
    h.get_by_label("Valve").scroll_to_me();
    h.run();
    h.get_by_label("Valve").click();
    h.run();
    let ed = h.state().editor();
    let units: Vec<_> = ed.fs.units().collect();
    assert_eq!(units.len(), 1);
    assert_eq!(units[0].kind, UnitKind::Valve);
    assert_eq!(ed.selection, Some(Selection::Unit(units[0].id)));
}

#[test]
fn spreadsheet_palette_edits_cells_and_shows_a_value_and_an_error() {
    use flowsheet_project::{CubicVariantChoice, PackageSelection};

    let mut app = FlowsheetApp::default();
    app.editor_mut()
        .new_project(PackageSelection::zero_interactions(
            CubicVariantChoice::PengRobinson,
            vec!["methane".into()],
            "spreadsheet form test",
        ));
    for category in PaletteCategory::ALL {
        app.set_palette_category_open(category, category == PaletteCategory::Logical);
    }
    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_label("Spreadsheet").click();
    h.run();
    let sheet = unit_of_kind(&h, UnitKind::Spreadsheet);
    assert_eq!(h.state().editor().selection, Some(Selection::Unit(sheet)));

    open_units_preferences(&mut h);
    choose_preference(&mut h, "Decimal separator", "Comma (,)");
    h.get_by_label("Close").click();
    h.run();
    h.get_by_label("Open worksheet").focus();
    h.run();
    key(&mut h, Key::Enter);
    let title = format!(
        "Worksheet {}",
        h.state().editor().fs.unit(sheet).unwrap().name
    );
    assert!(
        h.get_by_role_and_label(egui::accesskit::Role::Dialog, &title)
            .get_by_label("Replace cells from CSV…")
            .is_focused()
    );
    key(&mut h, Key::Escape);
    assert!(h.get_by_label("Open worksheet").is_focused());
    key(&mut h, Key::Enter);
    h.get_by_role_and_label(egui::accesskit::Role::Dialog, &title);
    for key in ["Aa Text", "123 Number", "fx Formula", "link Bound value"] {
        h.get_by_label(key);
    }
    for (cell, expression) in [
        ("A1", "=2,5 * (3 + 4)"),
        ("B1", "=A1 / 0"),
        ("C1", "=A1 + 1.25"),
    ] {
        h.get_by_label_contains(&format!("Cell {cell}, ")).click();
        h.run();
        h.get_by_role_and_label(egui::accesskit::Role::TextInput, cell)
            .click();
        h.run();
        h.event(Event::Text(expression.into()));
        h.run();
    }
    h.get_by_role_and_label(egui::accesskit::Role::Dialog, &title)
        .get_by_role_and_label(egui::accesskit::Role::Button, "Close window")
        .focus();
    h.event(Event::PointerGone);
    h.run();
    check_snapshot(&mut h, "worksheet_window_dark");
    h.get_by_role_and_label(egui::accesskit::Role::Dialog, &title)
        .get_by_role_and_label(egui::accesskit::Role::Button, "Close window")
        .click();
    h.run();
    h.get_by_label("Solve (F5)").click();
    h.step();
    finish_solve(&mut h);
    assert_eq!(statuses(&mut h)[0].1, ItemStatus::Warning);
    h.get_by_label("Open worksheet").click();
    h.run();
    h.get_by_label_contains("Cell B1, ").click_accesskit();
    h.run();
    h.get_by_label("Division by zero");
    h.get_by_label_contains("Cell A1, ").click();
    h.run();
    h.get_by_label("A1 = 17,500");
    h.get_by_label_contains("Cell C1, ").click_accesskit();
    h.run();
    h.get_by_label("C1 = 18,750");
    open_units_preferences(&mut h);
    choose_preference(&mut h, "Result table significant figures", "8");
    h.get_by_label("Close").click();
    h.run();
    h.get_by_label("C1 = 18,750000");
}

#[test]
fn worksheet_grid_announces_cells_and_moves_focus_between_grid_and_editor() {
    use egui::accesskit::{Action, Role};
    use egui_kittest::kittest::NodeT;
    use flowsheet_core::units::SimpleLogicalSpec;
    use flowsheet_core::units::simple_logical::{SpreadsheetCell, SpreadsheetSpec};

    let mut app = FlowsheetApp::with_demonstration();
    let ed = app.editor_mut();
    let sheet = ed.add_unit_at(UnitKind::Spreadsheet, Pos2::ZERO);
    ed.fs.set_spec(
        sheet,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::Spreadsheet(SpreadsheetSpec {
            cells: [
                (
                    "A1".parse().unwrap(),
                    SpreadsheetCell::Text("Feed note".into()),
                ),
                (
                    "B1".parse().unwrap(),
                    SpreadsheetCell::Formula("=1 / 0".into()),
                ),
            ]
            .into(),
        })),
    );
    let mut h = harness(app, egui::Theme::Light);
    h.set_size(vec2(840.0, 620.0)).run();
    h.get_by_label("Open worksheet").click_accesskit();
    h.run();

    let grid = h.get_by_role_and_label(Role::Grid, "Worksheet cells");
    let rows = grid.children().collect::<Vec<_>>();
    assert_eq!(rows.len(), 17);
    assert_eq!(grid.accesskit_node().data().row_count(), Some(17));
    assert_eq!(grid.accesskit_node().data().column_count(), Some(9));
    rows[0].get_by_role_and_label(Role::ColumnHeader, "A");
    rows[1].get_by_role_and_label(Role::RowHeader, "1");
    let first = rows[1].get_by_role_and_label(Role::GridCell, "Cell A1, Feed note");
    let data = first.accesskit_node().data();
    assert_eq!(data.description(), Some("Row 1, column A. Specified"));
    assert_eq!(data.is_selected(), Some(true));
    let error = rows[1].get_by_role_and_label(Role::GridCell, "Cell B1, Division by zero");
    let data = error.accesskit_node().data();
    assert_eq!(data.row_index(), Some(1));
    assert_eq!(data.column_index(), Some(2));
    assert_eq!(data.description(), Some("Row 1, column B. Calculated"));
    assert_eq!(data.is_selected(), Some(false));
    assert!(!data.supports_action(Action::Focus));

    h.get_by_role_and_label(Role::MultilineTextInput, "A1")
        .focus();
    h.run();
    key(&mut h, Key::Tab);
    assert!(h.get_by_label("Cell A1, Feed note").is_focused());
    key(&mut h, Key::ArrowUp);
    assert!(h.get_by_label("Cell A1, Feed note").is_focused());
    key(&mut h, Key::ArrowRight);
    let error = h.get_by_label("Cell B1, Division by zero");
    assert!(error.is_focused());
    assert_eq!(error.accesskit_node().is_selected(), Some(true));
    key(&mut h, Key::Enter);
    assert!(h.get_by_role_and_label(Role::TextInput, "B1").is_focused());
    key(&mut h, Key::Escape);
    assert!(h.get_by_label("Cell B1, Division by zero").is_focused());
    h.get_by_role_and_label(Role::Button, "Close window");

    for _ in 0..7 {
        key(&mut h, Key::ArrowRight);
    }
    for _ in 0..16 {
        key(&mut h, Key::ArrowDown);
    }
    let last = h.get_by_label("Cell H16, Blank");
    assert!(last.is_focused());
    assert!(h.ctx.content_rect().contains_rect(last.rect()));
    assert_eq!(
        last.accesskit_node().data().description(),
        Some("Row 16, column H. Optional")
    );
    key(&mut h, Key::Enter);
    assert!(h.get_by_role_and_label(Role::TextInput, "H16").is_focused());
    key(&mut h, Key::Tab);
    assert!(h.get_by_label("Cell H16, Blank").is_focused());
}

#[test]
fn user_unit_mode_editor_configures_and_solves_a_portless_calculator() {
    use flowsheet_core::units::simple_logical::CalculatorSpec;
    use flowsheet_project::{CubicVariantChoice, PackageSelection};

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["methane".into()],
        "calculator mode UI test",
    ));
    let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(0.0, 0.0));
    ed.fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(300.0),
            pressure_pa: Some(500_000.0),
            molar_flow_mol_s: None,
        },
    );
    ed.feeds.insert(feed, vec![1.0]);
    let tag = ed.fs.unit(feed).unwrap().name.clone();
    let product = ed.add_unit_at(UnitKind::Product, egui::pos2(300.0, 0.0));
    let stream = ed
        .fs
        .connect(PortRef::new(feed, 0), PortRef::new(product, 0))
        .unwrap();
    let unit = ed.add_unit_at(UnitKind::UserUnit, egui::pos2(150.0, 100.0));
    ed.selection = Some(Selection::Unit(unit));

    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_label("Operating mode").click();
    h.run();
    h.get_by_label("Custom unit").click();
    h.run();
    h.get_by_label("Output mappings");
    h.get_by_label("Inlet values and formulas");
    assert_eq!(h.state().editor().fs.unit(unit).unwrap().ports().len(), 3);
    h.get_by_label("Operating mode").click();
    h.run();
    h.get_by_label("Calculator").click();
    h.run();
    assert!(h.state().editor().fs.unit(unit).unwrap().ports().is_empty());

    h.get_by_label("Add cell").click();
    h.run();
    h.get_by_label("A1").click();
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "A1")
        .click();
    h.run();
    h.event(Event::Text("=2,5 * 7".into()));
    h.run();
    open_units_preferences(&mut h);
    choose_preference(&mut h, "Decimal separator", "Comma (,)");
    h.get_by_label("Close").click();
    h.run();
    h.get_by_label("17,500");
    h.get_by_label("Write A1 to process spec").click();
    h.run();
    h.get_by_label(&format!("{tag} · molar flow · Molar flow (mol/s)"))
        .click();
    h.run();
    let calc = CalculatorSpec::of(&h.state().editor().fs.unit(unit).unwrap().spec).unwrap();
    assert_eq!(calc.outputs[&"A1".parse().unwrap()].unit, feed);
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    let results = h.state().editor().results.as_ref().unwrap();
    assert_eq!(results.streams[&stream].molar_flow_mol_s, 17.5);
}

#[test]
fn calculator_target_picker_explains_unavailable_targets() {
    use egui_kittest::kittest::NodeT;
    use flowsheet_core::units::SimpleLogicalSpec;
    use flowsheet_core::units::simple_logical::{
        CalculatorSpec, MaterialCellProperty, SpreadsheetCell, UserUnitSpec,
    };

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    let unit = ed.add_unit_at(UnitKind::UserUnit, egui::pos2(230.0, 170.0));
    let mut calculator = CalculatorSpec::default();
    calculator.sheet.cells.insert(
        "A1".parse().unwrap(),
        SpreadsheetCell::Material {
            stream: None,
            property: MaterialCellProperty::Temperature,
        },
    );
    ed.fs.set_spec(
        unit,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::UserUnit(UserUnitSpec::Calculator(
            calculator,
        ))),
    );
    ed.selection = Some(Selection::Unit(unit));
    let mut h = harness(app, egui::Theme::Light);
    let picker = "Write A1 to process spec";
    h.get_by_label(picker).click();
    h.run();
    h.get_by_label("This project has no Calculator targets.");
    key(&mut h, Key::Escape);

    let ed = h.state_mut().editor_mut();
    let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(30.0, 170.0));
    ed.fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(300.0),
            pressure_pa: None,
            molar_flow_mol_s: None,
        },
    );
    let tag = ed.fs.unit(feed).unwrap().name.clone();
    ed.selection = Some(Selection::Unit(unit));
    h.run();
    h.get_by_label(picker).click();
    h.run();
    for label in [
        "temperature · Temperature (K) · Clear the fixed value first",
        "pressure · Absolute pressure (Pa) · Incompatible quantity · cell supplies Temperature (K)",
    ] {
        assert!(
            h.get_by_label(&format!("{tag} · {label}"))
                .accesskit_node()
                .is_disabled()
        );
    }
}

#[test]
fn desktop_equation_model_loads_a_starter_and_solves_it() {
    use flowsheet_project::{CubicVariantChoice, PackageSelection};

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["methane".into()],
        "Equation Model UI test",
    ));
    let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(30.0, 160.0));
    let unit = ed.add_unit_at(UnitKind::UserUnit, egui::pos2(210.0, 160.0));
    let product = ed.add_unit_at(UnitKind::Product, egui::pos2(390.0, 160.0));
    ed.fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(300.0),
            pressure_pa: Some(500_000.0),
            molar_flow_mol_s: Some(2.0),
        },
    );
    ed.feeds.insert(feed, vec![1.0]);
    ed.fs
        .connect(PortRef::new(feed, 0), PortRef::new(unit, 0))
        .unwrap();
    let outlet = ed
        .fs
        .connect(PortRef::new(unit, 1), PortRef::new(product, 0))
        .unwrap();
    ed.selection = Some(Selection::Unit(unit));

    let mut h = harness(app, egui::Theme::Dark);
    for label in [
        "Operating mode",
        "Equation model",
        "Load model example",
        "Temperature offset",
    ] {
        h.get_by_label(label).click();
        h.run();
    }
    h.get_by_role_and_label(egui::accesskit::Role::MultilineTextInput, "Model equations");
    h.get_by_label("Solve (F5)").click();
    // Dispatch the queued click before checking whether the solver is running.
    h.step();
    finish_solve(&mut h);
    let results = h.state().editor().results.as_ref().unwrap();
    assert_eq!(
        results.streams[&outlet]
            .state
            .as_ref()
            .unwrap()
            .temperature_k,
        330.0
    );
    assert_eq!(
        results.units[&unit].equation_values.as_ref().unwrap()["delta_T"],
        30.0
    );

    h.get_by_role_and_label(egui::accesskit::Role::MultilineTextInput, "Model equations")
        .click();
    h.run();
    key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
    h.event(Event::Paste(
        "param delta_T = 25\nlet T_out = T_in + delta_T".into(),
    ));
    h.run();
    h.get_by_label("Solve (F5)").click();
    h.step();
    finish_solve(&mut h);
    let results = h.state().editor().results.as_ref().unwrap();
    assert_eq!(
        results.streams[&outlet]
            .state
            .as_ref()
            .unwrap()
            .temperature_k,
        325.0
    );

    for label in [
        "Operating mode",
        "Module assembly",
        "Open model builder",
        "Load starter heater",
    ] {
        h.get_by_label(label).click();
        h.run();
    }
    h.get_by_label("-- Stale (recalculate)");
    assert!(h.query_by_label("Solved values (SI)").is_none());
}

#[test]
fn module_builder_shared_entry_and_graph_controls() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let mut app = FlowsheetApp::with_demonstration();
    let unit = app
        .editor_mut()
        .add_unit_at(UnitKind::UserUnit, egui::pos2(230.0, 100.0));
    app.editor_mut().selection = Some(Selection::Unit(unit));
    let mut h = harness(app, egui::Theme::Light);
    let center = to_screen(&h, h.state().editor().layout[&unit]);
    right_click_at(&mut h, center);
    h.get_by_role_and_label(Role::Menu, "Unit context menu")
        .get_by_role_and_label(Role::MenuItem, "Open model builder");
    key(&mut h, Key::Escape);

    open_command_search(&mut h);
    search_for(&mut h, "open model builder");
    key(&mut h, Key::Enter);
    h.run();
    assert_eq!(
        h.get_by_role_and_label(Role::Tab, "Model builder")
            .accesskit_node()
            .data()
            .is_selected(),
        Some(true)
    );
    assert!(h.get_by_label("Back to flowsheet").is_focused());

    let outer_zoom = h.state().editor().viewport.zoom;
    h.get_by_label("Zoom out").click();
    h.run();
    let field = h.get_by_label("Module graph zoom percentage");
    assert_eq!(field.accesskit_node().data().value(), Some("83 %"));
    assert_eq!(h.state().editor().viewport.zoom, outer_zoom);
    h.get_by_label("Graph panels adapt to window width");

    open_command_search(&mut h);
    search_for(&mut h, "place module");
    key(&mut h, Key::Enter);
    h.run();
    h.get_by_role_and_label(Role::Dialog, "Place module")
        .get_by_label("Place Process inlet")
        .click();
    h.run();
    use flowsheet_core::units::SimpleLogicalSpec;
    use flowsheet_core::units::simple_logical::UserUnitSpec;
    let UnitSpec::SimpleLogical(SimpleLogicalSpec::UserUnit(UserUnitSpec::ModuleAssembly(graph))) =
        &h.state().editor().fs.unit(unit).unwrap().spec
    else {
        panic!("expected module graph");
    };
    assert_eq!(graph.modules.len(), 1);

    h.get_by_label("Back to flowsheet").click();
    h.run();
    assert_eq!(
        h.get_by_role_and_label(Role::Tab, "Flowsheet")
            .accesskit_node()
            .data()
            .is_selected(),
        Some(true)
    );
}

#[test]
fn module_builder_restores_visible_focus_after_leaving_and_editing() {
    use egui::accesskit::Role;

    let mut app = FlowsheetApp::with_demonstration();
    let unit = app
        .editor_mut()
        .add_unit_at(UnitKind::UserUnit, egui::pos2(230.0, 100.0));
    app.editor_mut().selection = Some(Selection::Unit(unit));
    let mut h = harness_at_size(app, egui::Theme::Light, vec2(940.0, 660.0));

    h.get_by_label("Open model builder").click();
    h.run();
    h.get_by_label("Back to flowsheet").click();
    h.run();
    assert!(h.get_by_label("Open model builder").is_focused());

    h.get_by_role_and_label(Role::Tab, "Properties").click();
    h.run();
    h.get_by_label("Edit components").focus();
    h.run();
    open_command_search(&mut h);
    search_for(&mut h, "open model builder");
    key(&mut h, Key::Enter);
    h.get_by_label("Back to flowsheet").click();
    h.run();
    assert!(h.get_by_role_and_label(Role::Tab, "Flowsheet").is_focused());

    for label in [
        "Open model builder",
        "Load starter heater",
        "Select Heat-transfer law",
    ] {
        h.get_by_label(label).click();
        h.run();
    }
    for escape in [false, true] {
        h.get_by_label("Module inspector").click();
        h.run();
        h.get_by_label("Delete module").click();
        h.run();
        let dialog = h.get_by_role_and_label(Role::Dialog, "Delete module");
        if escape {
            key(&mut h, Key::Escape);
        } else {
            dialog.get_by_label("Cancel").click();
        }
        h.run();
        assert!(h.get_by_label("Module inspector").is_focused());
        assert!(
            h.query_by_role_and_label(Role::Dialog, "Delete module")
                .is_none()
        );
    }

    for action in [
        "Cancel source edit",
        "Save to module library",
        "Save and replace module",
    ] {
        h.get_by_label("Module inspector").click();
        h.run();
        h.get_by_label("Fork heat-transfer law").click();
        h.run();
        h.get_by_label(action).click();
        h.run();
        let card = h.get_by_label("Select Heat-transfer law");
        assert!(card.is_focused(), "{action}");
        assert!(
            h.get_by_label("Module graph")
                .rect()
                .contains_rect(card.rect())
        );
    }
    h.get_by_label("Module inspector").click();
    h.run();
    h.get_by_label("Edit module source");
}

#[test]
fn module_builder_fit_keeps_starter_routes_and_selected_details_visible() {
    use egui::Shape;
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_core::PortDirection;
    use flowsheet_core::units::simple_logical::module_assembly::ModuleAssemblySpec;

    let starter = ModuleAssemblySpec::heater_starter();
    for (width, height) in [(1280.0, 720.0), (1024.0, 768.0)] {
        for scale in [150, 200] {
            for theme in [egui::Theme::Light, egui::Theme::Dark] {
                for high_contrast in [false, true] {
                    let mut storage = LayoutStorage(BTreeMap::from([(
                        "desktop_appearance_v1".into(),
                        format!("(scale:{scale},density:Comfortable,smallest_text:12)"),
                    )]));
                    if high_contrast {
                        storage
                            .0
                            .insert("desktop_theme_v1".into(), "HighContrast".into());
                    }
                    let mut app = FlowsheetApp::with_demonstration()
                        .with_saved_workspace_layout(Some(&storage));
                    let unit = app
                        .editor_mut()
                        .add_unit_at(UnitKind::UserUnit, egui::pos2(230.0, 100.0));
                    app.editor_mut().selection = Some(Selection::Unit(unit));
                    let mut h =
                        harness_at_size(app, theme, vec2(width, height) / (scale as f32 / 100.0));
                    for label in [
                        "Open model builder",
                        "Load starter heater",
                        "Fit module graph",
                    ] {
                        h.get_by_label(label).focus();
                        h.run();
                        key(&mut h, Key::Enter);
                    }
                    h.event(Event::PointerGone);
                    h.run();
                    let graph = h.get_by_role_and_label(Role::Pane, "Module graph");
                    let bounds = graph.rect();
                    let case = (width, height, scale, theme, high_contrast);
                    let port_name = |port: flowsheet_core::units::simple_logical::module_assembly::ModulePort| {
                        let unit = match port.quantity().unit() {
                            "" => "material",
                            unit => unit,
                        };
                        format!("{} ({unit})", port.label())
                    };
                    for module in &starter.modules {
                        assert!(
                            bounds.contains_rect(
                                h.get_by_label(&format!("Select {}", module.name)).rect()
                            ),
                            "{case:?} {}",
                            module.name,
                        );
                    }
                    assert_eq!(
                        h.get_all_by_role(Role::Button)
                            .filter(|node| node
                                .accesskit_node()
                                .data()
                                .label()
                                .is_some_and(|label| label.starts_with("Select wire from ")))
                            .count(),
                        starter.links.len(),
                        "{case:?}",
                    );
                    for link in &starter.links {
                        for (direction, endpoint) in [("Output", link.from), ("Input", link.to)] {
                            let module = &starter.modules[endpoint.module as usize - 1];
                            let label = format!(
                                "{direction} {} · {}",
                                module.name,
                                port_name(endpoint.port)
                            );
                            assert!(
                                bounds.contains_rect(h.get_by_label(&label).rect()),
                                "{case:?} {label}"
                            );
                        }
                    }
                    let wire_paths = h
                        .output()
                        .shapes
                        .iter()
                        .filter(|entry| {
                            entry.clip_rect.min.distance(bounds.min) < 0.01
                                && entry.clip_rect.max.distance(bounds.max) < 0.01
                        })
                        .filter_map(|entry| match &entry.shape {
                            Shape::Path(path) => Some(path),
                            _ => None,
                        })
                        .collect::<Vec<_>>();
                    assert!(!wire_paths.is_empty(), "{case:?}");
                    assert!(
                        wire_paths
                            .iter()
                            .all(|path| path.points.iter().all(|&point| bounds.contains(point))),
                        "{case:?}"
                    );

                    graph.focus();
                    h.run();
                    for index in [0, 3, 1, 2, 4] {
                        key(&mut h, Key::Tab);
                        h.run();
                        let module = &starter.modules[index];
                        let label = format!("Select {}", module.name);
                        let card = h.get_by_label(&label);
                        assert!(card.is_focused(), "{case:?} {}", module.name);
                        assert!(
                            h.get_by_label("Module graph")
                                .rect()
                                .contains_rect(card.rect()),
                            "{case:?}"
                        );
                        assert!(
                            h.ctx
                                .content_rect()
                                .contains_rect(h.get_by_label(&module.name).rect()),
                            "{case:?}"
                        );
                        for port in module.kind.ports() {
                            let direction = match port.direction {
                                PortDirection::Inlet => "Input",
                                PortDirection::Outlet => "Output",
                            };
                            let label = format!("{direction} {}", port_name(port.port));
                            let detail = h.get_by_label(&label);
                            assert!(
                                h.ctx.content_rect().contains_rect(detail.rect()),
                                "{case:?} {label}"
                            );
                        }
                    }
                    let port = "Input Heat-transfer law · T_in (K)";
                    h.get_by_label(port).focus();
                    h.run();
                    assert!(h.get_by_label(port).is_focused(), "{case:?}");
                    h.get_by_label("Heat-transfer law");
                    h.get_by_label("Input T_in (K)");
                }
            }
        }
    }
}

#[test]
fn module_builder_graph_has_its_own_keyboard_focus_outline_in_each_theme() {
    use egui::accesskit::Role;
    use egui::{Color32, Shape};
    use egui_kittest::kittest::NodeT;
    use engineering_desktop_style::theme::contrast_ratio;

    for theme in [
        "LightClassic",
        "DarkClassic",
        "Blueprint",
        "DraftingPaper",
        "HighContrast",
    ] {
        let storage = LayoutStorage(BTreeMap::from([("desktop_theme_v1".into(), theme.into())]));
        let mut app =
            FlowsheetApp::with_demonstration().with_saved_workspace_layout(Some(&storage));
        let unit = app
            .editor_mut()
            .add_unit_at(UnitKind::UserUnit, egui::pos2(230.0, 100.0));
        app.editor_mut().selection = Some(Selection::Unit(unit));
        let mut h = harness_at_size(app, egui::Theme::Light, vec2(940.0, 660.0));
        h.get_by_label("Open model builder").click();
        h.run();
        let graph_border = |h: &Harness<FlowsheetApp>| {
            let bounds = h.get_by_label("Module graph").rect();
            h.output()
                .shapes
                .iter()
                .find_map(|entry| match &entry.shape {
                    Shape::Rect(shape)
                        if shape.rect == bounds.shrink(3.0) && shape.stroke.width > 0.0 =>
                    {
                        Some(shape.stroke.color)
                    }
                    _ => None,
                })
        };
        for populated in [false, true] {
            if populated {
                h.get_by_label("Load starter heater").click();
                h.run();
            }
            h.event(Event::PointerGone);
            h.get_by_label("Module inspector").focus();
            h.run();
            key(&mut h, Key::Tab);
            h.run();
            let graph = h.get_by_role_and_label(Role::Pane, "Module graph");
            assert!(graph.is_focused(), "{theme}");
            let bounds = graph.rect();
            let focus = graph_border(&h).expect("graph focus outline");
            let background = h
                .output()
                .shapes
                .iter()
                .find_map(|entry| match &entry.shape {
                    Shape::Rect(shape) if shape.rect == bounds && shape.stroke.is_empty() => {
                        Some(shape.fill)
                    }
                    _ => None,
                })
                .expect("graph background");
            let gray = |color: Color32| {
                Color32::from_gray(
                    (0.2126 * f32::from(color.r())
                        + 0.7152 * f32::from(color.g())
                        + 0.0722 * f32::from(color.b()))
                    .round() as u8,
                )
            };
            assert!(
                contrast_ratio(gray(focus), gray(background)) >= 3.0,
                "{theme}"
            );
        }
        key(&mut h, Key::Tab);
        h.run();
        let card = h.get_by_label("Select Process inlet");
        assert!(card.is_focused(), "{theme}");
        assert!(card.accesskit_node().is_selected().unwrap(), "{theme}");
        assert!(graph_border(&h).is_none(), "{theme}");
        key(&mut h, Key::Enter);
        h.run();
        let port = h.get_by_label("Output Process inlet · feed (material)");
        assert!(port.is_focused(), "{theme}");
        let port_focus_rect = port.rect().expand(1.0);
        assert!(
            h.output().shapes.iter().any(|entry| {
                matches!(&entry.shape, Shape::Rect(shape) if shape.rect == port_focus_rect && !shape.stroke.is_empty())
            }),
            "{theme}",
        );
        assert!(graph_border(&h).is_none(), "{theme}");
    }
}

#[test]
fn module_builder_guides_the_first_heater_in_each_theme() {
    use egui::accesskit::Role;

    let mut app = FlowsheetApp::with_demonstration();
    let ed = app.editor_mut();
    let unit = ed.add_unit_at(UnitKind::UserUnit, egui::pos2(230.0, 170.0));
    ed.selection = Some(Selection::Unit(unit));
    let mut h = harness(app, egui::Theme::Light);
    for label in [
        "Custom unit · Map worksheet cells to outlet pressure, temperature or duty.",
        "Equation model · Write equations for the outlet conditions and solve for unknowns.",
        "Calculator · Use a portless worksheet to set other units' inputs.",
        "Module assembly · Wire modules together in a visual heater model.",
    ] {
        h.get_by_label(label);
    }

    h.get_by_label("Open model builder").click();
    h.run();
    h.get_by_label("Starter heater checklist");
    for role in [
        "Process inlet",
        "Heat-transfer law",
        "Material/energy balance",
        "Outlet properties",
        "Process outlet",
    ] {
        h.get_by_label(&format!("Add {role}"));
    }
    h.get_by_label_contains("choose Back to flowsheet and Solve (F5)");
    h.get_by_role_and_label(Role::TextInput, "Search modules")
        .focus();
    h.run();
    h.event(Event::Text("unmatched catalog query".into()));
    h.run();
    h.get_by_label("No modules match. Clear the filter to see all modules.");
    h.get_by_label("Clear filter").focus();
    h.run();
    key(&mut h, Key::Enter);
    h.get_by_label("Place Heat-transfer law");
    assert!(h.get_by_label("Search modules").is_focused());

    h.get_by_label("Load starter heater").click();
    h.run();
    h.get_by_label("Select Heat-transfer law").click();
    h.run();
    let relation = "Q = UA * (T_utility - (T_in + T_out) / 2)";
    for theme in [
        "Light Classic",
        "Dark Classic",
        "Blueprint",
        "Drafting Paper",
        "High Contrast",
    ] {
        open_command_search(&mut h);
        search_for(&mut h, theme);
        h.get_by_role_and_label(Role::ListItem, theme)
            .click_accesskit();
        h.run();
        h.get_by_label(relation);
        h.get_by_label("Exposed on User unit");
    }
    h.get_by_label("Back to flowsheet").click();
    h.run();
    h.get_by_label(relation);
    h.get_by_label("Exposed parameters");
}

#[test]
fn module_parameters_reject_out_of_bounds_drafts_and_undo_one_commit() {
    use flowsheet_core::units::SimpleLogicalSpec;
    use flowsheet_core::units::simple_logical::UserUnitSpec;

    let mut app = FlowsheetApp::with_demonstration();
    let ed = app.editor_mut();
    let unit = ed.add_unit_at(UnitKind::UserUnit, egui::pos2(230.0, 170.0));
    ed.selection = Some(Selection::Unit(unit));
    let mut h = harness_at_size(app, egui::Theme::Light, vec2(1600.0, 940.0));
    open_units_preferences(&mut h);
    choose_preference(&mut h, "Decimal separator", "Comma (,)");
    h.get_by_label("Close").click();
    h.run();
    for label in [
        "Open model builder",
        "Load starter heater",
        "Select Heat-transfer law",
    ] {
        h.get_by_label(label).click();
        h.run();
    }
    let spec = |h: &Harness<FlowsheetApp>| h.state().editor().fs.unit(unit).unwrap().spec.clone();
    let original = spec(&h);
    for (field, invalid, valid) in [
        ("UA", "-5", "125,5 W/K"),
        ("dp", "1e11", "1,5 kPa"),
        ("Heat-transfer law · UA", "-5", "125,5 W/K"),
    ] {
        if field != "UA" {
            h.get_by_label(if field == "dp" {
                "Select Outlet properties"
            } else {
                "Back to flowsheet"
            })
            .click();
            h.run();
        }
        type_number(&mut h, field, invalid);
        assert_eq!(spec(&h), original);
        h.get_by_label_contains("Enter a value from");
        type_number(&mut h, field, valid);
        let UnitSpec::SimpleLogical(SimpleLogicalSpec::UserUnit(UserUnitSpec::ModuleAssembly(
            assembly,
        ))) = spec(&h)
        else {
            panic!("expected starter assembly");
        };
        if field == "dp" {
            assert_eq!(assembly.modules[3].parameter("dp"), Some(1500.0));
        } else {
            assert_eq!(assembly.modules[1].parameter("UA"), Some(125.5));
        }
        key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
        assert_eq!(spec(&h), original);
    }
}

fn type_number(h: &mut Harness<FlowsheetApp>, field: &str, text: &str) {
    h.get_by_role_and_label(egui::accesskit::Role::SpinButton, field)
        .click();
    h.run();
    key_with_modifiers(h, Key::A, Modifiers::COMMAND);
    h.event(Event::Text(text.into()));
    h.run();
    key(h, Key::Enter);
}

#[test]
fn module_graph_pointer_gestures_preserve_group_and_wire_undo() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_core::units::SimpleLogicalSpec;
    use flowsheet_core::units::simple_logical::UserUnitSpec;

    let mut app = FlowsheetApp::with_demonstration();
    let ed = app.editor_mut();
    let unit = ed.add_unit_at(UnitKind::UserUnit, egui::pos2(230.0, 170.0));
    ed.selection = Some(Selection::Unit(unit));
    let mut h = harness_at_size(app, egui::Theme::Light, vec2(1600.0, 940.0));
    for label in ["Open model builder", "Load starter heater"] {
        h.get_by_label(label).click();
        h.run();
    }
    let position = |h: &Harness<FlowsheetApp>, label: &str| h.get_by_label(label).rect().center();
    let layout = |h: &Harness<FlowsheetApp>| {
        h.state().editor().to_project().unwrap().module_layout[&unit].clone()
    };
    let link_count = |h: &Harness<FlowsheetApp>| {
        let UnitSpec::SimpleLogical(SimpleLogicalSpec::UserUnit(UserUnitSpec::ModuleAssembly(
            graph,
        ))) = &h.state().editor().fs.unit(unit).unwrap().spec
        else {
            panic!("expected module assembly");
        };
        graph.links.len()
    };
    let canvas = h.get_by_role_and_label(Role::Pane, "Module graph").rect();
    let inlet = "Select Process inlet";
    let law = "Select Heat-transfer law";
    let before = position(&h, law);
    let zoom = |h: &Harness<FlowsheetApp>| {
        h.get_by_label("Module graph zoom percentage")
            .accesskit_node()
            .data()
            .value()
            .unwrap()
            .to_owned()
    };
    let initial_zoom = zoom(&h);
    h.event(Event::PointerMoved(canvas.center()));
    h.step();
    h.event(Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        source: egui::MouseWheelSource::Wheel,
        delta: vec2(14.0, 20.0),
        modifiers: Modifiers::NONE,
        phase: egui::TouchPhase::Move,
    });
    h.run_steps(12);
    assert_eq!(zoom(&h), initial_zoom);
    assert!(position(&h, law).y > before.y + 5.0);
    h.event(Event::Zoom(1.15));
    h.run();
    assert_ne!(zoom(&h), initial_zoom);
    let empty = canvas.left_top() + vec2(10.0, 10.0);
    let before = position(&h, law);
    drag(&mut h, empty, empty + vec2(20.0, 28.0));
    assert!(position(&h, law).x > before.x + 10.0);
    h.get_by_label("Fit module graph").click();
    h.run();

    let shift_button = |h: &mut Harness<FlowsheetApp>, pos, pressed| {
        h.event(Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::SHIFT,
        });
        h.step();
    };
    h.get_by_label(inlet).click();
    h.run();
    let law_pos = position(&h, law);
    h.event(Event::ModifiersChanged(Modifiers::SHIFT));
    h.event(Event::PointerMoved(law_pos));
    h.step();
    shift_button(&mut h, law_pos, true);
    shift_button(&mut h, law_pos, false);
    h.run();
    h.get_by_label("2 modules selected");
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    let initial_layout = layout(&h);
    drag(&mut h, law_pos, law_pos + vec2(28.0, 34.0));
    let moved = layout(&h);
    assert_ne!(moved[&1], initial_layout[&1]);
    assert_ne!(moved[&2], initial_layout[&2]);
    assert_eq!(moved[&3], initial_layout[&3]);
    key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
    assert_eq!(layout(&h), initial_layout);

    let inlet_header = h.get_by_label(inlet).rect();
    let law_header = h.get_by_label(law).rect();
    let start = egui::pos2(inlet_header.left() - 8.0, law_header.top() - 8.0);
    let end = egui::pos2(
        law_header.right() + 6.0,
        inlet_header.bottom() + 62.0 * law_header.height() / 36.0,
    );
    h.event(Event::ModifiersChanged(Modifiers::SHIFT));
    h.event(Event::PointerMoved(start));
    h.step();
    shift_button(&mut h, start, true);
    for i in 1..=10 {
        h.event(Event::PointerMoved(start.lerp(end, i as f32 / 10.0)));
        h.step();
    }
    shift_button(&mut h, end, false);
    h.run();
    h.get_by_label("2 modules selected");
    h.event(Event::ModifiersChanged(Modifiers::NONE));

    let wire = "Select wire from Heat-transfer law · Q (W) to Material/energy balance · Q (W)";
    let from = "Output Heat-transfer law · Q (W)";
    let to = "Input Material/energy balance · Q (W)";
    let initial_links = link_count(&h);
    // At this stage the middle runs can overlap. Click the receiving stub,
    // which is separated from the other wires by the card's port spacing.
    let balance = h.get_by_label("Select Material/energy balance").rect();
    let wire_pos = egui::pos2(balance.left() - 10.0, position(&h, to).y);
    click_at(&mut h, wire_pos);
    assert_eq!(
        h.get_by_label(wire).accesskit_node().data().is_selected(),
        Some(true)
    );
    key(&mut h, Key::Delete);
    assert_eq!(link_count(&h), initial_links - 1);
    let (a, b) = (position(&h, from), position(&h, to));
    drag(&mut h, a, b);
    assert_eq!(link_count(&h), initial_links);
    key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
    assert_eq!(link_count(&h), initial_links - 1);
    key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
    assert_eq!(link_count(&h), initial_links);
}

#[test]
fn module_graph_traces_the_outlet_route_at_compact_width() {
    use egui_kittest::kittest::NodeT;

    let mut app = FlowsheetApp::with_demonstration();
    let ed = app.editor_mut();
    let unit = ed.add_unit_at(UnitKind::UserUnit, egui::pos2(230.0, 170.0));
    ed.selection = Some(Selection::Unit(unit));
    let mut h = harness_at_size(app, egui::Theme::Light, vec2(810.0, 750.0));
    open_command_search(&mut h);
    search_for(&mut h, "open model builder");
    key(&mut h, Key::Enter);
    for label in ["Load starter heater", "Fit module graph", "Module ports"] {
        h.get_by_label(label).click();
        h.run();
    }
    let connection = "Outlet properties · outlet (material) to Process outlet · outlet (material)";
    let label = format!("Trace {connection}");
    h.get_by_label(&label).focus();
    h.run();
    key(&mut h, Key::Enter);
    h.run();
    assert!(h.query_by_label(&label).is_none());
    let wire = format!("Select wire from {connection}");
    assert_eq!(
        h.get_by_label(&wire).accesskit_node().data().is_selected(),
        Some(true)
    );
    let graph = h.get_by_label("Module graph").rect();
    let properties = h.get_by_label("Select Outlet properties").rect();
    let outlet = h.get_by_label("Select Process outlet").rect();
    let balance = h.get_by_label("Select Material/energy balance").rect();
    let balance_card = egui::Rect::from_min_size(
        balance.min,
        vec2(balance.width(), balance.height() * 122.0 / 36.0),
    );
    let trace = h
        .output()
        .shapes
        .iter()
        .find_map(|clipped| {
            let egui::Shape::Path(path) = &clipped.shape else {
                return None;
            };
            (path.stroke.width == 6.0).then_some(&path.points)
        })
        .unwrap();
    assert!(trace.iter().all(|&point| graph.contains(point)));
    assert!((trace.first().unwrap().x - properties.right()).abs() < 1.0);
    assert!((trace.last().unwrap().x - outlet.left()).abs() < 1.0);
    assert!(!line_crosses_rect(trace, balance_card.shrink(1.0)));
}

#[test]
fn incomplete_module_graph_blocks_solve_and_explains_the_missing_role() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_core::UnitStatus;
    use flowsheet_core::units::SimpleLogicalSpec;
    use flowsheet_core::units::simple_logical::{ModuleAssemblySpec, UserUnitSpec};
    use flowsheet_project::{CubicVariantChoice, PackageSelection};

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["methane".into()],
        "Builder readiness test",
    ));
    let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(30.0, 160.0));
    let unit = ed.add_unit_at(UnitKind::UserUnit, egui::pos2(210.0, 160.0));
    let product = ed.add_unit_at(UnitKind::Product, egui::pos2(390.0, 160.0));
    ed.fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(300.0),
            pressure_pa: Some(500_000.0),
            molar_flow_mol_s: Some(2.0),
        },
    );
    ed.feeds.insert(feed, vec![1.0]);
    ed.fs
        .connect(PortRef::new(feed, 0), PortRef::new(unit, 0))
        .unwrap();
    ed.fs
        .connect(PortRef::new(unit, 1), PortRef::new(product, 0))
        .unwrap();

    let starter = ModuleAssemblySpec::heater_starter();
    let set_graph = |ed: &mut thermo_desktop::editor::Editor, graph| {
        ed.fs.set_spec(
            unit,
            UnitSpec::SimpleLogical(SimpleLogicalSpec::UserUnit(UserUnitSpec::ModuleAssembly(
                graph,
            ))),
        );
    };
    set_graph(
        ed,
        ModuleAssemblySpec {
            modules: starter.modules[..1].to_vec(),
            ..Default::default()
        },
    );
    ed.selection = Some(Selection::Unit(unit));
    let mut h = harness(app, egui::Theme::Light);
    let diagnostic = "add a Process outlet module";
    assert_eq!(
        h.state().editor().fs.unit_status(unit),
        Some(UnitStatus::Underspecified)
    );
    h.get_by_label_contains("Underspecified");
    let solve = h.get_by_label("Solve (F5)");
    assert!(solve.accesskit_node().is_disabled());
    let reason = solve
        .accesskit_node()
        .data()
        .description()
        .unwrap()
        .to_owned();
    assert!(reason.contains(diagnostic));
    key(&mut h, Key::F5);
    assert!(!h.state().editor().is_solving());
    assert!(h.state().editor().failure.is_none());
    h.get_by_label_contains("Messages, ").click();
    h.run();
    h.get_by_role_and_label(Role::Link, &format!("! {reason}"));
    h.get_by_label("Open model builder").click();
    h.run();
    h.get_by_label("! Underspecified");
    h.get_by_label(diagnostic);

    set_graph(h.state_mut().editor_mut(), starter);
    h.run();
    h.get_by_label("- Ready (not solved)");
    assert!(!h.get_by_label("Solve (F5)").accesskit_node().is_disabled());
    h.get_by_label("Solve (F5)").click();
    h.step();
    finish_solve(&mut h);
    assert!(
        h.state()
            .editor()
            .results
            .as_ref()
            .unwrap()
            .units
            .contains_key(&unit)
    );
}

#[test]
fn module_diagnostics_focus_the_missing_input_and_pressure_drop() {
    use flowsheet_core::units::SimpleLogicalSpec;
    use flowsheet_core::units::simple_logical::module_assembly::{
        MODULE_INTERFACE_VERSION, ModuleDefinition, ModuleImplementation, ModuleKind,
    };
    use flowsheet_core::units::simple_logical::{ModuleAssemblySpec, UserUnitSpec};
    use flowsheet_project::{CubicVariantChoice, PackageSelection};

    for width in [900.0, 1440.0] {
        let mut app = FlowsheetApp::default();
        let ed = app.editor_mut();
        ed.new_project(PackageSelection::zero_interactions(
            CubicVariantChoice::PengRobinson,
            vec!["methane".into()],
            "Module diagnostics",
        ));
        let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(30.0, 160.0));
        let unit = ed.add_unit_at(UnitKind::UserUnit, egui::pos2(210.0, 160.0));
        let product = ed.add_unit_at(UnitKind::Product, egui::pos2(390.0, 160.0));
        ed.fs.set_spec(
            feed,
            UnitSpec::Feed {
                temperature_k: Some(300.0),
                pressure_pa: Some(500_000.0),
                molar_flow_mol_s: Some(2.0),
            },
        );
        ed.feeds.insert(feed, vec![1.0]);
        ed.fs
            .connect(PortRef::new(feed, 0), PortRef::new(unit, 0))
            .unwrap();
        ed.fs
            .connect(PortRef::new(unit, 1), PortRef::new(product, 0))
            .unwrap();
        let set_graph = |ed: &mut thermo_desktop::editor::Editor, graph| {
            assert!(ed.fs.set_spec(
                unit,
                UnitSpec::SimpleLogical(SimpleLogicalSpec::UserUnit(UserUnitSpec::ModuleAssembly(
                    graph
                ),))
            ));
        };
        let mut graph = ModuleAssemblySpec::heater_starter();
        graph.modules[3]
            .parameter_overrides
            .insert("dp".into(), 600_000.0);
        let mut incomplete = graph.clone();
        incomplete.links.pop();
        set_graph(ed, incomplete);
        ed.selection = Some(Selection::Unit(unit));
        let mut h = harness_at_size(app, egui::Theme::Light, vec2(width, 680.0));
        h.get_by_label("Open model builder").click();
        h.run();
        h.get_by_label_contains("Locate module 3: Module 3 port Q")
            .click();
        h.run();
        assert!(
            h.get_by_label("Input Material/energy balance · Q (W)")
                .is_focused(),
            "width {width}, focus {:?}",
            h.ctx.memory(|memory| memory.focused())
        );

        set_graph(h.state_mut().editor_mut(), graph.clone());
        h.run();
        h.get_by_label("Solve (F5)").click();
        h.step();
        finish_solve(&mut h);
        h.get_by_label_contains("Locate module 4: ").click();
        h.run();
        assert!(
            h.get_all_by_label("dp").any(|control| control.is_focused()),
            "width {width}"
        );

        if width > 1000.0 {
            let source = "let headroom = p_out - 600000\nif headroom < 0 => error see module 4, line 1\nelse => 15";
            let mut authored = graph;
            authored.modules[3].parameter_overrides.clear();
            authored.modules[1].kind = ModuleKind::Authored { definition: 1 };
            authored.definitions.push(ModuleDefinition {
                id: 1,
                name: "Diagnostic law".into(),
                interface_version: MODULE_INTERFACE_VERSION,
                implementation: ModuleImplementation::Routine {
                    source: source.into(),
                },
            });
            h.get_by_label("Back to flowsheet").click();
            h.run();
            set_graph(h.state_mut().editor_mut(), authored);
            for label in [
                "Open model builder",
                "Select Heat-transfer law",
                "Edit module source",
            ] {
                h.get_by_label(label).click();
                h.run();
            }
            h.get_by_label("Solve (F5)").click();
            h.step();
            finish_solve(&mut h);
            h.get_by_label_contains("Locate module 2: ").click();
            h.run();
            let assert_source_target = |h: &mut Harness<FlowsheetApp>| {
                use egui::accesskit::Role;
                use egui_kittest::kittest::NodeT;
                let label = "Module implementation source";
                assert!(
                    h.get_by_role_and_label(Role::MultilineTextInput, label)
                        .is_focused()
                );
                h.event(Event::Paste("# target\n".into()));
                h.run();
                assert_eq!(
                    h.get_by_role_and_label(Role::MultilineTextInput, label)
                        .accesskit_node()
                        .data()
                        .value(),
                    Some(
                        "let headroom = p_out - 600000\n# target\nif headroom < 0 => error see module 4, line 1\nelse => 15"
                    )
                );
            };
            assert_source_target(&mut h);
            h.get_by_label("Cancel source edit").click();
            h.run();
            h.get_by_label("Back to flowsheet").click();
            h.run();
            h.get_by_label_contains("Messages, ").click();
            h.run();
            h.get_by_label_contains("Solve failed: ").click();
            h.run();
            assert_source_target(&mut h);
        }
    }
}

#[test]
fn module_builder_parameter_units_preserve_si_inputs() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_project::DisplayUnitSet;

    let mut app = FlowsheetApp::with_demonstration();
    let ed = app.editor_mut();
    ed.units = DisplayUnitSet::Si;
    let unit = ed.add_unit_at(UnitKind::UserUnit, egui::pos2(230.0, 170.0));
    ed.selection = Some(Selection::Unit(unit));
    let mut h = harness(app, egui::Theme::Light);
    for label in [
        "Open model builder",
        "Load starter heater",
        "Back to flowsheet",
    ] {
        h.get_by_label(label).click();
        h.run();
    }
    let project = h.state().editor().to_project().unwrap();
    let original = project.flowsheet.unit(unit).unwrap().spec.clone();
    let temperature = "Heat-transfer law · T_utility";
    let pressure_drop = "Outlet properties · dp";
    let displayed = |h: &Harness<FlowsheetApp>, label: &str| {
        h.get_by_role_and_label(Role::SpinButton, label)
            .accesskit_node()
            .data()
            .numeric_value()
            .unwrap()
    };
    assert_eq!(displayed(&h, temperature), 450.0);
    open_units_preferences(&mut h);
    choose_preference(&mut h, "Decimal separator", "Comma (,)");
    choose_preference(&mut h, "Quantity", "Temperature");
    choose_preference(&mut h, "Display unit", "°C");
    choose_preference(&mut h, "Quantity", "Pressure");
    choose_preference(&mut h, "Display unit", "bar(g)");
    choose_preference(&mut h, "Quantity", "Pressure drop");
    choose_preference(&mut h, "Display unit", "kPa");
    h.get_by_label("Close").click();
    h.run();
    assert!((displayed(&h, temperature) - 176.85).abs() < 1e-10);
    assert_eq!(displayed(&h, pressure_drop), 0.0);
    assert_eq!(h.state().editor().fs.unit(unit).unwrap().spec, original);

    let enter = |h: &mut Harness<FlowsheetApp>, label: &str, text: &str| {
        h.get_by_role_and_label(Role::SpinButton, label)
            .scroll_to_me();
        h.run();
        let field = h
            .get_by_role_and_label(Role::SpinButton, label)
            .rect()
            .center();
        click_at(h, field);
        key_with_modifiers(h, Key::A, Modifiers::COMMAND);
        h.event(Event::Text(text.into()));
        h.run();
        key(h, Key::Enter);
    };
    enter(&mut h, temperature, "177,85 °C");
    enter(&mut h, pressure_drop, "0,25 bar");
    assert_eq!(displayed(&h, pressure_drop), 25.0);
    let UnitSpec::SimpleLogical(flowsheet_core::units::SimpleLogicalSpec::UserUnit(
        flowsheet_core::units::simple_logical::UserUnitSpec::ModuleAssembly(assembly),
    )) = &h.state().editor().fs.unit(unit).unwrap().spec
    else {
        panic!("expected module assembly");
    };
    assert!((assembly.modules[1].parameter("T_utility").unwrap() - 451.0).abs() < 1e-10);
    assert_eq!(
        assembly
            .modules
            .iter()
            .find_map(|module| module.parameter("dp")),
        Some(25_000.0)
    );

    open_command_search(&mut h);
    search_for(&mut h, "open model builder");
    key(&mut h, Key::Enter);
    h.get_by_label("Select Heat-transfer law").click();
    h.run();
    assert!((displayed(&h, "T_utility") - 177.85).abs() < 1e-10);
    h.get_by_label("Fork heat-transfer law").click();
    h.run();
    h.get_by_label("Use SI units and decimal points (1.5). p_out is absolute pressure in Pa.");
}

#[test]
fn exposed_parameter_can_reset_and_focus_its_module_field() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_core::units::SimpleLogicalSpec;
    use flowsheet_core::units::simple_logical::{ModuleAssemblySpec, UserUnitSpec};
    use flowsheet_project::DisplayUnitSet;

    let mut app = FlowsheetApp::with_demonstration();
    let ed = app.editor_mut();
    ed.units = DisplayUnitSet::Si;
    let unit = ed.add_unit_at(UnitKind::UserUnit, egui::pos2(230.0, 170.0));
    let spec = |assembly| {
        UnitSpec::SimpleLogical(SimpleLogicalSpec::UserUnit(UserUnitSpec::ModuleAssembly(
            assembly,
        )))
    };
    ed.fs.set_spec(unit, spec(ModuleAssemblySpec::default()));
    ed.selection = Some(Selection::Unit(unit));
    let mut h = harness(app, egui::Theme::Light);
    h.get_by_label(
        "Open the model builder, select a module and enable Expose beside the parameter.",
    );

    let mut assembly = ModuleAssemblySpec::heater_starter();
    assembly.modules[1]
        .parameter_overrides
        .insert("UA".into(), 240.0);
    let original = spec(assembly);
    h.state_mut()
        .editor_mut()
        .fs
        .set_spec(unit, original.clone());
    h.run();
    h.get_by_label("Overall heat-transfer conductance.");
    h.get_by_label("Default 100.000 W/K · Overridden");
    let reset = "Reset Heat-transfer law · UA to default";
    h.get_by_label(reset).focus();
    h.run();
    key(&mut h, Key::Enter);
    assert!(h.get_by_label(reset).accesskit_node().is_disabled());
    h.get_by_label("Default 100.000 W/K · In use");
    key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
    assert_eq!(h.state().editor().fs.unit(unit).unwrap().spec, original);

    let locate = h.get_by_label("Go to Heat-transfer law · UA");
    locate.focus();
    h.run();
    key(&mut h, Key::Enter);
    h.run();
    assert!(h.get_by_role_and_label(Role::SpinButton, "UA").is_focused());
}

#[test]
fn module_source_keeps_multibyte_drafts_and_selects_invalid_expressions() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let mut app = FlowsheetApp::with_demonstration();
    let ed = app.editor_mut();
    let unit = ed.add_unit_at(UnitKind::UserUnit, egui::pos2(230.0, 170.0));
    ed.selection = Some(Selection::Unit(unit));
    let mut h = harness(app, egui::Theme::Light);
    for label in [
        "Open model builder",
        "Load starter heater",
        "Select Heat-transfer law",
        "Fork heat-transfer law",
    ] {
        h.get_by_label(label).click();
        h.run();
    }

    let editor = "Module implementation source";
    let paste_source = |h: &mut Harness<FlowsheetApp>, text: &str| {
        h.get_by_role_and_label(Role::MultilineTextInput, editor)
            .focus();
        h.run();
        key_with_modifiers(h, Key::A, Modifiers::COMMAND);
        h.event(Event::Paste(text.into()));
        h.run();
    };
    let text = format!("# {}\nQ = 0", "é".repeat(4_096));
    paste_source(&mut h, &text);
    h.get_by_label(&format!(
        "Program size {} / 8192 UTF-8 bytes · up to 48 statements",
        text.len()
    ));
    assert_eq!(
        h.get_by_role_and_label(Role::MultilineTextInput, editor)
            .accesskit_node()
            .data()
            .value(),
        Some(text.as_str())
    );
    assert!(
        h.get_by_label("Save to module library")
            .accesskit_node()
            .is_disabled()
    );

    let long = format!("{}1", "1 + ".repeat(128));
    paste_source(&mut h, &format!("# é\nQ = {long}"));
    let error = "Go to source line 2: definition 1 (Authored heater law): Line 2: Formula exceeds 512 bytes";
    h.get_by_label(error);
    key_with_modifiers(&mut h, Key::Enter, Modifiers::COMMAND);
    assert!(h.get_by_label(error).is_focused());
    key(&mut h, Key::Enter);
    assert!(
        h.get_by_role_and_label(Role::MultilineTextInput, editor)
            .is_focused()
    );
    h.event(Event::Text("0".into()));
    h.run();
    assert_eq!(
        h.get_by_role_and_label(Role::MultilineTextInput, editor)
            .accesskit_node()
            .data()
            .value(),
        Some("# é\nQ = 0")
    );
    key_with_modifiers(&mut h, Key::Enter, Modifiers::COMMAND);
    assert!(h.get_by_label("Save to module library").is_focused());
    let nested = format!("Q = {}0{}", "(".repeat(33), ")".repeat(33));
    paste_source(&mut h, &nested);
    h.get_by_label_contains("Formula nesting exceeds 32 levels");
}

#[test]
fn user_unit_worksheet_validates_formula_limits_at_the_cell() {
    use flowsheet_core::units::SimpleLogicalSpec;
    use flowsheet_core::units::simple_logical::{CustomUnitSpec, SpreadsheetCell, UserUnitSpec};

    let mut app = FlowsheetApp::with_demonstration();
    let ed = app.editor_mut();
    let unit = ed.add_unit_at(UnitKind::UserUnit, egui::pos2(230.0, 170.0));
    let mut custom = CustomUnitSpec::default();
    custom.sheet.cells = [
        (
            "A1".parse().unwrap(),
            SpreadsheetCell::Formula(format!("={}1", "1+".repeat(256))),
        ),
        (
            "B1".parse().unwrap(),
            SpreadsheetCell::Formula(format!("={}1{}", "(".repeat(33), ")".repeat(33))),
        ),
    ]
    .into();
    ed.fs.set_spec(
        unit,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::UserUnit(UserUnitSpec::Custom(custom))),
    );
    ed.selection = Some(Selection::Unit(unit));
    let h = harness(app, egui::Theme::Light);
    h.get_by_label("Cell A1 · Formula exceeds 512 bytes");
    h.get_by_label("Cell B1 · Formula nesting exceeds 32 levels");
    assert!(!h.state().editor().is_solving());
}

#[test]
fn desktop_module_builder_solves_replaces_and_reuses_a_heater() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_core::units::SimpleLogicalSpec;
    use flowsheet_core::units::simple_logical::UserUnitSpec;
    use flowsheet_core::units::simple_logical::module_assembly::ModuleKind;
    use flowsheet_project::{CubicVariantChoice, Currency, PackageSelection, Project};

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["methane".into()],
        "Module builder UI test",
    ));
    let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(30.0, 160.0));
    let unit = ed.add_unit_at(UnitKind::UserUnit, egui::pos2(210.0, 160.0));
    let product = ed.add_unit_at(UnitKind::Product, egui::pos2(390.0, 160.0));
    ed.fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(300.0),
            pressure_pa: Some(500_000.0),
            molar_flow_mol_s: Some(2.0),
        },
    );
    ed.feeds.insert(feed, vec![1.0]);
    ed.fs
        .connect(PortRef::new(feed, 0), PortRef::new(unit, 0))
        .unwrap();
    let outlet = ed
        .fs
        .connect(PortRef::new(unit, 1), PortRef::new(product, 0))
        .unwrap();
    ed.selection = Some(Selection::Unit(unit));
    let path = std::env::temp_dir().join(format!(
        "thermo-desktop-module-builder-{}.flowsheet.json",
        std::process::id()
    ));
    ed.save_to(&path).unwrap();
    let mut h = harness(app, egui::Theme::Dark);
    for label in [
        "Open model builder",
        "Load starter heater",
        "Back to flowsheet",
    ] {
        h.get_by_label(label).click();
        h.run();
    }

    let input = h.get_by_label("Heat-transfer law · UA").rect().center();
    click_at(&mut h, input);
    key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
    h.event(Event::Text("125 W/K".into()));
    h.run();
    key(&mut h, Key::Enter);
    h.get_by_label("Solve (F5)").click();
    h.step();
    finish_solve(&mut h);
    let starter = h.state().editor().to_project().unwrap();
    let UnitSpec::SimpleLogical(SimpleLogicalSpec::UserUnit(UserUnitSpec::ModuleAssembly(graph))) =
        &starter.flowsheet.unit(unit).unwrap().spec
    else {
        panic!("builder starts a module assembly");
    };
    assert_eq!(graph.modules[1].parameter("UA"), Some(125.0));
    let initial_links = graph.links.clone();
    let initial_layout = starter.module_layout[&unit].clone();
    let results = starter.results.unwrap();
    let initial_values = results.units[&unit].equation_values.as_ref().unwrap();
    let expected_temperature = initial_values["T_out"];
    let expected_duty = initial_values["Q"];
    assert!((300.0..450.0).contains(&expected_temperature));
    assert!(expected_duty > 1_000.0);
    assert!(initial_values["energy_residual_w"].abs() < 1e-4);

    h.get_by_label("Open model builder").click();
    h.run();
    let law = h.get_by_label("Select Heat-transfer law").rect().center();
    drag(&mut h, law, law + vec2(30.0, 35.0));
    let moved = h.state().editor().to_project().unwrap();
    assert_ne!(moved.module_layout[&unit], initial_layout);
    assert_eq!(
        moved.results.as_ref().unwrap().units[&unit]
            .equation_values
            .as_ref()
            .unwrap()["Q"],
        expected_duty
    );
    {
        let ed = h.state_mut().editor_mut();
        let fps = ed.fingerprints();
        assert_eq!(
            ed.results.as_ref().unwrap().unit_currency(unit, &fps),
            Currency::Current
        );
    }
    key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
    assert_eq!(
        h.state().editor().to_project().unwrap().module_layout[&unit],
        initial_layout
    );

    for label in ["Select Heat-transfer law", "Fork heat-transfer law"] {
        h.get_by_label(label).click();
        h.run();
    }
    let replace_source = |h: &mut Harness<FlowsheetApp>, text: &str| {
        h.get_by_role_and_label(Role::MultilineTextInput, "Module implementation source")
            .click();
        h.run();
        key_with_modifiers(h, Key::A, Modifiers::COMMAND);
        h.event(Event::Paste(text.into()));
        h.run();
    };
    replace_source(&mut h, "# Intentional validation error\nQ = unknown_value");
    h.get_by_label("Go to source line 2: definition 1 (Authored heater law): Line 2: unknown or forward reference 'unknown_value'")
        .click();
    h.run();
    replace_source(
        &mut h,
        "# Equivalent mean-temperature law\nQ = (T_utility - (T_in + T_out) / 2) * UA",
    );
    h.get_by_label("Save and replace module").click();
    h.run();
    let graph = h.state().editor().to_project().unwrap();
    let UnitSpec::SimpleLogical(SimpleLogicalSpec::UserUnit(UserUnitSpec::ModuleAssembly(graph))) =
        &graph.flowsheet.unit(unit).unwrap().spec
    else {
        panic!("replacement retains module assembly");
    };
    assert_eq!(graph.links, initial_links);
    assert!(matches!(graph.modules[1].kind, ModuleKind::Authored { .. }));
    h.get_by_label("Inputs changed since the last solve");
    let duty = h
        .get_all_by_role(Role::Label)
        .find(|node| {
            node.accesskit_node().data().value().is_some_and(|text| {
                text.starts_with("Q = ") && (text.ends_with(" W") || text.ends_with(" kW"))
            })
        })
        .expect("numeric duty result");
    assert_eq!(duty.accesskit_node().data().description(), Some("Stale"));
    h.get_by_label("Solve (F5)").click();
    h.step();
    finish_solve(&mut h);
    let results = h.state().editor().results.as_ref().unwrap();
    let values = results.units[&unit].equation_values.as_ref().unwrap();
    assert!((values["Q"] - expected_duty).abs() < 1e-6);
    assert!(
        (results.streams[&outlet]
            .state
            .as_ref()
            .unwrap()
            .temperature_k
            - expected_temperature)
            .abs()
            < 1e-8
    );

    for label in [
        "Edit module source",
        "Piecewise routine",
        "Save to module library",
    ] {
        h.get_by_label(label).click();
        h.run();
    }
    h.get_by_label("Solve (F5)").click();
    h.step();
    finish_solve(&mut h);
    let results = h.state().editor().results.as_ref().unwrap();
    let values = results.units[&unit].equation_values.as_ref().unwrap();
    assert!((values["Q"] - expected_duty).abs() < 1e-6);
    assert!(values["module_2.driving_force"] > 0.0);
    key_with_modifiers(&mut h, Key::S, Modifiers::COMMAND);
    let stored = Project::load(&path).unwrap();
    assert_eq!(stored.module_layout[&unit], initial_layout);
    assert!(
        (stored.results.unwrap().units[&unit]
            .equation_values
            .as_ref()
            .unwrap()["Q"]
            - expected_duty)
            .abs()
            < 1e-6
    );

    h.get_by_label("Edit module source").click();
    h.run();
    let invalid_source = "else => unknown_value";
    replace_source(&mut h, invalid_source);
    key_with_modifiers(&mut h, Key::S, Modifiers::COMMAND);
    feedback_text(&h, "Project saved to");
    feedback_text(&h, "choose Save to module library to save the source draft");
    h.get(
        By::new()
            .role(Role::Status)
            .label_contains("Project saved to"),
    );
    for (role, label) in [
        (Role::Tab, "Properties"),
        (Role::Button, "Back to flowsheet"),
    ] {
        h.get_by_role_and_label(role, label).click();
        h.run();
        h.get_by_role_and_label(Role::Tab, "Model builder").click();
        h.run();
        assert_eq!(
            h.get_by_role_and_label(Role::MultilineTextInput, "Module implementation source")
                .accesskit_node()
                .data()
                .value(),
            Some(invalid_source)
        );
    }
    key(&mut h, Key::F11);
    h.get_by_role_and_label(Role::Tab, "Flowsheet");
    h.get_by_role_and_label(Role::Tab, "Model builder").click();
    h.run();
    feedback_text(&h, "choose Save to module library to save the source draft");
    key_with_modifiers(&mut h, Key::O, Modifiers::COMMAND);
    h.get_by_role_and_label(Role::Dialog, "Unsaved module source");
    h.get_by_label("Keep editing").click();
    h.run();
    assert_eq!(
        h.get_by_role_and_label(Role::MultilineTextInput, "Module implementation source")
            .accesskit_node()
            .data()
            .value(),
        Some(invalid_source)
    );
    h.get_by_label("Cancel source edit").click();
    h.run();
    assert!(h.get_by_label("Edit module source").is_focused());

    h.get_by_label("Edit module source").click();
    h.run();
    replace_source(&mut h, "else => error Heater law outside calibrated range");
    h.get_by_label("Save to module library").click();
    h.run();
    h.get_by_label("Solve (F5)").click();
    h.step();
    finish_solve(&mut h);
    let failure = &h.state().editor().failure.as_ref().unwrap().message;
    assert!(failure.contains("Heater law outside calibrated range"));
    assert!(h.query_by_label("Solved values").is_none());
    h.get_by_label(&format!("Locate module 2: {failure}"))
        .click();
    h.run();
    h.get_by_role_and_label(Role::MultilineTextInput, "Module implementation source");

    replace_source(&mut h, invalid_source);
    key_with_modifiers(&mut h, Key::N, Modifiers::COMMAND);
    for label in ["methane", "Choose property package", "PR-BM", "Create"] {
        h.get_by_label(label).click();
        h.run();
    }
    h.get_by_role_and_label(Role::Dialog, "Unsaved module source");
    h.get_by_label("Discard source draft and continue").click();
    h.run();
    assert!(h.state().editor().fs.unit(unit).is_some());
    h.get_by_role_and_label(Role::Dialog, "Unsaved changes")
        .get_by_label("Discard")
        .click();
    h.run();
    assert!(
        h.query_by_role_and_label(Role::Tab, "Model builder")
            .is_none()
    );
    assert!(h.state().editor().fs.unit(unit).is_none());

    let mut app = FlowsheetApp::with_file(path.clone());
    let other = app
        .editor_mut()
        .add_unit_at(UnitKind::UserUnit, egui::pos2(210.0, 310.0));
    app.editor_mut().selection = Some(Selection::Unit(other));
    let mut h = harness(app, egui::Theme::Light);
    h.get_by_label("Open model builder").click();
    h.run();
    h.get_by_role_and_label(Role::TextInput, "Search modules")
        .click();
    h.event(Event::Text("authored".into()));
    h.run();
    assert!(h.query_by_label("Place Heat-transfer law").is_none());
    let authored = h.get_by_label("Place Authored heater law").rect().center();
    let destination = h.ctx.content_rect().center();
    drag(&mut h, authored, destination);
    let saved = h.state().editor().to_project().unwrap();
    let UnitSpec::SimpleLogical(SimpleLogicalSpec::UserUnit(UserUnitSpec::ModuleAssembly(graph))) =
        &saved.flowsheet.unit(other).unwrap().spec
    else {
        panic!("second User unit contains an assembly");
    };
    assert_eq!(graph.modules.len(), 1);
    assert!(matches!(graph.modules[0].kind, ModuleKind::Authored { .. }));
    assert_eq!(graph.definitions.len(), 1);
    assert!(
        graph.definitions[0]
            .implementation
            .source()
            .contains("driving_force")
    );
    h.get_by_label("Back to flowsheet").click();
    h.run();
    h.get_by_role_and_label(Role::Tab, "Properties").click();
    h.run();
    for label in [
        "Edit components",
        "ethane",
        "Review changes",
        "Apply changes",
    ] {
        h.get_by_label(label).click();
        h.run();
    }
    assert_eq!(
        h.state().editor().package.as_ref().unwrap().components,
        ["methane", "ethane"]
    );
    h.get_by_role_and_label(Role::Tab, "Flowsheet").click();
    h.run();
    h.state_mut().editor_mut().selection = Some(Selection::Unit(unit));
    h.run();
    h.get_by_label("Open model builder").click();
    h.run();
    assert!(
        h.state()
            .editor()
            .results
            .as_ref()
            .unwrap()
            .units
            .contains_key(&unit)
    );
    h.get_by_label("-- Stale (recalculate)");
    assert!(h.query_by_label("Solved values").is_none());
    std::fs::remove_file(path).unwrap();
}

#[test]
fn module_delete_uses_graph_focus_and_undo_restores_the_whole_module() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_core::units::SimpleLogicalSpec;
    use flowsheet_core::units::simple_logical::UserUnitSpec;
    use flowsheet_project::{CubicVariantChoice, PackageSelection, Project};

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["methane".into()],
        "Builder keyboard test",
    ));
    let unit = ed.add_unit_at(UnitKind::UserUnit, egui::pos2(210.0, 160.0));
    let mut h = harness(app, egui::Theme::Light);
    for label in [
        "Open model builder",
        "Load starter heater",
        "Select Heat-transfer law",
    ] {
        h.get_by_label(label).click();
        h.run();
    }
    let before = h.state().editor().to_project().unwrap();
    let graph = |project: &Project| {
        let UnitSpec::SimpleLogical(SimpleLogicalSpec::UserUnit(UserUnitSpec::ModuleAssembly(
            graph,
        ))) = &project.flowsheet.unit(unit).unwrap().spec
        else {
            panic!("expected module graph");
        };
        graph.clone()
    };
    assert!(
        graph(&before)
            .exposed_parameters
            .iter()
            .any(|parameter| parameter.module == 2)
    );
    for label in ["Zoom in", "Search modules"] {
        h.get_all_by_label(label)
            .find(|control| !control.accesskit_node().is_disabled())
            .unwrap()
            .focus();
        h.run();
        key(&mut h, Key::Delete);
        assert!(h.query_by_role(Role::Dialog).is_none());
    }
    h.get_by_role_and_label(Role::MenuItem, "File").click();
    h.run();
    key(&mut h, Key::Delete);
    assert!(h.query_by_role(Role::Dialog).is_none());
    key(&mut h, Key::Escape);

    h.get_by_label("Select Process inlet").click();
    h.run();
    h.get_by_label("Select Heat-transfer law").focus();
    h.run();
    key_with_modifiers(&mut h, Key::Delete, Modifiers::SHIFT);
    assert!(h.query_by_role(Role::Dialog).is_none());
    assert_eq!(
        graph(&h.state().editor().to_project().unwrap()),
        graph(&before)
    );

    key(&mut h, Key::Delete);
    let dialog = h.get_by_role_and_label(Role::Dialog, "Delete module");
    dialog.get_by_label_contains("wires connected to the module");
    dialog.get_by_label("Delete").click();
    h.run();
    assert!(
        h.get_by_role_and_label(Role::Pane, "Module graph")
            .is_focused()
    );
    let removed = h.state().editor().to_project().unwrap();
    assert!(!graph(&removed).modules.iter().any(|module| module.id == 2));
    assert!(
        graph(&removed)
            .links
            .iter()
            .all(|link| link.from.module != 2 && link.to.module != 2)
    );
    assert!(
        graph(&removed)
            .exposed_parameters
            .iter()
            .all(|parameter| parameter.module != 2)
    );
    assert!(!removed.module_layout[&unit].contains_key(&2));
    key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
    let restored = h.state().editor().to_project().unwrap();
    assert_eq!(graph(&restored), graph(&before));
    assert_eq!(restored.module_layout, before.module_layout);
}

#[test]
fn module_graph_tab_reveals_offscreen_modules_and_held_nudges_undo_together() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_core::units::SimpleLogicalSpec;
    use flowsheet_core::units::simple_logical::{ModuleAssemblySpec, UserUnitSpec};
    use flowsheet_project::{CubicVariantChoice, PackageSelection};

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["methane".into()],
        "Graph keyboard travel",
    ));
    let unit = ed.add_unit_at(UnitKind::UserUnit, egui::pos2(210.0, 160.0));
    let graph = ModuleAssemblySpec::heater_starter();
    ed.fs.set_spec(
        unit,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::UserUnit(UserUnitSpec::ModuleAssembly(
            graph,
        ))),
    );
    let mut project = ed.to_project().unwrap();
    let original = [4200.0, 300.0];
    project
        .module_layout
        .insert(unit, [(1, [12.0, 30.0]), (4, original)].into());
    ed.load_project(project);
    ed.selection = Some(Selection::Unit(unit));
    let mut h = harness_at_size(app, egui::Theme::Light, vec2(850.0, 650.0));
    open_menu_path(&mut h, &["View", "Theme"]);
    h.get_by_role_and_label(Role::MenuItemRadio, "High Contrast")
        .click();
    h.run();
    h.get_by_label("Open model builder").click();
    h.run();
    open_command_search(&mut h);
    search_for(&mut h, "zoom to 100");
    key(&mut h, Key::Enter);
    h.get_by_role_and_label(Role::Pane, "Module graph").focus();
    h.run();
    key(&mut h, Key::Tab);
    let outlet = h.get_by_label("Select Process inlet");
    assert!(outlet.is_focused());
    assert_eq!(outlet.accesskit_node().is_selected(), Some(true));
    assert!(h.query_by_label("Select Outlet properties").is_none());
    key(&mut h, Key::Tab);
    let properties = h.get_by_label("Select Outlet properties");
    assert!(properties.is_focused());
    assert_eq!(properties.accesskit_node().is_selected(), Some(true));
    h.get_by_role_and_label(Role::Status, "Selected Outlet properties");

    for (pressed, repeat) in [(true, false), (true, true), (true, true), (false, false)] {
        h.event(Event::Key {
            key: Key::ArrowRight,
            physical_key: None,
            pressed,
            repeat,
            modifiers: Modifiers::NONE,
        });
        h.step();
    }
    let position = |h: &Harness<FlowsheetApp>| {
        h.state().editor().to_project().unwrap().module_layout[&unit][&4]
    };
    assert_eq!(position(&h), [original[0] + 24.0, original[1]]);
    key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
    assert_eq!(position(&h), original);

    key_with_modifiers(&mut h, Key::Tab, Modifiers::SHIFT);
    assert!(h.get_by_label("Select Process inlet").is_focused());
    h.get_by_label("Output Process inlet · T_in (K)").click();
    h.run();
    h.get_by_role_and_label(Role::Pane, "Module graph").focus();
    h.run();
    key(&mut h, Key::Tab);
    key(&mut h, Key::Tab);
    key(&mut h, Key::Enter);
    let inlet = h.get_by_label("Input Heat-transfer law · T_in (K)");
    assert!(inlet.is_focused());
    assert!(
        inlet
            .accesskit_node()
            .data()
            .description()
            .unwrap()
            .starts_with("Incompatible")
    );
}

#[test]
fn module_port_list_at_minimum_size_and_double_scale() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    for theme in [
        "LightClassic",
        "DarkClassic",
        "Blueprint",
        "DraftingPaper",
        "HighContrast",
    ] {
        let storage = LayoutStorage(BTreeMap::from([
            ("desktop_theme_v1".into(), theme.into()),
            (
                "desktop_appearance_v1".into(),
                "(scale:200,density:Comfortable,smallest_text:12)".into(),
            ),
        ]));
        let mut app =
            FlowsheetApp::with_demonstration().with_saved_workspace_layout(Some(&storage));
        let unit = app
            .editor_mut()
            .add_unit_at(UnitKind::UserUnit, egui::pos2(200.0, 200.0));
        app.editor_mut().selection = Some(Selection::Unit(unit));
        // The harness size is in egui points. At 200%, this is an 800 × 500 render.
        let mut h = harness_at_size(app, egui::Theme::Light, vec2(400.0, 250.0));
        assert_eq!(h.ctx.zoom_factor(), 2.0);
        open_command_search(&mut h);
        search_for(&mut h, "open model builder");
        key(&mut h, Key::Enter);
        h.run();
        h.get_by_label("Place a module or load the starter heater");
        let tabs = h.get_by_role_and_label(Role::TabList, "Workspace");
        let model_builder = tabs.get_by_role_and_label(Role::Tab, "Model builder");
        assert_eq!(model_builder.accesskit_node().is_selected(), Some(true));
        assert!(h.ctx.content_rect().contains_rect(model_builder.rect()));
        h.get_by_role_and_label(Role::TabPanel, "Model builder");
        h.get_by_label("Load starter heater").click();
        h.run();
        h.get_by_label("Module ports").click();
        h.run();
        if theme == "HighContrast" {
            h.event(Event::PointerGone);
            h.run();
            check_snapshot(&mut h, "model_builder_ports_high_contrast");
        }
        let dialog = h.get_by_role_and_label(Role::Dialog, "Module ports");
        dialog.get_by_label("Output Heat-transfer law · Q (W)");
        dialog.get_by_label("Input Heat-transfer law · p_out (Pa)");
        let disconnect = "Disconnect Heat-transfer law · Q (W) to Material/energy balance · Q (W)";
        dialog.get_by_label(disconnect).focus();
        h.run();
        let dialog = h.get_by_role_and_label(Role::Dialog, "Module ports");
        let control = dialog.get_by_label(disconnect);
        assert!(control.is_focused(), "{theme}");
        assert!(control.rect().height() >= 28.0, "{theme}");
        key(&mut h, Key::Enter);

        h.get_by_label("Module ports").click();
        h.run();
        let output = "Output Process inlet · T_in (K)";
        h.get_by_role_and_label(Role::Dialog, "Module ports")
            .get_by_label(output)
            .focus();
        h.run();
        key(&mut h, Key::Enter);
        for (input, reason) in [
            (
                "Input Heat-transfer law · T_in (K)",
                "Module 2 port T_in: input already has a source",
            ),
            (
                "Input Material/energy balance · Q (W)",
                "Module 3 port Q: source module 1 port T_in carries Temperature, expected Power",
            ),
        ] {
            h.get_by_role_and_label(Role::Dialog, "Module ports")
                .get_by_label(input)
                .focus();
            h.run();
            key(&mut h, Key::Enter);
            let dialog = h.get_by_role_and_label(Role::Dialog, "Module ports");
            let status = dialog.get_by_role_and_label(Role::Status, reason);
            assert_eq!(
                status.accesskit_node().data().live(),
                Some(egui::accesskit::Live::Polite)
            );
            let selected_input = dialog.get_by_label(input);
            assert!(selected_input.is_focused(), "{theme}");
            assert_eq!(selected_input.accesskit_node().is_selected(), Some(true));
            assert_eq!(
                dialog.get_by_label(output).accesskit_node().is_selected(),
                Some(true)
            );
            assert!(
                dialog
                    .get_by_label("Connect ports")
                    .accesskit_node()
                    .data()
                    .is_disabled()
            );
        }
        for label in ["Output Heat-transfer law · Q (W)", "Connect ports"] {
            h.get_by_role_and_label(Role::Dialog, "Module ports")
                .get_by_label(label)
                .focus();
            h.run();
            key(&mut h, Key::Enter);
            if label != "Connect ports" {
                let port = h
                    .get_by_role_and_label(Role::Dialog, "Module ports")
                    .get_by_label(label);
                assert_eq!(port.accesskit_node().is_selected(), Some(true));
            }
        }
        assert!(
            h.query_by_role_and_label(Role::Dialog, "Module ports")
                .is_none()
        );
        h.get_by_label("Module ports").click();
        h.run();
        h.get_by_role_and_label(Role::Dialog, "Module ports")
            .get_by_label(disconnect);
        key(&mut h, Key::Escape);
        key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
        h.get_by_label("Module ports").click();
        h.run();
        assert!(
            h.get_by_role_and_label(Role::Dialog, "Module ports")
                .query_by_label(disconnect)
                .is_none()
        );
    }
}

#[test]
fn desktop_module_builder_connects_by_keyboard_in_a_compact_window() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_core::units::SimpleLogicalSpec;
    use flowsheet_core::units::simple_logical::UserUnitSpec;
    use flowsheet_core::units::simple_logical::module_assembly::ModulePort;
    use flowsheet_project::{CubicVariantChoice, PackageSelection, Project};

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["methane".into()],
        "Compact builder UI test",
    ));
    let unit = ed.add_unit_at(UnitKind::UserUnit, egui::pos2(210.0, 160.0));
    let mut h = harness_at_size(app, egui::Theme::Light, vec2(900.0, 650.0));
    open_menu_path(&mut h, &["View", "Theme"]);
    h.get_by_role_and_label(Role::MenuItemRadio, "High Contrast")
        .click();
    h.run();
    open_menu_path(&mut h, &["View", "Interface scale"]);
    h.get_by_role_and_label(Role::MenuItemRadio, "125 %")
        .click();
    h.run();
    assert_eq!(h.ctx.zoom_factor(), 1.25);
    h.state_mut().editor_mut().selection = Some(Selection::Unit(unit));
    h.run();
    let activate = |h: &mut Harness<FlowsheetApp>, label: &str| {
        let control = h.get_by_label(label);
        assert!(
            h.ctx.content_rect().contains_rect(control.rect()),
            "{label}"
        );
        control.focus();
        key(h, Key::Enter);
    };
    for label in [
        "Open model builder",
        "Module palette",
        "Place Process inlet",
        "Module palette",
        "Place Outlet properties",
        "Output Process inlet · T_in (K)",
        "Input Outlet properties · feed (material)",
    ] {
        activate(&mut h, label);
    }
    let rejected = "Locate module 2: Module 2 port feed: source module 1 port T_in carries Temperature, expected Material";
    activate(&mut h, rejected);
    assert!(
        h.get_by_label("Input Outlet properties · feed (material)")
            .is_focused()
    );
    activate(&mut h, "Output Process inlet · feed (material)");
    assert_eq!(
        h.get_by_label("Input Outlet properties · feed (material)")
            .accesskit_node()
            .data()
            .description(),
        Some("Compatible with the selected output")
    );
    activate(&mut h, "Input Outlet properties · feed (material)");

    let links = |project: Project| {
        let UnitSpec::SimpleLogical(SimpleLogicalSpec::UserUnit(UserUnitSpec::ModuleAssembly(
            graph,
        ))) = &project.flowsheet.unit(unit).unwrap().spec
        else {
            panic!("expected module assembly");
        };
        graph.links.clone()
    };
    let connected = links(h.state().editor().to_project().unwrap());
    assert_eq!(connected.len(), 1);
    assert_eq!(connected[0].from.port, ModulePort::Feed);
    assert_eq!(connected[0].to.port, ModulePort::Feed);
    key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
    assert!(links(h.state().editor().to_project().unwrap()).is_empty());

    let inlet = "Input Outlet properties · feed (material)";
    let outlet = "Output Process inlet · feed (material)";
    let wrong = "Output Process inlet · T_in (K)";
    activate(&mut h, inlet);
    assert_eq!(
        h.get_by_label(outlet).accesskit_node().data().description(),
        Some("Compatible with the selected input")
    );
    activate(&mut h, wrong);
    h.get_by_label(rejected);
    assert!(links(h.state().editor().to_project().unwrap()).is_empty());
    key(&mut h, Key::Escape);
    assert!(h.query_by_label(rejected).is_none());
    assert_eq!(
        h.get_by_label(outlet).accesskit_node().data().description(),
        Some("Process inlet · feed (material)")
    );
    activate(&mut h, inlet);
    activate(&mut h, outlet);
    assert_eq!(links(h.state().editor().to_project().unwrap()), connected);
    key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
    assert!(links(h.state().editor().to_project().unwrap()).is_empty());

    for (first, second) in [(inlet, outlet), (outlet, inlet)] {
        h.get_by_label(first).click();
        h.run();
        h.get_by_label(second).click();
        h.run();
        assert_eq!(links(h.state().editor().to_project().unwrap()), connected);
        key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
    }
    key_with_modifiers(&mut h, Key::Y, Modifiers::COMMAND);
    assert_eq!(links(h.state().editor().to_project().unwrap()), connected);
    for (first, second) in [(inlet, outlet), (outlet, inlet)] {
        activate(&mut h, first);
        activate(&mut h, second);
        h.get_by_label("Locate module 2: Module 2 port feed: input already has a source");
        assert_eq!(links(h.state().editor().to_project().unwrap()), connected);
        key(&mut h, Key::Escape);
    }
}

#[test]
fn custom_unit_output_mappings_follow_cell_changes_and_undo() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_core::units::SimpleLogicalSpec;
    use flowsheet_core::units::simple_logical::{
        CustomThermal, CustomUnitSpec, MaterialCellProperty, SpreadsheetCell, SpreadsheetSpec,
        UserUnitSpec,
    };

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    let unit = ed.add_unit_at(UnitKind::UserUnit, egui::pos2(210.0, 160.0));
    let a1 = "A1".parse().unwrap();
    let b1 = "B1".parse().unwrap();
    let c1 = "C1".parse().unwrap();
    let spec =
        |custom| UnitSpec::SimpleLogical(SimpleLogicalSpec::UserUnit(UserUnitSpec::Custom(custom)));
    let original = CustomUnitSpec {
        sheet: SpreadsheetSpec {
            cells: [
                (a1, SpreadsheetCell::Number(500_000.0)),
                (
                    b1,
                    SpreadsheetCell::Material {
                        stream: None,
                        property: MaterialCellProperty::Temperature,
                    },
                ),
                (c1, SpreadsheetCell::Number(300.0)),
            ]
            .into(),
        },
        outlet_pressure: Some(a1),
        thermal: CustomThermal::OutletTemperature(Some(b1)),
    };
    ed.fs.set_spec(unit, spec(original.clone()));
    let mut h = harness(app, egui::Theme::Light);
    let activate = |h: &mut Harness<FlowsheetApp>, role, label: &str| {
        h.get_by_role_and_label(role, label).scroll_to_me();
        h.run();
        h.get_by_role_and_label(role, label).click();
        h.run();
    };
    let warning = |h: &Harness<FlowsheetApp>, field| {
        h.get_by_role_and_label(Role::ComboBox, field)
            .accesskit_node()
            .data()
            .description()
            .and_then(|description| description.split_once(". "))
            .map(|(_, warning)| warning.to_owned())
    };
    let pressure = "Outlet pressure (Pa absolute)";
    let temperature = "Outlet temperature (K)";
    let duty = "Duty (W)";

    activate(&mut h, Role::Button, "Remove A1");
    assert_eq!(warning(&h, pressure).as_deref(), Some("A1 is missing."));
    key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
    assert_eq!(
        h.state().editor().fs.unit(unit).unwrap().spec,
        spec(original.clone())
    );
    assert!(warning(&h, pressure).is_none());
    activate(&mut h, Role::Button, "Remove A1");
    activate(&mut h, Role::Link, "Add A1");
    assert!(h.get_by_role_and_label(Role::TextInput, "A1").is_focused());

    activate(&mut h, Role::ComboBox, "B1 material property");
    activate(&mut h, Role::Button, "Absolute pressure (Pa)");
    assert!(
        warning(&h, temperature)
            .unwrap()
            .contains("B1: expected Temperature (K), found Absolute pressure (Pa)")
    );
    activate(&mut h, Role::Link, "Go to B1");
    assert!(
        h.get_by_role_and_label(Role::ComboBox, "B1 material property")
            .is_focused()
    );
    key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
    assert!(warning(&h, temperature).is_none());

    activate(&mut h, Role::ComboBox, "Thermal specification");
    activate(&mut h, Role::Button, "Specified duty");
    activate(&mut h, Role::ComboBox, duty);
    activate(&mut h, Role::Button, "C1");
    activate(&mut h, Role::ComboBox, "C1 input type");
    activate(&mut h, Role::Button, "Inlet value");
    assert!(
        warning(&h, duty)
            .unwrap()
            .contains("C1: expected Duty (W), found Molar flow")
    );
    activate(&mut h, Role::ComboBox, duty);
    assert!(h.query_by_role_and_label(Role::Button, "C1").is_none());
    activate(&mut h, Role::Button, "A1");
    assert!(warning(&h, duty).is_none());
    key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
    assert!(warning(&h, duty).is_some());
    key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
    assert!(warning(&h, duty).is_none());
    let UnitSpec::SimpleLogical(SimpleLogicalSpec::UserUnit(UserUnitSpec::Custom(restored))) =
        &h.state().editor().fs.unit(unit).unwrap().spec
    else {
        panic!("expected Custom Unit");
    };
    assert_eq!(restored.thermal, CustomThermal::Duty(Some(c1)));
    assert_eq!(restored.sheet.cells[&c1], original.sheet.cells[&c1]);
}

#[test]
fn desktop_custom_unit_configures_connects_solves_and_reloads() {
    use egui::accesskit::Role;
    use flowsheet_core::units::SimpleLogicalSpec;
    use flowsheet_core::units::simple_logical::{
        CustomThermal, CustomUnitSpec, MaterialCellProperty, SpreadsheetCell, SpreadsheetSpec,
        UserUnitSpec,
    };
    use flowsheet_project::{CubicVariantChoice, Currency, PackageSelection};

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["methane".into(), "ethane".into()],
        "Custom Unit UI test",
    ));
    let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(30.0, 160.0));
    let unit = ed.add_unit_at(UnitKind::UserUnit, egui::pos2(210.0, 160.0));
    let product = ed.add_unit_at(UnitKind::Product, egui::pos2(390.0, 160.0));
    let energy = ed.add_unit_at(UnitKind::EnergySource, egui::pos2(210.0, 40.0));
    ed.fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(320.0),
            pressure_pa: Some(500_000.0),
            molar_flow_mol_s: Some(2.0),
        },
    );
    ed.feeds.insert(feed, vec![0.6, 0.4]);
    ed.selection = Some(Selection::Unit(unit));

    let mut h = harness(app, egui::Theme::Dark);
    for (role, label) in [
        (Role::ComboBox, "Operating mode"),
        (Role::Button, "Custom unit"),
        (Role::ComboBox, "Add cell"),
        (Role::Button, "A1"),
        (Role::ComboBox, "A1 input type"),
        (Role::Button, "Inlet value"),
        (Role::ComboBox, "A1 material property"),
        (Role::Button, "Temperature (K)"),
        (Role::ComboBox, "Add cell"),
        (Role::Button, "B1"),
        (Role::ComboBox, "Thermal specification"),
        (Role::Button, "Outlet temperature"),
        (Role::ComboBox, "Outlet temperature (K)"),
        (Role::Button, "B1"),
        (Role::TextInput, "B1"),
    ] {
        h.get_by_role_and_label(role, label).scroll_to_me();
        h.run();
        h.get_by_role_and_label(role, label).click();
        h.run();
    }
    h.event(Event::Text("=A1 + 30".into()));
    h.run();
    let a1 = "A1".parse().unwrap();
    let b1 = "B1".parse().unwrap();
    let expected = UnitSpec::SimpleLogical(SimpleLogicalSpec::UserUnit(UserUnitSpec::Custom(
        CustomUnitSpec {
            sheet: SpreadsheetSpec {
                cells: [
                    (
                        a1,
                        SpreadsheetCell::Material {
                            stream: None,
                            property: MaterialCellProperty::Temperature,
                        },
                    ),
                    (b1, SpreadsheetCell::Formula("=A1 + 30".into())),
                ]
                .into(),
            },
            thermal: CustomThermal::OutletTemperature(Some(b1)),
            ..CustomUnitSpec::default()
        },
    )));
    assert_eq!(h.state().editor().fs.unit(unit).unwrap().spec, expected);

    h.get_by_label("Fit view").click();
    h.run();
    let connections = [
        (PortRef::new(feed, 0), PortRef::new(unit, 0)),
        (PortRef::new(unit, 1), PortRef::new(product, 0)),
        (PortRef::new(energy, 0), PortRef::new(unit, 2)),
    ];
    let [inlet, outlet, duty] = connections.map(|(from, to)| {
        let (start, end) = (nozzle(&h, from), nozzle(&h, to));
        drag(&mut h, start, end);
        let ed = h.state().editor();
        let stream = ed.fs.stream_at(to).expect("canvas connection");
        assert_eq!((stream.from, stream.to), (from, to));
        stream.id
    });
    let check_result = |h: &mut Harness<FlowsheetApp>| {
        let ed = h.state_mut().editor_mut();
        let fingerprints = ed.fingerprints();
        let results = ed.results.as_ref().expect("Custom Unit solve results");
        assert_eq!(
            results.unit_currency(unit, &fingerprints),
            Currency::Current
        );
        let input = results.streams[&inlet].state.as_ref().unwrap();
        let output = &results.streams[&outlet];
        let state = output.state.as_ref().unwrap();
        assert_eq!(state.temperature_k, 350.0);
        assert_eq!(state.pressure_pa, input.pressure_pa);
        assert_eq!(state.mole_fractions, input.mole_fractions);
        assert_eq!(output.molar_flow_mol_s, 2.0);
        let q = results.units[&unit].duty_w;
        assert!(q > 0.0);
        assert!((q - 2.0 * (state.enthalpy_j_mol - input.enthalpy_j_mol)).abs() < 1e-6);
        assert_eq!(results.energy_streams[&duty].duty_w, q);
    };

    h.get_by_label("Solve (F5)").click();
    h.step();
    finish_solve(&mut h);
    check_result(&mut h);
    let path = std::env::temp_dir().join(format!(
        "thermo-custom-unit-ui-{}.flowsheet.json",
        std::process::id()
    ));
    let ed = h.state_mut().editor_mut();
    ed.save_to(&path).unwrap();
    let opened = ed.open_path(&path);
    std::fs::remove_file(&path).unwrap();
    opened.unwrap();
    assert_eq!(ed.fs.unit(unit).unwrap().spec, expected);
    for ((from, to), id) in connections.into_iter().zip([inlet, outlet, duty]) {
        let stream = ed.fs.stream(id).unwrap();
        assert_eq!((stream.from, stream.to), (from, to));
    }
    h.run();
    check_result(&mut h);
    h.state_mut().editor_mut().results = None;
    h.get_by_label("Solve (F5)").click();
    h.step();
    finish_solve(&mut h);
    check_result(&mut h);
}

#[test]
fn particle_feeds_can_be_entered_inspected_and_recalculated_after_reopening() {
    use egui::accesskit::Role;
    use flowsheet_project::{CubicVariantChoice, DisplayUnitSet, PackageSelection};

    for mixed in [false, true] {
        let mut app = FlowsheetApp::default();
        let ed = app.editor_mut();
        ed.new_project(PackageSelection::zero_interactions(
            CubicVariantChoice::PengRobinson,
            vec!["nitrogen".into(), "water".into()],
            "Particle feed UI test",
        ));
        ed.units = DisplayUnitSet::Si;
        let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(0.0, 0.0));
        if mixed {
            ed.fs.set_spec(
                feed,
                UnitSpec::Feed {
                    temperature_k: Some(330.0),
                    pressure_pa: Some(200_000.0),
                    molar_flow_mol_s: Some(5.0),
                },
            );
            ed.feeds.insert(feed, vec![1.0, 0.0]);
        }
        let product = ed.add_unit_at(UnitKind::Product, egui::pos2(300.0, 0.0));
        let stream = ed
            .fs
            .connect(PortRef::new(feed, 0), PortRef::new(product, 0))
            .unwrap();
        ed.selection = Some(Selection::Unit(feed));

        let mut h = harness(app, egui::Theme::Light);
        h.get_by_role_and_label(Role::RadioButton, "Particles")
            .click();
        h.run();
        let enter = |h: &mut Harness<FlowsheetApp>, label, value: &str| {
            h.get_by_role_and_label(Role::SpinButton, label)
                .scroll_to_me();
            h.run();
            let rect = h.get_by_role_and_label(Role::SpinButton, label).rect();
            click_at(h, rect.center());
            key_with_modifiers(h, Key::A, Modifiers::COMMAND);
            h.event(Event::Text(value.into()));
            key(h, Key::Enter);
        };
        if mixed {
            enter(
                &mut h,
                "Bulk dry mass flow for calcium_oxide, constituent 1 in population 1",
                "1.25",
            );
            h.get_by_label("Set mesh").scroll_to_me();
            h.run();
            h.get_by_label("Set mesh").click();
            h.run();
            let population = |h: &Harness<FlowsheetApp>| {
                let UnitSpec::ParticleFeed(feed) = &h.state().editor().fs.unit(feed).unwrap().spec
                else {
                    panic!("expected a particle feed");
                };
                feed.populations[0].clone()
            };
            let bulk = population(&h);
            assert!(bulk.mesh_edges_m.is_empty());
            enter(&mut h, "First bin lower bound", "100 um");
            enter(&mut h, "First bin upper bound", "0.2 mm");
            h.get_by_label("Confirm range").click_accesskit();
            h.run();
            let sized = population(&h);
            assert_eq!(sized.mesh_edges_m, vec![0.0001, 0.0002]);
            assert_eq!(sized.dry_constituents, bulk.dry_constituents);
            key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
            assert_eq!(population(&h), bulk);
            key_with_modifiers(&mut h, Key::Y, Modifiers::COMMAND);
            assert_eq!(population(&h), sized);
            h.get_by_label("Add size bin").scroll_to_me();
            h.run();
            h.get_by_label("Add size bin").click();
            h.run();
            enter(
                &mut h,
                "Bin 1 dry mass flow for calcium_oxide, constituent 1 in population 1",
                "0.25",
            );
            enter(
                &mut h,
                "Bin 2 dry mass flow for calcium_oxide, constituent 1 in population 1",
                "0.75",
            );
            h.get_by_label("100–200 µm");
            h.get_by_label("Bin total 0.25 kg/s");
            h.get_by_label("0.250000 kg/kg");
            let distribution = population(&h);
            h.get_by_label("Combine bins into bulk").click_accesskit();
            h.run();
            let combined = population(&h);
            assert!(combined.mesh_edges_m.is_empty());
            assert_eq!(combined.dry_constituents[0].class_mass_kg_s, vec![1.0]);
            key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
            h.run();
            assert_eq!(population(&h), distribution);
            let chooser = dropdown_trigger(&h, "Retained liquid");
            chooser.scroll_to_me();
            h.run();
            dropdown_trigger(&h, "Retained liquid").click();
            h.run();
            h.get_by_role_and_label(Role::ListBoxOption, "water")
                .click();
            h.run();
            enter(&mut h, "Retained water, population 1", "0.01");
            open_units_preferences(&mut h);
            choose_preference(&mut h, "Quantity", "Particle diameter");
            choose_preference(&mut h, "Display unit", "mm");
            h.get_by_label("Close").click();
            h.run();
            h.get_by_label("0.1–0.2 mm").scroll_to_me();
            h.event(Event::PointerGone);
            h.run();
            check_snapshot(&mut h, "particle_feed_distribution_light");
        } else {
            enter(
                &mut h,
                "Bulk dry mass flow for calcium_oxide, constituent 1 in population 1",
                "1.25",
            );
        }

        let check_stream = |h: &Harness<FlowsheetApp>| {
            let ed = h.state().editor();
            assert!(ed.failure.is_none(), "{:?}", ed.failure);
            let r = &ed.results.as_ref().unwrap().streams[&stream];
            assert_eq!(r.state.is_some(), mixed);
            let population = &r.particle_populations[0];
            assert_eq!(
                population.dry_mass_flow_kg_s,
                if mixed { 1.0 } else { 1.25 }
            );
            assert_eq!(
                population.retained_mass_flow_kg_s,
                if mixed { 0.01 } else { 0.0 }
            );
            assert_eq!(
                population.bin_mass_fractions,
                mixed.then_some(vec![0.25, 0.75])
            );
            if mixed {
                assert_eq!(population.inventory.mesh_edges_m[..2], [0.0001, 0.0002]);
            }
        };
        let solve = |h: &mut Harness<FlowsheetApp>| {
            h.get_by_label("Solve (F5)").click();
            h.step();
            finish_solve(h);
        };
        solve(&mut h);
        check_stream(&h);
        for selected in [Selection::Stream(stream), Selection::Unit(product)] {
            h.state_mut().editor_mut().select(Some(selected));
            h.run();
            h.get_by_label("Particles 1").click();
            h.run();
            h.get_by_label("Dry mass flow");
            if mixed {
                h.get_by_label("Share of population dry mass");
                h.get_by_label("Bin 1 (0.1–0.2 mm)");
                h.get_by_label("0.250000 kg/kg");
            }
        }
        let path = std::env::temp_dir().join(format!(
            "thermo-particles-ui-{}-{mixed}.flowsheet.json",
            std::process::id()
        ));
        let ed = h.state_mut().editor_mut();
        ed.save_to(&path).unwrap();
        ed.clear();
        ed.open_path(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        check_stream(&h);
        h.state_mut().editor_mut().results = None;
        h.run();
        solve(&mut h);
        check_stream(&h);
    }
}

#[test]
fn particle_property_fields_have_constituent_names_and_accept_keyboard_input() {
    use egui::accesskit::Role;
    use flowsheet_core::{
        DryConstituentSpec, ParticleFeedSpec, ParticlePopulationSpec, SolidPropertyInput,
    };
    use flowsheet_project::DisplayUnitSet;

    for (preset, theme, units, enthalpy) in [
        (
            "LightClassic",
            egui::Theme::Light,
            DisplayUnitSet::Si,
            "-1200000",
        ),
        (
            "DarkClassic",
            egui::Theme::Dark,
            DisplayUnitSet::ProcessMetric,
            "-1200",
        ),
        (
            "Blueprint",
            egui::Theme::Dark,
            DisplayUnitSet::ProcessMetric,
            "-1200",
        ),
        (
            "DraftingPaper",
            egui::Theme::Light,
            DisplayUnitSet::Si,
            "-1200000",
        ),
        (
            "HighContrast",
            egui::Theme::Dark,
            DisplayUnitSet::Si,
            "-1200000",
        ),
    ] {
        let mut app = FlowsheetApp::with_demonstration().with_saved_workspace_layout(Some(
            &LayoutStorage(BTreeMap::from([("desktop_theme_v1".into(), preset.into())])),
        ));
        let ed = app.editor_mut();
        ed.units = units;
        let unit = ed.add_unit_at(UnitKind::Feed, Pos2::ZERO);
        let mut population = ParticlePopulationSpec::bulk("Powder".into());
        population.mesh_edges_m = vec![0.0001, 0.0002, 0.0003];
        for (component, masses) in [("sorbent", vec![0.25, 0.5]), ("ash", vec![0.75, 0.5])] {
            population.dry_constituents.push(DryConstituentSpec {
                component: component.into(),
                class_mass_kg_s: masses,
                properties: Some(SolidPropertyInput {
                    source: "Test material data".into(),
                    cp_j_kg_k: 1000.0,
                    temperature_range_k: [298.15, 700.0],
                    density_kg_m3: None,
                    formation_enthalpy_j_kg: None,
                }),
            });
        }
        assert!(ed.fs.set_spec(
            unit,
            UnitSpec::ParticleFeed(ParticleFeedSpec {
                carrier_temperature_k: None,
                pressure_pa: None,
                carrier_molar_flow_mol_s: 0.0,
                populations: vec![population],
            })
        ));
        ed.select(Some(Selection::Unit(unit)));

        let mut h = harness(app, theme);
        assert_eq!(
            h.query_all_by_label(if units == DisplayUnitSet::Si {
                "Bin total 1 kg/s"
            } else {
                "Bin total 3600 kg/h"
            })
            .count(),
            2
        );
        for (i, id) in [(1, "sorbent"), (2, "ash")] {
            let owner = format!("{id}, constituent {i} in population 1");
            let cp = format!("Heat capacity for {owner}");
            let enter = format!("Enter formation enthalpy for {owner}");
            let clear = format!("Clear formation enthalpy for {owner}");
            let value = format!("Formation enthalpy for {owner}");
            h.get_by_role_and_label(
                Role::CheckBox,
                &format!("Specify material data for {owner}"),
            );
            h.get_by_role_and_label(Role::SpinButton, &cp).focus();
            h.run();
            assert!(h.get_by_role_and_label(Role::SpinButton, &cp).is_focused());
            key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
            type_and_accept(&mut h, "1100 J/(kg K)");
            h.get_by_role_and_label(Role::Button, &enter).focus();
            h.run();
            key(&mut h, Key::Enter);
            h.run();
            assert!(
                h.get_by_role_and_label(Role::SpinButton, &value)
                    .is_focused()
            );
            type_and_accept(&mut h, enthalpy);
            h.run();
            let UnitSpec::ParticleFeed(feed) = &h.state().editor().fs.unit(unit).unwrap().spec
            else {
                panic!("expected a particle feed");
            };
            let properties = feed.populations[0].dry_constituents[i - 1]
                .properties
                .as_ref()
                .unwrap();
            assert_eq!(properties.cp_j_kg_k, 1100.0);
            assert_eq!(properties.formation_enthalpy_j_kg, Some(-1_200_000.0));
            h.get_by_role_and_label(Role::Button, &clear).focus();
            h.run();
            key(&mut h, Key::Enter);
            h.run();
            h.get_by_role_and_label(Role::Button, &enter);
        }
    }
}

#[test]
fn particle_messages_focus_the_offending_row_and_clear_after_edits() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_core::{DryConstituentSpec, ParticleFeedSpec, ParticlePopulationSpec};

    let mut app = FlowsheetApp::with_demonstration();
    let ed = app.editor_mut();
    ed.units = flowsheet_project::DisplayUnitSet::Si;
    let unit = ed.add_unit_at(UnitKind::Feed, Pos2::ZERO);
    let mut first = ParticlePopulationSpec::bulk("Powder".into());
    first.mesh_edges_m = vec![0.0001, 0.0002];
    first.dry_constituents.push(DryConstituentSpec {
        component: "calcium_oxide".into(),
        class_mass_kg_s: vec![1.0],
        properties: None,
    });
    let mut second = first.clone();
    second.mesh_edges_m[1] = 0.0001;
    second.dry_constituents[0].class_mass_kg_s[0] = -1.0;
    second.retained_liquid_kg_s.insert("methane".into(), -0.5);
    assert!(ed.fs.set_spec(
        unit,
        UnitSpec::ParticleFeed(ParticleFeedSpec {
            carrier_temperature_k: None,
            pressure_pa: Some(100_000.0),
            carrier_molar_flow_mol_s: 0.0,
            populations: vec![first, second],
        })
    ));
    ed.select(None);
    let mut h = harness(app, egui::Theme::Dark);
    for (location, reason, role, control, value) in [
        (
            "name.",
            "Use a unique population name.",
            Role::TextInput,
            "Population 2 name",
            "Fine powder",
        ),
        (
            "size edge 2.",
            "Enter a diameter larger than the preceding edge.",
            Role::SpinButton,
            "Size edge 2, population 2",
            "200 µm",
        ),
        (
            "constituent 1 (calcium_oxide), bin 1 dry mass flow.",
            "Enter a finite, nonnegative dry mass flow.",
            Role::SpinButton,
            "Bin 1 dry mass flow for calcium_oxide, constituent 1 in population 2",
            "0.5",
        ),
        (
            "retained liquid row 1 (methane).",
            "Enter a finite, nonnegative retained liquid mass flow.",
            Role::SpinButton,
            "Retained methane, population 2",
            "0",
        ),
    ] {
        let message = format!(
            "Population 2 ({}) · {location} {reason}",
            if role == Role::TextInput {
                "Powder"
            } else {
                "Fine powder"
            }
        );
        h.get_by_label_contains(&message).focus();
        h.run();
        key(&mut h, Key::Enter);
        h.run();
        let entry = h.get_by_role_and_label(role, control);
        assert!(entry.is_focused(), "{control}");
        assert_eq!(entry.accesskit_node().data().description(), Some(reason));
        h.get_by_label(reason);
        key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
        type_and_accept(&mut h, value);
        h.run();
        assert!(h.query_by_label(reason).is_none());
        assert!(h.query_by_label_contains(&message).is_none());
    }
}

#[test]
fn crusher_matrix_flags_and_undoes_invalid_row_totals_in_both_bases() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_core::units::{SolidsSpec, solids::CrusherSpec};
    use flowsheet_project::DisplayUnitSet;

    let mut app = FlowsheetApp::with_demonstration();
    let ed = app.editor_mut();
    let unit = ed.add_unit_at(UnitKind::Crusher, Pos2::ZERO);
    let mesh_edges_m = vec![0.0001, 0.0002, 0.0003];
    let daughter_mass_fractions = vec![vec![1.0, 0.0], vec![0.5, 0.5]];
    let spec = UnitSpec::Solids(SolidsSpec::Crusher(CrusherSpec {
        mesh_edges_m,
        daughter_mass_fractions,
        jaw_rating: None,
    }));
    assert!(ed.fs.set_spec(unit, spec.clone()));
    ed.select(Some(Selection::Unit(unit)));

    let mut h = harness(app, egui::Theme::Light);
    let cell = "Parent 2 to daughter 1";
    let edge = |h: &Harness<FlowsheetApp>| {
        h.get_by_role_and_label(Role::SpinButton, "Size edge 2")
            .accesskit_node()
            .data()
            .numeric_value()
    };
    assert_eq!(edge(&h), Some(200.0));
    for (units, text, warning) in [
        (
            DisplayUnitSet::ProcessMetric,
            "49",
            "99% · Invalid row (target 100%)",
        ),
        (DisplayUnitSet::Si, "0.51", "1.01 · Invalid row (target 1)"),
    ] {
        h.state_mut().editor_mut().units = units;
        h.run();
        h.get_by_role_and_label(Role::SpinButton, cell).focus();
        h.run();
        key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
        type_and_accept(&mut h, text);
        h.run();
        h.get_by_label("Parent 2 row total");
        h.get_by_label(warning);
        h.get_by_role_and_label(Role::RadioButton, "Specified pass matrix")
            .focus();
        h.run();
        key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
        h.run();
        assert_eq!(h.state().editor().fs.unit(unit).unwrap().spec, spec);
        assert!(h.query_by_label(warning).is_none());
    }
    open_units_preferences(&mut h);
    choose_preference(&mut h, "Quantity", "Particle diameter");
    choose_preference(&mut h, "Display unit", "mm");
    h.get_by_label("Close").click();
    h.run();
    assert_eq!(edge(&h), Some(0.2));
}

#[test]
fn spreadsheet_imports_csv_and_fixed_input_then_exports_via_set_and_csv() {
    use egui_kittest::kittest::NodeT;
    use flowsheet_core::units::SimpleLogicalSpec;
    use flowsheet_core::units::simple_logical::{
        MaterialCellProperty, SetTargetField, SpreadsheetCell, SpreadsheetSpec,
    };
    use flowsheet_project::{CubicVariantChoice, PackageSelection};

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["methane".into()],
        "spreadsheet I/O UI test",
    ));
    let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(0.0, 0.0));
    ed.fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(300.0),
            pressure_pa: Some(2e6),
            molar_flow_mol_s: None,
        },
    );
    ed.feeds.insert(feed, vec![1.0]);
    let feed_tag = ed.fs.unit(feed).unwrap().name.clone();
    let product = ed.add_unit_at(UnitKind::Product, egui::pos2(300.0, 0.0));
    let stream = ed
        .fs
        .connect(PortRef::new(feed, 0), PortRef::new(product, 0))
        .unwrap();
    let sheet = ed.add_unit_at(UnitKind::Spreadsheet, egui::pos2(140.0, 80.0));

    // The path methods are the file-dialog callbacks; the harness opens no native dialogs.
    let input = std::env::temp_dir().join(format!("thermo-sheet-input-{}.csv", std::process::id()));
    let output =
        std::env::temp_dir().join(format!("thermo-sheet-result-{}.csv", std::process::id()));
    std::fs::write(&input, "0.01").unwrap();
    let mut h = harness(app, egui::Theme::Dark);
    let ctx = h.ctx.clone();
    h.state_mut()
        .editor_mut()
        .preview_spreadsheet_csv(&ctx, sheet, &input)
        .unwrap();
    h.run();
    h.get_by_label("Comma fields, decimal dots").click();
    h.run();
    h.get_by_label("Replace cells").click();
    h.run();
    let ed = h.state_mut().editor_mut();
    let original = ed.fs.unit(sheet).unwrap().spec.clone();
    let revision = ed.fs.revision();
    std::fs::write(&input, "3,\"broken").unwrap();
    ed.preview_spreadsheet_csv(&ctx, sheet, &input).unwrap();
    h.run();
    h.get_by_label("Comma fields, decimal dots").click();
    h.run();
    h.get_by_label_contains("CSV row 1, column 2");
    assert!(
        h.get_by_label("Replace cells")
            .accesskit_node()
            .is_disabled()
    );
    key(&mut h, Key::Escape);
    let ed = h.state().editor();
    assert_eq!(ed.fs.revision(), revision);
    assert_eq!(ed.fs.unit(sheet).unwrap().spec, original);
    std::fs::remove_file(&input).unwrap();

    h.get_by_label("Open worksheet").click();
    h.run();
    h.get_by_label("Replace cells from CSV…");
    h.get_by_label("Export values to CSV…");
    h.get_by_label_contains("Cell B1, ").click();
    h.run();
    h.get_by_label("B1 input type").click();
    h.run();
    h.get_by_label("Process input").click();
    h.run();
    h.get_by_label("B1 fixed process input").click();
    h.run();
    h.get_by_label(&format!("{feed_tag} · temperature")).click();
    h.run();
    h.get_by_label_contains("Cell C1, ").click();
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "C1")
        .click();
    h.run();
    h.event(Event::Text("=A1 * B1".into()));
    h.run();
    h.get_by_label("C1 = 3.0000");

    open_command_search(&mut h);
    search_for(&mut h, "export cell via set");
    key(&mut h, Key::Enter);
    h.run();
    h.get_by_label("Export C1").click();
    h.run();
    let writer = unit_of_kind(&h, UnitKind::Set);
    assert_eq!(h.state().editor().selection, Some(Selection::Unit(writer)));
    h.get_by_label("Output units").click();
    h.run();
    h.get_by_label("Molar flow (mol/s)").click();
    h.run();
    h.get_by_label("Target").click();
    h.run();
    h.get_by_label(&format!("{feed_tag} · molar flow")).click();
    h.run();
    h.get_by_label("Solve (F5)").click();
    h.step();
    finish_solve(&mut h);

    let ed = h.state_mut().editor_mut();
    assert_eq!(
        ed.results.as_ref().unwrap().streams[&stream].molar_flow_mol_s,
        3.0
    );
    assert_eq!(
        SetTargetField::MolarFlow.input(&ed.fs.unit(feed).unwrap().spec),
        Some(None)
    );
    ed.export_spreadsheet_csv(sheet, &output).unwrap();
    assert_eq!(std::fs::read(&output).unwrap(), b"0.01,300,3\r\n");

    let mut spec = SpreadsheetSpec::of(&ed.fs.unit(sheet).unwrap().spec)
        .unwrap()
        .clone();
    spec.cells.insert(
        "D1".parse().unwrap(),
        SpreadsheetCell::Material {
            stream: Some(stream),
            property: MaterialCellProperty::MolarFlow,
        },
    );
    ed.fs.set_spec(
        sheet,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::Spreadsheet(spec)),
    );
    assert!(
        ed.export_spreadsheet_csv(sheet, &output)
            .unwrap_err()
            .contains("Solve to update")
    );
    assert_eq!(std::fs::read(&output).unwrap(), b"0.01,300,3\r\n");
    std::fs::remove_file(output).unwrap();
    h.run();
    feedback_text(
        &h,
        "Solve to update the spreadsheet's stream values before exporting.",
    );
    let error = h.get_by_role_and_label(
        egui::accesskit::Role::Status,
        "Error. Solve to update the spreadsheet's stream values before exporting.",
    );
    assert_eq!(
        error.accesskit_node().data().live(),
        Some(egui::accesskit::Live::Assertive)
    );
}

#[test]
fn worksheet_csv_preview_checks_dialect_and_replaces_cells_in_one_edit() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_core::units::SimpleLogicalSpec;
    use flowsheet_core::units::simple_logical::{
        MaterialCellProperty, SpreadsheetCell, SpreadsheetSpec,
    };

    let mut app = FlowsheetApp::with_demonstration();
    let ed = app.editor_mut();
    let sheet = ed.add_unit_at(UnitKind::Spreadsheet, Pos2::ZERO);
    let stream = ed.fs.material_streams().next().unwrap().id;
    ed.fs.set_spec(
        sheet,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::Spreadsheet(SpreadsheetSpec {
            cells: [(
                "A1".parse().unwrap(),
                SpreadsheetCell::Material {
                    stream: Some(stream),
                    property: MaterialCellProperty::Temperature,
                },
            )]
            .into(),
        })),
    );
    let name = ed.fs.unit(sheet).unwrap().name.clone();
    let original = ed.fs.unit(sheet).unwrap().spec.clone();
    let mut h = harness(app, egui::Theme::Light);
    let ctx = h.ctx.clone();
    let path = std::env::temp_dir().join(format!("thermo-sheet-local-{}.csv", std::process::id()));
    std::fs::write(&path, "26,85;49,015\r\n").unwrap();

    for theme in [
        "Light Classic",
        "Dark Classic",
        "Blueprint",
        "Drafting Paper",
        "High Contrast",
    ] {
        open_units_preferences(&mut h);
        choose_preference(&mut h, "Decimal separator", "Comma (,)");
        h.get_by_label("Close").click();
        h.run();
        open_preferences(&mut h);
        choose_preference(&mut h, "Theme", theme);
        h.get_by_label("Close").click();
        h.run();
        h.state_mut()
            .editor_mut()
            .preview_spreadsheet_csv(&ctx, sheet, &path)
            .unwrap();
        h.run();
        let dialog = h.get_by_role_and_label(Role::Dialog, "Preview worksheet CSV");
        assert!(dialog.get_by_label("Cancel").is_focused());
        dialog.get_by_label("26,85");
        dialog.get_by_label("49,015");
        dialog.get_by_label("Comma fields, decimal dots").click();
        h.run();
        h.get_by_label_contains("unquoted semicolon");
        assert!(
            h.get_by_label("Replace cells")
                .accesskit_node()
                .is_disabled()
        );
        key(&mut h, Key::Escape);
        assert_eq!(h.state().editor().fs.unit(sheet).unwrap().spec, original);
    }

    h.state_mut()
        .editor_mut()
        .preview_spreadsheet_csv(&ctx, sheet, &path)
        .unwrap();
    h.run();
    h.get_by_label("Replace cells").focus();
    h.run();
    key(&mut h, Key::Enter);
    let spec = SpreadsheetSpec::of(&h.state().editor().fs.unit(sheet).unwrap().spec).unwrap();
    assert_eq!(
        spec.cells,
        [
            ("A1".parse().unwrap(), SpreadsheetCell::Number(26.85)),
            ("B1".parse().unwrap(), SpreadsheetCell::Number(49.015)),
        ]
        .into_iter()
        .collect()
    );
    h.get_by_label("Export values to CSV…").click_accesskit();
    h.run();
    let export = h.get_by_role_and_label(Role::Dialog, "Export worksheet CSV");
    export.get_by_label("Comma fields, decimal dots");
    export.get_by_label("Semicolon fields, decimal commas");
    assert!(export.get_by_label("Cancel").is_focused());
    key(&mut h, Key::Escape);
    open_menu_path(&mut h, &["Edit"]);
    h.get_by_label(&format!("Undo edit {name} specification"))
        .click_accesskit();
    h.run();
    assert_eq!(h.state().editor().fs.unit(sheet).unwrap().spec, original);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn dragging_from_outlet_to_inlet_creates_a_stream() {
    let mut h = harness(
        two_units(UnitKind::Feed, UnitKind::Product),
        egui::Theme::Dark,
    );
    let feed = unit_of_kind(&h, UnitKind::Feed);
    let product = unit_of_kind(&h, UnitKind::Product);
    let (a, b) = (PortRef::new(feed, 0), PortRef::new(product, 0));
    let (pa, pb) = (nozzle(&h, a), nozzle(&h, b));
    drag(&mut h, pa, pb);
    let ed = h.state().editor();
    let s = ed.fs.stream_at(a).expect("stream created");
    assert_eq!((s.from, s.to), (a, b));
}

#[test]
fn comfortable_density_expands_canvas_port_targets() {
    for (density, connects) in [("Compact", false), ("Comfortable", true)] {
        let mut h = harness(
            two_units(UnitKind::Feed, UnitKind::Product),
            egui::Theme::Dark,
        );
        open_preferences(&mut h);
        choose_preference(&mut h, "Density", density);
        key(&mut h, Key::Escape);
        h.run();
        let a = PortRef::new(unit_of_kind(&h, UnitKind::Feed), 0);
        let b = PortRef::new(unit_of_kind(&h, UnitKind::Product), 0);
        let offset = vec2(12.0, 0.0);
        let (pa, pb) = (nozzle(&h, a) + offset, nozzle(&h, b) - offset);
        drag(&mut h, pa, pb);
        let stream = h.state().editor().fs.stream_at(a);
        assert_eq!(
            stream.map(|stream| (stream.from, stream.to)),
            connects.then_some((a, b)),
            "{density}"
        );
    }
}

#[test]
fn dragging_from_inlet_back_to_outlet_also_connects() {
    let mut h = harness(
        two_units(UnitKind::Feed, UnitKind::Valve),
        egui::Theme::Dark,
    );
    let feed = unit_of_kind(&h, UnitKind::Feed);
    let valve = unit_of_kind(&h, UnitKind::Valve);
    let (out, inlet) = (PortRef::new(feed, 0), PortRef::new(valve, 0));
    let (pa, pb) = (nozzle(&h, inlet), nozzle(&h, out));
    drag(&mut h, pa, pb);
    let s = h.state().editor().fs.stream_at(inlet).cloned();
    assert_eq!(s.map(|s| (s.from, s.to)), Some((out, inlet)));
}

#[test]
fn dropping_on_empty_canvas_creates_nothing() {
    let mut h = harness(
        two_units(UnitKind::Feed, UnitKind::Product),
        egui::Theme::Dark,
    );
    let feed = unit_of_kind(&h, UnitKind::Feed);
    let start = nozzle(&h, PortRef::new(feed, 0));
    drag(&mut h, start, start + vec2(60.0, 150.0));
    assert_eq!(h.state().editor().fs.streams().count(), 0);
}

#[test]
fn moving_a_unit_keeps_it_on_the_snap_grid() {
    let mut h = harness(
        two_units(UnitKind::Mixer, UnitKind::Product),
        egui::Theme::Dark,
    );
    let mixer = unit_of_kind(&h, UnitKind::Mixer);
    let center = to_screen(&h, h.state().editor().layout[&mixer]);
    drag(&mut h, center, center + vec2(53.0, 27.0));
    let ed = h.state().editor();
    let p = ed.layout[&mixer];
    assert_ne!(p, egui::pos2(0.0, 0.0), "unit should have moved");
    assert_eq!((p.x % 10.0, p.y % 10.0), (0.0, 0.0), "snapped: {p:?}");
    assert_eq!(ed.selection, Some(Selection::Unit(mixer)));
    assert!(ed.undo_label().starts_with("Undo move "));
    key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
    assert_eq!(h.state().editor().layout[&mixer], egui::pos2(0.0, 0.0));
    key_with_modifiers(&mut h, Key::Y, Modifiers::COMMAND);
    assert_eq!(h.state().editor().layout[&mixer], p);
}

#[test]
fn canvas_history_coalesces_tag_typing_and_routes_clipboard_shortcuts() {
    use egui::accesskit::Role;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Light);
    let feed = unit_of_kind(&h, UnitKind::Feed);
    let ed = h.state().editor();
    let original = ed.fs.unit(feed).unwrap().clone();
    let composition = ed.feeds[&feed].clone();
    let count = ed.fs.units().count();
    let center = to_screen(&h, ed.layout[&feed]);
    click_at(&mut h, center);

    h.get_by_role_and_label(Role::TextInput, "Tag").click();
    h.run();
    key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
    for text in ["Fresh ", "feed"] {
        h.event(Event::Text(text.into()));
        h.run();
    }
    key_with_modifiers(&mut h, Key::D, Modifiers::COMMAND);
    h.event(Event::Copy);
    h.step();
    assert!(!h.state().editor().can_paste());
    h.event(Event::Cut);
    h.step();
    assert_eq!(h.state().editor().fs.units().count(), count);
    h.event(Event::Paste(" A".into()));
    h.run();
    assert_eq!(
        h.state().editor().fs.unit(feed).unwrap().name,
        original.name
    );
    key(&mut h, Key::Enter);
    let ed = h.state().editor();
    assert_eq!(ed.fs.unit(feed).unwrap().name, "Fresh feed A");
    assert_eq!(ed.fs.units().count(), count);
    assert_eq!(ed.undo_label(), format!("Undo rename {}", original.name));
    key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
    let ed = h.state().editor();
    assert_eq!(ed.fs.unit(feed).unwrap().name, original.name);
    assert!(!ed.can_undo(), "one edit session produces one undo step");
    key_with_modifiers(&mut h, Key::Y, Modifiers::COMMAND);
    assert_eq!(
        h.state().editor().fs.unit(feed).unwrap().name,
        "Fresh feed A"
    );

    // Exercise the same clipboard events eframe receives from real Ctrl+C/V.
    h.event(Event::Copy);
    h.step();
    assert!(h.output().platform_output.commands.iter().any(|command| {
        matches!(command, egui::OutputCommand::CopyText(text) if text == "Fresh feed A")
    }));
    h.event(Event::Paste("Fresh feed A".into()));
    h.run();
    let ed = h.state().editor();
    let Some(Selection::Unit(pasted)) = ed.selection else {
        panic!("pasted unit selected")
    };
    assert_ne!(pasted, feed);
    assert_eq!(ed.fs.unit(pasted).unwrap().spec, original.spec);
    assert_ne!(ed.fs.unit(pasted).unwrap().name, "Fresh feed A");
    assert_eq!(ed.feeds[&pasted], composition);
    assert!(ed.fs.stream_at(PortRef::new(pasted, 0)).is_none());

    key_with_modifiers(&mut h, Key::D, Modifiers::COMMAND);
    assert_eq!(h.state().editor().fs.units().count(), count + 2);
    key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
    key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
    assert_eq!(h.state().editor().fs.units().count(), count);
    key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
    assert_eq!(h.state().editor().fs.units().count(), count + 1);

    // Stream table copy still exports TSV and its text is not a unit paste.
    h.get_by_label("Stream table").click();
    h.run();
    h.get_by_role_and_label(Role::Button, "Copy").click();
    h.step();
    let tsv = h
        .output()
        .platform_output
        .commands
        .iter()
        .find_map(|command| match command {
            egui::OutputCommand::CopyText(text) if text.contains('\t') => Some(text.clone()),
            _ => None,
        })
        .expect("stream table copied as TSV");
    h.event(Event::Paste(tsv));
    h.run();
    assert_eq!(h.state().editor().fs.units().count(), count + 1);
}

#[test]
fn clicking_a_stream_selects_it_and_delete_removes_it() {
    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Dark);
    let ed = h.state().editor();
    let cooler = ed
        .fs
        .units()
        .find(|u| u.kind == UnitKind::Cooler)
        .unwrap()
        .id;
    let stream: StreamId = ed.fs.stream_at(PortRef::new(cooler, 0)).unwrap().id;
    let s = ed.fs.stream(stream).unwrap();
    let from_kind = ed.fs.unit(s.from.unit).unwrap().kind;
    let route = stream_route(
        port_pos(from_kind, ed.layout[&s.from.unit], s.from.port),
        port_exit(from_kind, s.from.port),
        port_pos(UnitKind::Cooler, ed.layout[&cooler], 0),
    );
    // A point a little way along the first run, clear of nozzles and tags.
    let on_line = route[0] + (route[1] - route[0]) * 0.25;
    let target = to_screen(&h, on_line);

    click_at(&mut h, target);
    assert_eq!(
        h.state().editor().selection,
        Some(Selection::Stream(stream))
    );
    key(&mut h, Key::Delete);
    let ed = h.state().editor();
    assert!(ed.fs.stream(stream).is_none());
    assert_eq!(ed.fs.streams().count(), 6);
}

#[test]
fn delete_needs_the_delete_key_over_the_canvas() {
    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Dark);
    let cooler = unit_of_kind(&h, UnitKind::Cooler);
    let center = to_screen(&h, h.state().editor().layout[&cooler]);
    click_at(&mut h, center);
    assert_eq!(h.state().editor().selection, Some(Selection::Unit(cooler)));
    // Backspace never deletes: it follows text edits in the properties panel.
    key(&mut h, Key::Backspace);
    assert!(h.state().editor().fs.unit(cooler).is_some());
    // Delete with the pointer over the properties panel does nothing either.
    h.event(Event::PointerMoved(egui::pos2(WINDOW.x - 20.0, 300.0)));
    h.step();
    key(&mut h, Key::Delete);
    assert!(h.state().editor().fs.unit(cooler).is_some());
    // Over the canvas, Delete asks before disconnecting attached streams.
    h.event(Event::PointerMoved(center));
    h.step();
    key(&mut h, Key::Delete);
    h.get_by_role_and_label(egui::accesskit::Role::Dialog, "Delete selection")
        .get_by_role_and_label(egui::accesskit::Role::Button, "Delete")
        .click();
    h.run();
    assert!(h.state().editor().fs.unit(cooler).is_none());
}

fn selection_flowsheet() -> FlowsheetApp {
    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(110.0, 120.0));
    let valve = ed.add_unit_at(UnitKind::Valve, egui::pos2(280.0, 190.0));
    let product = ed.add_unit_at(UnitKind::Product, egui::pos2(500.0, 380.0));
    ed.connect(PortRef::new(feed, 0), PortRef::new(valve, 0))
        .unwrap();
    ed.connect(PortRef::new(valve, 1), PortRef::new(product, 0))
        .unwrap();
    ed.select(None);
    app
}

fn ctrl_click_unit(h: &mut Harness<FlowsheetApp>, id: UnitId) {
    let pos = to_screen(h, h.state().editor().layout[&id]);
    h.event(Event::PointerMoved(pos));
    h.step();
    h.event(Event::ModifiersChanged(Modifiers::CTRL));
    for pressed in [true, false] {
        h.event(Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::CTRL,
        });
        h.step();
    }
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run();
}

fn select_all_on_canvas(h: &mut Harness<FlowsheetApp>) {
    h.get_by_role_and_label(egui::accesskit::Role::Pane, "Flowsheet canvas")
        .focus();
    h.run();
    key_with_modifiers(h, Key::A, Modifiers::COMMAND);
}

#[test]
fn subflowsheet_menu_adds_to_a_minimized_window() {
    use egui::accesskit::Role;
    let mut h = harness(selection_flowsheet(), egui::Theme::Light);
    let feed = unit_of_kind(&h, UnitKind::Feed);
    let valve = unit_of_kind(&h, UnitKind::Valve);
    let product = unit_of_kind(&h, UnitKind::Product);
    let before = h.state().editor().layout.clone();
    ctrl_click_unit(&mut h, valve);
    ctrl_click_unit(&mut h, product);
    let at = to_screen(&h, before[&valve]);
    right_click_at(&mut h, at);
    h.get_by_label("Create sub-flowsheet").click();
    h.run();
    key(&mut h, Key::F2);
    type_and_accept(&mut h, "Outlet train");
    right_click_at(&mut h, at);
    h.get_by_label("Minimize sub-flowsheet").click();
    h.run();
    let at = to_screen(&h, before[&feed]);
    click_at(&mut h, at);
    open_menu_path(&mut h, &["Flowsheet", "Add to sub-flowsheet"]);
    h.get_by_role_and_label(Role::MenuItem, "SF-01 · Outlet train")
        .click();
    h.run();
    h.get_by_role_and_label(
        Role::Status,
        "SF-01 · Outlet train, minimized sub-flowsheet, 3 units",
    );
    assert!(
        h.state()
            .editor()
            .undo_label()
            .contains("add to sub-flowsheet")
    );
    assert_eq!(h.state().editor().layout, before);
    assert_eq!(h.state().editor().fs.streams().count(), 2);
}

#[test]
fn subflowsheet_window_minimizes_moves_and_reopens_in_place() {
    let mut h = harness(selection_flowsheet(), egui::Theme::Light);
    let feed = unit_of_kind(&h, UnitKind::Feed);
    let valve = unit_of_kind(&h, UnitKind::Valve);
    let product = unit_of_kind(&h, UnitKind::Product);
    let before = h.state().editor().layout.clone();
    let bounds = |id| unit_block_rect(h.state().editor().fs.unit(id).unwrap(), before[&id]);
    let rect = bounds(feed).union(bounds(valve));
    ctrl_click_unit(&mut h, feed);
    ctrl_click_unit(&mut h, valve);
    let at = to_screen(&h, before[&valve]);
    right_click_at(&mut h, at);
    h.get_by_label("Create sub-flowsheet").click();
    h.run();
    let minus = to_screen(&h, rect.right_top()) + egui::vec2(13.0, -45.0);
    click_at(&mut h, minus);
    assert!(
        h.state()
            .editor()
            .undo_label()
            .contains("minimize sub-flowsheet")
    );
    key(&mut h, Key::Tab);
    assert_eq!(h.state().editor().selection, Some(Selection::Unit(product)));
    let center = to_screen(&h, rect.center());
    let delta = egui::vec2(40.0, 30.0);
    drag(&mut h, center, center + delta);
    for id in [feed, valve] {
        assert_eq!(h.state().editor().layout[&id], before[&id] + delta);
    }
    assert_eq!(h.state().editor().layout[&product], before[&product]);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Restore SF-01")
        .click();
    h.run();
    assert!(
        h.state()
            .editor()
            .undo_label()
            .contains("restore sub-flowsheet")
    );
    let moved = to_screen(&h, before[&valve] + delta);
    click_at(&mut h, moved);
    assert_eq!(h.state().editor().selection, Some(Selection::Unit(valve)));
    right_click_at(&mut h, moved);
    h.get_by_label("Ungroup sub-flowsheet").click();
    h.run();
    assert!(
        h.state()
            .editor()
            .undo_label()
            .contains("ungroup sub-flowsheet")
    );
    assert_eq!(h.state().editor().fs.streams().count(), 2);
}

#[test]
fn subflowsheet_commands_and_toggle_work_through_accesskit() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let mut h = harness(selection_flowsheet(), egui::Theme::Light);
    open_menu_path(&mut h, &["Flowsheet"]);
    for label in [
        "Create sub-flowsheet",
        "Add to sub-flowsheet",
        "Minimize sub-flowsheet",
        "Ungroup sub-flowsheet",
    ] {
        let item = h.get_by_role_and_label(Role::MenuItem, label);
        assert!(item.accesskit_node().is_disabled());
        assert!(item.accesskit_node().data().description().is_some());
    }
    key(&mut h, Key::Escape);

    select_all_on_canvas(&mut h);
    open_menu_path(&mut h, &["Flowsheet"]);
    h.get_by_role_and_label(Role::MenuItem, "Create sub-flowsheet")
        .click_accesskit();
    h.run();
    h.get_by_role_and_label(Role::Status, "SF-01, sub-flowsheet, 3 units");
    open_menu_path(&mut h, &["Flowsheet"]);
    h.get_by_role_and_label(Role::MenuItem, "Minimize sub-flowsheet")
        .click_accesskit();
    h.run();
    h.get_by_role_and_label(Role::Status, "SF-01, minimized sub-flowsheet, 3 units");
    let button = h.get_by_role_and_label(Role::Button, "Restore SF-01");
    assert!(
        button
            .accesskit_node()
            .data()
            .description()
            .unwrap()
            .contains("Underspecified")
    );

    h.get_by_role_and_label(Role::Pane, "Flowsheet canvas")
        .focus();
    h.run();
    key(&mut h, Key::Tab);
    assert!(
        h.get_by_role_and_label(Role::Button, "Restore SF-01")
            .is_focused()
    );
    key(&mut h, Key::Space);
    h.get_by_role_and_label(Role::Status, "SF-01, sub-flowsheet, 3 units");
    assert!(
        h.get_by_role_and_label(Role::Button, "Minimize SF-01")
            .is_focused()
    );
    open_menu_path(&mut h, &["Flowsheet"]);
    h.get_by_role_and_label(Role::MenuItem, "Ungroup sub-flowsheet")
        .click_accesskit();
    h.run();
    h.get_by_label_contains("3 items selected.");
    assert!(
        h.query_by_role_and_label(Role::Button, "Minimize SF-01")
            .is_none()
    );
}

#[test]
fn subflowsheet_rename_uses_the_context_menu_and_f2() {
    use egui::accesskit::Role;

    let mut h = harness(selection_flowsheet(), egui::Theme::Light);
    select_all_on_canvas(&mut h);
    open_menu_path(&mut h, &["Flowsheet"]);
    h.get_by_role_and_label(Role::MenuItem, "Create sub-flowsheet")
        .click_accesskit();
    h.run();
    h.get_by_role_and_label(Role::Pane, "Flowsheet canvas")
        .focus();
    h.run();
    key(&mut h, Key::F2);
    h.get_by_role_and_label(Role::Dialog, "Rename sub-flowsheet")
        .get_by_role_and_label(Role::TextInput, "Name (optional)");
    type_and_accept(&mut h, "Feed treatment");
    h.get_by_role_and_label(
        Role::Status,
        "SF-01 · Feed treatment, sub-flowsheet, 3 units",
    );
    h.get_by_role_and_label(Role::Button, "Minimize SF-01 · Feed treatment")
        .click_accesskit();
    h.run();
    h.get_by_role_and_label(Role::Pane, "Flowsheet canvas")
        .focus();
    h.run();
    key_with_modifiers(&mut h, Key::F10, Modifiers::SHIFT);
    h.get_by_role_and_label(Role::MenuItem, "Rename…")
        .click_accesskit();
    h.run();
    key(&mut h, Key::Backspace);
    key(&mut h, Key::Enter);
    h.get_by_role_and_label(Role::Status, "SF-01, minimized sub-flowsheet, 3 units");
    key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
    h.get_by_role_and_label(
        Role::Status,
        "SF-01 · Feed treatment, minimized sub-flowsheet, 3 units",
    );
    key_with_modifiers(&mut h, Key::Y, Modifiers::COMMAND);
    h.get_by_role_and_label(Role::Status, "SF-01, minimized sub-flowsheet, 3 units");
}

#[test]
fn subflowsheet_templates_save_insert_and_undo_through_accesskit() {
    use egui::accesskit::Role;
    use engineering_desktop_style::theme::ThemePreset;
    use flowsheet_project::{CubicVariantChoice, LibraryPackage, PackageId, Project, Subflowsheet};

    let mut source = flowsheet_project::demonstration(CubicVariantChoice::PengRobinson);
    let members = source
        .flowsheet
        .units()
        .filter(|unit| matches!(unit.kind, UnitKind::Mixer | UnitKind::Cooler))
        .map(|unit| unit.id)
        .collect();
    let alternate = source
        .package
        .prepare()
        .unwrap()
        .cutter_alternate()
        .unwrap()
        .selection()
        .clone();
    source.package_library.insert(
        PackageId(41),
        LibraryPackage {
            name: None,
            selection: alternate,
        },
    );
    source.subflowsheets.push(Subflowsheet {
        units: members,
        minimized: false,
        tag: 17,
        name: Some("Cooling".into()),
        parent: None,
        solve_as_block: None,
        package: Some(PackageId(41)),
    });

    for preset in ThemePreset::ALL {
        let storage = LayoutStorage(BTreeMap::from([(
            "desktop_theme_v1".into(),
            format!("{preset:?}"),
        )]));
        let mut app =
            FlowsheetApp::with_demonstration().with_saved_workspace_layout(Some(&storage));
        app.editor_mut().load_project(source.clone());
        let mut h = harness_at_size(app, preset.base(), WINDOW);
        h.get_by_role_and_label(Role::Button, "Minimize SF-17 · Cooling")
            .click_accesskit();
        h.run();
        h.get_by_role_and_label(Role::Button, "Save as template…")
            .focus();
        h.run();
        key(&mut h, Key::Enter);
        let dialog = h.get_by_role_and_label(Role::Dialog, "Save sub-flowsheet template");
        assert!(
            dialog
                .get_by_role_and_label(Role::TextInput, "Template file")
                .is_focused()
        );
        dialog.get_by_role_and_label(Role::Button, "Browse…");
        let path = std::env::temp_dir().join(format!(
            "thermo-template-{}-{preset:?}.json",
            std::process::id()
        ));
        type_and_accept(&mut h, path.to_str().unwrap());
        h.run();
        assert!(path.exists());
        assert!(
            h.query_by_role_and_label(Role::Dialog, "Save sub-flowsheet template")
                .is_none()
        );

        if preset == ThemePreset::LightClassic {
            open_menu_path(&mut h, &["Flowsheet"]);
            h.get_by_role_and_label(Role::MenuItem, "Save as template…")
                .click_accesskit();
            h.run();
            h.get_by_role_and_label(Role::Dialog, "Save sub-flowsheet template");
            key(&mut h, Key::Escape);
            h.get_by_role_and_label(Role::Pane, "Flowsheet canvas")
                .focus();
            h.run();
            key_with_modifiers(&mut h, Key::F10, Modifiers::SHIFT);
            h.get_by_role_and_label(Role::MenuItem, "Save as template…")
                .click_accesskit();
            h.run();
            h.get_by_role_and_label(Role::Dialog, "Save sub-flowsheet template");
            key(&mut h, Key::Escape);
        }

        h.state_mut()
            .editor_mut()
            .load_project(Project::new(source.package.clone()));
        h.run();
        open_menu_path(&mut h, &["Insert"]);
        h.get_by_role_and_label(Role::MenuItem, "Sub-flowsheet from template…")
            .focus();
        h.run();
        key(&mut h, Key::Enter);
        let dialog = h.get_by_role_and_label(Role::Dialog, "Insert sub-flowsheet from template");
        assert!(
            dialog
                .get_by_role_and_label(Role::TextInput, "Template file")
                .is_focused()
        );
        type_and_accept(&mut h, path.to_str().unwrap());
        h.run();
        let inserted = h.state().editor().to_project().unwrap();
        assert_eq!(inserted.flowsheet.units().count(), 2);
        assert_eq!(inserted.flowsheet.streams().count(), 1);
        assert_eq!(inserted.subflowsheets[0].name.as_deref(), Some("Cooling"));
        assert_eq!(inserted.package_library.len(), 1);
        assert_ne!(inserted.subflowsheets[0].tag, 17);
        open_menu_path(&mut h, &["Edit"]);
        h.get_by_role_and_label(Role::MenuItem, "Undo insert sub-flowsheet template")
            .click_accesskit();
        h.run();
        let undone = h.state().editor().to_project().unwrap();
        assert!(undone.flowsheet.units().next().is_none());
        assert!(undone.subflowsheets.is_empty());
        assert!(undone.package_library.is_empty());
        std::fs::remove_file(path).unwrap();
    }
}

#[test]
fn nested_subflowsheet_commands_and_keyboard_travel_use_the_full_path() {
    use egui::accesskit::Role;

    let mut h = harness(selection_flowsheet(), egui::Theme::Light);
    let feed = unit_of_kind(&h, UnitKind::Feed);
    let valve = unit_of_kind(&h, UnitKind::Valve);
    let product = unit_of_kind(&h, UnitKind::Product);
    ctrl_click_unit(&mut h, feed);
    ctrl_click_unit(&mut h, valve);
    open_menu_path(&mut h, &["Flowsheet"]);
    h.get_by_role_and_label(Role::MenuItem, "Create sub-flowsheet")
        .click_accesskit();
    h.run();
    h.get_by_role_and_label(Role::Button, "Minimize SF-01")
        .click_accesskit();
    h.run();
    ctrl_click_unit(&mut h, product);
    open_menu_path(&mut h, &["Flowsheet"]);
    h.get_by_role_and_label(Role::MenuItem, "Create sub-flowsheet")
        .click_accesskit();
    h.run();
    h.get_by_role_and_label(Role::Status, "SF-02, sub-flowsheet, 3 units");
    h.get_by_role_and_label(Role::Pane, "Flowsheet canvas")
        .focus();
    h.run();
    key(&mut h, Key::Tab);
    assert!(
        h.get_by_role_and_label(Role::Button, "Minimize SF-02")
            .is_focused()
    );
    key(&mut h, Key::Tab);
    h.get_by_role_and_label(
        Role::Status,
        "SF-02 › SF-01, minimized sub-flowsheet, 2 units",
    );
    key(&mut h, Key::Tab);
    assert!(
        h.get_by_role_and_label(Role::Button, "Restore SF-02 › SF-01")
            .is_focused()
    );
    key(&mut h, Key::Space);
    h.get_by_role_and_label(Role::Status, "SF-02 › SF-01, sub-flowsheet, 2 units");

    h.get_by_role_and_label(Role::Button, "Minimize SF-02")
        .click_accesskit();
    h.run();
    h.get_by_role_and_label(Role::Status, "SF-02, minimized sub-flowsheet, 3 units");
    assert!(h.query_by_label_contains("SF-02 › SF-01").is_none());
    h.get_by_role_and_label(Role::Button, "Restore SF-02")
        .click_accesskit();
    h.run();
    h.get_by_role_and_label(Role::Button, "Minimize SF-02 › SF-01");
    open_menu_path(&mut h, &["Flowsheet"]);
    h.get_by_role_and_label(Role::MenuItem, "Ungroup sub-flowsheet")
        .click_accesskit();
    h.run();
    h.get_by_role_and_label(Role::Button, "Minimize SF-01");
    assert!(h.query_by_label_contains("SF-02 › SF-01").is_none());
}

#[test]
fn subflowsheet_menu_moves_a_whole_window_into_a_nested_destination() {
    use egui::accesskit::Role;
    use flowsheet_project::Subflowsheet;

    let mut project =
        flowsheet_project::demonstration(flowsheet_project::CubicVariantChoice::PengRobinson);
    let units: Vec<_> = project.flowsheet.units().map(|u| u.id).collect();
    project.subflowsheets = vec![
        Subflowsheet {
            units: units[..2].to_vec(),
            minimized: false,
            tag: 1,
            name: None,
            parent: None,
            solve_as_block: None,
            package: None,
        },
        Subflowsheet {
            units: units[2..4].to_vec(),
            minimized: false,
            tag: 2,
            name: None,
            parent: Some(3),
            solve_as_block: None,
            package: None,
        },
        Subflowsheet {
            units: vec![units[4]],
            minimized: false,
            tag: 3,
            name: None,
            parent: None,
            solve_as_block: None,
            package: None,
        },
    ];
    let mut app = FlowsheetApp::with_demonstration();
    app.editor_mut().load_project(project);
    let mut h = harness(app, egui::Theme::Light);
    h.get_by_role_and_label(Role::Button, "Minimize SF-01")
        .click_accesskit();
    h.run();
    open_menu_path(&mut h, &["Flowsheet", "Add to sub-flowsheet"]);
    h.get_by_role_and_label(Role::MenuItem, "SF-03 › SF-02")
        .click_accesskit();
    h.run();
    h.get_by_role_and_label(
        Role::Status,
        "SF-03 › SF-02 › SF-01, minimized sub-flowsheet, 2 units",
    );
    h.get_by_role_and_label(Role::Button, "Restore SF-03 › SF-02 › SF-01");
}

#[test]
fn subflowsheet_package_inspector_edit_transitions_and_summary() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use engineering_desktop_style::theme::ThemePreset;
    use flowsheet_project::{LibraryPackage, PackageChoice, PackageId, Subflowsheet};

    let mut project =
        flowsheet_project::demonstration(flowsheet_project::CubicVariantChoice::PengRobinson);
    let members = project
        .flowsheet
        .units()
        .filter(|unit| matches!(unit.kind, UnitKind::Mixer | UnitKind::Cooler))
        .map(|unit| unit.id)
        .collect();
    let alternate = project
        .package
        .prepare()
        .unwrap()
        .cutter_alternate()
        .unwrap()
        .selection()
        .clone();
    project.package_library.insert(
        PackageId(2),
        LibraryPackage {
            name: Some("Cooling model".into()),
            selection: alternate,
        },
    );
    project.package_library.insert(
        PackageId(3),
        LibraryPackage {
            name: Some("Other Peng–Robinson package".into()),
            selection: project.package.with_model(PackageChoice::PengRobinson, ""),
        },
    );
    project.subflowsheets.push(Subflowsheet {
        units: members,
        minimized: false,
        tag: 1,
        name: Some("Cooling".into()),
        parent: None,
        solve_as_block: None,
        package: None,
    });

    for preset in ThemePreset::ALL {
        let storage = LayoutStorage(BTreeMap::from([(
            "desktop_theme_v1".into(),
            format!("{preset:?}"),
        )]));
        let mut app =
            FlowsheetApp::with_demonstration().with_saved_workspace_layout(Some(&storage));
        app.editor_mut().load_project(project.clone());
        let mut h = harness_at_size(app, preset.base(), egui::vec2(1280.0, 800.0));
        h.get_by_role_and_label(Role::Button, "Minimize SF-01 · Cooling")
            .click_accesskit();
        h.run();
        dropdown_trigger(&h, "Property package").focus();
        h.run();
        key(&mut h, Key::Enter);
        h.get_by_role_and_label(Role::ListBoxOption, "Cooling model")
            .click_accesskit();
        h.run();
        assert_eq!(
            h.state().editor().to_project().unwrap().subflowsheets[0].package,
            Some(PackageId(2))
        );
        h.get_by_label("Boundary transitions");
        h.query_by_label_contains("Compatibility with")
            .unwrap()
            .click_accesskit();
        h.run();
        h.get_by_label("Cooling model · Compatible");
        h.get_by_label("Other Peng–Robinson package · Incompatible · missing stream cutter compatibility contract for these package models and component data");
        h.query_by_label_contains("Compatibility with")
            .unwrap()
            .click_accesskit();
        h.run();
        assert!(h.get_all_by_role(Role::Link).any(|link| {
            link.accesskit_node()
                .data()
                .label()
                .is_some_and(|label| label.contains("to Cooling model"))
        }));
        solve_now(h.state_mut());
        h.run();
        assert!(h.query_by_label_contains("Net heat duty").is_some());
        assert!(h.query_by_label_contains("Net shaft power").is_some());
        let text_shapes = h
            .output()
            .shapes
            .iter()
            .filter_map(|entry| match &entry.shape {
                egui::Shape::Text(text) => Some(text),
                _ => None,
            });
        let valve_tag = text_shapes
            .clone()
            .find(|text| text.galley.text() == "V-100")
            .expect("valve tag on the canvas");
        let valve_bounds = egui::Rect::from_min_size(valve_tag.pos, valve_tag.galley.size());
        let badges: Vec<_> = text_shapes
            .filter(|text| text.galley.text() == "Package change")
            .collect();
        assert!(!badges.is_empty());
        for text in badges {
            let bounds = egui::Rect::from_min_size(
                text.pos - egui::vec2(13.0, 2.5),
                text.galley.size() + egui::vec2(20.0, 5.0),
            );
            assert!(!valve_bounds.expand(9.0).intersects(bounds));
        }
        let (_, boundary) = h
            .state()
            .editor()
            .results
            .as_ref()
            .unwrap()
            .streams
            .iter()
            .find(|(_, result)| result.upstream_package_id.is_some())
            .unwrap();
        assert!(boundary.state.is_some());
        if preset == ThemePreset::LightClassic {
            check_snapshot(&mut h, "subflowsheet_package_inspector_light");
            h.get_by_role_and_label(Role::DisclosureTriangle, "Sub-flowsheet solve settings")
                .click_accesskit();
            h.run();
            h.get_by_role_and_label(Role::CheckBox, "Solve as block")
                .click_accesskit();
            h.run();
            h.get_by_role_and_label(Role::Button, "Apply solve settings")
                .click_accesskit();
            h.run();
            assert!(
                h.state().editor().to_project().unwrap().subflowsheets[0]
                    .solve_as_block
                    .is_some()
            );
            solve_now(h.state_mut());
            h.run();
            h.get_by_label("Block completed without internal tears.");
        }
        let transition = h
            .get_all_by_role(Role::Link)
            .find(|link| {
                link.accesskit_node()
                    .data()
                    .label()
                    .is_some_and(|label| label.contains("to Cooling model"))
            })
            .unwrap();
        transition.click_accesskit();
        h.run();
        h.get_by_role_and_label(Role::DisclosureTriangle, "Diagnostics and provenance")
            .scroll_to_me();
        h.run();
        h.get_by_role_and_label(Role::DisclosureTriangle, "Diagnostics and provenance")
            .click_accesskit();
        h.run();
        h.get_by_label("Destination package: Cooling model");
        let source = project.package.variant.descriptor().display_name;
        h.get_by_label(&format!("Source package: {source}"));
        if preset != ThemePreset::LightClassic {
            let ed = h.state_mut().editor_mut();
            assert!(ed.undo());
            assert!(ed.redo());
            let fps = ed.fingerprints();
            assert!(
                ed.fs
                    .streams()
                    .all(|s| ed.stream_status(s.id, &fps) != Some(ItemStatus::Solved))
            );
        }
        let mut incomplete = project.clone();
        incomplete.subflowsheets[0].package = Some(PackageId(2));
        incomplete.flowsheet.add_unit(UnitKind::StreamCutter);
        h.state_mut().editor_mut().load_project(incomplete);
        h.run();
        h.get_by_role_and_label(Role::Button, "Minimize SF-01 · Cooling")
            .click_accesskit();
        h.run();
        assert!(h.get_all_by_role(Role::Link).any(|link| {
            link.accesskit_node()
                .data()
                .label()
                .is_some_and(|s| s.contains("to Cooling model"))
        }));
        assert!(h.state_mut().editor_mut().solve_blocker().is_some());
    }
}

#[test]
fn snapshot_nested_subflowsheet_minimized_in_light_and_dark() {
    use egui::accesskit::Role;
    use egui_kittest::SnapshotResults;
    use egui_kittest::kittest::NodeT;
    use engineering_desktop_style::theme::ThemePreset;
    use flowsheet_project::Subflowsheet;

    let mut project =
        flowsheet_project::demonstration(flowsheet_project::CubicVariantChoice::PengRobinson);
    let group = project
        .flowsheet
        .units()
        .filter(|unit| matches!(unit.kind, UnitKind::Mixer | UnitKind::Cooler))
        .map(|unit| unit.id)
        .collect();
    let feeds = project
        .flowsheet
        .units()
        .filter(|unit| unit.kind == UnitKind::Feed)
        .map(|unit| unit.id)
        .collect();
    project.subflowsheets = vec![
        Subflowsheet {
            units: group,
            minimized: true,
            tag: 3,
            name: Some("Cooling".into()),
            parent: Some(1),
            solve_as_block: None,
            package: None,
        },
        Subflowsheet {
            units: feeds,
            minimized: false,
            tag: 1,
            name: Some("Feed treatment".into()),
            parent: None,
            solve_as_block: None,
            package: None,
        },
    ];
    let mut snapshots = SnapshotResults::new();
    for (preset, name) in [
        (
            ThemePreset::LightClassic,
            Some("nested_subflowsheet_minimized_light"),
        ),
        (
            ThemePreset::DarkClassic,
            Some("nested_subflowsheet_minimized_dark"),
        ),
        (ThemePreset::Blueprint, None),
        (ThemePreset::DraftingPaper, None),
        (ThemePreset::HighContrast, None),
    ] {
        let storage = LayoutStorage(BTreeMap::from([(
            "desktop_theme_v1".into(),
            format!("{preset:?}"),
        )]));
        let mut app =
            FlowsheetApp::with_demonstration().with_saved_workspace_layout(Some(&storage));
        app.editor_mut().load_project(project.clone());
        solve_now(&mut app);
        let mut h = harness_at_size(app, preset.base(), egui::vec2(1024.0, 640.0));
        key(&mut h, Key::F11);
        h.get_by_role_and_label(Role::Pane, "Flowsheet canvas")
            .focus();
        h.run();
        key(&mut h, Key::F);
        let control = h.get_by_role_and_label(
            Role::Button,
            "Restore SF-01 · Feed treatment › SF-03 · Cooling",
        );
        let summary = control.accesskit_node().data().description().unwrap();
        assert!(summary.contains("2 units"));
        assert!(summary.contains("Net heat duty"));
        if let Some(name) = name {
            check_snapshot(&mut h, name);
            snapshots.extend_harness(&mut h);
        }
    }
    snapshots.unwrap();
}

#[test]
fn snapshot_subflowsheet_minimized_light() {
    snapshot_subflowsheet_minimized(egui::Theme::Light, "subflowsheet_minimized_light");
}

#[test]
fn snapshot_subflowsheet_minimized_dark() {
    snapshot_subflowsheet_minimized(egui::Theme::Dark, "subflowsheet_minimized_dark");
}

fn snapshot_subflowsheet_minimized(theme: egui::Theme, name: &str) {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let mut project =
        flowsheet_project::demonstration(flowsheet_project::CubicVariantChoice::PengRobinson);
    let group = project
        .flowsheet
        .units()
        .filter(|unit| matches!(unit.kind, UnitKind::Mixer | UnitKind::Cooler))
        .map(|unit| unit.id)
        .collect();
    project.subflowsheets.push(flowsheet_project::Subflowsheet {
        units: group,
        minimized: true,
        tag: 1,
        name: Some("Feed cooling".into()),
        parent: None,
        solve_as_block: None,
        package: None,
    });
    let mut app = FlowsheetApp::with_demonstration();
    app.editor_mut().load_project(project);
    solve_now(&mut app);
    let mut h = harness_at_size(app, theme, egui::vec2(1024.0, 640.0));
    key(&mut h, Key::F11);
    h.get_by_role_and_label(Role::Pane, "Flowsheet canvas")
        .focus();
    h.run();
    key(&mut h, Key::F);
    let assert_readings = |h: &Harness<FlowsheetApp>| {
        let control = h.get_by_role_and_label(Role::Button, "Restore SF-01 · Feed cooling");
        let summary = control.accesskit_node().data().description().unwrap();
        assert!(summary.contains("Net heat duty · -"), "{summary}");
        assert!(summary.contains("Net shaft power · 0"), "{summary}");
        let canvas = h.state().editor().canvas_rect;
        assert!(h.output().shapes.iter().any(|entry| {
            entry.clip_rect == canvas
                && matches!(&entry.shape, egui::Shape::Text(text)
                    if text.galley.text().starts_with("Net heat duty") && text.galley.size().y >= 12.0)
        }));
    };
    assert_readings(&h);
    for label in ["A", "B", "cool"] {
        diamond(&h, label);
    }
    check_snapshot(&mut h, name);

    let canvas = h.state().editor().canvas_rect;
    let fit = h.state().editor().viewport;
    let at = fit.to_screen(canvas, Pos2::new(230.0, 60.0));
    h.hover_at(at);
    h.run_steps(90);
    let tooltip = h.get_by_role(Role::Tooltip);
    for kind in [UnitKind::Mixer, UnitKind::Cooler] {
        let name = &h
            .state()
            .editor()
            .fs
            .unit(unit_of_kind(&h, kind))
            .unwrap()
            .name;
        tooltip.get_by_label(name);
    }
    h.event(Event::PointerGone);
    for factor in [0.0001, 1000.0] {
        let mut viewport = fit;
        viewport.zoom_about(canvas, at, factor);
        h.state_mut().editor_mut().viewport = viewport;
        h.run();
        assert_readings(&h);
    }
    if theme == egui::Theme::Light {
        h.state_mut().editor_mut().viewport = fit;
        h.run();
        for preset in ["Blueprint", "Drafting Paper", "High Contrast"] {
            open_menu_path(&mut h, &["View", "Theme"]);
            h.get_by_role_and_label(Role::MenuItemRadio, preset)
                .click_accesskit();
            h.run();
            assert_readings(&h);
        }
    }
}

#[test]
fn multi_selection_marquee_toggles_and_travels_from_primary() {
    use egui::accesskit::{Live, Role};
    use egui_kittest::kittest::NodeT;

    let mut h = harness(selection_flowsheet(), egui::Theme::Light);
    let feed = unit_of_kind(&h, UnitKind::Feed);
    let valve = unit_of_kind(&h, UnitKind::Valve);
    let product = unit_of_kind(&h, UnitKind::Product);
    let viewport = h.state().editor().viewport;
    let from = to_screen(&h, egui::pos2(55.0, 75.0));
    let to = to_screen(&h, egui::pos2(320.0, 230.0));
    h.event(Event::ModifiersChanged(Modifiers::SHIFT));
    drag(&mut h, from, to);
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    assert_eq!(h.state().editor().viewport, viewport);
    let status = h.get_by_label_contains("3 items selected.");
    assert_eq!(status.accesskit_node().data().live(), Some(Live::Polite));
    for label in ["Feed (1)", "Valve (1)", "Material stream (1)"] {
        h.get_by_label(label);
    }
    assert!(h.query_by_role_and_label(Role::TextInput, "Tag").is_none());

    ctrl_click_unit(&mut h, valve);
    h.get_by_label_contains("2 items selected.");
    ctrl_click_unit(&mut h, valve);
    assert_eq!(h.state().editor().selection, Some(Selection::Unit(valve)));
    h.get_by_label_contains("3 items selected.");
    select_all_on_canvas(&mut h);
    h.get_by_label_contains("5 items selected.");
    h.get_by_label("Material stream (2)");
    key(&mut h, Key::Tab);
    assert_eq!(h.state().editor().selection, Some(Selection::Unit(product)));
    h.get_by_role_and_label(Role::TextInput, "Tag");
    key(&mut h, Key::Escape);
    h.get_by_role_and_label(Role::Status, "No canvas selection");

    drag(&mut h, from, to);
    assert_ne!(h.state().editor().viewport.pan, viewport.pan);
    assert!(h.state().editor().fs.unit(feed).is_some());
}

#[test]
fn multi_selection_drag_and_nudges_move_as_one_edit() {
    let mut h = harness(selection_flowsheet(), egui::Theme::Dark);
    let feed = unit_of_kind(&h, UnitKind::Feed);
    let valve = unit_of_kind(&h, UnitKind::Valve);
    let product = unit_of_kind(&h, UnitKind::Product);
    ctrl_click_unit(&mut h, feed);
    ctrl_click_unit(&mut h, valve);
    let before = h.state().editor().layout.clone();
    let from = to_screen(&h, before[&feed]);
    drag(&mut h, from, from + vec2(47.0, 24.0));
    h.get_by_label_contains("2 items selected.");
    let moved = h.state().editor();
    for id in [feed, valve] {
        assert_eq!(moved.layout[&id], before[&id] + vec2(50.0, 20.0));
    }
    assert_eq!(moved.layout[&product], before[&product]);
    key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
    assert_eq!(h.state().editor().layout, before);

    key(&mut h, Key::ArrowUp);
    let moved = h.state().editor();
    for id in [feed, valve] {
        assert_eq!(moved.layout[&id], before[&id] - vec2(0.0, 10.0));
    }
    assert_eq!(moved.layout[&product], before[&product]);
    key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
    assert_eq!(h.state().editor().layout, before);
}

#[test]
fn multi_selection_delete_reviews_each_stream_and_undo_restores_group() {
    use egui::accesskit::Role;

    let mut h = harness(selection_flowsheet(), egui::Theme::Light);
    let feed = unit_of_kind(&h, UnitKind::Feed);
    let valve = unit_of_kind(&h, UnitKind::Valve);
    ctrl_click_unit(&mut h, feed);
    ctrl_click_unit(&mut h, valve);
    let layout = h.state().editor().layout.clone();
    let streams: Vec<_> = h
        .state()
        .editor()
        .fs
        .streams()
        .map(|stream| stream.id)
        .collect();
    for confirm in [false, true] {
        key(&mut h, Key::Delete);
        let dialog = h.get_by_role_and_label(Role::Dialog, "Delete selection");
        dialog.get_by_label("Delete 2 selected items?");
        dialog.get_by_label("Streams to delete");
        for id in &streams {
            dialog.get_by_label(&format!("S{}", id.0));
        }
        assert_eq!(h.state().editor().fs.units().count(), 3);
        assert!(
            dialog
                .get_by_role_and_label(Role::Button, "Cancel")
                .is_focused()
        );
        dialog
            .get_by_role_and_label(Role::Button, if confirm { "Delete" } else { "Cancel" })
            .click();
        h.run();
    }
    let ed = h.state().editor();
    assert_eq!(ed.fs.units().count(), 1);
    assert_eq!(ed.fs.streams().count(), 0);
    key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
    let ed = h.state().editor();
    assert_eq!(ed.layout, layout);
    assert_eq!(
        ed.fs.streams().map(|stream| stream.id).collect::<Vec<_>>(),
        streams
    );
}

#[test]
fn multi_selection_arranges_from_edit_and_canvas_menus() {
    use egui::accesskit::Role;

    let mut h = harness(selection_flowsheet(), egui::Theme::Light);
    let ids =
        [UnitKind::Feed, UnitKind::Valve, UnitKind::Product].map(|kind| unit_of_kind(&h, kind));
    let before = h.state().editor().layout.clone();
    select_all_on_canvas(&mut h);
    for (index, (command, horizontal, expected)) in [
        ("Align left", true, [110.0, 100.0, 110.0]),
        ("Align centre", true, [310.0, 310.0, 310.0]),
        ("Align right", true, [500.0, 520.0, 500.0]),
        ("Align top", false, [120.0, 120.0, 120.0]),
        ("Align middle", false, [250.0, 250.0, 250.0]),
        ("Align bottom", false, [380.0, 390.0, 380.0]),
        ("Distribute horizontally", true, [110.0, 310.0, 500.0]),
        ("Distribute vertically", false, [120.0, 250.0, 380.0]),
    ]
    .into_iter()
    .enumerate()
    {
        if index % 2 == 0 {
            open_menu_path(&mut h, &["Edit", "Arrange"]);
        } else {
            let center = to_screen(&h, before[&ids[1]]);
            right_click_at(&mut h, center);
            let menu = h.get_by_role_and_label(Role::Menu, "Selection context menu");
            menu.get_by_role_and_label(Role::MenuItem, "Arrange")
                .focus();
            h.run();
            key(&mut h, Key::ArrowRight);
        }
        let row = h.get_by_role_and_label(Role::MenuItem, command);
        row.click();
        h.run();
        for (id, value) in ids.into_iter().zip(expected) {
            assert_eq!(
                h.state().editor().layout[&id],
                if horizontal {
                    egui::pos2(value, before[&id].y)
                } else {
                    egui::pos2(before[&id].x, value)
                },
                "{command}"
            );
        }
        key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
        assert_eq!(h.state().editor().layout, before, "{command}");
    }
}

#[test]
fn keyboard_equipment_list_toggles_a_subset_and_arranges_it_in_one_edit() {
    use egui::accesskit::{Live, Role};
    use egui_kittest::kittest::NodeT;

    let mut h = harness(selection_flowsheet(), egui::Theme::Light);
    let feed = unit_of_kind(&h, UnitKind::Feed);
    let valve = unit_of_kind(&h, UnitKind::Valve);
    let product = unit_of_kind(&h, UnitKind::Product);
    let before = h.state().editor().layout.clone();
    open_canvas_command(&mut h, "Equipment and streams…");
    h.get_by_label("Select multiple items").focus();
    h.run();
    key(&mut h, Key::Space);
    key(&mut h, Key::Tab);
    assert!(
        h.get_by_role_and_label(Role::ListBoxOption, "Feed 1 (Feed)")
            .is_focused()
    );
    key(&mut h, Key::Enter);
    key(&mut h, Key::ArrowDown);
    key(&mut h, Key::ArrowDown);
    assert!(
        h.get_by_role_and_label(Role::ListBoxOption, "Product 1 (Product)")
            .is_focused()
    );
    key(&mut h, Key::Enter);
    assert_eq!(
        h.get_by_role_and_label(Role::Status, "2 items selected. Feed 1, Product 1")
            .accesskit_node()
            .data()
            .live(),
        Some(Live::Polite)
    );
    key(&mut h, Key::Enter);
    h.get_by_role_and_label(Role::Status, "1 item selected. Feed 1");
    key(&mut h, Key::Enter);
    h.get_by_label("Apply selection").focus();
    h.run();
    key(&mut h, Key::Enter);
    h.get_by_role_and_label(Role::Status, "2 items selected. Feed 1, Product 1");

    h.get_by_role_and_label(Role::MenuItem, "Edit").focus();
    h.run();
    key(&mut h, Key::Enter);
    h.get_by_role_and_label(Role::MenuItem, "Arrange").focus();
    h.run();
    key(&mut h, Key::ArrowRight);
    h.get_by_role_and_label(Role::MenuItem, "Align centre")
        .focus();
    h.run();
    key(&mut h, Key::Enter);
    let layout = &h.state().editor().layout;
    assert_eq!(layout[&feed].x, layout[&product].x);
    assert_eq!(layout[&valve], before[&valve]);
    key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
    assert_eq!(h.state().editor().layout, before);
}

#[test]
fn multi_selection_roster_arranges_and_removes_members_with_keyboard_focus() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let mut app = selection_flowsheet();
    app.editor_mut()
        .add_unit_at(UnitKind::Feed, egui::pos2(350.0, 100.0));
    app.editor_mut().select(None);
    let mut h = harness(app, egui::Theme::Light);
    let feeds: Vec<_> = h
        .state()
        .editor()
        .fs
        .units()
        .filter(|unit| unit.kind == UnitKind::Feed)
        .map(|unit| (unit.id, format!("Remove {} from selection", unit.name)))
        .collect();
    for (id, _) in &feeds {
        ctrl_click_unit(&mut h, *id);
    }
    h.get_by_label_contains("2 items selected.");
    for (_, label) in &feeds {
        h.get_by_role_and_label(Role::Button, label.as_str());
    }
    h.get_by_role_and_label(Role::Button, "Arrange").focus();
    h.run();
    key(&mut h, Key::Enter);
    let distribute = h.get_by_role_and_label(Role::MenuItem, "Distribute horizontally");
    assert_eq!(
        distribute.accesskit_node().data().description(),
        Some("Select at least 3 units on the canvas.")
    );
    h.get_by_role_and_label(Role::MenuItem, "Align centre")
        .click();
    h.run();
    let ed = h.state().editor();
    assert_eq!(ed.layout[&feeds[0].0].x, ed.layout[&feeds[1].0].x);

    h.get_by_role_and_label(Role::Button, feeds[0].1.as_str())
        .focus();
    h.run();
    key(&mut h, Key::Enter);
    assert_eq!(
        h.state().editor().selection,
        Some(Selection::Unit(feeds[1].0))
    );
    assert!(
        h.get_by_role_and_label(Role::Button, "Inspector actions")
            .is_focused()
    );

    select_all_on_canvas(&mut h);
    h.get_by_label_contains("6 items selected.");
    let stream_rows: Vec<_> = h
        .state()
        .editor()
        .fs
        .streams()
        .map(|stream| format!("Remove {} from selection", stream.name))
        .collect();
    for label in &stream_rows {
        h.get_by_role_and_label(Role::Button, label.as_str());
    }
    h.get_by_role_and_label(Role::Button, stream_rows[0].as_str())
        .focus();
    h.run();
    key(&mut h, Key::Space);
    h.get_by_label_contains("5 items selected.");
    assert!(
        h.get_by_role_and_label(Role::Button, stream_rows[1].as_str())
            .is_focused()
    );
    assert_eq!(h.state().editor().fs.streams().count(), 2);
}

#[test]
fn multi_selection_clipboard_preserves_layout_and_internal_connections() {
    use egui::accesskit::Role;

    let mut h = harness(selection_flowsheet(), egui::Theme::Light);
    let feed = unit_of_kind(&h, UnitKind::Feed);
    let valve = unit_of_kind(&h, UnitKind::Valve);
    ctrl_click_unit(&mut h, feed);
    ctrl_click_unit(&mut h, valve);
    let original = h.state().editor().layout.clone();

    h.event(Event::Copy);
    h.step();
    assert!(h.output().platform_output.commands.iter().any(|command| {
        matches!(command, egui::OutputCommand::CopyText(text) if text == "2 units")
    }));
    h.event(Event::Paste("2 units".into()));
    h.run();
    h.get_by_label_contains("2 items selected.");
    let ed = h.state().editor();
    assert_eq!(ed.fs.units().count(), 5);
    assert_eq!(ed.fs.streams().count(), 3);
    let copy = ed
        .fs
        .streams()
        .find(|stream| !original.contains_key(&stream.from.unit))
        .unwrap();
    assert_eq!(
        ed.layout[&copy.to.unit] - ed.layout[&copy.from.unit],
        original[&valve] - original[&feed]
    );
    assert!(ed.fs.stream_at(PortRef::new(copy.to.unit, 1)).is_none());

    key_with_modifiers(&mut h, Key::D, Modifiers::COMMAND);
    assert_eq!(h.state().editor().fs.units().count(), 7);
    assert_eq!(h.state().editor().fs.streams().count(), 4);
    key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
    assert_eq!(h.state().editor().fs.units().count(), 5);
    key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
    assert_eq!(h.state().editor().layout, original);

    ctrl_click_unit(&mut h, feed);
    ctrl_click_unit(&mut h, valve);
    h.get_by_role_and_label(Role::Button, "Cut selection")
        .click();
    h.run();
    assert_eq!(h.state().editor().fs.units().count(), 1);
    key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
    assert_eq!(h.state().editor().layout, original);
    assert_eq!(h.state().editor().fs.streams().count(), 2);
}

#[test]
fn multi_selection_grips_and_inspector_actions_follow_all_themes() {
    use egui::{Shape, accesskit::Role};

    let mut h = harness(selection_flowsheet(), egui::Theme::Light);
    let feed = unit_of_kind(&h, UnitKind::Feed);
    let valve = unit_of_kind(&h, UnitKind::Valve);
    ctrl_click_unit(&mut h, feed);
    ctrl_click_unit(&mut h, valve);
    for theme in [
        "Light Classic",
        "Dark Classic",
        "Blueprint",
        "Drafting Paper",
        "High Contrast",
    ] {
        open_menu_path(&mut h, &["View", "Theme"]);
        h.get_by_role_and_label(Role::MenuItemRadio, theme).click();
        h.run();
        h.get_by_label_contains("2 items selected.");
        for action in [
            "Cut selection",
            "Copy selection",
            "Duplicate selection",
            "Delete selection",
        ] {
            h.get_by_role_and_label(Role::Button, action);
        }
        let ed = h.state().editor();
        let theme_ink = h.ctx.global_style().visuals.selection.stroke.color;
        for id in [feed, valve] {
            let center = to_screen(&h, ed.layout[&id]);
            assert!(
                h.output().shapes.iter().any(|entry| {
                    entry.clip_rect == ed.canvas_rect
                        && matches!(&entry.shape, Shape::Rect(rect)
                    if rect.rect.center() == center && rect.rect.size() == Vec2::splat(7.0)
                    && rect.fill == theme_ink)
                }),
                "{theme}"
            );
        }
    }
}

#[test]
fn snapshot_multi_selection_light() {
    let mut h = harness(selection_flowsheet(), egui::Theme::Light);
    let feed = unit_of_kind(&h, UnitKind::Feed);
    let valve = unit_of_kind(&h, UnitKind::Valve);
    ctrl_click_unit(&mut h, feed);
    ctrl_click_unit(&mut h, valve);
    check_snapshot(&mut h, "multi_selection_light");
}

fn right_click_at(h: &mut Harness<FlowsheetApp>, pos: Pos2) {
    h.event(Event::PointerMoved(pos));
    h.step();
    for pressed in [true, false] {
        h.event(Event::PointerButton {
            pos,
            button: PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        h.step();
    }
    h.run();
}

#[test]
fn canvas_context_menus_select_objects_and_run_shared_commands() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Dark);
    let cooler = unit_of_kind(&h, UnitKind::Cooler);
    let ed = h.state().editor();
    let stream = ed.fs.stream_at(PortRef::new(cooler, 0)).unwrap().id;
    h.get_by_label("Inspector").click();
    h.get_by_label("Results").click();
    h.run();

    // Panel toggles change the viewport's framing.
    let center = to_screen(&h, h.state().editor().layout[&cooler]);
    right_click_at(&mut h, center);
    assert_eq!(h.state().editor().selection, Some(Selection::Unit(cooler)));
    let menu = h.get_by_role_and_label(Role::Menu, "Unit context menu");
    for label in [
        "Connect…",
        "Show in stream table",
        "Cut",
        "Copy",
        "Duplicate",
    ] {
        menu.get_by_role_and_label(Role::MenuItem, label);
    }
    for (label, key) in [
        ("Open inspector", Key::Enter),
        ("Rename tag…", Key::F2),
        ("Delete", Key::Delete),
    ] {
        let expected = h
            .ctx
            .format_shortcut(&egui::KeyboardShortcut::new(Modifiers::NONE, key));
        let row = menu.get_by_role_and_label(Role::MenuItem, label);
        assert_eq!(
            row.accesskit_node().data().keyboard_shortcut(),
            Some(expected.as_str())
        );
    }
    assert!(menu.query_by_label("Rotate").is_none());
    key(&mut h, Key::Escape);

    key_with_modifiers(&mut h, Key::F10, Modifiers::SHIFT);
    assert!(
        h.get_by_role_and_label(Role::MenuItem, "Open inspector")
            .is_focused()
    );
    key(&mut h, Key::Enter);
    h.get_by_role_and_label(Role::TextInput, "Tag");
    assert!(h.get_by_label("Inspector actions").is_focused());

    h.get_by_label("Inspector").click();
    h.run();
    let ed = h.state().editor();
    let source = ed.fs.stream(stream).unwrap().from;
    let kind = ed.fs.unit(source.unit).unwrap().kind;
    let route = stream_route(
        port_pos(kind, ed.layout[&source.unit], source.port),
        port_exit(kind, source.port),
        port_pos(UnitKind::Cooler, ed.layout[&cooler], 0),
    );
    let on_line = to_screen(&h, route[0].lerp(route[1], 0.25));
    right_click_at(&mut h, on_line);
    assert_eq!(
        h.state().editor().selection,
        Some(Selection::Stream(stream))
    );
    let menu = h.get_by_role_and_label(Role::Menu, "Stream context menu");
    menu.get_by_role_and_label(Role::MenuItem, "Rename tag…")
        .click();
    h.run();
    h.get_by_role_and_label(Role::Dialog, "Rename tag");
    key(&mut h, Key::Escape);
    right_click_at(&mut h, on_line);
    let menu = h.get_by_role_and_label(Role::Menu, "Stream context menu");
    menu.get_by_role_and_label(Role::MenuItem, "Open inspector")
        .click();
    h.run();
    h.get_by_role_and_label(Role::TextInput, "Stream");

    h.get_by_role_and_label(Role::Pane, "Flowsheet canvas")
        .focus();
    h.run();
    key(&mut h, Key::Menu);
    let menu = h.get_by_role_and_label(Role::Menu, "Stream context menu");
    menu.get_by_role_and_label(Role::MenuItem, "Show in stream table")
        .click();
    h.run();
    h.get_by_role_and_label(Role::Grid, "Stream results");
    assert_eq!(
        h.state().editor().selection,
        Some(Selection::Stream(stream))
    );

    h.get_by_role_and_label(Role::Pane, "Flowsheet canvas")
        .focus();
    h.run();
    key(&mut h, Key::Menu);
    h.get_by_role_and_label(Role::MenuItem, "Delete").click();
    h.run();
    assert!(h.state().editor().fs.stream(stream).is_none());
    key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
    assert!(h.state().editor().fs.stream(stream).is_some());
}

#[test]
fn empty_canvas_context_menu_places_pasted_and_new_units_at_the_anchor() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use thermo_desktop::view::snap;

    let mut h = harness(FlowsheetApp::default(), egui::Theme::Light);
    let at = h.state().editor().canvas_rect.center();
    let world_at = |h: &Harness<FlowsheetApp>, at| {
        let ed = h.state().editor();
        snap(ed.viewport.to_world(ed.canvas_rect, at))
    };
    let first = world_at(&h, at);
    right_click_at(&mut h, at);
    let menu = h.get_by_role_and_label(Role::Menu, "Canvas context menu");
    menu.get_by_role_and_label(Role::MenuItem, "Fit view");
    menu.get_by_role_and_label(Role::MenuItem, "Stream overlay");
    let paste = menu.get_by_role_and_label(Role::MenuItem, "Paste");
    assert!(paste.accesskit_node().is_disabled());
    assert_eq!(
        paste.accesskit_node().data().description(),
        Some("Copy or cut a unit first.")
    );
    for label in ["Add unit here", "Streams"] {
        h.get_by_role_and_label(Role::MenuItem, label).focus();
        h.run();
        key(&mut h, Key::ArrowRight);
    }
    assert!(h.get_by_role_and_label(Role::MenuItem, "Feed").is_focused());
    key(&mut h, Key::Enter);
    let feed = unit_of_kind(&h, UnitKind::Feed);
    assert_eq!(h.state().editor().layout[&feed], first);
    h.get_by_role_and_label(Role::Button, "Recent Feed");

    let feed_at = to_screen(&h, first);
    right_click_at(&mut h, feed_at);
    h.get_by_role_and_label(Role::MenuItem, "Copy").click();
    h.run();
    let second_at = feed_at + vec2(130.0, -70.0);
    let second = world_at(&h, second_at);
    right_click_at(&mut h, second_at);
    assert_eq!(h.state().editor().selection, None);
    h.get_by_role_and_label(Role::MenuItem, "Paste").click();
    h.run();
    let ed = h.state().editor();
    let Some(Selection::Unit(pasted)) = ed.selection else {
        panic!("pasted unit not selected")
    };
    assert_ne!(pasted, feed);
    assert_eq!(ed.layout[&pasted], second);
    key(&mut h, Key::Slash);
    assert!(
        h.get_by_role_and_label(Role::TextInput, "Filter units")
            .is_focused()
    );
}

#[test]
fn canvas_menu_and_travel_work_at_comfortable_density_and_150_percent_scale() {
    use egui::accesskit::Role;
    use thermo_desktop::view::SNAP;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Light);
    open_preferences(&mut h);
    choose_preference(&mut h, "Density", "Comfortable");
    choose_preference(&mut h, "Interface scale", "150 %");
    key(&mut h, Key::Escape);

    h.get_by_role_and_label(Role::Pane, "Flowsheet canvas")
        .focus();
    h.run();
    key(&mut h, Key::Tab);
    let ed = h.state().editor();
    let Some(Selection::Unit(unit)) = ed.selection else {
        panic!("canvas travel did not select a unit");
    };
    let start = ed.layout[&unit];
    key(&mut h, Key::Menu);
    let menu = h.get_by_role_and_label(Role::Menu, "Unit context menu");
    assert!(menu.get_by_label("Open inspector").is_focused());
    assert!(
        h.ctx
            .content_rect()
            .contains_rect(menu.get_by_label("Delete").rect())
    );
    key(&mut h, Key::Escape);

    key(&mut h, Key::ArrowUp);
    assert_eq!(h.state().editor().layout[&unit], start - vec2(0.0, SNAP));
}

#[test]
fn canvas_keyboard_travel_announces_flow_order_and_exits_at_both_ends() {
    use egui::accesskit::{Live, Role};
    use egui_kittest::kittest::NodeT;

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    let product = ed.add_unit_at(UnitKind::Product, egui::pos2(430.0, 130.0));
    let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(130.0, 130.0));
    let stream = ed
        .connect(PortRef::new(feed, 0), PortRef::new(product, 0))
        .unwrap();
    ed.selection = None;
    let labels = [
        (
            Selection::Unit(feed),
            format!("{} (Feed)", ed.fs.unit(feed).unwrap().name),
        ),
        (
            Selection::Unit(product),
            format!("{} (Product)", ed.fs.unit(product).unwrap().name),
        ),
        (
            Selection::Stream(stream),
            format!("S{} (Material stream)", stream.0),
        ),
    ];
    let mut h = harness(app, egui::Theme::Light);
    let canvas_focused = |h: &Harness<FlowsheetApp>| {
        h.get_by_role_and_label(Role::Pane, "Flowsheet canvas")
            .is_focused()
    };
    h.get_by_role_and_label(Role::Pane, "Flowsheet canvas")
        .focus();
    h.run();
    for (selected, label) in &labels {
        key(&mut h, Key::Tab);
        assert!(canvas_focused(&h));
        assert_eq!(h.state().editor().selection, Some(*selected));
        assert_eq!(
            h.get_by_role_and_label(Role::Status, label)
                .accesskit_node()
                .data()
                .live(),
            Some(Live::Polite)
        );
    }
    key(&mut h, Key::Tab);
    assert!(!canvas_focused(&h));
    h.get_by_role_and_label(Role::Pane, "Flowsheet canvas")
        .focus();
    h.run();
    for (selected, _) in labels[..2].iter().rev() {
        key_with_modifiers(&mut h, Key::Tab, Modifiers::SHIFT);
        assert!(canvas_focused(&h));
        assert_eq!(h.state().editor().selection, Some(*selected));
    }
    key_with_modifiers(&mut h, Key::Tab, Modifiers::SHIFT);
    assert!(!canvas_focused(&h));
    h.get_by_role_and_label(Role::Pane, "Flowsheet canvas")
        .focus();
    h.run();
    key(&mut h, Key::Escape);
    assert!(canvas_focused(&h));
    assert_eq!(h.state().editor().selection, None);
    h.get_by_role_and_label(Role::Status, "No canvas selection");
}

#[test]
fn keyboard_inspects_and_deletes_a_stream_with_pointer_outside_canvas() {
    use egui::accesskit::Role;

    let mut app = FlowsheetApp::with_demonstration();
    app.editor_mut().select(None);
    let mut h = harness(app, egui::Theme::Light);
    key(&mut h, Key::F11);
    h.event(Event::PointerMoved(egui::pos2(1.0, 1.0)));
    h.get_by_role_and_label(Role::Pane, "Flowsheet canvas")
        .focus();
    h.run();
    let next_stream = h.state().editor().fs.material_streams().next().unwrap().id;
    for _ in 0..=h.state().editor().fs.units().count() {
        key(&mut h, Key::Tab);
    }
    assert_eq!(
        h.state().editor().selection,
        Some(Selection::Stream(next_stream))
    );
    assert!(
        h.query_by_role_and_label(Role::TextInput, "Stream")
            .is_none()
    );
    key(&mut h, Key::Enter);
    h.get_by_role_and_label(Role::TextInput, "Stream");
    assert!(h.get_by_label("Inspector actions").is_focused());
    key(&mut h, Key::Tab);
    assert_eq!(
        h.state().editor().selection,
        Some(Selection::Stream(next_stream))
    );
    h.get_by_label("Back to canvas").focus();
    h.run();
    key(&mut h, Key::Enter);
    assert!(
        h.get_by_role_and_label(Role::Pane, "Flowsheet canvas")
            .is_focused()
    );
    assert_eq!(
        h.state().editor().selection,
        Some(Selection::Stream(next_stream))
    );
    key(&mut h, Key::Delete);
    assert!(h.state().editor().fs.stream(next_stream).is_none());
}

#[test]
fn keyboard_inspector_round_trip_resumes_travel_from_the_same_unit() {
    use egui::accesskit::Role;

    let mut h = harness(selection_flowsheet(), egui::Theme::Light);
    let valve = unit_of_kind(&h, UnitKind::Valve);
    let product = unit_of_kind(&h, UnitKind::Product);
    h.get_by_role_and_label(Role::Pane, "Flowsheet canvas")
        .focus();
    h.run();
    for _ in 0..2 {
        key(&mut h, Key::Tab);
    }
    key(&mut h, Key::Enter);
    assert!(h.get_by_label("Inspector actions").is_focused());
    key(&mut h, Key::Tab);
    assert_eq!(h.state().editor().selection, Some(Selection::Unit(valve)));
    h.get_by_label("Back to canvas").focus();
    h.run();
    key(&mut h, Key::Enter);
    assert_eq!(h.state().editor().selection, Some(Selection::Unit(valve)));
    key(&mut h, Key::Tab);
    assert_eq!(h.state().editor().selection, Some(Selection::Unit(product)));
}

#[test]
fn canvas_escape_gives_popup_drag_and_selection_priority_over_solve() {
    use egui::accesskit::Role;
    use thermo_desktop::editor::Drag;

    let mut h = harness(
        FlowsheetApp::with_recycle_demonstration(),
        egui::Theme::Dark,
    );
    let unit = h.state().editor().fs.units().next().unwrap().id;
    h.state_mut()
        .editor_mut()
        .select(Some(Selection::Unit(unit)));
    h.get_by_role_and_label(Role::Pane, "Flowsheet canvas")
        .focus();
    h.run();
    key_with_modifiers(&mut h, Key::F10, Modifiers::SHIFT);
    h.get_by_role_and_label(Role::Menu, "Unit context menu");
    h.state_mut().editor_mut().drag = Some(Drag::Panning);
    key(&mut h, Key::Escape);
    assert!(
        h.query_by_role_and_label(Role::Menu, "Unit context menu")
            .is_none()
    );
    assert!(h.state().editor().drag.is_some());
    key(&mut h, Key::Escape);
    assert!(h.state().editor().drag.is_none());
    assert_eq!(h.state().editor().selection, Some(Selection::Unit(unit)));

    let _hold = start_held_solve(&mut h);
    key(&mut h, Key::Escape);
    assert_eq!(h.state().editor().selection, None);
    assert!(h.state().editor().is_solving());
    key(&mut h, Key::Escape);
    assert!(!h.state().editor().is_solving());
    h.get_by_role_and_label(Role::Status, "Solve cancelled.");
}

#[test]
fn held_canvas_nudges_form_one_undo_step_and_taps_stay_separate() {
    use egui::accesskit::Role;
    use thermo_desktop::view::SNAP;

    let mut app = FlowsheetApp::default();
    let original = egui::pos2(200.0, 150.0);
    let unit = app.editor_mut().add_unit_at(UnitKind::Feed, original);
    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_role_and_label(Role::Pane, "Flowsheet canvas")
        .focus();
    h.run();
    let position = |h: &Harness<FlowsheetApp>| h.state().editor().layout[&unit];
    for (pressed, repeat) in [(true, false), (true, true), (true, true), (false, false)] {
        h.event(Event::Key {
            key: Key::ArrowRight,
            physical_key: None,
            pressed,
            repeat,
            modifiers: Modifiers::NONE,
        });
        h.step();
    }
    let after_hold = original + vec2(3.0 * SNAP, 0.0);
    assert_eq!(position(&h), after_hold);
    key_with_modifiers(&mut h, Key::ArrowRight, Modifiers::SHIFT);
    let after_jump = after_hold + vec2(5.0 * SNAP, 0.0);
    assert_eq!(position(&h), after_jump);
    key(&mut h, Key::ArrowRight);
    assert_eq!(position(&h), after_jump + vec2(SNAP, 0.0));
    for target in [after_jump, after_hold, original] {
        key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
        assert_eq!(position(&h), target);
    }
    key_with_modifiers(&mut h, Key::Y, Modifiers::COMMAND);
    assert_eq!(position(&h), after_hold);
    assert!(
        h.get_by_role_and_label(Role::Pane, "Flowsheet canvas")
            .is_focused()
    );
}

#[test]
fn keys_in_project_setup_do_not_edit_the_flowsheet_or_cancel_the_solve() {
    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Dark);
    let cooler = unit_of_kind(&h, UnitKind::Cooler);
    let center = to_screen(&h, h.state().editor().layout[&cooler]);
    click_at(&mut h, center);
    // New switches to setup while the current flowsheet remains available.
    h.get_by_label("New").click();
    h.step();
    h.state_mut().editor_mut().start_solve(None);
    h.step();
    // The background solve can finish during any of these UI steps.
    let active_or_finished =
        |app: &FlowsheetApp| app.editor().is_solving() || app.editor().results.is_some();
    assert!(active_or_finished(h.state()));
    h.event(Event::PointerMoved(center));
    h.step();
    key(&mut h, Key::Delete);
    key(&mut h, Key::Escape);
    let ed = h.state().editor();
    assert!(ed.fs.unit(cooler).is_some(), "Delete went to the canvas");
    assert_eq!(ed.selection, Some(Selection::Unit(cooler)));
    assert!(
        active_or_finished(h.state()),
        "Esc for the dialog cancelled the solve"
    );
    h.state_mut().editor_mut().cancel_solve();
}

#[test]
fn global_shortcuts_do_not_act_behind_project_dialogs() {
    use egui::accesskit::Role;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Dark);
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    assert!(statuses(&mut h).contains(&("V-100".into(), ItemStatus::Solved)));

    let path = std::env::temp_dir().join(format!(
        "thermo-modal-shortcuts-{}.flowsheet.json",
        std::process::id()
    ));
    let valve = unit_of_kind(&h, UnitKind::Valve);
    let ed = h.state_mut().editor_mut();
    ed.save_to(&path).unwrap();
    ed.fs.set_spec(
        valve,
        UnitSpec::Valve {
            pressure: PressureSpec::OutletPressure(Some(2.0e6)),
        },
    );
    assert!(ed.is_modified());
    assert!(ed.solve_blocker().is_none());
    let stale_valve = ("V-100".into(), ItemStatus::Stale);
    let stale_separator = ("D-100".into(), ItemStatus::Stale);
    assert!(statuses(&mut h).contains(&stale_valve));

    h.get_by_label("Open").click();
    h.run();
    let confirm = h.get_by_role_and_label(Role::Dialog, "Unsaved changes");
    assert!(confirm.get_by_label("Cancel").is_focused());
    for label in ["Save", "Discard", "Cancel"] {
        key(&mut h, Key::Tab);
        assert!(
            h.get_by_role_and_label(Role::Dialog, "Unsaved changes")
                .get_by_label(label)
                .is_focused()
        );
    }
    key(&mut h, Key::F5);
    assert!(!h.state().editor().is_solving(), "F5 started a modal solve");
    let current = statuses(&mut h);
    assert!(current.contains(&stale_valve));
    assert!(current.contains(&stale_separator));
    key_with_modifiers(&mut h, Key::S, Modifiers::COMMAND);
    assert!(
        h.state().editor().is_modified(),
        "Ctrl+S saved behind the dialog"
    );
    h.get_by_role_and_label(Role::Dialog, "Unsaved changes");
    key(&mut h, Key::Escape);
    assert!(
        h.query_by_role_and_label(Role::Dialog, "Unsaved changes")
            .is_none()
    );
    assert!(h.get_by_label("Open").is_focused());

    key_with_modifiers(&mut h, Key::S, Modifiers::COMMAND);
    assert!(!h.state().editor().is_modified());
    std::fs::remove_file(&path).unwrap();
    key_with_modifiers(&mut h, Key::N, Modifiers::COMMAND);
    h.get_by_role_and_label(Role::TabPanel, "Properties");
    key(&mut h, Key::F5);
    assert!(!h.state().editor().is_solving(), "F5 started a modal solve");
    assert!(statuses(&mut h).contains(&stale_valve));

    h.get_by_label("methane").click();
    h.run();
    key_with_modifiers(&mut h, Key::N, Modifiers::COMMAND);
    h.get_by_label("Remove methane");
    h.get_by_role_and_label(Role::Tab, "Flowsheet").click();
    h.run();
    h.state_mut().editor_mut().fs.set_spec(
        valve,
        UnitSpec::Valve {
            pressure: PressureSpec::OutletPressure(Some(2.5e6)),
        },
    );
    h.get_by_role_and_label(Role::Tab, "Properties").click();
    h.run();
    h.get_by_label("Remove methane");
    h.get_by_label("Choose property package").click();
    h.run();
    h.get_by_label("PR-BM").click();
    h.run();
    h.get_by_label("Create").click();
    h.run();
    assert!(
        h.get_by_role_and_label(Role::Dialog, "Unsaved changes")
            .get_by_label("Cancel")
            .is_focused()
    );
    assert!(h.state().editor().fs.unit(valve).is_some());
    key(&mut h, Key::Escape);
    assert!(
        h.get_by_role_and_label(Role::Dialog, "New project")
            .get_by_label("Create")
            .is_focused()
    );
    key(&mut h, Key::Escape);
    assert!(
        h.query_by_role_and_label(Role::TabPanel, "Properties")
            .is_none()
    );

    key(&mut h, Key::F5);
    finish_solve(&mut h);
    assert!(statuses(&mut h).contains(&("V-100".into(), ItemStatus::Solved)));
}

#[test]
fn a_package_without_components_does_not_offer_a_composition() {
    let mut app = FlowsheetApp::default();
    app.editor_mut()
        .new_project(flowsheet_project::PackageSelection::zero_interactions(
            flowsheet_project::CubicVariantChoice::PengRobinsonBostonMathias,
            Vec::new(),
            "test",
        ));
    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_label("Feed").click();
    h.run();
    assert!(h.query_by_label("Enter composition").is_none());
    h.get_by_label_contains("no components");
}

#[test]
fn valve_specification_is_edited_from_the_properties_panel() {
    use egui::accesskit::Role;

    let mut app = FlowsheetApp::default();
    let valve = app
        .editor_mut()
        .add_unit_at(UnitKind::Valve, egui::pos2(0.0, 0.0));
    let mut h = harness(app, egui::Theme::Dark);

    h.get_by_label("Enter outlet pressure").focus();
    h.run();
    key(&mut h, Key::Enter);
    assert!(
        h.get_by_role_and_label(Role::SpinButton, "Outlet pressure")
            .is_focused()
    );
    assert_eq!(
        h.state().editor().fs.unit(valve).unwrap().spec,
        UnitSpec::Valve {
            pressure: PressureSpec::OutletPressure(None)
        }
    );
    h.event(Event::Text("123 kPa".into()));
    h.step();
    key(&mut h, Key::Escape);
    assert!(h.get_by_label("Enter outlet pressure").is_focused());
    key(&mut h, Key::Enter);
    type_and_accept(&mut h, "101325 Pa");
    assert_eq!(
        h.state().editor().fs.unit(valve).unwrap().spec,
        UnitSpec::Valve {
            pressure: PressureSpec::OutletPressure(Some(101_325.0))
        }
    );
    assert!(
        h.get_by_role_and_label(Role::SpinButton, "Outlet pressure")
            .is_focused()
    );
    key(&mut h, Key::Tab);
    assert!(h.get_by_label("Clear outlet pressure").is_focused());
    key_with_modifiers(&mut h, Key::Tab, Modifiers::SHIFT);
    assert!(
        h.get_by_role_and_label(Role::SpinButton, "Outlet pressure")
            .is_focused()
    );
    key(&mut h, Key::Tab);
    key(&mut h, Key::Enter);
    h.get_by_label("Enter outlet pressure");

    h.get_by_label("Pressure drop").click();
    h.run();
    assert_eq!(
        h.state().editor().fs.unit(valve).unwrap().spec,
        UnitSpec::Valve {
            pressure: PressureSpec::PressureDrop(None)
        }
    );
}

#[test]
fn splitter_rejects_bad_drafts_and_commits_a_localized_fraction_once() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_project::DisplayUnitSet;

    for (basis, invalid, range, theme, preset) in [
        (
            DisplayUnitSet::ProcessMetric,
            "120%",
            "0 % to 100 %",
            egui::Theme::Light,
            "LightClassic",
        ),
        (
            DisplayUnitSet::Si,
            "1,2",
            "0 to 1",
            egui::Theme::Dark,
            "DarkClassic",
        ),
        (
            DisplayUnitSet::ProcessMetric,
            "120%",
            "0 % to 100 %",
            egui::Theme::Dark,
            "Blueprint",
        ),
        (
            DisplayUnitSet::Si,
            "1,2",
            "0 to 1",
            egui::Theme::Light,
            "DraftingPaper",
        ),
        (
            DisplayUnitSet::ProcessMetric,
            "120%",
            "0 % to 100 %",
            egui::Theme::Dark,
            "HighContrast",
        ),
    ] {
        let mut app = FlowsheetApp::default();
        let ed = app.editor_mut();
        ed.units = basis;
        let splitter = ed.add_unit_at(UnitKind::Splitter, Pos2::ZERO);
        let original = UnitSpec::Splitter {
            fraction_to_first: Some(0.25425),
        };
        assert!(ed.fs.set_spec(splitter, original.clone()));
        let storage = LayoutStorage(BTreeMap::from([("desktop_theme_v1".into(), preset.into())]));
        let mut h = harness(app.with_saved_workspace_layout(Some(&storage)), theme);
        open_units_preferences(&mut h);
        choose_preference(&mut h, "Decimal separator", "Comma (,)");
        key(&mut h, Key::Escape);

        let label = "Fraction to out 1";
        let shown = if basis == DisplayUnitSet::Si {
            "0,25425"
        } else {
            "25,425"
        };
        let reading = |h: &Harness<FlowsheetApp>| {
            h.get_by_role_and_label(Role::SpinButton, label)
                .accesskit_node()
                .data()
                .value()
                .map(str::to_owned)
        };
        assert_eq!(reading(&h).as_deref(), Some(shown));
        let revision = h.state().editor().fs.revision();
        h.get_by_role_and_label(Role::SpinButton, label).focus();
        h.run();
        assert_eq!(reading(&h).as_deref(), Some(shown));
        for keypress in [Key::Enter, Key::Escape] {
            key(&mut h, keypress);
            assert!(
                h.get_by_role_and_label(Role::SpinButton, label)
                    .is_focused()
            );
            assert_eq!(reading(&h).as_deref(), Some(shown));
            assert_eq!(h.state().editor().fs.revision(), revision);
        }
        for (text, error) in [
            (invalid, format!("Enter a value from {range}.")),
            ("40 kPa", "Enter a fraction or percentage.".into()),
        ] {
            key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
            type_and_accept(&mut h, text);
            h.get_by_label(&error);
            assert_eq!(h.state().editor().fs.unit(splitter).unwrap().spec, original);
        }
        key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
        h.event(Event::Text("62,5 %".into()));
        h.run();
        assert_eq!(h.state().editor().fs.unit(splitter).unwrap().spec, original);
        key(&mut h, Key::Enter);
        assert_eq!(
            h.state().editor().fs.unit(splitter).unwrap().spec,
            UnitSpec::Splitter {
                fraction_to_first: Some(0.625)
            }
        );
        key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
        assert_eq!(h.state().editor().fs.unit(splitter).unwrap().spec, original);
        h.get_by_label("Clear fraction to out 1").focus();
        h.run();
        h.state_mut().editor_mut().fs.set_spec(
            splitter,
            UnitSpec::Splitter {
                fraction_to_first: Some(1e-20),
            },
        );
        h.run();
        let trace = if basis == DisplayUnitSet::Si {
            "1e-20"
        } else {
            "1e-18"
        };
        assert_eq!(reading(&h).as_deref(), Some(trace));
        h.get_by_role_and_label(Role::SpinButton, label).focus();
        h.run();
        assert_eq!(reading(&h).as_deref(), Some(trace));
    }
}

#[test]
fn valve_draft_leaves_auto_solve_blocked_until_acceptance() {
    use egui::accesskit::Role;

    let mut app = FlowsheetApp::with_demonstration();
    let ed = app.editor_mut();
    let valve = ed
        .fs
        .units()
        .find(|unit| unit.kind == UnitKind::Valve)
        .unwrap();
    let id = valve.id;
    let UnitSpec::Valve {
        pressure: PressureSpec::OutletPressure(Some(pressure)),
    } = valve.spec
    else {
        panic!("expected outlet pressure")
    };
    let unset = UnitSpec::Valve {
        pressure: PressureSpec::OutletPressure(None),
    };
    assert!(ed.fs.set_spec(id, unset.clone()));
    ed.select(Some(Selection::Unit(id)));
    ed.auto_solve = true;
    let mut h = harness(app, egui::Theme::Dark);
    let original_revision = h.state().editor().fs.revision();

    for leave in [Key::Escape, Key::Tab, Key::Enter] {
        h.get_by_role_and_label(Role::Button, "Enter outlet pressure")
            .click_accesskit();
        h.run();
        assert!(
            h.get_by_role_and_label(Role::SpinButton, "Outlet pressure")
                .is_focused()
        );
        assert_eq!(h.state().editor().fs.revision(), original_revision);
        assert!(!h.state().editor().is_solving());
        assert!(h.state().editor().results.is_none());
        key(&mut h, leave);
        h.get_by_role_and_label(Role::Button, "Enter outlet pressure");
        assert_eq!(h.state().editor().fs.unit(id).unwrap().spec, unset);
    }
    h.get_by_role_and_label(Role::Button, "Enter outlet pressure")
        .click_accesskit();
    h.run();
    h.event(Event::Text(format!("{pressure} Pa")));
    h.run();
    assert_eq!(h.state().editor().fs.revision(), original_revision);
    assert!(!h.state().editor().is_solving());
    key(&mut h, Key::Enter);
    finish_solve(&mut h);
    assert!(h.state().editor().results.is_some());
    key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
    assert_eq!(h.state().editor().fs.unit(id).unwrap().spec, unset);
    assert!(!h.state().editor().can_undo());
}

#[test]
fn inspector_renames_trim_tags_and_reject_blank_equipment_and_energy_names() {
    use egui::accesskit::Role;

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    let source = ed.add_unit_at(UnitKind::EnergySource, Pos2::ZERO);
    let sink = ed.add_unit_at(UnitKind::EnergySink, egui::pos2(150.0, 0.0));
    let energy = ed
        .fs
        .connect(PortRef::new(source, 0), PortRef::new(sink, 0))
        .unwrap();
    let mut h = harness(app, egui::Theme::Light);
    for (selection, label) in [
        (Selection::Unit(source), "Tag"),
        (Selection::Stream(energy), "Stream"),
    ] {
        h.state_mut().editor_mut().select(Some(selection));
        h.run();
        let name = |h: &Harness<FlowsheetApp>| {
            let fs = &h.state().editor().fs;
            match selection {
                Selection::Unit(id) => fs.unit(id).unwrap().name.clone(),
                Selection::Stream(id) => fs.stream(id).unwrap().name.clone(),
            }
        };
        let original = name(&h);
        for blank in ["", "   "] {
            h.get_by_role_and_label(Role::TextInput, label).focus();
            h.run();
            key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
            key(&mut h, Key::Backspace);
            if !blank.is_empty() {
                h.event(Event::Text(blank.into()));
                h.run();
            }
            key(&mut h, Key::Tab);
            h.get_by_label("Enter a tag.");
            assert_eq!(name(&h), original);
        }
        h.get_by_role_and_label(Role::TextInput, label).focus();
        h.run();
        key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
        type_and_accept(&mut h, "   Supply A   ");
        assert_eq!(name(&h), "Supply A");
        key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
        assert_eq!(name(&h), original);
    }
}

#[test]
fn rejected_port_counts_link_to_the_connected_stream_with_results_hidden() {
    use egui::accesskit::Role;
    use flowsheet_core::units::columns::DistillationColumnSpec;
    use flowsheet_core::units::heat_transport::MultiStreamExchangerSpec;
    use flowsheet_core::units::{ColumnSpec, HeatTransportSpec};

    for (kind, label, port_label, smaller, larger) in [
        (UnitKind::DistillationColumn, "Feeds", "feed 2", 1.0, 3.0),
        (UnitKind::MultiStreamExchanger, "Passes", "in 3", 2.0, 4.0),
    ] {
        let mut app = FlowsheetApp::default();
        let ed = app.editor_mut();
        let feed = ed.add_unit_at(UnitKind::Feed, Pos2::ZERO);
        let id = ed.add_unit_at(kind, egui::pos2(180.0, 0.0));
        let original = if kind == UnitKind::DistillationColumn {
            UnitSpec::Columns(ColumnSpec::Distillation(DistillationColumnSpec {
                feeds: 2,
                ..Default::default()
            }))
        } else {
            let mut spec = MultiStreamExchangerSpec::default();
            spec.passes.resize(3, spec.passes[0]);
            UnitSpec::HeatTransport(HeatTransportSpec::MultiStreamExchanger(spec))
        };
        assert!(ed.fs.set_spec(id, original.clone()));
        let port = ed
            .fs
            .unit(id)
            .unwrap()
            .ports()
            .iter()
            .position(|p| p.label() == port_label)
            .unwrap();
        let endpoint = PortRef::new(id, port);
        let stream = ed.fs.connect(PortRef::new(feed, 0), endpoint).unwrap();
        ed.fs.rename_stream(stream, "Connected feed");
        let mut h = harness(app, egui::Theme::Dark);
        choose_layout(&mut h, "Draw");
        assert!(h.query_by_label("Messages").is_none());
        h.get_by_role_and_label(Role::SpinButton, label)
            .set_value_accesskit(smaller);
        h.run();
        let error = format!("Port {port_label} is connected to {stream} · Connected feed.");
        h.get_by_label(&error);
        assert_eq!(h.state().editor().fs.unit(id).unwrap().spec, original);
        assert_eq!(h.state().editor().fs.stream(stream).unwrap().to, endpoint);
        h.get_by_role_and_label(
            Role::Link,
            &format!("Open stream {stream} · Connected feed"),
        )
        .focus();
        h.run();
        key(&mut h, Key::Enter);
        assert_eq!(
            h.state().editor().selection,
            Some(Selection::Stream(stream))
        );
        h.state_mut().editor_mut().select(Some(Selection::Unit(id)));
        h.run();
        h.get_by_role_and_label(Role::SpinButton, label)
            .set_value_accesskit(larger);
        h.run();
        assert!(h.query_by_label(&error).is_none());
        assert_ne!(h.state().editor().fs.unit(id).unwrap().spec, original);
        key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
        assert_eq!(h.state().editor().fs.unit(id).unwrap().spec, original);
        assert_eq!(h.state().editor().fs.stream(stream).unwrap().to, endpoint);
    }
}

#[test]
fn valve_workflow_at_desktop_sizes_and_larger_text_scale() {
    use egui::accesskit::Role;

    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        for (window, scale) in [
            (WINDOW, 1.0),
            (vec2(800.0, 500.0), 1.0),
            (vec2(800.0, 500.0), 1.25),
        ] {
            let mut h = harness_at_scale(FlowsheetApp::with_demonstration(), theme, window, scale);
            let viewport = h.ctx.content_rect();
            let help = h.get_by_role_and_label(Role::MenuItem, "Help").rect();
            let flowsheet_tab = h.get_by_role_and_label(Role::Tab, "Flowsheet").rect();
            assert!(viewport.contains_rect(help));
            assert!(
                !help.intersects(flowsheet_tab),
                "{help:?}, {flowsheet_tab:?}"
            );
            for label in [
                "File",
                "Fit view",
                "Solve (F5)",
                "Inspector",
                "Palette",
                "Results",
                "Stream table",
            ] {
                let control = h.get_by_label(label).rect();
                assert!(
                    viewport.contains_rect(control),
                    "{theme:?} {window:?} at {scale}: {label} {control:?}"
                );
            }
            let units = dropdown_trigger(&h, "Units:").rect();
            let units_label = h.get_by_role_and_label(Role::Label, "Units:").rect();
            assert!(viewport.contains_rect(units));
            assert!(viewport.contains_rect(units_label));
            assert!((units.center().y - units_label.center().y).abs() <= 1.0);
            assert!(h.query_by_label("Cancel").is_none());

            tab_to_dropdown(&mut h, "Units:");
            key(&mut h, Key::Enter);
            assert!(h.get_by_label("Process metric").is_focused());
            key(&mut h, Key::Escape);
            assert!(dropdown_has_focus(&h, "Units:"));

            let valve = unit_of_kind(&h, UnitKind::Valve);
            let center = to_screen(&h, h.state().editor().layout[&valve]);
            click_at(&mut h, center);
            assert_eq!(h.state().editor().selection, Some(Selection::Unit(valve)));
            check_equipment_sections(&h, UnitKind::Valve);
            let edit_pressure = |h: &mut Harness<FlowsheetApp>, entry: &str, pascals| {
                h.get_by_role_and_label(Role::SpinButton, "Outlet pressure")
                    .scroll_to_me();
                h.run();
                let field = h.get_by_role_and_label(Role::SpinButton, "Outlet pressure");
                assert!(viewport.contains_rect(field.rect()));
                let last_choice = h
                    .get_by_role_and_label(Role::RadioButton, "Pressure drop")
                    .rect();
                assert!(last_choice.bottom() <= field.rect().top());
                click_at(h, field.rect().center());
                key_with_modifiers(h, Key::A, Modifiers::COMMAND);
                h.event(Event::Text(entry.into()));
                key(h, Key::Enter);
                assert_eq!(
                    h.state().editor().fs.unit(valve).unwrap().spec,
                    UnitSpec::Valve {
                        pressure: PressureSpec::OutletPressure(Some(pascals))
                    },
                    "{theme:?} {window:?} at {scale}"
                );
            };
            edit_pressure(&mut h, "20", 2.0e6);
            let solve = |h: &mut Harness<FlowsheetApp>| {
                let center = h.get_by_label("Solve (F5)").rect().center();
                h.event(Event::PointerMoved(center));
                h.step();
                press(h, center, true);
                press(h, center, false);
                finish_solve(h);
            };
            solve(&mut h);
            assert!(statuses(&mut h).contains(&("V-100".into(), ItemStatus::Solved)));
            let flow_unit = h.get_by_label("kmol/h").rect();
            assert!(flow_unit.right() <= viewport.right() - 6.0, "{flow_unit:?}");

            let table = h.get_by_label("Stream table").rect();
            click_at(&mut h, table.center());
            let pressure = "Stream S5 · expand, Pressure, 20.000 bar(a). Current result";
            h.get_by_role_and_label(Role::GridCell, pressure).focus();
            h.run();
            let result = h.get_by_role_and_label(Role::GridCell, pressure);
            assert!(result.is_focused());
            assert!(viewport.contains_rect(result.rect()));

            switch_to_si(&mut h);
            edit_pressure(&mut h, "6000000", 6.0e6);
            assert!(statuses(&mut h).contains(&("V-100".into(), ItemStatus::Stale)));
            h.get_by_role_and_label(
                Role::GridCell,
                "Stream S5 · expand, Pressure, 2.0000e6 Pa(a). Stale result. Recalculation needed",
            );
            solve(&mut h);
            assert!(statuses(&mut h).contains(&("V-100".into(), ItemStatus::Failed)));
            h.get_by_label("✖ Latest flowsheet solve failed. See Messages.");
            let reason = &h.state().editor().failure.as_ref().unwrap().message;
            h.get_by_role_and_label(
                Role::GridCell,
                &format!("Stream S5 · expand, Pressure, No value (Pa(a)). Failed. {reason}"),
            );
            assert_eq!(h.state().editor().selection, Some(Selection::Unit(valve)));
        }
    }
}

#[test]
fn component_splitter_recovery_is_edited_from_the_properties_panel() {
    use flowsheet_core::units::SimpleLogicalSpec;
    use flowsheet_core::units::simple_logical::ComponentSplitterSpec;
    use flowsheet_project::{CubicVariantChoice, PackageSelection};

    let mut app = FlowsheetApp::default();
    app.editor_mut()
        .new_project(PackageSelection::zero_interactions(
            CubicVariantChoice::PengRobinson,
            vec!["methane".into()],
            "single-component UI test; no interactions",
        ));
    let splitter = app
        .editor_mut()
        .add_unit_at(UnitKind::ComponentSplitter, egui::pos2(0.0, 0.0));
    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_label("methane");
    h.get_by_label("Enter methane").click();
    h.run();
    type_and_accept(&mut h, "50 %");
    assert_eq!(
        h.state().editor().fs.unit(splitter).unwrap().spec,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::ComponentSplitter(
            ComponentSplitterSpec {
                overhead_recovery: [("methane".into(), 0.5)].into(),
            }
        ))
    );
}

#[test]
fn logical_stream_specs_and_exchange_use_the_properties_panel() {
    use flowsheet_core::units::SimpleLogicalSpec;
    use flowsheet_core::units::simple_logical::{MultiplierSpec, SelectorSpec};
    use flowsheet_project::{CubicVariantChoice, PackageSelection, Project};

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["methane".into()],
        "single-component UI test",
    ));
    let first = ed.add_unit_at(UnitKind::Feed, egui::pos2(0.0, 0.0));
    let second = ed.add_unit_at(UnitKind::Feed, egui::pos2(0.0, 170.0));
    let scale = ed.add_unit_at(UnitKind::Multiplier, egui::pos2(150.0, 0.0));
    let select = ed.add_unit_at(UnitKind::Selector, egui::pos2(320.0, 0.0));
    let product = ed.add_unit_at(UnitKind::Product, egui::pos2(480.0, 0.0));
    for (feed, flow) in [(first, 2.0), (second, 3.0)] {
        ed.fs.set_spec(
            feed,
            UnitSpec::Feed {
                temperature_k: Some(330.0),
                pressure_pa: Some(2e6),
                molar_flow_mol_s: Some(flow),
            },
        );
        ed.feeds.insert(feed, vec![1.0]);
    }
    for (from, out, to, inlet) in [
        (first, 0, scale, 0),
        (scale, 1, select, 1),
        (second, 0, select, 2),
        (select, 0, product, 0),
    ] {
        ed.fs
            .connect(PortRef::new(from, out), PortRef::new(to, inlet))
            .unwrap();
    }
    let project = ed.to_project().unwrap();
    ed.load_project(Project::from_json(&project.to_json().unwrap()).unwrap());
    ed.selection = Some(Selection::Unit(scale));
    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_label("Enter flow factor").click();
    h.run();
    type_and_accept(&mut h, "1");
    assert_eq!(
        h.state().editor().fs.unit(scale).unwrap().spec,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::Multiplier(MultiplierSpec {
            factor: Some(1.0)
        })),
    );
    h.state_mut().editor_mut().selection = Some(Selection::Unit(select));
    h.run();
    h.get_by_label("Selected inlet").click();
    h.run();
    h.get_by_label("Inlet 2").click();
    h.run();
    assert_eq!(
        h.state().editor().fs.unit(select).unwrap().spec,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::Selector(SelectorSpec {
            inlets: 2,
            selected_inlet: Some(2),
        })),
    );
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    h.get_by_label("External material (+ into unit)");
    h.get_by_label("Enthalpy carried by material");
    let r = h.state().editor().results.as_ref().unwrap();
    let exchange = r.units[&select].material_exchange.as_ref().unwrap();
    assert_eq!(exchange.component_flows_mol_s, [-2.0]);
}

#[test]
fn stream_cutter_palette_destination_and_solve() {
    use flowsheet_core::units::SimpleLogicalSpec;
    use flowsheet_core::units::simple_logical::{CutterDestination, StreamCutterSpec};
    use flowsheet_project::{PackageChoice, PackageSelection};

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(PackageSelection::zero_interactions(
        PackageChoice::PengRobinson,
        vec!["methane".into()],
        "single-component cutter UI test",
    ));
    let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(-180.0, 0.0));
    let product = ed.add_unit_at(UnitKind::Product, egui::pos2(180.0, 0.0));
    ed.fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(410.0),
            pressure_pa: Some(4e6),
            molar_flow_mol_s: Some(2.0),
        },
    );
    ed.feeds.insert(feed, vec![1.0]);
    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_label("Stream cutter").scroll_to_me();
    h.run();
    h.get_by_label("Stream cutter").click();
    h.run();
    let cutter = unit_of_kind(&h, UnitKind::StreamCutter);
    h.get_by_label("Destination package").click();
    h.run();
    h.get_by_label("Alternate (PR-BM)").click();
    h.run();
    let ed = h.state_mut().editor_mut();
    assert_eq!(
        ed.fs.unit(cutter).unwrap().spec,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::StreamCutter(StreamCutterSpec {
            destination: Some(CutterDestination::Alternate)
        }),)
    );
    ed.connect(PortRef::new(feed, 0), PortRef::new(cutter, 0))
        .unwrap();
    let outlet = ed
        .connect(PortRef::new(cutter, 1), PortRef::new(product, 0))
        .unwrap();
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    let results = h.state().editor().results.as_ref().unwrap();
    assert_ne!(
        results.streams[&outlet].provenance.as_ref().unwrap().model,
        results.provenance.model
    );
}

#[test]
fn scope_default_destination_and_first_library_id() {
    use egui::accesskit::Role;
    use flowsheet_core::units::{
        SimpleLogicalSpec,
        simple_logical::{CutterDestination, StreamCutterSpec},
    };
    use flowsheet_project::{PackageChoice, PackageId, PackageSelection, Project};
    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(PackageSelection::zero_interactions(
        PackageChoice::SoaveRedlichKwong,
        vec!["methane".into()],
        "Single component",
    ));
    let cutter = ed.add_unit_at(UnitKind::StreamCutter, egui::Pos2::ZERO);
    ed.fs.set_spec(
        cutter,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::StreamCutter(StreamCutterSpec {
            destination: Some(CutterDestination::Project),
        })),
    );
    ed.add_unit_at(UnitKind::StreamCutter, egui::pos2(200., 0.));
    let mut h = harness(app, egui::Theme::Light);
    h.get_by_role_and_label(Role::Tab, "Properties").click();
    h.run();
    select_property_section(&mut h, "Property package");
    h.get_by_role_and_label(
        Role::DisclosureTriangle,
        "Stream cutter package assignments",
    )
    .click_accesskit();
    h.run();
    h.query_by_label_contains(" · Project (SRK)").unwrap();
    h.query_by_label_contains(" · Choose a destination")
        .unwrap();
    h.get_by_role_and_label(Role::DisclosureTriangle, "Package library")
        .click_accesskit();
    h.run();
    dropdown_trigger(&h, "Add package").focus();
    h.run();
    key(&mut h, Key::Enter);
    h.get_by_role_and_label(
        Role::ListBoxOption,
        PackageChoice::PengRobinson.descriptor().display_name,
    )
    .click();
    h.run();
    let project = h.state().editor().to_project().unwrap();
    let reopened = Project::from_json(&project.to_json().unwrap()).unwrap();
    assert_eq!(
        reopened.package_library[&PackageId(2)].selection.variant,
        PackageChoice::PengRobinson
    );
}

#[test]
fn package_library_add_rename_assign_and_remove() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use engineering_desktop_style::theme::ThemePreset;
    use flowsheet_core::units::simple_logical::CutterDestination;
    use flowsheet_project::{PackageChoice, PackageId, PackageSelection, cutter_destination};

    let click = |h: &mut Harness<FlowsheetApp>, role, label: &str| {
        h.get_by_role_and_label(role, label).click();
        h.run();
    };
    let mut app = FlowsheetApp::default();
    app.editor_mut()
        .new_project(PackageSelection::zero_interactions(
            PackageChoice::PengRobinson,
            vec!["methane".into()],
            "Single-component package library UI test",
        ));
    let mut h = harness(app, egui::Theme::Light);
    click(&mut h, Role::Tab, "Properties");
    select_property_section(&mut h, "Property package");
    click(&mut h, Role::DisclosureTriangle, "Package library");
    for model in [
        PackageChoice::PengRobinsonBostonMathias,
        PackageChoice::SoaveRedlichKwong,
    ] {
        dropdown_trigger(&h, "Add package").focus();
        h.run();
        key(&mut h, Key::Enter);
        click(&mut h, Role::ListBoxOption, model.descriptor().display_name);
    }
    h.get_by_role_and_label(Role::TextInput, "Package 2 name")
        .focus();
    h.run();
    h.event(Event::Text("Cold side".into()));
    h.run();

    click(&mut h, Role::Tab, "Flowsheet");
    h.get_by_label("Stream cutter").scroll_to_me();
    h.run();
    h.get_by_label("Stream cutter").click();
    h.run();
    let cutter = unit_of_kind(&h, UnitKind::StreamCutter);
    h.get_by_label("Destination package").click();
    h.run();
    h.get_by_label("Already used by the inlet");
    assert_eq!(h.query_all_by_label("Compatible").count(), 2);
    h.get_by_label("Cold side").click();
    h.run();
    let ed = h.state().editor();
    assert_eq!(
        cutter_destination(&ed.fs.unit(cutter).unwrap().spec),
        Some(CutterDestination::Package(PackageId(2)))
    );

    click(&mut h, Role::Tab, "Properties");
    assert!(
        h.get_by_label("Remove package 2")
            .accesskit_node()
            .is_disabled()
    );
    click(&mut h, Role::Button, "Remove package 3");
    let project = h.state().editor().to_project().unwrap();
    h.get_by_label("Compatible with project default");
    assert_eq!(project.package_library.len(), 1);
    assert_eq!(
        project.package_library[&PackageId(2)].display_name(),
        "Cold side"
    );
    let json = project.to_json().unwrap();
    assert!(json.contains("\"format_version\": 7"));
    let reopened = flowsheet_project::Project::from_json(&json).unwrap();
    assert_eq!(reopened.package_library, project.package_library);
    h.event(Event::PointerGone);
    h.run();
    check_snapshot(&mut h, "package_library_light");

    for theme in ThemePreset::ALL {
        let storage = LayoutStorage(BTreeMap::from([(
            "desktop_theme_v1".into(),
            format!("{theme:?}"),
        )]));
        let mut app = FlowsheetApp::default().with_saved_workspace_layout(Some(&storage));
        app.editor_mut().load_project(reopened.clone());
        let mut themed = harness(app, theme.base());
        click(&mut themed, Role::Tab, "Properties");
        select_property_section(&mut themed, "Property package");
        click(&mut themed, Role::DisclosureTriangle, "Package library");
        dropdown_trigger(&themed, "Add package");
        themed.get_by_role_and_label(Role::TextInput, "Package 2 name");
        assert!(
            themed
                .get_by_label("Remove package 2")
                .accesskit_node()
                .is_disabled()
        );
    }
}

#[test]
fn model_review_preserves_pr_inputs_and_resolves_both_cutter_destinations() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_core::units::SimpleLogicalSpec;
    use flowsheet_core::units::simple_logical::{CutterDestination, StreamCutterSpec};
    use flowsheet_project::{PackageChoice, PackageSelection};

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    let mut package = PackageSelection::zero_interactions(
        PackageChoice::PengRobinson,
        vec!["methane".into(), "ethane".into()],
        "Nonzero interaction values for the model review test",
    );
    package.kij = vec![vec![0.0, 0.02], vec![0.02, 0.0]];
    package.ph_minimum_temperature_k = 200.0;
    package.ph_maximum_temperature_k = 500.0;
    ed.new_project(package.clone());
    let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(-180.0, 0.0));
    let first = ed.add_unit_at(UnitKind::StreamCutter, egui::pos2(-60.0, 0.0));
    let second = ed.add_unit_at(UnitKind::StreamCutter, egui::pos2(60.0, 0.0));
    let product = ed.add_unit_at(UnitKind::Product, egui::pos2(180.0, 0.0));
    ed.fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(410.0),
            pressure_pa: Some(4e6),
            molar_flow_mol_s: Some(2.0),
        },
    );
    ed.feeds.insert(feed, vec![0.8, 0.2]);
    let cutter_spec = |destination| {
        UnitSpec::SimpleLogical(SimpleLogicalSpec::StreamCutter(StreamCutterSpec {
            destination,
        }))
    };
    let alternate = cutter_spec(Some(CutterDestination::Alternate));
    let project = cutter_spec(Some(CutterDestination::Project));
    ed.fs.rename_unit(first, "CUT-TO-ALT");
    ed.fs.rename_unit(second, "CUT-TO-PROJECT");
    ed.fs.set_spec(first, alternate.clone());
    ed.fs.set_spec(second, project.clone());
    ed.fs
        .connect(PortRef::new(feed, 0), PortRef::new(first, 0))
        .unwrap();
    let outlet = ed
        .fs
        .connect(PortRef::new(first, 1), PortRef::new(second, 0))
        .unwrap();
    ed.fs
        .connect(PortRef::new(second, 1), PortRef::new(product, 0))
        .unwrap();
    ed.selection = Some(Selection::Unit(second));
    solve_now(&mut app);
    let before = app.editor().to_project().unwrap();
    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_role_and_label(Role::Tab, "Properties").click();
    h.run();
    review_model(&mut h, "PR-BM");
    h.get_by_label_contains("Keep the kij matrix and its source");
    h.get_by_label("PH search interval · Keep 200–500 K");
    h.get_by_label("CUT-TO-ALT · Alternate (PR-BM) to Alternate (PR)");
    h.get_by_label("CUT-TO-PROJECT · Project (PR) to Project (PR-BM)");
    assert_eq!(h.state().editor().to_project().unwrap(), before);
    h.get_by_label("Apply package change").click();
    h.run();
    let ed = h.state_mut().editor_mut();
    assert_eq!(
        ed.package.as_ref().unwrap(),
        &PackageSelection {
            variant: PackageChoice::PengRobinsonBostonMathias,
            ..package.clone()
        }
    );
    assert_eq!(ed.fs.unit(first).unwrap().spec, alternate);
    assert_eq!(ed.fs.unit(second).unwrap().spec, project);
    assert_eq!(ed.selection, Some(Selection::Unit(second)));
    assert_eq!(ed.results, before.results);
    let fps = ed.fingerprints();
    assert_eq!(
        ed.results
            .as_ref()
            .unwrap()
            .stream_currency(&ed.fs, outlet, &fps),
        flowsheet_project::Currency::Stale
    );
    ed.start_solve(None);
    ed.wait_for_solve();
    assert!(ed.failure.is_none(), "{:?}", ed.failure);
    assert_eq!(
        ed.results.as_ref().unwrap().streams[&outlet]
            .provenance
            .as_ref()
            .unwrap()
            .model,
        before.results.as_ref().unwrap().provenance.model
    );

    review_model(&mut h, "SRK");
    h.get_by_label_contains("CUT-TO-ALT, CUT-TO-PROJECT: property package");
    h.get_by_label("CUT-TO-ALT · Alternate (PR) to unavailable");
    assert!(
        h.get_by_label("Apply package change")
            .accesskit_node()
            .is_disabled()
    );
    h.get_by_label("Cancel").click();
    h.run();

    // Both models support these cutters. A misconfigured destination can be
    // corrected on the flowsheet after applying the model change.
    h.state_mut().editor_mut().fs.set_spec(first, project);
    review_model(&mut h, "PR");
    h.get_by_label(&format!(
        "CUT-TO-ALT: the destination package {} is already used by the inlet",
        package.variant.descriptor().display_name,
    ));
    h.get_by_label_contains("Select the named units on the Flowsheet");
    assert!(
        !h.get_by_label("Apply package change")
            .accesskit_node()
            .is_disabled()
    );
    h.get_by_label("Apply package change").click();
    h.run();
    let ed = h.state_mut().editor_mut();
    assert_eq!(ed.package.as_ref(), Some(&package));
    ed.start_solve(None);
    ed.wait_for_solve();
    assert_eq!(ed.failure.as_ref().and_then(|f| f.unit), Some(first));
}

fn review_model(h: &mut Harness<FlowsheetApp>, proposed: &str) {
    if h.query_by_label("Change package").is_none() {
        select_property_section(h, "Property package");
    }
    h.get_by_label("Change package").click();
    h.run();
    dropdown_trigger(h, "Proposed package").click();
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::ListBoxOption, proposed)
        .click();
    h.run();
    h.get_by_label("Review package change").click();
    h.run();
}

#[test]
fn virtual_stream_palette_form_and_results() {
    use flowsheet_core::units::SimpleLogicalSpec;
    use flowsheet_core::units::simple_logical::VirtualStreamSpec;
    use flowsheet_project::{CubicVariantChoice, PackageSelection};

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["methane".into()],
        "single-component UI test",
    ));
    let first = ed.add_unit_at(UnitKind::Feed, egui::pos2(-180.0, -50.0));
    let second = ed.add_unit_at(UnitKind::Feed, egui::pos2(-180.0, 50.0));
    let first_product = ed.add_unit_at(UnitKind::Product, egui::pos2(180.0, -50.0));
    let second_product = ed.add_unit_at(UnitKind::Product, egui::pos2(180.0, 50.0));
    for (id, n) in [(first, 2.0), (second, 3.0)] {
        ed.fs.set_spec(
            id,
            UnitSpec::Feed {
                temperature_k: Some(330.0),
                pressure_pa: Some(2e6),
                molar_flow_mol_s: Some(n),
            },
        );
        ed.feeds.insert(id, vec![1.0]);
    }

    let mut h = harness(app, egui::Theme::Dark);
    assert!(h.query_by_label("Stream multiplier").is_none());
    assert!(h.query_by_label("Stream selector").is_none());
    h.get_by_label("Virtual Stream").click();
    h.run();
    let block = unit_of_kind(&h, UnitKind::VirtualStream);
    let set_number = |h: &mut Harness<FlowsheetApp>, label, value: &str| {
        h.get_by_label(label).click();
        h.run();
        h.event(Event::Text(value.to_owned()));
        key(h, Key::Enter);
        h.run();
    };
    let select_second_inlet = |h: &mut Harness<FlowsheetApp>| {
        h.get_by_label("Source inlet").click();
        h.run();
        h.get_by_label("Inlet 2").click();
        h.run();
    };
    set_number(&mut h, "Inlets", "2");
    set_number(&mut h, "Outlets", "2");
    set_number(&mut h, "Outlet 2 flow factor", "2.5");
    select_second_inlet(&mut h);
    set_number(&mut h, "Inlets", "1");
    assert!(matches!(
        &h.state().editor().fs.unit(block).unwrap().spec,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::VirtualStream(VirtualStreamSpec {
            inlets: 1,
            selected_inlet: None,
            ..
        }))
    ));
    set_number(&mut h, "Inlets", "2");
    select_second_inlet(&mut h);
    let spec = UnitSpec::SimpleLogical(SimpleLogicalSpec::VirtualStream(VirtualStreamSpec {
        inlets: 2,
        selected_inlet: Some(2),
        outlet_factors: vec![1.0, 2.5],
    }));
    let ed = h.state_mut().editor_mut();
    assert_eq!(ed.fs.unit(block).unwrap().spec, spec);
    let streams = [
        (first, 0, block, 0),
        (second, 0, block, 1),
        (block, 2, first_product, 0),
        (block, 3, second_product, 0),
    ]
    .map(|(from, a, to, b)| {
        ed.fs
            .connect(PortRef::new(from, a), PortRef::new(to, b))
            .unwrap()
    });
    h.run();
    set_number(&mut h, "Outlets", "1");
    assert_eq!(h.state().editor().fs.unit(block).unwrap().spec, spec);

    key(&mut h, Key::F5);
    finish_solve(&mut h);
    h.get_by_label("External material (+ into unit)");
    h.get_by_label("Enthalpy carried by material");
    let result = h.state().editor().results.as_ref().unwrap();
    let exchange = result.units[&block].material_exchange.as_ref().unwrap();
    assert_eq!(exchange.component_flows_mol_s, [5.5]);
    assert_eq!(result.streams[&streams[2]].molar_flow_mol_s, 3.0);
    assert_eq!(result.streams[&streams[3]].molar_flow_mol_s, 7.5);
}

#[test]
fn set_links_are_selected_and_solved_from_the_properties_panel() {
    use egui_kittest::kittest::NodeT;
    use flowsheet_core::units::simple_logical::{
        SetSource, SetSpec, SetStreamProperty, SetTarget, SetTargetField,
    };
    use flowsheet_project::{CubicVariantChoice, PackageSelection};

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["methane".into()],
        "pure methane Set UI test",
    ));
    let [(target, output), (_, source)] =
        [(None, 0.0), (Some(345.0), 160.0)].map(|(temperature_k, y)| {
            let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(0.0, y));
            ed.fs.set_spec(
                feed,
                UnitSpec::Feed {
                    temperature_k,
                    pressure_pa: Some(2e6),
                    molar_flow_mol_s: Some(2.0),
                },
            );
            ed.feeds.insert(feed, vec![1.0]);
            let product = ed.add_unit_at(UnitKind::Product, egui::pos2(300.0, y));
            let stream = ed
                .fs
                .connect(PortRef::new(feed, 0), PortRef::new(product, 0))
                .unwrap();
            (feed, stream)
        });
    ed.fs.rename_stream(source, "Temperature reference");
    ed.fs.rename_stream(output, "Linked feed");
    ed.fs
        .set_default_spec_fields(target, &[flowsheet_core::DefaultSpecField::FeedComposition]);
    let target_name = ed.fs.unit(target).unwrap().name.clone();
    let link = ed.add_unit_at(UnitKind::Set, egui::pos2(140.0, 80.0));
    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_label("Source").click();
    h.run();
    h.get_by_label("Temperature reference").click();
    h.run();
    h.get_by_label("Target").click();
    h.run();
    h.get_by_label(&format!("{target_name} · temperature"))
        .click();
    h.run();
    assert_eq!(
        SetSpec::of(&h.state().editor().fs.unit(link).unwrap().spec),
        Some(&SetSpec {
            source: Some(SetSource::MaterialStream {
                stream: source,
                property: SetStreamProperty::Temperature
            }),
            target: Some(SetTarget {
                unit: target,
                field: SetTargetField::Temperature
            }),
        }),
    );
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    let result = h.state().editor().results.as_ref().unwrap();
    assert_eq!(
        result.streams[&output]
            .state
            .as_ref()
            .unwrap()
            .temperature_k,
        345.0
    );
    h.state_mut().editor_mut().selection = Some(Selection::Unit(target));
    h.run();
    h.get_by_label("Linked temperature");
    h.get_by_label("Stream table").click();
    h.run();
    let reference = format!("{source} · Temperature reference");
    let linked = format!("{output} · Linked feed");
    for (stream, property, role) in [
        (&reference, "Temperature", Some("Specified")),
        (&linked, "Temperature", None),
        (&reference, "Mole fraction of methane", Some("Specified")),
        (&linked, "Mole fraction of methane", None),
    ] {
        let name = format!("Stream {stream}, {property}, ");
        assert_eq!(
            h.get_by_label_contains(&name)
                .accesskit_node()
                .data()
                .description(),
            role
        );
    }
}

#[test]
fn adjust_links_bounds_and_tolerance_are_editable_and_solve_from_the_panel() {
    use flowsheet_core::units::simple_logical::AdjustSpec;
    use flowsheet_project::{CubicVariantChoice, PackageSelection};

    let mut app = FlowsheetApp::default();
    for category in PaletteCategory::ALL {
        app.set_palette_category_open(category, category == PaletteCategory::Logical);
    }
    let ed = app.editor_mut();
    ed.new_project(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["methane".into()],
        "pure methane Adjust UI test",
    ));
    let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(0.0, 0.0));
    ed.fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: None,
            pressure_pa: Some(2e6),
            molar_flow_mol_s: Some(2.0),
        },
    );
    ed.feeds.insert(feed, vec![1.0]);
    let product = ed.add_unit_at(UnitKind::Product, egui::pos2(300.0, 0.0));
    let stream = ed
        .fs
        .connect(PortRef::new(feed, 0), PortRef::new(product, 0))
        .unwrap();
    ed.fs.rename_stream(stream, "Measured temperature");
    let feed_name = ed.fs.unit(feed).unwrap().name.clone();

    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_label("Adjust").scroll_to_me();
    h.run();
    h.get_by_label("Adjust").click();
    h.run();
    let block = unit_of_kind(&h, UnitKind::Adjust);
    h.get_by_label("Measurement").click();
    h.run();
    h.get_by_label("Measured temperature").click();
    h.run();
    h.get_by_label("Adjustable input").click();
    h.run();
    h.get_by_label(&format!("{feed_name} · temperature"))
        .click();
    h.run();
    for (label, value) in [
        ("Setpoint", "50"),
        ("Absolute tolerance", "0.01"),
        ("Lower bound", "30"),
        ("Upper bound", "70"),
    ] {
        h.get_by_label(&format!("Enter {}", label.to_lowercase()))
            .click();
        h.run();
        h.get_by_label(label).click();
        h.run();
        h.event(Event::Text(value.into()));
        key(&mut h, Key::Enter);
        h.run();
    }
    let ed = h.state().editor();
    let spec = AdjustSpec::of(&ed.fs.unit(block).unwrap().spec).unwrap();
    assert_eq!(spec.setpoint, Some(323.15));
    assert_eq!(spec.tolerance, Some(0.01));
    assert_eq!(spec.lower_bound, Some(303.15));
    assert_eq!(spec.upper_bound, Some(343.15));
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    h.get_by_label("Adjusted input");
    h.get_by_label("Setpoint residual");
    let ed = h.state().editor();
    let r = ed.results.as_ref().unwrap().units[&block].adjust.unwrap();
    assert!((r.input - 323.15).abs() <= 0.01);
    assert!(r.residual.abs() <= 0.01);
    assert!(matches!(
        ed.fs.unit(feed).unwrap().spec,
        UnitSpec::Feed {
            temperature_k: None,
            ..
        }
    ));
}

#[test]
fn balance_audit_form_reports_residuals_and_missing_references() {
    use flowsheet_core::units::simple_logical::{AuditDirection, BalanceSpec};

    let mut app = FlowsheetApp::with_demonstration();
    let ed = app.editor_mut();
    let cooler = ed
        .fs
        .units()
        .find(|u| u.kind == UnitKind::Cooler)
        .unwrap()
        .id;
    let inlet = ed.fs.stream_at(PortRef::new(cooler, 0)).unwrap().id;
    let outlet = ed.fs.stream_at(PortRef::new(cooler, 1)).unwrap().id;
    ed.fs.rename_stream(inlet, "Audit inlet");
    ed.fs.rename_stream(outlet, "Audit outlet");
    let audit = ed.add_unit_at(UnitKind::Balance, egui::pos2(0.0, 260.0));
    ed.selection = Some(Selection::Unit(audit));

    // The audit grid widens in several passes when adding a reference.
    // Allow the fitted canvas and toolbar zoom readout to settle as well.
    let mut h = Harness::builder()
        .with_size(WINDOW)
        .with_theme(egui::Theme::Dark)
        .with_max_steps(8)
        .build_eframe(move |_cc| app);
    h.run();
    for name in ["Audit inlet (material", "Audit outlet (material"] {
        h.get_by_label("Add reference").click();
        h.run();
        h.get_by_label_contains(name).click();
        h.run();
    }
    h.get_all_by_label("Out").nth(1).unwrap().click();
    h.run();
    let unit = h.state().editor().fs.unit(audit).unwrap();
    let Some(BalanceSpec::Audit { references }) = BalanceSpec::of(&unit.spec) else {
        panic!("expected audit spec");
    };
    assert_eq!(references.len(), 2);
    assert_eq!(references[1].direction, AuditDirection::Out);
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    h.get_by_label("Energy residual");
    h.get_by_label("methane residual");
    h.get_by_label(
        "⚠ Warning · Balance audit failed to close within component and energy tolerances.",
    );
    assert_eq!(
        statuses(&mut h)
            .iter()
            .find(|(name, _)| name.starts_with("BAL"))
            .unwrap()
            .1,
        ItemStatus::Warning,
    );
    h.state_mut().editor_mut().fs.disconnect(outlet).unwrap();
    h.run();
    h.get_by_label(&format!(
        "unavailable balance reference to material stream {outlet}"
    ));
}

#[test]
fn particle_audit_shows_dry_classes_and_retained_liquid() {
    use flowsheet_core::units::simple_logical::{
        AuditDirection, AuditReference, AuditSource, BalanceSpec, SimpleLogicalSpec,
    };
    use flowsheet_core::{DryConstituentSpec, ParticleFeedSpec, ParticlePopulationSpec};

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(flowsheet_project::PackageSelection::default_for(
        flowsheet_project::CubicVariantChoice::NrtlIdealGas,
        vec!["methanol".into(), "water".into()],
        "",
    ));
    let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(0.0, 0.0));
    let second_feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(0.0, 120.0));
    let mixer = ed.add_unit_at(UnitKind::Mixer, egui::pos2(200.0, 0.0));
    let product = ed.add_unit_at(UnitKind::Product, egui::pos2(400.0, 0.0));
    let audit = ed.add_unit_at(UnitKind::Balance, egui::pos2(200.0, 160.0));
    ed.fs.set_spec(
        feed,
        UnitSpec::ParticleFeed(ParticleFeedSpec {
            carrier_molar_flow_mol_s: 0.0,
            carrier_temperature_k: None,
            pressure_pa: Some(200_000.0),
            populations: vec![ParticlePopulationSpec {
                name: "Wet solids".into(),
                temperature_k: 350.0,
                mesh_edges_m: vec![0.0, 0.001, 0.002],
                dry_constituents: vec![DryConstituentSpec {
                    component: "calcium_oxide".into(),
                    class_mass_kg_s: vec![0.4, 0.6],
                    properties: None,
                }],
                retained_liquid_kg_s: [("water".into(), 0.036), ("methanol".into(), 0.0032)].into(),
            }],
        }),
    );
    let second_spec = ed.fs.unit(feed).unwrap().spec.clone();
    ed.fs.set_spec(second_feed, second_spec);
    let inlet = ed
        .fs
        .connect(PortRef::new(feed, 0), PortRef::new(mixer, 0))
        .unwrap();
    let second_inlet = ed
        .fs
        .connect(PortRef::new(second_feed, 0), PortRef::new(mixer, 1))
        .unwrap();
    let outlet = ed
        .fs
        .connect(PortRef::new(mixer, 2), PortRef::new(product, 0))
        .unwrap();
    let references = [
        (inlet, AuditDirection::In),
        (second_inlet, AuditDirection::In),
        (outlet, AuditDirection::Out),
    ]
    .into_iter()
    .map(|(id, direction)| AuditReference {
        source: AuditSource::Material(id),
        direction,
    })
    .collect();
    ed.fs.set_spec(
        audit,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::Balance(BalanceSpec::Audit {
            references,
        })),
    );
    ed.selection = Some(Selection::Unit(audit));

    let mut h = harness(app, egui::Theme::Light);
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    h.get_by_label("Scaled particle balance residual");
    h.get_by_label("calcium_oxide dry class 1");
    h.get_by_label("calcium_oxide dry class 2");
    h.get_by_label("water retained liquid");
}

#[test]
fn balance_total_molar_flow_is_editable_solved_and_saved_from_desktop() {
    use flowsheet_core::units::simple_logical::BalanceSolveSpec;
    use flowsheet_project::{CubicVariantChoice, DisplayUnitSet, PackageSelection, Project};

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["methane".into()],
        "Balance desktop test",
    ));
    ed.units = DisplayUnitSet::Si;
    let mut add_feed = |y, flow, stream_name| {
        let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(0.0, y));
        ed.fs.set_spec(
            feed,
            UnitSpec::Feed {
                temperature_k: Some(320.0),
                pressure_pa: Some(5e5),
                molar_flow_mol_s: flow,
            },
        );
        ed.feeds.insert(feed, vec![1.0]);
        let product = ed.add_unit_at(UnitKind::Product, egui::pos2(300.0, y));
        let stream = ed
            .fs
            .connect(PortRef::new(feed, 0), PortRef::new(product, 0))
            .unwrap();
        ed.fs.rename_stream(stream, stream_name);
        feed
    };
    let feed = add_feed(0.0, None, "Flow to solve");
    add_feed(140.0, Some(5.0), "Known crossing");
    let feed_name = ed.fs.unit(feed).unwrap().name.clone();
    let block = ed.add_unit_at(UnitKind::Balance, egui::pos2(0.0, 280.0));
    ed.selection = Some(Selection::Unit(block));

    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_label("Solve total molar flow").click();
    h.run();
    h.get_by_label("Adjustable feed").click();
    h.run();
    h.get_by_label(&format!("{feed_name} · molar flow")).click();
    h.run();
    for (label, value) in [
        ("Lower flow bound", "1"),
        ("Upper flow bound", "9"),
        ("Absolute flow tolerance", "0.000001"),
    ] {
        h.get_by_label(&format!("Enter {}", label.to_lowercase()))
            .click();
        h.run();
        h.get_by_label(label).click();
        h.run();
        h.event(Event::Text(value.into()));
        key(&mut h, Key::Enter);
        h.run();
    }
    for name in ["Known crossing (material", "Flow to solve (material"] {
        h.get_by_label("Add reference").click();
        h.run();
        h.get_by_label_contains(name).click();
        h.run();
    }
    h.get_all_by_label("Out").nth(1).unwrap().click();
    h.run();
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    h.get_by_label("Solved feed molar flow");
    h.get_by_label("Total molar flow residual");
    let desktop_project = h.state().editor().to_project().unwrap();
    let reloaded = Project::from_json(&desktop_project.to_json().unwrap()).unwrap();
    let spec = BalanceSolveSpec::of(&reloaded.flowsheet.unit(block).unwrap().spec).unwrap();
    assert_eq!(spec.adjustable.unwrap().unit, feed);
    assert_eq!(spec.lower_bound_mol_s, Some(1.0));
    assert_eq!(spec.upper_bound_mol_s, Some(9.0));
    assert_eq!(spec.tolerance_mol_s, Some(1e-6));
    let solved = reloaded.results.as_ref().unwrap().units[&block]
        .balance_solve
        .unwrap();
    assert_eq!(solved.input_mol_s, 5.0);
    assert_eq!(solved.residual_mol_s, 0.0);
}

#[test]
fn snapshot_demonstration_dark() {
    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Dark);
    check_snapshot(&mut h, "demonstration_dark");
}

#[test]
fn snapshot_demonstration_light() {
    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Light);
    check_snapshot(&mut h, "demonstration_light");
}

#[test]
fn snapshot_toolbar_blueprint() {
    snapshot_toolbar_preset("Blueprint", "toolbar_blueprint");
}

#[test]
fn snapshot_toolbar_drafting_paper() {
    snapshot_toolbar_preset("DraftingPaper", "toolbar_drafting_paper");
}

#[test]
fn snapshot_toolbar_high_contrast() {
    snapshot_toolbar_preset("HighContrast", "toolbar_high_contrast");
}

fn snapshot_toolbar_preset(preset: &str, name: &str) {
    let storage = LayoutStorage(BTreeMap::from([("desktop_theme_v1".into(), preset.into())]));
    let mut h = harness(
        FlowsheetApp::with_demonstration().with_saved_workspace_layout(Some(&storage)),
        egui::Theme::Dark,
    );
    check_snapshot(&mut h, name);
}

#[test]
fn palette_filter_announces_results_restores_collapse_and_places_with_enter() {
    use egui::accesskit::{Live, Role};
    use egui_kittest::kittest::NodeT;

    let mut h = harness(FlowsheetApp::default(), egui::Theme::Dark);
    let separators = "Separators";
    let filter = "Filter units";
    h.get_by_role_and_label(Role::DisclosureTriangle, separators)
        .click();
    h.run();
    assert!(!h.state().palette_category_open(PaletteCategory::Separators));
    assert!(h.query_by_label("Recent").is_none());

    // Native backends can deliver both the key and its produced text.
    h.event(Event::Text("/".into()));
    key(&mut h, Key::Slash);
    let field = h.get_by_role_and_label(Role::TextInput, filter);
    assert!(field.is_focused());
    assert_eq!(field.accesskit_node().data().value(), Some(""));

    h.event(Event::Text("sEpArAtOrS".into()));
    h.run();
    let count = PaletteCategory::Separators.kinds().count();
    let status_label = format!("{count} matching units");
    let status = h.get_by_role_and_label(Role::Status, &status_label);
    assert_eq!(status.accesskit_node().data().live(), Some(Live::Polite));
    // The whole category matches, even a unit whose name lacks the query.
    h.get_by_role_and_label(Role::Button, UnitKind::Decanter.label());
    assert!(h.query_by_role_and_label(Role::Button, "Feed").is_none());
    key(&mut h, Key::Escape);
    assert!(
        h.get_by_role_and_label(Role::TextInput, filter)
            .is_focused()
    );
    assert!(
        h.query_by_role_and_label(Role::Button, UnitKind::Decanter.label())
            .is_none()
    );

    h.event(Event::Text("no such unit".into()));
    h.run();
    h.get_by_label("No matching units.");
    h.get_by_role_and_label(Role::Status, "0 matching units");
    key(&mut h, Key::ArrowDown);
    assert!(
        h.get_by_role_and_label(Role::TextInput, filter)
            .is_focused()
    );
    key(&mut h, Key::Escape);
    h.event(Event::Text(" fEeD ".into()));
    h.run();
    h.get_by_role_and_label(Role::Status, "1 matching unit");
    key(&mut h, Key::ArrowDown);
    assert!(h.get_by_role_and_label(Role::Button, "Feed").is_focused());
    key(&mut h, Key::Enter);
    assert_eq!(h.state().editor().fs.units().count(), 1);
    unit_of_kind(&h, UnitKind::Feed);
    h.get_by_role_and_label(Role::Button, "Recent Feed");

    // Slash stays ordinary text when another text editor owns keyboard focus.
    h.get_by_role_and_label(Role::TextInput, "Tag").click();
    h.run();
    h.event(Event::Text("/".into()));
    key(&mut h, Key::Slash);
    assert!(h.get_by_role_and_label(Role::TextInput, "Tag").is_focused());
    assert!(
        !h.get_by_role_and_label(Role::TextInput, filter)
            .is_focused()
    );
}

#[test]
fn package_capabilities_mark_palette_and_canvas_before_solving() {
    use egui::accesskit::Role;
    use egui_kittest::SnapshotResults;
    use egui_kittest::kittest::NodeT;
    use engineering_desktop_style::theme::ThemePreset;
    use flowsheet_project::{PackageChoice, PackageSelection};

    let brine = PackageSelection::default_for(
        PackageChoice::KclBrine,
        ["water", thermo_data::kcl_water::KCL_COMPONENT_ID]
            .map(str::to_owned)
            .into(),
        "",
    );
    let ps = "This unit needs pressure–entropy (PS) flashes, which KCl brine does not provide.";
    let vlle = "This unit needs vapor–liquid–liquid equilibrium (VLLE) flashes, which KCl brine does not provide.";
    let mut snapshots = SnapshotResults::new();
    for theme in ThemePreset::ALL {
        let mut storage = LayoutStorage::default();
        ThemePreset::save(Some(theme), &mut storage);
        let mut app = FlowsheetApp::default().with_saved_workspace_layout(Some(&storage));
        app.editor_mut().new_project(brine.clone());
        let decanter = app
            .editor_mut()
            .add_unit_at(UnitKind::Decanter, egui::pos2(-140.0, 0.0));
        let mut h = harness(app, theme.base());
        for (query, kind, reason) in [
            (
                "Shortcut",
                UnitKind::ShortcutColumn,
                "This unit needs bubble/dew temperatures, which KCl brine does not provide.",
            ),
            ("Decanter", UnitKind::Decanter, vlle),
            ("Pressure change", UnitKind::Compressor, ps),
        ] {
            h.get_by_role_and_label(Role::TextInput, "Filter units")
                .focus();
            h.run();
            key(&mut h, Key::Escape);
            h.event(Event::Text(query.into()));
            h.run();
            let row = h.get_by_role_and_label(Role::Button, kind.label());
            assert!(!row.accesskit_node().is_disabled());
            assert_eq!(
                row.accesskit_node().data().description(),
                Some(format!("Drawn only. {reason}").as_str())
            );
        }
        let valve = h.get_by_role_and_label(Role::Button, "Valve");
        assert!(
            valve
                .accesskit_node()
                .data()
                .description()
                .is_none_or(|description| !description.contains("Drawn only"))
        );
        h.get_by_role_and_label(Role::Button, "Compressor").focus();
        h.run();
        key(&mut h, Key::Enter);
        let compressor = unit_of_kind(&h, UnitKind::Compressor);
        let recent = h.get_by_role_and_label(Role::Button, "Recent Compressor");
        assert!(!recent.accesskit_node().is_disabled());
        assert_eq!(
            recent.accesskit_node().data().description(),
            Some(format!("Drawn only. {ps}").as_str())
        );

        h.get_by_label_contains("Messages, ").click();
        h.run();
        let editor = h.state().editor();
        let compressor_name = &editor.fs.unit(compressor).unwrap().name;
        let decanter_name = &editor.fs.unit(decanter).unwrap().name;
        h.get_by_role_and_label(Role::Link, &format!("⚠ Warning · {compressor_name} · {ps}"));
        let warning = format!("⚠ Warning · {decanter_name} · {vlle}");
        let link = h.get_by_role_and_label(Role::Link, &warning);
        link.focus();
        h.run();
        key(&mut h, Key::Enter);
        assert_eq!(
            h.state().editor().selection,
            Some(Selection::Unit(decanter))
        );
        let name = &h.state().editor().fs.unit(decanter).unwrap().name;
        h.get_by_role_and_label(Role::Status, &format!("{name} (Decanter). Warning. {vlle}"));
        assert!(!h.state().editor().is_solving());
        assert!(h.state().editor().failure.is_none());

        if theme == ThemePreset::DarkClassic {
            h.event(Event::PointerGone);
            h.run();
            check_snapshot(&mut h, "package_unit_availability_dark");
            snapshots.extend_harness(&mut h);
        }

        let mut project = h.state().editor().to_project().unwrap();
        project.package =
            PackageSelection::default_for(PackageChoice::PengRobinson, vec!["water".into()], "");
        h.state_mut().editor_mut().load_project(project);
        h.run();
        assert!(
            h.get_by_role_and_label(Role::Button, "Recent Compressor")
                .accesskit_node()
                .data()
                .description()
                .is_none_or(|description| !description.contains("Drawn only"))
        );
        assert!(h.query_by_label_contains(vlle).is_none());
        assert!(h.query_by_label_contains(ps).is_none());
    }
    snapshots.unwrap();
}

#[test]
fn palette_recents_share_insert_and_keep_four_distinct_kinds_after_relaunch() {
    use egui::accesskit::Role;

    let mut h = harness(FlowsheetApp::default(), egui::Theme::Light);
    for kind in [
        UnitKind::Feed,
        UnitKind::Product,
        UnitKind::Mixer,
        UnitKind::Cooler,
    ] {
        let field = h.get_by_role_and_label(Role::TextInput, "Filter units");
        field.focus();
        h.run();
        key(&mut h, Key::Escape);
        h.event(Event::Text(kind.label().into()));
        h.run();
        h.get_by_role_and_label(Role::Button, kind.label()).click();
        h.run();
    }

    open_menu_path(&mut h, &["Insert", "Unit operation", "Pressure change"]);
    h.get_by_role_and_label(Role::MenuItem, "Valve").click();
    h.run();
    assert_eq!(h.state().editor().fs.units().count(), 5);
    assert!(
        h.query_by_role_and_label(Role::Button, "Recent Feed")
            .is_none()
    );
    h.get_by_role_and_label(Role::Button, "Recent Mixer")
        .focus();
    h.run();
    key(&mut h, Key::Enter);
    assert_eq!(h.state().editor().fs.units().count(), 6);
    assert_eq!(
        h.state()
            .editor()
            .fs
            .units()
            .filter(|unit| unit.kind == UnitKind::Mixer)
            .count(),
        2
    );

    let mut storage = LayoutStorage::default();
    eframe::App::save(h.state_mut(), &mut storage);
    let reopened = harness(
        FlowsheetApp::default().with_saved_workspace_layout(Some(&storage)),
        egui::Theme::Light,
    );
    assert_eq!(reopened.state().editor().fs.units().count(), 0);
    let recents = [
        "Recent Mixer",
        "Recent Valve",
        "Recent Cooler",
        "Recent Product",
    ]
    .map(|label| reopened.get_by_role_and_label(Role::Button, label).rect());
    assert!(
        recents
            .windows(2)
            .all(|pair| { pair[0].top() == pair[1].top() && pair[0].right() < pair[1].left() })
    );
    assert!(
        reopened
            .query_by_role_and_label(Role::Button, "Recent Feed")
            .is_none()
    );
}

#[test]
fn drawn_only_palette_tag_and_name_fit_at_both_widths_in_every_theme() {
    use egui::{Shape, accesskit::Role};
    use egui_kittest::kittest::NodeT;

    let mut h = harness(FlowsheetApp::default(), egui::Theme::Dark);
    key(&mut h, Key::Slash);
    h.event(Event::Text("control block".into()));
    h.run();
    let check_tag = |h: &Harness<FlowsheetApp>| {
        let entry = h.get_by_role_and_label(Role::Button, UnitKind::ControlBlock.label());
        assert_eq!(
            entry.accesskit_node().data().description(),
            Some("Drawn only. This unit is not calculated.")
        );
        for label in [UnitKind::ControlBlock.label(), "drawn only"] {
            assert!(
                h.output().shapes.iter().any(|entry_shape| {
                    let Shape::Text(text) = &entry_shape.shape else {
                        return false;
                    };
                    let bounds = text.galley.rect.translate(text.pos.to_vec2());
                    text.galley.text() == label
                        && entry.rect().expand(1.0).contains_rect(bounds)
                        && entry_shape.clip_rect.contains_rect(bounds)
                }),
                "{label} is clipped or missing"
            );
        }
    };
    for theme in [
        "Light Classic",
        "Dark Classic",
        "Blueprint",
        "Drafting Paper",
        "High Contrast",
    ] {
        open_menu_path(&mut h, &["View", "Theme"]);
        h.get_by_role_and_label(Role::MenuItemRadio, theme).click();
        h.run();
        check_tag(&h);
    }
    let edge = h.state().editor().canvas_rect.left_center() - vec2(2.0, 0.0);
    drag(&mut h, edge, edge - vec2(80.0, 0.0));
    assert!(h.state().editor().canvas_rect.left() < 160.0);
    for theme in [
        "Light Classic",
        "Dark Classic",
        "Blueprint",
        "Drafting Paper",
        "High Contrast",
    ] {
        open_menu_path(&mut h, &["View", "Theme"]);
        h.get_by_role_and_label(Role::MenuItemRadio, theme).click();
        h.run();
        check_tag(&h);
    }

    open_preferences(&mut h);
    choose_preference(&mut h, "Density", "Comfortable");
    choose_preference(&mut h, "Interface scale", "150 %");
    key(&mut h, Key::Escape);
    assert_eq!(h.ctx.zoom_factor(), 1.5);
    assert_eq!(h.ctx.global_style().spacing.interact_size.y, 28.0);
    check_tag(&h);
    h.event(Event::PointerGone);
    h.run();
    check_snapshot(&mut h, "palette_filter_high_contrast");

    h.get_by_role_and_label(Role::Button, UnitKind::ControlBlock.label())
        .click();
    h.run();
    let recent = h.get_by_role_and_label(Role::Button, "Recent Control block");
    assert_eq!(
        recent.accesskit_node().data().description(),
        Some("Drawn only. This unit is not calculated.")
    );
    let (tag, clip) = h
        .output()
        .shapes
        .iter()
        .find_map(|entry_shape| {
            let Shape::Text(text) = &entry_shape.shape else {
                return None;
            };
            (text.galley.text() == "drawn\nonly").then_some((text, entry_shape.clip_rect))
        })
        .expect("visible drawn-only tag on recent tile");
    let bounds = tag.galley.rect.translate(tag.pos.to_vec2());
    assert_eq!(
        tag.galley.rows.len(),
        2,
        "tag bounds {bounds:?} for tile {:?}",
        recent.rect()
    );
    assert!(recent.rect().expand(1.0).contains_rect(bounds));
    assert!(clip.contains_rect(bounds));
}

#[test]
fn snapshot_palette_dark() {
    snapshot_palette(egui::Theme::Dark, "palette_dark");
}

#[test]
fn snapshot_palette_light() {
    // The Windows renderer differs at the heat exchanger's light-theme edges.
    let name = if cfg!(windows) {
        "palette_light_windows"
    } else {
        "palette_light"
    };
    snapshot_palette(egui::Theme::Light, name);
}

fn snapshot_palette(theme: egui::Theme, name: &str) {
    use egui::accesskit::Role;

    let mut h = harness_at_size(FlowsheetApp::default(), theme, vec2(1280.0, 900.0));
    h.get_by_role_and_label(Role::Button, "Results").click();
    h.run();
    h.event(Event::PointerGone);
    h.run();
    let viewport = h.ctx.content_rect();
    for label in [
        "Streams",
        "Feed",
        "Product",
        "Mixing/splitting",
        "Splitter",
        "Separators",
        UnitKind::Separator.label(),
        UnitKind::HeatExchanger.label(),
    ] {
        assert!(
            viewport.contains_rect(h.get_by_label(label).rect()),
            "{label}"
        );
    }
    check_snapshot(&mut h, name);
}

#[test]
fn snapshot_palette_at_minimum_width_and_larger_scale() {
    use egui::accesskit::Role;

    let mut app = FlowsheetApp::default();
    for category in PaletteCategory::ALL {
        app.set_palette_category_open(
            category,
            matches!(
                category,
                PaletteCategory::MixingSplitting | PaletteCategory::Separators
            ),
        );
    }
    let mut h = harness_at_scale(app, egui::Theme::Dark, vec2(800.0, 500.0), 1.25);
    h.get_by_role_and_label(Role::Button, "Results").click();
    h.run();
    let edge = h.state().editor().canvas_rect.left_center() - vec2(2.0, 0.0);
    drag(&mut h, edge, edge - vec2(80.0, 0.0));
    h.event(Event::PointerGone);
    h.run();

    let sidebar_right = h.state().editor().canvas_rect.left();
    assert!(sidebar_right < 160.0);
    let mixer = h.get_by_label(UnitKind::Mixer.label()).rect();
    let component_splitter = h.get_by_label(UnitKind::ComponentSplitter.label()).rect();
    assert_eq!(component_splitter.left(), mixer.left());
    assert!(component_splitter.height() > mixer.height());
    assert!(component_splitter.right() < sidebar_right);

    let header = h.get_by_role_and_label(Role::DisclosureTriangle, "Mixing/splitting");
    header.focus();
    h.run();
    check_snapshot(&mut h, "palette_dark_scaled");
    key(&mut h, Key::Space);
    assert!(
        !h.state()
            .palette_category_open(PaletteCategory::MixingSplitting)
    );
    h.get_by_role_and_label(Role::DisclosureTriangle, "Mixing/splitting")
        .click();
    h.run();
    assert!(
        h.state()
            .palette_category_open(PaletteCategory::MixingSplitting)
    );
}

#[test]
fn snapshot_selected_cooler_properties() {
    let mut app = FlowsheetApp::with_demonstration();
    let cooler = app
        .editor()
        .fs
        .units()
        .find(|u| u.kind == UnitKind::Cooler)
        .unwrap()
        .id;
    app.editor_mut().selection = Some(Selection::Unit(cooler));
    let mut h = harness(app, egui::Theme::Dark);
    check_snapshot(&mut h, "cooler_selected_dark");
}

#[test]
fn inspector_header_actions_share_commands_in_all_themes() {
    use egui::accesskit::{HasPopup, Role};
    use egui_kittest::kittest::NodeT;

    for (theme, preset) in [
        (egui::Theme::Light, "LightClassic"),
        (egui::Theme::Dark, "DarkClassic"),
        (egui::Theme::Dark, "Blueprint"),
        (egui::Theme::Light, "DraftingPaper"),
        (egui::Theme::Dark, "HighContrast"),
    ] {
        let mut app = FlowsheetApp::with_demonstration();
        let ed = app.editor_mut();
        let cooler = ed
            .fs
            .units()
            .find(|u| u.kind == UnitKind::Cooler)
            .unwrap()
            .id;
        ed.select(Some(Selection::Unit(cooler)));
        let storage = LayoutStorage(BTreeMap::from([("desktop_theme_v1".into(), preset.into())]));
        let mut h = harness(app.with_saved_workspace_layout(Some(&storage)), theme);
        check_equipment_sections(&h, UnitKind::Cooler);
        h.get_by_label("- Ready (not solved)");
        assert!(h.query_by_label("Delete unit").is_none());
        let trigger = "Inspector actions";
        assert_eq!(
            h.get_by_role_and_label(Role::Button, trigger)
                .accesskit_node()
                .data()
                .has_popup(),
            Some(HasPopup::Menu)
        );
        h.get_by_label(trigger).focus();
        h.run();
        key(&mut h, Key::Enter);
        let menu = h.get_by_label("Inspector actions menu");
        let rename = menu.get_by_role_and_label(Role::MenuItem, "Rename tag…");
        assert!(rename.accesskit_node().data().keyboard_shortcut().is_some());
        for label in ["Show in stream table", "Cut", "Copy", "Duplicate", "Delete"] {
            menu.get_by_role_and_label(Role::MenuItem, label);
        }
        key(&mut h, Key::ArrowDown);
        assert!(
            h.get_by_role_and_label(Role::MenuItem, "Rename tag…")
                .is_focused()
        );
        key(&mut h, Key::Enter);
        h.get_by_role_and_label(Role::Dialog, "Rename tag");
        key(&mut h, Key::Escape);
        assert!(h.get_by_label(trigger).is_focused());
        h.get_by_label(trigger).click_accesskit();
        h.run();
        h.get_by_role_and_label(Role::MenuItem, "Delete")
            .click_accesskit();
        h.run();
        h.get_by_role_and_label(Role::Dialog, "Delete selection")
            .get_by_role_and_label(Role::Button, "Delete")
            .click_accesskit();
        h.run();
        assert!(h.state().editor().fs.unit(cooler).is_none());
        open_menu_path(&mut h, &["Edit"]);
        h.get_by_label_contains("Undo delete").click_accesskit();
        h.run();
        assert!(h.state().editor().fs.unit(cooler).is_some());
    }
}

#[test]
fn inspector_stream_actions_open_the_matching_results_tab() {
    use egui::accesskit::Role;

    let mut app = FlowsheetApp::with_demonstration();
    let ed = app.editor_mut();
    let material = ed.fs.streams().next().unwrap().id;
    let from = ed.add_unit_at(UnitKind::EnergySource, egui::pos2(0.0, 0.0));
    let to = ed.add_unit_at(UnitKind::EnergySink, egui::pos2(160.0, 0.0));
    let energy = ed
        .connect(PortRef::new(from, 0), PortRef::new(to, 0))
        .unwrap();
    let mut h = harness(app, egui::Theme::Light);
    for (id, kind, command, table_role, table) in [
        (
            material,
            "Material stream",
            "Show in stream table",
            Role::Grid,
            "Stream results",
        ),
        (
            energy,
            "Energy stream",
            "Show in energy streams",
            Role::Table,
            "Energy stream results",
        ),
    ] {
        h.state_mut()
            .editor_mut()
            .select(Some(Selection::Stream(id)));
        h.run();
        h.get_by_role_and_label(Role::TextInput, "Stream");
        h.get_by_label(kind);
        h.get_by_label("- Ready (not solved)");
        assert!(h.query_by_label("Delete stream").is_none());
        h.get_by_label("Inspector actions").click_accesskit();
        h.run();
        let menu = h.get_by_label("Inspector actions menu");
        menu.get_by_role_and_label(Role::MenuItem, "Rename tag…");
        menu.get_by_role_and_label(Role::MenuItem, "Delete");
        menu.get_by_role_and_label(Role::MenuItem, command)
            .click_accesskit();
        h.run();
        h.get_by_role_and_label(table_role, table);
    }
}

#[test]
fn snapshot_inspector_actions_dark() {
    let mut app = FlowsheetApp::with_demonstration();
    solve_now(&mut app);
    let ed = app.editor_mut();
    let cooler = ed
        .fs
        .units()
        .find(|u| u.kind == UnitKind::Cooler)
        .unwrap()
        .id;
    ed.select(Some(Selection::Unit(cooler)));
    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_label("Inspector actions").click_accesskit();
    h.run();
    h.get_by_label("Inspector actions menu");
    check_snapshot(&mut h, "inspector_actions_dark");
}

fn add_packed_column(app: &mut FlowsheetApp) -> UnitId {
    use flowsheet_core::units::{
        ColumnSpec,
        columns::{
            BottomSpecification, ColumnInternals, DistillationColumnSpec, TopSpecification,
            packing::{PackedSectionBasis, PackedSectionSpec},
        },
    };

    let ed = app.editor_mut();
    let column = ed.add_unit_at(UnitKind::DistillationColumn, egui::pos2(480.0, 360.0));
    ed.fs.set_spec(
        column,
        UnitSpec::Columns(ColumnSpec::Distillation(DistillationColumnSpec {
            internals: ColumnInternals::Packed(PackedSectionSpec {
                basis: PackedSectionBasis::TheoreticalStages(8),
                ..Default::default()
            }),
            pressure_pa: Some(1.0e6),
            top: TopSpecification::RefluxRatio(Some(2.0)),
            bottom: BottomSpecification::DistillateFraction(Some(0.5)),
            feed_stages: vec![4],
            ..Default::default()
        })),
    );
    column
}

#[test]
fn comfortable_workspace_at_800_by_500() {
    for scale in [2.0, 1.5, 1.0] {
        check_comfortable_workspace(800, 500, scale);
    }
}

#[test]
fn comfortable_workspace_at_1280_by_800() {
    for scale in [2.0, 1.5, 1.0] {
        check_comfortable_workspace(1280, 800, scale);
    }
}

fn check_comfortable_workspace(width: u16, height: u16, scale: f32) {
    use egui::accesskit::Role;

    let storage = LayoutStorage(BTreeMap::from([(
        "desktop_appearance_v1".into(),
        "(density: Comfortable)".into(),
    )]));
    let mut app = FlowsheetApp::with_demonstration().with_saved_workspace_layout(Some(&storage));
    solve_now(&mut app);
    let column = add_packed_column(&mut app);
    app.editor_mut().select(Some(Selection::Unit(column)));
    let mut h = harness_at_scale(
        app,
        egui::Theme::Light,
        vec2(f32::from(width), f32::from(height)),
        scale,
    );
    let canvas = h.state().editor().canvas_rect;
    let panel_rect = |h: &Harness<FlowsheetApp>, name| {
        let id = h.ctx.viewport_id().root_ui_id().with(name);
        egui::panel::PanelState::load(&h.ctx, id)
            .unwrap()
            .outer_rect
    };
    let [toolbar, results, status] =
        ["toolbar", "bottom_panel", "status_bar"].map(|name| panel_rect(&h, name));
    let package_label = h.get_by(|node| {
        node.role() == Role::Label
            && (node.label().as_deref() == Some("Default package · PR-BM")
                || node.value().as_deref() == Some("Default package · PR-BM"))
    });
    assert!(status.contains_rect(package_label.rect()));
    assert!(status.contains_rect(h.get_by_label("Qualified").rect()));
    assert!(
        toolbar.bottom() <= canvas.top(),
        "{width}×{height} at {scale}"
    );
    assert!(canvas.bottom() <= results.top(), "{canvas:?} / {results:?}");
    assert!(results.bottom() <= status.top(), "{results:?} / {status:?}");
    for name in ["palette", "properties"] {
        let side = panel_rect(&h, name);
        assert!(
            side.bottom() <= results.top(),
            "{name} {side:?} / {results:?}"
        );
    }
    assert!(canvas.height() >= 60.0, "{canvas:?}");

    h.get_by_label("Stream table").click();
    h.run();
    let results = panel_rect(&h, "bottom_panel");
    let canvas = h.state().editor().canvas_rect;
    assert!(canvas.height() >= h.ctx.global_style().spacing.interact_size.y);
    let rows = h.get_by_label("Rows").rect();
    assert!(results.contains_rect(rows));
    click_at(&mut h, rows.center());
    h.run();
    h.get_by_role_and_label(Role::CheckBox, "Temperature");
    key(&mut h, Key::Escape);
    h.get_by_label("Rows").focus();
    h.run();
    key(&mut h, Key::Enter);
    h.get_by_role_and_label(Role::CheckBox, "Temperature");
    key(&mut h, Key::Escape);
    let reading = "Stream A, Temperature,";
    h.get_by_label_contains(reading).focus();
    h.run();
    h.run_steps(12);
    let cell = h.get_by_label_contains(reading);
    let cell_rect = cell.rect();
    assert!(cell.is_focused());
    assert!(
        results.contains_rect(cell_rect),
        "result clipped at {width}×{height}, {scale}: cell {cell_rect:?}, results {results:?}, status {status:?}"
    );
    h.event(Event::PointerMoved(cell_rect.center()));
    h.run();

    h.state_mut()
        .editor_mut()
        .select(Some(Selection::Unit(column)));
    h.run();
    let packing = "Jump to Packing";
    h.get_by_label(packing).focus();
    h.run();
    h.run_steps(12);
    let chip = h.get_by_label(packing).rect();
    assert!(chip.center().y < canvas.bottom() && chip.center().y >= canvas.top());
    click_at(&mut h, chip.center());
    h.run();
    h.get_by_role_and_label(Role::Button, "Enter HETP").focus();
    h.run();
    h.run_steps(12);
    let hetp = h.get_by_role_and_label(Role::Button, "Enter HETP");
    assert!(hetp.is_focused());
    let hetp = hetp.rect();
    assert!(
        hetp.center().y < canvas.bottom() && hetp.center().y >= canvas.top(),
        "HETP clipped at {width}×{height}, {scale}: field {hetp:?}, canvas {canvas:?}"
    );
    if scale == 2.0 {
        h.event(Event::PointerGone);
        h.run();
        let platform = if cfg!(windows) && width == 800 {
            "_windows"
        } else {
            ""
        };
        check_snapshot(
            &mut h,
            &format!("comfortable_200_{width}x{height}{platform}"),
        );
    }
    if width == 800 && scale == 2.0 {
        key(&mut h, Key::Enter);
    } else {
        click_at(&mut h, hetp.center());
    }
    h.run();
    h.get_by_role_and_label(Role::SpinButton, "HETP");
    assert_eq!(layout_name(&h), "Inspect");

    open_menu_path(&mut h, &["Tools"]);
    h.get_by_label("Utilities…").click();
    h.run();
    h.get_by_label("New profile").focus();
    h.run();
    key(&mut h, Key::Enter);
    let focus_and_click = |h: &mut Harness<FlowsheetApp>, label: &str| {
        h.get_by_role_and_label(Role::TextInput, label).focus();
        h.run();
        h.run_steps(12);
        let input = h.get_by_role_and_label(Role::TextInput, label);
        assert!(input.is_focused());
        let target = input.rect().center();
        assert!(
            toolbar.bottom() < target.y && target.y < status.top(),
            "{label} clipped at {width}×{height}, {scale}: {target:?}"
        );
        click_at(h, target);
        assert!(h.get_by_role_and_label(Role::TextInput, label).is_focused());
    };
    focus_and_click(&mut h, "Profile name");
    open_menu_path(&mut h, &["Tools"]);
    h.get_by_label("Property analysis…").click();
    h.run();
    focus_and_click(&mut h, "Temperature (°C)");
}

#[test]
fn comfortable_inspector_reveals_focused_rows_and_handoffs_above_results() {
    use egui::accesskit::Role;

    for scale in [1.5, 2.0] {
        let storage = LayoutStorage(BTreeMap::from([(
            "desktop_appearance_v1".into(),
            "(density: Comfortable)".into(),
        )]));
        let mut app =
            FlowsheetApp::with_demonstration().with_saved_workspace_layout(Some(&storage));
        let column = add_packed_column(&mut app);
        let ed = app.editor_mut();
        let reactor = ed.add_unit_at(UnitKind::ConversionReactor, Pos2::ZERO);
        let source = ed.add_unit_at(UnitKind::EnergySource, Pos2::ZERO);
        let sink = ed.add_unit_at(UnitKind::EnergySink, Pos2::ZERO);
        let energy = ed
            .fs
            .connect(PortRef::new(source, 0), PortRef::new(sink, 0))
            .unwrap();
        ed.select(Some(Selection::Unit(column)));
        ed.status = Some(
            "Review the column specifications and select a packing before calculating. Open the catalog to find a packing."
                .into(),
        );
        let mut h = harness_at_scale(app, egui::Theme::Light, vec2(1024.0, 768.0), scale);
        let panel_rect = |h: &Harness<FlowsheetApp>| {
            let id = h.ctx.viewport_id().root_ui_id().with("properties");
            egui::panel::PanelState::load(&h.ctx, id)
                .unwrap()
                .outer_rect
        };
        let visible = |h: &Harness<FlowsheetApp>, role, label| {
            let node = h.get_by_role_and_label(role, label);
            assert!(node.is_focused(), "{label} at scale {scale}");
            let rect = node.rect();
            let panel = panel_rect(h);
            assert!(
                panel.contains_rect(rect),
                "{label} at scale {scale}: {rect:?} outside {panel:?}"
            );
        };
        let jump_to_packing = |h: &mut Harness<FlowsheetApp>| {
            h.get_by_label("Jump to Packing").focus();
            h.run();
            key(h, Key::Enter);
            h.run();
            visible(h, Role::Button, "Packing");
        };
        jump_to_packing(&mut h);
        key(&mut h, Key::Tab);
        h.run();
        visible(&h, Role::RadioButton, "Ideal trays");
        assert!(
            panel_rect(&h).contains_rect(h.get_by_role_and_label(Role::Label, "Internals").rect())
        );

        for (selection, label, destination) in [
            (Selection::Stream(energy), "Open utilities", "Utilities"),
            (
                Selection::Unit(reactor),
                "Edit in Properties → Reactions",
                "Reactions",
            ),
        ] {
            h.state_mut().editor_mut().select(Some(selection));
            h.run();
            h.get_by_role_and_label(Role::Button, label).focus();
            h.run();
            visible(&h, Role::Button, label);
            key(&mut h, Key::Enter);
            h.get_by_role_and_label(Role::TabPanel, destination);
            h.get_by_role_and_label(Role::Tab, "Flowsheet")
                .click_accesskit();
            h.run();
        }

        h.state_mut()
            .editor_mut()
            .select(Some(Selection::Unit(column)));
        h.run();
        jump_to_packing(&mut h);
        // Verify the same section keeps focus when the inspector has room to
        // pin the header again.
        h.set_size(vec2(1024.0 / scale, 768.0 / scale + 120.0))
            .run();
        visible(&h, Role::Button, "Packing");
    }
}

#[test]
fn inspector_jumps_keep_header_visible_and_remember_collapse_per_kind() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let mut app = FlowsheetApp::with_demonstration();
    let first = add_packed_column(&mut app);
    let second = add_packed_column(&mut app);
    let other = app.editor_mut().add_unit_at(UnitKind::Absorber, Pos2::ZERO);
    app.editor_mut().select(Some(Selection::Unit(first)));
    let mut h = harness_at_size(app, egui::Theme::Light, vec2(940.0, 590.0));
    let tag = h.get_by_role_and_label(Role::TextInput, "Tag").rect();
    let specifications = h
        .get_by_role_and_label(Role::Button, "Specifications")
        .rect();
    for title in [
        "Specifications",
        "Packing",
        "Stages",
        "Connections",
        "Results",
    ] {
        h.get_by_role_and_label(Role::Button, &format!("Jump to {title}"));
    }
    h.get_by_label("Jump to Packing").focus();
    h.run();
    key(&mut h, Key::Enter);
    assert_eq!(h.get_by_role_and_label(Role::TextInput, "Tag").rect(), tag);
    assert!(
        h.get_by_role_and_label(Role::Button, "Specifications")
            .rect()
            .top()
            < specifications.top()
    );
    let packing = h.get_by_role_and_label(Role::Button, "Packing");
    let chip = h.get_by_label("Jump to Packing").rect();
    assert!(packing.rect().top() > chip.bottom());
    assert!(packing.is_focused());
    key(&mut h, Key::Tab);
    assert!(
        h.get_by_role_and_label(Role::RadioButton, "Ideal trays")
            .is_focused()
    );
    h.get_by_role_and_label(Role::Button, "Packing")
        .click_accesskit();
    h.run();
    assert!(h.query_by_role_and_label(Role::Label, "HETP").is_none());
    click_at(&mut h, chip.center());
    h.run();
    assert!(
        h.get_by_role_and_label(Role::Button, "Packing")
            .is_focused()
    );
    h.get_by_label("Enter HETP");
    h.get_by_role_and_label(Role::Button, "Packing")
        .click_accesskit();
    h.run();
    for id in [other, second] {
        h.state_mut().editor_mut().select(Some(Selection::Unit(id)));
        h.run();
        let packing = h.get_by_role_and_label(Role::Button, "Packing");
        assert_eq!(
            packing.accesskit_node().data().is_expanded(),
            Some(id == other)
        );
    }
    let stages = h.get_by_role_and_label(Role::Button, "Stages");
    stages.click_accesskit();
    h.run();
    let tag = &h.state().editor().fs.unit(second).unwrap().name;
    h.get_by_label(&format!("! {tag}: missing HETP.")).focus();
    h.run();
    key(&mut h, Key::Enter);
    let hetp = h.get_by_role_and_label(Role::Button, "Enter HETP");
    assert!(hetp.is_focused());
    let label = h.get_by_role_and_label(Role::Label, "HETP");
    assert!((hetp.rect().center().y - label.rect().center().y).abs() < 12.0);
    assert!(hetp.rect().top() > h.get_by_label("Jump to Packing").rect().bottom());
    assert_eq!(
        h.get_by_role_and_label(Role::Button, "Stages")
            .accesskit_node()
            .data()
            .is_expanded(),
        Some(false)
    );
}

#[test]
fn column_catalog_dialogs_start_inside_and_restore_the_inspector_opener() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let mut app = FlowsheetApp::with_demonstration();
    let column = add_packed_column(&mut app);
    app.editor_mut().select(Some(Selection::Unit(column)));
    let mut h = harness(app, egui::Theme::Light);
    for (opener, name, first) in [
        ("Browse packings", "Packing catalog", "All packings"),
        (
            "Browse local catalog",
            "Local internals catalog",
            "Load catalog JSON",
        ),
    ] {
        h.get_by_role_and_label(Role::Button, opener).focus();
        h.run();
        key(&mut h, Key::Enter);
        let dialog = h.get_by_role_and_label(Role::Dialog, name);
        assert!(dialog.get_by_label(first).is_focused());
        for keycode in [Key::Tab, Key::Tab, Key::Tab] {
            key(&mut h, keycode);
            assert!(
                h.get_by_role_and_label(Role::Dialog, name)
                    .children_recursive()
                    .any(|child| child.is_focused())
            );
        }
        key(&mut h, Key::Escape);
        assert!(h.query_by_role_and_label(Role::Dialog, name).is_none());
        assert!(h.get_by_role_and_label(Role::Button, opener).is_focused());
    }
}

#[test]
fn column_catalog_dialogs_fit_comfortable_viewports() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    for (width, height, scale, theme) in [
        (800.0, 500.0, 200_u16, "LightClassic"),
        (1280.0, 800.0, 200, "DarkClassic"),
        (800.0, 500.0, 150, "DraftingPaper"),
        (800.0, 500.0, 200, "Blueprint"),
        (800.0, 500.0, 200, "HighContrast"),
    ] {
        let storage = LayoutStorage(BTreeMap::from([
            ("desktop_theme_v1".into(), theme.into()),
            (
                "desktop_appearance_v1".into(),
                format!("(scale:{scale},density:Comfortable,smallest_text:12)"),
            ),
        ]));
        let mut app =
            FlowsheetApp::with_demonstration().with_saved_workspace_layout(Some(&storage));
        let column = add_packed_column(&mut app);
        app.editor_mut().select(Some(Selection::Unit(column)));
        let mut h = harness_at_size(app, egui::Theme::Light, vec2(width, height));
        assert_eq!(h.ctx.zoom_factor(), f32::from(scale) / 100.0);
        h.get_by_label("Jump to Packing").focus();
        h.run();
        key(&mut h, Key::Enter);

        h.get_by_label("Browse packings").focus();
        h.run();
        key(&mut h, Key::Enter);
        let viewport = h.ctx.content_rect();
        let packing = h.get_by_role_and_label(Role::Dialog, "Packing catalog");
        for label in [
            "All packings",
            "Random",
            "Structured",
            "Use packing",
            "Cancel",
        ] {
            let rect = packing.get_by_label(label).rect();
            assert!(
                viewport.contains_rect(rect),
                "{theme} {scale}: {label} {rect:?}"
            );
        }
        packing.get_by_label("Super-Ring No. 0.3").focus();
        h.run();
        assert!(viewport.contains_rect(h.get_by_label("Super-Ring No. 0.3").rect()));
        key(&mut h, Key::Enter);
        let packing = h.get_by_role_and_label(Role::Dialog, "Packing catalog");
        assert!(
            packing
                .get_by_label("Use packing")
                .accesskit_node()
                .is_disabled()
        );
        let cancel = packing.get_by_label("Cancel").rect();
        assert!(viewport.contains_rect(cancel));
        click_at(&mut h, cancel.center());
        assert!(
            h.query_by_role_and_label(Role::Dialog, "Packing catalog")
                .is_none()
        );

        h.get_by_label("Browse local catalog").focus();
        h.run();
        key(&mut h, Key::Enter);
        let local = h.get_by_role_and_label(Role::Dialog, "Local internals catalog");
        assert!(viewport.contains_rect(local.get_by_label("Load catalog JSON").rect()));
        let close = local.get_by_label("Close").rect();
        assert!(viewport.contains_rect(close));
        click_at(&mut h, close.center());
        assert!(
            h.query_by_role_and_label(Role::Dialog, "Local internals catalog")
                .is_none()
        );
    }
}

#[test]
fn snapshot_column_inspector_scrolled_light() {
    let mut app = FlowsheetApp::with_demonstration();
    let column = add_packed_column(&mut app);
    app.editor_mut().select(Some(Selection::Unit(column)));
    let mut h = harness_at_size(app, egui::Theme::Light, vec2(1070.0, 620.0));
    h.get_by_label("Jump to Packing").click_accesskit();
    h.run();
    // The light scrollbars render differently on Mesa and Windows.
    let name = if cfg!(windows) {
        "column_inspector_scrolled_light_windows"
    } else {
        "column_inspector_scrolled_light"
    };
    check_snapshot(&mut h, name);
}

#[test]
fn reactor_section_chip_reopens_its_reaction_pointer() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let (mut app, reactor) = reactor_flowsheet();
    app.editor_mut().select(Some(Selection::Unit(reactor)));
    let mut h = harness(app, egui::Theme::Dark);
    let section = |h: &Harness<FlowsheetApp>| {
        h.get_by_role_and_label(Role::Button, "Reactions")
            .accesskit_node()
            .data()
            .is_expanded()
    };
    h.get_by_role_and_label(Role::Button, "Reactions")
        .click_accesskit();
    h.run();
    assert_eq!(section(&h), Some(false));
    h.get_by_role_and_label(Role::Button, "Jump to Reactions")
        .click_accesskit();
    h.run();
    assert_eq!(section(&h), Some(true));
    h.get_by_role_and_label(Role::Button, "Edit in Properties → Reactions");
    h.get_by_role_and_label(Role::Button, "Jump to Results");
}

#[test]
fn every_reactor_opens_properties_reactions_from_the_inspector_and_commands() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_core::{ReactionDefinition, ReactionKind, ReactionLibrary};

    const COMMAND: &str = "Edit in Properties → Reactions";
    let themes = [
        "LightClassic",
        "DarkClassic",
        "Blueprint",
        "DraftingPaper",
        "HighContrast",
    ];
    for (kind, theme) in UnitKind::ALL
        .into_iter()
        .filter(|kind| kind.group() == flowsheet_core::UnitGroup::Reactors)
        .zip(themes.into_iter().cycle())
    {
        let mut app = FlowsheetApp::with_demonstration();
        let ed = app.editor_mut();
        let unit = ed.add_unit_at(kind, egui::pos2(0.0, -160.0));
        let mut spec = ed.fs.unit(unit).unwrap().spec.clone();
        if let Some((kind, _)) = spec.reaction_set() {
            let mut library = ReactionLibrary::default();
            library
                .add_set("Unrelated set".into(), ReactionKind::Conversion)
                .unwrap();
            let definition = match kind {
                flowsheet_core::ReactionKind::Conversion => {
                    ReactionDefinition::Conversion(Vec::new())
                }
                flowsheet_core::ReactionKind::Equilibrium => {
                    ReactionDefinition::Equilibrium(flowsheet_core::EquilibriumReaction {
                        coefficients: Vec::new(),
                        constant: flowsheet_core::EquilibriumConstant::GibbsEnergy,
                    })
                }
                flowsheet_core::ReactionKind::Kinetic => {
                    ReactionDefinition::Kinetic(flowsheet_core::KineticReaction {
                        orders_from_stoichiometry: false,
                        coefficients: Vec::new(),
                        phase: Default::default(),
                        basis: Default::default(),
                        rate_basis: Default::default(),
                        rate: flowsheet_core::RateLaw::PowerLaw {
                            forward: Default::default(),
                            reverse: None,
                        },
                    })
                }
            };
            let (set, _) = add_test_reaction(&mut library, "Shared set", definition);
            ed.fs.set_reactions(library);
            spec.set_reaction_set(Some(set));
            ed.fs.set_spec(unit, spec);
        }
        ed.select(Some(Selection::Unit(unit)));

        let storage = LayoutStorage(BTreeMap::from([("desktop_theme_v1".into(), theme.into())]));
        let mut h = harness(
            app.with_saved_workspace_layout(Some(&storage)),
            egui::Theme::Light,
        );
        h.get_by_role_and_label(Role::Button, "Jump to Reactions")
            .click_accesskit();
        h.run();
        if kind == UnitKind::GibbsReactor {
            h.get_by_role_and_label(Role::Button, "Edit components");
        }
        h.get_by_role_and_label(Role::Button, COMMAND)
            .click_accesskit();
        h.run();
        let check_section = |h: &Harness<FlowsheetApp>| {
            let panel = h.get_by_role_and_label(Role::TabPanel, "Reactions");
            if let Some((kind, _)) = h
                .state()
                .editor()
                .fs
                .unit(unit)
                .unwrap()
                .spec
                .reaction_set()
            {
                let label = format!("Shared set · {kind}");
                let set = panel.get_by_role_and_label(Role::Button, &label);
                assert_eq!(set.accesskit_node().data().is_expanded(), Some(true));
                let decoy = panel.get_by_role_and_label(Role::Button, "Unrelated set · Conversion");
                assert_eq!(decoy.accesskit_node().data().is_expanded(), Some(false));
            } else {
                panel.get_by_label("Create a reaction set to add reactions.");
            }
        };
        check_section(&h);
        h.get_by_role_and_label(Role::Tab, "Flowsheet").click();
        h.run();
        let center = to_screen(&h, h.state().editor().layout[&unit]);
        right_click_at(&mut h, center);
        h.get_by_role_and_label(Role::Menu, "Unit context menu")
            .get_by_role_and_label(Role::MenuItem, COMMAND)
            .click();
        h.run();
        check_section(&h);
        h.get_by_role_and_label(Role::Tab, "Flowsheet").click();
        h.run();
        open_command_search(&mut h);
        search_for(&mut h, "edit in properties reactions");
        h.get_by_role_and_label(Role::ListItem, COMMAND);
        key(&mut h, Key::Enter);
        check_section(&h);
    }
}

#[test]
fn reactor_reaction_guidance_creates_the_right_set_and_reveals_an_empty_set() {
    use egui::accesskit::Role;
    use flowsheet_core::ReactionKind;

    for (unit_kind, reaction_kind, theme) in [
        (UnitKind::Cstr, ReactionKind::Kinetic, "LightClassic"),
        (
            UnitKind::PlugFlowReactor,
            ReactionKind::Kinetic,
            "DarkClassic",
        ),
        (UnitKind::BatchReactor, ReactionKind::Kinetic, "Blueprint"),
        (
            UnitKind::ConversionReactor,
            ReactionKind::Conversion,
            "DraftingPaper",
        ),
        (
            UnitKind::EquilibriumReactor,
            ReactionKind::Equilibrium,
            "HighContrast",
        ),
    ] {
        let mut app = FlowsheetApp::with_demonstration();
        let ed = app.editor_mut();
        let reactor = ed.add_unit_at(unit_kind, egui::pos2(0.0, -160.0));
        ed.select(Some(Selection::Unit(reactor)));
        let storage = LayoutStorage(BTreeMap::from([("desktop_theme_v1".into(), theme.into())]));
        let mut h = harness(
            app.with_saved_workspace_layout(Some(&storage)),
            egui::Theme::Light,
        );
        h.get_by_label("Jump to Reactions").click_accesskit();
        h.run();
        let kind_name = reaction_kind.to_string().to_lowercase();
        h.get_by_label(&format!(
            "This reactor needs a {kind_name} reaction set with at least one reaction."
        ));
        h.get_by_role_and_label(Role::Button, "Edit in Properties → Reactions")
            .click_accesskit();
        h.run();
        h.get_by_role_and_label(Role::Button, "New reaction set")
            .click_accesskit();
        h.run();
        h.get_by_role_and_label(Role::Button, "Create set")
            .click_accesskit();
        h.run();
        let (id, set) = h
            .state()
            .editor()
            .fs
            .reactions()
            .sets()
            .iter()
            .next()
            .unwrap();
        assert_eq!(set.kind, reaction_kind);
        let id = *id;
        if unit_kind == UnitKind::Cstr {
            let ed = h.state_mut().editor_mut();
            let mut spec = ed.fs.unit(reactor).unwrap().spec.clone();
            spec.set_reaction_set(Some(id));
            ed.fs.set_spec(reactor, spec);
            h.get_by_role_and_label(Role::Tab, "Flowsheet")
                .click_accesskit();
            h.run();
            h.get_by_label("Jump to Reactions").click_accesskit();
            h.run();
            h.get_by_label("The assigned set is empty. Open Reactions and use Add reaction.");
            h.get_by_role_and_label(Role::Button, "Edit in Properties → Reactions")
                .click_accesskit();
            h.run();
            assert!(
                h.get_by_role_and_label(Role::Button, "Add reaction")
                    .is_focused()
            );
            key(&mut h, Key::Enter);
            let library = h.state().editor().fs.reactions();
            assert_eq!(library.sets()[&id].reactions.len(), 1);
        }
    }
}

#[test]
fn reactor_reaction_link_opens_the_corresponding_definition() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_core::NamedReaction;

    let (mut app, reactor) = reactor_flowsheet();
    let ed = app.editor_mut();
    let (_, set) = ed.fs.unit(reactor).unwrap().spec.reaction_set().unwrap();
    let set = set.unwrap();
    let mut library = ed.fs.reactions().clone();
    let original = library.sets()[&set].reactions[0];
    let definition = library.reactions()[&original].definition.clone();
    let second = library
        .add_reaction(NamedReaction {
            source: None,
            name: "Second combustion reaction".into(),
            definition,
        })
        .unwrap();
    assert!(library.include(set, second));
    ed.fs.set_reactions(library);
    ed.select(Some(Selection::Unit(reactor)));

    let mut h = harness_at_size(app, egui::Theme::Light, vec2(800.0, 500.0));
    h.get_by_role_and_label(Role::Button, "Jump to Reactions")
        .click_accesskit();
    h.run();
    h.get_by_role_and_label(Role::Link, "Second combustion reaction")
        .click_accesskit();
    h.run();
    let panel = h.get_by_role_and_label(Role::TabPanel, "Reactions");
    let reaction = "Second combustion reaction, CH₄ + 2 O₂ → CO₂ + 2 H₂O, ✔ Balanced";
    for label in ["Combustion · Conversion", reaction] {
        let button = panel.get_by_role_and_label(Role::Button, label);
        assert_eq!(button.accesskit_node().data().is_expanded(), Some(true));
    }
    assert!(
        panel
            .get_by_role_and_label(Role::Button, reaction)
            .is_focused()
    );
    panel.get_by_role_and_label(Role::TextInput, "Equation");
}

const METHANE_ROW: &str = "Reaction 1, CH₄ + 2 O₂ → CO₂ + 2 H₂O, ✔ Balanced";

fn open_reaction_properties(h: &mut Harness<FlowsheetApp>) {
    h.get_by_role_and_label(
        egui::accesskit::Role::Button,
        "Edit in Properties → Reactions",
    )
    .click_accesskit();
    h.run();
}

#[test]
fn reaction_catalog_picker() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_core::{
        Arrhenius, ConcentrationBasis, Correlation, EquilibriumConstant, EquilibriumReaction,
        KineticReaction, RateBasis, RateLaw, RateTerm, ReactingPhase, ReactionDefinition,
        ReactionKind,
    };

    const SCENARIO: &str = "THERMO_UI_TEST_REACTION_CATALOG";
    const PICKER: &str = "Reaction catalog";
    const OPEN: &str = "Add from reaction catalog";
    const KINETIC: &str = "Methane oxidation";
    const EQUILIBRIUM: &str = "Reverse methane oxidation";
    const MISSING: &str = "Water-gas shift";

    // The catalog is sampled once per process, so each health state gets its own process.
    let Ok(scenario) = std::env::var(SCENARIO) else {
        let dir =
            std::env::temp_dir().join(format!("thermo-ui-reaction-catalog-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("catalog.json");
        let run = |scenario: &str, configured: bool| {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child
                .args(["--exact", "reaction_catalog_picker"])
                .env(SCENARIO, scenario)
                .env("XDG_DATA_HOME", &dir)
                .env("LOCALAPPDATA", &dir);
            if configured {
                child.env("FLOWSHEET_LOCAL_CATALOG", &path);
            } else {
                child.env_remove("FLOWSHEET_LOCAL_CATALOG");
            }
            let result = child.output().unwrap();
            assert!(
                result.status.success(),
                "{scenario}: {}\n{}",
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            );
        };
        run("absent", false);
        run("missing", true);
        std::fs::write(&path, "broken json").unwrap();
        run("broken", true);
        std::fs::write(&path, include_bytes!("fixtures/reaction-catalog.json")).unwrap();
        run("loaded", true);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
        return;
    };

    let (mut app, reactor) = reactor_flowsheet();
    let ed = app.editor_mut();
    ed.select(Some(Selection::Unit(reactor)));
    let (_, conversion) = ed.fs.unit(reactor).unwrap().spec.reaction_set().unwrap();
    let conversion = conversion.unwrap();
    let mut library = ed.fs.reactions().clone();
    let kinetic = library
        .add_set("Rate test".into(), ReactionKind::Kinetic)
        .unwrap();
    let equilibrium = library
        .add_set("Equilibrium test".into(), ReactionKind::Equilibrium)
        .unwrap();
    let coefficients = library.reactions()[&library.sets()[&conversion].reactions[0]]
        .definition
        .coefficients()
        .to_vec();
    ed.fs.set_reactions(library);
    let mut h = harness(app, egui::Theme::Light);
    open_reaction_properties(&mut h);
    match scenario.as_str() {
        "absent" => {
            h.get_by_label(
                "No local reaction catalog configured. Import one from an Aspen export.",
            );
            h.get_by_role_and_label(Role::Link, "Catalog setup");
            assert!(
                h.get_by_role_and_label(Role::Button, OPEN)
                    .accesskit_node()
                    .is_disabled()
            );
            return;
        }
        "missing" => {
            h.get_by_label_contains("Local reaction catalog could not be loaded.");
            h.get_by_label_contains("configured file is missing");
            return;
        }
        "broken" => {
            h.get_by_label_contains("Local reaction catalog could not be loaded.");
            h.get_by_label_contains("line 1 column");
            return;
        }
        "loaded" => {}
        _ => panic!("unknown reaction catalog scenario"),
    }

    let open = |h: &mut Harness<FlowsheetApp>| {
        h.get_by_role_and_label(Role::Button, OPEN)
            .click_accesskit();
        h.run();
        assert!(
            h.get_by_role_and_label(Role::Dialog, PICKER)
                .get_by_role_and_label(Role::TextInput, "Search reactions")
                .is_focused()
        );
    };
    let select = |h: &mut Harness<FlowsheetApp>, entry| {
        h.get_by_role_and_label(Role::Dialog, PICKER)
            .get_by_role_and_label(Role::RadioButton, entry)
            .click_accesskit();
        h.run();
    };
    let add = |h: &mut Harness<FlowsheetApp>| {
        h.get_by_role_and_label(Role::Dialog, PICKER)
            .get_by_role_and_label(Role::Button, "Add")
            .click_accesskit();
        h.run();
        assert!(h.query_by_role(Role::Dialog).is_none());
    };
    let click_set = |h: &mut Harness<FlowsheetApp>, name| {
        h.get_by_role_and_label(Role::Button, name)
            .click_accesskit();
        h.run();
    };

    for theme in [
        "Dark Classic",
        "Blueprint",
        "Drafting Paper",
        "High Contrast",
        "Light Classic",
    ] {
        open_menu_path(&mut h, &["View", "Theme"]);
        h.get_by_role_and_label(Role::MenuItemRadio, theme).click();
        h.run();
        open(&mut h);
        let dialog = h.get_by_role_and_label(Role::Dialog, PICKER);
        dialog.get_by_label("Synthetic rate study");
        dialog.get_by_label("Synthetic equilibrium study");
        assert!(dialog.query_by_label(MISSING).is_none());
        key(&mut h, Key::Escape);
        h.run();
        assert!(h.query_by_role(Role::Dialog).is_none());
        assert!(h.get_by_role_and_label(Role::Button, OPEN).is_focused());
    }

    open(&mut h);
    h.event(Event::PointerGone);
    h.run();
    check_snapshot(&mut h, "reaction_catalog_light");
    h.get_by_role_and_label(Role::CheckBox, "Show 1 entry with missing components")
        .click_accesskit();
    h.run();
    let dialog = h.get_by_role_and_label(Role::Dialog, PICKER);
    assert!(
        dialog
            .get_by_role_and_label(Role::RadioButton, MISSING)
            .accesskit_node()
            .is_disabled()
    );
    dialog.get_by_label("Missing project components · carbon monoxide, hydrogen");

    for (query, expected) in [
        ("synthetic RATE study", KINETIC),
        ("reverse methane oxidation", EQUILIBRIUM),
        ("CH4 + 2 O₂ -> CO2", KINETIC),
        ("carbon monoxide + water", MISSING),
    ] {
        h.get_by_role_and_label(Role::TextInput, "Search reactions")
            .focus();
        h.run();
        key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
        h.event(Event::Text(query.into()));
        h.run();
        let dialog = h.get_by_role_and_label(Role::Dialog, PICKER);
        dialog.get_by_role_and_label(Role::RadioButton, expected);
        if matches!(expected, KINETIC | EQUILIBRIUM) {
            assert!(dialog.query_by_label(MISSING).is_none());
        }
        if query == "synthetic RATE study" {
            assert!(dialog.query_by_label(EQUILIBRIUM).is_none());
        }
    }
    key(&mut h, Key::Escape);
    open(&mut h);
    h.event(Event::Text("synthetic rate study".into()));
    h.run();
    key(&mut h, Key::Tab);
    assert!(
        h.get_by_role_and_label(Role::RadioButton, KINETIC)
            .is_focused()
    );
    key(&mut h, Key::Space);
    h.get_by_label("Only stoichiometry will be copied into this conversion set.");
    add(&mut h);
    h.get_by_label("Source · Synthetic rate study");

    click_set(&mut h, "Combustion · Conversion");
    click_set(&mut h, "Equilibrium test · Equilibrium");
    open(&mut h);
    select(&mut h, KINETIC);
    h.get_by_label("This entry carries kinetics. Choose a kinetic or conversion set.");
    assert!(
        h.get_by_role_and_label(Role::Button, "Add")
            .accesskit_node()
            .is_disabled()
    );
    assert!(
        h.state().editor().fs.reactions().sets()[&equilibrium]
            .reactions
            .is_empty()
    );
    select(&mut h, EQUILIBRIUM);
    add(&mut h);

    click_set(&mut h, "Equilibrium test · Equilibrium");
    click_set(&mut h, "Rate test · Kinetic");
    open(&mut h);
    select(&mut h, KINETIC);
    add(&mut h);

    let project = h.state().editor().to_project().unwrap();
    let json = project.to_json().unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&json).unwrap()["format_version"],
        5
    );
    let restored = flowsheet_project::Project::from_json(&json).unwrap();
    let library = restored.flowsheet.reactions();
    let added_to = |set| &library.reactions()[library.sets()[&set].reactions.last().unwrap()];
    let conversion_reaction = added_to(conversion);
    assert_eq!(
        conversion_reaction.source.as_deref(),
        Some("Synthetic rate study")
    );
    assert_eq!(
        conversion_reaction.definition,
        ReactionDefinition::Conversion(coefficients.clone())
    );
    let equilibrium_reaction = added_to(equilibrium);
    assert_eq!(
        equilibrium_reaction.source.as_deref(),
        Some("Synthetic equilibrium study")
    );
    assert_eq!(
        equilibrium_reaction.definition,
        ReactionDefinition::Equilibrium(EquilibriumReaction {
            coefficients: vec![
                ("carbon-dioxide".into(), -1.0),
                ("water".into(), -2.0),
                ("methane".into(), 1.0),
                ("oxygen".into(), 2.0)
            ],
            constant: EquilibriumConstant::Correlation(Correlation {
                a: 3.0,
                b: -2000.0,
                c: 0.5,
                d: -0.001
            }),
        })
    );
    let kinetic_reaction = added_to(kinetic);
    assert_eq!(
        kinetic_reaction.source.as_deref(),
        Some("Synthetic rate study")
    );
    assert_eq!(
        kinetic_reaction.definition,
        ReactionDefinition::Kinetic(KineticReaction {
            coefficients,
            orders_from_stoichiometry: false,
            phase: ReactingPhase::Vapor,
            basis: ConcentrationBasis::PartialPressure,
            rate_basis: RateBasis::CatalystMass,
            rate: RateLaw::PowerLaw {
                forward: RateTerm {
                    constant: Arrhenius {
                        pre_exponential: Some(0.000024),
                        activation_energy_j_mol: 36000.0,
                        temperature_exponent: 0.5,
                        reference_temperature_k: Some(700.0),
                    },
                    orders: vec![("methane".into(), 0.75), ("oxygen".into(), 1.5)],
                },
                reverse: Some(RateTerm {
                    constant: Arrhenius {
                        pre_exponential: Some(0.000003),
                        activation_energy_j_mol: 52000.0,
                        temperature_exponent: 1.25,
                        reference_temperature_k: None,
                    },
                    orders: vec![("carbon-dioxide".into(), 1.0), ("water".into(), 0.5)],
                }),
            },
        })
    );
}

fn click_reaction_action(h: &mut Harness<FlowsheetApp>, reaction: &str, action: &str) {
    use egui::accesskit::Role;
    h.get_by_role_and_label(Role::Button, &format!("Actions for {reaction}"))
        .click_accesskit();
    h.run();
    h.get_by_role_and_label(Role::MenuItem, action)
        .click_accesskit();
    h.run();
}

#[test]
fn reaction_actions_are_undoable_including_confirmed_removals() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_core::{NamedReaction, ReactionKind};

    let (mut app, reactor) = reactor_flowsheet();
    let ed = app.editor_mut();
    let (_, set) = ed.fs.unit(reactor).unwrap().spec.reaction_set().unwrap();
    let set = set.unwrap();
    let mut library = ed.fs.reactions().clone();
    let first = library.sets()[&set].reactions[0];
    let backup = library
        .add_set("Backup".into(), ReactionKind::Conversion)
        .unwrap();
    let second = library
        .add_reaction(NamedReaction {
            source: None,
            name: "Second reaction".into(),
            definition: library.reactions()[&first].definition.clone(),
        })
        .unwrap();
    assert!(library.include(set, second));
    ed.fs.set_reactions(library.clone());
    ed.select(Some(Selection::Unit(reactor)));

    let mut h = harness(app, egui::Theme::Light);
    open_reaction_properties(&mut h);
    let unchanged = |h: &Harness<FlowsheetApp>| {
        let current = h.state().editor().fs.reactions();
        assert_eq!(current.sets(), library.sets());
        assert_eq!(current.reactions(), library.reactions());
    };
    let undo = |h: &mut Harness<FlowsheetApp>, title: &str| {
        open_menu_path(h, &["Edit"]);
        h.get_by_role_and_label(Role::MenuItem, title).click();
        h.run();
        unchanged(h);
    };

    h.get_by_role_and_label(Role::TextInput, "Set name").focus();
    h.run();
    key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
    h.event(Event::Text("Combustion tests".into()));
    h.run();
    assert_eq!(
        h.state().editor().fs.reactions().sets()[&set].name,
        "Combustion tests"
    );
    undo(&mut h, "Undo rename reaction set");

    click_reaction_action(&mut h, "Reaction 1", "Rename");
    h.get_by_role_and_label(Role::Dialog, "Rename reaction")
        .get_by_role_and_label(Role::TextInput, "Reaction name");
    key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
    h.event(Event::Text("Methane combustion".into()));
    h.run();
    key(&mut h, Key::Enter);
    assert_eq!(
        h.state().editor().fs.reactions().reactions()[&first].name,
        "Methane combustion"
    );
    undo(&mut h, "Undo rename reaction");

    click_reaction_action(&mut h, "Reaction 1", "Duplicate");
    let current = h.state().editor().fs.reactions();
    let copy = current.sets()[&set].reactions[2];
    assert_eq!(current.reactions()[&copy].name, "Reaction 1 copy");
    assert_eq!(
        current.reactions()[&copy].definition,
        library.reactions()[&first].definition
    );
    undo(&mut h, "Undo duplicate reaction");

    let position = h
        .get_by_role_and_label(Role::Button, METHANE_ROW)
        .rect()
        .center();
    right_click_at(&mut h, position);
    assert!(
        h.get_by_role_and_label(Role::Menu, "Reaction context menu")
            .get_by_role_and_label(Role::MenuItem, "Move up")
            .accesskit_node()
            .is_disabled()
    );
    h.get_by_role_and_label(Role::MenuItem, "Move down")
        .click_accesskit();
    h.run();
    assert_eq!(
        h.state().editor().fs.reactions().sets()[&set].reactions,
        [second, first]
    );
    undo(&mut h, "Undo move reaction");

    click_reaction_action(&mut h, "Second reaction", "Move up");
    assert_eq!(
        h.state().editor().fs.reactions().sets()[&set].reactions,
        [second, first]
    );
    undo(&mut h, "Undo move reaction");

    click_reaction_action(&mut h, "Reaction 1", "Add to set");
    h.get_by_role_and_label(Role::Dialog, "Add reaction to set")
        .get_by_role_and_label(Role::Button, "Backup")
        .click_accesskit();
    h.run();
    assert_eq!(
        h.state().editor().fs.reactions().sets()[&backup].reactions,
        [first]
    );
    undo(&mut h, "Undo add reaction to set");

    let tag = h.state().editor().fs.unit(reactor).unwrap().name.clone();
    click_reaction_action(&mut h, "Reaction 1", "Remove");
    let dialog = h.get_by_role_and_label(Role::Dialog, "Remove reaction from set?");
    dialog.get_by_label(&format!("Used by {tag}."));
    assert!(
        dialog
            .get_by_role_and_label(Role::Button, "Cancel")
            .is_focused()
    );
    key(&mut h, Key::Escape);
    unchanged(&h);
    click_reaction_action(&mut h, "Reaction 1", "Remove");
    h.get_by_role_and_label(Role::Dialog, "Remove reaction from set?")
        .get_by_role_and_label(Role::Button, "Remove from set")
        .click_accesskit();
    h.run();
    assert_eq!(
        h.state().editor().fs.reactions().sets()[&set].reactions,
        [second]
    );
    undo(&mut h, "Undo remove reaction from set");

    click_reaction_action(&mut h, "Reaction 1", "Remove");
    h.get_by_role_and_label(Role::Dialog, "Remove reaction from set?")
        .get_by_role_and_label(Role::Button, "Delete reaction")
        .click_accesskit();
    h.run();
    assert!(
        !h.state()
            .editor()
            .fs
            .reactions()
            .reactions()
            .contains_key(&first)
    );
    undo(&mut h, "Undo delete reaction");

    h.get_by_role_and_label(Role::Button, "Delete set")
        .click_accesskit();
    h.run();
    let dialog = h.get_by_role_and_label(Role::Dialog, "Delete reaction set?");
    dialog.get_by_label_contains(&tag);
    dialog
        .get_by_role_and_label(Role::Button, "Delete set")
        .click_accesskit();
    h.run();
    assert!(!h.state().editor().fs.reactions().sets().contains_key(&set));
    undo(&mut h, "Undo delete reaction set");
}

#[test]
fn reaction_rows_support_keyboard_navigation_and_command_search() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let (mut app, reactor) = reactor_flowsheet();
    let ed = app.editor_mut();
    ed.select(Some(Selection::Unit(reactor)));
    let mut library = ed.fs.reactions().clone();
    let (&set, reactions) = library.sets().first_key_value().unwrap();
    let first = reactions.reactions[0];
    let mut copy = library.reactions()[&first].clone();
    copy.name = "Second reaction".into();
    let second = library.add_reaction(copy).unwrap();
    assert!(library.include(set, second));
    ed.fs.set_reactions(library);

    let mut h = harness(app, egui::Theme::Light);
    open_reaction_properties(&mut h);
    assert!(
        h.get_by_role_and_label(Role::Button, "Combustion · Conversion")
            .is_focused()
    );
    key(&mut h, Key::ArrowDown);
    assert!(
        h.get_by_role_and_label(Role::Button, METHANE_ROW)
            .is_focused()
    );
    key(&mut h, Key::Enter);
    assert_eq!(
        h.get_by_role_and_label(Role::Button, METHANE_ROW)
            .accesskit_node()
            .data()
            .is_expanded(),
        Some(true)
    );
    h.get_by_role_and_label(Role::TextInput, "Equation");
    key(&mut h, Key::ArrowDown);
    let second_row = "Second reaction, CH₄ + 2 O₂ → CO₂ + 2 H₂O, ✔ Balanced";
    assert!(
        h.get_by_role_and_label(Role::Button, second_row)
            .is_focused()
    );
    key(&mut h, Key::Enter);
    assert_eq!(
        h.get_by_role_and_label(Role::Button, METHANE_ROW)
            .accesskit_node()
            .data()
            .is_expanded(),
        Some(false)
    );
    assert_eq!(
        h.get_by_role_and_label(Role::Button, second_row)
            .accesskit_node()
            .data()
            .is_expanded(),
        Some(true)
    );
    h.get_by_role_and_label(Role::TextInput, "Equation");
    open_command_search(&mut h);
    search_for(&mut h, "move reaction up");
    h.get_by_role_and_label(Role::ListItem, "Move reaction up");
    key(&mut h, Key::Enter);
    assert_eq!(
        h.state().editor().fs.reactions().sets()[&set].reactions,
        [second, first]
    );
    key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
    assert_eq!(
        h.state().editor().fs.reactions().sets()[&set].reactions,
        [first, second]
    );
}

#[test]
fn reaction_equation_drafts_follow_the_reaction_across_set_views() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_core::ReactionKind;

    let (mut app, reactor) = reactor_flowsheet();
    let ed = app.editor_mut();
    ed.select(Some(Selection::Unit(reactor)));
    let mut library = ed.fs.reactions().clone();
    let (&set, reactions) = library.sets().first_key_value().unwrap();
    let first = reactions.reactions[0];
    let applied = library.reactions()[&first].clone();
    let mut second = applied.clone();
    second.name = "Second reaction".into();
    let second = library.add_reaction(second).unwrap();
    let backup = library
        .add_set("Backup".into(), ReactionKind::Conversion)
        .unwrap();
    assert!(library.include(set, second));
    assert!(library.include(backup, first));
    ed.fs.set_reactions(library);
    let path = std::env::temp_dir().join(format!(
        "thermo-desktop-reaction-drafts-{}.flowsheet.json",
        std::process::id()
    ));
    ed.save_to(&path).unwrap();
    std::fs::remove_file(path).unwrap();

    let mut h = harness(app, egui::Theme::Light);
    open_reaction_properties(&mut h);
    let click = |h: &mut Harness<FlowsheetApp>, label: &str| {
        h.get_by_role_and_label(Role::Button, label)
            .click_accesskit();
        h.run();
    };
    click(&mut h, METHANE_ROW);
    let incomplete = "CH4 +";
    type_reaction_equation(&mut h, incomplete);
    let pending = "Reaction 1, CH₄ + 2 O₂ → CO₂ + 2 H₂O, Equation error, Unapplied equation";
    let assert_draft = |h: &Harness<FlowsheetApp>| {
        let equation = h.get_by_role_and_label(Role::TextInput, "Equation");
        assert_eq!(equation.accesskit_node().data().value(), Some(incomplete));
        h.get_by_label("Use = or -> between reactants and products.");
    };
    click(&mut h, "Combustion · Conversion");
    click(&mut h, "Backup · Conversion");
    click(&mut h, pending);
    assert_draft(&h);
    click(&mut h, "Backup · Conversion");
    click(&mut h, "Combustion · Conversion");
    click(
        &mut h,
        "Second reaction, CH₄ + 2 O₂ → CO₂ + 2 H₂O, ✔ Balanced",
    );
    assert_ne!(
        h.get_by_role_and_label(Role::TextInput, "Equation")
            .accesskit_node()
            .data()
            .value(),
        Some(incomplete)
    );
    click(&mut h, pending);
    assert_draft(&h);

    key_with_modifiers(&mut h, Key::O, Modifiers::COMMAND);
    h.get_by_role_and_label(Role::Dialog, "Unapplied reaction equations");
    click(&mut h, "Keep editing");
    assert_draft(&h);
    assert!(!h.state().editor().is_modified());
    h.input_mut()
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .events
        .push(egui::ViewportEvent::Close);
    h.run();
    h.get_by_role_and_label(Role::Dialog, "Unapplied reaction equations");
    click(&mut h, "Keep editing");
    assert_draft(&h);
    click(&mut h, "Discard equation draft");
    h.get_by_role_and_label(Role::Button, METHANE_ROW);
    assert_eq!(
        h.state().editor().fs.reactions().reactions()[&first],
        applied
    );

    type_reaction_equation(&mut h, incomplete);
    key_with_modifiers(&mut h, Key::N, Modifiers::COMMAND);
    for label in ["methane", "Choose property package", "PR-BM", "Create"] {
        h.get_by_label(label).click();
        h.run();
    }
    h.get_by_role_and_label(Role::Dialog, "Unapplied reaction equations");
    click(&mut h, "Discard equation drafts and continue");
    assert!(h.state().editor().fs.reactions().reactions().is_empty());
}

fn type_reaction_equation(h: &mut Harness<FlowsheetApp>, equation: &str) {
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Equation")
        .focus();
    h.run();
    key_with_modifiers(h, Key::A, Modifiers::COMMAND);
    h.event(Event::Text(equation.into()));
    h.run();
}

#[test]
fn typed_reaction_equation_previews_balance_and_changes_kinetic_direction_on_apply() {
    use egui::accesskit::Role;

    let (mut app, reactor) = shift_flowsheet(UnitKind::Cstr);
    let ed = app.editor_mut();
    ed.select(Some(Selection::Unit(reactor)));
    let mut library = ed.fs.reactions().clone();
    let id = *library.reactions().keys().next().unwrap();
    library
        .reaction_mut(id)
        .unwrap()
        .definition
        .set_kinetic_reversible(false);
    ed.fs.set_reactions(library);
    let mut h = harness(app, egui::Theme::Light);
    open_reaction_properties(&mut h);
    h.get_by_role_and_label(Role::Button, "Reaction 1, CO + H₂O → CO₂ + H₂, ✔ Balanced")
        .click_accesskit();
    h.run();
    let definition = |h: &Harness<FlowsheetApp>| {
        h.state()
            .editor()
            .fs
            .reactions()
            .reactions()
            .values()
            .next()
            .unwrap()
            .definition
            .clone()
    };
    let original = definition(&h);
    h.get_by_role_and_label(Role::TextInput, "carbon monoxide");
    h.get_by_role_and_label(Role::TextInput, "water");
    h.get_by_role_and_label(Role::Button, "Remove water");
    h.get_by_role_and_label(Role::ComboBox, "Add component to reactants");
    type_reaction_equation(&mut h, "CO + imaginary = CO2 + H2");
    h.get_by_label("Unknown component ‘imaginary’.");
    assert_eq!(definition(&h), original);
    type_reaction_equation(&mut h, "CO + H2O = CO2 + 2H2");
    h.get_by_label("Element balance · C 1 = 1 · H 2 ≠ 4 · O 2 = 2");
    assert_eq!(definition(&h), original);
    type_reaction_equation(&mut h, "CO + H2O = CO2 + H2");
    h.get_by_label("Element balance · C 1 = 1 · H 2 = 2 · O 2 = 2");
    h.get_by_role_and_label(Role::Button, "Apply equation")
        .click_accesskit();
    h.run();
    assert!(definition(&h).is_reversible());
    type_reaction_equation(&mut h, "CO + H2O -> CO2 + H2");
    key(&mut h, Key::Enter);
    assert!(!definition(&h).is_reversible());
    open_menu_path(&mut h, &["Edit"]);
    h.get_by_role_and_label(Role::MenuItem, "Undo edit reaction")
        .click();
    h.run();
    assert!(definition(&h).is_reversible());

    h.get_by_role_and_label(Role::TextInput, "carbon monoxide")
        .focus();
    h.run();
    key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
    h.event(Event::Text("2".into()));
    h.run();
    assert_eq!(
        definition(&h).coefficients()[0],
        ("carbon-monoxide".into(), -2.0)
    );
    h.get_by_label("Element balance · C 2 ≠ 1 · H 2 = 2 · O 3 ≠ 2");
    h.get_by_role_and_label(Role::ComboBox, "Add component to products")
        .click_accesskit();
    h.run();
    h.get_by_role_and_label(Role::Button, "nitrogen")
        .click_accesskit();
    h.run();
    h.get_by_role_and_label(Role::TextInput, "nitrogen");
    assert_eq!(
        definition(&h).coefficients().last(),
        Some(&("nitrogen".into(), 1.0))
    );
    h.get_by_role_and_label(Role::Button, "Remove nitrogen")
        .click_accesskit();
    h.run();
    assert!(
        !definition(&h)
            .coefficients()
            .iter()
            .any(|(id, _)| id == "nitrogen")
    );
}

#[test]
fn reaction_editor_at_double_scale_keeps_chemistry_fields_reachable() {
    use egui::accesskit::Role;

    let (mut app, reactor) = reactor_flowsheet();
    app.editor_mut().select(Some(Selection::Unit(reactor)));
    let storage = LayoutStorage(BTreeMap::from([
        ("desktop_theme_v1".into(), "Blueprint".into()),
        (
            "desktop_appearance_v1".into(),
            "(scale:200,density:Comfortable,smallest_text:12)".into(),
        ),
    ]));
    let mut h = harness(
        app.with_saved_workspace_layout(Some(&storage)),
        egui::Theme::Dark,
    );
    assert_eq!(h.ctx.zoom_factor(), 2.0);
    open_command_search(&mut h);
    search_for(&mut h, "edit in properties reactions");
    key(&mut h, Key::Enter);
    key(&mut h, Key::ArrowDown);
    assert!(
        h.get_by_role_and_label(Role::Button, METHANE_ROW)
            .is_focused()
    );
    key(&mut h, Key::Enter);
    h.get_by_role_and_label(Role::TextInput, "Equation");
    h.get_by_role_and_label(Role::TextInput, "methane");
    h.get_by_role_and_label(Role::TextInput, "water");
    h.get_by_role_and_label(Role::Button, "Actions for Reaction 1")
        .focus();
    h.run();
    key(&mut h, Key::Enter);
    h.get_by_role_and_label(Role::Menu, "Actions for Reaction 1")
        .get_by_role_and_label(Role::MenuItem, "Rename");
    key(&mut h, Key::ArrowDown);
    assert!(
        h.get_by_role_and_label(Role::MenuItem, "Rename")
            .is_focused()
    );
}

fn kinetic_editor(
    theme: egui::Theme,
    preset: Option<&str>,
    from_stoichiometry: bool,
) -> Harness<'static, FlowsheetApp> {
    use egui::accesskit::Role;
    use flowsheet_core::ReactionDefinition;

    let (mut app, reactor) = shift_flowsheet(UnitKind::Cstr);
    let ed = app.editor_mut();
    ed.select(Some(Selection::Unit(reactor)));
    if from_stoichiometry {
        let mut library = ed.fs.reactions().clone();
        let id = *library.reactions().keys().next().unwrap();
        let ReactionDefinition::Kinetic(r) = &mut library.reaction_mut(id).unwrap().definition
        else {
            panic!("expected kinetic reaction")
        };
        r.orders_from_stoichiometry = true;
        ed.fs.set_reactions(library);
    }
    if let Some(preset) = preset {
        let storage = LayoutStorage(BTreeMap::from([("desktop_theme_v1".into(), preset.into())]));
        app = app.with_saved_workspace_layout(Some(&storage));
    }
    let mut h = harness_at_size(app, theme, vec2(1280.0, 960.0));
    open_reaction_properties(&mut h);
    h.get_by_role_and_label(Role::Button, "Reaction 1, CO + H₂O ⇌ CO₂ + H₂, ✔ Balanced")
        .click_accesskit();
    h.run();
    h
}

#[test]
fn kinetic_editor_new_orders_follow_the_equation_until_edited() {
    use egui::accesskit::Role;
    use flowsheet_core::{RateLaw, ReactionDefinition};

    let mut h = kinetic_editor(egui::Theme::Light, None, false);
    h.get_by_role_and_label(Role::Button, "Add reaction")
        .click_accesskit();
    h.run();
    h.get_by_label("From stoichiometry");
    h.get_by_role_and_label(Role::TextInput, "Equation").focus();
    h.run();
    key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
    h.event(Event::Text("2 CO + 2 H2O = 2 CO2 + 2 H2".into()));
    h.run();
    h.get_by_role_and_label(Role::Button, "Apply equation")
        .click_accesskit();
    h.run();
    assert_eq!(h.get_all_by_label("m^9/(mol³·s)").count(), 2);
    h.get_by_role_and_label(Role::Button, "Edit orders").focus();
    h.run();
    key(&mut h, Key::Enter);

    let reaction = &h
        .state()
        .editor()
        .fs
        .reactions()
        .reactions()
        .values()
        .last()
        .unwrap()
        .definition;
    let ReactionDefinition::Kinetic(r) = reaction else {
        panic!("expected kinetic reaction")
    };
    assert!(!r.orders_from_stoichiometry);
    let RateLaw::PowerLaw {
        forward,
        reverse: Some(reverse),
    } = &r.rate
    else {
        panic!("expected reversible power law")
    };
    assert_eq!(
        forward.orders,
        [("carbon-monoxide".into(), 2.0), ("water".into(), 2.0)]
    );
    assert_eq!(
        reverse.orders,
        [("carbon-dioxide".into(), 2.0), ("hydrogen".into(), 2.0)]
    );
}

#[test]
fn kinetic_editor_displays_and_edits_arrhenius_in_selected_units() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_core::{RateLaw, ReactionDefinition};

    for (theme, preset) in [
        (egui::Theme::Light, None),
        (egui::Theme::Dark, None),
        (egui::Theme::Dark, Some("Blueprint")),
        (egui::Theme::Light, Some("DraftingPaper")),
        (egui::Theme::Dark, Some("HighContrast")),
    ] {
        let mut h = kinetic_editor(theme, preset, false);
        assert_eq!(h.get_all_by_label("mol/(m³·s·Pa²)").count(), 2);
        let field = |h: &Harness<FlowsheetApp>, label: &str, value: f64, symbol: &str| {
            let node = h
                .get_all_by_role_and_label(Role::SpinButton, label)
                .next()
                .unwrap();
            let node = node.accesskit_node();
            assert!((node.data().numeric_value().unwrap() - value).abs() < 1e-10);
            assert!(node.data().description().unwrap().ends_with(symbol));
        };
        field(&h, "E", 50.0_f64, "kJ/mol");
        field(&h, "T ref", 226.85, "°C");
        if theme == egui::Theme::Light && preset.is_none() {
            h.get_all_by_role_and_label(Role::SpinButton, "E")
                .next()
                .unwrap()
                .set_value_accesskit(65.0);
            h.get_all_by_role_and_label(Role::SpinButton, "T ref")
                .next()
                .unwrap()
                .set_value_accesskit(200.0);
            h.run();
            let definition = &h
                .state()
                .editor()
                .fs
                .reactions()
                .reactions()
                .values()
                .next()
                .unwrap()
                .definition;
            let ReactionDefinition::Kinetic(r) = definition else {
                panic!("expected kinetic reaction")
            };
            let RateLaw::PowerLaw { forward, .. } = &r.rate else {
                panic!("expected power law")
            };
            assert_eq!(forward.constant.activation_energy_j_mol, 65_000.0);
            assert_eq!(forward.constant.reference_temperature_k, Some(473.15));

            open_units_preferences(&mut h);
            choose_preference(&mut h, "Quantity", "Activation energy");
            choose_preference(&mut h, "Display unit", "J/mol");
            h.get_by_label("Close").click_accesskit();
            h.run();
            field(&h, "E", 65_000.0, "J/mol");
            field(&h, "T ref", 200.0, "°C");
            switch_to_si(&mut h);
            field(&h, "T ref", 473.15, "K");
        }
    }
}

#[test]
fn kinetic_editor_keeps_both_rate_law_variants() {
    use egui::accesskit::Role;
    use flowsheet_core::ReactionDefinition;

    let mut h = kinetic_editor(egui::Theme::Dark, None, false);
    let rate = |h: &Harness<FlowsheetApp>| {
        let definition = &h
            .state()
            .editor()
            .fs
            .reactions()
            .reactions()
            .values()
            .next()
            .unwrap()
            .definition;
        let ReactionDefinition::Kinetic(r) = definition else {
            panic!("expected kinetic reaction")
        };
        r.rate.clone()
    };
    let power = rate(&h);
    h.get_by_role_and_label(Role::RadioButton, "Catalyst mass")
        .click_accesskit();
    h.run();
    assert_eq!(h.get_all_by_label("mol/(kg·s·Pa²)").count(), 2);
    h.get_by_role_and_label(Role::RadioButton, "LHHW")
        .click_accesskit();
    h.run();
    h.get_by_label("mol/(kg·s)");
    h.get_by_label("Forward K (1)");
    let missing = rate(&h);
    h.get_by_role_and_label(Role::Button, "Enter k0")
        .click_accesskit();
    h.run();
    assert_eq!(rate(&h), missing);
    key(&mut h, Key::Escape);
    assert_eq!(rate(&h), missing);
    h.get_by_role_and_label(Role::Button, "Add adsorption term")
        .click_accesskit();
    h.run();
    h.get_all_by_role_and_label(Role::SpinButton, "water")
        .next_back()
        .unwrap()
        .set_value_accesskit(2.0);
    h.run();
    h.get_by_label("K (1/Pa²)");
    let lhhw = rate(&h);
    h.get_by_role_and_label(Role::RadioButton, "Power law")
        .click_accesskit();
    h.run();
    assert_eq!(rate(&h), power);
    h.get_by_role_and_label(Role::RadioButton, "LHHW")
        .click_accesskit();
    h.run();
    assert_eq!(rate(&h), lhhw);
}

#[test]
fn kinetic_inspector_requires_density_only_for_catalyst_mass_rates() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_core::{RateBasis, ReactionDefinition};

    let (mut app, reactor) = shift_flowsheet(UnitKind::Cstr);
    app.editor_mut().select(Some(Selection::Unit(reactor)));
    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_role_and_label(Role::Button, "Jump to Reactions")
        .click_accesskit();
    h.run();
    assert!(h.query_by_label("Catalyst bulk density").is_none());
    let ed = h.state_mut().editor_mut();
    let mut library = ed.fs.reactions().clone();
    let id = *library.reactions().keys().next().unwrap();
    let ReactionDefinition::Kinetic(r) = &mut library.reaction_mut(id).unwrap().definition else {
        panic!("expected kinetic reaction")
    };
    r.rate_basis = RateBasis::CatalystMass;
    ed.fs.set_reactions(library);
    h.run();
    h.get_by_label("Catalyst bulk density");
    let field = h.get_by_role_and_label(Role::Button, "Enter catalyst bulk density");
    assert_eq!(
        field.accesskit_node().data().description(),
        Some("Required")
    );
    h.get_by_role_and_label(Role::Button, "Enter catalyst bulk density")
        .click_accesskit();
    h.run();
    h.get_by_role_and_label(Role::SpinButton, "Catalyst bulk density");
}

#[test]
fn conversion_inspector_keeps_both_extent_variants() {
    use egui::accesskit::Role;
    use flowsheet_core::ReactionExtent;

    let (mut app, reactor) = reactor_flowsheet();
    app.editor_mut().select(Some(Selection::Unit(reactor)));
    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_role_and_label(Role::Button, "Jump to Reactions")
        .click_accesskit();
    h.run();
    let extent = |h: &Harness<FlowsheetApp>| {
        let UnitSpec::ConversionReactor { extents, .. } =
            &h.state().editor().fs.unit(reactor).unwrap().spec
        else {
            panic!("expected conversion reactor")
        };
        extents.values().next().unwrap().clone()
    };
    let conversion = extent(&h);
    h.get_by_role_and_label(Role::RadioButton, "Molar extent")
        .click_accesskit();
    h.run();
    assert_eq!(extent(&h), ReactionExtent::MolarExtent(None));
    h.get_by_role_and_label(Role::Button, "Enter extent")
        .click_accesskit();
    h.run();
    type_and_accept(&mut h, "1 mol/s");
    assert_eq!(extent(&h), ReactionExtent::MolarExtent(Some(1.0)));
    h.get_by_role_and_label(Role::RadioButton, "Conversion")
        .click_accesskit();
    h.run();
    assert_eq!(extent(&h), conversion);
    h.get_by_role_and_label(Role::RadioButton, "Molar extent")
        .click_accesskit();
    h.run();
    assert_eq!(extent(&h), ReactionExtent::MolarExtent(Some(1.0)));
}

#[test]
fn snapshot_kinetic_reaction_power_law_light() {
    if run_without_local_catalog("snapshot_kinetic_reaction_power_law_light") {
        return;
    }
    let mut h = kinetic_editor(egui::Theme::Light, None, true);
    h.event(Event::PointerGone);
    h.run();
    check_snapshot(&mut h, "kinetic_reaction_power_law_light");
}

#[test]
fn snapshot_kinetic_reaction_lhhw_dark() {
    use egui::accesskit::Role;

    if run_without_local_catalog("snapshot_kinetic_reaction_lhhw_dark") {
        return;
    }
    let mut h = kinetic_editor(egui::Theme::Dark, None, true);
    h.set_size(vec2(1280.0, 1160.0));
    h.run();
    h.get_by_role_and_label(Role::RadioButton, "LHHW")
        .click_accesskit();
    h.run();
    for (role, label) in [
        (Role::Button, "Enter k0"),
        (Role::CheckBox, "Reverse term"),
        (Role::Button, "Add adsorption term"),
    ] {
        h.get_by_role_and_label(role, label).click_accesskit();
        h.run();
    }
    h.get_by_role_and_label(Role::SpinButton, "water")
        .set_value_accesskit(2.0);
    h.event(Event::PointerGone);
    h.run();
    check_snapshot(&mut h, "kinetic_reaction_lhhw_dark");
}

fn snapshot_properties_reactions(theme: egui::Theme, name: &str, balanced: bool) {
    use egui::accesskit::Role;

    let (mut app, id) = shift_flowsheet(UnitKind::EquilibriumReactor);
    let ed = app.editor_mut();
    ed.select(Some(Selection::Unit(id)));
    let mut library = ed.fs.reactions().clone();
    let set = ed
        .fs
        .unit(id)
        .unwrap()
        .spec
        .reaction_set()
        .unwrap()
        .1
        .unwrap();
    let first = library.sets()[&set].reactions[0];
    let mut alternate = library.reactions()[&first].clone();
    alternate.name = "Reverse water-gas shift".into();
    for (_, coefficient) in alternate.definition.coefficients_mut() {
        *coefficient = -*coefficient;
    }
    let alternate = library.add_reaction(alternate).unwrap();
    library.include(set, alternate);
    let reaction = library.reaction_mut(first).unwrap();
    reaction.name = "Water-gas shift".into();
    if !balanced {
        reaction.definition.coefficients_mut()[3].1 = 2.0;
    }
    ed.fs.set_reactions(library);
    let mut h = harness(app, theme);
    open_reaction_properties(&mut h);
    let label = if balanced {
        "Water-gas shift, CO + H₂O ⇌ CO₂ + H₂, ✔ Balanced"
    } else {
        "Water-gas shift, CO + H₂O ⇌ CO₂ + 2 H₂, H unbalanced"
    };
    h.get_by_role_and_label(Role::Button, label)
        .click_accesskit();
    h.event(Event::PointerGone);
    h.run();
    check_snapshot(&mut h, name);
}

#[test]
fn snapshot_properties_reactions_light() {
    if run_without_local_catalog("snapshot_properties_reactions_light") {
        return;
    }
    snapshot_properties_reactions(egui::Theme::Light, "properties_reactions_light", true);
}

#[test]
fn snapshot_properties_reactions_dark() {
    if run_without_local_catalog("snapshot_properties_reactions_dark") {
        return;
    }
    snapshot_properties_reactions(egui::Theme::Dark, "properties_reactions_dark", true);
}

#[test]
fn snapshot_properties_reactions_unbalanced_light() {
    if run_without_local_catalog("snapshot_properties_reactions_unbalanced_light") {
        return;
    }
    snapshot_properties_reactions(
        egui::Theme::Light,
        "properties_reactions_unbalanced_light",
        false,
    );
}

/// The built-in reaction snapshots assume an absent local catalog. Its
/// process-wide cache requires a fresh process when a real catalog is configured.
fn run_without_local_catalog(test: &str) -> bool {
    use thermo_data::{LocalCatalog, LocalCatalogHealth};

    if matches!(LocalCatalog::health(), LocalCatalogHealth::NotConfigured) {
        return false;
    }
    let data_dir = std::env::temp_dir().join(format!("thermo-ui-{test}-{}", std::process::id()));
    std::fs::create_dir(&data_dir).unwrap();
    let result = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test])
        .env_remove("FLOWSHEET_LOCAL_CATALOG")
        .env("XDG_DATA_HOME", &data_dir)
        .env("LOCALAPPDATA", &data_dir)
        .output();
    std::fs::remove_dir(&data_dir).unwrap();
    let result = result.unwrap();
    assert!(
        result.status.success(),
        "{test} with no local catalog: {}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    true
}

fn shift_checks(
    kind: UnitKind,
    theme: egui::Theme,
    preset: Option<&str>,
) -> Harness<'static, FlowsheetApp> {
    let (mut app, reactor) = shift_flowsheet(kind);
    if let Some(preset) = preset {
        app = app.with_saved_workspace_layout(Some(&LayoutStorage(BTreeMap::from([(
            "desktop_theme_v1".into(),
            preset.into(),
        )]))));
    }
    open_shift_checks(app, reactor, theme)
}

fn open_shift_checks(
    mut app: FlowsheetApp,
    reactor: UnitId,
    theme: egui::Theme,
) -> Harness<'static, FlowsheetApp> {
    use egui::accesskit::Role;

    app.editor_mut().select(Some(Selection::Unit(reactor)));
    let set = app
        .editor()
        .fs
        .unit(reactor)
        .unwrap()
        .spec
        .reaction_set()
        .unwrap()
        .1
        .unwrap();
    let library = app.editor().fs.reactions();
    let name = &library.reactions()[&library.sets()[&set].reactions[0]].name;
    let label = format!("{name}, CO + H₂O ⇌ CO₂ + H₂, ✔ Balanced");
    let mut h = harness(app, theme);
    open_reaction_properties(&mut h);
    h.get_by_role_and_label(Role::Button, &label)
        .click_accesskit();
    h.event(Event::PointerGone);
    h.run();
    h
}

fn change_check_temperature(h: &mut Harness<FlowsheetApp>, input: &str) {
    use egui::accesskit::Role;
    h.get_by_role_and_label(Role::SpinButton, "Check temperature")
        .focus();
    h.run();
    key_with_modifiers(h, Key::A, Modifiers::COMMAND);
    h.event(Event::Text(input.into()));
    key(h, Key::Enter);
    h.run();
}

#[test]
fn kinetic_check_uses_reactor_outlet_and_accepts_a_temporary_temperature() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_core::PlugFlowThermal;

    let (mut app, cstr) = shift_flowsheet(UnitKind::Cstr);
    let ed = app.editor_mut();
    let pfr = ed
        .fs
        .units()
        .find(|u| u.kind == UnitKind::PlugFlowReactor)
        .unwrap();
    let (id, mut spec) = (pfr.id, pfr.spec.clone());
    let UnitSpec::PlugFlow { thermal, .. } = &mut spec else {
        unreachable!()
    };
    *thermal = PlugFlowThermal::Isothermal(Some(525.0));
    ed.fs.set_spec(id, spec);
    let mut h = open_shift_checks(app, cstr, egui::Theme::Light);
    h.get_by_label("r = k·p(CO)·p(H₂O) − k′·p(CO₂)·p(H₂)");
    let ed = h.state().editor();
    let reactor = ed.fs.unit(cstr).unwrap();
    h.get_by_label(&format!("Outlet of {}", reactor.name));
    let field = h.get_by_role_and_label(Role::SpinButton, "Check temperature");
    let shown = field.accesskit_node().data().numeric_value().unwrap();
    assert!((shown - 276.85).abs() < 1e-8);
    let revision = ed.fs.revision();

    change_check_temperature(&mut h, "226.85");
    h.get_by_label("k = 2.0000e-11 mol/(m³·s·Pa²)");
    h.get_by_label("k′ = 2.0000e-12 mol/(m³·s·Pa²)");
    h.get_by_label("K = 10.0000");
    assert_eq!(h.state().editor().fs.revision(), revision);
    h.get_by_role_and_label(Role::Button, "Reset check temperature")
        .click_accesskit();
    h.run();
    assert!(h.query_by_label("K = 10.0000").is_none());
}

#[test]
fn equilibrium_check_reports_out_of_range_data_and_evaluates_a_correlation() {
    use egui::accesskit::Role;
    let mut h = shift_checks(UnitKind::EquilibriumReactor, egui::Theme::Dark, None);
    h.get_by_label_contains("ΔG° =");
    change_check_temperature(&mut h, "-200");
    h.get_by_label_contains("outside validity domain");
    assert!(h.query_by_label_contains("ΔG° =").is_none());
    h.get_by_role_and_label(Role::Button, "Reset check temperature")
        .click_accesskit();
    h.run();
    h.get_by_role_and_label(Role::RadioButton, "Correlation")
        .click_accesskit();
    h.run();
    h.get_by_label("ln K = 0");
    h.get_by_label("K = 1.00000");
}

#[test]
fn gibbs_check_identifies_the_applied_equation_until_the_reverse_is_applied() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let mut h = shift_checks(UnitKind::EquilibriumReactor, egui::Theme::Dark, None);
    change_check_temperature(&mut h, "226.85");
    let check = |h: &Harness<FlowsheetApp>| {
        h.get_by_label_contains("K =")
            .accesskit_node()
            .data()
            .value()
            .unwrap()
            .to_owned()
    };
    let temperature = |h: &Harness<FlowsheetApp>| {
        h.get_by_role_and_label(Role::SpinButton, "Check temperature")
            .accesskit_node()
            .data()
            .numeric_value()
    };
    let applied = check(&h);
    let original_temperature = temperature(&h);
    type_reaction_equation(&mut h, "CO2 + H2 =");
    h.get_by_label("Enter at least one product.");
    h.get_by_label("Checks for the applied equation");
    assert_eq!(check(&h), applied);
    type_reaction_equation(&mut h, "CO2 + H2 = CO + H2O");
    h.get_by_label("Checks for the applied equation");
    assert_eq!(check(&h), applied);
    h.get_by_role_and_label(Role::Button, "Apply equation")
        .click_accesskit();
    h.run();
    assert_ne!(check(&h), applied);
    assert_eq!(temperature(&h), original_temperature);
    open_menu_path(&mut h, &["Edit"]);
    h.get_by_role_and_label(Role::MenuItem, "Undo edit reaction")
        .click();
    h.run();
    assert_eq!(check(&h), applied);
}

#[test]
fn check_temperature_follows_a_current_calculated_outlet() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_core::SeparatorThermal;

    let (mut app, cstr) = shift_flowsheet(UnitKind::Cstr);
    let ed = app.editor_mut();
    let mut spec = ed.fs.unit(cstr).unwrap().spec.clone();
    let UnitSpec::Cstr {
        thermal, volume_m3, ..
    } = &mut spec
    else {
        unreachable!()
    };
    *thermal = SeparatorThermal::Adiabatic;
    *volume_m3 = Some(0.01);
    ed.fs.set_spec(cstr, spec);
    solve_now(&mut app);
    let ed = app.editor();
    let stream = ed.fs.stream_at(PortRef::new(cstr, 1)).unwrap().id;
    let t = ed.results.as_ref().unwrap().streams[&stream]
        .state
        .as_ref()
        .unwrap()
        .temperature_k;
    let reactor = ed.fs.unit(cstr).unwrap().name.clone();
    let h = open_shift_checks(app, cstr, egui::Theme::Light);
    h.get_by_label(&format!("Outlet of {reactor}"));
    let field = h.get_by_role_and_label(Role::SpinButton, "Check temperature");
    let shown = field.accesskit_node().data().numeric_value().unwrap();
    assert!((shown - (t - 273.15)).abs() < 1e-8);
}

#[test]
fn lhhw_check_renders_adsorption_and_uses_room_temperature_if_no_outlet_is_available() {
    use egui_kittest::kittest::NodeT;
    use flowsheet_core::{
        ConcentrationBasis, LhhwTerm, RateLaw, ReactionDefinition, SeparatorThermal,
    };

    let (mut app, reactor) = shift_flowsheet(UnitKind::Cstr);
    let ed = app.editor_mut();
    let mut spec = ed.fs.unit(reactor).unwrap().spec.clone();
    let UnitSpec::Cstr { thermal, .. } = &mut spec else {
        unreachable!()
    };
    *thermal = SeparatorThermal::Adiabatic;
    let set = spec.reaction_set().unwrap().1.unwrap();
    ed.fs.set_spec(reactor, spec);
    let mut library = ed.fs.reactions().clone();
    let id = library.sets()[&set].reactions[0];
    let ReactionDefinition::Kinetic(r) = &mut library.reaction_mut(id).unwrap().definition else {
        unreachable!()
    };
    r.basis = ConcentrationBasis::Fugacity;
    r.rate = RateLaw::Lhhw {
        kinetic: Default::default(),
        driving_forward: LhhwTerm {
            orders: vec![("carbon-monoxide".into(), 1.0), ("water".into(), 0.5)],
            ..Default::default()
        },
        driving_reverse: Some(LhhwTerm {
            orders: vec![("carbon-dioxide".into(), 1.0)],
            ..Default::default()
        }),
        adsorption: vec![
            LhhwTerm::default(),
            LhhwTerm {
                orders: vec![("hydrogen".into(), -0.5)],
                ..Default::default()
            },
        ],
        exponent: 2.0,
    };
    ed.fs.set_reactions(library);
    let h = open_shift_checks(app, reactor, egui::Theme::Light);
    h.get_by_label("r = k_L·(K₁·f(CO)·f(H₂O)^(0.5) − K₂·f(CO₂)) / (A1 + A2·f(H₂)^(-0.5))^(2)");
    h.get_by_label("Default");
    let temperature =
        h.get_by_role_and_label(egui::accesskit::Role::SpinButton, "Check temperature");
    assert_eq!(
        temperature.accesskit_node().data().numeric_value(),
        Some(25.0)
    );
    h.get_by_label("k unavailable (pre-exponential factor (k0) is missing)");
}

#[test]
fn snapshot_reaction_kinetic_check_light() {
    use flowsheet_core::{ConcentrationBasis, RateLaw, ReactionDefinition};

    if run_without_local_catalog("snapshot_reaction_kinetic_check_light") {
        return;
    }
    let (mut app, cstr) = shift_flowsheet(UnitKind::Cstr);
    let ed = app.editor_mut();
    let set = ed
        .fs
        .unit(cstr)
        .unwrap()
        .spec
        .reaction_set()
        .unwrap()
        .1
        .unwrap();
    let mut library = ed.fs.reactions().clone();
    let id = library.sets()[&set].reactions[0];
    let ReactionDefinition::Kinetic(r) = &mut library.reaction_mut(id).unwrap().definition else {
        unreachable!()
    };
    r.basis = ConcentrationBasis::MolarConcentration;
    r.orders_from_stoichiometry = true;
    let RateLaw::PowerLaw { forward, reverse } = &mut r.rate else {
        unreachable!()
    };
    forward.constant.pre_exponential = Some(0.02);
    forward.orders.clear();
    let reverse = reverse.as_mut().unwrap();
    reverse.constant.pre_exponential = Some(0.002);
    reverse.orders.clear();
    ed.fs.set_reactions(library);

    let mut h = open_shift_checks(app, cstr, egui::Theme::Light);
    h.get_by_label("r = k·c(CO)·c(H₂O) − k′·c(CO₂)·c(H₂)");
    h.get_by_label("k = 0.059687 m³/(mol·s)");
    check_snapshot(&mut h, "reaction_kinetic_check_light");
}

#[test]
fn snapshot_reaction_equilibrium_check_dark() {
    if run_without_local_catalog("snapshot_reaction_equilibrium_check_dark") {
        return;
    }
    check_snapshot(
        &mut shift_checks(UnitKind::EquilibriumReactor, egui::Theme::Dark, None),
        "reaction_equilibrium_check_dark",
    );
}

#[test]
fn reaction_checks_are_accessible_in_custom_themes() {
    use egui::accesskit::Role;
    for (preset, theme) in [
        ("Blueprint", egui::Theme::Dark),
        ("DraftingPaper", egui::Theme::Light),
        ("HighContrast", egui::Theme::Dark),
    ] {
        let h = shift_checks(UnitKind::Cstr, theme, Some(preset));
        h.get_by_role_and_label(Role::SpinButton, "Check temperature");
        h.get_by_label("r = k·p(CO)·p(H₂O) − k′·p(CO₂)·p(H₂)");
    }
}

#[test]
fn snapshot_cstr_reactions_dark() {
    use egui::accesskit::Role;

    let (mut app, id) = shift_flowsheet(UnitKind::Cstr);
    app.editor_mut().select(Some(Selection::Unit(id)));
    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_role_and_label(Role::Button, "Jump to Reactions")
        .click_accesskit();
    h.event(Event::PointerGone);
    h.run();
    check_snapshot(&mut h, "cstr_reactions_dark");
}

#[test]
fn every_palette_entry_places_its_unit_kind() {
    let mut h = harness(FlowsheetApp::default(), egui::Theme::Dark);
    let available = UnitKind::ALL
        .into_iter()
        .filter(|kind| kind.category() != PaletteCategory::Solids || kind.calculation_planned())
        .filter(|kind| !matches!(kind, UnitKind::Multiplier | UnitKind::Selector));
    for kind in available.clone() {
        // Only the kind's palette category is expanded, so it is in view.
        for category in PaletteCategory::ALL {
            h.state_mut()
                .set_palette_category_open(category, category == kind.category());
        }
        h.run();
        h.get_by_label(kind.label()).scroll_to_me();
        h.run();
        h.get_by_label(kind.label()).click();
        h.run();
        let ed = h.state().editor();
        let Some(Selection::Unit(id)) = ed.selection else {
            panic!("{kind}: nothing selected after placing");
        };
        assert_eq!(ed.fs.unit(id).map(|u| u.kind), Some(kind));
    }
    assert_eq!(h.state().editor().fs.units().count(), available.count());
}

#[test]
fn deferred_solids_are_absent_from_add_palette_and_existing_projects_still_open() {
    use flowsheet_project::{CubicVariantChoice, Project, demonstration};

    let mut project = demonstration(CubicVariantChoice::PengRobinson);
    let existing = project.flowsheet.add_unit(UnitKind::Crystallizer);
    project.layout.insert(existing, [160.0, 190.0]);
    let path = std::env::temp_dir().join(format!(
        "thermo-existing-solids-{}.json",
        std::process::id()
    ));
    project.save(&path).unwrap();
    let mut h = harness(FlowsheetApp::with_file(path.clone()), egui::Theme::Dark);
    for category in PaletteCategory::ALL {
        h.state_mut()
            .set_palette_category_open(category, category == PaletteCategory::Solids);
    }
    h.run();
    assert!(h.query_by_label("Solids").is_some());
    assert!(h.query_by_label(UnitKind::CalciumLooping.label()).is_some());
    assert!(h.query_by_label(UnitKind::Carbonator.label()).is_some());
    assert!(h.query_by_label(UnitKind::Calciner.label()).is_some());
    assert!(
        h.query_by_label(UnitKind::SolidsSeparator.label())
            .is_some()
    );
    assert!(h.query_by_label(UnitKind::Screen.label()).is_some());
    for kind in [
        UnitKind::Cyclone,
        UnitKind::Baghouse,
        UnitKind::ElectrostaticPrecipitator,
        UnitKind::VenturiScrubber,
        UnitKind::Hydrocyclone,
        UnitKind::RotaryFilter,
        UnitKind::Centrifuge,
        UnitKind::SolidsWasher,
        UnitKind::Dryer,
        UnitKind::Crusher,
        UnitKind::Granulator,
        UnitKind::Crystallizer,
    ] {
        assert!(h.query_by_label(kind.label()).is_some(), "{kind}");
    }
    for kind in PaletteCategory::Solids.kinds() {
        if !kind.calculation_planned() {
            assert!(h.query_by_label(kind.label()).is_none(), "{kind}");
        }
    }
    let ed = h.state_mut().editor_mut();
    let unit = ed.fs.unit(existing).unwrap();
    assert_eq!(unit.kind, UnitKind::Crystallizer);
    assert_eq!(
        unit.ports(),
        project.flowsheet.unit(existing).unwrap().ports()
    );
    ed.save_to(&path).unwrap();
    let reopened = Project::load(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(
        reopened
            .flowsheet
            .same_calculation_inputs(&project.flowsheet)
    );
}

#[test]
fn slurry_project_edits_solves_inspects_saves_and_reopens_in_desktop() {
    use egui::accesskit::Role;

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/stress-tests/calcium-looping-purge-standard.flowsheet.json");
    let mut h = harness(FlowsheetApp::with_file(path), egui::Theme::Light);
    for (id, label) in [
        (28, "Liquor recovery"),
        (30, "Cake liquor fraction"),
        (32, "Cake liquor fraction"),
        (34, "Cake liquor fraction"),
        (39, "Water evaporation fraction"),
    ] {
        h.state_mut()
            .editor_mut()
            .select(Some(Selection::Unit(UnitId(id))));
        h.run();
        h.get_by_role_and_label(Role::SpinButton, label);
    }

    let evaporation = "Water evaporation fraction";
    h.get_by_role_and_label(Role::SpinButton, evaporation)
        .scroll_to_me();
    h.run();
    let position = h
        .get_by_role_and_label(Role::SpinButton, evaporation)
        .rect()
        .center();
    click_at(&mut h, position);
    key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
    h.event(Event::Text("65".into()));
    key(&mut h, Key::Enter);
    assert_eq!(h.state_mut().editor_mut().solve_blocker(), None);
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    let ed = h.state().editor();
    assert!(ed.failure.is_none(), "{:?}", ed.failure);
    let results = ed.results.as_ref().unwrap();
    assert!(results.units[&UnitId(39)].duty_w > 0.0);
    assert!(results.streams[&StreamId(37)].molar_flow_mol_s > 0.0);
    h.get_by_label("Duty (+ into unit)");

    h.state_mut()
        .editor_mut()
        .select(Some(Selection::Stream(StreamId(42))));
    h.run();
    h.get_by_label("Calcium sorbent").scroll_to_me();
    h.run();
    h.get_by_label("Calcium sorbent").click();
    h.run();
    h.get_by_label("Retained water");

    let saved = std::env::temp_dir().join(format!(
        "thermo-ui-slurry-{}.flowsheet.json",
        std::process::id()
    ));
    h.state_mut().editor_mut().save_to(&saved).unwrap();
    let mut reopened = harness(FlowsheetApp::with_file(saved.clone()), egui::Theme::Light);
    reopened
        .state_mut()
        .editor_mut()
        .select(Some(Selection::Unit(UnitId(39))));
    reopened.run();
    reopened.get_by_label("Duty (+ into unit)");
    let spec = &reopened.state().editor().fs.unit(UnitId(39)).unwrap().spec;
    let UnitSpec::Solids(flowsheet_core::units::SolidsSpec::Dryer(spec)) = spec else {
        panic!("expected persisted dryer");
    };
    assert_eq!(spec.water_evaporation_fraction, Some(0.65));
    std::fs::remove_file(saved).unwrap();
}

#[test]
fn dry_collection_project_shows_method_inputs_and_solves_from_desktop() {
    use egui::accesskit::Role;
    use flowsheet_core::UnitId;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/stress-tests/calcium-looping-dusty-standard.flowsheet.json");
    let mut app = FlowsheetApp::with_file(path);
    app.editor_mut().select(Some(Selection::Unit(UnitId(29))));
    let mut h = harness(app, egui::Theme::Light);
    h.get_by_label("Body diameter");
    h.get_by_label("Inlet gas viscosity");
    for (id, grade) in [(30, "82"), (31, "54")] {
        h.state_mut()
            .editor_mut()
            .select(Some(Selection::Unit(UnitId(id))));
        h.run();
        h.get_by_label("Gas pressure drop");
        h.get_by_label("Size edge 1");
        let label = "Capture by bin (1)";
        h.get_by_role_and_label(Role::SpinButton, label)
            .scroll_to_me();
        h.run();
        let position = h
            .get_by_role_and_label(Role::SpinButton, label)
            .rect()
            .center();
        click_at(&mut h, position);
        key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
        h.event(Event::Text(grade.into()));
        key(&mut h, Key::Enter);
    }
    h.state_mut()
        .editor_mut()
        .select(Some(Selection::Unit(UnitId(29))));
    h.run();
    assert_eq!(h.state_mut().editor_mut().solve_blocker(), None);
    h.get_by_label("Solve (F5)").click();
    h.step();
    finish_stress_test_solve(&mut h);
    let ed = h.state().editor();
    assert!(
        ed.failure.is_none() && ed.results.is_some(),
        "{:?}",
        ed.failure
    );
    for (id, expected) in [(30, 0.82), (31, 0.54)] {
        let dry = ed.results.as_ref().unwrap().units[&UnitId(id)]
            .solids_separation
            .as_ref()
            .unwrap()
            .dry_collection
            .as_ref()
            .unwrap();
        assert_eq!(
            dry.capture_by_bin["Fly ash surrogate"]["fly_ash_surrogate"][0],
            expected
        );
    }
    h.get_by_label("Dry gas collection");
    h.get_by_label("Inlet gas velocity");
    h.get_by_label("Outlet fines concentration");
    h.get_by_label("Fly ash surrogate · fly_ash_surrogate · bin 1 capture");
}

#[test]
fn wet_collection_project_opens_solves_saves_and_recalculates_in_desktop() {
    use egui::accesskit::Role;

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/stress-tests/calcium-looping-wet-standard.flowsheet.json");
    let venturi = UnitId(29);
    let mut app = FlowsheetApp::with_file(path);
    app.editor_mut().select(Some(Selection::Unit(venturi)));
    let mut h = harness(app, egui::Theme::Light);
    for label in [
        "Droplet recovery",
        "Water evaporation fraction",
        "Gas pressure drop",
        "Capture by bin (1)",
    ] {
        h.get_by_role_and_label(Role::SpinButton, label);
    }

    let label = "Capture by bin (1)";
    h.get_by_role_and_label(Role::SpinButton, label)
        .scroll_to_me();
    h.run();
    let position = h
        .get_by_role_and_label(Role::SpinButton, label)
        .rect()
        .center();
    click_at(&mut h, position);
    key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
    h.event(Event::Text("94".into()));
    key(&mut h, Key::Enter);
    assert_eq!(h.state_mut().editor_mut().solve_blocker(), None);
    key(&mut h, Key::F5);
    finish_stress_test_solve(&mut h);
    let editor = h.state().editor();
    assert!(editor.failure.is_none(), "{:?}", editor.failure);
    let solved = editor.results.as_ref().unwrap().units[&venturi]
        .solids_separation
        .clone();
    let wet = solved.as_ref().unwrap().wet_collection.as_ref().unwrap();
    assert_eq!(
        wet.gas.capture_by_bin["Fly ash surrogate"]["fly_ash_surrogate"][0],
        0.94
    );
    assert!(wet.liquor_mist_kg_s > 0.0 && wet.slurry_liquor_kg_s > 0.0);
    h.get_by_label("Wet gas collection");
    h.get_by_label("Stack liquor mist");

    let saved = std::env::temp_dir().join(format!(
        "thermo-ui-venturi-{}.flowsheet.json",
        std::process::id()
    ));
    h.state_mut().editor_mut().save_to(&saved).unwrap();
    drop(h);
    let mut app = FlowsheetApp::with_file(saved.clone());
    app.editor_mut().select(Some(Selection::Unit(venturi)));
    let mut reopened = harness(app, egui::Theme::Light);
    std::fs::remove_file(saved).unwrap();
    reopened.get_by_label("Wet gas collection");
    assert_eq!(
        reopened.state().editor().results.as_ref().unwrap().units[&venturi].solids_separation,
        solved
    );
    key(&mut reopened, Key::F5);
    finish_stress_test_solve(&mut reopened);
    let editor = reopened.state().editor();
    assert!(editor.failure.is_none(), "{:?}", editor.failure);
    assert_eq!(
        editor.results.as_ref().unwrap().units[&venturi].solids_separation,
        solved
    );
}

#[test]
fn solid_size_change_project_opens_solves_saves_and_recalculates_in_desktop() {
    use egui::accesskit::Role;

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/stress-tests/calcium-looping-sized-standard.flowsheet.json");
    let mut app = FlowsheetApp::with_file(path);
    let crusher = UnitId(35);
    let granulator = UnitId(36);
    app.editor_mut().select(Some(Selection::Unit(crusher)));
    let mut h = harness(app, egui::Theme::Light);
    h.get_by_role_and_label(Role::SpinButton, "Parent 2 to daughter 1");
    h.state_mut()
        .editor_mut()
        .select(Some(Selection::Unit(granulator)));
    h.run();
    h.get_by_role_and_label(Role::SpinButton, "Calibration count ratio");
    h.get_by_role_and_label(Role::SpinButton, "Target count ratio");
    key(&mut h, Key::F5);
    finish_stress_test_solve(&mut h);
    let editor = h.state().editor();
    assert!(editor.failure.is_none(), "{:?}", editor.failure);
    let rated = editor.results.as_ref().unwrap().units[&granulator]
        .granulation
        .unwrap();
    h.get_by_label("Rated granulation residence time");
    use egui_kittest::kittest::NodeT;
    let mut scoped = editor.to_project().unwrap();
    // Invalidate both units while keeping their stored results for the summary.
    scoped.recycle_solver = if scoped.recycle_solver == flowsheet_core::RecycleSolver::Broyden {
        flowsheet_core::RecycleSolver::Wegstein
    } else {
        flowsheet_core::RecycleSolver::Broyden
    };
    scoped.subflowsheets.push(flowsheet_project::Subflowsheet {
        units: vec![crusher, granulator],
        tag: 1,
        minimized: false,
        name: None,
        parent: None,
        package: None,
        solve_as_block: None,
    });
    let mut grouped = FlowsheetApp::default();
    grouped.editor_mut().load_project(scoped);
    let mut group = harness(grouped, egui::Theme::Light);
    group
        .get_by_role_and_label(Role::Button, "Minimize SF-01")
        .click_accesskit();
    group.run();
    group.get_by_label("Net shaft power · Unavailable");
    group
        .query_by_label_contains("Net heat duty (partial, stale)")
        .unwrap();
    let control = group.get_by_role_and_label(Role::Button, "Restore SF-01");
    let summary = control.accesskit_node().data().description().unwrap();
    assert!(summary.contains("Net heat duty (partial, stale)"));
    assert!(summary.contains("Net shaft power · Unavailable"));
    for id in [crusher, granulator] {
        assert!(summary.contains(&editor.fs.unit(id).unwrap().name));
    }

    let saved = std::env::temp_dir().join(format!(
        "thermo-ui-size-change-{}.flowsheet.json",
        std::process::id(),
    ));
    h.state_mut().editor_mut().save_to(&saved).unwrap();
    drop(h);
    let mut app = FlowsheetApp::with_file(saved.clone());
    app.editor_mut().select(Some(Selection::Unit(granulator)));
    let mut reopened = harness(app, egui::Theme::Light);
    std::fs::remove_file(saved).unwrap();
    reopened.get_by_label("Outlet/inlet particle count");
    assert_eq!(
        reopened.state().editor().results.as_ref().unwrap().units[&granulator].granulation,
        Some(rated)
    );
    key(&mut reopened, Key::F5);
    finish_stress_test_solve(&mut reopened);
    let editor = reopened.state().editor();
    assert!(editor.failure.is_none(), "{:?}", editor.failure);
    assert_eq!(
        editor.results.as_ref().unwrap().units[&granulator].granulation,
        Some(rated)
    );
}

#[test]
fn kcl_crystallizer_opens_solves_saves_and_resolves_in_desktop() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/kcl-brine-crystallizer.flowsheet.json");
    let unit = UnitId(2);
    let mut app = FlowsheetApp::with_file(path);
    app.editor_mut().select(Some(Selection::Unit(unit)));
    let mut h = harness(app, egui::Theme::Light);
    h.get_by_role_and_label(egui::accesskit::Role::SpinButton, "Outlet temperature");
    h.get_by_role_and_label(egui::accesskit::Role::CheckBox, "Grow sized KCl seeds");
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    let editor = h.state().editor();
    assert!(editor.failure.is_none(), "{:?}", editor.failure);
    let result = editor.results.as_ref().unwrap().units[&unit]
        .crystallization
        .unwrap();
    assert!(result.new_crystals_kg_s > 0.0);
    assert!(result.seed_diameter_growth_m.unwrap() > 0.0);
    h.get_by_label("New dry KCl crystals");
    h.get_by_label("Seed diameter increase");

    let saved = std::env::temp_dir().join(format!(
        "thermo-ui-kcl-{}.flowsheet.json",
        std::process::id(),
    ));
    h.state_mut().editor_mut().save_to(&saved).unwrap();
    drop(h);
    let mut app = FlowsheetApp::with_file(saved.clone());
    app.editor_mut().select(Some(Selection::Unit(unit)));
    let mut reopened = harness(app, egui::Theme::Light);
    std::fs::remove_file(saved).unwrap();
    reopened.get_by_label("Mother liquor KCl mass fraction");
    reopened
        .get_by_role_and_label(
            egui::accesskit::Role::DisclosureTriangle,
            "Method, evidence and duty basis",
        )
        .click_accesskit();
    reopened.run();
    reopened.get_by_label_contains("Already-cooled binary KCl brine");
    reopened.get_by_label_contains("geometric volume allocation");
    reopened.get_by_label_contains("Isothermal precipitation duty");
    reopened.get_by_role_and_label(egui::accesskit::Role::Link, "Read the method guide");
    assert_eq!(
        reopened.state().editor().results.as_ref().unwrap().units[&unit].crystallization,
        Some(result)
    );
    key(&mut reopened, Key::F5);
    finish_solve(&mut reopened);
    let editor = reopened.state().editor();
    assert!(editor.failure.is_none(), "{:?}", editor.failure);
    assert_eq!(
        editor.results.as_ref().unwrap().units[&unit].crystallization,
        Some(result)
    );
}

#[test]
fn solids_and_legacy_examples_reopen_current_and_resolve_in_desktop() {
    let examples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut cases = vec![
        examples.join("demonstration.flowsheet.json"),
        examples.join("recycle.flowsheet.json"),
        examples.join("kcl-brine-crystallizer.flowsheet.json"),
    ];
    let stress = examples.join("stress-tests");
    for variant in ["", "-explicit", "-dusty", "-wet", "-purge", "-sized"] {
        for mode in ["standard", "tight"] {
            cases.push(stress.join(format!("calcium-looping{variant}-{mode}.flowsheet.json")));
        }
    }

    let saved = std::env::temp_dir().join(format!(
        "thermo-ui-solids-lifecycle-{}.flowsheet.json",
        std::process::id()
    ));
    for path in cases {
        let name = path.file_name().unwrap().to_string_lossy();
        let mut h = harness(FlowsheetApp::with_file(path.clone()), egui::Theme::Light);
        key(&mut h, Key::F5);
        finish_solve(&mut h);
        let editor = h.state_mut().editor_mut();
        assert!(editor.failure.is_none(), "{name}: {:?}", editor.failure);
        let project = editor.to_project().expect("opened example");
        let result = editor.results.as_mut().expect("solved example");
        assert!(!result.streams.is_empty(), "{name}");
        result.solved_at_unix_s = 1;
        editor.save_to(&saved).unwrap();
        drop(h);

        let mut reopened = harness(FlowsheetApp::with_file(saved.clone()), egui::Theme::Light);
        std::fs::remove_file(&saved).unwrap();
        let editor = reopened.state_mut().editor_mut();
        let loaded = editor.to_project().expect("opened saved copy");
        assert!(
            project.flowsheet.same_calculation_inputs(&loaded.flowsheet),
            "{name}"
        );
        assert_eq!(loaded.results.unwrap().solved_at_unix_s, 1, "{name}");
        assert_eq!(editor.count_stale(), 0, "{name}");
        if name == "calcium-looping-explicit-standard.flowsheet.json" {
            use egui::accesskit::Role;

            let carbonator = editor
                .fs
                .units()
                .find(|unit| unit.kind == UnitKind::Carbonator)
                .unwrap()
                .id;
            editor.select(Some(Selection::Unit(carbonator)));
            reopened.run();
            reopened
                .get_by_role_and_label(Role::DisclosureTriangle, "Method, evidence and duty basis")
                .click_accesskit();
            reopened.run();
            reopened.get_by_label_contains("0.8–2 bar absolute");
            reopened.get_by_label_contains("utilization and calcination conversion are prescribed");
            reopened.get_by_label_contains("Sorbent ageing and attrition are omitted");
            reopened.get_by_role_and_label(Role::Link, "Read the method guide");
        }
        key(&mut reopened, Key::F5);
        finish_solve(&mut reopened);
        let editor = reopened.state_mut().editor_mut();
        assert!(editor.failure.is_none(), "{name}: {:?}", editor.failure);
        assert!(
            editor.results.as_ref().unwrap().solved_at_unix_s > 1,
            "{name}"
        );
        assert_eq!(editor.count_stale(), 0, "{name}");
    }
}

#[test]
fn solids_outlet_readouts_show_particles_and_preserve_absent_phase() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use thermo_desktop::units::{Quantity, format_quantity};

    let examples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    for (file, outlets) in [
        (
            "stress-tests/calcium-looping-explicit-standard.flowsheet.json",
            &[("Fresh CaO makeup", "Particle-only stream.")][..],
        ),
        (
            "stress-tests/calcium-looping-dusty-standard.flowsheet.json",
            &[("Cyclone dry catch", "Particle-only stream.")][..],
        ),
        (
            "kcl-brine-crystallizer.flowsheet.json",
            &[
                (
                    "Absent vapor",
                    "Absent phase. Temperature and pressure are unavailable.",
                ),
                ("Crystallizer slurry", "Carrier and particles."),
            ][..],
        ),
    ] {
        let mut h = Harness::builder()
            .with_size(WINDOW)
            .with_theme(egui::Theme::Light)
            .with_max_steps(8)
            .with_accessibility_check(true)
            .build_eframe(|_| FlowsheetApp::with_file(examples.join(file)));
        h.run();
        key(&mut h, Key::F5);
        finish_stress_test_solve(&mut h);
        for &(name, detail) in outlets {
            let ed = h.state().editor();
            assert!(ed.failure.is_none(), "{:?}", ed.failure);
            let stream = ed.fs.streams().find(|stream| stream.name == name).unwrap();
            let (id, unit) = (stream.id, stream.from.unit);
            let material = &ed.results.as_ref().unwrap().streams[&id];
            let mass = material.mass_flow_kg_s;
            if name == "Fresh CaO makeup" {
                assert!((mass - 0.04710468).abs() < 1e-8, "{mass}");
            }
            if name == "Absent vapor" {
                assert_eq!(mass, 0.0);
            } else {
                assert!(mass > 0.0);
            }
            let value = format_quantity(ed.units, Quantity::MassFlow, mass);
            h.state_mut()
                .editor_mut()
                .select(Some(Selection::Unit(unit)));
            h.run();
            h.get_by_label(detail);
            assert!(h.query_all_by_label(&value).count() > 0, "{value}");

            h.state_mut()
                .editor_mut()
                .select(Some(Selection::Stream(id)));
            h.run();
            let canvas = h.get_by_role_and_label(Role::Pane, "Flowsheet canvas");
            let description = canvas.accesskit_node().data().description().unwrap();
            assert!(description.contains(detail), "{description}");
            assert!(description.contains(&value), "{description}");
            if name == "Absent vapor" {
                assert!(description.contains(". Solved."), "{description}");
            }

            if name == "Fresh CaO makeup" {
                let editor = h.state_mut().editor_mut();
                let UnitSpec::ParticleFeed(mut feed) = editor.fs.unit(unit).unwrap().spec.clone()
                else {
                    panic!("expected a particle feed");
                };
                feed.populations[0].dry_constituents[0].class_mass_kg_s[0] *= 1.1;
                assert!(editor.fs.set_spec(unit, UnitSpec::ParticleFeed(feed)));
                h.run();
                let canvas = h.get_by_role_and_label(Role::Pane, "Flowsheet canvas");
                let description = canvas.accesskit_node().data().description().unwrap();
                assert!(description.contains("Stale (recalculate)"), "{description}");
                assert!(!description.contains(detail), "{description}");
                h.state_mut()
                    .editor_mut()
                    .select(Some(Selection::Unit(unit)));
                h.run();
                assert_eq!(
                    h.get_by_label(detail).accesskit_node().data().description(),
                    Some("Stale")
                );
                h.get_by_label("Inputs changed since the last solve");
            }
        }
    }
}

#[test]
fn explicit_calcium_loop_solves_and_shows_stage_and_sorbent_results() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/stress-tests/calcium-looping-explicit-standard.flowsheet.json");
    let mut h = harness(FlowsheetApp::with_file(path), egui::Theme::Light);
    let carbonator = unit_of_kind(&h, UnitKind::Carbonator);
    let calciner = unit_of_kind(&h, UnitKind::Calciner);
    for (unit, label) in [
        (carbonator, "Available CaO utilization"),
        (calciner, "Calciner pressure"),
    ] {
        h.state_mut()
            .editor_mut()
            .select(Some(Selection::Unit(unit)));
        h.run();
        h.get_by_label(label);
    }

    h.get_by_label("Solve (F5)").click();
    h.step();
    finish_solve(&mut h);
    let editor = h.state().editor();
    assert!(editor.failure.is_none(), "{:?}", editor.failure);
    let result = editor.results.as_ref().unwrap();
    assert!(
        result.units[&carbonator]
            .calcium_stage
            .unwrap()
            .carbonation_mol_s
            > 0.0
    );
    assert!(
        result.units[&calciner]
            .calcium_stage
            .unwrap()
            .regeneration_mol_s
            > 0.0
    );
    h.get_by_label("Calcination extent");

    let return_stream = h
        .state()
        .editor()
        .fs
        .streams()
        .find(|s| s.name == "Sorbent return")
        .unwrap()
        .id;
    h.state_mut()
        .editor_mut()
        .select(Some(Selection::Stream(return_stream)));
    h.run();
    h.get_by_label("Calcium sorbent");
}

#[test]
fn specified_solids_units_are_editable_and_show_recovery_and_distributions() {
    use egui::accesskit::Role;
    use flowsheet_core::{DryConstituentSpec, ParticleFeedSpec, ParticlePopulationSpec};
    use flowsheet_project::{CubicVariantChoice, DisplayUnitSet, PackageSelection};

    for kind in [UnitKind::SolidsSeparator, UnitKind::Screen] {
        let mut app = FlowsheetApp::default();
        let ed = app.editor_mut();
        ed.new_project(PackageSelection::default_for(
            CubicVariantChoice::PengRobinson,
            vec!["nitrogen".into(), "water".into()],
            "Specified solids UI test",
        ));
        ed.units = DisplayUnitSet::Si;
        let feed = ed.add_unit_at(UnitKind::Feed, Pos2::new(0.0, 0.0));
        ed.fs.set_spec(
            feed,
            UnitSpec::ParticleFeed(ParticleFeedSpec {
                carrier_temperature_k: None,
                pressure_pa: None,
                carrier_molar_flow_mol_s: 0.0,
                populations: vec![ParticlePopulationSpec {
                    mesh_edges_m: vec![0.0, 0.001, 0.002],
                    dry_constituents: vec![DryConstituentSpec {
                        component: "calcium_oxide".into(),
                        class_mass_kg_s: vec![0.4, 0.6],
                        properties: None,
                    }],
                    ..ParticlePopulationSpec::bulk("Graded solids".into())
                }],
            }),
        );
        let unit = ed.add_unit_at(kind, Pos2::new(180.0, 0.0));
        ed.fs
            .connect(PortRef::new(feed, 0), PortRef::new(unit, 0))
            .unwrap();
        for port in [1, 2] {
            let product = ed.add_unit_at(UnitKind::Product, Pos2::new(360.0, port as f32 * 80.0));
            ed.fs
                .connect(PortRef::new(unit, port), PortRef::new(product, 0))
                .unwrap();
        }
        ed.select(Some(Selection::Unit(unit)));

        let mut h = harness(app, egui::Theme::Light);
        let enter = |h: &mut Harness<FlowsheetApp>, label, value: &str| {
            h.get_by_role_and_label(Role::SpinButton, label)
                .scroll_to_me();
            h.run();
            let rect = h.get_by_role_and_label(Role::SpinButton, label).rect();
            click_at(h, rect.center());
            key_with_modifiers(h, Key::A, Modifiers::COMMAND);
            h.event(Event::Text(value.into()));
            key(h, Key::Enter);
        };
        let (heading, labels, expected) = if kind == UnitKind::Screen {
            for _ in 0..2 {
                h.get_by_label("Add bin").scroll_to_me();
                h.run();
                h.get_by_label("Add bin").click();
                h.run();
            }
            enter(&mut h, "Oversize recovery by bin (1)", "0.25");
            enter(&mut h, "Oversize recovery by bin (2)", "0.75");
            (
                "Dry mass recovery to oversize",
                ["Oversize", "Undersize"],
                0.55,
            )
        } else {
            h.get_by_role_and_label(Role::Button, "Enter solids recovery")
                .click();
            h.run();
            enter(&mut h, "Solids recovery", "0.65");
            (
                "Dry mass recovery to solids outlet",
                ["Fluid outlet", "Solids outlet"],
                0.65,
            )
        };
        assert_eq!(h.state_mut().editor_mut().solve_blocker(), None, "{kind}");
        h.get_by_label("Solve (F5)").click();
        h.step();
        finish_solve(&mut h);
        let ed = h.state().editor();
        assert!(
            ed.failure.is_none() && ed.results.is_some(),
            "{kind}: {:?}",
            ed.failure
        );
        h.get_by_label(heading);
        h.get_by_role_and_label(Role::Label, labels[0]);
        h.get_by_role_and_label(Role::Label, labels[1]);
        assert_eq!(h.get_all_by_label("Graded solids").count(), 3);
        let recovery = h.state().editor().results.as_ref().unwrap().units[&unit]
            .solids_separation
            .as_ref()
            .unwrap()
            .dry_recovery_fraction
            .unwrap();
        assert!((recovery - expected).abs() < 1e-12, "{kind}: {recovery}");
    }
}

#[test]
fn tank_thermal_mode_is_editable_and_duty_is_reported() {
    use flowsheet_core::SeparatorThermal;
    use flowsheet_core::units::{SimpleLogicalSpec, simple_logical::TankSpec};
    use flowsheet_project::{CubicVariantChoice, PackageSelection};

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["methane".into()],
        "single-component tank UI test",
    ));
    let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(0.0, 0.0));
    let product = ed.add_unit_at(UnitKind::Product, egui::pos2(300.0, 0.0));
    let tank = ed.add_unit_at(UnitKind::Tank, egui::pos2(150.0, 0.0));
    ed.fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(330.0),
            pressure_pa: Some(2e6),
            molar_flow_mol_s: Some(2.0),
        },
    );
    ed.feeds.insert(feed, vec![1.0]);
    ed.fs
        .connect(PortRef::new(feed, 0), PortRef::new(tank, 0))
        .unwrap();
    let outlet = ed
        .fs
        .connect(PortRef::new(tank, 1), PortRef::new(product, 0))
        .unwrap();
    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_label("Outlet T").click();
    h.run();
    h.get_by_label("Enter outlet temperature").click();
    h.run();
    type_and_accept(&mut h, "25 C");
    assert_eq!(
        h.state().editor().fs.unit(tank).unwrap().spec,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::Tank(TankSpec {
            thermal: SeparatorThermal::OutletTemperature(Some(298.15)),
            pressure_drop_pa: 0.0,
            sizing: None,
        })),
    );
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    h.get_by_label("Duty (+ into unit)");
    let r = h.state().editor().results.as_ref().unwrap();
    assert_eq!(
        r.streams[&outlet].state.as_ref().unwrap().temperature_k,
        298.15
    );
    assert!(r.units[&tank].duty_w < 0.0);
}

#[test]
fn multiphase_vessel_forms_edit_temperature_and_solve() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_core::SeparatorThermal;
    use flowsheet_core::units::MultiphaseSpec;
    use flowsheet_core::units::multiphase::{
        DecanterLiquid, DecanterSizingIssue, MultiphaseSeparatorSpec,
    };
    use flowsheet_project::{CubicVariantChoice, PackageSelection};
    use thermo_desktop::{
        editor::ItemStatus,
        units::{Quantity, format_quantity},
    };

    for (kind, light_port, last_port) in [
        (UnitKind::ThreePhaseSeparator, 2, 3),
        (UnitKind::Decanter, 1, 2),
    ] {
        let mut app = FlowsheetApp::default();
        let ed = app.editor_mut();
        ed.new_project(PackageSelection::zero_interactions(
            CubicVariantChoice::PengRobinson,
            vec!["propane".into()],
            "Single-component liquid for the flash vessel UI test",
        ));
        let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(0.0, 0.0));
        let vessel = ed.add_unit_at(kind, egui::pos2(150.0, 0.0));
        ed.fs.set_spec(
            feed,
            UnitSpec::Feed {
                temperature_k: Some(285.0),
                pressure_pa: Some(2e6),
                molar_flow_mol_s: Some(2.0),
            },
        );
        ed.feeds.insert(feed, vec![1.0]);
        ed.fs
            .connect(PortRef::new(feed, 0), PortRef::new(vessel, 0))
            .unwrap();
        let outlets: Vec<_> = (1..=last_port)
            .map(|port| {
                let product =
                    ed.add_unit_at(UnitKind::Product, egui::pos2(300.0, 40.0 * port as f32));
                ed.fs
                    .connect(PortRef::new(vessel, port), PortRef::new(product, 0))
                    .unwrap()
            })
            .collect();
        let absent = outlets[0];
        ed.fs.rename_stream(absent, "Absent phase outlet");
        ed.selection = Some(Selection::Unit(vessel));
        let mut h = harness(app, egui::Theme::Dark);
        let tag = format!("S{}", absent.0);
        if kind == UnitKind::ThreePhaseSeparator {
            h.get_by_label("Fit view").click();
            h.run();
            h.hover_at(diamond(&h, &tag).center());
            h.run_steps(90);
            h.get_by_role(Role::Tooltip).get_by_label("? Unavailable");
            h.event(Event::PointerGone);
            h.run();
        }
        h.get_by_label("Outlet T").click();
        h.run();
        h.get_by_label("Enter outlet temperature").click();
        h.run();
        type_and_accept(&mut h, "25 C");
        let spec = match &h.state().editor().fs.unit(vessel).unwrap().spec {
            UnitSpec::Multiphase(MultiphaseSpec::ThreePhaseSeparator(spec)) => spec,
            UnitSpec::Multiphase(MultiphaseSpec::Decanter(spec)) => &spec.vessel,
            _ => panic!("expected a flash vessel specification"),
        };
        assert_eq!(
            *spec,
            MultiphaseSeparatorSpec {
                thermal: SeparatorThermal::OutletTemperature(Some(298.15)),
                pressure_drop_pa: 0.0,
                sizing: None,
            }
        );
        if kind == UnitKind::Decanter {
            h.get_by_label("Horizontal gravity settling").click();
            h.run();
            h.get_by_label("! FEL sizing underspecified");
            h.get_by_label("Show 6 missing inputs in Messages");
            assert_eq!(
                h.get_by_role_and_label(Role::RadioButton, "Required")
                    .accesskit_node()
                    .data()
                    .description(),
                Some("Required")
            );
            h.get_by_label("Light liquid").click();
            h.run();
            h.get_by_label("Show 5 missing inputs in Messages");
            let UnitSpec::Multiphase(MultiphaseSpec::Decanter(spec)) =
                &h.state().editor().fs.unit(vessel).unwrap().spec
            else {
                panic!("expected a decanter");
            };
            assert_eq!(
                spec.sizing.unwrap().continuous_phase,
                Some(DecanterLiquid::Light)
            );
        }
        key(&mut h, Key::F5);
        finish_solve(&mut h);
        let result = h.state().editor().results.as_ref().unwrap();
        if kind == UnitKind::Decanter {
            assert!(matches!(
                result.units[&vessel].decanter_sizing.as_ref(),
                Some(Err(DecanterSizingIssue::MissingData(message))) if message.contains("settling velocity")
            ));
        }
        for (index, outlet) in outlets.iter().enumerate() {
            let stream = &result.streams[outlet];
            if index + 1 == light_port {
                assert_eq!(stream.molar_flow_mol_s, 2.0);
                assert_eq!(stream.state.as_ref().unwrap().temperature_k, 298.15);
            } else {
                assert!(stream.state.is_none());
            }
        }
        if kind == UnitKind::ThreePhaseSeparator {
            h.get_by_label("Stream table").click();
            h.run();
            h.get_by_label("Fit view").click();
            h.run();
            let ed = h.state_mut().editor_mut();
            let name = format!("{tag} · {}", ed.fs.stream(absent).unwrap().name);
            let fps = ed.fingerprints();
            let (glyph, status, table_status) = match ed.stream_status(absent, &fps) {
                Some(ItemStatus::Solved) => ("✔", "Solved", "Current result"),
                Some(ItemStatus::Warning) => ("⚠", "Warning", "Current result with warning"),
                other => panic!("expected a current absent phase, got {other:?}"),
            };
            let zero_molar = format_quantity(ed.units, Quantity::MolarFlow, 0.0);
            let zero_mass = format_quantity(ed.units, Quantity::MassFlow, 0.0);
            h.get_by_role_and_label(
                Role::GridCell,
                &format!("Stream {name}, Status, {table_status}"),
            );
            let at = diamond(&h, &tag).center();
            h.hover_at(at);
            h.run_steps(90);
            let tooltip = h.get_by_role(Role::Tooltip);
            tooltip.get_by_label(&format!("{glyph} {status}"));
            tooltip.get_by_label("Molar flow");
            tooltip.get_by_label(&zero_molar);
            tooltip.get_by_label("Mass flow");
            tooltip.get_by_label(&zero_mass);
            tooltip.get_by_label("Absent phase. Temperature and pressure are unavailable.");
            assert!(tooltip.query_by_label("Temperature").is_none());
            assert!(tooltip.query_by_label("Pressure").is_none());

            click_at(&mut h, at);
            let canvas = h.get_by_role_and_label(Role::Pane, "Flowsheet canvas");
            let description = canvas.accesskit_node().data().description().unwrap();
            assert_eq!(
                description,
                format!(
                    "{name}. {status}. Molar flow {zero_molar}. Mass flow {zero_mass}. Absent phase. Temperature and pressure are unavailable."
                )
            );
        }
    }
}

#[test]
fn heat_transport_forms_solve_and_report_process_duty_and_fan_power() {
    use flowsheet_core::units::HeatTransportSpec;
    use flowsheet_core::units::heat_transport::{
        AirCoolerAirSide, AirCoolerSpec, FiredHeaterSizingSpec, FiredHeaterSpec,
        FuelHeatingValueBasis,
    };
    use flowsheet_core::{EnergySourceDuty, ThermalSpec};
    use flowsheet_project::{CubicVariantChoice, PackageSelection};

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["methane".into()],
        "single-component heat-transport UI test",
    ));
    let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(30.0, 150.0));
    let source = ed.add_unit_at(UnitKind::EnergySource, egui::pos2(210.0, 50.0));
    let furnace = ed.add_unit_at(UnitKind::FiredHeater, egui::pos2(210.0, 150.0));
    let cooler = ed.add_unit_at(UnitKind::AirCooler, egui::pos2(360.0, 150.0));
    let product = ed.add_unit_at(UnitKind::Product, egui::pos2(510.0, 150.0));
    ed.fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(320.0),
            pressure_pa: Some(2e6),
            molar_flow_mol_s: Some(2.0),
        },
    );
    ed.feeds.insert(feed, vec![1.0]);
    ed.fs.set_spec(
        source,
        UnitSpec::EnergySource {
            duty: EnergySourceDuty::Specified(Some(1_000.0)),
        },
    );
    ed.fs.set_spec(
        cooler,
        UnitSpec::HeatTransport(HeatTransportSpec::AirCooler(AirCoolerSpec {
            ambient_temperature_k: Some(280.0),
            air_side: AirCoolerAirSide::Specified {
                air_mass_flow_kg_s: Some(2.0),
                fan_power_w: 75.0,
            },
            ..Default::default()
        })),
    );
    for ((a, ap), (b, bp)) in [
        ((feed, 0), (furnace, 0)),
        ((source, 0), (furnace, 2)),
        ((furnace, 1), (cooler, 0)),
        ((cooler, 1), (product, 0)),
    ] {
        ed.fs
            .connect(PortRef::new(a, ap), PortRef::new(b, bp))
            .unwrap();
    }
    ed.selection = Some(Selection::Unit(furnace));

    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_label("Energy stream").click();
    h.run();
    assert_eq!(
        h.state().editor().fs.unit(furnace).unwrap().spec,
        UnitSpec::HeatTransport(HeatTransportSpec::FiredHeater(FiredHeaterSpec {
            thermal: ThermalSpec::EnergyStream,
            ..Default::default()
        })),
    );
    h.get_by_label("Fired input and surface").click();
    h.run();
    h.get_by_label("Allowable average absorbed flux");
    let UnitSpec::HeatTransport(HeatTransportSpec::FiredHeater(mut heater)) =
        h.state().editor().fs.unit(furnace).unwrap().spec.clone()
    else {
        panic!("expected a fired heater");
    };
    assert_eq!(heater.sizing, Some(FiredHeaterSizingSpec::default()));
    heater.sizing = Some(FiredHeaterSizingSpec {
        thermal_efficiency: Some(0.75),
        efficiency_basis: Some(FuelHeatingValueBasis::Lhv),
        allowable_absorbed_flux_w_m2: Some(25_000.0),
        absorbed_duty_margin: Some(0.2),
        ..Default::default()
    });
    h.state_mut().editor_mut().fs.set_spec(
        furnace,
        UnitSpec::HeatTransport(HeatTransportSpec::FiredHeater(heater)),
    );
    h.state_mut().editor_mut().selection = Some(Selection::Unit(cooler));
    h.run();
    h.get_by_label("Dry-air mass flow");
    h.get_by_label("Fan power (≥ 0)");
    h.get_by_label("Enter outlet temperature").click();
    h.run();
    type_and_accept(&mut h, "25 C");
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    h.get_by_label("Process duty (+ into fluid)");
    h.get_by_label("Air discharge temperature");
    h.get_by_label("Fan power");
    let r = h.state().editor().results.as_ref().unwrap();
    assert!(r.units[&cooler].duty_w < 0.0);
    assert_eq!(r.units[&furnace].duty_w, 1_000.0);
    h.state_mut().editor_mut().selection = Some(Selection::Unit(furnace));
    h.run();
    h.get_by_label("Duty (+ into unit)");
    h.get_by_label("FEL fired input (LHV)");
    h.get_by_label("FEL effective exposed surface");
}

#[test]
fn pipe_segment_switches_to_the_gas_model_and_solves() {
    use flowsheet_core::units::HeatTransportSpec;
    use flowsheet_core::units::heat_transport::{PipeFlowModel, PipeSegmentSpec};
    use flowsheet_project::{CubicVariantChoice, PackageSelection};

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["methane".into()],
        "single-component gas pipe UI test",
    ));
    let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(30.0, 150.0));
    let pipe = ed.add_unit_at(UnitKind::PipeSegment, egui::pos2(210.0, 150.0));
    let product = ed.add_unit_at(UnitKind::Product, egui::pos2(360.0, 150.0));
    ed.fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(320.0),
            pressure_pa: Some(2e6),
            molar_flow_mol_s: Some(90.0),
        },
    );
    ed.feeds.insert(feed, vec![1.0]);
    ed.fs
        .connect(PortRef::new(feed, 0), PortRef::new(pipe, 0))
        .unwrap();
    let outlet = ed
        .fs
        .connect(PortRef::new(pipe, 1), PortRef::new(product, 0))
        .unwrap();
    let spec = PipeSegmentSpec {
        flow_model: PipeFlowModel::IncompressibleLiquid {
            reference_density_kg_m3: Some(997.0),
        },
        length_m: Some(60.0),
        inside_diameter_m: Some(0.1),
        darcy_friction_factor: Some(0.02),
        elevation_change_m: 0.0,
    };
    ed.fs.set_spec(
        pipe,
        UnitSpec::HeatTransport(HeatTransportSpec::PipeSegment(spec.clone())),
    );
    ed.selection = Some(Selection::Unit(pipe));

    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_label("Pipe geometry");
    h.get_by_label("Flow calculation");
    h.get_by_label("Operating inputs");
    h.get_by_label("Reference density");
    h.get_by_label("Low-Mach compressible gas").click();
    h.run();
    assert!(h.query_by_label("Reference density").is_none());
    assert_eq!(
        h.state().editor().fs.unit(pipe).unwrap().spec,
        UnitSpec::HeatTransport(HeatTransportSpec::PipeSegment(PipeSegmentSpec {
            flow_model: PipeFlowModel::LowMachGas,
            ..spec
        })),
    );
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    h.get_by_label("Net pressure drop (inlet − outlet)");
    let result = h.state().editor().results.as_ref().unwrap();
    assert!(result.streams[&outlet].state.as_ref().unwrap().pressure_pa < 2e6);

    h.get_by_label("Homogeneous vapor–liquid").click();
    h.run();
    assert!(h.query_by_label("Reference density").is_none());
    assert_eq!(
        h.state().editor().fs.unit(pipe).unwrap().spec,
        UnitSpec::HeatTransport(HeatTransportSpec::PipeSegment(PipeSegmentSpec {
            flow_model: PipeFlowModel::HomogeneousVaporLiquid,
            ..spec
        })),
    );
}

#[test]
fn relief_valve_inspector_enables_the_ideal_basis_and_shows_the_nozzle_estimate() {
    use flowsheet_core::units::HeatTransportSpec;
    use flowsheet_core::units::heat_transport::ReliefValveSpec;
    use flowsheet_project::{CubicVariantChoice, PackageSelection};

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["nitrogen".into()],
        "prescribed relief case form test",
    ));
    let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(40.0, 150.0));
    let relief = ed.add_unit_at(UnitKind::ReliefValve, egui::pos2(220.0, 150.0));
    let product = ed.add_unit_at(UnitKind::Product, egui::pos2(420.0, 150.0));
    ed.fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(300.0),
            pressure_pa: Some(300_000.0),
            molar_flow_mol_s: Some(100.0),
        },
    );
    ed.feeds.insert(feed, vec![1.0]);
    ed.fs
        .connect(PortRef::new(feed, 0), PortRef::new(relief, 0))
        .unwrap();
    ed.fs
        .connect(PortRef::new(relief, 1), PortRef::new(product, 0))
        .unwrap();
    ed.selection = Some(Selection::Unit(relief));

    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_label("Choked ideal gas").click();
    h.run();
    h.get_by_label("Absolute back pressure");
    h.get_by_label("Gas cp/cv");
    let ed = h.state_mut().editor_mut();
    assert_eq!(
        ed.fs.unit(relief).unwrap().spec,
        UnitSpec::HeatTransport(HeatTransportSpec::ReliefValve(
            ReliefValveSpec::ChokedIdealGas {
                back_pressure_pa: None,
                heat_capacity_ratio: None,
            }
        ))
    );
    ed.fs.set_spec(
        relief,
        UnitSpec::HeatTransport(HeatTransportSpec::ReliefValve(
            ReliefValveSpec::ChokedIdealGas {
                back_pressure_pa: Some(101_325.0),
                heat_capacity_ratio: Some(1.4),
            },
        )),
    );
    h.run();
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    h.get_by_label("Ideal sonic throat area");
    h.get_by_label("Ideal choking limit (back pressure)");

    h.get_by_label("Subcritical ideal gas").click();
    h.run();
    let ed = h.state_mut().editor_mut();
    assert_eq!(
        ed.fs.unit(relief).unwrap().spec,
        UnitSpec::HeatTransport(HeatTransportSpec::ReliefValve(
            ReliefValveSpec::SubcriticalIdealGas {
                back_pressure_pa: Some(101_325.0),
                heat_capacity_ratio: Some(1.4),
            },
        ))
    );
    ed.fs.set_spec(
        relief,
        UnitSpec::HeatTransport(HeatTransportSpec::ReliefValve(
            ReliefValveSpec::SubcriticalIdealGas {
                back_pressure_pa: Some(235_000.0),
                heat_capacity_ratio: Some(1.4),
            },
        )),
    );
    h.run();
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    h.get_by_label("Ideal subcritical throat area");
}

#[test]
fn two_stream_exchanger_and_air_cooler_solve_fixed_approaches_from_properties() {
    use flowsheet_core::ExchangerSpec;
    use flowsheet_core::units::HeatTransportSpec;
    use flowsheet_core::units::heat_transport::{
        AirCoolerAirSide, AirCoolerFanRating, AirCoolerSpec, AirCoolerThermal,
    };
    use flowsheet_project::{CubicVariantChoice, PackageSelection};

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["methane".into()],
        "fixed terminal approach UI test",
    ));
    let hot = ed.add_unit_at(UnitKind::Feed, egui::pos2(30.0, 120.0));
    let cold = ed.add_unit_at(UnitKind::Feed, egui::pos2(30.0, 220.0));
    let exchanger = ed.add_unit_at(UnitKind::HeatExchanger, egui::pos2(190.0, 150.0));
    let cooler = ed.add_unit_at(UnitKind::AirCooler, egui::pos2(340.0, 100.0));
    let hot_product = ed.add_unit_at(UnitKind::Product, egui::pos2(510.0, 100.0));
    let cold_product = ed.add_unit_at(UnitKind::Product, egui::pos2(510.0, 220.0));
    for (feed, t, n) in [(hot, 430.0, 3.0), (cold, 300.0, 1.0)] {
        ed.fs.set_spec(
            feed,
            UnitSpec::Feed {
                temperature_k: Some(t),
                pressure_pa: Some(2e6),
                molar_flow_mol_s: Some(n),
            },
        );
        ed.feeds.insert(feed, vec![1.0]);
    }
    let mut air_spec = AirCoolerSpec {
        ambient_temperature_k: Some(295.0),
        air_side: AirCoolerAirSide::Specified {
            air_mass_flow_kg_s: Some(4.0),
            fan_power_w: 500.0,
        },
        ..Default::default()
    };
    ed.fs.set_spec(
        cooler,
        UnitSpec::HeatTransport(HeatTransportSpec::AirCooler(air_spec.clone())),
    );
    for ((a, ap), (b, bp)) in [
        ((hot, 0), (exchanger, 0)),
        ((cold, 0), (exchanger, 1)),
        ((exchanger, 2), (cooler, 0)),
    ] {
        ed.fs
            .connect(PortRef::new(a, ap), PortRef::new(b, bp))
            .unwrap();
    }
    let cold_out = ed
        .fs
        .connect(PortRef::new(exchanger, 3), PortRef::new(cold_product, 0))
        .unwrap();
    let cooled_out = ed
        .fs
        .connect(PortRef::new(cooler, 1), PortRef::new(hot_product, 0))
        .unwrap();
    ed.selection = Some(Selection::Unit(exchanger));

    let mut h = Harness::builder()
        .with_size(vec2(WINDOW.x, 1200.0))
        .with_theme(egui::Theme::Dark)
        .build_eframe(move |_cc| app);
    h.run();
    h.get_by_label("Fixed hot-end approach").click();
    h.run();
    h.get_by_label("Hot inlet − cold outlet");
    h.get_by_label("Enter hot inlet − cold outlet").click();
    h.run();
    type_and_accept(&mut h, "0");
    assert!(matches!(
        h.state().editor().fs.unit(exchanger).unwrap().spec,
        UnitSpec::HeatExchanger {
            thermal: ExchangerSpec::HotEndApproach(Some(0.0)),
            ..
        },
    ));

    h.state_mut().editor_mut().selection = Some(Selection::Unit(cooler));
    h.run();
    h.get_by_label("Fixed cold-end approach").click();
    h.run();
    h.get_by_label("Process outlet − ambient air inlet");
    h.get_by_label("Enter process outlet − ambient air inlet")
        .click();
    h.run();
    type_and_accept(&mut h, "0");
    air_spec.thermal = AirCoolerThermal::ColdEndApproach(Some(0.0));
    assert_eq!(
        h.state().editor().fs.unit(cooler).unwrap().spec,
        UnitSpec::HeatTransport(HeatTransportSpec::AirCooler(air_spec)),
    );
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    h.get_by_label("Achieved cold-end approach");
    h.get_by_label("Pre-fan air outlet temperature");
    let result = h.state().editor().results.as_ref().unwrap();
    assert_eq!(
        result.streams[&cold_out]
            .state
            .as_ref()
            .unwrap()
            .temperature_k,
        430.0
    );
    assert_eq!(
        result.streams[&cooled_out]
            .state
            .as_ref()
            .unwrap()
            .temperature_k,
        295.0
    );
    assert!(result.units[&exchanger].transferred_duty_w.unwrap() > 0.0);
    assert!(result.units[&cooler].duty_w < 0.0);
    h.state_mut().editor_mut().selection = Some(Selection::Unit(exchanger));
    h.run();
    h.get_by_label("Achieved hot-end approach");
    h.get_by_label("Transferred duty (hot to cold)");

    h.state_mut().editor_mut().selection = Some(Selection::Unit(cooler));
    h.run();
    h.get_by_label("UA rating").click();
    h.run();
    h.get_by_label("Effective UA");
    h.get_by_label("Enter effective UA").click();
    h.run();
    type_and_accept(&mut h, "1000 W/K");
    assert!(matches!(
        h.state().editor().fs.unit(cooler).unwrap().spec,
        UnitSpec::HeatTransport(HeatTransportSpec::AirCooler(AirCoolerSpec {
            thermal: AirCoolerThermal::Ua(Some(1_000.0)),
            ..
        }))
    ));
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    h.get_by_label("Pre-fan air outlet temperature");
    h.get_by_label("Achieved hot-end approach");
    h.get_by_label("Achieved cold-end approach");

    h.get_by_label("Fan curve rating").click();
    h.run();
    h.get_by_label("Ambient air pressure");
    h.get_by_label("Air-path reference flow area");
    let UnitSpec::HeatTransport(HeatTransportSpec::AirCooler(mut spec)) =
        h.state().editor().fs.unit(cooler).unwrap().spec.clone()
    else {
        panic!("expected air cooler specification");
    };
    assert!(matches!(spec.air_side, AirCoolerAirSide::FanRating(_)));
    spec.air_side = AirCoolerAirSide::FanRating(Box::new(AirCoolerFanRating {
        ambient_pressure_pa: Some(86_115.0),
        reference_density_kg_m3: Some(1.2),
        low_flow_m3_s: Some(4.0),
        low_flow_total_pressure_pa: Some(300.0),
        high_flow_m3_s: Some(12.0),
        high_flow_total_pressure_pa: Some(100.0),
        reference_flow_area_m2: Some(0.8),
        total_loss_coefficient: Some(4.0),
        total_efficiency: Some(0.6),
    }));
    h.state_mut().editor_mut().fs.set_spec(
        cooler,
        UnitSpec::HeatTransport(HeatTransportSpec::AirCooler(spec)),
    );
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    h.get_by_label("Rated air volume flow");
    h.get_by_label("Rated dry-air mass flow");
    h.get_by_label("Fan total pressure rise");
    h.get_by_label("Fan shaft power");
}

#[test]
fn multi_stream_exchanger_solves_a_fixed_terminal_approach_with_zones_from_properties() {
    use egui::accesskit::Role;
    use flowsheet_core::units::HeatTransportSpec;
    use flowsheet_core::units::heat_transport::{ExchangerPassThermal, MultiStreamExchangerSpec};
    use flowsheet_project::{CubicVariantChoice, PackageSelection};

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["methane".into()],
        "multi-stream exchanger UI test",
    ));
    let exchanger = ed.add_unit_at(UnitKind::MultiStreamExchanger, egui::pos2(220.0, 150.0));
    let mut spec = MultiStreamExchangerSpec::with_pass_count(2);
    spec.passes[0].thermal = ExchangerPassThermal::Balance;
    spec.passes[1].thermal = ExchangerPassThermal::Duty(Some(0.0));
    ed.fs.set_spec(
        exchanger,
        UnitSpec::HeatTransport(HeatTransportSpec::MultiStreamExchanger(spec.clone())),
    );
    let mut cold_outlet = None;
    for (i, (t, n, y)) in [(390.0, 3.0, 120.0), (300.0, 1.0, 220.0)]
        .into_iter()
        .enumerate()
    {
        let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(40.0, y));
        let product = ed.add_unit_at(UnitKind::Product, egui::pos2(420.0, y));
        ed.fs.set_spec(
            feed,
            UnitSpec::Feed {
                temperature_k: Some(t),
                pressure_pa: Some(2e6),
                molar_flow_mol_s: Some(n),
            },
        );
        ed.feeds.insert(feed, vec![1.0]);
        ed.fs
            .connect(PortRef::new(feed, 0), PortRef::new(exchanger, i * 2))
            .unwrap();
        let outlet = ed
            .fs
            .connect(PortRef::new(exchanger, i * 2 + 1), PortRef::new(product, 0))
            .unwrap();
        if i == 1 {
            cold_outlet = Some(outlet);
        }
    }
    ed.selection = Some(Selection::Unit(exchanger));

    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_label("Pass setup");
    h.get_by_label("Approach limits");
    h.get_by_label("Pass specifications");
    h.get_by_role_and_label(Role::RadioGroup, "Pass 2 specification")
        .get_by_role_and_label(Role::RadioButton, "Fixed approach")
        .click_accesskit();
    h.run();
    h.get_by_label("Hot inlet − cold outlet");
    h.get_by_label("Enter pass 2 fixed terminal approach")
        .click_accesskit();
    h.run();
    type_and_accept(&mut h, "0");
    spec.passes[1].thermal = ExchangerPassThermal::TerminalApproach {
        reference_pass: 1,
        approach_k: Some(0.0),
    };
    h.get_by_label("Full-span zones").click_accesskit();
    h.run();
    spec.check_internal_zones = true;
    assert_eq!(
        h.state().editor().fs.unit(exchanger).unwrap().spec,
        UnitSpec::HeatTransport(HeatTransportSpec::MultiStreamExchanger(spec)),
    );

    key(&mut h, Key::F5);
    finish_solve(&mut h);
    h.get_by_label("Transferred duty (hot to cold)");
    h.get_by_label("Pass 1 duty (+ into fluid)");
    h.get_by_label("Pass 2 duty (+ into fluid)");
    h.get_by_label("Pass 2 terminal approach");
    h.get_by_label("Minimum zone approach");
    h.get_by_label("Zone pinch location");
    h.get_by_label("Hot pass 1, cold pass 2 at 100.00% duty from the cold end");
    let result = h.state().editor().results.as_ref().unwrap();
    assert!(result.units[&exchanger].transferred_duty_w.unwrap() > 0.0);
    assert_eq!(
        result.streams[&cold_outlet.unwrap()]
            .state
            .as_ref()
            .unwrap()
            .temperature_k,
        390.0
    );
}

#[test]
fn multi_stream_exchanger_automatic_duty_enables_zone_results() {
    use flowsheet_core::units::HeatTransportSpec;
    use flowsheet_core::units::heat_transport::{
        ExchangerPassDirection::{Cold, Hot},
        ExchangerPassThermal::{AutomaticDuty, Balance, Duty, OutletTemperature},
        MultiStreamExchangerSpec,
    };
    use flowsheet_project::{CubicVariantChoice, PackageSelection};

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["methane".into()],
        "automatic multi-stream duty UI test",
    ));
    let at = egui::pos2;
    let exchanger = ed.add_unit_at(UnitKind::MultiStreamExchanger, at(220.0, 150.0));
    let mut spec = MultiStreamExchangerSpec::default();
    for (i, (t, flow, direction, thermal)) in [
        (295.0, 1.0, Cold, OutletTemperature(Some(320.0))),
        (300.0, 2.0, Cold, Balance),
        (410.0, 3.0, Hot, Duty(Some(-1_000.0))),
    ]
    .into_iter()
    .enumerate()
    {
        spec.passes[i].direction = direction;
        spec.passes[i].thermal = thermal;
        let y = 80.0 + 100.0 * i as f32;
        let feed = ed.add_unit_at(UnitKind::Feed, at(40.0, y));
        let product = ed.add_unit_at(UnitKind::Product, at(420.0, y));
        ed.fs.set_spec(
            feed,
            UnitSpec::Feed {
                temperature_k: Some(t),
                pressure_pa: Some(2e6),
                molar_flow_mol_s: Some(flow),
            },
        );
        ed.feeds.insert(feed, vec![1.0]);
        ed.fs
            .connect(PortRef::new(feed, 0), PortRef::new(exchanger, i * 2))
            .unwrap();
        ed.fs
            .connect(PortRef::new(exchanger, i * 2 + 1), PortRef::new(product, 0))
            .unwrap();
    }
    ed.fs.set_spec(
        exchanger,
        UnitSpec::HeatTransport(HeatTransportSpec::MultiStreamExchanger(spec.clone())),
    );
    ed.selection = Some(Selection::Unit(exchanger));
    let mut h = Harness::builder()
        .with_size(vec2(WINDOW.x, 1200.0))
        .with_theme(egui::Theme::Dark)
        .build_eframe(move |_cc| app);
    h.run();
    for i in [0, 1] {
        h.get_all_by_label("Automatic duty").nth(i).unwrap().click();
        h.run();
        spec.passes[i].thermal = AutomaticDuty;
    }
    assert_eq!(
        h.state().editor().fs.unit(exchanger).unwrap().spec,
        UnitSpec::HeatTransport(HeatTransportSpec::MultiStreamExchanger(spec)),
    );
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    h.get_by_label("Minimum zone approach");
    h.get_by_label("Zone pinch location");
    let result = h.state().editor().results.as_ref().unwrap();
    let unit = &result.units[&exchanger];
    assert_eq!(unit.transferred_duty_w, Some(1_000.0));
    assert!(unit.exchanger_zone_pinch.is_some());
}

/// Splitter, pump, compressor, expander, and two-stream heat exchanger
/// wired into one small flowsheet.
fn equipment_gallery() -> FlowsheetApp {
    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    let at = egui::pos2;
    let feed1 = ed.add_unit_at(UnitKind::Feed, at(-100.0, 0.0));
    let tee = ed.add_unit_at(UnitKind::Splitter, at(20.0, 0.0));
    let pump = ed.add_unit_at(UnitKind::Pump, at(140.0, -60.0));
    let p1 = ed.add_unit_at(UnitKind::Product, at(300.0, -80.0));
    let comp = ed.add_unit_at(UnitKind::Compressor, at(140.0, 60.0));
    let exp = ed.add_unit_at(UnitKind::Expander, at(260.0, 60.0));
    let hx = ed.add_unit_at(UnitKind::HeatExchanger, at(440.0, 70.0));
    let feed2 = ed.add_unit_at(UnitKind::Feed, at(260.0, 160.0));
    let p2 = ed.add_unit_at(UnitKind::Product, at(660.0, 60.0));
    let p3 = ed.add_unit_at(UnitKind::Product, at(660.0, 140.0));
    for ((a, pa), (b, pb)) in [
        ((feed1, 0), (tee, 0)),
        ((tee, 1), (pump, 0)),
        ((pump, 1), (p1, 0)),
        ((tee, 2), (comp, 0)),
        ((comp, 1), (exp, 0)),
        ((exp, 1), (hx, 0)),
        ((feed2, 0), (hx, 1)),
        ((hx, 2), (p2, 0)),
        ((hx, 3), (p3, 0)),
    ] {
        ed.connect(PortRef::new(a, pa), PortRef::new(b, pb))
            .expect("gallery connection");
    }
    ed.selection = None;
    ed.fit_requested = true;
    app
}

#[test]
fn equipment_gallery_is_fully_connected() {
    let app = equipment_gallery();
    let fs = &app.editor().fs;
    assert_eq!(fs.streams().count(), 9);
    assert!(
        !fs.diagnostics()
            .iter()
            .any(|d| matches!(d.kind, flowsheet_core::DiagnosticKind::UnconnectedPort(_)))
    );
}

#[test]
fn snapshot_equipment_gallery_dark() {
    snapshot_equipment_gallery(egui::Theme::Dark, "equipment_gallery_dark");
}

#[test]
fn snapshot_equipment_gallery_light() {
    snapshot_equipment_gallery(egui::Theme::Light, "equipment_gallery_light");
}

fn snapshot_equipment_gallery(theme: egui::Theme, name: &str) {
    let mut h = harness(equipment_gallery(), theme);
    // Show subdivisions in the fade range, with unsolved equipment and
    // material arrows sharing the same drawing space.
    let zoom = h.state().editor().viewport.zoom;
    assert!((0.7..0.85).contains(&zoom), "{name} fitted at {zoom}");
    check_snapshot(&mut h, name);
}

/// Solves synchronously and pins the completion time, so snapshots do not
/// depend on the clock.
fn solve_now(app: &mut FlowsheetApp) {
    let ed = app.editor_mut();
    ed.start_solve(None);
    ed.wait_for_solve();
    if let Some(r) = &mut ed.results {
        r.solved_at_unix_s = 1_794_150_131;
    }
}

/// Steps the UI until the background solve has finished.
fn finish_solve(h: &mut Harness<FlowsheetApp>) {
    finish_solve_within(
        h,
        std::time::Duration::from_secs(60),
        std::time::Duration::from_millis(5),
    );
}

fn finish_stress_test_solve(h: &mut Harness<FlowsheetApp>) {
    // Full process examples can take longer while other UI tests run. Poll
    // through the normal UI path with fewer redundant frames during the solve.
    finish_solve_within(
        h,
        std::time::Duration::from_secs(180),
        std::time::Duration::from_millis(50),
    );
}

fn finish_solve_within(
    h: &mut Harness<FlowsheetApp>,
    timeout: std::time::Duration,
    frame_interval: std::time::Duration,
) {
    let start = std::time::Instant::now();
    while h.state().editor().is_solving() {
        assert!(
            start.elapsed() < timeout,
            "solve did not finish in {timeout:?}"
        );
        h.step();
        std::thread::sleep(frame_interval);
    }
    h.step();
    h.step();
}

fn statuses(h: &mut Harness<FlowsheetApp>) -> Vec<(String, ItemStatus)> {
    let ed = h.state_mut().editor_mut();
    let fps = ed.fingerprints();
    let issues = ed.input_issues();
    ed.fs
        .units()
        .map(|u| (u.name.clone(), ed.unit_status(u.id, &fps, &issues)))
        .collect()
}

#[test]
fn solve_availability_matches_across_toolbar_menu_and_f5() {
    use egui_kittest::kittest::NodeT;
    use flowsheet_project::{CubicVariantChoice, PackageSelection};

    let mut app = FlowsheetApp::default();
    app.editor_mut()
        .new_project(PackageSelection::zero_interactions(
            CubicVariantChoice::PengRobinsonBostonMathias,
            vec!["methane".into()],
            "solve availability UI test",
        ));
    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_label("Stream table").click();
    h.run();
    assert!(h.get_by_label("Solve (F5)").accesskit_node().is_disabled());
    h.get_by_role_and_label(egui::accesskit::Role::MenuItem, "Flowsheet")
        .click();
    h.run();
    assert!(
        h.get_by_role_and_label(egui::accesskit::Role::MenuItem, "Solve")
            .accesskit_node()
            .is_disabled()
    );
    key(&mut h, Key::Escape);

    let canvas = h.state().editor().canvas_rect.center();
    click_at(&mut h, canvas);
    assert!(
        h.get_by_role_and_label(egui::accesskit::Role::Pane, "Flowsheet canvas")
            .is_focused()
    );
    key(&mut h, Key::F5);
    let ed = h.state().editor();
    assert!(!ed.is_solving());
    assert!(ed.results.is_none());
    assert!(ed.failure.is_none());
    h.get_by_label("Solve unavailable. The flowsheet has no feed.");

    // Reach the diagnostic from Stream table using only Tab and Enter.
    for _ in 0..50 {
        if h.get_by_label("Show messages").is_focused() {
            break;
        }
        key(&mut h, Key::Tab);
    }
    assert!(h.get_by_label("Show messages").is_focused());
    key(&mut h, Key::Enter);
    h.get_by_label("! The flowsheet has no feed.");
    assert!(
        h.get_by_label("Messages, 0 errors, 0 warnings, 1 missing input")
            .is_focused()
    );

    let ed = h.state_mut().editor_mut();
    let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(40.0, 100.0));
    let product = ed.add_unit_at(UnitKind::Product, egui::pos2(220.0, 100.0));
    ed.fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(300.0),
            pressure_pa: Some(1e6),
            molar_flow_mol_s: Some(1.0),
        },
    );
    ed.feeds.insert(feed, vec![1.0]);
    ed.connect(PortRef::new(feed, 0), PortRef::new(product, 0))
        .unwrap();
    h.run();
    assert!(h.query_by_label_contains("has no feed").is_none());
    assert!(!h.get_by_label("Solve (F5)").accesskit_node().is_disabled());
    h.get_by_role_and_label(egui::accesskit::Role::MenuItem, "Flowsheet")
        .click();
    h.run();
    assert!(
        !h.get_by_role_and_label(egui::accesskit::Role::MenuItem, "Solve")
            .accesskit_node()
            .is_disabled()
    );
    h.get_by_role_and_label(egui::accesskit::Role::MenuItem, "Solve")
        .click();
    h.step();
    finish_solve(&mut h);
    assert!(h.state_mut().editor_mut().results.take().is_some());

    h.get_by_label("Solve (F5)").click();
    h.step();
    finish_solve(&mut h);
    assert!(h.state_mut().editor_mut().results.take().is_some());

    click_at(&mut h, canvas);
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    assert!(h.state().editor().results.is_some());
}

/// Proposal section 4.1, steps 5–7, driven through the interface: solve,
/// change the valve pressure (downstream turns stale), solve again, save,
/// reopen and find the results current.
#[test]
fn demonstration_is_solved_modified_saved_and_reopened() {
    let example = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/demonstration.flowsheet.json");
    let mut h = harness(FlowsheetApp::with_file(example), egui::Theme::Dark);
    h.get_by_label("Solve (F5)").click();
    h.step();
    finish_solve(&mut h);
    assert!(
        statuses(&mut h)
            .iter()
            .all(|(_, s)| *s == ItemStatus::Solved),
        "{:?}",
        statuses(&mut h)
    );

    let valve = unit_of_kind(&h, UnitKind::Valve);
    h.state_mut().editor_mut().selection = Some(Selection::Unit(valve));
    h.state_mut().editor_mut().fs.set_spec(
        valve,
        UnitSpec::Valve {
            pressure: PressureSpec::OutletPressure(Some(2.0e6)),
        },
    );
    h.step();
    for (name, s) in statuses(&mut h) {
        let downstream = ["V-100", "D-100", "Vapor", "Liquid"].contains(&name.as_str());
        let expected = if downstream {
            ItemStatus::Stale
        } else {
            ItemStatus::Solved
        };
        assert_eq!(s, expected, "{name}");
    }

    key(&mut h, Key::F5);
    finish_solve(&mut h);
    assert!(
        statuses(&mut h)
            .iter()
            .all(|(_, s)| *s == ItemStatus::Solved)
    );

    let dir = std::env::temp_dir().join(format!("thermo-desktop-ui-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("demo.flowsheet.json");
    h.state_mut().editor_mut().save_to(&path).unwrap();
    let mut reopened = harness(FlowsheetApp::with_file(path.clone()), egui::Theme::Dark);
    assert_eq!(
        reopened.state().editor().path.as_deref(),
        Some(path.as_path())
    );
    assert!(!reopened.state().editor().is_modified());
    assert!(
        statuses(&mut reopened)
            .iter()
            .all(|(_, s)| *s == ItemStatus::Solved)
    );
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(saved.contains("\"format_version\": 5"));
    assert!(saved.contains("\"outlet_pressure_pa\": 2000000.0"));
}

#[test]
fn failed_solve_is_shown_at_the_unit_and_values_are_not_current() {
    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Dark);
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    let valve = unit_of_kind(&h, UnitKind::Valve);
    {
        let ed = h.state_mut().editor_mut();
        ed.fs.set_spec(
            valve,
            UnitSpec::Valve {
                pressure: PressureSpec::OutletPressure(Some(6.0e6)),
            },
        );
        ed.selection = Some(Selection::Unit(valve));
    }
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    let s = statuses(&mut h);
    assert!(s.contains(&("V-100".into(), ItemStatus::Failed)), "{s:?}");
    assert!(s.contains(&("D-100".into(), ItemStatus::Stale)), "{s:?}");
    assert!(s.contains(&("M-100".into(), ItemStatus::Solved)), "{s:?}");
    // The properties panel names the cause.
    let message = h.state().editor().failure.as_ref().unwrap().message.clone();
    h.get_by_label(&format!("✖ {message}"));
}

/// The demonstration feeds routed through a heat exchanger that moves 1 kW
/// from the 350 K feed (hot side) to the 330 K feed (cold side).
fn exchanger_app() -> (FlowsheetApp, UnitId) {
    let mut project =
        flowsheet_project::demonstration(flowsheet_project::CubicVariantChoice::PengRobinson);
    let fs = &mut project.flowsheet;
    let feed_at = |fs: &flowsheet_core::Flowsheet, t: f64| {
        fs.units()
            .find(|u| matches!(u.spec, UnitSpec::Feed { temperature_k: Some(x), .. } if x == t))
            .unwrap()
            .id
    };
    let (cold, hot) = (feed_at(fs, 330.0), feed_at(fs, 350.0));
    let others: Vec<_> = fs
        .units()
        .filter(|u| u.kind != UnitKind::Feed)
        .map(|u| u.id)
        .collect();
    for id in others {
        fs.remove_unit(id);
    }
    let ex = fs.add_unit(UnitKind::HeatExchanger);
    fs.set_spec(
        ex,
        UnitSpec::HeatExchanger {
            thermal: flowsheet_core::ExchangerSpec::Duty(Some(1000.0)),
            hot_pressure_drop_pa: 0.0,
            cold_pressure_drop_pa: 0.0,
            sizing: None,
        },
    );
    fs.connect(PortRef::new(hot, 0), PortRef::new(ex, 0))
        .unwrap();
    fs.connect(PortRef::new(cold, 0), PortRef::new(ex, 1))
        .unwrap();
    for port in [2, 3] {
        let product = fs.add_unit(UnitKind::Product);
        fs.connect(PortRef::new(ex, port), PortRef::new(product, 0))
            .unwrap();
    }
    let mut app = FlowsheetApp::default();
    app.editor_mut().load_project(project);
    (app, ex)
}

#[test]
fn exchanger_shows_transferred_duty_in_display_units() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let (mut app, ex) = exchanger_app();
    solve_now(&mut app);
    let stored = &app.editor().results.as_ref().unwrap().units[&ex];
    assert_eq!(
        (stored.duty_w, stored.transferred_duty_w),
        (0.0, Some(1000.0))
    );
    app.editor_mut().selection = Some(Selection::Unit(ex));
    let mut h = harness(app, egui::Theme::Dark);
    check_equipment_sections(&h, UnitKind::HeatExchanger);
    h.get_by_label("Transferred duty (hot to cold)");
    for (symbol, transferred) in [("bar", "1.00000 kW"), ("Pa", "1000.00 W")] {
        let hot = h.get_by_role_and_label(Role::SpinButton, "Hot-side pressure drop");
        let cold = h.get_by_role_and_label(Role::SpinButton, "Cold-side pressure drop");
        assert_eq!(hot.rect().right(), cold.rect().right());
        for field in [hot, cold] {
            assert_eq!(field.accesskit_node().data().numeric_value(), Some(0.0));
            assert_eq!(
                field.accesskit_node().data().description(),
                Some(format!("Specified. 0 {symbol}").as_str())
            );
        }
        h.get_by_label(transferred);
        if symbol == "bar" {
            switch_to_si(&mut h);
        }
    }

    // A result without a stored transferred duty (read from a version-2
    // file) asks for a recalculation instead of showing a number.
    h.state_mut()
        .editor_mut()
        .results
        .as_mut()
        .unwrap()
        .units
        .get_mut(&ex)
        .unwrap()
        .transferred_duty_w = None;
    h.run();
    h.get_by_label("not stored — recalculate");
}

#[test]
fn exchanger_sizing_is_opt_in_and_displays_missing_basis_after_solve() {
    use egui::accesskit::Role;

    let (mut app, ex) = exchanger_app();
    app.editor_mut().selection = Some(Selection::Unit(ex));
    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_label("FEL sizing").click();
    h.run();
    h.get_by_role_and_label(Role::SpinButton, "Design U");
    h.get_by_role_and_label(Role::SpinButton, "LMTD correction factor");
    h.get_by_role_and_label(Role::Button, "Set design U")
        .focus();
    h.run();
    key(&mut h, Key::Enter);
    h.run();
    h.get_by_role_and_label(Role::Button, "Clear design U")
        .click_accesskit();
    h.run();
    h.get_by_role_and_label(Role::Button, "Set design U");
    solve_now(h.state_mut());
    h.run();
    h.get_by_label("FEL sizing unavailable");
    h.get_by_label("Transferred duty (hot to cold)");
}

#[test]
fn cancel_stops_a_running_solve_without_changing_results() {
    use egui::accesskit::{Live, Role};
    use egui_kittest::kittest::NodeT;

    let mut h = harness(
        FlowsheetApp::with_recycle_demonstration(),
        egui::Theme::Dark,
    );
    let _hold = start_held_solve(&mut h);
    h.step();
    assert!(h.state().editor().is_solving());
    let status = h
        .get_by_role_and_label(Role::Status, "Solving flowsheet.")
        .accesskit_node();
    assert_eq!(status.data().live(), Some(Live::Polite));
    let status_id = status.locate().1;
    assert!(h.query_by_label("Solve (F5)").is_none());
    assert!(
        h.get_by_label("Cancel")
            .accesskit_node()
            .data()
            .description()
            .unwrap()
            .starts_with("Solving ")
    );
    h.get_by_label("Cancel").click_accesskit();
    h.step();
    let ed = h.state().editor();
    assert!(!ed.is_solving());
    assert!(ed.results.is_none());
    let cancelled = h.get_by_role_and_label(Role::Status, "Solve cancelled.");
    assert_eq!(cancelled.accesskit_node().locate().1, status_id);
    h.run();
    assert!(h.query_by_label("Cancel").is_none());
    h.get_by_label("Solve (F5)");
}

#[test]
fn shared_live_status_announces_solve_and_feedback_without_taking_focus() {
    use egui::accesskit::{Live, Role};
    use egui_kittest::kittest::NodeT;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Dark);
    choose_layout(&mut h, "Canvas only");
    let focus = h.get_by_role_and_label(Role::Tab, "Flowsheet");
    focus.focus();
    h.run();
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    let status_id = h
        .get_by_role_and_label(Role::Status, "Flowsheet solved.")
        .accesskit_node()
        .locate()
        .1;
    let check = |h: &Harness<FlowsheetApp>, message, workspace| {
        let status = h
            .get_by_role_and_label(Role::Status, message)
            .accesskit_node();
        assert_eq!(status.locate().1, status_id);
        assert_eq!(status.data().live(), Some(Live::Polite));
        assert!(h.get_by_role_and_label(Role::Tab, workspace).is_focused());
    };
    check(&h, "Flowsheet solved.", "Flowsheet");
    let valve = unit_of_kind(&h, UnitKind::Valve);
    h.state_mut().editor_mut().fs.set_spec(
        valve,
        UnitSpec::Valve {
            pressure: PressureSpec::OutletPressure(Some(6.0e6)),
        },
    );
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    for _ in 0..3 {
        h.step();
        check(&h, "Solve failed. See Messages for details.", "Flowsheet");
    }
    let properties = h.get_by_role_and_label(Role::Tab, "Properties");
    properties.focus();
    h.run();
    key(&mut h, Key::Enter);
    check(&h, "Solve failed. See Messages for details.", "Properties");

    h.state_mut().editor_mut().status = Some("Project components updated.".into());
    h.run();
    h.get_by_role_and_label(Role::Status, "Project components updated.");
    check(&h, "Solve failed. See Messages for details.", "Properties");
    h.get_by_role_and_label(Role::Button, "Dismiss project feedback");
}

#[test]
fn workspace_tabs_sit_between_the_menu_bar_and_toolbar() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    for scale in [1.0, 1.5] {
        let h = harness_at_scale(
            FlowsheetApp::with_demonstration(),
            egui::Theme::Light,
            vec2(1024.0, 640.0),
            scale,
        );
        let viewport = h.ctx.content_rect();
        let menu = h.get_by_role(Role::MenuBar).get_by_label("Help").rect();
        let file = h.get_by_role(Role::MenuBar).get_by_label("File").rect();
        let toolbar = h.get_by_label("New").rect();
        let tabs = h.get_by_role_and_label(Role::TabList, "Workspace");
        let flowsheet = tabs.get_by_role_and_label(Role::Tab, "Flowsheet");
        assert_eq!(flowsheet.accesskit_node().is_selected(), Some(true));
        assert!((flowsheet.rect().left() - file.left()).abs() <= 8.0);
        for label in ["Flowsheet", "Properties"] {
            let rect = tabs.get_by_role_and_label(Role::Tab, label).rect();
            assert!(viewport.contains_rect(rect), "{scale}: {label} {rect:?}");
            assert!(rect.height() >= 28.0);
            assert!((rect.top() - flowsheet.rect().top()).abs() <= 1.0);
            assert!(
                rect.top() >= menu.bottom(),
                "{scale}: {label} overlaps the menu"
            );
            assert!(
                rect.bottom() <= toolbar.top(),
                "{scale}: {label} overlaps the toolbar"
            );
        }
        h.get_by_role_and_label(Role::TabPanel, "Flowsheet");
    }
}

#[test]
fn shared_toolbar_and_workspace_tabs_fit_in_comfortable_density_at_high_scale() {
    use egui::accesskit::{Role, Toggled};
    use egui_kittest::kittest::NodeT;

    let storage = LayoutStorage(BTreeMap::from([(
        "desktop_appearance_v1".into(),
        "(density: Comfortable)".into(),
    )]));
    let labels = [
        "New",
        "Open",
        "Save",
        "Undo",
        "Redo",
        "Solve (F5)",
        "Auto-solve",
        "Zoom out",
        "Zoom percentage",
        "Zoom in",
        "Fit view",
        "Inspector",
        "Palette",
        "Results",
    ];
    for scale in [1.5, 2.0] {
        let mut h = harness_at_scale(
            FlowsheetApp::with_demonstration().with_saved_workspace_layout(Some(&storage)),
            egui::Theme::Light,
            vec2(800.0, 500.0),
            scale,
        );
        assert_eq!(h.ctx.global_style().spacing.interact_size.y, 28.0);
        let viewport = h.ctx.content_rect();
        assert!(viewport.contains_rect(h.get_by_role_and_label(Role::MenuItem, "Help").rect()));
        let tabs = h.get_by_role_and_label(Role::TabList, "Workspace");
        for label in ["Flowsheet", "Properties"] {
            let rect = tabs.get_by_role_and_label(Role::Tab, label).rect();
            assert!(viewport.contains_rect(rect), "{scale}: {label} {rect:?}");
        }

        let rects = labels.map(|label| h.get_by_label(label).rect());
        for (index, rect) in rects.iter().enumerate() {
            assert!(
                rects[index + 1..]
                    .iter()
                    .all(|other| !rect.intersects(*other))
            );
            assert!((rect.center().y - rects[0].center().y).abs() <= 1.0);
            let label = labels[index];
            if !viewport.contains_rect(h.get_by_label(label).rect()) {
                h.get_by_label(label).focus();
                h.run();
                h.run_steps(12);
            }
            assert!(
                viewport.contains_rect(h.get_by_label(label).rect()),
                "{scale}: {label}"
            );
        }
        dropdown_trigger(&h, "Units:").focus();
        h.run();
        h.run_steps(12);
        assert!(viewport.contains_rect(dropdown_trigger(&h, "Units:").rect()));
        let inspector = h.get_by_role_and_label(Role::Button, "Inspector");
        assert_eq!(
            inspector.accesskit_node().data().toggled(),
            Some(Toggled::True)
        );
        inspector.focus();
        h.run();
        key(&mut h, Key::Space);
        assert_eq!(
            h.get_by_role_and_label(Role::Button, "Inspector")
                .accesskit_node()
                .data()
                .toggled(),
            Some(Toggled::False),
        );

        h.get_by_role_and_label(Role::Tab, "Flowsheet").focus();
        h.run();
        key(&mut h, Key::ArrowRight);
        let properties = h.get_by_role_and_label(Role::Tab, "Properties");
        assert!(properties.is_focused());
        assert_eq!(properties.accesskit_node().is_selected(), Some(true));
        for label in &labels[7..] {
            assert!(h.query_by_label(label).is_none(), "{label}");
        }
        assert!(!h.get_by_label("Save").accesskit_node().is_disabled());
        assert!(!h.get_by_label("Solve (F5)").accesskit_node().is_disabled());
        key(&mut h, Key::ArrowLeft);
        assert!(h.get_by_role_and_label(Role::Tab, "Flowsheet").is_focused());
    }
}

#[test]
fn canvas_zoom_commands_and_percentage_share_the_viewport() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Dark);
    let field_label = "Zoom percentage";
    let view = |h: &Harness<FlowsheetApp>| h.state().editor().viewport;
    let fitted = view(&h);
    let center = h.state().editor().canvas_rect.center();
    let world = fitted.to_world(h.state().editor().canvas_rect, center);
    let assert_center = |h: &Harness<FlowsheetApp>| {
        assert!(to_screen(h, world).distance(center) < 0.001);
    };

    h.get_by_role_and_label(Role::Button, "Zoom in").click();
    h.run();
    assert!(view(&h).zoom > fitted.zoom);
    assert_center(&h);
    click_at(&mut h, center);
    assert!(
        h.get_by_role_and_label(Role::Pane, "Flowsheet canvas")
            .is_focused()
    );
    key(&mut h, Key::Minus);
    assert!((view(&h).zoom - fitted.zoom).abs() < 0.001);
    key_with_modifiers(&mut h, Key::Plus, Modifiers::SHIFT);
    assert!(view(&h).zoom > fitted.zoom);
    assert_center(&h);
    let zoomed = view(&h);
    key_with_modifiers(&mut h, Key::F10, Modifiers::SHIFT);
    h.get_by_role(Role::Menu);
    key(&mut h, Key::Plus);
    assert_eq!(view(&h), zoomed);
    key(&mut h, Key::Escape);
    assert!(h.query_by_role(Role::Menu).is_none());
    key(&mut h, Key::F);
    assert_eq!(view(&h), fitted);

    for (text, expected) in [
        ("900%", 4.0),
        ("15", 0.25),
        ("125 %", 1.25),
        ("invalid", 1.25),
    ] {
        h.get_by_role_and_label(Role::TextInput, field_label)
            .focus();
        h.run();
        key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
        h.event(Event::Text(text.into()));
        h.run();
        let before = view(&h);
        for keycode in [Key::Plus, Key::Minus, Key::F] {
            key(&mut h, keycode);
        }
        assert_eq!(view(&h), before);
        key(&mut h, Key::Enter);
        assert_eq!(view(&h).zoom, expected, "{text}");
        assert_center(&h);
    }
    h.get_by_role_and_label(Role::TextInput, field_label)
        .focus();
    h.run();
    assert_eq!(
        h.get_by_role_and_label(Role::TextInput, field_label)
            .accesskit_node()
            .data()
            .value(),
        Some("125 %")
    );
    open_menu_path(&mut h, &["View"]);
    h.get_by_role_and_label(Role::MenuItem, "Zoom to 100 %")
        .click();
    h.run();
    assert_eq!(view(&h).zoom, 1.0);
    assert_center(&h);

    click_at(&mut h, center);
    key_with_modifiers(&mut h, Key::Equals, Modifiers::COMMAND);
    assert_eq!(h.ctx.zoom_factor(), 1.25);
    assert_eq!(view(&h).zoom, 1.0);
    key_with_modifiers(&mut h, Key::Minus, Modifiers::COMMAND);
    assert_eq!(h.ctx.zoom_factor(), 1.0);
    assert_eq!(view(&h).zoom, 1.0);
}

#[test]
fn properties_tab_creates_a_package_and_feeds_take_a_composition() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let mut h = harness_at_scale(
        FlowsheetApp::default(),
        egui::Theme::Dark,
        vec2(800.0, 500.0),
        1.25,
    );
    h.get_by_label("New").click();
    h.run();
    h.get_by_role_and_label(Role::TabPanel, "Properties")
        .get_by_role_and_label(Role::Dialog, "New project");
    h.get_by_label("Mixture · 0 selected");
    assert!(h.query_by_label("PR-BM").is_none());
    assert!(
        h.get_by_label("Choose property package")
            .accesskit_node()
            .is_disabled()
    );
    h.get_by_label("methane").click();
    h.run();
    h.get_by_label("Filter components").focus();
    h.run();
    h.event(Event::Text("propane".into()));
    h.run();
    assert!(h.query_by_label("ethane").is_none());
    h.get_by_label("propane").click();
    h.run();
    h.get_by_label("Choose property package").click();
    h.run();
    assert!(h.get_by_label("Create").accesskit_node().is_disabled());

    select_setup_package(&mut h, "Methanol–water (NRTL)");
    h.get_by_label("Incompatible · No component data for methane (CH₄) and 1 more.");
    h.get_by_label("NRTL-IG has mixture data for methanol and water.");
    assert!(h.get_by_label("Create").accesskit_node().is_disabled());
    h.get_by_label("Back to components").focus();
    h.run();
    key(&mut h, Key::Enter);
    h.run();
    h.get_by_label("Remove methane");
    h.get_by_label("Remove propane");
    h.get_by_label("Choose property package").click();
    h.run();
    select_setup_package(&mut h, "PR-BM");
    assert!(
        h.query_by_label("NRTL-IG has mixture data for methanol and water.")
            .is_none()
    );
    let create = h.get_by_label("Create").rect();
    assert!(
        h.ctx.content_rect().contains_rect(create),
        "Create is clipped at {create:?}"
    );
    h.get_by_label("Create").click();
    h.step();
    h.run();
    let ed = h.state().editor();
    let package = ed.package.as_ref().expect("package created");
    assert_eq!(package.components, ["methane", "propane"]);
    assert!(package.interaction_source.contains("zero-kij"));

    h.set_size(WINDOW).run();
    h.get_by_label("Feed").click();
    h.run();
    let feed = unit_of_kind(&h, UnitKind::Feed);
    h.get_by_label("Enter composition").click();
    h.run();
    assert_eq!(h.state().editor().feeds[&feed], vec![0.5, 0.5]);
    h.get_by_role_and_label(Role::Tab, "Properties").focus();
    h.run();
    key(&mut h, Key::Enter);
    let properties = h.get_by_role_and_label(Role::TabPanel, "Properties");
    let components = properties.get_by_role_and_label(Role::Table, "Project components");
    for name in ["methane", "propane"] {
        components.get_by_role_and_label(Role::RowHeader, name);
    }
    properties.get_by_label("Edit components");
    assert_eq!(h.state().editor().selection, Some(Selection::Unit(feed)));
    key(&mut h, Key::ArrowLeft);
    assert!(
        h.query_by_role_and_label(Role::TabPanel, "Properties")
            .is_none()
    );
    assert_eq!(h.state().editor().selection, Some(Selection::Unit(feed)));
}

#[test]
fn edit_project_components_preview_cancel_apply_and_reopen() {
    use egui::accesskit::Role;
    use flowsheet_project::{PackageChoice, PackageSelection, Project};

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(PackageSelection::default_for(
        PackageChoice::PengRobinsonBostonMathias,
        vec!["methane".into(), "ethane".into()],
        thermo_desktop::app::DIALOG_INTERACTIONS,
    ));
    let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(-90.0, 0.0));
    let product = ed.add_unit_at(UnitKind::Product, egui::pos2(90.0, 0.0));
    let stream = ed
        .fs
        .connect(PortRef::new(feed, 0), PortRef::new(product, 0))
        .unwrap();
    ed.fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(300.0),
            pressure_pa: Some(1.0e6),
            molar_flow_mol_s: Some(1.0),
        },
    );
    ed.feeds.insert(feed, vec![0.25, 0.75]);
    ed.selection = None;
    solve_now(&mut app);
    let baseline = app.editor().to_project().unwrap();
    let path = std::env::temp_dir().join(format!(
        "thermo-components-{}.flowsheet.json",
        std::process::id()
    ));
    app.editor_mut().save_to(&path).unwrap();
    let mut h = harness_at_size(app, egui::Theme::Dark, vec2(800.0, 500.0));

    h.get_by_label("Edit components").focus();
    h.run();
    key(&mut h, Key::Enter);
    let dialog = h.get_by_role_and_label(Role::TabPanel, "Properties");
    dialog.get_by_label("Edit components");
    assert!(
        dialog
            .get_by_role_and_label(Role::TextInput, "Filter components")
            .is_focused()
    );
    h.event(Event::Text("propane".into()));
    h.run();
    key(&mut h, Key::Tab);
    assert!(
        h.get_by_role_and_label(Role::Button, "propane")
            .is_focused()
    );
    key(&mut h, Key::Space);
    h.get_by_label("Remove propane");
    h.get_by_label("Review changes").focus();
    h.run();
    key(&mut h, Key::Enter);
    let review = h.get_by_role_and_label(Role::TabPanel, "Properties");
    review.get_by_label("Review component changes");
    review.get_by_label_contains("Set new mole fractions to zero for propane");
    assert!(review.get_by_label("Back").is_focused());
    assert!(review.get_by_label("Apply changes").rect().bottom() <= 500.0);
    for (key, modifiers) in [
        (Key::F5, Modifiers::NONE),
        (Key::S, Modifiers::COMMAND),
        (Key::N, Modifiers::COMMAND),
        (Key::Delete, Modifiers::NONE),
    ] {
        key_with_modifiers(&mut h, key, modifiers);
    }
    assert!(!h.state().editor().is_solving());
    assert_eq!(h.state().editor().to_project().unwrap(), baseline);
    h.get_by_role_and_label(Role::Tab, "Flowsheet").click();
    h.run();
    h.get_by_role_and_label(Role::Tab, "Properties").click();
    h.run();
    h.get_by_label("Remove propane");
    assert!(h.query_by_label("Apply changes").is_none());
    h.get_by_label("Review changes").click();
    h.run();
    h.get_by_label("Apply changes").click();
    h.run();
    assert!(h.get_by_label("Edit components").is_focused());
    let ed = h.state_mut().editor_mut();
    assert_eq!(ed.feeds[&feed], [0.25, 0.75, 0.0]);
    let fps = ed.fingerprints();
    assert_eq!(ed.stream_status(stream, &fps), Some(ItemStatus::Stale));
    let table = thermo_desktop::panels::stream_table_tsv(ed);
    assert!(table.contains("Status\t\tStale (recalculate)"), "{table}");
    assert!(!table.contains("0.75"), "{table}");
    key_with_modifiers(&mut h, Key::S, Modifiers::COMMAND);
    let added = Project::load(&path).unwrap();
    assert_eq!(added.package.components, ["methane", "ethane", "propane"]);
    assert_eq!(added.feeds[&feed], [0.25, 0.75, 0.0]);
    assert!(added.results.is_none());

    for cancel in [true, false] {
        h.get_by_label("Edit components").click();
        h.run();
        h.event(Event::Text("ethane".into()));
        h.run();
        h.get_by_role_and_label(Role::Button, "Remove ethane")
            .click();
        h.run();
        h.get_by_label("Review changes").click();
        h.run();
        let review = h.get_by_role_and_label(Role::TabPanel, "Properties");
        review.get_by_label_contains("Discard ethane mole fraction 0.75");
        review.get_by_label_contains("methane from 0.25 to 1");
        assert!(
            review
                .get_by_label("Apply and discard listed values")
                .rect()
                .bottom()
                <= 500.0
        );
        assert_eq!(h.state().editor().feeds[&feed], [0.25, 0.75, 0.0]);
        if cancel {
            key(&mut h, Key::Escape);
            assert!(
                h.query_by_role_and_label(Role::TabPanel, "Properties")
                    .is_none()
            );
            assert!(h.get_by_label("Edit components").is_focused());
            assert_eq!(
                h.state().editor().to_project().unwrap().to_json().unwrap(),
                added.to_json().unwrap()
            );
        } else {
            key(&mut h, Key::Tab);
            key(&mut h, Key::Tab);
            assert!(
                h.get_by_label("Apply and discard listed values")
                    .is_focused()
            );
            key(&mut h, Key::Enter);
        }
    }
    key_with_modifiers(&mut h, Key::S, Modifiers::COMMAND);
    let reopened = FlowsheetApp::with_file(path.clone());
    let current = reopened.editor().to_project().unwrap();
    assert_eq!(current.package.components, ["methane", "propane"]);
    assert_eq!(current.feeds[&feed], [1.0, 0.0]);
    assert!(current.flowsheet.units().eq(baseline.flowsheet.units()));
    assert!(current.flowsheet.streams().eq(baseline.flowsheet.streams()));
    assert_eq!(current.layout, baseline.layout);
    assert!(current.input_issues().is_empty());
    std::fs::remove_file(path).unwrap();
}

#[test]
fn component_removal_reviews_and_clears_fractionator_targets() {
    use egui::accesskit::Role;
    use flowsheet_core::units::ColumnSpec;
    use flowsheet_core::units::columns::{
        BottomSpecification, ComponentTarget, FractionatorBottom, FractionatorTop, TopSpecification,
    };
    use flowsheet_project::Project;
    use serde_json::json;

    let mut original = json!({
        "format_version": 4,
        "generator": "component removal regression",
        "package": {
            "variant": "PR-BM",
            "components": ["pseudo:light", "pseudo:middle", "pseudo:heavy"],
            "kij": [[0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 0.0, 0.0]],
            "interaction_source": "Zero interactions for component removal regression",
            "ph_minimum_temperature_k": 250.0,
            "ph_maximum_temperature_k": 600.0,
            "pseudo_components": [
                {"id": "pseudo:light", "normal_boiling_point_k": 450.0, "specific_gravity": 0.8},
                {"id": "pseudo:middle", "normal_boiling_point_k": 390.0, "specific_gravity": 0.75},
                {"id": "pseudo:heavy", "normal_boiling_point_k": 500.0, "specific_gravity": 0.85}
            ]
        },
        "units": [
            {"id": 1, "kind": "petroleum_fractionator", "tag": "PF-100",
             "spec": {"type": "columns", "unit": {
                "kind": "petroleum_fractionator", "pressure_pa": 120000.0,
                "top_specification": {"distillate_purity": {"component": "pseudo:light", "value": 0.8}},
                "bottom_specification": {"bottoms_recovery": {"component": "pseudo:light", "value": 0.19}}
             }}},
            {"id": 2, "kind": "feed", "tag": "F-100",
             "spec": {"type": "feed", "temperature_k": 440.0, "pressure_pa": 120000.0,
                      "molar_flow_mol_s": 100.0}},
            {"id": 3, "kind": "product", "tag": "P-100", "spec": {"type": "product"}},
            {"id": 4, "kind": "product", "tag": "P-101", "spec": {"type": "product"}}
        ],
        "streams": [
            {"id": 1, "name": "Inlet", "from": {"unit": 2, "port": 0}, "to": {"unit": 1, "port": 0}},
            {"id": 2, "name": "Overhead", "from": {"unit": 1, "port": 1}, "to": {"unit": 3, "port": 0}},
            {"id": 3, "name": "Bottoms", "from": {"unit": 1, "port": 2}, "to": {"unit": 4, "port": 0}}
        ],
        "feeds": [{"unit": 2, "mole_fractions": [0.28, 0.30, 0.42]}],
        "layout": [
            {"unit": 1, "x": 0.0, "y": 0.0},
            {"unit": 2, "x": -160.0, "y": 0.0},
            {"unit": 3, "x": 160.0, "y": -100.0},
            {"unit": 4, "x": 160.0, "y": 100.0}
        ],
        "display": {"unit_set": "process_metric"}, "results": null
    });
    let path = std::env::temp_dir().join(format!(
        "thermo-fractionator-components-{}.flowsheet.json",
        std::process::id()
    ));
    std::fs::write(&path, original.to_string()).unwrap();
    let app = FlowsheetApp::with_file(path.clone());
    let baseline = app.editor().to_project().unwrap();
    assert!(app.editor().fs.recycle_diagnostics().is_empty());
    let mut h = harness(app, egui::Theme::Dark);

    let review_removal = |h: &mut Harness<FlowsheetApp>| {
        h.get_by_label("Edit components").click();
        h.run();
        h.event(Event::Text("pseudo:light".into()));
        h.run();
        h.get_by_role_and_label(Role::Button, "Remove light")
            .click();
        h.run();
        h.get_by_label("Review changes").click();
        h.run();
    };
    for cancel in [true, false] {
        review_removal(&mut h);
        let review = h.get_by_role_and_label(Role::TabPanel, "Properties");
        review.get_by_label_contains(
            "PF-100 (Petroleum fractionator). Clear distillate purity (pseudo:light and value 0.8)",
        );
        review.get_by_label_contains(
            "Clear bottoms recovery (pseudo:light and value 0.19). Choose a new specification",
        );
        assert_eq!(h.state().editor().to_project().unwrap(), baseline);
        if cancel {
            key(&mut h, Key::Escape);
            assert_eq!(h.state().editor().to_project().unwrap(), baseline);
            assert_eq!(Project::load(&path).unwrap(), baseline);
        } else {
            review
                .get_by_label("Apply and discard listed values")
                .click();
            h.run();
        }
    }

    key_with_modifiers(&mut h, Key::S, Modifiers::COMMAND);
    let mut reopened = FlowsheetApp::with_file(path.clone());
    let ed = reopened.editor_mut();
    let after = ed.to_project().unwrap();
    let id = UnitId(1);
    assert_eq!(after.package.components, ["pseudo:middle", "pseudo:heavy"]);
    assert!(after.flowsheet.streams().eq(baseline.flowsheet.streams()));
    assert_eq!(after.layout, baseline.layout);
    assert!(
        !std::fs::read_to_string(&path)
            .unwrap()
            .contains("pseudo:light")
    );
    let UnitSpec::Columns(ColumnSpec::PetroleumFractionator(mut spec)) =
        after.flowsheet.unit(id).unwrap().spec.clone()
    else {
        panic!("expected petroleum fractionator specifications");
    };
    assert_eq!(
        spec.top,
        FractionatorTop::Column(TopSpecification::DistillatePurity(
            ComponentTarget::default()
        ))
    );
    assert_eq!(
        spec.bottom,
        FractionatorBottom::Reboiler(BottomSpecification::BottomsRecovery(
            ComponentTarget::default()
        ))
    );
    assert!(
        ed.solve_blocker().is_some(),
        "solve should wait for replacement targets"
    );

    spec.top = TopSpecification::RefluxRatio(Some(2.0)).into();
    spec.bottom = FractionatorBottom::Reboiler(BottomSpecification::DistillateFraction(Some(0.25)));
    ed.fs
        .try_set_spec(
            id,
            UnitSpec::Columns(ColumnSpec::PetroleumFractionator(spec)),
        )
        .unwrap();
    solve_now(&mut reopened);
    assert!(
        reopened.editor().results.is_some(),
        "{:?}",
        reopened.editor().failure
    );

    // Use the recovered column's middle-cut recovery as a feasible retained
    // target. Reopen the original roster with that target and remove the same
    // light cut again. The retained target must still reach a solved result.
    let results = reopened.editor().results.as_ref().unwrap();
    let middle_flow = |stream: StreamId| {
        let result = &results.streams[&stream];
        result.molar_flow_mol_s * result.state.as_ref().unwrap().mole_fractions[0]
    };
    let recovery = middle_flow(StreamId(2)) / middle_flow(StreamId(1));
    let record = original["units"][0]["spec"]["unit"]
        .as_object_mut()
        .unwrap();
    record.remove("bottom_specification");
    record.insert("distillate_fraction".into(), json!(0.25));
    record.insert(
        "top_specification".into(),
        json!({"distillate_recovery": {"component": "pseudo:middle", "value": recovery}}),
    );
    std::fs::write(&path, original.to_string()).unwrap();

    let mut h = harness(FlowsheetApp::with_file(path.clone()), egui::Theme::Dark);
    let retained = h.state().editor().fs.unit(id).unwrap().spec.clone();
    review_removal(&mut h);
    let review = h.get_by_role_and_label(Role::TabPanel, "Properties");
    assert!(
        review
            .query_by_label_contains("Clear distillate recovery")
            .is_none()
    );
    review
        .get_by_label("Apply and discard listed values")
        .click();
    h.run();
    key_with_modifiers(&mut h, Key::S, Modifiers::COMMAND);
    let mut reopened = FlowsheetApp::with_file(path.clone());
    assert_eq!(
        reopened.editor().package.as_ref().unwrap().components,
        ["pseudo:middle", "pseudo:heavy"]
    );
    assert_eq!(reopened.editor().fs.unit(id).unwrap().spec, retained);
    solve_now(&mut reopened);
    assert!(
        reopened.editor().results.is_some(),
        "{:?}",
        reopened.editor().failure
    );
    std::fs::remove_file(path).unwrap();
}

#[test]
fn edit_project_components_disables_unsupported_and_empty_selections() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_project::{PackageChoice, PackageSelection};

    let mut app = FlowsheetApp::default();
    app.editor_mut().new_project(PackageSelection::default_for(
        PackageChoice::EosCg2021,
        vec!["carbon-dioxide".into()],
        "",
    ));
    let baseline = app.editor().to_project().unwrap();
    let mut h = harness_at_size(app, egui::Theme::Dark, vec2(800.0, 500.0));
    h.get_by_label("Edit components").click();
    h.run();
    h.event(Event::Text("C3H8".into()));
    h.run();
    let choice = h.get_by_role_and_label(Role::Button, "propane");
    assert!(choice.accesskit_node().data().is_disabled());
    assert_eq!(
        choice.accesskit_node().data().description(),
        Some(
            "propane\nC₃H₈ · propane · Built-in\nEOS-CG-2021 has no qualified flowsheet data for this component."
        )
    );
    choice.click();
    h.run();
    assert!(
        h.get_by_label("Review changes")
            .accesskit_node()
            .data()
            .is_disabled()
    );
    h.get_by_role_and_label(Role::TextInput, "Filter components")
        .click();
    h.run();
    key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
    h.event(Event::Text("carbon-dioxide".into()));
    h.run();
    let remove = h.get_by_role_and_label(Role::Button, "Remove carbon dioxide");
    assert_eq!(
        remove.accesskit_node().data().description(),
        Some("Remove carbon dioxide\nCO₂ · Built-in")
    );
    remove.click();
    h.run();
    h.get_by_label("Mixture · 0 selected");
    assert!(
        h.get_by_label("Review changes")
            .accesskit_node()
            .data()
            .is_disabled()
    );
    h.get_by_role_and_label(Role::TabPanel, "Properties")
        .get_by_label("Cancel")
        .click();
    h.run();
    assert_eq!(h.state().editor().to_project().unwrap(), baseline);
}

/// A PR project with methane and two petroleum pseudo-components, one with
/// a measured molar mass and specified critical constants, feeding a product.
fn pseudo_component_app() -> (FlowsheetApp, UnitId) {
    use flowsheet_project::{
        PackageChoice, PackageSelection, PseudoComponentInput, SpecifiedConstants,
    };
    let light = PseudoComponentInput {
        id: "pseudo:cut-1".into(),
        normal_boiling_point_k: 450.0,
        specific_gravity: 0.78,
        molar_mass_kg_per_mol: None,
        specified_constants: None,
    };
    let heavy = PseudoComponentInput {
        id: "pseudo:cut-2".into(),
        normal_boiling_point_k: 500.0,
        specific_gravity: 0.80,
        molar_mass_kg_per_mol: Some(0.150),
        specified_constants: Some(SpecifiedConstants {
            critical_temperature_k: 690.0,
            critical_pressure_pa: 2.1e6,
            acentric_factor: 0.48,
            source: "UI test values, not a characterisation".into(),
        }),
    };
    let package = PackageSelection::with_pseudo_components(
        PackageChoice::PengRobinson,
        vec!["methane".into()],
        vec![light, heavy],
        vec![vec![0.0; 3]; 3],
        "explicit approximation: kij = 0 for methane and the pseudo-component pairs; UI test",
    );
    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(package);
    let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(0.0, 0.0));
    let product = ed.add_unit_at(UnitKind::Product, egui::pos2(200.0, 0.0));
    ed.fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(400.0),
            pressure_pa: Some(200_000.0),
            molar_flow_mol_s: Some(1.0),
        },
    );
    ed.feeds.insert(feed, vec![0.1, 0.45, 0.45]);
    ed.fs
        .connect(PortRef::new(feed, 0), PortRef::new(product, 0))
        .unwrap();
    ed.selection = None;
    (app, feed)
}

#[test]
fn model_change_reviews_and_cancels_from_the_keyboard() {
    use egui::accesskit::Role;
    use flowsheet_project::PackageChoice;

    let (mut app, _) = pseudo_component_app();
    solve_now(&mut app);
    let baseline = app.editor().to_project().unwrap();
    let mut h = harness_at_size(app, egui::Theme::Dark, vec2(800.0, 500.0));
    let model = |h: &Harness<FlowsheetApp>| h.state().editor().package.as_ref().unwrap().variant;
    h.get_by_role_and_label(Role::Tab, "Properties").focus();
    h.run();
    key(&mut h, Key::Enter);
    tab_to_dropdown(&mut h, "Property sections");
    key(&mut h, Key::Enter);
    key(&mut h, Key::Tab);
    key(&mut h, Key::Enter);
    for _ in 0..20 {
        if h.get_by_label("Change package").is_focused() {
            break;
        }
        key(&mut h, Key::Tab);
    }
    assert!(h.get_by_label("Change package").is_focused());
    key(&mut h, Key::Enter);
    assert!(dropdown_has_focus(&h, "Proposed package"));
    key(&mut h, Key::Enter);
    assert!(
        h.get_by_role_and_label(Role::ListBoxOption, "PR")
            .is_focused()
    );
    key(&mut h, Key::ArrowDown);
    assert!(h.get_by_label("SRK").is_focused());
    assert_eq!(model(&h), PackageChoice::PengRobinson);
    key(&mut h, Key::Enter);
    assert!(dropdown_has_focus(&h, "Proposed package"));
    key(&mut h, Key::Enter);
    assert!(h.get_by_label("SRK").is_focused());
    // The remaining packages after SRK can receive focus to explain their refusal.
    key(&mut h, Key::ArrowDown);
    assert!(h.get_by_label("GERG-2008").is_focused());
    key(&mut h, Key::Escape);
    assert!(dropdown_has_focus(&h, "Proposed package"));
    assert_eq!(h.state().editor().to_project().unwrap(), baseline);

    key(&mut h, Key::Tab);
    assert!(h.get_by_label("Review package change").is_focused());
    key(&mut h, Key::Enter);
    h.get_by_label("Current PR · Proposed SRK");
    h.get_by_label_contains("the current package will be marked stale");
    assert!(h.get_by_label("Apply package change").rect().bottom() <= 500.0);
    assert!(h.get_by_label("Back").is_focused());
    h.get_by_role_and_label(Role::Tab, "Flowsheet").click();
    h.run();
    h.get_by_role_and_label(Role::Tab, "Properties").click();
    h.run();
    h.get_by_label("Current PR · Proposed SRK");
    assert_eq!(h.state().editor().to_project().unwrap(), baseline);
    key(&mut h, Key::Escape);
    assert!(h.get_by_label("Change package").is_focused());
    assert_eq!(h.state().editor().to_project().unwrap(), baseline);

    key(&mut h, Key::Enter);
    key(&mut h, Key::Enter);
    key(&mut h, Key::ArrowDown);
    key(&mut h, Key::Enter);
    key(&mut h, Key::Tab);
    key(&mut h, Key::Enter);
    key(&mut h, Key::Tab);
    assert!(h.get_by_label("Cancel").is_focused());
    key(&mut h, Key::Tab);
    assert!(h.get_by_label("Apply package change").is_focused());
    key(&mut h, Key::Enter);
    assert_eq!(model(&h), PackageChoice::SoaveRedlichKwong);
    assert_eq!(h.state().editor().results, baseline.results);
    assert!(
        statuses(&mut h)
            .iter()
            .all(|(_, s)| *s == ItemStatus::Stale)
    );
}

#[test]
fn unavailable_model_reasons_are_available_before_pointer_hover() {
    use egui::accesskit::{Action, Role};
    use egui_kittest::kittest::NodeT;
    use flowsheet_project::PackageChoice;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Dark);
    let package = h.state().editor().package.clone().unwrap();
    h.get_by_label("Change package").click();
    h.run();
    assert!(dropdown_has_focus(&h, "Proposed package"));
    key(&mut h, Key::Enter);
    let text = |model: PackageChoice| {
        let descriptor = model.descriptor();
        descriptor.secondary_code().map_or_else(
            || descriptor.display_name.to_owned(),
            |code| format!("{} · {code}", descriptor.display_name),
        )
    };
    for model in PackageChoice::ALL {
        if let Some(reason) = package.model_change_refusal(model) {
            let label = text(model);
            let option = h.get_by_role_and_label(Role::ListBoxOption, &label);
            let node = option.accesskit_node();
            assert!(node.is_disabled());
            assert!(!node.data().supports_action(Action::Click));
            assert_eq!(node.description().as_deref(), Some(reason.as_str()));
        }
    }

    key(&mut h, Key::ArrowUp);
    let final_model = *PackageChoice::ALL.last().unwrap();
    assert!(h.get_by_label(&text(final_model)).is_focused());
    let reason = package.model_change_refusal(final_model).unwrap();
    h.get_by_role_and_label(Role::Label, &reason);
    key(&mut h, Key::Enter);
    assert!(h.get_by_label(&text(final_model)).is_focused());
    key(&mut h, Key::Escape);
    assert!(dropdown_has_focus(&h, "Proposed package"));
    assert_eq!(
        h.state().editor().package.as_ref().unwrap().variant,
        package.variant
    );
}

#[test]
fn model_draft_is_cleared_on_input_edit_and_identical_project_replacement() {
    use egui::accesskit::Role;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Dark);
    review_model(&mut h, "PR");
    h.get_by_label("Apply package change");
    h.get_by_role_and_label(Role::Tab, "Flowsheet").click();
    h.run();
    let valve = unit_of_kind(&h, UnitKind::Valve);
    h.state_mut().editor_mut().fs.set_spec(
        valve,
        UnitSpec::Valve {
            pressure: PressureSpec::OutletPressure(Some(2.0e6)),
        },
    );
    h.get_by_role_and_label(Role::Tab, "Properties").click();
    h.run();
    select_property_section(&mut h, "Property package");
    h.get_by_label("Change package");
    assert!(h.query_by_label("Apply package change").is_none());
    review_model(&mut h, "PR");
    let ed = h.state_mut().editor_mut();
    ed.load_project(ed.to_project().unwrap());
    h.run();
    h.get_by_label("Change package");
    assert!(h.query_by_label("Apply package change").is_none());
}

#[test]
fn properties_exposes_read_only_data_at_compact_and_wide_sizes() {
    use egui::accesskit::Role;
    use flowsheet_project::{PackageChoice, PackageSelection};

    for (theme, size, scale) in [
        (egui::Theme::Dark, vec2(800.0, 500.0), 1.25),
        (egui::Theme::Light, WINDOW, 1.0),
    ] {
        let mut app = FlowsheetApp::default();
        let mut package = PackageSelection::zero_interactions(
            PackageChoice::PengRobinson,
            vec!["methane".into(), "ethane".into()],
            "Source recorded for this test mixture",
        );
        package.kij = vec![vec![0.0, 0.02], vec![0.02, 0.0]];
        app.editor_mut().new_project(package.clone());
        let mut h = harness_at_scale(app, theme, size, scale);
        h.get_by_role_and_label(Role::Tab, "Properties").click();
        h.run();
        let panel = h.get_by_role_and_label(Role::TabPanel, "Properties");
        let components = panel.get_by_role_and_label(Role::Table, "Project components");
        for name in ["methane", "ethane"] {
            components.get_by_role_and_label(Role::RowHeader, name);
        }
        assert!(
            panel
                .query_by_label("Select a unit or stream to inspect it.")
                .is_none()
        );
        assert!(panel.query_by_label("Change package").is_none());
        select_property_section(&mut h, "Property package");
        h.get_by_label_contains("Interaction data · Source recorded");
        select_property_section(&mut h, "Reference data");
        assert!(h.query_by_label("0.02").is_none());
        let matrix = h.get_by_role_and_label(Role::DisclosureTriangle, "Binary interactions");
        matrix.focus();
        h.run();
        assert!(
            h.get_by_role_and_label(Role::DisclosureTriangle, "Binary interactions")
                .is_focused()
        );
        key(&mut h, Key::Enter);
        h.get_by_label("Source · Source recorded for this test mixture");
        assert_eq!(h.query_all_by_label("0.02").count(), 2);
        key(&mut h, Key::Space);
        key(&mut h, Key::Tab);
        assert!(
            h.get_by_role_and_label(
                Role::DisclosureTriangle,
                "PH bounds, model and data identity"
            )
            .is_focused()
        );
        key(&mut h, Key::Enter);
        h.get_by_label_contains("PH temperature search bounds");
        h.get_by_label_contains("Caloric reference ·");
        key(&mut h, Key::Enter);
        key(&mut h, Key::Tab);
        assert!(
            h.get_by_role_and_label(Role::DisclosureTriangle, "Pure-component database")
                .is_focused()
        );
        key(&mut h, Key::Enter);
        h.get_by_label_contains("CAS · 74-82-8");
        h.get_by_label_contains("Critical temperature");
        h.get_by_label_contains("Source · data/source-extracts/");
        assert_eq!(h.state().editor().package.as_ref(), Some(&package));
    }
}

#[test]
fn property_analysis_reveals_errors_per_field_and_after_a_run_attempt() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_project::PackageChoice::{Amine, PengRobinson};

    let fraction_error = "Enter a mole fraction from 0 to 100 mol%.";
    let temperature_error = "Temperature must be finite and above 0 K.";
    let pressure_error = "Absolute pressure must be finite and above 0 Pa(a).";
    for (variant, roster, command) in [
        (PengRobinson, &["methane", "propane"][..], "Run analysis"),
        (
            Amine,
            &["carbon-dioxide", "water", "monoethanolamine"][..],
            "Estimate CO₂ partial pressure",
        ),
    ] {
        let mut h = property_analysis_harness(variant, roster, egui::Theme::Light);
        assert!(h.query_by_label(fraction_error).is_none());
        assert!(h.query_by_label(temperature_error).is_none());
        assert!(h.query_by_label(pressure_error).is_none());

        let first = format!("{} mole fraction (mol%)", roster[0].replace('-', " "));
        let field = h.get_by_role_and_label(Role::SpinButton, &first);
        assert_eq!(
            field.accesskit_node().data().placeholder(),
            Some("Required")
        );
        field.focus();
        h.run();
        assert!(h.query_by_label(fraction_error).is_none());
        type_and_accept(&mut h, "120");
        assert_eq!(h.query_all_by_label(fraction_error).count(), 1);

        h.get_by_label(command).focus();
        h.run();
        key(&mut h, Key::Enter);
        assert_eq!(h.query_all_by_label(fraction_error).count(), roster.len());
        h.get_by_label(temperature_error);
        if variant == PengRobinson {
            h.get_by_label(pressure_error);
        }

        assert!(
            h.get_by_role_and_label(Role::SpinButton, &first)
                .is_focused()
        );
        key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
        type_and_accept(&mut h, "50");
        assert_eq!(
            h.query_all_by_label(fraction_error).count(),
            roster.len() - 1
        );
        h.get_by_role_and_label(Role::TextInput, "Temperature (°C)")
            .focus();
        h.run();
        h.event(Event::Text("80".into()));
        h.run();
        assert!(h.query_by_label(temperature_error).is_none());
    }
}

#[test]
fn snapshot_property_analysis_required_light() {
    snapshot_property_analysis_required(egui::Theme::Light, "property_analysis_required_light");
}

#[test]
fn snapshot_property_analysis_required_dark() {
    snapshot_property_analysis_required(egui::Theme::Dark, "property_analysis_required_dark");
}

fn snapshot_property_analysis_required(theme: egui::Theme, name: &str) {
    use flowsheet_project::PackageChoice::PengRobinson;

    let mut h = property_analysis_harness(PengRobinson, &["methane", "propane"], theme);
    h.event(Event::PointerGone);
    h.run();
    check_snapshot(&mut h, name);
}

fn property_analysis_harness(
    variant: flowsheet_project::PackageChoice,
    roster: &[&str],
    theme: egui::Theme,
) -> Harness<'static, FlowsheetApp> {
    use egui::accesskit::Role;

    let mut app = FlowsheetApp::default();
    app.editor_mut()
        .new_project(flowsheet_project::PackageSelection::default_for(
            variant,
            roster.iter().map(|id| (*id).into()).collect(),
            "Synthetic zero-kij fixture",
        ));
    let mut h = harness(app, theme);
    h.get_by_role_and_label(Role::Tab, "Properties").click();
    h.run();
    select_property_section(&mut h, "Property analysis");
    h.get_by_role_and_label(Role::TextInput, "Temperature (°C)");
    h
}

fn enter_analysis_text(h: &mut Harness<FlowsheetApp>, label: &str, value: &str) {
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, label)
        .focus();
    h.step();
    key_with_modifiers(h, Key::A, Modifiers::COMMAND);
    h.event(Event::Text(value.into()));
    h.run();
}

fn choose_reactive_analysis(h: &mut Harness<FlowsheetApp>) {
    dropdown_trigger(h, "Calculation type").focus();
    h.run();
    key(h, Key::Enter);
    h.get_by_role_and_label(
        egui::accesskit::Role::ListBoxOption,
        "Reactive equilibrium (experimental)",
    )
    .click_accesskit();
    h.run();
}

fn run_reactive_analysis(h: &mut Harness<FlowsheetApp>, completion: &str) {
    h.get_by_label("Run analysis").focus();
    h.run();
    key(h, Key::Enter);
    let started = std::time::Instant::now();
    loop {
        h.step();
        if let Some(error) = h.query_by_label_contains("Stopped at point") {
            panic!("{error:?}");
        }
        if h.query_by_label(completion).is_some()
            && h.query_by_label("Previous analysis results").is_none()
        {
            break;
        }
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "Reactive analysis did not complete"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn property_analysis_reactive_water_runs_a_temperature_sweep_and_ph() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_project::PackageChoice::PengRobinson;

    let mut h = property_analysis_harness(
        PengRobinson,
        &["carbon-dioxide", "water"],
        egui::Theme::Light,
    );
    choose_reactive_analysis(&mut h);
    assert!(
        h.query_by_role_and_label(Role::TextInput, "Absolute pressure (bar(a))")
            .is_none()
    );
    h.get_by_label_contains("Salt-free CO₂–water · Experimental model independent");
    for (name, value) in [("carbon dioxide", "62"), ("water", "38")] {
        h.get_by_role_and_label(Role::SpinButton, &format!("{name} mole fraction (mol%)"))
            .focus();
        h.run();
        type_and_accept(&mut h, value);
    }
    h.get_by_label("Temperature sweep").click_accesskit();
    h.run();
    enter_analysis_text(&mut h, "Start temperature (°C)", "20");
    enter_analysis_text(&mut h, "End temperature (°C)", "30");
    enter_analysis_text(&mut h, "Samples (2–41)", "3");
    run_reactive_analysis(&mut h, "Completed 3 of 3 requested points.");
    h.get_by_role_and_label(Role::Table, "Reactive phase split")
        .get_by_role_and_label(Role::ColumnHeader, "pH");
    dropdown_trigger(&h, "Speciation and verification at").focus();
    h.run();
    key(&mut h, Key::Enter);
    h.get_by_role_and_label(Role::ListBoxOption, "25.0000 °C")
        .click_accesskit();
    h.run();
    let speciation = h.get_by_role_and_label(Role::Table, "Liquid speciation");
    speciation.get_by_label("Bicarbonate (HCO₃⁻)");
    assert_eq!(
        speciation
            .get_by_role_and_label(Role::Cell, "—")
            .accesskit_node()
            .data()
            .description(),
        Some("Molality is undefined for the solvent")
    );
    speciation
        .get_by_role_and_label(Role::RowHeader, "Water (H₂O)")
        .focus();
    h.event(Event::PointerGone);
    h.run();
    check_snapshot(&mut h, "reactive_water_sweep_light");
    h.get_by_label("Verification").focus();
    h.run();
    key(&mut h, Key::Enter);
    h.get_by_label_contains("Charge residual · ");
    h.get_by_label("Run inputs and provenance")
        .click_accesskit();
    h.run();
    h.get_by_label_contains("Model · reactive-co2-water-thermal");
    h.get_by_label_contains("Data · aqueous-reactive-co2-water+aqueous-speciation");
    h.get_by_label("Pressure and enthalpy (PH)")
        .click_accesskit();
    h.run();
    assert!(h.query_by_label("Temperature sweep").is_none());
    // Two-phase interior from the PH fixture, with the same 0.62 CO₂ feed.
    enter_analysis_text(&mut h, "Molar enthalpy (kJ/kmol)", "-15866.940980576775");
    run_reactive_analysis(&mut h, "Completed 1 of 1 requested points.");
    h.get_by_role_and_label(Role::Table, "Reactive phase split")
        .get_by_role_and_label(Role::RowHeader, "25.000");
}

#[test]
fn property_analysis_reactive_mea_uses_solvent_inputs_without_editing_the_project() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_project::PackageChoice::Amine;

    let mut h = property_analysis_harness(
        Amine,
        &["carbon-dioxide", "water", "monoethanolamine"],
        egui::Theme::Dark,
    );
    let before = h.state().editor().to_project().unwrap();
    choose_reactive_analysis(&mut h);
    h.get_by_label("Solvent composition helper").focus();
    h.run();
    key(&mut h, Key::Enter);
    enter_analysis_text(&mut h, "Unloaded MEA (wt%)", "90");
    h.get_by_label_contains("Enter a value in range. Above 0");
    enter_analysis_text(&mut h, "Unloaded MEA (wt%)", "31");
    enter_analysis_text(&mut h, "CO₂ loading (mol CO₂/mol MEA)", "0.4");
    enter_analysis_text(&mut h, "Total molar flow (kmol/h)", "36");
    h.get_by_label("Apply solvent composition").focus();
    h.run();
    key(&mut h, Key::Enter);
    h.get_by_label_contains("Sum 100 mol%");
    let carbon = h.get_by_role_and_label(Role::SpinButton, "carbon dioxide mole fraction (mol%)");
    let carbon_node = carbon.accesskit_node();
    assert_eq!(carbon_node.data().value(), Some("4.47083"));
    assert!((carbon_node.data().numeric_value().unwrap() - 4.470_832_241_927_2).abs() < 1e-12);
    h.get_by_label("Solvent composition helper")
        .click_accesskit();
    h.run();
    enter_analysis_text(&mut h, "Absolute pressure (bar(a))", "1.023");
    enter_analysis_text(&mut h, "Temperature (°C)", "45.85");
    run_reactive_analysis(&mut h, "Completed 1 of 1 requested points.");
    h.get_by_label_contains("pH is unavailable");
    h.get_by_role_and_label(Role::Table, "Reactive phase split")
        .get_by_role_and_label(Role::ColumnHeader, "Liquid loading (mol CO₂/mol MEA)");
    let speciation = h.get_by_role_and_label(Role::Table, "Liquid speciation");
    speciation.get_by_role_and_label(Role::ColumnHeader, "Amount (kmol/h)");
    speciation.get_by_role_and_label(Role::Cell, "—");
    speciation
        .get_by_role_and_label(Role::RowHeader, "Bicarbonate (HCO₃⁻)")
        .focus();
    h.event(Event::PointerGone);
    h.run();
    check_snapshot(&mut h, "reactive_mea_result_dark");

    use property_packages::PackageDescriptor;
    use property_packages::reactive_analysis::{
        ReactiveAnalysis, ReactiveSpecification, SolventBasis,
    };
    let roster = &before.package.components;
    let model = PackageDescriptor::reactive_analysis(roster);
    let basis = SolventBasis::for_roster(Amine.descriptor(), roster, model).unwrap();
    let fractions = basis.mole_fractions(31.0, 0.4).unwrap();
    let tp = ReactiveAnalysis::new(roster)
        .unwrap()
        .evaluate(&fractions, 102_300.0, ReactiveSpecification::Tp(319.0))
        .unwrap();
    h.get_by_label("Pressure and enthalpy (PH)")
        .click_accesskit();
    h.run();
    enter_analysis_text(
        &mut h,
        "Molar enthalpy (kJ/kmol)",
        &tp.enthalpy_j_mol.to_string(),
    );
    enter_analysis_text(&mut h, "Lower bracket temperature (°C)", "36.85");
    enter_analysis_text(&mut h, "Upper bracket temperature (°C)", "56.85");
    run_reactive_analysis(&mut h, "Completed 1 of 1 requested points.");
    h.get_by_role_and_label(Role::Table, "Reactive phase split")
        .get_by_role_and_label(Role::RowHeader, "45.850");
    assert_eq!(h.state().editor().to_project().unwrap(), before);
}

#[test]
fn feed_solvent_helper_applies_composition_and_flow_together_in_every_theme() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use engineering_desktop_style::theme::ThemePreset;
    use flowsheet_core::{UnitKind, UnitSpec};
    use flowsheet_project::{PackageChoice, PackageSelection};

    for theme in ThemePreset::ALL {
        let storage = LayoutStorage(BTreeMap::from([(
            "desktop_theme_v1".into(),
            format!("{theme:?}"),
        )]));
        let mut app = FlowsheetApp::default().with_saved_workspace_layout(Some(&storage));
        app.editor_mut().new_project(PackageSelection::default_for(
            PackageChoice::Amine,
            vec![
                "carbon-dioxide".into(),
                "water".into(),
                "monoethanolamine".into(),
            ],
            "Test",
        ));
        let id = app
            .editor_mut()
            .add_unit_at(UnitKind::Feed, egui::pos2(100.0, 100.0));
        let before = app.editor().to_project().unwrap();
        let mut h = harness(app, theme.base());
        h.get_by_label("Solvent composition helper").focus();
        h.run();
        key(&mut h, Key::Enter);
        enter_analysis_text(&mut h, "Unloaded MEA (wt%)", "31");
        h.get_by_label_contains("29.9999–30.0001 wt%");
        enter_analysis_text(&mut h, "Unloaded MEA (wt%)", "30");
        enter_analysis_text(&mut h, "CO₂ loading (mol CO₂/mol MEA)", "0.5");
        h.get_by_label_contains("Enter a value in range. 0.3–0.4");
        enter_analysis_text(&mut h, "CO₂ loading (mol CO₂/mol MEA)", "0.35");
        enter_analysis_text(&mut h, "Total molar flow (kmol/h)", "-1");
        h.get_by_label_contains("Enter a value in range. Finite, above 0");
        enter_analysis_text(&mut h, "Total molar flow (kmol/h)", "36");
        h.get_by_label("Apply solvent composition").focus();
        h.run();
        key(&mut h, Key::Enter);
        let editor = h.state().editor();
        let UnitSpec::Feed {
            molar_flow_mol_s, ..
        } = editor.fs.unit(id).unwrap().spec
        else {
            panic!("Expected Feed");
        };
        assert_eq!(molar_flow_mol_s, Some(10.0));
        let fractions = &editor.feeds[&id];
        assert!((fractions[0] / fractions[2] - 0.35).abs() < 1e-12);
        let carbon = h.get_by_role_and_label(Role::SpinButton, "carbon dioxide");
        let carbon_node = carbon.accesskit_node();
        let shown = fractions[0] * 100.0;
        assert_eq!(carbon_node.data().value(), Some("3.7791"));
        assert!((carbon_node.data().numeric_value().unwrap() - shown).abs() < 1e-12);
        assert!(
            editor
                .undo_label()
                .ends_with("solvent composition and flow")
        );
        assert!(h.state_mut().editor_mut().undo());
        h.run();
        let after = h.state().editor().to_project().unwrap();
        assert_eq!(after.feeds, before.feeds);
        assert_eq!(after.flowsheet.unit(id), before.flowsheet.unit(id));
    }
}

#[test]
fn property_analysis_calculation_types_show_their_inputs_and_results() {
    use egui::accesskit::Role;
    use flowsheet_project::{PackageChoice, PackageSelection};
    use thermo_desktop::units::DisplayUnits;

    let selection = PackageSelection::zero_interactions(
        PackageChoice::PengRobinson,
        vec!["propane".into()],
        "Pure propane fixture",
    );
    let prepared = selection.prepare().unwrap();
    let state = prepared.package().tp(&[1.0], 300.0, 100_000.0).unwrap();
    let mut app = FlowsheetApp::default();
    app.editor_mut().new_project(selection);
    app.editor_mut().units = DisplayUnits::Si;
    let mut h = harness(app, egui::Theme::Light);
    h.get_by_role_and_label(Role::Tab, "Properties").click();
    h.run();
    select_property_section(&mut h, "Property analysis");

    let enter = |h: &mut Harness<FlowsheetApp>, label, value: &str| {
        h.get_by_role_and_label(Role::TextInput, label).focus();
        h.step();
        key_with_modifiers(h, Key::A, Modifiers::COMMAND);
        h.event(Event::Text(value.into()));
        h.step();
    };
    h.get_by_role_and_label(Role::SpinButton, "propane mole fraction (mol/mol)")
        .focus();
    h.run();
    type_and_accept(&mut h, "1");
    enter(&mut h, "Absolute pressure (Pa(a))", "100000");
    for (calculation, input, value, header) in [
        (
            "TP flash",
            Some("Temperature (K)"),
            "300".into(),
            "Vapor mole fraction (mol/mol)",
        ),
        (
            "PH flash",
            Some("Molar enthalpy (J/mol)"),
            state.enthalpy().to_string(),
            "Temperature (K)",
        ),
        (
            "PS flash",
            Some("Molar entropy (J/(mol K))"),
            state.entropy().to_string(),
            "Molar entropy (J/(mol K))",
        ),
        ("Bubble point", None, String::new(), "Liquid (mol/mol)"),
        ("Dew point", None, String::new(), "Vapor (mol/mol)"),
        (
            "Transport properties",
            Some("Temperature (K)"),
            "300".into(),
            "Thermal conductivity (W/(m K))",
        ),
    ] {
        dropdown_trigger(&h, "Calculation type").focus();
        h.run();
        key(&mut h, Key::Enter);
        h.get_by_role_and_label(Role::ListBoxOption, calculation)
            .click_accesskit();
        h.run();
        if let Some(input) = input {
            enter(&mut h, input, &value);
        } else {
            assert!(
                h.query_by_role_and_label(Role::TextInput, "Temperature (K)")
                    .is_none()
            );
        }
        h.get_by_label("Run analysis").click_accesskit();
        let started = std::time::Instant::now();
        loop {
            h.step();
            if let Some(table) = h.query_by_role_and_label(Role::Table, "Property analysis results")
            {
                table.get_by_role_and_label(Role::ColumnHeader, header);
                if matches!(calculation, "Bubble point" | "Dew point") {
                    table.get_by_role_and_label(Role::RowHeader, "propane (C₃H₈)");
                }
                break;
            }
            if let Some(error) = h.query_by_label_contains("Stopped at point") {
                panic!("{calculation}: {error:?}");
            }
            assert!(
                started.elapsed() < std::time::Duration::from_secs(10),
                "{calculation} did not return results"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}

#[test]
fn property_analysis_copies_a_current_stream_in_either_basis() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use engineering_desktop_style::theme::ThemePreset;

    for preset in ThemePreset::ALL {
        let storage = LayoutStorage(BTreeMap::from([(
            "desktop_theme_v1".into(),
            format!("{preset:?}"),
        )]));
        let mut app =
            FlowsheetApp::with_demonstration().with_saved_workspace_layout(Some(&storage));
        solve_now(&mut app);
        let baseline = app.editor().to_project().unwrap();
        let mut h = harness(app, preset.base());
        h.get_by_role_and_label(Role::Tab, "Properties").click();
        h.run();
        select_property_section(&mut h, "Property analysis");

        for (basis, field, sum) in [
            (
                "Mole",
                "carbon dioxide mole fraction (mol%)",
                "Sum 100 mol%",
            ),
            ("Mass", "carbon dioxide mass fraction (wt%)", "Sum 100 wt%"),
        ] {
            dropdown_trigger(&h, "Composition basis").click_accesskit();
            h.run();
            h.get_by_role_and_label(Role::ListBoxOption, basis)
                .click_accesskit();
            h.run();
            h.get_by_role_and_label(Role::SpinButton, field);
            dropdown_trigger(&h, "Copy from stream").focus();
            h.run();
            key(&mut h, Key::Enter);
            h.get_by_role_and_label(Role::ListBoxOption, "A")
                .click_accesskit();
            h.run();
            h.get_by_label(sum);
            for (label, expected) in [
                ("Absolute pressure (bar(a))", 50.0),
                ("Temperature (°C)", 56.85),
            ] {
                let field = h.get_by_role_and_label(Role::TextInput, label);
                let actual = field
                    .accesskit_node()
                    .data()
                    .value()
                    .unwrap()
                    .parse::<f64>()
                    .unwrap();
                assert!((actual - expected).abs() < 1e-8, "{label}: {actual}");
            }
        }
        assert_eq!(h.state().editor().to_project().unwrap(), baseline);
        let ed = h.state_mut().editor_mut();
        let feed = ed
            .fs
            .material_streams()
            .find(|stream| stream.name == "A")
            .unwrap()
            .from
            .unit;
        ed.fs.set_spec(
            feed,
            UnitSpec::Feed {
                temperature_k: Some(331.0),
                pressure_pa: Some(5e6),
                molar_flow_mol_s: Some(100.0),
            },
        );
        h.run();
        dropdown_trigger(&h, "Copy from stream").focus();
        h.run();
        key(&mut h, Key::Enter);
        assert!(
            h.query_by_role_and_label(Role::ListBoxOption, "A")
                .is_none()
        );
        h.get_by_role_and_label(Role::ListBoxOption, "B");
        key(&mut h, Key::Escape);
        h.state_mut().editor_mut().results = None;
        h.run();
        assert!(
            h.get_by_role_and_label(Role::Button, "Copy from stream")
                .accesskit_node()
                .is_disabled()
        );
    }
}

#[test]
fn property_analysis_keyboard_workflow_preserves_the_project_and_converts_results() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_project::{PackageChoice, PackageSelection};
    use thermo_desktop::units::DisplayUnits;

    let mut app = FlowsheetApp::default();
    app.editor_mut()
        .new_project(PackageSelection::zero_interactions(
            PackageChoice::PengRobinson,
            vec!["methane".into(), "propane".into()],
            "Synthetic zero-kij fixture",
        ));
    let baseline = app.editor().to_project().unwrap();
    let mut h = harness(app, egui::Theme::Light);
    h.get_by_role_and_label(Role::Tab, "Properties").click();
    h.run();
    select_property_section(&mut h, "Property analysis");
    let assert_role = |h: &Harness<FlowsheetApp>, label, role| {
        assert_eq!(
            h.get_by_role_and_label(Role::TextInput, label)
                .accesskit_node()
                .data()
                .description(),
            Some(role)
        );
    };
    assert_role(&h, "Absolute pressure (bar(a))", "Required");
    h.get_by_label("Run analysis").focus();
    h.run();
    key(&mut h, Key::Enter);
    assert!(
        h.get_by_role_and_label(Role::SpinButton, "methane mole fraction (mol%)")
            .is_focused()
    );

    let fill = |h: &mut Harness<FlowsheetApp>, label, value: &str| {
        h.get_by_role_and_label(Role::TextInput, label).focus();
        h.step();
        key_with_modifiers(h, Key::A, Modifiers::COMMAND);
        h.event(Event::Text(value.into()));
        h.step();
    };
    let fill_fraction = |h: &mut Harness<FlowsheetApp>, label, value: &str| {
        h.get_by_role_and_label(Role::SpinButton, label).focus();
        h.run();
        key_with_modifiers(h, Key::A, Modifiers::COMMAND);
        type_and_accept(h, value);
    };
    h.get_by_label("Temperature sweep").focus();
    h.run();
    key(&mut h, Key::Space);
    assert_role(&h, "Samples (2–41)", "Default");
    for (label, value) in [
        ("Absolute pressure (bar(a))", "30"),
        ("Start temperature (°C)", "-23.15"),
        ("End temperature (°C)", "-3.15"),
        ("Samples (2–41)", "3"),
    ] {
        fill(&mut h, label, value);
    }
    h.run();
    assert_role(&h, "Absolute pressure (bar(a))", "Specified");
    assert_role(&h, "Samples (2–41)", "Specified");
    let methane = "methane mole fraction (mol%)";
    fill_fraction(&mut h, methane, "40 mol%");
    fill_fraction(&mut h, "propane mole fraction (mol%)", "0.4 mol/mol");
    fill_fraction(&mut h, methane, "120 mol%");
    h.get_by_label("Enter a mole fraction from 0 to 100 mol%.");
    h.get_by_label("Run analysis").focus();
    h.run();
    key(&mut h, Key::Enter);
    assert!(
        h.get_by_role_and_label(Role::SpinButton, methane)
            .is_focused()
    );
    key(&mut h, Key::Escape);
    assert!(
        h.get_by_role_and_label(Role::SpinButton, methane)
            .is_focused()
    );
    assert!(
        h.query_by_label("Enter a mole fraction from 0 to 100 mol%.")
            .is_none()
    );
    h.get_by_label("! Sum 80 mol%");
    h.get_by_label("Normalize composition to 100 mol%").focus();
    h.run();
    key(&mut h, Key::Enter);
    h.get_by_label("Sum 100 mol%");
    h.get_by_label("Undo composition edit").focus();
    h.run();
    key(&mut h, Key::Enter);
    assert_eq!(h.state().editor().to_project().unwrap(), baseline);
    h.get_by_label("! Sum 80 mol%");
    h.get_by_label("Normalize composition to 100 mol%").focus();
    h.run();
    key(&mut h, Key::Enter);
    h.get_by_label("Sum 100 mol%");

    h.get_by_label("Run analysis").focus();
    h.step();
    key(&mut h, Key::Enter);
    let started = std::time::Instant::now();
    while h
        .query_by_label("Completed 3 of 3 requested points.")
        .is_none()
    {
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(h.state().editor().to_project().unwrap(), baseline);
    assert!(!h.state().editor().is_solving());
    assert!(h.state().editor().failure.is_none());
    h.get_by_label_contains("Molar enthalpy · -11913.6 to -9401.31 kJ/kmol vs");
    h.get_by_role_and_label(Role::DisclosureTriangle, "Run inputs and provenance")
        .focus();
    h.step();
    key(&mut h, Key::Enter);
    h.get_by_label_contains("Caloric reference ·");
    h.get_by_label("methane (CH₄) · 50.0000");
    key(&mut h, Key::Enter);
    let table = h.get_by_role_and_label(Role::Table, "Property analysis results");
    table.get_by_role_and_label(Role::ColumnHeader, "Molar enthalpy (kJ/kmol)");
    table.get_by_role_and_label(Role::ColumnHeader, "Vapor mole fraction (mol%)");
    table.get_by_role_and_label(Role::Cell, "38.997 mol%");
    let first = table.get_by_role_and_label(Role::RowHeader, "Temperature -23.150 °C");
    first.focus();
    h.step();
    let first = h.get_by_role_and_label(Role::RowHeader, "Temperature -23.150 °C");
    assert!(first.is_focused());
    assert!(
        first
            .accesskit_node()
            .description()
            .unwrap()
            .contains("Molar enthalpy -11914 kJ/kmol")
    );
    key(&mut h, Key::Tab);
    assert!(
        h.get_by_role_and_label(Role::RowHeader, "Temperature -13.150 °C")
            .is_focused()
    );

    h.state_mut().editor_mut().units = DisplayUnits::Si;
    h.step();
    h.get_by_role_and_label(Role::ColumnHeader, "Molar enthalpy (J/mol)");
    h.get_by_role_and_label(Role::ColumnHeader, "Vapor mole fraction (mol/mol)");
    h.get_by_label("Sum 1 mol/mol");
    h.get_by_role_and_label(Role::Cell, "0.38997 mol/mol");
    h.get_by_role_and_label(Role::RowHeader, "Temperature 250.00 K");
    h.get_by_label("Analysis results");
    assert!(h.query_by_label("Previous analysis results").is_none());
    fill(&mut h, "Absolute pressure (Pa(a))", "4000000");
    h.get_by_label("Previous analysis results");
    h.get_by_label("Previous-run chart");
    h.get_by_label("Previous-run table");
    let previous = h.get_by_role_and_label(Role::RowHeader, "Temperature 250.00 K");
    previous.focus();
    h.step();
    let previous = h.get_by_role_and_label(Role::RowHeader, "Temperature 250.00 K");
    assert!(previous.is_focused());
    assert!(
        previous
            .accesskit_node()
            .description()
            .unwrap()
            .starts_with("Previous run.")
    );
    h.get_by_label_contains("TP flash · PR · 3.0000e6 Pa(a)");
    h.get_by_role_and_label(Role::Cell, "0.38997 mol/mol");
    assert!(!h.state().editor().is_solving());

    for (figures, temperature) in [("3", "Temperature 250 K"), ("8", "Temperature 250,00000 K")] {
        open_units_preferences(&mut h);
        choose_preference(&mut h, "Decimal separator", "Comma (,)");
        choose_preference(&mut h, "Result table significant figures", figures);
        h.get_by_label("Close").click();
        h.run();
        h.get_by_role_and_label(Role::RowHeader, temperature);
    }

    fill_fraction(&mut h, "methane mole fraction (mol/mol)", "0,6 mol/mol");
    fill_fraction(&mut h, "propane mole fraction (mol/mol)", "0,4");
    for roster in [
        vec!["propane", "methane"],
        vec!["propane", "ethane", "methane"],
        vec!["ethane", "methane"],
    ] {
        h.state_mut().editor_mut().package = Some(PackageSelection::zero_interactions(
            PackageChoice::PengRobinson,
            roster.iter().map(|id| (*id).into()).collect(),
            "Synthetic zero-kij fixture",
        ));
        h.run();
        let fraction = |id| {
            h.get_by_role_and_label(Role::SpinButton, &format!("{id} mole fraction (mol/mol)"))
                .accesskit_node()
                .data()
                .value()
                .map(str::to_owned)
        };
        assert_eq!(fraction("methane").as_deref(), Some("0,6"));
        if roster.contains(&"propane") {
            assert_eq!(fraction("propane").as_deref(), Some("0,4"));
        } else {
            h.get_by_label(
                "A removed component had a nonzero mole fraction. Review the composition sum.",
            );
        }
        if roster.contains(&"ethane") {
            assert_eq!(fraction("ethane").as_deref().unwrap_or_default(), "");
            h.get_by_label("New component. Enter a mole fraction for ethane.");
        }
        h.get_by_label("Previous analysis results");
        h.get_by_role_and_label(Role::RowHeader, "Temperature 250,00000 K");
    }

    h.state_mut().editor_mut().load_project(baseline.clone());
    h.step();
    assert!(
        h.query_by_role_and_label(Role::Table, "Previous property analysis results")
            .is_none()
    );
    assert_eq!(h.state().editor().to_project().unwrap(), baseline);
}

#[test]
fn stream_phase_plot_keyboard_workflow_in_both_themes_and_widths() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_project::{PackageChoice, PackageSelection};
    use thermo_desktop::units::DisplayUnits;

    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        for window in [vec2(920.0, 620.0), vec2(1440.0, 900.0)] {
            let mut app = FlowsheetApp::default();
            let ed = app.editor_mut();
            ed.new_project(PackageSelection::zero_interactions(
                PackageChoice::PengRobinson,
                vec!["propane".into()],
                "A13 pure propane",
            ));
            let streams = [0.0, 100.0].map(|y| {
                let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(-140.0, y));
                let product = ed.add_unit_at(UnitKind::Product, egui::pos2(140.0, y));
                ed.fs.set_spec(
                    feed,
                    UnitSpec::Feed {
                        temperature_k: Some(300.0),
                        pressure_pa: Some(2e6),
                        molar_flow_mol_s: Some(1.0),
                    },
                );
                ed.feeds.insert(feed, vec![1.0]);
                (
                    feed,
                    ed.connect(PortRef::new(feed, 0), PortRef::new(product, 0))
                        .unwrap(),
                )
            });
            let [(feed, stream), (_, other)] = streams;
            ed.selection = Some(Selection::Stream(stream));
            let mut h = harness_at_scale(app, theme, window, 1.0);

            h.get_by_role_and_label(Role::DisclosureTriangle, "Stream phase plot")
                .focus();
            h.run();
            key(&mut h, Key::Enter);
            h.get_by_label("Solve the flowsheet to get a current stream state.");
            h.get_by_label("Solve (F5)").focus();
            h.run();
            key(&mut h, Key::Enter);
            finish_solve(&mut h);
            h.get_by_label("Operating point · 26.8500 °C · Absolute pressure 20.0000 bar(a)");
            let project = h.state().editor().to_project().unwrap();

            let header = "Stream phase plot";
            let calculate = "Calculate phase plot";
            if theme == egui::Theme::Light || window.x > 1000.0 {
                h.get_by_role_and_label(Role::DisclosureTriangle, header)
                    .focus();
                h.run();
                key(&mut h, Key::Enter);
                h.run();
                assert!(h.query_by_role_and_label(Role::Button, calculate).is_none());
            }
            match (theme, window.x > 1000.0) {
                (egui::Theme::Light, true) => {
                    open_command_search(&mut h);
                    search_for(&mut h, calculate);
                    key(&mut h, Key::Enter);
                }
                (egui::Theme::Light, false) => {
                    h.get_by_label("Inspector").click();
                    h.run();
                    assert!(
                        h.query_by_role_and_label(Role::DisclosureTriangle, header)
                            .is_none()
                    );
                    open_menu_path(&mut h, &["Tools"]);
                    h.get_by_role_and_label(Role::MenuItem, calculate).focus();
                    h.run();
                    key(&mut h, Key::Enter);
                }
                (egui::Theme::Dark, true) => {
                    h.get_by_role_and_label(Role::Pane, "Flowsheet canvas")
                        .focus();
                    h.run();
                    key(&mut h, Key::Menu);
                    h.get_by_role_and_label(Role::Menu, "Stream context menu")
                        .get_by_role_and_label(Role::MenuItem, calculate)
                        .focus();
                    h.run();
                    key(&mut h, Key::Enter);
                }
                (egui::Theme::Dark, false) => {
                    h.get_by_role_and_label(Role::Button, calculate).focus();
                    h.run();
                    key(&mut h, Key::Enter);
                }
            }
            h.step();
            let disclosure = h.get_by_role_and_label(Role::DisclosureTriangle, header);
            assert!(disclosure.is_focused());
            assert_eq!(disclosure.accesskit_node().data().is_expanded(), Some(true));
            let started = std::time::Instant::now();
            while h
                .query_by_label_contains("Bubble · 31 verified samples")
                .is_none()
            {
                assert!(started.elapsed() < std::time::Duration::from_secs(8));
                h.step();
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            h.run_steps(12);
            let inspector = egui::panel::PanelState::load(
                &h.ctx,
                h.ctx.viewport_id().root_ui_id().with("properties"),
            )
            .unwrap();
            assert!(
                inspector.outer_rect.contains_rect(
                    h.get_by_role_and_label(Role::DisclosureTriangle, header)
                        .rect()
                )
            );
            assert!(!h.state().editor().is_solving());
            assert_eq!(h.state().editor().to_project().unwrap(), project);
            h.get_by_label("Circle · Bubble    Square · Dew    × · Operating point");
            h.get_by_role_and_label(Role::DisclosureTriangle, "Phase plot data")
                .focus();
            h.run();
            key(&mut h, Key::Enter);
            h.get_by_role_and_label(Role::Table, "Stream phase plot data");
            h.get_by_role_and_label(Role::ColumnHeader, "Absolute pressure (bar(a))");
            h.get_by_role_and_label(Role::RowHeader, "Bubble 1").focus();
            h.run();
            let row = h.get_by_role_and_label(Role::RowHeader, "Bubble 1");
            assert!(row.is_focused());
            assert!(
                row.accesskit_node()
                    .description()
                    .unwrap()
                    .contains("Temperature -73.150 °C.")
            );
            key(&mut h, Key::Tab);
            assert!(
                h.get_by_role_and_label(Role::RowHeader, "Bubble 2")
                    .is_focused()
            );

            h.state_mut().editor_mut().units = DisplayUnits::Si;
            h.run();
            h.get_by_role_and_label(Role::ColumnHeader, "Temperature (K)");
            h.get_by_role_and_label(Role::ColumnHeader, "Absolute pressure (Pa(a))");
            h.get_by_label("Operating point · 300.000 K · Absolute pressure 2.0000e6 Pa(a)");
            if theme == egui::Theme::Light && window.x > 1000.0 {
                open_units_preferences(&mut h);
                choose_preference(&mut h, "Decimal separator", "Comma (,)");
                choose_preference(&mut h, "Display unit", "bar(g)");
                let field = h
                    .get_by_role_and_label(Role::SpinButton, "Atmospheric pressure")
                    .rect()
                    .center();
                click_at(&mut h, field);
                key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
                h.event(Event::Text("98,5".into()));
                key(&mut h, Key::Enter);
                h.get_by_label("Close").click();
                h.run();
                h.get_by_label("Operating point · 300,000 K · Gauge pressure 19,0150 bar(g)");
                for label in ["Search ·", "Bubble · 31 verified samples ·"] {
                    let node = h.get_by_label_contains(label).accesskit_node();
                    assert!(node.value().unwrap().contains("Gauge pressure"), "{label}");
                }
                h.get_by_role_and_label(Role::ColumnHeader, "Gauge pressure (bar(g))");
                let sample = h.get_by_role_and_label(Role::RowHeader, "Bubble 1");
                assert!(
                    sample
                        .accesskit_node()
                        .description()
                        .unwrap()
                        .contains("Gauge pressure ")
                );

                for (figures, expected) in [
                    ("3", "Temperature 200 K."),
                    ("8", "Temperature 200,00000 K."),
                ] {
                    open_units_preferences(&mut h);
                    choose_preference(&mut h, "Decimal separator", "Comma (,)");
                    choose_preference(&mut h, "Display unit", "kPa(a)");
                    choose_preference(&mut h, "Result table significant figures", figures);
                    h.get_by_label("Close").click();
                    h.run();
                    h.get_by_role_and_label(Role::ColumnHeader, "Absolute pressure (kPa(a))");
                    let row = h.get_by_role_and_label(Role::RowHeader, "Bubble 1");
                    assert!(
                        row.accesskit_node()
                            .description()
                            .unwrap()
                            .starts_with(expected)
                    );
                    let search = h.get_by_label_contains("Search ·").accesskit_node();
                    assert!(search.value().unwrap().contains("Absolute pressure"));
                }
            }

            h.state_mut().editor_mut().selection = Some(Selection::Stream(other));
            h.run();
            h.get_by_role_and_label(Role::DisclosureTriangle, "Stream phase plot")
                .focus();
            h.run();
            key(&mut h, Key::Enter);
            h.get_by_role_and_label(Role::Button, "Calculate phase plot");
            assert!(h.query_by_label_contains("verified samples").is_none());
            h.state_mut().editor_mut().selection = Some(Selection::Stream(stream));
            h.run();
            h.get_by_label_contains("Bubble · 31 verified samples");
            let ed = h.state_mut().editor_mut();
            ed.fs.set_spec(
                feed,
                UnitSpec::Feed {
                    temperature_k: Some(305.0),
                    pressure_pa: Some(2e6),
                    molar_flow_mol_s: Some(1.0),
                },
            );
            h.run();
            h.get_by_label("Stream results are stale. Solve again to update this stream.");
            assert!(h.query_by_label_contains("verified samples").is_none());
            h.state_mut().editor_mut().fs.set_spec(
                feed,
                UnitSpec::Feed {
                    temperature_k: Some(300.0),
                    pressure_pa: Some(2e6),
                    molar_flow_mol_s: Some(1.0),
                },
            );
            h.run();
            h.get_by_label("Calculate phase plot");
            assert!(h.query_by_label_contains("verified samples").is_none());
        }
    }
}

#[test]
fn snapshot_project_properties_compact() {
    use egui::accesskit::Role;

    let mut h = harness_at_scale(
        FlowsheetApp::with_demonstration(),
        egui::Theme::Dark,
        vec2(800.0, 500.0),
        1.25,
    );
    h.get_by_role_and_label(Role::Tab, "Properties").click();
    h.event(Event::PointerGone);
    h.run();
    check_snapshot(&mut h, "properties_dark_scaled");
}

#[test]
fn snapshot_project_properties_default_light() {
    use egui::accesskit::Role;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Light);
    h.get_by_role_and_label(Role::Tab, "Properties").click();
    h.event(Event::PointerGone);
    h.run();
    check_snapshot(&mut h, "properties_light");
}

#[test]
fn component_table_shows_brine_metadata_in_project_order_in_every_theme() {
    use egui::accesskit::Role;
    use engineering_desktop_style::theme::ThemePreset;

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/kcl-brine-crystallizer.flowsheet.json");
    let project = flowsheet_project::Project::load(&path).unwrap();
    for theme in ThemePreset::ALL {
        let storage = LayoutStorage(BTreeMap::from([(
            "desktop_theme_v1".into(),
            format!("{theme:?}"),
        )]));
        let mut app = FlowsheetApp::default().with_saved_workspace_layout(Some(&storage));
        app.editor_mut().load_project(project.clone());
        app.editor_mut().select(Some(Selection::Unit(UnitId(1))));
        let mut h = harness(app, theme.base());
        h.get_by_role_and_label(Role::SpinButton, "potassium chloride");
        h.get_by_role_and_label(Role::Tab, "Properties").click();
        h.run();
        let table = h.get_by_role_and_label(Role::Table, "Project components");
        for heading in [
            "Name",
            "Formula",
            "ID",
            "Source",
            "Molar mass (g/mol)",
            "Role",
        ] {
            table.get_by_role_and_label(Role::ColumnHeader, heading);
        }
        let water = table.get_by_role_and_label(Role::RowHeader, "water").rect();
        let salt = table
            .get_by_role_and_label(Role::RowHeader, "potassium chloride")
            .rect();
        assert!(water.top() < salt.top(), "{theme:?}");
        for text in ["KCl", "potassium_chloride", "74.551", "Salt"] {
            let cell = table.get_by_label(text).rect();
            assert!((salt.top()..=salt.bottom()).contains(&cell.center().y));
        }
        table.get_by_label("H₂O");
        assert!(
            (water.top()..=water.bottom())
                .contains(&table.get_by_label("Solvent").rect().center().y)
        );
        if theme == ThemePreset::DarkClassic {
            h.event(Event::PointerGone);
            h.run();
            check_snapshot(&mut h, "components_brine_dark");
        }
        h.get_by_label("Edit components").focus();
        h.run();
        key(&mut h, Key::Enter);
        h.get_by_role_and_label(Role::TextInput, "Filter components");
    }
}

#[test]
fn reactive_mea_species_and_stream_results_survive_reload_in_every_theme() {
    use egui::accesskit::Role;
    use egui_kittest::SnapshotResults;
    use egui_kittest::kittest::NodeT;
    use engineering_desktop_style::theme::ThemePreset;
    use flowsheet_project::Project;

    let mut app = FlowsheetApp::with_file(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/reactive-mea-valve.flowsheet.json"),
    );
    solve_now(&mut app);
    let path = std::env::temp_dir().join(format!(
        "thermo-desktop-mea-speciation-{}.flowsheet.json",
        std::process::id()
    ));
    app.editor_mut().save_to(&path).unwrap();
    let project = Project::load(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    let mut snapshots = SnapshotResults::new();
    for theme in ThemePreset::ALL {
        let storage = LayoutStorage(BTreeMap::from([
            ("desktop_theme_v1".into(), format!("{theme:?}")),
            (
                "workspace_layout_v1".into(),
                "(palette: (visible: false, preferred_size: None), inspector: (visible: true, preferred_size: Some(540.0)), results: (visible: false, preferred_size: Some(444.0)))".into(),
            ),
        ]));
        let mut app = FlowsheetApp::default().with_saved_workspace_layout(Some(&storage));
        app.editor_mut().load_project(project.clone());
        let mut h = harness_at_size(app, theme.base(), vec2(1280.0, 900.0));
        let suffix = match theme {
            ThemePreset::LightClassic => Some("light"),
            ThemePreset::DarkClassic => Some("dark"),
            _ => None,
        };
        h.get_by_role_and_label(Role::Tab, "Properties").click();
        h.run();
        h.get_by_label("Apparent components");
        let apparent = h.get_by_role_and_label(Role::Table, "Project components");
        for id in [
            "carbon-dioxide",
            "nitrogen",
            "oxygen",
            "water",
            "monoethanolamine",
        ] {
            apparent.get_by_role_and_label(Role::Cell, id);
        }
        let true_species = h.get_by_role_and_label(Role::Table, "True liquid species");
        true_species.get_by_role_and_label(Role::ColumnHeader, "Charge");
        for (label, charge) in [
            ("Water (H₂O)", "0"),
            ("Monoethanolamine (MEA)", "0"),
            ("Dissolved CO₂", "0"),
            ("Protonated MEA (MEAH⁺)", "+1"),
            ("MEA carbamate (MEACOO⁻)", "-1"),
            ("Bicarbonate (HCO₃⁻)", "-1"),
        ] {
            let rect = true_species
                .get_by_role_and_label(Role::RowHeader, label)
                .rect();
            assert!(
                true_species
                    .query_all_by_label(charge)
                    .any(|cell| rect.y_range().contains(cell.rect().center().y))
            );
        }
        if let Some(suffix) = suffix {
            h.event(Event::PointerGone);
            h.run();
            check_snapshot(&mut h, &format!("mea_components_{suffix}"));
            snapshots.extend_harness(&mut h);
        }

        h.get_by_role_and_label(Role::Tab, "Flowsheet").click();
        h.run();
        h.get_by_label("Fit view").click();
        h.run();
        let stream = straight_stream_midpoint(&h, StreamId(2));
        click_at(&mut h, stream);
        assert_eq!(
            h.state().editor().selection,
            Some(Selection::Stream(StreamId(2)))
        );
        h.get_by_role_and_label(Role::DisclosureTriangle, "Liquid speciation");
        h.get_by_label("The reduced chemistry omits hydrogen ions.");
        h.get_by_label("CO₂ loading");
        h.get_by_label("Ionic strength");
        let table = h.get_by_role_and_label(Role::Table, "True liquid species results");
        table.get_by_role_and_label(Role::ColumnHeader, "Amount (kmol/h)");
        table.get_by_role_and_label(Role::ColumnHeader, "Molality (mol/kg liquid water)");
        table.get_by_role_and_label(Role::RowHeader, "MEA carbamate (MEACOO⁻)");
        if let Some(suffix) = suffix {
            h.event(Event::PointerGone);
            h.run();
            check_snapshot(&mut h, &format!("mea_stream_inspector_{suffix}"));
            snapshots.extend_harness(&mut h);
        }
        let diagnostics =
            h.get_by_role_and_label(Role::DisclosureTriangle, "Diagnostics and provenance");
        diagnostics.focus();
        h.run();
        key(&mut h, Key::Enter);
        h.run();
        h.get_by_label("Maximum mass-action residual");
        h.get_by_label("Charge residual");

        h.get_by_role_and_label(Role::Button, "Results").click();
        h.run();
        h.get_by_label("Stream table").click();
        h.run();
        let group = |h: &Harness<FlowsheetApp>| {
            h.get_by_role_and_label(Role::Button, "Liquid speciation")
                .accesskit_node()
                .data()
                .is_expanded()
        };
        assert_eq!(group(&h), Some(false));
        assert!(
            h.query_by_role_and_label(Role::RowHeader, "Ionic strength")
                .is_none()
        );
        h.get_by_role_and_label(Role::Button, "Liquid speciation")
            .focus();
        h.run();
        key(&mut h, Key::Enter);
        h.run();
        assert_eq!(group(&h), Some(true));
        let grid = h.get_by_role_and_label(Role::Grid, "Stream results");
        for label in [
            "pH",
            "CO₂ loading",
            "Ionic strength",
            "MEA carbamate (MEACOO⁻) amount",
            "MEA carbamate (MEACOO⁻) molality",
        ] {
            grid.get_by_role_and_label(Role::RowHeader, label);
        }
        grid.get_by_label_contains(
            "Stream S2 · Lean outlet, pH, Unavailable. The reduced chemistry omits hydrogen ions.",
        );
        if let Some(suffix) = suffix {
            h.event(Event::PointerGone);
            h.run();
            check_snapshot(&mut h, &format!("mea_stream_table_{suffix}"));
            snapshots.extend_harness(&mut h);
        }
        h.get_by_role_and_label(Role::Button, "Liquid speciation")
            .focus();
        h.run();
        key(&mut h, Key::Enter);
        h.run();
        assert_eq!(group(&h), Some(false));
        assert!(
            h.query_by_role_and_label(Role::RowHeader, "Ionic strength")
                .is_none()
        );
        let tsv = thermo_desktop::panels::stream_table_tsv(h.state_mut().editor_mut());
        assert!(tsv.contains("\nIonic strength\tmol/kg solvent\t"));
    }
    snapshots.unwrap();
}

#[test]
fn component_table_identifies_characterised_cuts() {
    use egui::accesskit::Role;

    let (app, _) = pseudo_component_app();
    let mut h = harness(app, egui::Theme::Light);
    h.get_by_role_and_label(Role::Tab, "Properties").click();
    h.run();
    let table = h.get_by_role_and_label(Role::Table, "Project components");
    assert!(table.query_by_label("Role").is_none());
    let cut = table.get_by_label("cut 2").rect();
    table.get_by_label("pseudo:cut-2");
    assert_eq!(
        table.query_all_by_label("Project pseudo-component").count(),
        2
    );
    let mass = table.get_by_label("150").rect();
    assert!((cut.top()..=cut.bottom()).contains(&mass.center().y));
}

#[test]
fn component_names_reach_analysis_stream_rows_and_messages() {
    use egui::accesskit::Role;
    use flowsheet_project::PackageChoice::PengRobinson;

    let mut h = property_analysis_harness(
        PengRobinson,
        &["carbon-dioxide", "water"],
        egui::Theme::Light,
    );
    h.get_by_label("carbon dioxide (CO₂)");
    h.get_by_role_and_label(Role::SpinButton, "carbon dioxide mole fraction (mol%)");
    let ed = h.state_mut().editor_mut();
    let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(0.0, 0.0));
    let product = ed.add_unit_at(UnitKind::Product, egui::pos2(150.0, 0.0));
    ed.fs
        .connect(PortRef::new(feed, 0), PortRef::new(product, 0))
        .unwrap();
    h.get_by_role_and_label(Role::Tab, "Flowsheet").click();
    h.run();
    h.get_by_label("Stream table").click();
    h.run();
    h.get_by_role_and_label(Role::RowHeader, "x carbon dioxide");
    let ed = h.state_mut().editor_mut();
    ed.failure = Some(thermo_desktop::editor::Failure {
        unit: None,
        field: None,
        module_target: None,
        unit_fingerprint: None,
        message: "unsupported: component carbon-dioxide.".into(),
        inputs: ed.fingerprints().combined(),
        completed_at_unix_s: None,
        recycle: None,
    });
    h.get_by_label_contains("Messages, ").click();
    h.run();
    h.get_by_label_contains("Solve failed: component carbon dioxide.");
}

#[test]
fn snapshot_project_properties_reference_data() {
    use egui::accesskit::Role;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Light);
    h.get_by_role_and_label(Role::Tab, "Properties").click();
    h.run();
    select_property_section(&mut h, "Reference data");
    for title in ["Binary interactions", "Pure-component database"] {
        h.get_by_role_and_label(Role::DisclosureTriangle, title)
            .click();
        h.run();
    }
    h.get_by_label_contains("CAS ·");
    h.event(Event::PointerGone);
    h.run();
    check_snapshot(&mut h, "properties_data_light");
}

#[test]
fn reference_data_identifies_terminal_property_families() {
    use egui::accesskit::Role;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Light);
    h.get_by_role_and_label(Role::Tab, "Properties").click();
    h.run();
    select_property_section(&mut h, "Reference data");
    h.get_by_role_and_label(Role::DisclosureTriangle, "Pure-component database")
        .click();
    h.run();
    for (component, source) in [
        ("ammonia", "ChemSep v8.3 via DWSIM"),
        ("1-dodecene", "PSRK Revision 4 appendix"),
    ] {
        dropdown_trigger(&h, "Canonical ID").click();
        h.run();
        h.get_by_role_and_label(Role::ListBoxOption, component)
            .click_accesskit();
        h.run();
        h.get_by_label_contains(source);
        h.get_by_label_contains("Terminal extract revision · 2026-12-07.1");
        h.get_by_label_contains("NASA7 · simulator range 200–1000 K");
        h.get_by_label_contains("Poling polynomial cp/R · source fit");
        h.get_by_label_contains("Yaws, Thermophysical Properties");
        h.get_by_label_contains("unavailable in this extract");
    }
}

#[test]
fn eos_cg_properties_distinguishes_roster_scope_and_missing_pure_data() {
    use egui::accesskit::Role;
    use flowsheet_project::{PackageChoice, PackageSelection};

    let mut app = FlowsheetApp::default();
    app.editor_mut().new_project(PackageSelection::default_for(
        PackageChoice::EosCg2021,
        vec!["methyldiethanolamine".into(), "carbon-dioxide".into()],
        "",
    ));
    let mut h = harness(app, egui::Theme::Light);
    h.get_by_role_and_label(Role::Tab, "Properties").click();
    h.run();
    select_property_section(&mut h, "Property package");
    let roster = h.get_by_label_contains("Accepted roster ·");
    use egui_kittest::kittest::NodeT;
    let roster_label = roster.accesskit_node().data().value().unwrap().to_owned();
    assert!(roster_label.contains("ammonia") && roster_label.contains("methyldiethanolamine"));
    h.get_by_label_contains("56.85–76.85 °C · 1–20 bar(a). Gas branch only.");
    h.get_by_label_contains("Independent references cover CO₂/normal H₂.");
    h.get_by_label_contains("Interaction data · Embedded EOS-CG-2021 pure-fluid and binary");
    select_property_section(&mut h, "Reference data");
    h.get_by_role_and_label(Role::DisclosureTriangle, "Binary interactions")
        .click();
    h.run();
    h.get_by_label_contains("A cubic kij matrix is unavailable.");
    h.get_by_role_and_label(Role::DisclosureTriangle, "Pure-component database")
        .click();
    h.run();
    h.get_by_label_contains("No constants or ideal-gas caloric record");
    assert!(
        PackageSelection::available_components_for(PackageChoice::PengRobinson)
            .unwrap()
            .contains(&"ammonia".to_owned())
    );
    dropdown_trigger(&h, "Canonical ID").click();
    h.run();
    h.get_by_role_and_label(Role::ListBoxOption, "ammonia")
        .click_accesskit();
    h.run();
    h.get_by_label_contains("7664-41-7");
    assert!(
        h.query_by_label_contains("No constants or ideal-gas caloric record")
            .is_none()
    );
    select_property_section(&mut h, "Property analysis");
    dropdown_trigger(&h, "Calculation type").click();
    h.run();
    for kind in ["TP flash", "PH flash", "PS flash"] {
        h.get_by_role_and_label(Role::ListBoxOption, kind);
    }
    for kind in ["Bubble point", "Dew point", "Transport properties"] {
        assert!(
            h.query_by_role_and_label(Role::ListBoxOption, kind)
                .is_none()
        );
    }
}

#[test]
fn package_assignment_reveals_its_stream_cutter_from_properties() {
    use egui::accesskit::Role;
    use flowsheet_core::units::SimpleLogicalSpec;
    use flowsheet_core::units::simple_logical::{CutterDestination, StreamCutterSpec};

    let mut app = FlowsheetApp::with_demonstration();
    let ed = app.editor_mut();
    let cutter = ed.add_unit_at(UnitKind::StreamCutter, egui::pos2(8000.0, 0.0));
    ed.fs.rename_unit(cutter, "CUT-ALT");
    ed.fs.set_spec(
        cutter,
        UnitSpec::SimpleLogical(SimpleLogicalSpec::StreamCutter(StreamCutterSpec {
            destination: Some(CutterDestination::Alternate),
        })),
    );
    ed.selection = None;
    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_role_and_label(Role::Button, "Inspector").click();
    h.run();
    h.get_by_role_and_label(Role::Tab, "Properties").click();
    h.run();
    select_property_section(&mut h, "Property package");
    let section = h.get_by_role_and_label(
        Role::DisclosureTriangle,
        "Stream cutter package assignments",
    );
    section.focus();
    h.run();
    key(&mut h, Key::Enter);
    key(&mut h, Key::Tab);
    assert!(h.get_by_label("CUT-ALT · Alternate (PR)").is_focused());
    key(&mut h, Key::Enter);
    h.get_by_role_and_label(Role::TextInput, "Tag");
    assert_eq!(h.state().editor().selection, Some(Selection::Unit(cutter)));
    let ed = h.state().editor();
    let center = to_screen(&h, ed.layout[&cutter]);
    assert!(
        ed.canvas_rect.contains(center),
        "{center:?} is outside {:?}; viewport {:?}",
        ed.canvas_rect,
        ed.viewport
    );
}

#[test]
fn shared_status_tracks_solve_currency_and_reopens_existing_diagnostics() {
    use egui::accesskit::Role;

    let mut h = harness_at_scale(
        FlowsheetApp::with_demonstration(),
        egui::Theme::Light,
        vec2(800.0, 500.0),
        1.25,
    );
    h.get_by_label("Unsolved");
    let valve = unit_of_kind(&h, UnitKind::Valve);
    let UnitSpec::Valve {
        pressure: PressureSpec::OutletPressure(Some(original_pressure)),
    } = h.state().editor().fs.unit(valve).unwrap().spec
    else {
        panic!("expected an outlet pressure");
    };
    h.get_by_role_and_label(Role::Button, "Results").click();
    h.run();
    h.get_by_role_and_label(Role::Tab, "Properties").click();
    h.run();
    h.get_by_label("Default package · PR-BM");
    h.get_by_label("Unsolved");
    h.get_by_label("Solve (F5)").focus();
    h.run();
    key(&mut h, Key::Enter);
    finish_solve(&mut h);
    let when = h
        .state()
        .editor()
        .results
        .as_ref()
        .unwrap()
        .solved_at_unix_s;
    assert!(when > 0);
    let stored_time = format!(
        "Last successful solve · {}",
        flowsheet_project::format_utc(when)
    );
    h.get_by_label("Solved · Current");
    h.get_by_label(&stored_time);
    let project = h.state().editor().to_project().unwrap();
    let set_pressure = |h: &mut Harness<FlowsheetApp>, pressure_pa| {
        h.state_mut().editor_mut().fs.set_spec(
            valve,
            UnitSpec::Valve {
                pressure: PressureSpec::OutletPressure(Some(pressure_pa)),
            },
        );
        h.run();
    };
    set_pressure(&mut h, 6e6);
    h.get_by_label("Stale results");
    h.get_by_label(&stored_time);
    h.get_by_label("Solve (F5)").click();
    h.step();
    finish_solve(&mut h);
    h.get(By::new().role(Role::Label).label_contains("Solve failed"));
    h.get_by_label_contains("Last attempt (this session)");
    h.get_by_label("Show 1 error in Messages").focus();
    h.run();
    key(&mut h, Key::Enter);
    assert!(h.get_by_label_contains("Messages, ").is_focused());
    let failure = h.get_by_label_contains("Solve failed:");
    failure.focus();
    h.run();
    key(&mut h, Key::Enter);
    assert_eq!(h.state().editor().selection, Some(Selection::Unit(valve)));
    h.get_by_role_and_label(Role::SpinButton, "Outlet pressure")
        .focus();
    h.run();
    key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
    h.event(Event::Text(format!("{original_pressure} Pa")));
    key(&mut h, Key::Enter);
    h.get_by_label("Solved · Current");
    h.get_by_label("Show 0 errors in Messages");
    h.get_by_label_contains("Earlier failed solve (this session)");
    h.get_by_role_and_label(
        Role::Status,
        "Inputs changed since the earlier failed solve. See Messages for details.",
    );
    h.get_by_label_contains("Earlier attempt · Solve failed:");
    h.get_by_role_and_label(Role::Button, "Copy")
        .click_accesskit();
    h.step();
    assert!(h.output().platform_output.commands.iter().any(|command| {
        matches!(command, egui::OutputCommand::CopyText(text)
            if text.contains("Error\tEarlier attempt\tSolve failed:"))
    }));
    h.state_mut().editor_mut().load_project(project);
    h.run();
    h.get_by_label("Solved · Current");
    h.get_by_label(&stored_time);
    assert!(
        h.query_by_label_contains("Last attempt (this session)")
            .is_none()
    );
}

/// #238: the project panel shows the stored pseudo-component inputs, keeps
/// them across a PR -> SRK switch, refuses packages that cannot use them,
/// and the project survives a save and reload.
#[test]
fn pseudo_components_survive_a_cubic_switch_and_reload_and_block_other_packages() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_project::PackageChoice;

    let (app, feed) = pseudo_component_app();
    let original = app.editor().package.clone().unwrap();
    let mut h = harness(app, egui::Theme::Dark);

    // Read-only view of the characterisation inputs and their sources.
    h.get_by_role_and_label(Role::Tab, "Properties").click();
    h.run();
    select_property_section(&mut h, "Reference data");
    h.get_by_role_and_label(Role::DisclosureTriangle, "Pseudo-components (2)")
        .click();
    h.run();
    h.get_by_label("pseudo:cut-1");
    h.get_by_label("pseudo:cut-2");
    h.get_by_label("Riazi–Daubert (1987) correlation");
    h.get_by_label("150.00 g/mol (measured)");
    h.get_by_label("Kesler–Lee (1976) correlations");
    h.get_by_label("UI test values, not a characterisation");

    // Packages without pseudo-components are disabled in the model list.
    select_property_section(&mut h, "Property package");
    h.get_by_label("Change package").click();
    h.run();
    dropdown_trigger(&h, "Proposed package").click();
    h.run();
    for label in ["GERG-2008", "Gas mixtures", "Methanol–water (NRTL)"] {
        assert!(
            h.get_by_label_contains(label)
                .accesskit_node()
                .is_disabled(),
            "{label}"
        );
    }
    for label in ["PR", "PR-BM", "SRK"] {
        assert!(
            !h.get_by_label(label).accesskit_node().is_disabled(),
            "{label}"
        );
    }
    h.get_by_label("SRK").click();
    h.run();
    h.get_by_label("Review package change").click();
    h.run();
    h.get_by_label_contains("Pseudo-component characterisation inputs will be kept");
    h.get_by_label("Apply package change").click();
    h.run();
    let switched = h.state().editor().package.clone().unwrap();
    assert_eq!(switched.variant, PackageChoice::SoaveRedlichKwong);
    assert_eq!(switched.components, original.components);
    assert_eq!(switched.pseudo_components, original.pseudo_components);
    assert_eq!(
        [
            switched.ph_minimum_temperature_k,
            switched.ph_maximum_temperature_k
        ],
        [
            original.ph_minimum_temperature_k,
            original.ph_maximum_temperature_k
        ]
    );
    assert!(switched.build().is_ok());
    feedback_text(&h, "2 pseudo-component(s) kept");
    select_property_section(&mut h, "Reference data");
    h.get_by_label("Pseudo-components (2)");

    // Clicking a disabled package changes nothing.
    select_property_section(&mut h, "Property package");
    h.get_by_label("Change package").click();
    h.run();
    dropdown_trigger(&h, "Proposed package").click();
    h.run();
    h.get_by_label("GERG-2008").click();
    h.run();
    assert_eq!(h.state().editor().package.as_ref(), Some(&switched));
    key(&mut h, Key::Escape);
    h.get_by_label("Cancel").click();
    h.run();

    // The editor refuses the switch with the reason and removes nothing.
    for other in [
        PackageChoice::Gerg2008,
        PackageChoice::EosCg2021,
        PackageChoice::NrtlIdealGas,
    ] {
        let reason = h
            .state_mut()
            .editor_mut()
            .change_package_model(other)
            .unwrap_err();
        assert!(reason.contains("pseudo-components"), "{reason}");
        let ed = h.state().editor();
        assert_eq!(ed.status.as_deref(), Some(reason.as_str()));
        assert_eq!(ed.package.as_ref(), Some(&switched));
    }

    // Solve with SRK, save, reload: package, feed and results are current.
    {
        let ed = h.state_mut().editor_mut();
        ed.start_solve(None);
        ed.wait_for_solve();
        assert!(ed.failure.is_none(), "{:?}", ed.failure);
    }
    h.run();
    let dir = std::env::temp_dir().join(format!("thermo-desktop-pseudo-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("pseudo.flowsheet.json");
    h.state_mut().editor_mut().save_to(&path).unwrap();
    let mut reopened = harness(FlowsheetApp::with_file(path.clone()), egui::Theme::Dark);
    std::fs::remove_dir_all(&dir).unwrap();
    {
        let ed = reopened.state().editor();
        assert!(!ed.is_modified());
        assert_eq!(ed.package.as_ref(), Some(&switched));
        assert_eq!(ed.feeds[&feed], vec![0.1, 0.45, 0.45]);
    }
    assert!(
        statuses(&mut reopened)
            .iter()
            .all(|(_, s)| *s == ItemStatus::Solved),
        "{:?}",
        statuses(&mut reopened)
    );
    reopened
        .get_by_role_and_label(Role::Tab, "Properties")
        .click();
    reopened.run();
    select_property_section(&mut reopened, "Reference data");
    reopened.get_by_role_and_label(Role::DisclosureTriangle, "Pseudo-components (2)");

    // Switching on to PR-BM keeps them as well.
    reopened
        .state_mut()
        .editor_mut()
        .change_package_model(PackageChoice::PengRobinsonBostonMathias)
        .unwrap();
    let ed = reopened.state().editor();
    let pr_bm = ed.package.as_ref().unwrap();
    assert_eq!(pr_bm.pseudo_components, original.pseudo_components);
    assert!(pr_bm.build().is_ok());
}

#[test]
fn scoped_mixture_across_boundary_in_reopened_table_and_analysis() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_project::{
        LibraryPackage, PackageChoice, PackageId, PackageSelection, Project, Subflowsheet,
    };

    let mut project = Project::new(PackageSelection::zero_interactions(
        PackageChoice::PengRobinson,
        vec!["methane".into(), "ethane".into()],
        "Test",
    ));
    let mut selection = project
        .package
        .with_model(PackageChoice::PengRobinsonBostonMathias, "Test");
    selection.components.reverse();
    project.package_library.insert(
        PackageId(2),
        LibraryPackage {
            name: None,
            selection,
        },
    );
    let fs = &mut project.flowsheet;
    let feed = fs.add_unit(UnitKind::Feed);
    let product = fs.add_unit(UnitKind::Product);
    fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(320.0),
            pressure_pa: Some(101325.0),
            molar_flow_mol_s: Some(1.0),
        },
    );
    let valve = fs.add_unit(UnitKind::Valve);
    fs.set_spec(
        valve,
        UnitSpec::Valve {
            pressure: PressureSpec::OutletPressure(Some(90000.0)),
        },
    );
    let stream = fs
        .connect(PortRef::new(feed, 0), PortRef::new(valve, 0))
        .unwrap();
    fs.connect(PortRef::new(valve, 1), PortRef::new(product, 0))
        .unwrap();
    project.feeds.insert(feed, vec![0.2, 0.8]);
    project.subflowsheets.push(Subflowsheet {
        units: vec![valve, product],
        minimized: false,
        tag: 1,
        name: None,
        parent: None,
        solve_as_block: None,
        package: Some(PackageId(2)),
    });
    let mut app = FlowsheetApp::default();
    app.editor_mut().load_project(project);
    solve_now(&mut app);
    let text = app.editor().to_project().unwrap().to_json().unwrap();
    app.editor_mut()
        .load_project(Project::from_json(&text).unwrap());
    let result = &app.editor().results.as_ref().unwrap().streams[&stream];
    assert_eq!(result.package_id, Some(PackageId(2)));
    assert!(result.upstream_package_id.is_some());
    app.editor_mut().select(Some(Selection::Stream(stream)));
    let mut h = harness(app, egui::Theme::Light);
    h.get_by_label("Stream table").click();
    h.run();
    h.get_by_role_and_label(Role::Splitter, "Results height")
        .focus();
    h.run();
    for _ in 0..6 {
        key(&mut h, Key::ArrowUp);
    }
    h.get_by_label("methane (CH₄) mole fraction (mol%)");
    h.get_by_role_and_label(
        Role::GridCell,
        "Stream S1, Mole fraction of methane, 20.000 mol%. Current result",
    );
    h.get_by_role_and_label(Role::Tab, "Properties").click();
    h.run();
    select_property_section(&mut h, "Property analysis");
    dropdown_trigger(&h, "Copy from stream").click_accesskit();
    h.run();
    h.get_by_role_and_label(Role::ListBoxOption, "S1")
        .click_accesskit();
    h.run();
    let methane = h.get_by_role_and_label(Role::SpinButton, "methane mole fraction (mol%)");
    assert_eq!(methane.accesskit_node().data().numeric_value(), Some(20.0));
}

#[test]
fn stream_table_copies_values_with_units_and_status() {
    let mut app = FlowsheetApp::with_demonstration();
    app.editor_mut().start_solve(None);
    app.editor_mut().wait_for_solve();
    let tsv = thermo_desktop::panels::stream_table_tsv(app.editor_mut());
    let lines: Vec<&str> = tsv.lines().collect();
    assert!(lines[0].starts_with("Quantity\tUnits\tA\tB\tmix"));
    assert!(lines[1].starts_with("From\t\t"));
    assert!(lines[2].starts_with("To\t\t"));
    assert!(lines[3].starts_with("Status\t\tSolved"));
    assert!(lines[4].starts_with("Temperature\t°C\t56.85"));
    assert!(tsv.contains("\nx methane\tmol%\t87.999"), "{tsv}");
    assert!(!tsv.contains("NaN"));
}

#[test]
fn stream_inspector_and_table_use_localized_molar_readings() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let mut app = FlowsheetApp::with_demonstration();
    solve_now(&mut app);
    let ed = app.editor_mut();
    let stream = ed
        .fs
        .material_streams()
        .find(|stream| stream.name == "A")
        .unwrap()
        .id;
    ed.select(Some(Selection::Stream(stream)));
    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_label("Stream table").click();
    h.run();
    h.get_by_role_and_label(Role::Splitter, "Results height")
        .focus();
    h.run();
    for _ in 0..6 {
        key(&mut h, Key::ArrowUp);
    }
    for (figures, number) in [("3", "88,0"), ("8", "88,000000")] {
        open_units_preferences(&mut h);
        choose_preference(&mut h, "Decimal separator", "Comma (,)");
        choose_preference(&mut h, "Result table significant figures", figures);
        h.get_by_label("Close").click();
        h.run();
        h.get_by_label("methane (CH₄) mole fraction (mol%)");
        h.get_by_role_and_label(
            Role::GridCell,
            &format!("Stream A, Mole fraction of methane, {number} mol%. Current result"),
        );
        assert!(
            h.query_all_by_label(number)
                .any(|cell| cell.accesskit_node().role() == Role::Label),
            "{number}"
        );
    }
    switch_to_si(&mut h);
    h.get_by_label("methane (CH₄) mole fraction (mol/mol)");
    assert!(h.query_all_by_label("0,88000000").count() > 0);
    let tsv = thermo_desktop::panels::stream_table_tsv(h.state_mut().editor_mut());
    assert!(tsv.contains("\nx methane\tmol/mol\t0,87999"), "{tsv}");

    let ed = h.state_mut().editor_mut();
    let feed = ed.fs.stream(stream).unwrap().from.unit;
    ed.feeds.get_mut(&feed).unwrap().reverse();
    h.run();
    h.get_by_role_and_label(
        Role::GridCell,
        "Stream A, Mole fraction of methane, 0,88000000 mol/mol. Stale result. Recalculation needed",
    );
    assert!(
        h.query_all_by_label("0,88000000")
            .any(|cell| { cell.accesskit_node().data().description() == Some("Stale") })
    );
}

#[test]
fn stream_table_exports_selectable_solids_and_carrier_mass_bases() {
    use egui::accesskit::Role;

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/stress-tests/calcium-looping-purge-standard.flowsheet.json");
    let mut app = FlowsheetApp::with_file(path);
    solve_now(&mut app);
    app.editor_mut().units = thermo_desktop::units::DisplayUnits::Si;
    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_label("Stream table").click();
    h.run();
    h.get_by_label("Rows").focus();
    key(&mut h, Key::Enter);
    for label in [
        "Dry-solids mass flow",
        "Retained-liquid mass flow",
        "Free-carrier mass flow",
    ] {
        h.get_by_role_and_label(Role::CheckBox, label).focus();
        key(&mut h, Key::Space);
    }
    key(&mut h, Key::Escape);
    h.get_by_role_and_label(Role::RowHeader, "Total mass flow");
    h.get_by_role_and_label(Role::RowHeader, "Free-carrier mass flow");
    let tsv = thermo_desktop::panels::stream_table_tsv(h.state_mut().editor_mut());
    let value = |quantity: &str, stream: &str, units: &str| {
        let mut lines = tsv.lines();
        let column = lines
            .next()
            .unwrap()
            .split('\t')
            .position(|name| name == stream)
            .unwrap();
        let row: Vec<_> = lines
            .find(|line| line.split('\t').next() == Some(quantity))
            .unwrap()
            .split('\t')
            .collect();
        assert_eq!(row[1], units);
        row[column].parse::<f64>().unwrap()
    };
    let cake = "S30 · Filter cake";
    let purge = "S26 · Purge slurry";
    let makeup = "S22 · Fresh CaO makeup";
    for stream in [cake, purge, makeup] {
        let total = value("Total mass flow", stream, "kg/s");
        let dry = value("Dry-solids mass flow", stream, "kg/s");
        let retained = value("Retained-liquid mass flow", stream, "kg/s");
        let carrier = value("Free-carrier mass flow", stream, "kg/s");
        assert!(dry > 0.0);
        assert!((dry + retained + carrier - total).abs() < 1e-12);
    }
    assert!(value("Retained-liquid mass flow", cake, "kg/s") > 0.0);
    assert!(value("Free-carrier mass flow", purge, "kg/s") > 0.0);
    assert_eq!(value("Free-carrier mass flow", makeup, "kg/s"), 0.0);
    assert_eq!(value("Free-carrier molar flow", makeup, "mol/s"), 0.0);
}

#[test]
fn stream_table_exposes_rows_headers_and_keyboard_navigation() {
    use egui::accesskit::{Action, Role};
    use egui_kittest::kittest::NodeT;

    let mut app = FlowsheetApp::with_demonstration();
    solve_now(&mut app);
    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_label("Stream table").click();
    h.run();

    let grid = h.get_by_role_and_label(Role::Grid, "Stream results");
    let rows = grid.children().collect::<Vec<_>>();
    assert_eq!(grid.accesskit_node().data().row_count(), Some(rows.len()));
    assert_eq!(grid.accesskit_node().data().column_count(), Some(9));
    assert!(
        rows.iter()
            .all(|row| row.accesskit_node().role() == Role::Row)
    );
    for label in ["Quantity", "Units"] {
        let header = rows[0].get_by_role_and_label(Role::ColumnHeader, label);
        assert_eq!(header.accesskit_node().data().label(), Some(label));
    }
    let temperature = rows[4].children().collect::<Vec<_>>();
    assert_eq!(temperature.len(), 9);
    let heading = rows[4].get_by_role_and_label(Role::RowHeader, "Temperature");
    let unit = rows[4].get_by_role_and_label(Role::GridCell, "°C");
    let a = "Stream A, Temperature, 56.850 °C. Current result";
    let b = "Stream B, Temperature, 76.850 °C. Current result";
    for (col, stream, reading) in [(2, "A", a), (3, "B", b)] {
        let header = rows[0].get_by_role_and_label(Role::ColumnHeader, stream);
        assert!(
            header
                .accesskit_node()
                .data()
                .supports_action(Action::Click)
        );
        let cell = rows[4].get_by_role_and_label(Role::GridCell, reading);
        let node = cell.accesskit_node();
        assert_eq!(node.locate(), temperature[col].accesskit_node().locate());
        assert_eq!(node.data().row_index(), Some(4));
        assert_eq!(node.data().column_index(), Some(col));
        assert_eq!(
            node.data().labelled_by(),
            [
                header.accesskit_node().locate().0,
                heading.accesskit_node().locate().0,
                unit.accesskit_node().locate().0,
            ]
        );
        assert!(node.data().supports_action(Action::Focus));
    }

    h.get_by_label("Copy").focus();
    h.run();
    key(&mut h, Key::Enter);
    feedback_text(&h, "Stream table copied");
    h.get_by_role_and_label(Role::ColumnHeader, "B").focus();
    h.run();
    key(&mut h, Key::Enter);
    let selection = h.state().editor().selection;
    assert!(
        matches!(selection, Some(Selection::Stream(id)) if h.state().editor().fs.stream(id).unwrap().name == "B")
    );

    // The existing header controls stay in the Tab order. The results share
    // one stop, with arrows moving to another stream or quantity.
    h.get_by_role_and_label(Role::ColumnHeader, "S7 · separator_liquid")
        .focus();
    h.run();
    key(&mut h, Key::Tab);
    assert!(h.get_by_label_contains("Stream A, From, ").is_focused());
    for _ in 0..3 {
        key(&mut h, Key::ArrowDown);
    }
    assert!(h.get_by_label(a).is_focused());
    key(&mut h, Key::ArrowLeft);
    assert!(h.get_by_label(a).is_focused());
    key(&mut h, Key::ArrowRight);
    assert!(h.get_by_label(b).is_focused());
    key(&mut h, Key::ArrowDown);
    let pressure = "Stream B, Pressure, 50.000 bar(a). Current result";
    assert!(h.get_by_label(pressure).is_focused());
    key_with_modifiers(&mut h, Key::Tab, Modifiers::SHIFT);
    assert!(
        h.get_by_role_and_label(Role::ColumnHeader, "S7 · separator_liquid")
            .is_focused()
    );
    key(&mut h, Key::Tab);
    assert!(h.get_by_label(pressure).is_focused());
    key(&mut h, Key::Tab);
    assert!(!h.get_by_label(pressure).is_focused());
    h.get_by_label(a).focus();
    h.run();
    assert!(h.get_by_label(a).is_focused());
    assert_eq!(h.state().editor().selection, selection);

    switch_to_si(&mut h);
    let temp = "Stream A, Temperature, 330.00 K. Current result";
    let pressure = "Stream A, Pressure, 5.0000e6 Pa(a). Current result";
    h.get_by_label(pressure).focus();
    h.run();
    let rendered_right = |name, number| {
        let cell = h.get_by_role_and_label(Role::GridCell, name).rect();
        h.output()
            .shapes
            .iter()
            .find_map(|shape| {
                let egui::Shape::Text(text) = &shape.shape else {
                    return None;
                };
                let ink = text.visual_bounding_rect();
                (text.galley.text() == number && cell.contains(ink.center())).then(|| ink.right())
            })
            .expect("visible stream reading")
    };
    assert!((rendered_right(temp, "▸330.00") - rendered_right(pressure, "▸5.0000e6")).abs() <= 2.0);
    h.get_by_role_and_label(Role::GridCell, "K");
    h.get_by_role_and_label(Role::GridCell, "Pa(a)");
}

#[test]
fn stream_table_marks_values_from_feed_specs_in_every_theme() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use engineering_desktop_style::theme::{ThemePreset, ValueRole};

    for preset in ThemePreset::ALL {
        let mut app = FlowsheetApp::with_demonstration();
        solve_now(&mut app);
        let storage = LayoutStorage(BTreeMap::from([(
            "desktop_theme_v1".into(),
            format!("{preset:?}"),
        )]));
        let mut h = harness(
            app.with_saved_workspace_layout(Some(&storage)),
            preset.base(),
        );
        h.get_by_label("Stream table").click();
        h.run();
        h.get_by_role_and_label(Role::ColumnHeader, "A").click();
        h.run();

        for (stream, role) in [("A", ValueRole::Specified), ("mix", ValueRole::Calculated)] {
            for quantity in [
                "Temperature",
                "Pressure",
                "Free-carrier molar flow",
                "Mole fraction of methane",
                "Total mass flow",
            ] {
                let name = format!("Stream {stream}, {quantity}, ");
                let cell = h.get_by_label_contains(&name);
                let node = cell.accesskit_node();
                assert_eq!(
                    node.data().description(),
                    (role == ValueRole::Specified && quantity != "Total mass flow")
                        .then_some("Specified"),
                    "{preset:?}, {stream}, {quantity}"
                );
                assert!(node.data().value().is_none_or(|value| !value.contains('▸')));
            }
            let name = format!("Stream {stream}, Temperature, ");
            let cell = h.get_by_label_contains(&name);
            let rect = cell.rect();
            let mut visuals = preset.base().default_visuals();
            let ink = preset.style(&mut visuals).value_colors(role).ink;
            let background = if stream == "A" {
                visuals.selection.bg_fill
            } else {
                visuals.panel_fill
            };
            assert!(
                engineering_desktop_style::theme::contrast_ratio(ink, background) >= 4.5,
                "{preset:?}, {stream}, {role:?}"
            );
            assert!(
                h.output().shapes.iter().any(|shape| {
                    let egui::Shape::Text(text) = &shape.shape else {
                        return false;
                    };
                    rect.contains(text.visual_bounding_rect().center())
                        && text.galley.text().starts_with('▸') == (role == ValueRole::Specified)
                        && text
                            .galley
                            .job
                            .sections
                            .iter()
                            .any(|section| section.format.color == ink)
                }),
                "{preset:?}, {stream}, {role:?}"
            );
        }

        let ed = h.state_mut().editor_mut();
        let feed = ed
            .fs
            .material_streams()
            .find(|stream| stream.name == "A")
            .unwrap()
            .from
            .unit;
        let UnitSpec::Feed {
            pressure_pa,
            molar_flow_mol_s,
            ..
        } = ed.fs.unit(feed).unwrap().spec
        else {
            panic!("expected feed");
        };
        ed.fs.set_spec(
            feed,
            UnitSpec::Feed {
                temperature_k: Some(331.0),
                pressure_pa,
                molar_flow_mol_s,
            },
        );
        h.run();
        let stale = h.get_by_label_contains("Stream A, Temperature, 56.850 °C. Stale result");
        assert_eq!(stale.accesskit_node().data().description(), None);
    }
}

#[test]
fn stream_table_announces_missing_stale_and_failed_results() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Dark);
    h.get_by_label("Stream table").click();
    h.run();
    h.get_by_role_and_label(
        Role::GridCell,
        "Stream A, Temperature, No value (°C). No result",
    );
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    let valve = unit_of_kind(&h, UnitKind::Valve);
    h.state_mut().editor_mut().fs.set_spec(
        valve,
        UnitSpec::Valve {
            pressure: PressureSpec::OutletPressure(Some(6.0e6)),
        },
    );
    h.run();
    let name = |h: &Harness<FlowsheetApp>, stream| {
        h.get_by_label_contains(&format!("Stream {stream}, Temperature, "))
            .accesskit_node()
            .label()
            .unwrap()
    };
    assert!(name(&h, "S5 · expand").ends_with("°C. Stale result. Recalculation needed"));
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    assert_eq!(
        h.state().editor().failure.as_ref().unwrap().unit,
        Some(valve)
    );
    let reason = h.state().editor().failure.as_ref().unwrap().message.clone();
    assert_eq!(
        name(&h, "S5 · expand"),
        format!("Stream S5 · expand, Temperature, No value (°C). Failed. {reason}")
    );
    h.get_by_label_contains("Latest flowsheet solve failed. See Messages.");
    assert!(name(&h, "A").ends_with("°C. Current result"));
    let downstream = name(&h, "S6 · separator_vapor");
    assert!(!downstream.contains("No value"), "{downstream}");
    assert!(downstream.contains("Stale result. Recalculation needed"));

    h.state_mut()
        .editor_mut()
        .select(Some(Selection::Stream(StreamId(5))));
    h.run();
    h.get_by_role_and_label(Role::Label, "✖ Failed");
    h.get_by_label(&reason);
    assert!(h.query_by_label("Not solved — no values.").is_none());
    assert!(
        h.query_by_role_and_label(Role::Label, "Molar flow")
            .is_none()
    );
    h.get_by_role_and_label(Role::Button, "Copy").click();
    h.step();
    let tsv = h
        .output()
        .platform_output
        .commands
        .iter()
        .find_map(|command| match command {
            egui::OutputCommand::CopyText(text) => Some(text.as_str()),
            _ => None,
        })
        .unwrap();
    let export = |row: &str, stream: &str| {
        let column = tsv
            .lines()
            .next()
            .unwrap()
            .split('\t')
            .position(|name| name == stream)
            .unwrap();
        tsv.lines()
            .find(|line| line.split('\t').next() == Some(row))
            .unwrap()
            .split('\t')
            .nth(column)
            .unwrap()
    };
    assert_eq!(export("Status", "S5 · expand"), "Failed");
    assert_eq!(export("Diagnostic", "S5 · expand"), reason);
    for row in [
        "Temperature",
        "Pressure",
        "Free-carrier molar flow",
        "Total mass flow",
        "Vapor mole fraction",
        "Molar enthalpy",
        "Molar entropy",
        "x methane",
    ] {
        assert_eq!(export(row, "S5 · expand"), "", "{row}");
    }
    assert_eq!(export("Status", "A"), "Solved");
    assert!(!export("Temperature", "A").is_empty());
    assert_eq!(
        export("Status", "S6 · separator_vapor"),
        "Stale (recalculate)"
    );
    assert!(!export("Temperature", "S6 · separator_vapor").is_empty());
}

#[test]
fn result_tools_keep_copy_in_place_and_remember_stream_rows() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let csv_labels = [
        "Export stream table as CSV",
        "Export stream table as CSV (comma)",
        "Export stream table as CSV (semicolon)",
    ];
    let mut h = harness(FlowsheetApp::with_demonstration(), egui::Theme::Light);
    let copy_x = h.get_by_label("Copy").rect().right();
    assert!(h.query_by_label("Export CSV").is_none());
    assert!(h.query_by_label("Rows").is_none());
    h.get_by_label("Copy").click();
    h.run();
    feedback_text(&h, "Messages copied");

    h.get_by_label("Stream table").click();
    h.run();
    assert_eq!(h.get_by_label("Copy").rect().right(), copy_x);
    h.get_by_label("Export CSV").focus();
    h.run();
    key(&mut h, Key::Enter);
    for label in csv_labels {
        h.get_by_label(label);
    }
    key(&mut h, Key::Escape);

    open_menu_path(&mut h, &["View", "Export stream table"]);
    for label in csv_labels {
        h.get_by_role_and_label(Role::MenuItem, label);
    }
    key(&mut h, Key::Escape);
    key(&mut h, Key::Escape);

    open_command_search(&mut h);
    search_for(&mut h, "stream csv");
    for label in csv_labels {
        h.get_by_role_and_label(Role::ListItem, label);
    }
    key(&mut h, Key::Escape);

    h.get_by_label("Rows").focus();
    h.run();
    key(&mut h, Key::Enter);
    h.get_by_role_and_label(Role::CheckBox, "From").focus();
    h.run();
    key(&mut h, Key::Space);
    h.get_by_label("Move Temperature up").focus();
    h.run();
    key(&mut h, Key::Enter);
    assert!(h.get_by_label("Move Temperature up").is_focused());
    key(&mut h, Key::Enter);
    assert!(h.get_by_label("Move Temperature up").is_focused());
    key(&mut h, Key::Enter);
    let temperature = h.get_by_role_and_label(Role::CheckBox, "Temperature");
    assert!(temperature.is_focused());
    assert!(!temperature.accesskit_node().is_disabled());
    key(&mut h, Key::Escape);
    assert!(h.get_by_label("Rows").is_focused());
    assert!(h.query_by_role_and_label(Role::RowHeader, "From").is_none());
    let check_order = |h: &mut Harness<FlowsheetApp>| {
        let tsv = thermo_desktop::panels::stream_table_tsv(h.state_mut().editor_mut());
        assert!(tsv.lines().nth(1).unwrap().starts_with("Temperature\t"));
        assert!(tsv.lines().nth(2).unwrap().starts_with("To\t"));
        assert!(tsv.lines().nth(3).unwrap().starts_with("Status\t"));
    };
    check_order(&mut h);
    let mut storage = LayoutStorage::default();
    eframe::App::save(h.state_mut(), &mut storage);
    let mut h = harness(
        FlowsheetApp::with_demonstration().with_saved_workspace_layout(Some(&storage)),
        egui::Theme::Light,
    );
    check_order(&mut h);
}

#[test]
fn reordered_stream_row_scrolls_into_view_in_all_theme_presets() {
    use egui::accesskit::Role;

    for theme in [
        "LightClassic",
        "DarkClassic",
        "Blueprint",
        "DraftingPaper",
        "HighContrast",
    ] {
        let storage = LayoutStorage(BTreeMap::from([("desktop_theme_v1".into(), theme.into())]));
        let app = FlowsheetApp::with_demonstration().with_saved_workspace_layout(Some(&storage));
        let mut h = harness_at_scale(app, egui::Theme::Light, vec2(800.0, 500.0), 2.0);
        h.get_by_label("Stream table").click();
        h.run();
        h.get_by_label("Rows").focus();
        h.run();
        key(&mut h, Key::Enter);
        h.get_by_label("Move From down").focus();
        h.run();
        for _ in 0..7 {
            key(&mut h, Key::Enter);
            assert!(h.get_by_label("Move From down").is_focused(), "{theme}");
        }
        h.run_steps(12);
        h.get_by_role_and_label(Role::CheckBox, "From").click();
        h.run();
        key(&mut h, Key::Escape);
        assert!(h.get_by_label("Rows").is_focused(), "{theme}");
        assert!(
            h.query_by_role_and_label(Role::RowHeader, "From").is_none(),
            "{theme}"
        );
    }
}

#[test]
fn copy_stream_table_always_includes_validity_when_status_row_is_hidden() {
    use egui::accesskit::Role;

    let mut app = FlowsheetApp::with_demonstration();
    solve_now(&mut app);
    let ed = app.editor_mut();
    let valve = ed
        .fs
        .units()
        .find(|unit| unit.kind == UnitKind::Valve)
        .unwrap()
        .id;
    ed.fs.set_spec(
        valve,
        UnitSpec::Valve {
            pressure: PressureSpec::OutletPressure(Some(2.0e6)),
        },
    );
    let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(0.0, -180.0));
    let product = ed.add_unit_at(UnitKind::Product, egui::pos2(160.0, -180.0));
    let fresh = ed
        .connect(PortRef::new(feed, 0), PortRef::new(product, 0))
        .unwrap();
    ed.fs.rename_stream(fresh, "Unsolved");
    let mut h = harness(app, egui::Theme::Light);
    h.get_by_label("Stream table").click();
    h.run();
    h.get_by_label("Rows").focus();
    h.run();
    key(&mut h, Key::Enter);
    h.get_by_role_and_label(Role::CheckBox, "Status").focus();
    h.run();
    key(&mut h, Key::Space);
    key(&mut h, Key::Escape);
    assert!(
        h.query_by_role_and_label(Role::RowHeader, "Status")
            .is_none()
    );
    h.get_by_role_and_label(Role::Button, "Copy").click();
    h.step();
    let tsv = h
        .output()
        .platform_output
        .commands
        .iter()
        .find_map(|command| match command {
            egui::OutputCommand::CopyText(text) => Some(text.as_str()),
            _ => None,
        })
        .unwrap();
    let rows = tsv
        .lines()
        .map(|line| line.split('\t').collect::<Vec<_>>())
        .collect::<Vec<_>>();
    let names = &rows[0];
    let statuses = &rows[1];
    assert_eq!(names.len(), statuses.len());
    assert_eq!(&statuses[..2], ["Status", ""]);
    assert_eq!(
        [rows[2][0], rows[3][0], rows[4][0], rows[5][0]],
        ["From", "To", "Temperature", "Pressure"]
    );
    let column = |stream: &str| names.iter().position(|name| *name == stream).unwrap();
    assert_eq!(statuses[column("A")], "Solved");
    assert_eq!(statuses[column("S5 · expand")], "Stale (recalculate)");
    let unsolved = column(&format!("{fresh} · Unsolved"));
    assert_eq!(statuses[unsolved], "Unavailable");
    assert!(rows[4][column("A")].parse::<f64>().is_ok());
    assert!(rows[4][column("S5 · expand")].parse::<f64>().is_ok());
    assert!(rows[4][unsolved].is_empty());
}

#[test]
fn result_tables_keep_small_nonzero_readings_visible_across_units() {
    use egui::accesskit::Role;
    use flowsheet_core::EnergySourceDuty;
    use thermo_desktop::units::DisplayUnits;

    let mut app = FlowsheetApp::with_demonstration();
    let ed = app.editor_mut();
    let cooler = ed
        .fs
        .units()
        .find(|unit| unit.kind == UnitKind::Cooler)
        .unwrap()
        .id;
    let sink = ed.add_unit_at(UnitKind::EnergySink, Pos2::ZERO);
    let from = PortRef::new(cooler, 2);
    let to = PortRef::new(sink, 0);
    let cooler_output = ed.connect(from, to).unwrap();
    let endpoints = [from, to].map(|port| {
        format!(
            "{} · {}",
            ed.fs.unit(port.unit).unwrap().name,
            ed.fs.port_spec(port).unwrap().name
        )
    });
    for duty_w in [12_345_000.0, 1_200.0, -1_200.0, 0.0] {
        let source = ed.add_unit_at(UnitKind::EnergySource, Pos2::ZERO);
        let sink = ed.add_unit_at(UnitKind::EnergySink, Pos2::ZERO);
        assert!(ed.fs.set_spec(
            source,
            UnitSpec::EnergySource {
                duty: EnergySourceDuty::Specified(Some(duty_w)),
            }
        ));
        ed.connect(PortRef::new(source, 0), PortRef::new(sink, 0))
            .unwrap();
    }
    solve_now(&mut app);
    let ed = app.editor_mut();
    let results = ed.results.as_mut().unwrap();
    assert!(results.energy_streams[&cooler_output].duty_w > 0.0);
    for (stream, flow) in ed.fs.material_streams().zip([12_345.0, 1.2, 0.0]) {
        results
            .streams
            .get_mut(&stream.id)
            .unwrap()
            .molar_flow_mol_s = flow / 3.6;
    }
    let mut h = harness(app, egui::Theme::Light);
    open_units_preferences(&mut h);
    choose_preference(&mut h, "Decimal separator", "Comma (,)");
    choose_preference(&mut h, "Result table significant figures", "3");
    h.get_by_label("Close").click();
    h.run();

    h.get_by_label("Stream table").click();
    h.run();
    h.get_by_role_and_label(
        Role::GridCell,
        "Stream A, Free-carrier molar flow, 12300 kmol/h. Current result",
    );
    h.get_by_role_and_label(
        Role::GridCell,
        "Stream B, Free-carrier molar flow, 1,20e0 kmol/h. Current result",
    );
    h.get_by_role_and_label(
        Role::GridCell,
        "Stream mix, Free-carrier molar flow, 0 kmol/h. Current result",
    );
    h.get_by_label("Copy").click();
    h.step();
    assert!(h.output().platform_output.commands.iter().any(|command| {
        matches!(command, egui::OutputCommand::CopyText(text)
            if text.contains("Free-carrier molar flow\tkmol/h\t12345\t1,2\t0\t") && text.contains("Status\t\tSolved"))
    }));
    h.run();

    h.get_by_label("Energy streams").click();
    h.run();
    let table = h.get_by_role_and_label(Role::Table, "Energy stream results");
    for value in ["12300", "1,20e0", "-1,20e0", "0"] {
        table.get_by_label(value);
    }
    for endpoint in &endpoints {
        table.get_by_label(endpoint);
    }
    h.get_by_label("Copy").click();
    h.step();
    assert!(h.output().platform_output.commands.iter().any(|command| {
        matches!(command, egui::OutputCommand::CopyText(text)
            if text.starts_with("Stream\tFrom\tTo\tUtility service\tUtility profile\tDuty (kW, + along stream)\tStatus")
                && text.contains("\t12345\tSolved") && text.contains("\t1,2\tSolved")
                && text.contains("\t-1,2\tSolved") && text.contains("\t0\tSolved")
                && text.contains(&endpoints.join("\t")))
    }));

    h.state_mut().editor_mut().units = DisplayUnits::Si;
    h.run();
    let table = h.get_by_role_and_label(Role::Table, "Energy stream results");
    table.get_by_role_and_label(Role::ColumnHeader, "Duty (W, + along stream)");
    for value in ["1,23e7", "1000", "-1000", "0"] {
        table.get_by_label(value);
    }
    h.get_by_label("Copy").click();
    h.step();
    assert!(h.output().platform_output.commands.iter().any(|command| {
        matches!(command, egui::OutputCommand::CopyText(text)
            if text.starts_with("Stream\tFrom\tTo\tUtility service\tUtility profile\tDuty (W, + along stream)\tStatus")
                && text.contains("\t1200\tSolved") && text.contains("\t-1200\tSolved"))
    }));
    h.get_by_label("Stream table").click();
    h.run();
    h.get_by_role_and_label(
        Role::GridCell,
        "Stream B, Free-carrier molar flow, 3,33e-1 mol/s. Current result",
    );
}

#[test]
fn copied_messages_keep_recycle_currency_and_filter_visible_rows() {
    let mut app = FlowsheetApp::default();
    app.editor_mut()
        .load_project(flowsheet_project::recycle_demonstration(
            flowsheet_project::CubicVariantChoice::PengRobinsonBostonMathias,
        ));
    solve_now(&mut app);
    let ed = app.editor_mut();
    let feed = ed
        .fs
        .units()
        .find(|unit| unit.kind == UnitKind::Feed)
        .unwrap();
    let id = feed.id;
    let origin = format!("{}: Test warning", feed.name);
    ed.results
        .as_mut()
        .unwrap()
        .units
        .get_mut(&id)
        .unwrap()
        .warnings
        .push("Test warning".into());
    let mut h = harness(app, egui::Theme::Dark);
    let copy = |h: &mut Harness<FlowsheetApp>| {
        h.get_by_label("Copy").click();
        h.step();
        h.output()
            .platform_output
            .commands
            .iter()
            .find_map(|command| match command {
                egui::OutputCommand::CopyText(text) => Some(text.clone()),
                _ => None,
            })
            .unwrap()
    };
    h.get_by_label_contains("Recycle converged");
    let current = copy(&mut h);
    assert!(current.contains("Information\tCurrent\tRecycle converged"));
    assert!(current.contains("Material balance prediction verified before Wegstein updates."));
    assert!(current.contains(&format!("Warning\tCurrent\t{origin}")));
    assert!(h.query_by_label("Automatic solver recovery").is_none());
    h.state_mut()
        .editor_mut()
        .results
        .as_mut()
        .unwrap()
        .recycle
        .as_mut()
        .unwrap()
        .separator_recovery = true;
    h.run();
    let detail = "The standard flash calculation supplied one.";
    assert!(h.query_by_label_contains(detail).is_none());
    assert!(copy(&mut h).contains(detail));
    h.get_by_label("Automatic solver recovery").click();
    h.run();
    h.get_by_label_contains(detail);
    let ed = h.state_mut().editor_mut();
    let mut spec = ed.fs.unit(id).unwrap().spec.clone();
    if let UnitSpec::Feed {
        molar_flow_mol_s, ..
    } = &mut spec
    {
        *molar_flow_mol_s = molar_flow_mol_s.map(|value| value * 1.2);
    }
    ed.fs.set_spec(id, spec);
    h.run();
    h.get_by_label_contains("Stale (recalculate) · Recycle result");
    let stale = copy(&mut h);
    assert!(stale.contains("Information\tStale (recalculate)\tRecycle result"));
    assert!(!stale.contains("Automatic solver recovery"));
    assert!(h.query_by_label("Automatic solver recovery").is_none());
    assert!(stale.contains(&format!("Warning\tStale (recalculate)\t{origin}")));
    h.get_by_label("Warnings").click();
    h.run();
    assert!(h.query_by_label_contains("Recycle result").is_none());
    let filtered = copy(&mut h);
    assert!(!filtered.contains("Recycle result"));
    assert!(!filtered.contains(&origin));
}

#[test]
fn severity_counts_open_matching_messages_and_filters_can_be_combined() {
    use egui::accesskit::Role;
    use thermo_desktop::editor::Failure;

    let mut app = FlowsheetApp::with_demonstration();
    solve_now(&mut app);
    let ed = app.editor_mut();
    let results = ed.results.as_mut().unwrap();
    for result in results.units.values_mut() {
        result.warnings.clear();
    }
    results
        .units
        .values_mut()
        .next()
        .unwrap()
        .warnings
        .push("Count this warning".into());
    let disconnected = ed.add_unit_at(UnitKind::Product, Pos2::ZERO);
    ed.failure = Some(Failure {
        unit: None,
        field: None,
        module_target: None,
        unit_fingerprint: None,
        message: "Count this error".into(),
        inputs: ed.fingerprints().combined(),
        recycle: None,
        completed_at_unix_s: None,
    });
    let missing = format!("{}: port", ed.fs.unit(disconnected).unwrap().name);
    let mut h = harness(app, egui::Theme::Dark);
    let tab = "Messages, 1 error, 1 warning, 1 missing input";
    h.get_by_role_and_label(Role::Tab, tab);
    h.get_by_label("Stream table").click();
    h.run();
    let groups = [
        ("Show 1 error in Messages", "Count this error"),
        ("Show 1 warning in Messages", "Count this warning"),
        ("Show 1 missing input in Messages", &missing),
    ];
    for (severity, shown) in groups {
        h.get_by_label(severity).focus();
        h.run();
        key(&mut h, Key::Enter);
        assert!(h.get_by_role_and_label(Role::Tab, tab).is_focused());
        h.get_by_label_contains(shown);
        for (_, hidden) in groups.into_iter().filter(|(_, other)| *other != shown) {
            assert!(h.query_by_label_contains(hidden).is_none());
        }
    }
    h.get_by_role_and_label(Role::CheckBox, "Errors").focus();
    h.run();
    key(&mut h, Key::Space);
    h.get_by_label_contains("Count this error");
    h.get_by_label_contains(&missing);
    h.get_by_role_and_label(Role::CheckBox, "Warnings")
        .click_accesskit();
    h.run();
    h.get_by_label_contains("Count this warning");
    h.get_by_role_and_label(Role::CheckBox, "Missing inputs")
        .click_accesskit();
    h.run();
    assert!(h.query_by_label_contains(&missing).is_none());
}

#[test]
fn result_tools_remain_usable_at_150_percent_in_comfortable_density() {
    use egui::accesskit::{Role, Toggled};
    use egui_kittest::kittest::NodeT;

    let mut h = harness(semantic_states_app(), egui::Theme::Light);
    open_preferences(&mut h);
    choose_preference(&mut h, "Density", "Comfortable");
    choose_preference(&mut h, "Interface scale", "150 %");
    key(&mut h, Key::Escape);
    h.set_size(vec2(800.0, 500.0) / 1.5).run();
    assert_eq!(h.ctx.zoom_factor(), 1.5);
    assert_eq!(h.ctx.global_style().spacing.interact_size.y, 28.0);

    let visible = |h: &Harness<FlowsheetApp>, label| {
        let rect = h.get_by_label(label).rect();
        assert!(
            h.ctx.content_rect().contains_rect(rect),
            "{label} is clipped"
        );
        let canvas = h.state().editor().canvas_rect;
        assert!(
            rect.top() >= canvas.bottom(),
            "{label} at {rect:?} overlaps canvas {canvas:?}"
        );
    };
    for label in [
        "Stream table",
        "Energy streams",
        "Errors",
        "Warnings",
        "Copy",
    ] {
        visible(&h, label);
    }
    h.get_by_role_and_label(Role::CheckBox, "Errors").click();
    h.run();
    assert_eq!(
        h.get_by_role_and_label(Role::CheckBox, "Errors")
            .accesskit_node()
            .data()
            .toggled(),
        Some(Toggled::False)
    );
    let stream_tab = h.get_by_label("Stream table").rect().center();
    click_at(&mut h, stream_tab);
    h.run();
    for label in ["Copy", "Export CSV", "Rows"] {
        visible(&h, label);
    }
    h.get_by_role_and_label(Role::Grid, "Stream results");
    h.get_by_label("Export CSV").click();
    h.run();
    let csv_ids = "Use component IDs in CSV";
    h.get_by_role_and_label(Role::CheckBox, csv_ids).focus();
    h.run();
    key(&mut h, Key::Space);
    assert_eq!(
        h.get_by_role_and_label(Role::CheckBox, csv_ids)
            .accesskit_node()
            .data()
            .toggled(),
        Some(Toggled::True)
    );
    h.get_by_label("Export stream table as CSV (comma)");
    h.get_by_label("Export stream table as CSV (semicolon)");
    key(&mut h, Key::Escape);
    h.get_by_label("Rows").click();
    h.run();
    h.get_by_role_and_label(Role::CheckBox, "Temperature");
}

#[test]
fn stream_table_reveals_selection_while_keeping_quantity_and_units_in_place() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let mut h = harness_at_size(
        FlowsheetApp::with_demonstration(),
        egui::Theme::Dark,
        vec2(800.0, 620.0),
    );
    h.get_by_label("Stream table").click();
    h.run();
    let header_rect = |h: &Harness<FlowsheetApp>, label| {
        h.get_by_role_and_label(Role::ColumnHeader, label).rect()
    };
    let quantity = header_rect(&h, "Quantity");
    let units = header_rect(&h, "Units");
    let last = "S7 · separator_liquid";
    let initial_x = header_rect(&h, last).left();
    let selection = h
        .state()
        .editor()
        .fs
        .material_streams()
        .find(|stream| stream.name == "separator_liquid")
        .unwrap()
        .id;
    h.state_mut().editor_mut().selection = Some(Selection::Stream(selection));
    h.run_steps(25);
    assert!(header_rect(&h, last).left() < initial_x);
    assert!(h.ctx.content_rect().contains_rect(header_rect(&h, last)));
    assert_eq!(header_rect(&h, "Quantity"), quantity);
    assert_eq!(header_rect(&h, "Units"), units);

    let selected = |h: &Harness<FlowsheetApp>, label| {
        h.get_by_role_and_label(Role::ColumnHeader, label)
            .accesskit_node()
            .data()
            .is_selected()
    };
    assert_eq!(selected(&h, last), Some(true));
    let separator = unit_of_kind(&h, UnitKind::Separator);
    h.state_mut().editor_mut().selection = Some(Selection::Unit(separator));
    h.run();
    assert_eq!(selected(&h, last), Some(true));
    assert_eq!(selected(&h, "S6 · separator_vapor"), Some(true));
    assert_eq!(selected(&h, "A"), Some(false));
}

#[test]
fn snapshot_solved_demonstration_with_stream_table() {
    let mut app = FlowsheetApp::with_demonstration();
    solve_now(&mut app);
    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_label("Stream table").click();
    h.run();
    check_snapshot(&mut h, "demonstration_solved_dark");
}

#[test]
fn snapshot_stale_and_failed_after_valve_edit() {
    let mut app = FlowsheetApp::with_demonstration();
    solve_now(&mut app);
    let ed = app.editor_mut();
    let valve = ed
        .fs
        .units()
        .find(|u| u.kind == UnitKind::Valve)
        .unwrap()
        .id;
    let sep = ed
        .fs
        .units()
        .find(|u| u.kind == UnitKind::Separator)
        .unwrap()
        .id;
    ed.fs.set_spec(
        valve,
        UnitSpec::Valve {
            pressure: PressureSpec::OutletPressure(Some(6.0e6)),
        },
    );
    ed.start_solve(None);
    ed.wait_for_solve();
    ed.failure.as_mut().unwrap().completed_at_unix_s = Some(1_794_150_200);
    ed.selection = Some(Selection::Unit(sep));
    let mut h = harness(app, egui::Theme::Light);
    check_snapshot(&mut h, "failed_valve_light");
}

#[test]
fn inspector_stale_notice_solves_and_obeys_blockers() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    let mut app = FlowsheetApp::with_demonstration();
    solve_now(&mut app);
    let ed = app.editor_mut();
    let valve = ed
        .fs
        .units()
        .find(|u| u.kind == UnitKind::Valve)
        .unwrap()
        .id;
    let separator = ed
        .fs
        .units()
        .find(|u| u.kind == UnitKind::Separator)
        .unwrap()
        .id;
    let stream = ed.fs.stream_at(PortRef::new(valve, 1)).unwrap().id;
    ed.fs.set_spec(
        valve,
        UnitSpec::Valve {
            pressure: PressureSpec::OutletPressure(Some(1.0e6)),
        },
    );
    ed.select(Some(Selection::Unit(separator)));
    let mut h = harness(app, egui::Theme::Light);
    let notice = "Inputs changed since the last solve";
    let button = "Solve stale results";
    for selection in [Selection::Stream(stream), Selection::Unit(separator)] {
        h.state_mut().editor_mut().select(Some(selection));
        h.run();
        h.get_by_label("-- Stale (recalculate)");
        assert_eq!(h.get_all_by_label(notice).count(), 1);
        assert!(h.get_all_by_role(Role::Label).any(|label| {
            label
                .accesskit_node()
                .data()
                .description()
                .is_some_and(|text| text.starts_with("Stale"))
        }));
        assert!(
            !h.get_by_role_and_label(Role::Button, button)
                .accesskit_node()
                .is_disabled()
        );
    }
    h.get_by_label(button).focus();
    h.run();
    key(&mut h, Key::Enter);
    finish_solve(&mut h);
    assert!(h.query_by_label(notice).is_none());
    assert!(h.state().editor().failure.is_none());

    let ed = h.state_mut().editor_mut();
    ed.fs.set_spec(
        valve,
        UnitSpec::Valve {
            pressure: PressureSpec::OutletPressure(Some(1.5e6)),
        },
    );
    ed.add_unit_at(UnitKind::Product, Pos2::ZERO);
    ed.select(Some(Selection::Unit(separator)));
    h.run();
    assert_eq!(h.get_all_by_label(notice).count(), 1);
    let solve = h.get_by_role_and_label(Role::Button, button);
    assert!(solve.accesskit_node().is_disabled());
    assert!(
        solve
            .accesskit_node()
            .data()
            .description()
            .unwrap()
            .contains("not connected")
    );
}

#[test]
fn valve_failure_message_reveals_and_focuses_the_editable_pressure() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    for (keyboard, window, scale) in [(false, WINDOW, 1.0), (true, vec2(800.0, 500.0), 1.25)] {
        let mut h = harness_at_scale(
            FlowsheetApp::with_demonstration(),
            egui::Theme::Dark,
            window,
            scale,
        );
        let solve = |h: &mut Harness<FlowsheetApp>| {
            let pos = h.get_by_label("Solve (F5)").rect().center();
            h.event(Event::PointerMoved(pos));
            h.step();
            press(h, pos, true);
            press(h, pos, false);
            finish_solve(h);
        };
        solve(&mut h);
        assert!(statuses(&mut h).contains(&("V-100".into(), ItemStatus::Solved)));

        let valve = unit_of_kind(&h, UnitKind::Valve);
        let center = to_screen(&h, h.state().editor().layout[&valve]);
        click_at(&mut h, center);
        h.get_by_role_and_label(Role::SpinButton, "Outlet pressure")
            .scroll_to_me();
        h.run();
        let pos = h
            .get_by_role_and_label(Role::SpinButton, "Outlet pressure")
            .rect()
            .center();
        click_at(&mut h, pos);
        key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
        h.event(Event::Text("60".into()));
        key(&mut h, Key::Enter);
        solve(&mut h);
        let failure = h.state().editor().failure.clone().unwrap();
        assert_eq!(failure.unit, Some(valve));
        let revision = h.state().editor().fs.revision();
        let last_solve = h
            .state()
            .editor()
            .results
            .as_ref()
            .unwrap()
            .solved_at_unix_s;

        let pos = h
            .get_by_role_and_label(Role::SpinButton, "Outlet pressure")
            .rect()
            .center();
        h.event(Event::PointerMoved(pos));
        h.step();
        h.event(Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            source: egui::MouseWheelSource::Wheel,
            delta: vec2(0.0, -1600.0),
            modifiers: Modifiers::default(),
            phase: egui::TouchPhase::Move,
        });
        h.run_steps(12);
        let canvas = h.state().editor().canvas_rect;
        if keyboard {
            // Confirm the narrow inspector has really scrolled the pressure out of view.
            if let Some(pressure) = h.query_by_role_and_label(Role::SpinButton, "Outlet pressure") {
                assert!(pressure.rect().top() < canvas.top());
            }
        }
        h.get_by_label("Inspector").click();
        h.run();
        assert!(h.query_by_label("Specifications").is_none());
        let ed = h.state_mut().editor_mut();
        ed.selection = Some(Selection::Unit(
            ed.fs
                .units()
                .find(|u| u.kind == UnitKind::Separator)
                .unwrap()
                .id,
        ));
        let canvas = ed.canvas_rect;
        h.event(Event::PointerMoved(canvas.center()));
        h.step();
        h.event(Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            source: egui::MouseWheelSource::Wheel,
            delta: vec2(-2_000.0, 0.0),
            modifiers: Modifiers::default(),
            phase: egui::TouchPhase::Move,
        });
        h.run_steps(12);
        let ed = h.state().editor();
        assert!(!ed.canvas_rect.contains(to_screen(&h, ed.layout[&valve])));
        let zoom = ed.viewport.zoom;

        let message = "✖ Solve failed: V-100: valve outlet pressure exceeds inlet pressure";
        if keyboard {
            h.get_by_label("Messages, 1 error, 0 warnings, 0 missing inputs")
                .focus();
            h.run();
            for _ in 0..8 {
                if h.get_by_role_and_label(Role::Link, message).is_focused() {
                    break;
                }
                key(&mut h, Key::Tab);
            }
            assert!(h.get_by_role_and_label(Role::Link, message).is_focused());
            key(&mut h, Key::Enter);
        } else {
            let pos = h.get_by_role_and_label(Role::Link, message).rect().center();
            click_at(&mut h, pos);
        }
        let pressure = h.get_by_role_and_label(Role::SpinButton, "Outlet pressure");
        assert!(pressure.is_focused());
        assert_eq!(pressure.accesskit_node().data().numeric_value(), Some(60.0));
        let canvas = h.state().editor().canvas_rect;
        let inspector = egui::Rect::from_min_max(
            canvas.right_top(),
            egui::pos2(h.ctx.content_rect().right(), canvas.bottom()),
        );
        assert!(
            inspector.contains_rect(pressure.rect()),
            "{:?} is outside {inspector:?}",
            pressure.rect()
        );
        let ed = h.state().editor();
        let block = unit_block_rect(ed.fs.unit(valve).unwrap(), ed.layout[&valve]);
        assert!(canvas.contains_rect(egui::Rect::from_min_max(
            to_screen(&h, block.min),
            to_screen(&h, block.max),
        )));
        assert_eq!(ed.viewport.zoom, zoom);
        assert_eq!(ed.selection, Some(Selection::Unit(valve)));
        assert!(!ed.is_solving());
        assert_eq!(ed.fs.revision(), revision);
        assert_eq!(ed.failure.as_ref(), Some(&failure));
        assert_eq!(ed.results.as_ref().unwrap().solved_at_unix_s, last_solve);
        assert!(statuses(&mut h).contains(&("V-100".into(), ItemStatus::Failed)));

        // Type directly into the focused control, with no second click or Tab.
        key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
        h.event(Event::Text("20".into()));
        key(&mut h, Key::Enter);
        assert_eq!(
            h.state().editor().fs.unit(valve).unwrap().spec,
            UnitSpec::Valve {
                pressure: PressureSpec::OutletPressure(Some(2.0e6)),
            },
        );
    }
}

#[test]
fn structural_messages_preserve_unit_and_field_context() {
    use egui::accesskit::{Live, Role};
    use egui_kittest::kittest::NodeT;

    let mut app = FlowsheetApp::default();
    let valve = app.editor_mut().add_unit_at(UnitKind::Valve, Pos2::ZERO);
    app.editor_mut().selection = None;
    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_label("Inspector").click();
    h.run();
    let revision = h.state().editor().fs.revision();

    let no_feed = h.get_by_label("! The flowsheet has no feed.");
    assert_ne!(no_feed.accesskit_node().role(), Role::Link);
    let pos = no_feed.rect().center();
    click_at(&mut h, pos);
    assert_eq!(h.state().editor().selection, None);
    assert!(h.query_by_label("Specifications").is_none());

    let link = h.get_by_label_contains("port 'in' is not connected");
    assert_eq!(link.accesskit_node().role(), Role::Link);
    let notice = link
        .accesskit_node()
        .label()
        .unwrap()
        .trim_start_matches("! ")
        .to_owned();
    link.focus();
    h.run();
    key(&mut h, Key::Space);
    assert_eq!(h.state().editor().selection, Some(Selection::Unit(valve)));
    h.get_by_label("Specifications");
    let announcement = h.get_by_label(&notice);
    assert!(announcement.is_focused());
    assert_eq!(
        announcement.accesskit_node().data().live(),
        Some(Live::Polite)
    );
    let bounds = announcement.rect();
    assert!(h.state().editor().canvas_rect.right() <= bounds.left());
    assert!(bounds.bottom() <= h.state().editor().canvas_rect.bottom());

    // A single missing field opens its own row. Space must not also invoke
    // that row's Enter value button and open a draft.
    h.get_by_label_contains("missing outlet pressure").focus();
    h.run();
    key(&mut h, Key::Space);
    assert!(h.get_by_label("Enter outlet pressure").is_focused());
    assert!(h.query_by_label(&notice).is_none());
    assert_eq!(h.state().editor().fs.revision(), revision);
    assert!(!h.state().editor().is_solving());
    key(&mut h, Key::Enter);
    h.get_by_role_and_label(Role::SpinButton, "Outlet pressure");

    // An imported out-of-range value must survive opening its editor and
    // navigating to another diagnostic without editing it.
    let invalid_spec = UnitSpec::Valve {
        pressure: PressureSpec::OutletPressure(Some(-200_000.0)),
    };
    h.state_mut()
        .editor_mut()
        .fs
        .set_spec(valve, invalid_spec.clone());
    h.run();
    let invalid = "! V-100: outlet pressure must be positive.";
    h.get_by_label(invalid).click();
    h.run();
    assert!(
        h.get_by_role_and_label(Role::SpinButton, "Outlet pressure")
            .is_focused()
    );
    h.get_by_label_contains("port 'in' is not connected")
        .click();
    h.run();
    assert_eq!(
        h.state().editor().fs.unit(valve).unwrap().spec,
        invalid_spec
    );
}

#[test]
fn repeated_specification_diagnostics_focus_the_exact_control() {
    use egui::accesskit::Role;
    use flowsheet_core::units::heat_transport::{ExchangerPassThermal, MultiStreamExchangerSpec};
    use flowsheet_core::units::{
        ColumnSpec, HeatTransportSpec,
        columns::{ComponentTarget, DistillationColumnSpec, TopSpecification},
    };

    let mut app = FlowsheetApp::with_demonstration();
    let ed = app.editor_mut();
    let exchanger = ed.add_unit_at(UnitKind::MultiStreamExchanger, Pos2::ZERO);
    let mut passes = MultiStreamExchangerSpec::with_pass_count(5);
    passes.passes[1].thermal = ExchangerPassThermal::TerminalApproach {
        reference_pass: 3,
        approach_k: Some(5.0),
    };
    ed.fs.set_spec(
        exchanger,
        UnitSpec::HeatTransport(HeatTransportSpec::MultiStreamExchanger(passes)),
    );

    let column = ed.add_unit_at(UnitKind::DistillationColumn, Pos2::ZERO);
    ed.fs.set_spec(
        column,
        UnitSpec::Columns(ColumnSpec::Distillation(DistillationColumnSpec {
            feeds: 2,
            feed_stages: vec![2, 200],
            top: TopSpecification::DistillatePurity(ComponentTarget {
                component: None,
                value: None,
            }),
            ..Default::default()
        })),
    );
    ed.selection = None;
    let mut h = harness(app, egui::Theme::Dark);
    for (diagnostic, role, control) in [
        (
            "missing pass 4 outlet temperature",
            Role::Button,
            "Enter pass 4 outlet temperature",
        ),
        (
            "missing pass 2 valid opposite-direction reference inlet",
            Role::ComboBox,
            "Pass 2 reference inlet",
        ),
    ] {
        h.get_by_label_contains(diagnostic).focus();
        h.run();
        assert!(h.get_by_label_contains(diagnostic).is_focused());
        key(&mut h, Key::Enter);
        h.run();
        assert_eq!(
            h.state().editor().selection,
            Some(Selection::Unit(exchanger))
        );
        assert!(
            h.get_by_role_and_label(role, control).is_focused(),
            "{control}"
        );
    }
    let group = h.get_by_role_and_label(Role::RadioGroup, "Pass 4 specification");
    group.get_by_role_and_label(Role::RadioButton, "Outlet T");
    h.get_by_role_and_label(Role::RadioGroup, "Pass 4 direction")
        .get_by_role_and_label(Role::RadioButton, "Cold");

    h.get_by_label_contains("feed 2 stage is outside").focus();
    h.run();
    key(&mut h, Key::Enter);
    h.run();
    assert!(
        h.get_by_role_and_label(Role::SpinButton, "Feed 2 stage")
            .is_focused()
    );
    h.get_by_label("Specifications").focus();
    h.run();
    key(&mut h, Key::Space);
    h.run();
    assert!(
        h.query_by_label("Distillate mole fraction component")
            .is_none()
    );
    h.get_by_label_contains("missing distillate mole fraction component")
        .focus();
    h.run();
    key(&mut h, Key::Enter);
    h.run();
    assert_eq!(h.state().editor().selection, Some(Selection::Unit(column)));
    assert!(
        h.get_by_role_and_label(Role::ComboBox, "Distillate mole fraction component")
            .is_focused()
    );
}

#[test]
fn shared_quantity_roles_follow_the_value_across_themes_and_undo() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use engineering_desktop_style::theme::ThemePreset;

    for preset in ThemePreset::ALL {
        let mut app = FlowsheetApp::with_demonstration();
        let heater = app.editor_mut().add_unit_at(UnitKind::Heater, Pos2::ZERO);
        let storage = LayoutStorage(BTreeMap::from([
            ("desktop_theme_v1".into(), format!("{preset:?}")),
            (
                "desktop_units_and_numbers_v1".into(),
                "(decimal: Comma)".into(),
            ),
        ]));
        let mut h = harness(
            app.with_saved_workspace_layout(Some(&storage)),
            preset.base(),
        );
        let pressure_role_is = |h: &Harness<FlowsheetApp>, role: &str| {
            h.get_by_role_and_label(Role::SpinButton, "Pressure drop")
                .accesskit_node()
                .data()
                .description()
                .unwrap()
                .starts_with(role)
        };
        let enter = h.get_by_label("Enter outlet temperature");
        assert_eq!(
            enter.accesskit_node().data().description(),
            Some("Required")
        );
        assert!(pressure_role_is(&h, "Default."));
        h.get_by_label("default");
        enter.click_accesskit();
        h.run();
        type_and_accept(&mut h, "120 C");
        let temperature = h.get_by_role_and_label(Role::SpinButton, "Outlet temperature");
        assert!(
            temperature
                .accesskit_node()
                .data()
                .description()
                .unwrap()
                .starts_with("Specified.")
        );

        h.get_by_role_and_label(Role::SpinButton, "Pressure drop")
            .focus();
        h.run();
        key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
        h.event(Event::Text("0,35 bar".into()));
        h.run();
        key(&mut h, Key::Enter);
        h.run();
        assert!(pressure_role_is(&h, "Specified."));
        assert!(
            !h.state()
                .editor()
                .fs
                .unit(heater)
                .unwrap()
                .default_spec_fields
                .contains(&flowsheet_core::DefaultSpecField::PressureDrop)
        );
        key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
        assert!(pressure_role_is(&h, "Default."));
        let project = h.state().editor().to_project().unwrap();
        let restored = flowsheet_project::Project::from_json(&project.to_json().unwrap()).unwrap();
        assert_eq!(
            restored.flowsheet.unit(heater).unwrap().default_spec_fields,
            [flowsheet_core::DefaultSpecField::PressureDrop]
        );
    }
}

#[test]
fn snapshot_value_roles_in_every_theme() {
    use egui::accesskit::Role;
    use egui_kittest::SnapshotResults;
    use egui_kittest::kittest::NodeT;
    use engineering_desktop_style::theme::ThemePreset;
    use flowsheet_core::SeparatorThermal;
    use flowsheet_core::units::separator_sizing::{SeparatorSizingSpec, VaporVelocityBasis};
    use thermo_desktop::units::{Quantity, format_quantity};

    let mut snapshots = SnapshotResults::new();
    for (preset, name) in [
        (ThemePreset::LightClassic, "value_roles_light_classic"),
        (ThemePreset::DarkClassic, "value_roles_dark_classic"),
        (ThemePreset::Blueprint, "value_roles_blueprint"),
        (ThemePreset::DraftingPaper, "value_roles_drafting_paper"),
        (ThemePreset::HighContrast, "value_roles_high_contrast"),
    ] {
        let mut app = FlowsheetApp::with_demonstration();
        let ed = app.editor_mut();
        let separator = ed
            .fs
            .units()
            .find(|unit| unit.kind == UnitKind::Separator)
            .unwrap()
            .id;
        // The process solve can complete while the sizing basis is incomplete.
        ed.fs.set_spec(
            separator,
            UnitSpec::Separator {
                thermal: SeparatorThermal::OutletTemperature(None),
                pressure_drop_pa: 0.0,
                sizing: Some(SeparatorSizingSpec {
                    vapor_velocity: VaporVelocityBasis::AllowableVelocityMps(Some(1.0)),
                    liquid_holdup_s: None,
                    liquid_operating_fraction: Some(0.5),
                }),
            },
        );
        ed.fs.record_seeded_spec_fields(separator);
        ed.select(Some(Selection::Unit(separator)));

        let storage = LayoutStorage(BTreeMap::from([(
            "desktop_theme_v1".into(),
            format!("{preset:?}"),
        )]));
        let mut h = harness(
            app.with_saved_workspace_layout(Some(&storage)),
            preset.base(),
        );
        h.get_by_label("Enter outlet temperature").click_accesskit();
        h.run();
        type_and_accept(&mut h, "-65 C");
        solve_now(h.state_mut());
        h.get_by_role_and_label(Role::Button, "Results").click();
        h.event(Event::PointerGone);
        h.run();

        for (field, role) in [
            ("Outlet temperature", "Specified."),
            ("Pressure drop", "Default."),
        ] {
            let input = h.get_by_role_and_label(Role::SpinButton, field);
            assert!(
                input
                    .accesskit_node()
                    .data()
                    .description()
                    .is_some_and(|description| description.starts_with(role))
            );
        }
        h.get_by_label("default");
        assert_eq!(
            h.get_by_label("Enter liquid holdup time")
                .accesskit_node()
                .data()
                .description(),
            Some("Required")
        );
        h.get_by_label("! FEL sizing underspecified");
        h.get_by_label("Show 1 missing input in Messages");
        assert!(h.query_by_label("Minimum free vapor area").is_none());
        assert!(h.query_by_label("Liquid working volume").is_none());
        h.get_by_role_and_label(Role::Label, "Duty (+ into unit)");
        let ed = h.state().editor();
        let duty = ed.results.as_ref().unwrap().units[&separator].duty_w;
        assert!(duty.abs() > 0.0);
        let expected = format_quantity(ed.units, Quantity::Duty, duty);
        let duty = h
            .get_all_by_role(Role::Label)
            .find(|node| node.accesskit_node().data().value() == Some(expected.as_str()))
            .expect("numeric duty result");
        assert!(h.ctx.content_rect().contains_rect(duty.rect()));
        assert!(
            !duty
                .accesskit_node()
                .data()
                .description()
                .unwrap_or_default()
                .starts_with("Stale")
        );
        check_snapshot(&mut h, name);
        snapshots.extend_harness(&mut h);
        if preset == ThemePreset::LightClassic {
            h.get_by_label("Enter liquid holdup time").click_accesskit();
            h.run();
            type_and_accept(&mut h, "120 s");
            solve_now(h.state_mut());
            h.run();
            assert!(h.query_by_label("! FEL sizing underspecified").is_none());
            h.get_by_label("Show 0 missing inputs in Messages");
            h.get_by_label("Minimum free vapor area");
            h.get_by_label("Liquid working volume");
        }
    }
    snapshots.unwrap();
}

#[test]
fn inspector_value_roles_cover_heater_column_reactor_and_feed() {
    use egui::accesskit::Role;
    use egui_kittest::SnapshotResults;
    use egui_kittest::kittest::NodeT;
    use engineering_desktop_style::theme::ThemePreset;
    use flowsheet_core::units::ColumnSpec;
    use flowsheet_core::units::columns::{
        BottomSpecification, DistillationColumnSpec, TopSpecification,
    };

    let assert_role = |h: &Harness<FlowsheetApp>, label, role: &str| {
        let control = h.get_by_role_and_label(Role::SpinButton, label);
        assert!(
            control
                .accesskit_node()
                .data()
                .description()
                .is_some_and(|s| s.starts_with(role)),
            "{label} should be {role}"
        );
    };
    let assert_calculated = |h: &Harness<FlowsheetApp>| {
        assert!(h.get_all_by_role(Role::Label).any(|node| {
            node.accesskit_node()
                .data()
                .description()
                .is_some_and(|s| s.starts_with("Calculated"))
                && h.ctx.content_rect().contains_rect(node.rect())
        }));
    };
    let assert_labelled_outlet = |h: &Harness<FlowsheetApp>| {
        let outlet = h.get_by_role_and_label(Role::Group, "S2");
        let mut right_edges = Vec::new();
        for quantity in ["Temperature", "Pressure", "Molar flow"] {
            let caption = outlet
                .children_recursive()
                .find(|child| child.accesskit_node().data().value() == Some(quantity))
                .expect(quantity);
            let reading = outlet
                .children_recursive()
                .find(|child| {
                    let node = child.accesskit_node();
                    node.labelled_by()
                        .any(|label| label.id() == caption.accesskit_node().id())
                        && node
                            .data()
                            .description()
                            .is_some_and(|s| s.starts_with("Calculated."))
                        && node.data().value().is_some_and(|s| s.contains(' '))
                })
                .expect(quantity);
            assert!(h.ctx.content_rect().contains_rect(reading.rect()));
            right_edges.push(reading.rect().right());
        }
        assert!(
            right_edges
                .windows(2)
                .all(|pair| (pair[0] - pair[1]).abs() < 1.0)
        );
    };
    let mut snapshots = SnapshotResults::new();
    for (preset, suffix) in [
        (ThemePreset::LightClassic, Some("light_classic")),
        (ThemePreset::DarkClassic, None),
        (ThemePreset::Blueprint, None),
        (ThemePreset::DraftingPaper, None),
        (ThemePreset::HighContrast, Some("high_contrast")),
    ] {
        let storage = LayoutStorage(BTreeMap::from([(
            "desktop_theme_v1".into(),
            format!("{preset:?}"),
        )]));
        let inspector = |mut app: FlowsheetApp, id| {
            app.editor_mut().select(Some(Selection::Unit(id)));
            // Leave room for specification and result rows together.
            let mut h = harness_at_size(
                app.with_saved_workspace_layout(Some(&storage)),
                preset.base(),
                vec2(1240.0, 900.0),
            );
            h.get_all_by_role(Role::Button)
                .find(|node| {
                    let node = node.accesskit_node();
                    node.data().label() == Some("Results") && node.data().toggled().is_some()
                })
                .expect("Results visibility toggle")
                .click_accesskit();
            h.event(Event::PointerGone);
            h.run();
            h
        };
        let mut snapshot = |h: &mut Harness<FlowsheetApp>, equipment| {
            if let Some(suffix) = suffix {
                check_snapshot(h, &format!("inspector_roles_{equipment}_{suffix}"));
                snapshots.extend_harness(h);
            }
        };

        let (mut app, heater, feed) = value_role_heater_flowsheet();
        solve_now(&mut app);
        assert!(app.editor().results.as_ref().unwrap().units[&heater].duty_w > 0.0);
        let mut h = inspector(app, heater);
        assert_role(&h, "Outlet temperature", "Specified");
        assert_role(&h, "Pressure drop", "Default");
        assert_calculated(&h);
        assert_labelled_outlet(&h);
        snapshot(&mut h, "heater");
        h.state_mut()
            .editor_mut()
            .select(Some(Selection::Unit(feed)));
        h.run();
        assert_calculated(&h);

        // The feed can have specified conditions and still require one input.
        let (mut app, _, feed) = value_role_heater_flowsheet();
        app.editor_mut().feeds.remove(&feed);
        app.editor_mut().fs.set_spec(
            feed,
            UnitSpec::Feed {
                temperature_k: Some(295.0),
                pressure_pa: Some(2.3e6),
                molar_flow_mol_s: None,
            },
        );
        let mut h = inspector(app, feed);
        assert_role(&h, "Temperature", "Specified");
        assert_eq!(
            h.get_by_label("Enter molar flow")
                .accesskit_node()
                .data()
                .description(),
            Some("Required")
        );
        h.get_by_label("Enter composition").click_accesskit();
        h.run();
        assert_role(&h, "ethane", "Default");
        assert_role(&h, "propane", "Default");
        snapshot(&mut h, "feed");
        h.get_by_role_and_label(Role::SpinButton, "ethane").focus();
        h.run();
        type_and_accept(&mut h, "0.45 mol/mol");
        assert_role(&h, "ethane", "Specified");

        let (mut app, reactor) = reactor_flowsheet();
        let ed = app.editor_mut();
        let mut spec = ed.fs.unit(reactor).unwrap().spec.clone();
        if let UnitSpec::ConversionReactor {
            pressure_drop_pa, ..
        } = &mut spec
        {
            *pressure_drop_pa = 0.0;
        }
        ed.fs.set_spec(reactor, spec);
        ed.fs.record_seeded_spec_fields(reactor);
        solve_now(&mut app);
        assert!(
            app.editor().results.as_ref().unwrap().units[&reactor]
                .reaction
                .is_some()
        );
        let mut h = inspector(app, reactor);
        assert_role(&h, "Outlet temperature", "Specified");
        assert_role(&h, "Pressure drop", "Default");
        h.get_by_role_and_label(Role::Button, "Connections")
            .click_accesskit();
        h.set_size(vec2(1240.0, 960.0)).run();
        assert_calculated(&h);
        assert_labelled_outlet(&h);
        snapshot(&mut h, "reactor");

        let (mut app, heater, feed) = value_role_heater_flowsheet();
        let ed = app.editor_mut();
        ed.fs.remove_unit(heater).unwrap();
        ed.layout.remove(&heater);
        let column = ed.add_unit_at(UnitKind::DistillationColumn, egui::pos2(20.0, 0.0));
        let top = ed.add_unit_at(UnitKind::Product, egui::pos2(160.0, -55.0));
        let bottom = ed
            .fs
            .units()
            .find(|unit| unit.kind == UnitKind::Product && unit.id != top)
            .unwrap()
            .id;
        ed.fs.set_spec(
            column,
            UnitSpec::Columns(ColumnSpec::Distillation(DistillationColumnSpec {
                pressure_pa: Some(2.0e6),
                top: TopSpecification::RefluxRatio(Some(2.5)),
                bottom: BottomSpecification::DistillateFraction(Some(0.45)),
                feed_stages: vec![4],
                ..Default::default()
            })),
        );
        for (from, to) in [
            (PortRef::new(feed, 0), PortRef::new(column, 4)),
            (PortRef::new(column, 0), PortRef::new(top, 0)),
            (PortRef::new(column, 1), PortRef::new(bottom, 0)),
        ] {
            ed.fs.connect(from, to).unwrap();
        }
        solve_now(&mut app);
        assert!(
            app.editor().results.as_ref().unwrap().units[&column]
                .distillation_column
                .is_some()
        );
        let mut h = inspector(app, column);
        assert_role(&h, "Feeds", "Default");
        assert_role(&h, "Condenser pressure", "Specified");
        assert_role(&h, "Condenser pressure drop", "Default");
        for section in ["Packing", "Stages", "Connections"] {
            h.get_by_role_and_label(Role::Button, section)
                .click_accesskit();
            h.run();
        }
        h.event(Event::PointerGone);
        h.run();
        let assert_guidance = |h: &Harness<FlowsheetApp>| {
            for text in [
                "Choose one top and one bottom specification that control different quantities. For example, pair Reflux ratio with Distillate to feed.",
                "Stage 1 is the condenser. The last stage is the partial reboiler. Specifications other than flows and the reflux ratio are met by iteration.",
            ] {
                let guidance = h.get_by_role_and_label(Role::Label, text).rect();
                assert!(
                    guidance.height() > 25.0,
                    "guidance should wrap: {guidance:?}"
                );
                assert!(
                    guidance.right() <= h.ctx.content_rect().right(),
                    "guidance crosses the inspector's right edge: {guidance:?}"
                );
            }
        };
        assert_guidance(&h);
        snapshot(&mut h, "column");
        h.get_by_label("Jump to Results").click_accesskit();
        h.run();
        assert_calculated(&h);
        h.set_size(vec2(1024.0, 640.0)).run();
        h.get_by_label("Jump to Specifications").click_accesskit();
        h.run();
        assert_guidance(&h);
    }
    snapshots.unwrap();
}

fn value_role_heater_flowsheet() -> (FlowsheetApp, UnitId, UnitId) {
    use flowsheet_core::ThermalSpec;
    use flowsheet_project::{CubicVariantChoice, PackageSelection};

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinsonBostonMathias,
        vec!["ethane".into(), "propane".into()],
        "Inspector value roles",
    ));
    let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(-120.0, 0.0));
    let heater = ed.add_unit_at(UnitKind::Heater, egui::pos2(20.0, 0.0));
    let product = ed.add_unit_at(UnitKind::Product, egui::pos2(160.0, 0.0));
    ed.fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(295.0),
            pressure_pa: Some(2.3e6),
            molar_flow_mol_s: Some(100.0),
        },
    );
    ed.feeds.insert(feed, vec![0.45, 0.55]);
    ed.fs.set_spec(
        heater,
        UnitSpec::HeatExchange {
            thermal: ThermalSpec::OutletTemperature(Some(330.0)),
            pressure_drop_pa: 0.0,
        },
    );
    ed.fs
        .connect(PortRef::new(feed, 0), PortRef::new(heater, 0))
        .unwrap();
    ed.fs
        .connect(PortRef::new(heater, 1), PortRef::new(product, 0))
        .unwrap();
    ed.fit_requested = true;
    (app, heater, feed)
}

#[test]
fn specification_radio_groups_keep_their_context_in_each_theme() {
    use egui::accesskit::Role;

    for (theme, preset) in [
        (egui::Theme::Light, "LightClassic"),
        (egui::Theme::Dark, "DarkClassic"),
        (egui::Theme::Dark, "Blueprint"),
        (egui::Theme::Light, "DraftingPaper"),
        (egui::Theme::Dark, "HighContrast"),
    ] {
        let mut app = FlowsheetApp::with_demonstration();
        let separator = app
            .editor_mut()
            .add_unit_at(UnitKind::Separator, Pos2::ZERO);
        app.editor_mut().select(Some(Selection::Unit(separator)));
        let storage = LayoutStorage(BTreeMap::from([("desktop_theme_v1".into(), preset.into())]));
        let mut h = harness(app.with_saved_workspace_layout(Some(&storage)), theme);
        h.get_by_role_and_label(Role::RadioGroup, "Thermal")
            .get_by_role_and_label(Role::RadioButton, "Duty")
            .focus();
        h.run();
        key(&mut h, Key::Space);
        h.get_by_label("Enter duty (+ into unit)");
        h.get_by_role_and_label(Role::RadioGroup, "FEL sizing")
            .get_by_role_and_label(Role::RadioButton, "Vertical gravity")
            .click();
        h.run();
        h.get_by_label("Enter allowable vapor velocity");
    }
}

#[test]
fn feed_composition_diagnostics_and_edits_follow_the_display_basis() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use thermo_desktop::units::DisplayUnits;

    let mut app = FlowsheetApp::with_demonstration();
    let feed = app.editor_mut().add_unit_at(UnitKind::Feed, Pos2::ZERO);
    app.editor_mut().selection = None;
    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_label_contains("missing composition").focus();
    h.run();
    key(&mut h, Key::Enter);
    h.run();
    assert_eq!(h.state().editor().selection, Some(Selection::Unit(feed)));
    assert!(h.get_by_label("Enter composition").is_focused());
    assert!(!h.state().editor().feeds.contains_key(&feed));
    key(&mut h, Key::Enter);
    h.run();
    h.get_by_label("Sum 100 mol%");

    let component = h.state().editor().package.as_ref().unwrap().components[0].clone();
    let next_component = h.state().editor().package.as_ref().unwrap().components[1].clone();
    h.get_by_role_and_label(Role::SpinButton, &component)
        .focus();
    h.run();
    key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
    type_and_accept(&mut h, "40 mol%");
    h.run();
    assert_eq!(h.state().editor().feeds[&feed][0], 0.4);
    key(&mut h, Key::Tab);
    assert!(
        h.get_by_role_and_label(Role::SpinButton, &next_component)
            .is_focused()
    );
    key_with_modifiers(&mut h, Key::Tab, Modifiers::SHIFT);
    assert!(
        h.get_by_role_and_label(Role::SpinButton, &component)
            .is_focused()
    );
    h.get_by_label_contains("mole fractions sum to").focus();
    h.run();
    key(&mut h, Key::Enter);
    h.run();
    assert!(
        h.get_by_role_and_label(Role::SpinButton, &component)
            .is_focused()
    );

    key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
    h.event(Event::Text("120 mol%".into()));
    h.run();
    h.get_by_label("Enter a mole fraction from 0 to 100 mol%.");
    key(&mut h, Key::Escape);
    assert!(
        h.get_by_role_and_label(Role::SpinButton, &component)
            .is_focused()
    );
    assert_eq!(h.state().editor().feeds[&feed][0], 0.4);

    key_with_modifiers(&mut h, Key::A, Modifiers::COMMAND);
    h.event(Event::Text("30".into()));
    h.step();
    h.state_mut().editor_mut().units = DisplayUnits::Si;
    h.run();
    assert_eq!(h.state().editor().feeds[&feed][0], 0.4);
    assert_eq!(
        h.get_by_role_and_label(Role::SpinButton, &component)
            .accesskit_node()
            .data()
            .value(),
        Some("0.3")
    );
    key(&mut h, Key::Enter);
    h.run();
    assert_eq!(h.state().editor().feeds[&feed][0], 0.3);
    h.get_by_label("Normalize composition to 1 mol/mol").focus();
    h.run();
    key(&mut h, Key::Enter);
    h.run();
    h.get_by_label("Sum 1 mol/mol");
}

#[test]
fn opening_a_column_message_does_not_normalize_saved_specifications() {
    use flowsheet_core::units::{ColumnSpec, columns::DistillationColumnSpec};

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    let column = ed.add_unit_at(UnitKind::DistillationColumn, Pos2::ZERO);
    let spec = UnitSpec::Columns(ColumnSpec::Distillation(DistillationColumnSpec {
        feed_stages: vec![2, 3],
        ..Default::default()
    }));
    ed.fs.set_spec(column, spec.clone());
    ed.selection = None;
    let revision = ed.fs.revision();
    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_label("Inspector").click();
    h.run();
    h.get_by_label_contains("feed stages is outside the admissible range")
        .focus();
    h.run_steps(25);
    let message = h.get_by_label_contains("feed stages is outside the admissible range");
    let pos = message.rect().center();
    click_at(&mut h, pos);
    h.get_by_label("Specifications");
    let ed = h.state().editor();
    assert_eq!(ed.selection, Some(Selection::Unit(column)));
    assert_eq!(ed.fs.unit(column).unwrap().spec, spec);
    assert_eq!(ed.fs.revision(), revision);
    assert!(!ed.is_solving());
}

#[test]
fn snapshot_stale_valve_at_minimum_size_and_larger_text_scale() {
    use egui::accesskit::Role;

    let mut app = FlowsheetApp::with_demonstration();
    solve_now(&mut app);
    let mut h = harness_at_scale(app, egui::Theme::Dark, vec2(800.0, 500.0), 1.25);
    let valve = unit_of_kind(&h, UnitKind::Valve);
    let center = to_screen(&h, h.state().editor().layout[&valve]);
    click_at(&mut h, center);
    h.event(Event::PointerGone);
    h.state_mut().editor_mut().fs.set_spec(
        valve,
        UnitSpec::Valve {
            pressure: PressureSpec::OutletPressure(Some(2.0e6)),
        },
    );
    h.get_by_role_and_label(Role::SpinButton, "Outlet pressure")
        .focus();
    h.run();
    // At this scale Windows rasterizes enough glyph edges differently to need its own baseline.
    let name = if cfg!(windows) {
        "stale_valve_dark_scaled_windows"
    } else {
        "stale_valve_dark_scaled"
    };
    check_snapshot(&mut h, name);
}

fn semantic_states_app() -> FlowsheetApp {
    let mut app = FlowsheetApp::with_demonstration();
    let ed = app.editor_mut();
    let unit = |kind| ed.fs.units().find(|u| u.kind == kind).unwrap().id;
    let (cooler, mixer, valve) = (
        unit(UnitKind::Cooler),
        unit(UnitKind::Mixer),
        unit(UnitKind::Valve),
    );
    let sink = ed.add_unit_at(UnitKind::EnergySink, egui::pos2(360.0, 180.0));
    ed.connect(PortRef::new(cooler, 2), PortRef::new(sink, 0))
        .unwrap();
    solve_now(&mut app);

    let ed = app.editor_mut();
    let feed_stream = ed.fs.streams().find(|s| s.name == "A").unwrap().id;
    let results = ed.results.as_mut().unwrap();
    let warning = "Example result warning for the visual regression.";
    results
        .units
        .get_mut(&mixer)
        .unwrap()
        .warnings
        .push(warning.into());
    results
        .streams
        .get_mut(&feed_stream)
        .unwrap()
        .warnings
        .push(warning.into());
    ed.fs.set_spec(
        valve,
        UnitSpec::Valve {
            pressure: PressureSpec::OutletPressure(Some(6.0e6)),
        },
    );
    ed.start_solve(None);
    ed.wait_for_solve();
    assert_eq!(ed.failure.as_ref().and_then(|f| f.unit), Some(valve));
    ed.failure.as_mut().unwrap().completed_at_unix_s = Some(1_794_150_200);
    ed.selection = Some(Selection::Unit(valve));

    app
}

#[test]
fn snapshot_semantic_states_light() {
    snapshot_semantic_states(egui::Theme::Light, "light");
}

#[test]
fn snapshot_semantic_states_dark() {
    snapshot_semantic_states(egui::Theme::Dark, "dark");
}

#[test]
fn snapshot_semantic_stream_table_high_contrast() {
    use engineering_desktop_style::theme::ThemePreset;

    let preset = ThemePreset::HighContrast;
    let storage = LayoutStorage(BTreeMap::from([(
        "desktop_theme_v1".into(),
        format!("{preset:?}"),
    )]));
    let mut h = harness(
        semantic_states_app().with_saved_workspace_layout(Some(&storage)),
        preset.base(),
    );
    snapshot_semantic_stream_table(&mut h, "high_contrast");
}

fn snapshot_semantic_states(theme: egui::Theme, name: &str) {
    let mut h = harness(semantic_states_app(), theme);
    h.get_by_label_contains("Solve failed:").focus();
    h.run();
    assert!(h.get_by_label_contains("Solve failed:").is_focused());
    check_snapshot(&mut h, &format!("semantic_messages_{name}"));

    // The light table has more isolated glyph edge differences between
    // Windows CI and Mesa than the snapshot budget allows.
    let table_theme = if cfg!(windows) && theme == egui::Theme::Light {
        "light_windows"
    } else {
        name
    };
    snapshot_semantic_stream_table(&mut h, table_theme);
}

fn snapshot_semantic_stream_table(h: &mut Harness<FlowsheetApp>, theme: &str) {
    h.get_by_label("Stream table").click();
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::Splitter, "Results height")
        .focus();
    h.run();
    for _ in 0..8 {
        key(h, Key::ArrowUp);
    }
    let failed_cell = "Stream S5 · expand, Temperature, ";
    h.get_by_label_contains(failed_cell).focus();
    h.event(Event::PointerGone);
    h.run();
    assert!(h.get_by_label_contains(failed_cell).is_focused());
    check_snapshot(h, &format!("semantic_stream_table_{theme}"));
}

/// Framework evaluation (#52): CPU time per frame of the whole window with a
/// 100-unit flowsheet (50 feed → heater chains plus products, 150 units and
/// 100 streams in total). Not a correctness gate; run explicitly with
/// `cargo test --release -p thermo-desktop --test ui -- --ignored --nocapture`.
#[test]
#[ignore = "performance measurement, not a correctness gate"]
fn canvas_frame_time_with_100_units() {
    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    for i in 0..50 {
        let y = i as f32 * 90.0;
        let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(0.0, y));
        let heater = ed.add_unit_at(UnitKind::Heater, egui::pos2(200.0, y));
        let product = ed.add_unit_at(UnitKind::Product, egui::pos2(400.0, y));
        ed.connect(PortRef::new(feed, 0), PortRef::new(heater, 0));
        ed.connect(PortRef::new(heater, 1), PortRef::new(product, 0));
    }
    ed.selection = None;
    ed.fit_requested = true;
    let mut h = harness(app, egui::Theme::Dark);
    for _ in 0..5 {
        h.step();
    }
    let frames = 100;
    let start = std::time::Instant::now();
    for i in 0..frames {
        // Move the pointer so every frame does hover hit-testing.
        h.event(Event::PointerMoved(egui::pos2(300.0 + i as f32, 300.0)));
        h.step();
    }
    let per_frame = start.elapsed() / frames;
    println!(
        "units={} streams={} cpu_frame_time={per_frame:?}",
        h.state().editor().fs.units().count(),
        h.state().editor().fs.streams().count()
    );
}

fn add_test_reaction(
    library: &mut flowsheet_core::ReactionLibrary,
    name: &str,
    definition: flowsheet_core::ReactionDefinition,
) -> (flowsheet_core::ReactionSetId, flowsheet_core::ReactionId) {
    let set = library.add_set(name.into(), definition.kind()).unwrap();
    let reaction = library
        .add_reaction(flowsheet_core::NamedReaction {
            source: None,
            name: "Reaction 1".into(),
            definition,
        })
        .unwrap();
    assert!(library.include(set, reaction));
    (set, reaction)
}

/// Methane combustion in a conversion reactor followed by a yield reactor
/// that shifts part of the products (A17, #191 and #192).
fn reactor_flowsheet() -> (FlowsheetApp, UnitId) {
    use flowsheet_core::{ReactionDefinition, ReactionExtent, ReactionLibrary, SeparatorThermal};
    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(flowsheet_project::PackageSelection::zero_interactions(
        flowsheet_project::CubicVariantChoice::PengRobinson,
        ["methane", "oxygen", "nitrogen", "carbon-dioxide", "water"]
            .map(String::from)
            .to_vec(),
        "explicit synthetic zero-kij approximation; A17 reactor snapshot",
    ));
    let at = egui::pos2;
    let feed = ed.add_unit_at(UnitKind::Feed, at(-120.0, 0.0));
    let conv = ed.add_unit_at(UnitKind::ConversionReactor, at(20.0, 0.0));
    let yld = ed.add_unit_at(UnitKind::YieldReactor, at(160.0, 0.0));
    let product = ed.add_unit_at(UnitKind::Product, at(300.0, 0.0));
    ed.fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(450.0),
            pressure_pa: Some(1.5e5),
            molar_flow_mol_s: Some(2.0),
        },
    );
    ed.feeds.insert(feed, vec![0.08, 0.2, 0.72, 0.0, 0.0]);
    let mut library = ReactionLibrary::default();
    let (set, reaction) = add_test_reaction(
        &mut library,
        "Combustion",
        ReactionDefinition::Conversion(vec![
            ("methane".into(), -1.0),
            ("oxygen".into(), -2.0),
            ("carbon-dioxide".into(), 1.0),
            ("water".into(), 2.0),
        ]),
    );
    ed.fs.set_reactions(library);
    ed.fs.set_spec(
        conv,
        UnitSpec::ConversionReactor {
            reaction_set: Some(set),
            extents: [(
                reaction,
                ReactionExtent::Conversion {
                    key: Some("methane".into()),
                    fraction: Some(0.75),
                },
            )]
            .into(),
            thermal: SeparatorThermal::OutletTemperature(Some(560.0)),
            pressure_drop_pa: 2.0e4,
            sizing: None,
        },
    );
    ed.fs.set_spec(
        yld,
        UnitSpec::YieldReactor {
            mass_yields: vec![("carbon-dioxide".into(), 2.75), ("water".into(), 2.25)],
            inerts: vec!["nitrogen".into()],
            thermal: SeparatorThermal::OutletTemperature(Some(500.0)),
            pressure_drop_pa: 0.0,
            sizing: None,
        },
    );
    for (a, b) in [(feed, conv), (conv, yld), (yld, product)] {
        ed.connect(
            PortRef::new(a, if a == feed { 0 } else { 1 }),
            PortRef::new(b, 0),
        )
        .expect("reactor connection");
    }
    ed.fit_requested = true;
    (app, conv)
}

#[test]
fn scoped_mixture_reactor_inputs_use_inherited_package() {
    use flowsheet_project::{
        LibraryPackage, PackageChoice, PackageId, PackageSelection, Subflowsheet,
    };

    let (mut app, reactor) = reactor_flowsheet();
    let mut project = app.editor().to_project().unwrap();
    let yield_id = project
        .flowsheet
        .units()
        .find(|u| u.kind == UnitKind::YieldReactor)
        .unwrap()
        .id;
    let gibbs = project.flowsheet.add_unit(UnitKind::GibbsReactor);
    project.package_library.insert(
        PackageId(2),
        LibraryPackage {
            name: None,
            selection: project.package.clone(),
        },
    );
    project.package = PackageSelection::zero_interactions(
        PackageChoice::PengRobinson,
        vec!["ethane".into()],
        "Test",
    );
    let parent = Subflowsheet {
        tag: 1,
        name: None,
        parent: None,
        minimized: false,
        solve_as_block: None,
        units: vec![],
        package: Some(PackageId(2)),
    };
    let child = Subflowsheet {
        tag: 2,
        parent: Some(1),
        package: None,
        units: project.flowsheet.units().map(|u| u.id).collect(),
        ..parent.clone()
    };
    project.subflowsheets = vec![parent, child];
    app.editor_mut().load_project(project);
    app.editor_mut().select(Some(Selection::Unit(reactor)));
    let mut h = harness(app, egui::Theme::Light);
    h.get_by_label("Ready");
    h.state_mut()
        .editor_mut()
        .select(Some(Selection::Unit(yield_id)));
    h.run();
    h.get_by_label("oxygen");
    h.state_mut()
        .editor_mut()
        .select(Some(Selection::Unit(gibbs)));
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::CheckBox, "oxygen");
    assert!(
        h.query_by_role_and_label(egui::accesskit::Role::CheckBox, "ethane")
            .is_none()
    );
}

#[test]
fn snapshot_solved_reactors() {
    let (mut app, conv) = reactor_flowsheet();
    solve_now(&mut app);
    let ed = app.editor();
    assert!(
        ed.failure.is_none(),
        "{:?}",
        ed.failure.as_ref().map(|f| &f.message)
    );
    let r = ed.results.as_ref().unwrap();
    assert!(
        r.units[&conv]
            .reaction
            .as_ref()
            .unwrap()
            .standard_reaction_enthalpy_w
            < 0.0
    );
    app.editor_mut().selection = Some(Selection::Unit(conv));
    let mut h = harness(app, egui::Theme::Dark);
    show_reactor_results(&mut h);
    check_snapshot(&mut h, "reactors_solved_dark");
}

/// Water-gas shift in a CSTR followed by a plug-flow reactor with a coolant
/// (A17 kinetics). The same feed also exercises an equilibrium reactor.
fn shift_flowsheet(kind: UnitKind) -> (FlowsheetApp, UnitId) {
    use flowsheet_core::{
        Arrhenius, ConcentrationBasis, EquilibriumConstant, EquilibriumOptions,
        EquilibriumReaction, FugacityBasis, KineticOptions, KineticReaction, PlugFlowThermal,
        RateBasis, RateLaw, RateTerm, ReactingPhase, ReactionDefinition, ReactionLibrary,
        SeparatorThermal,
    };
    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(flowsheet_project::PackageSelection::zero_interactions(
        flowsheet_project::CubicVariantChoice::PengRobinson,
        [
            "carbon-monoxide",
            "water",
            "carbon-dioxide",
            "hydrogen",
            "nitrogen",
        ]
        .map(String::from)
        .to_vec(),
        "explicit synthetic zero-kij approximation; A17 kinetics snapshot",
    ));
    let at = egui::pos2;
    let feed = ed.add_unit_at(UnitKind::Feed, at(-140.0, 0.0));
    let reactor = ed.add_unit_at(kind, at(0.0, 0.0));
    let pfr = ed.add_unit_at(UnitKind::PlugFlowReactor, at(170.0, 0.0));
    let product = ed.add_unit_at(UnitKind::Product, at(340.0, 0.0));
    ed.fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(500.0),
            pressure_pa: Some(5.0e5),
            molar_flow_mol_s: Some(1.0),
        },
    );
    ed.feeds.insert(feed, vec![0.2, 0.3, 0.05, 0.05, 0.4]);
    let shift = |k0: f64| KineticReaction {
        orders_from_stoichiometry: false,
        coefficients: vec![
            ("carbon-monoxide".into(), -1.0),
            ("water".into(), -1.0),
            ("carbon-dioxide".into(), 1.0),
            ("hydrogen".into(), 1.0),
        ],
        phase: ReactingPhase::Vapor,
        basis: ConcentrationBasis::PartialPressure,
        rate_basis: RateBasis::ReactorVolume,
        rate: RateLaw::PowerLaw {
            forward: RateTerm {
                constant: Arrhenius {
                    pre_exponential: Some(k0),
                    activation_energy_j_mol: 5.0e4,
                    temperature_exponent: 0.0,
                    reference_temperature_k: Some(500.0),
                },
                orders: vec![("carbon-monoxide".into(), 1.0), ("water".into(), 1.0)],
            },
            reverse: Some(RateTerm {
                constant: Arrhenius {
                    pre_exponential: Some(k0 / 10.0),
                    activation_energy_j_mol: 8.0e4,
                    temperature_exponent: 0.0,
                    reference_temperature_k: Some(500.0),
                },
                orders: vec![("carbon-dioxide".into(), 1.0), ("hydrogen".into(), 1.0)],
            }),
        },
    };
    let thermal = SeparatorThermal::OutletTemperature(Some(550.0));
    let mut library = ReactionLibrary::default();
    let (kinetic_set, _) = add_test_reaction(
        &mut library,
        "Water-gas shift",
        ReactionDefinition::Kinetic(shift(2e-11)),
    );
    let spec = if kind == UnitKind::Cstr {
        UnitSpec::Cstr {
            reaction_set: Some(kinetic_set),
            kinetics: KineticOptions::default(),
            volume_m3: Some(0.5),
            thermal,
            pressure_drop_pa: 1.0e4,
        }
    } else {
        let (set, _) = add_test_reaction(
            &mut library,
            "Shift equilibrium",
            ReactionDefinition::Equilibrium(EquilibriumReaction {
                coefficients: shift(2e-11).coefficients,
                constant: EquilibriumConstant::GibbsEnergy,
            }),
        );
        UnitSpec::EquilibriumReactor {
            reaction_set: Some(set),
            equilibrium: EquilibriumOptions {
                fugacity: FugacityBasis::IdealGas,
                ..Default::default()
            },
            thermal,
            pressure_drop_pa: 1.0e4,
        }
    };
    ed.fs.set_reactions(library);
    ed.fs.set_spec(reactor, spec);
    ed.fs.set_spec(
        pfr,
        UnitSpec::PlugFlow {
            reaction_set: Some(kinetic_set),
            kinetics: KineticOptions::default(),
            length_m: Some(3.0),
            diameter_m: Some(0.3),
            thermal: PlugFlowThermal::Coolant {
                temperature_k: Some(520.0),
                u_w_m2_k: Some(50.0),
            },
            pressure_drop_pa: 2.0e4,
        },
    );
    for (a, b) in [(feed, reactor), (reactor, pfr), (pfr, product)] {
        ed.connect(
            PortRef::new(a, if a == feed { 0 } else { 1 }),
            PortRef::new(b, 0),
        )
        .expect("kinetic connection");
    }
    ed.fit_requested = true;
    (app, reactor)
}

#[test]
fn snapshot_solved_kinetic_reactors() {
    let (mut app, cstr) = shift_flowsheet(UnitKind::Cstr);
    solve_now(&mut app);
    let ed = app.editor();
    assert!(
        ed.failure.is_none(),
        "{:?}",
        ed.failure.as_ref().map(|f| &f.message)
    );
    let pfr = ed
        .fs
        .units()
        .find(|u| u.kind == UnitKind::PlugFlowReactor)
        .unwrap()
        .id;
    assert!(ed.results.as_ref().unwrap().units[&pfr].reaction.is_some());
    app.editor_mut().selection = Some(Selection::Unit(cstr));
    let mut h = harness(app, egui::Theme::Dark);
    show_reactor_results(&mut h);
    check_snapshot(&mut h, "kinetic_reactors_solved_dark");
}

fn show_reactor_results(h: &mut Harness<FlowsheetApp>) {
    h.get_by_label("Element balance residual").scroll_to_me();
    h.run();
}

#[test]
fn conversion_reactor_sizing_uses_explicit_inspector_inputs() {
    use egui::accesskit::Role;

    let (mut app, reactor) = reactor_flowsheet();
    app.editor_mut().selection = Some(Selection::Unit(reactor));
    app.editor_mut().units = flowsheet_project::DisplayUnitSet::Si;
    let mut h = harness(app, egui::Theme::Light);
    h.get_by_label("Actual inlet").click_accesskit();
    h.run();
    h.get_by_label("Enter nominal residence time")
        .click_accesskit();
    h.run();
    h.get_by_role_and_label(Role::SpinButton, "Nominal residence time")
        .set_value_accesskit(90.0);
    h.run();
    h.get_by_label("Enter fill fraction (optional)")
        .click_accesskit();
    h.run();
    h.get_by_role_and_label(Role::SpinButton, "Fill fraction (optional)")
        .set_value_accesskit(0.75);
    h.run();

    solve_now(h.state_mut());
    h.run();
    h.get_by_label("FEL volume estimate").click_accesskit();
    h.run();
    h.get_by_label("Working volume");
    h.get_by_label("Gross vessel volume");
    let results = h.state().editor().results.as_ref().unwrap();
    let estimate = results.units[&reactor]
        .conversion_reactor_sizing
        .as_ref()
        .unwrap()
        .as_ref()
        .unwrap();
    assert_eq!(estimate.residence_time_s, 90.0);
    assert_eq!(estimate.fill_fraction, Some(0.75));
}

#[test]
fn equilibrium_reactor_working_volume_requires_explicit_sizing_inputs() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use engineering_units::{DEFAULT_TABLE_FIGURES, format_table_value, table_decimals};
    use flowsheet_project::{
        EquilibriumReactorSizingInputs, EquilibriumReactorVolumeBasis, size_equilibrium_reactor,
    };
    use thermo_desktop::units::DisplayUnits;

    let (mut app, reactor) = shift_flowsheet(UnitKind::EquilibriumReactor);
    solve_now(&mut app);
    let solved = app.editor().results.clone().expect("project solved");
    let expected = size_equilibrium_reactor(
        &app.editor().fs.clone(),
        Some(&solved),
        &app.editor_mut().fingerprints(),
        reactor,
        EquilibriumReactorSizingInputs {
            basis: EquilibriumReactorVolumeBasis::OutletVapor,
            residence_time_s: 30.0,
            volume_margin_fraction: 0.25,
        },
    )
    .unwrap();
    app.editor_mut().select(Some(Selection::Unit(reactor)));
    let mut h = harness_at_size(app, egui::Theme::Light, vec2(1280.0, 1200.0));
    let heading = "FEL working-volume estimate";
    h.get_by_label(heading).scroll_to_me();
    h.run();
    h.get_by_role_and_label(Role::DisclosureTriangle, heading)
        .click_accesskit();
    h.run();
    h.get_by_label("The sizing inputs are kept for this session only.");
    dropdown_trigger(&h, "Volumetric basis").click_accesskit();
    h.run();
    h.get_by_role_and_label(Role::ListBoxOption, "Outlet vapor")
        .click_accesskit();
    h.run();

    for (field, value, displayed) in [
        ("Residence time", "0.5 min", 30.0),
        ("Working-volume margin", "25", 25.0),
    ] {
        assert!(h.query_by_label("Working volume with margin").is_none());
        h.get_by_role_and_label(Role::Button, &format!("Enter {}", field.to_lowercase()))
            .click_accesskit();
        h.run();
        assert!(
            h.get_by_role_and_label(Role::SpinButton, field)
                .is_focused()
        );
        type_and_accept(&mut h, value);
        assert_eq!(
            h.get_by_role_and_label(Role::SpinButton, field)
                .accesskit_node()
                .data()
                .numeric_value(),
            Some(displayed),
            "{field} did not accept {value}",
        );
    }
    h.get_by_label("Working volume with margin");
    h.get_by_label("Outlet absolute pressure");
    let format = |value, figures| {
        format_table_value(
            value,
            table_decimals(std::iter::once(value), figures),
            figures,
        )
    };
    for (value, unit) in [
        (expected.outlet_temperature_k - 273.15, "°C"),
        (expected.outlet_pressure_pa / 1e5, "bar(a)"),
    ] {
        h.get_by_label(&format!("{} {unit}", format(value, DEFAULT_TABLE_FIGURES)));
    }
    h.state_mut().editor_mut().units = DisplayUnits::Si;
    h.run();
    open_units_preferences(&mut h);
    choose_preference(&mut h, "Decimal separator", "Comma (,)");
    choose_preference(&mut h, "Result table significant figures", "3");
    h.get_by_label("Close").click();
    h.run();
    assert_eq!(
        h.get_by_role_and_label(Role::SpinButton, "Working-volume margin")
            .accesskit_node()
            .data()
            .numeric_value(),
        Some(0.25)
    );
    for (value, unit) in [
        (expected.outlet_temperature_k, "K"),
        (expected.outlet_pressure_pa, "Pa(a)"),
        (expected.working_volume_with_margin_m3, "m³"),
    ] {
        assert!(
            h.get_all_by_label(&format!("{} {unit}", format(value, 3).replace('.', ",")))
                .next()
                .is_some()
        );
    }
    assert_eq!(h.state().editor().results.as_ref(), Some(&solved));
}

#[test]
fn conversion_reactor_tables_follow_solve_status() {
    for (theme, preset) in [
        (egui::Theme::Light, "LightClassic"),
        (egui::Theme::Dark, "DarkClassic"),
        (egui::Theme::Dark, "Blueprint"),
        (egui::Theme::Light, "DraftingPaper"),
        (egui::Theme::Dark, "HighContrast"),
    ] {
        let (app, reactor) = reactor_flowsheet();
        let storage = LayoutStorage(BTreeMap::from([("desktop_theme_v1".into(), preset.into())]));
        assert_reactor_tables(
            app.with_saved_workspace_layout(Some(&storage)),
            reactor,
            theme,
            Some("methane"),
        );
    }
}

#[test]
fn equilibrium_reactor_tables_follow_solve_status() {
    let (app, reactor) = shift_flowsheet(UnitKind::EquilibriumReactor);
    assert_reactor_tables(app, reactor, egui::Theme::Light, None);
}

#[test]
fn cstr_tables_follow_solve_status() {
    let (app, reactor) = shift_flowsheet(UnitKind::Cstr);
    assert_reactor_tables(app, reactor, egui::Theme::Dark, Some("carbon-monoxide"));
}

#[test]
fn reactor_tables_align_at_default_and_large_interface_sizes() {
    for (scale, density) in [
        (100, "Compact"),
        (150, "Compact"),
        (100, "Comfortable"),
        (150, "Comfortable"),
    ] {
        let (mut app, reactor) = reactor_flowsheet();
        solve_now(&mut app);
        app.editor_mut().selection = Some(Selection::Unit(reactor));
        app.editor_mut().units = flowsheet_project::DisplayUnitSet::ProcessMetric;
        let storage = LayoutStorage(BTreeMap::from([(
            "desktop_appearance_v1".into(),
            format!("(scale:{scale},density:{density},smallest_text:12)"),
        )]));
        let mut h = harness(
            app.with_saved_workspace_layout(Some(&storage)),
            egui::Theme::Dark,
        );
        assert_eq!(h.ctx.zoom_factor(), scale as f32 / 100.0);
        show_reactor_results(&mut h);
        let per_extent = h
            .query_by_label("ΔH°")
            .expect("heat per extent header")
            .rect();
        let total = h.query_by_label("Total").expect("total heat header").rect();
        let conversion = h.query_by_label("75.000").expect("conversion value").rect();
        let heat = h
            .query_by_label("-802560")
            .expect("heat per extent value")
            .rect();
        assert!(
            heat.left() - conversion.right() >= 3.0,
            "{scale} {density}: {conversion:?} {heat:?}"
        );
        assert!(
            (per_extent.top() - total.top()).abs() < 1.0,
            "{scale} {density}"
        );
        assert!(
            total.right() <= h.ctx.content_rect().right() - 13.0,
            "{scale} {density}: heat header ends at {}, viewport ends at {}",
            total.right(),
            h.ctx.content_rect().right()
        );
        let consumed = h
            .query_by_label("-0.43200")
            .expect("consumed methane")
            .rect();
        let unchanged = h
            .query_by_label("0.00000")
            .expect("unchanged nitrogen")
            .rect();
        assert!(
            (consumed.right() - unchanged.right()).abs() < 1.0,
            "{scale} {density}"
        );
    }
}

fn assert_reactor_tables(
    mut app: FlowsheetApp,
    reactor: UnitId,
    theme: egui::Theme,
    key_reactant: Option<&str>,
) {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;

    app.editor_mut().selection = Some(Selection::Unit(reactor));
    app.editor_mut().units = flowsheet_project::DisplayUnitSet::ProcessMetric;
    let mut h = harness(app, theme);
    h.get_by_label("Solve (F5)").click_accesskit();
    h.step();
    finish_solve(&mut h);
    show_reactor_results(&mut h);
    h.get_by_label("Reaction results");
    h.get_by_label("Component balance");
    h.query_by_label("ΔH°").expect("heat per extent header");
    h.get_by_label("< 1e-12");
    let equation = h.get_by_role_and_label(Role::Label, "Reaction 1");
    let detail = equation.accesskit_node();
    let detail = detail.data().description().unwrap();
    assert!(detail.starts_with(if key_reactant == Some("methane") {
        "CH₄ + 2 O₂ → CO₂ + 2 H₂O"
    } else {
        "CO + H₂O ⇌ CO₂ + H₂"
    }));
    let copy = |h: &mut Harness<FlowsheetApp>| {
        h.get_by_role_and_label(Role::Button, "Copy reactor results")
            .focus();
        h.run();
        let enter = |pressed| Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        h.event(enter(true));
        h.step();
        let copied = h
            .output()
            .platform_output
            .commands
            .iter()
            .find_map(|command| match command {
                egui::OutputCommand::CopyText(text) => Some(text.clone()),
                _ => None,
            })
            .expect("reactor results copied as TSV");
        h.event(enter(false));
        h.step();
        copied
    };
    let solved = copy(&mut h);
    assert!(solved.starts_with("Status\tSolved\n"), "{solved}");
    assert_eq!(
        solved.contains("Key conversion %"),
        key_reactant.is_some(),
        "{solved}"
    );
    assert!(
        solved.contains("ΔH° per extent kJ/kmol\tΔH° total kW"),
        "{solved}"
    );
    if let Some(key) = key_reactant {
        assert!(solved.contains("\tKey reactant\tKey conversion %"));
        assert!(solved.contains(&format!("\t{key}\t")));
    }
    assert!(solved.contains("Component\tIn kmol/h\tOut kmol/h\tGenerated kmol/h"));
    assert!(solved.contains("Element balance residual\t< 1e-12"));
    if key_reactant == Some("methane") {
        let numbers = |row: &str| {
            solved
                .lines()
                .find_map(|line| line.strip_prefix(row)?.strip_prefix('\t'))
                .unwrap()
                .split('\t')
                .filter_map(|cell| cell.parse::<f64>().ok())
                .collect::<Vec<_>>()
        };
        let reaction = numbers("Reaction 1");
        assert!((reaction[0] - 0.432).abs() < 1e-12 && (reaction[1] - 75.0).abs() < 1e-12);
        let methane = numbers("methane");
        assert!((methane[0] - 0.576).abs() < 1e-12 && (methane[2] + 0.432).abs() < 1e-12);
        let nitrogen = numbers("nitrogen");
        assert!((nitrogen[0] - 5.184).abs() < 1e-12 && nitrogen[2] == 0.0);
    }

    let ed = h.state_mut().editor_mut();
    let mut invalid = ed.fs.unit(reactor).unwrap().spec.clone();
    match &mut invalid {
        UnitSpec::ConversionReactor {
            pressure_drop_pa, ..
        }
        | UnitSpec::EquilibriumReactor {
            pressure_drop_pa, ..
        }
        | UnitSpec::Cstr {
            pressure_drop_pa, ..
        } => *pressure_drop_pa = 1e7,
        _ => unreachable!(),
    }
    ed.fs.set_spec(reactor, invalid);
    h.run();
    assert_eq!(
        h.get_by_label("< 1e-12")
            .accesskit_node()
            .data()
            .description(),
        Some("Stale")
    );
    assert_eq!(
        h.get_by_role_and_label(Role::Label, "Reaction 1")
            .accesskit_node()
            .data()
            .description(),
        None
    );
    assert_eq!(
        copy(&mut h),
        solved.replacen("Status\tSolved", "Status\tStale (recalculate)", 1)
    );

    h.get_by_label("Solve (F5)").click_accesskit();
    h.step();
    finish_solve(&mut h);
    h.get_by_label("No values are shown for a failed calculation.");
    assert!(h.query_by_label("Reaction results").is_none());
    assert!(h.query_by_label("Component balance").is_none());
    assert!(h.query_by_label("Copy reactor results").is_none());
}

#[test]
fn shortcut_column_form_solves_and_reports_design_estimates() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_core::units::ColumnSpec;
    use flowsheet_core::units::columns::{
        ShortcutColumnSpec, ShortcutCondenser, ShortcutReflux, ShortcutTraySizingSpec,
    };
    use flowsheet_project::{CubicVariantChoice, PackageSelection};

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinsonBostonMathias,
        vec!["ethane".into(), "propane".into()],
        "shortcut column UI test",
    ));
    let column = ed.add_unit_at(UnitKind::ShortcutColumn, egui::pos2(220.0, 150.0));
    let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(40.0, 150.0));
    let top = ed.add_unit_at(UnitKind::Product, egui::pos2(420.0, 100.0));
    let bottom = ed.add_unit_at(UnitKind::Product, egui::pos2(420.0, 220.0));
    ed.fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(295.0),
            pressure_pa: Some(2.0e6),
            molar_flow_mol_s: Some(100.0),
        },
    );
    ed.feeds.insert(feed, vec![0.4, 0.6]);
    ed.fs
        .connect(PortRef::new(feed, 0), PortRef::new(column, 0))
        .unwrap();
    let distillate = ed
        .fs
        .connect(PortRef::new(column, 1), PortRef::new(top, 0))
        .unwrap();
    ed.fs
        .connect(PortRef::new(column, 2), PortRef::new(bottom, 0))
        .unwrap();
    let mut spec = ShortcutColumnSpec {
        light_key: Some("ethane".into()),
        heavy_key: Some("propane".into()),
        light_key_recovery: Some(0.98),
        heavy_key_recovery: Some(0.97),
        pressure_pa: Some(2.0e6),
        reflux: ShortcutReflux::Ratio(Some(1.75)),
        condenser: ShortcutCondenser::Total,
        tray_sizing: None,
    };
    ed.fs.set_spec(
        column,
        UnitSpec::Columns(ColumnSpec::Shortcut(spec.clone())),
    );
    // The local package keeps the feed order. The default has the opposite order.
    let mut project = ed.to_project().unwrap();
    let local = flowsheet_project::PackageId(2);
    project.package_library.insert(
        local,
        flowsheet_project::LibraryPackage {
            name: None,
            selection: project.package.clone(),
        },
    );
    project.package.components.reverse();
    project.subflowsheets.push(flowsheet_project::Subflowsheet {
        tag: 1,
        name: None,
        parent: None,
        minimized: false,
        solve_as_block: None,
        units: vec![feed, column, top, bottom],
        package: Some(local),
    });
    ed.load_project(project);
    ed.selection = Some(Selection::Unit(column));

    let mut h = harness(app, egui::Theme::Dark);
    check_equipment_sections(&h, UnitKind::ShortcutColumn);
    h.get_by_label("Light key");
    h.get_by_label("Heavy key");
    h.get_by_label("Reflux ratio L/D");
    // The stage-count specification and the partial condenser are choices.
    h.get_by_label("Theoretical stages").click();
    h.run();
    h.get_by_label("Theoretical stages (> N_min)");
    h.get_by_label("Partial (vapour distillate)").click();
    h.run();
    assert_eq!(
        h.state().editor().fs.unit(column).unwrap().spec,
        UnitSpec::Columns(ColumnSpec::Shortcut(ShortcutColumnSpec {
            reflux: ShortcutReflux::TheoreticalStages(None),
            condenser: ShortcutCondenser::Partial,
            ..spec.clone()
        })),
    );
    h.get_by_label("Total (liquid distillate)").click();
    h.run();
    // Switching the reflux choice clears the value until it is entered.
    h.get_by_label("Multiple of minimum").click();
    h.run();
    h.get_by_label("R / R_min (> 1)");
    spec.reflux = ShortcutReflux::MinimumMultiple(None);
    assert_eq!(
        h.state().editor().fs.unit(column).unwrap().spec,
        UnitSpec::Columns(ColumnSpec::Shortcut(spec.clone())),
    );
    h.get_by_label("Estimate tray count and height").click();
    h.run();
    h.get_by_label("Tray spacing");
    spec.tray_sizing = Some(ShortcutTraySizingSpec::default());
    assert_eq!(
        h.state().editor().fs.unit(column).unwrap().spec,
        UnitSpec::Columns(ColumnSpec::Shortcut(spec.clone())),
    );
    spec.reflux = ShortcutReflux::MinimumMultiple(Some(1.3));
    spec.tray_sizing = Some(ShortcutTraySizingSpec {
        overall_tray_efficiency: Some(0.65),
        tray_spacing_m: Some(0.6),
        top_allowance_m: Some(1.25),
        bottom_allowance_m: Some(1.5),
        extra_stack_allowance_m: Some(0.3),
    });
    h.state_mut()
        .editor_mut()
        .fs
        .set_spec(column, UnitSpec::Columns(ColumnSpec::Shortcut(spec)));
    h.run();

    key(&mut h, Key::F5);
    finish_solve(&mut h);
    h.get_by_label("Minimum stages (Fenske)");
    h.get_by_label("Theoretical stages (Gilliland)");
    let ethane = h.get_by_label("ethane to distillate").rect();
    let propane = h.get_by_label("propane to distillate").rect();
    assert!(ethane.top() < propane.top());
    h.get_by_label("Feed stage from top (Kirkbride)");
    h.get_by_label("Condenser duty (+ removed)");
    h.get_by_label("Reboiler duty (+ supplied)");
    h.get_by_label("Estimated actual trays");
    h.get_by_label("Estimated tangent-to-tangent");
    let result = h.state().editor().results.as_ref().unwrap();
    let estimate = result.units[&column].shortcut_column.as_ref().unwrap();
    assert!((estimate.distillate_recoveries[0].unwrap() - 0.98).abs() < 1e-12);
    assert!((estimate.reflux_ratio / estimate.minimum_reflux_ratio - 1.3).abs() < 1e-12);
    assert!((result.streams[&distillate].molar_flow_mol_s - 41.0).abs() < 1e-9);
    let duties = [estimate.condenser_duty_w, estimate.reboiler_duty_w];
    let minimum_stages = estimate.minimum_stages;
    let precision = |value: f64, figures: i32| {
        (figures - 1 - value.abs().log10().floor() as i32).max(0) as usize
    };
    for (pressure, symbol) in [(20.0, "bar(a)"), (2.0e6, "Pa(a)")] {
        let field = h.get_by_role_and_label(Role::SpinButton, "Column pressure");
        let field = field.accesskit_node();
        assert_eq!(field.data().numeric_value(), Some(pressure));
        assert!(field.data().description().unwrap().ends_with(symbol));
        let right = duties.map(|duty| {
            let (duty, symbol) = if symbol == "bar(a)" {
                (duty / 1e3, "kW")
            } else {
                (duty, "W")
            };
            let digits = precision(duty, 5);
            let value = if duty >= 1e6 {
                format!("{duty:.4e} {symbol}")
            } else {
                format!("{duty:.digits$} {symbol}")
            };
            h.get_by_label(&value).rect().right()
        });
        assert!((right[0] - right[1]).abs() <= 1.0);
        if symbol == "bar(a)" {
            switch_to_si(&mut h);
        }
    }
    let mut reading = String::new();
    for figures in [3, 8] {
        open_units_preferences(&mut h);
        choose_preference(&mut h, "Decimal separator", "Comma (,)");
        choose_preference(
            &mut h,
            "Result table significant figures",
            &figures.to_string(),
        );
        h.get_by_label("Close").click();
        h.run();
        let digits = precision(minimum_stages, figures);
        reading = format!("{minimum_stages:.digits$}").replace('.', ",");
        h.get_by_label(&reading);
    }
    h.state_mut().editor_mut().fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(296.0),
            pressure_pa: Some(2.0e6),
            molar_flow_mol_s: Some(100.0),
        },
    );
    h.run();
    h.get_by_label("Inputs changed since the last solve");
    assert_eq!(
        h.get_by_label(&reading)
            .accesskit_node()
            .data()
            .description(),
        Some("Stale")
    );
}

#[test]
fn distillation_form_selects_packing_and_displays_solved_stages() {
    use flowsheet_core::units::{
        ColumnSpec,
        columns::{
            BottomSpecification, ColumnInternals, DistillationColumnSpec, TopSpecification,
            packing::{PackedSectionBasis, PackedSectionSpec},
        },
    };
    use flowsheet_project::{CubicVariantChoice, PackageSelection};

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["ethane".into(), "propane".into()],
        "rigorous distillation UI test",
    ));
    let column = ed.add_unit_at(UnitKind::DistillationColumn, egui::pos2(220.0, 150.0));
    let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(40.0, 150.0));
    let top = ed.add_unit_at(UnitKind::Product, egui::pos2(420.0, 100.0));
    let bottom = ed.add_unit_at(UnitKind::Product, egui::pos2(420.0, 220.0));
    ed.fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(295.0),
            pressure_pa: Some(2.3e6),
            molar_flow_mol_s: Some(100.0),
        },
    );
    ed.feeds.insert(feed, vec![0.45, 0.55]);
    for (from, to) in [
        (PortRef::new(feed, 0), PortRef::new(column, 4)),
        (PortRef::new(column, 0), PortRef::new(top, 0)),
        (PortRef::new(column, 1), PortRef::new(bottom, 0)),
    ] {
        ed.fs.connect(from, to).unwrap();
    }
    let mut spec = DistillationColumnSpec {
        internals: ColumnInternals::Trays(4),
        pressure_pa: Some(2.0e6),
        top: TopSpecification::RefluxRatio(Some(2.5)),
        bottom: BottomSpecification::DistillateFraction(Some(0.45)),
        feed_stages: vec![4],
        ..Default::default()
    };
    ed.fs.set_spec(
        column,
        UnitSpec::Columns(ColumnSpec::Distillation(spec.clone())),
    );
    ed.selection = Some(Selection::Unit(column));
    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_label("Jump to Packing").click_accesskit();
    h.run();
    h.get_by_label("Packed bed (HETP)").click();
    h.run();
    h.get_by_label("Browse local catalog").click();
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::Dialog, "Local internals catalog");
    h.get_by_label("Load catalog JSON");
    h.get_by_label("Close").click();
    h.run();
    h.get_by_label("HETP");
    h.get_by_label("Packed height");
    assert!(matches!(
        &h.state().editor().fs.unit(column).unwrap().spec,
        UnitSpec::Columns(ColumnSpec::Distillation(s)) if matches!(s.internals, ColumnInternals::Packed(_))
    ));
    spec.internals = ColumnInternals::Packed(PackedSectionSpec {
        packing: None,
        hetp_m: Some(0.4),
        basis: PackedSectionBasis::TheoreticalStages(4),
    });
    h.state_mut()
        .editor_mut()
        .fs
        .set_spec(column, UnitSpec::Columns(ColumnSpec::Distillation(spec)));
    h.run();
    open_units_preferences(&mut h);
    choose_preference(&mut h, "Decimal separator", "Comma (,)");
    choose_preference(&mut h, "Quantity", "Fraction");
    choose_preference(&mut h, "Display unit", "–");
    h.get_by_label("Close").click();
    h.run();
    h.get_by_label("Browse packings").click();
    h.run();
    h.get_by_label("Void fraction (m³/m³)");
    h.get_by_label("0,959000");
    h.get_by_label("Mellapak 250Y").click();
    h.run();
    h.get_by_label("Use packing").click();
    h.run();
    assert!(matches!(
        &h.state().editor().fs.unit(column).unwrap().spec,
        UnitSpec::Columns(ColumnSpec::Distillation(s))
            if matches!(s.internals, ColumnInternals::Packed(section)
                if section.packing == Some(flowsheet_core::units::columns::packing_data::Packing::Mellapak250Y)
                    && section.hetp_m == Some(0.4))
    ));
    h.get_by_label("Jump to Stages").click_accesskit();
    h.run();
    h.get_by_label("Preliminary shell sizing").click_accesskit();
    h.run();
    h.get_by_label("FEL estimate").click_accesskit();
    h.run();
    {
        use flowsheet_core::units::columns::DistillationHeightBasis;

        h.get_by_label("Allowable vapour velocity");
        let ed = h.state_mut().editor_mut();
        let UnitSpec::Columns(ColumnSpec::Distillation(mut spec)) =
            ed.fs.unit(column).unwrap().spec.clone()
        else {
            unreachable!();
        };
        let sizing = spec.sizing.as_mut().expect("enabled FEL estimate");
        assert_eq!(sizing.height_basis, DistillationHeightBasis::Packed);
        sizing.allowable_vapor_velocity_m_s = Some(1.0);
        sizing.capacity_fraction = Some(0.8);
        sizing.vapor_area_fraction = Some(1.0);
        sizing.non_contacting_height_m = Some(2.0);
        ed.fs
            .set_spec(column, UnitSpec::Columns(ColumnSpec::Distillation(spec)));
    }

    key(&mut h, Key::F5);
    finish_solve(&mut h);
    let results = h.state().editor().results.as_ref().unwrap();
    let column = results.units[&column].distillation_column.as_ref().unwrap();
    assert_eq!(column.packed_height_m, Some(1.6));
    assert_eq!(column.stage_temperatures_k.len(), 6);
    h.get_by_label("FEL shell inside diameter");
    h.get_by_label("FEL straight shell height");
    h.get_by_label("Stage 1 temperature");
    h.get_by_label("Reboiler duty (+ supplied)");
}

#[test]
fn distillation_form_offers_condenser_pressure_drop_and_specification_choices() {
    use flowsheet_core::units::{
        ColumnSpec,
        columns::{
            BottomSpecification, ColumnPressureDrop, DistillationColumnSpec, DistillationCondenser,
            TopSpecification,
        },
    };
    use flowsheet_project::{CubicVariantChoice, PackageSelection};

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["ethane".into(), "propane".into()],
        "rigorous distillation specification form test",
    ));
    let column = ed.add_unit_at(UnitKind::DistillationColumn, egui::pos2(220.0, 150.0));
    ed.selection = Some(Selection::Unit(column));
    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_label("Vapor side draws");
    h.get_by_label("Condenser pressure drop");
    h.get_by_label("Drop per stage");
    h.get_by_label("Partial (vapor and liquid)")
        .click_accesskit();
    h.run();
    h.get_by_label("Liquid distillate");
    h.get_by_label("Whole column").click_accesskit();
    h.run();
    h.get_by_label("Drop first tray to reboiler");
    h.get_by_label("Condenser duty").click_accesskit();
    h.run();
    h.get_by_label("Condenser duty (removed)");
    h.get_by_label("Bottoms purity").click_accesskit();
    h.run();
    h.get_by_label("Bottoms mole fraction component");
    h.get_by_label("Bottoms mole fraction");
    let spec = |h: &Harness<FlowsheetApp>| match &h.state().editor().fs.unit(column).unwrap().spec {
        UnitSpec::Columns(ColumnSpec::Distillation(s)) => s.clone(),
        other => panic!("{other:?}"),
    };
    let s: DistillationColumnSpec = spec(&h);
    assert_eq!(
        s.condenser,
        DistillationCondenser::PartialVaporLiquid {
            liquid_distillate_mol_s: None
        }
    );
    assert_eq!(s.pressure_drop, ColumnPressureDrop::Column(0.0));
    assert_eq!(s.top, TopSpecification::CondenserDuty(None));
    assert!(matches!(s.bottom, BottomSpecification::BottomsPurity(_)));
    // The partial vapor-liquid condenser adds the liquid distillate port.
    let ports = h.state().editor().fs.unit(column).unwrap().ports();
    assert_eq!(ports.last().unwrap().label(), "liquid distillate");
    h.get_by_label("Reboiler duty").click_accesskit();
    h.run();
    h.get_by_label("Reboiler duty (supplied)");
    assert_eq!(spec(&h).bottom, BottomSpecification::ReboilerDuty(None));
    h.get_by_label("Distillate rate").click_accesskit();
    h.run();
    h.get_by_label("Bottoms rate").click_accesskit();
    h.run();
    h.get_by_label_contains("Distillate rate and Bottoms rate both fix the product split.");
    h.get_by_label_contains("Choose Reflux ratio for the top specification");
}

#[test]
fn typed_column_stages_validate_before_committing() {
    for theme in engineering_desktop_style::theme::ThemePreset::ALL {
        check_column_stage_drafts(theme);
    }
}

fn check_column_stage_drafts(theme: engineering_desktop_style::theme::ThemePreset) {
    use egui::accesskit::Role;
    use flowsheet_core::units::{
        ColumnSpec,
        columns::{ColumnInternals, DistillationColumnSpec, LiquidSideDraw},
    };

    let mut app = FlowsheetApp::with_demonstration();
    let ed = app.editor_mut();
    let column = ed.add_unit_at(UnitKind::DistillationColumn, egui::pos2(220.0, 150.0));
    ed.select(Some(Selection::Unit(column)));
    ed.fs.set_spec(
        column,
        UnitSpec::Columns(ColumnSpec::Distillation(DistillationColumnSpec {
            internals: ColumnInternals::Trays(8),
            feed_stages: vec![5],
            side_draws: 1,
            liquid_draws: vec![LiquidSideDraw {
                stage: 9,
                ..Default::default()
            }],
            ..Default::default()
        })),
    );
    let storage = LayoutStorage(BTreeMap::from([(
        "desktop_theme_v1".into(),
        format!("{theme:?}"),
    )]));
    let mut h = harness(
        app.with_saved_workspace_layout(Some(&storage)),
        theme.base(),
    );
    h.get_by_label("Jump to Stages").click_accesskit();
    h.run();
    let applied = |h: &Harness<FlowsheetApp>| {
        let UnitSpec::Columns(ColumnSpec::Distillation(spec)) =
            &h.state().editor().fs.unit(column).unwrap().spec
        else {
            panic!("expected distillation");
        };
        (spec.feed_stages[0], spec.liquid_draws[0].stage)
    };
    let type_value = |h: &mut Harness<FlowsheetApp>, field, text: &str| {
        h.get_by_role_and_label(Role::SpinButton, field).focus();
        h.run();
        key_with_modifiers(h, Key::A, Modifiers::COMMAND);
        h.event(Event::Text(text.into()));
        h.run();
    };
    for text in ["99", "5.5"] {
        type_value(&mut h, "Feed 1 stage", text);
        key(&mut h, Key::Enter);
        h.get_by_label("Enter a whole-number stage from 2 to 10.");
        assert_eq!(applied(&h), (5, 9));
    }
    type_value(&mut h, "Draw 1 stage", "10");
    key(&mut h, Key::Enter);
    h.get_by_label("Enter a whole-number stage from 2 to 9.");
    assert_eq!(applied(&h), (5, 9));
    key(&mut h, Key::ArrowUp);
    assert_eq!(applied(&h), (5, 9));
    key(&mut h, Key::Escape);

    type_value(&mut h, "Feed 1 stage", "6");
    assert_eq!(applied(&h), (5, 9));
    key(&mut h, Key::Enter);
    assert_eq!(applied(&h), (6, 9));
    key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
    assert_eq!(applied(&h), (5, 9));

    let start = h
        .get_by_role_and_label(Role::SpinButton, "Feed 1 stage")
        .rect()
        .center();
    h.event(Event::PointerMoved(start));
    press(&mut h, start, true);
    h.step();
    let end = start - vec2(0.0, 170.0);
    h.event(Event::PointerMoved(end));
    h.step();
    press(&mut h, end, false);
    h.run();
    assert_eq!(applied(&h), (10, 9));
}

#[test]
fn distillation_stage_rows_show_the_current_internals_and_keep_invalid_values() {
    use egui::accesskit::Role;
    use flowsheet_core::units::{
        ColumnSpec,
        columns::{ColumnInternals, DistillationColumnSpec, LiquidSideDraw, VaporSideDraw},
    };

    let mut app = FlowsheetApp::with_demonstration();
    let ed = app.editor_mut();
    let column = ed.add_unit_at(UnitKind::DistillationColumn, egui::pos2(220.0, 150.0));
    ed.select(Some(Selection::Unit(column)));
    ed.fs.set_spec(
        column,
        UnitSpec::Columns(ColumnSpec::Distillation(DistillationColumnSpec {
            internals: ColumnInternals::Trays(8),
            feed_stages: vec![10],
            side_draws: 1,
            liquid_draws: vec![LiquidSideDraw {
                stage: 9,
                ..Default::default()
            }],
            vapor_side_draws: 1,
            vapor_draws: vec![VaporSideDraw {
                stage: 9,
                ..Default::default()
            }],
            ..Default::default()
        })),
    );
    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_label("Jump to Stages").click_accesskit();
    h.run();
    h.get_by_label("Allowed stages 2–10.");
    assert_eq!(h.get_all_by_label("Allowed stages 2–9.").count(), 2);

    h.get_by_role_and_label(Role::SpinButton, "Internal trays")
        .set_value_accesskit(7.0);
    h.run();
    h.get_by_label("Feed 1 stage is 10. Use stages 2–9.");
    h.get_by_label("Draw 1 stage is 9. Use stages 2–8.");
    h.get_by_label("Vapor draw 1 stage is 9. Use stages 2–8.");

    h.get_by_label("Packed bed (HETP)").click_accesskit();
    h.run();
    h.get_by_label_contains("Stage ranges are unavailable.");
    h.get_by_label_contains("packed section: HETP");
    let UnitSpec::Columns(ColumnSpec::Distillation(spec)) =
        &h.state().editor().fs.unit(column).unwrap().spec
    else {
        panic!("expected distillation");
    };
    assert_eq!(spec.feed_stages, [10]);
    assert_eq!(spec.liquid_draws[0].stage, 9);
    assert_eq!(spec.vapor_draws[0].stage, 9);
}

#[test]
fn petroleum_fractionator_form_offers_steam_and_volume_products() {
    use flowsheet_core::units::{
        ColumnSpec,
        columns::{DrawRate, FractionatorBottom, PetroleumFractionatorSpec},
    };
    use flowsheet_project::{CubicVariantChoice, PackageSelection};

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["ethane".into(), "propane".into()],
        "petroleum fractionator form test",
    ));
    let column = ed.add_unit_at(UnitKind::PetroleumFractionator, egui::pos2(220.0, 150.0));
    let mut spec = PetroleumFractionatorSpec {
        side_draws: 2,
        ..Default::default()
    };
    spec.products.push(Default::default());
    spec.products
        .push(flowsheet_core::units::columns::SideProduct {
            stage: 5,
            rate: DrawRate::StandardLiquidVolume(None),
        });
    ed.fs
        .try_set_spec(
            column,
            UnitSpec::Columns(ColumnSpec::PetroleumFractionator(spec)),
        )
        .unwrap();
    ed.selection = Some(Selection::Unit(column));
    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_label("Side products");
    h.get_by_label("Product 1 molar flow");
    h.get_by_label("Product 2 volume flow");
    h.get_by_label("Stripping steam (no reboiler)")
        .scroll_to_me();
    h.run();
    h.get_by_label("Stripping steam (no reboiler)")
        .click_accesskit();
    h.run();
    let unit = h.state().editor().fs.unit(column).unwrap();
    let UnitSpec::Columns(ColumnSpec::PetroleumFractionator(s)) = &unit.spec else {
        panic!("{:?}", unit.spec)
    };
    assert_eq!(s.bottom, FractionatorBottom::StrippingSteam);
    assert_eq!(s.products[1].rate, DrawRate::StandardLiquidVolume(None));
    assert_eq!(unit.ports().last().unwrap().label(), "stripping steam");
}

#[test]
fn petroleum_fractionator_form_offers_side_product_curve_specs() {
    use flowsheet_core::units::{
        ColumnSpec,
        columns::{CurveBasis, CutPoint, DrawRate, GapOverlap, PetroleumFractionatorSpec},
    };
    use flowsheet_project::{CubicVariantChoice, PackageSelection};

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["ethane".into(), "propane".into()],
        "petroleum fractionator cut-point form test",
    ));
    let column = ed.add_unit_at(UnitKind::PetroleumFractionator, egui::pos2(220.0, 150.0));
    ed.fs
        .try_set_spec(
            column,
            UnitSpec::Columns(ColumnSpec::PetroleumFractionator(
                PetroleumFractionatorSpec {
                    side_draws: 1,
                    ..Default::default()
                },
            )),
        )
        .unwrap();
    ed.selection = Some(Selection::Unit(column));
    let mut h = harness(app, egui::Theme::Dark);
    let rate = |h: &egui_kittest::Harness<'_, FlowsheetApp>| {
        let unit = h.state().editor().fs.unit(column).unwrap();
        let UnitSpec::Columns(ColumnSpec::PetroleumFractionator(s)) = &unit.spec else {
            panic!("{:?}", unit.spec)
        };
        s.products[0].rate
    };
    h.get_by_label("Cut point (TBP / D86)").scroll_to_me();
    h.run();
    h.get_by_label("Cut point (TBP / D86)").click_accesskit();
    h.run();
    assert_eq!(rate(&h), DrawRate::CutPoint(CutPoint::default()));
    h.get_by_label("Product 1 cut-point temperature");
    h.get_by_label("Product 1 volume distilled");
    h.get_by_label("ASTM D86 (from TBP)").scroll_to_me();
    h.run();
    h.get_by_label("ASTM D86 (from TBP)").click_accesskit();
    h.run();
    let DrawRate::CutPoint(cut) = rate(&h) else {
        panic!("{:?}", rate(&h))
    };
    assert_eq!(cut.basis, CurveBasis::AstmD86);
    assert_eq!(cut.volume_percent, 95.0);
    assert_eq!(cut.temperature_k, None);

    let gap_option = "5–95% gap / overlap (TBP / D86)";
    h.get_by_label(gap_option).scroll_to_me();
    h.run();
    h.get_by_label(gap_option).click_accesskit();
    h.run();
    assert_eq!(rate(&h), DrawRate::GapOverlap(GapOverlap::default()));
    h.get_by_label("Product 1 comparison product");
    h.get_by_label("Product 1 gap / overlap");

    let light_end_option = "Include ethane and propane in TBP";
    h.get_by_label(light_end_option).scroll_to_me();
    h.run();
    h.get_by_label(light_end_option).click_accesskit();
    h.run();
    let unit = h.state().editor().fs.unit(column).unwrap();
    let UnitSpec::Columns(ColumnSpec::PetroleumFractionator(spec)) = &unit.spec else {
        panic!("{:?}", unit.spec)
    };
    assert!(spec.include_light_ends);
    assert_eq!(
        spec.products[0].rate,
        DrawRate::GapOverlap(GapOverlap::default())
    );
}

#[test]
fn petroleum_fractionator_form_offers_end_product_cut_points() {
    use flowsheet_core::units::{
        ColumnSpec,
        columns::{CutPoint, FractionatorBottom, FractionatorTop, TopSpecification},
    };

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    let column = ed.add_unit_at(UnitKind::PetroleumFractionator, egui::pos2(220.0, 150.0));
    ed.selection = Some(Selection::Unit(column));
    let mut h = harness(app, egui::Theme::Dark);

    for label in [
        "Distillate cut point (TBP / D86)",
        "Bottoms cut point (TBP / D86)",
    ] {
        h.get_by_label(label).scroll_to_me();
        h.run();
        h.get_by_label(label).click_accesskit();
        h.run();
    }
    for product in ["Distillate", "Bottoms"] {
        h.get_by_label(&format!("{product} volume distilled"));
        h.get_by_label(&format!("{product} cut-point temperature"));
    }
    h.get_by_label("Distillate reflux flow estimate");
    h.get_by_label("Bottoms flow estimate");
    let unit = h.state().editor().fs.unit(column).unwrap();
    let UnitSpec::Columns(ColumnSpec::PetroleumFractionator(spec)) = &unit.spec else {
        panic!("{:?}", unit.spec)
    };
    assert_eq!(
        spec.top,
        FractionatorTop::DistillateCutPoint(CutPoint::default())
    );
    assert_eq!(
        spec.bottom,
        FractionatorBottom::ReboilerCutPoint(CutPoint::default())
    );
    assert_eq!(unit.ports().last().unwrap().label(), "reboiler duty");

    for (caption, name) in [
        (
            "Distillate reflux flow estimate",
            "distillate reflux flow estimate",
        ),
        ("Bottoms flow estimate", "bottoms flow estimate"),
    ] {
        h.get_by_label(&format!("Enter {name}")).focus();
        h.run();
        key(&mut h, Key::Enter);
        h.get_by_role_and_label(egui::accesskit::Role::SpinButton, caption);
        h.get_by_label(&format!("Clear {name}")).focus();
        h.run();
        key(&mut h, Key::Enter);
    }

    h.get_by_label("Distillate rate").scroll_to_me();
    h.run();
    h.get_by_label("Distillate rate").click_accesskit();
    h.run();
    h.get_by_label("Bottoms reflux flow estimate");
    assert!(
        h.query_by_label("Distillate cut-point temperature")
            .is_none()
    );
    h.get_by_label("Stripping steam (no reboiler)")
        .scroll_to_me();
    h.run();
    h.get_by_label("Stripping steam (no reboiler)")
        .click_accesskit();
    h.run();
    assert!(h.query_by_label("Bottoms cut point (TBP / D86)").is_none());
    let unit = h.state().editor().fs.unit(column).unwrap();
    let UnitSpec::Columns(ColumnSpec::PetroleumFractionator(spec)) = &unit.spec else {
        panic!("{:?}", unit.spec)
    };
    assert_eq!(spec.top, TopSpecification::DistillateRate(None).into());
    assert_eq!(spec.bottom, FractionatorBottom::StrippingSteam);
    assert_eq!(unit.ports().last().unwrap().label(), "stripping steam");
}

#[test]
fn petroleum_fractionator_form_edits_pump_arounds_and_side_strippers() {
    use flowsheet_core::units::{
        ColumnSpec,
        columns::{
            PetroleumFractionatorSpec, PumpAround, PumpAroundCooling, SideStripper,
            SideStripperBottom,
        },
    };
    use flowsheet_project::{CubicVariantChoice, PackageSelection};

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["ethane".into(), "propane".into()],
        "petroleum side sections form test",
    ));
    let column = ed.add_unit_at(UnitKind::PetroleumFractionator, egui::pos2(220.0, 150.0));
    let spec = PetroleumFractionatorSpec {
        side_draws: 2,
        pump_arounds: vec![PumpAround::default()],
        side_strippers: vec![SideStripper::default()],
        ..Default::default()
    };
    ed.fs
        .try_set_spec(
            column,
            UnitSpec::Columns(ColumnSpec::PetroleumFractionator(spec)),
        )
        .unwrap();
    ed.selection = Some(Selection::Unit(column));
    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_label("Pump-arounds");
    h.get_by_label("Pump-around 1 draw stage");
    h.get_by_label("Pump-around 1 return temperature");
    h.get_by_label("Side strippers");
    h.get_by_label("Stripper 1 stages");
    h.get_by_label("Stripper 1 vapor return stage");
    h.get_by_label("Reboiler (boilup ratio)").scroll_to_me();
    h.run();
    h.get_by_label("Reboiler (boilup ratio)").click_accesskit();
    h.run();
    h.get_by_label("Stripper 1 boilup ratio");
    h.get_by_label("Duty removed").scroll_to_me();
    h.run();
    h.get_by_label("Duty removed").click_accesskit();
    h.run();
    h.get_by_label("Pump-around 1 duty (removed)");
    let unit = h.state().editor().fs.unit(column).unwrap();
    let UnitSpec::Columns(ColumnSpec::PetroleumFractionator(s)) = &unit.spec else {
        panic!("{:?}", unit.spec)
    };
    assert_eq!(s.pump_arounds[0].cooling, PumpAroundCooling::Duty(None));
    assert_eq!(
        s.side_strippers[0].bottom,
        SideStripperBottom::BoilupRatio(None)
    );
    let labels: Vec<String> = unit.ports().iter().map(|p| p.label()).collect();
    assert_eq!(
        &labels[labels.len() - 2..],
        ["pump-around duty 1", "stripper reboiler duty 1"]
    );
}

#[test]
fn absorber_runs_from_the_desktop_and_displays_contact_stages() {
    use flowsheet_core::units::{
        ColumnSpec,
        columns::{AbsorberSpec, ColumnInternals},
    };
    use flowsheet_project::{CubicVariantChoice, PackageSelection};

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["ethane".into(), "propane".into()],
        "absorber UI test",
    ));
    let column = ed.add_unit_at(UnitKind::Absorber, egui::pos2(220.0, 150.0));
    ed.fs.set_spec(
        column,
        UnitSpec::Columns(ColumnSpec::Absorber(AbsorberSpec {
            pressure_pa: Some(2.0e6),
            internals: ColumnInternals::Trays(4),
            ..Default::default()
        })),
    );
    for (port, temperature, pressure, flow, z_ethane) in
        [(0, 315.0, 2.2e6, 70.0, 0.65), (1, 260.0, 2.0e6, 55.0, 0.18)]
    {
        let y = 100.0 + 110.0 * port as f32;
        let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(40.0, y));
        let product = ed.add_unit_at(UnitKind::Product, egui::pos2(420.0, y));
        ed.fs.set_spec(
            feed,
            UnitSpec::Feed {
                temperature_k: Some(temperature),
                pressure_pa: Some(pressure),
                molar_flow_mol_s: Some(flow),
            },
        );
        ed.feeds.insert(feed, vec![z_ethane, 1.0 - z_ethane]);
        ed.fs
            .connect(PortRef::new(feed, 0), PortRef::new(column, port))
            .unwrap();
        ed.fs
            .connect(PortRef::new(column, port + 2), PortRef::new(product, 0))
            .unwrap();
    }
    ed.selection = Some(Selection::Unit(column));
    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_label("Column pressure");
    h.get_by_label("Internal trays");
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    let result = &h.state().editor().results.as_ref().unwrap().units[&column];
    assert_eq!(
        result.absorber.as_ref().unwrap().stage_temperatures_k.len(),
        4
    );
    h.get_by_label("Stage 1 temperature");
    h.get_by_label("Stage 4 temperature");
}

#[test]
fn rate_based_absorber_form_and_segment_results() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use flowsheet_core::units::{
        ColumnSpec,
        columns::{
            AbsorberSpec, ColumnInternals,
            packing::{
                PackedCalculation, PackedSectionBasis, PackedSectionSpec, RateBasedSpec,
                StageRounding,
            },
            packing_data::{MassTransferCorrelation, Packing},
        },
    };
    use flowsheet_project::{CubicVariantChoice, PackageSelection};

    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(PackageSelection::zero_interactions(
        CubicVariantChoice::PengRobinson,
        vec!["nitrogen".into(), "methanol".into(), "water".into()],
        "rate-based absorber UI test",
    ));
    let column = ed.add_unit_at(UnitKind::Absorber, egui::pos2(220.0, 150.0));
    ed.fs.set_spec(
        column,
        UnitSpec::Columns(ColumnSpec::Absorber(AbsorberSpec {
            pressure_pa: Some(2.5e5),
            internals: ColumnInternals::Packed(PackedSectionSpec {
                packing: None,
                hetp_m: None,
                basis: PackedSectionBasis::PackedHeight {
                    height_m: Some(2.0),
                    rounding: StageRounding::Nearest,
                },
            }),
            calculation: PackedCalculation::RateBased(RateBasedSpec {
                diameter_m: Some(0.4),
                segments: 3,
                packing: Packing::MetalPallRing50,
                critical_surface_tension_n_m: Some(0.075),
                gas_transport_neglected: vec!["methanol".into(), "water".into()],
                liquid_transport_neglected: vec!["nitrogen".into()],
                ..Default::default()
            }),
        })),
    );
    for (port, temperature, pressure, flow, z) in [
        (0, 298.0, 2.6e5, 15.0, vec![0.995, 0.005, 0.0]),
        (1, 288.0, 2.7e5, 30.0, vec![0.0, 0.0, 1.0]),
    ] {
        let y = 100.0 + 110.0 * port as f32;
        let feed = ed.add_unit_at(UnitKind::Feed, egui::pos2(40.0, y));
        let product = ed.add_unit_at(UnitKind::Product, egui::pos2(420.0, y));
        ed.fs.set_spec(
            feed,
            UnitSpec::Feed {
                temperature_k: Some(temperature),
                pressure_pa: Some(pressure),
                molar_flow_mol_s: Some(flow),
            },
        );
        ed.feeds.insert(feed, z);
        ed.fs
            .connect(PortRef::new(feed, 0), PortRef::new(column, port))
            .unwrap();
        ed.fs
            .connect(PortRef::new(column, port + 2), PortRef::new(product, 0))
            .unwrap();
    }
    ed.selection = Some(Selection::Unit(column));
    let mut h = harness(app, egui::Theme::Dark);
    h.get_by_label("Column diameter");
    h.get_by_label("Geometry and internals");
    h.get_by_label("Calculation methods");
    h.get_by_label("Operating limits and transport");
    h.get_by_label("Browse local catalog").click();
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::Dialog, "Local internals catalog");
    h.get_by_label("Close").click();
    h.run();
    h.get_by_label("Browse packings").click();
    h.run();
    h.get_by_label("Structured").click();
    h.run();
    h.get_by_label("Mellapak 250Y");
    h.get_by_label("Use packing").click();
    h.run();
    h.get_by_label("Rocha–Bravo–Fair films and area (experimental)");
    h.get_by_label("Rocha–Bravo–Fair flood point (experimental)");
    h.get_by_label("Billet–Schultes pre-loading drop (experimental)");
    h.get_by_role_and_label(
        egui::accesskit::Role::TextInput,
        "Packing contact angle (degrees)",
    )
    .focus();
    h.run();
    h.event(Event::Text("55".into()));
    h.run();
    let UnitSpec::Columns(ColumnSpec::Absorber(spec)) =
        &h.state().editor().fs.unit(column).unwrap().spec
    else {
        panic!("expected absorber spec");
    };
    let PackedCalculation::RateBased(rate) = &spec.calculation else {
        panic!("expected rate-based calculation");
    };
    assert_eq!(rate.packing, Packing::Mellapak250Y);
    assert_eq!(
        rate.correlation,
        MassTransferCorrelation::RochaBravoFair1996
    );
    assert_eq!(rate.packing_contact_angle_deg, Some(55.0));
    h.get_by_label("Browse packings").click();
    h.run();
    h.get_by_label("Random").click();
    h.run();
    h.get_by_label("Pall rings, metal, 25 mm").click();
    h.run();
    h.get_by_label("Use packing").click();
    h.run();
    let UnitSpec::Columns(ColumnSpec::Absorber(spec)) =
        &h.state().editor().fs.unit(column).unwrap().spec
    else {
        panic!("expected absorber spec");
    };
    let PackedCalculation::RateBased(rate) = &spec.calculation else {
        panic!("expected rate-based calculation");
    };
    assert_eq!(rate.packing, Packing::MetalPallRing25);
    h.get_by_label("Browse packings").click();
    h.run();
    h.get_by_label("Pall rings, metal, 50 mm").click();
    h.run();
    h.get_by_label("Use packing").click();
    h.run();
    h.get_by_label("Segments");
    h.get_by_label("Pressure profile");
    h.get_by_label("Interfacial area factor");
    h.get_by_label("Onda films with Billet-Schultes area (experimental)")
        .click_accesskit();
    h.run();
    h.get_by_label("Pre-loading area. Limited to 70% of the selected flood capacity.");
    h.get_by_label("Billet-Schultes films and area (experimental)")
        .click_accesskit();
    h.run();
    let UnitSpec::Columns(ColumnSpec::Absorber(spec)) =
        &h.state().editor().fs.unit(column).unwrap().spec
    else {
        panic!("expected absorber spec");
    };
    let PackedCalculation::RateBased(rate) = &spec.calculation else {
        panic!("expected rate-based calculation");
    };
    assert_eq!(
        rate.correlation,
        flowsheet_core::units::columns::packing_data::MassTransferCorrelation::BilletSchultes1999
    );
    h.get_by_label("Onda (1968)").click_accesskit();
    h.run();
    h.get_by_label("Packing critical surface tension (N/m)");
    h.get_by_label("Clear packing critical surface tension")
        .click_accesskit();
    h.run();
    h.get_by_label("Enter packing critical surface tension");
    key_with_modifiers(&mut h, Key::Z, Modifiers::COMMAND);
    h.run();
    h.get_by_label("Clear packing critical surface tension");
    h.get_by_label("Stichlmair (1989)").click_accesskit();
    h.run();
    h.get_by_label("Stichlmair flood point (1989)")
        .click_accesskit();
    h.run();
    h.get_by_label("Coupled bed pressure drop")
        .click_accesskit();
    h.run();
    h.get_by_label("Bed top pressure");
    key(&mut h, Key::F5);
    finish_solve(&mut h);
    let result = &h.state().editor().results.as_ref().unwrap().units[&column];
    let rate = result
        .absorber
        .as_ref()
        .unwrap()
        .rate_based
        .as_ref()
        .unwrap();
    assert_eq!(rate.liquid_temperatures_k.len(), 3);
    assert!(rate.pressure_drop_coupled);
    assert!(rate.max_flooding_fraction > 0.0 && rate.max_flooding_fraction < 1.0);
    h.get_by_label("Pressure drop (coupled)");
    h.get_by_label("Segment 3 bottom pressure");
    h.get_by_label("Max. fraction of flood");
    h.get_by_label("Bed drop / top pressure");
    h.get_by_label("Segment 3 liquid holdup");
    h.get_by_label("Segment 3 T vapor / interface / liquid");
    h.get_by_label("Vendor or measured rating")
        .click_accesskit();
    h.run();
    h.get_by_label("Vendor-rated capacity").click_accesskit();
    h.run();
    h.get_by_label("Bed pressure drop");
    h.get_by_label("Rated gas flow at flooding");
    h.get_by_label("Rate-based sieve trays (experimental)")
        .click_accesskit();
    h.run();
    h.get_by_label("Active bubbling area");
    h.get_by_label("Flood active-area vapor velocity");
    assert_eq!(h.get_all_by_label("m/s").count(), 2);
    let required = h
        .get_all_by_role(Role::SpinButton)
        .filter(|node| {
            node.accesskit_node()
                .data()
                .description()
                .is_some_and(|description| description.starts_with("Required"))
        })
        .count();
    assert!(required >= 10);
    h.get_by_label("Coupled tray pressure drop")
        .click_accesskit();
    h.run();
    h.get_by_label("Top tray pressure");
}

#[test]
fn subflowsheet_block_settings_and_report_work_through_accesskit() {
    use egui::accesskit::Role;
    use egui_kittest::SnapshotResults;
    use engineering_desktop_style::theme::ThemePreset;

    let mut snapshots = SnapshotResults::new();
    for (preset, snapshot) in [
        (
            ThemePreset::LightClassic,
            Some("subflowsheet_solve_settings_light"),
        ),
        (
            ThemePreset::DarkClassic,
            Some("subflowsheet_solve_settings_dark"),
        ),
        (ThemePreset::Blueprint, None),
        (ThemePreset::DraftingPaper, None),
        (ThemePreset::HighContrast, None),
    ] {
        let storage = LayoutStorage(BTreeMap::from([(
            "desktop_theme_v1".into(),
            format!("{preset:?}"),
        )]));
        let app =
            FlowsheetApp::with_recycle_demonstration().with_saved_workspace_layout(Some(&storage));
        let mut h = harness_at_size(app, preset.base(), egui::vec2(1024.0, 700.0));
        select_all_on_canvas(&mut h);
        open_menu_path(&mut h, &["Flowsheet"]);
        h.get_by_role_and_label(Role::MenuItem, "Create sub-flowsheet")
            .click_accesskit();
        h.run();

        open_menu_path(&mut h, &["Flowsheet"]);
        h.get_by_role_and_label(Role::MenuItem, "Sub-flowsheet solve settings…")
            .click_accesskit();
        h.run();
        let dialog = h.get_by_role_and_label(Role::Dialog, "Sub-flowsheet solve settings");
        let checkbox = dialog.get_by_role_and_label(Role::CheckBox, "Solve as block");
        assert!(checkbox.is_focused());
        key(&mut h, Key::Space);
        h.get_by_role_and_label(Role::TextInput, "Tolerance");
        h.get_by_role_and_label(Role::SpinButton, "Iteration limit");
        h.get_by_role_and_label(Role::ComboBox, "Method")
            .click_accesskit();
        h.run();
        h.get_by_label("Broyden").click_accesskit();
        h.run();
        h.get_by_role_and_label(Role::Button, "Apply")
            .click_accesskit();
        h.run();
        key(&mut h, Key::F5);
        finish_solve(&mut h);
        let results = h.state_mut().editor_mut().results.as_mut().unwrap();
        assert!(results.block_recycles.contains_key(&1));
        results.solved_at_unix_s = 1_794_150_131;
        h.get_by_label_contains("Messages, ").click();
        h.run();
        h.get_by_label_contains("SF-01 · Block converged");
        let tear = h
            .state()
            .editor()
            .fs
            .streams()
            .find(|s| s.name == "recycle")
            .unwrap()
            .id;
        h.get_by_role_and_label(Role::Link, &format!("Locate tear stream {tear} · recycle"));
        h.get_by_label("Residual history").click_accesskit();
        h.run();
        h.get_by_label_contains("Pass 1");

        h.get_by_role_and_label(Role::Pane, "Flowsheet canvas")
            .focus();
        h.run();
        key_with_modifiers(&mut h, Key::F10, Modifiers::SHIFT);
        h.get_by_role_and_label(Role::MenuItem, "Sub-flowsheet solve settings…")
            .click_accesskit();
        h.run();
        let dialog = h.get_by_role_and_label(Role::Dialog, "Sub-flowsheet solve settings");
        dialog.get_by_label("Block convergence");
        dialog.get_by_label_contains("Requested method Broyden");
        if let Some(name) = snapshot {
            check_snapshot(&mut h, name);
            snapshots.extend_harness(&mut h);
        }
    }
    snapshots.unwrap();
}

#[test]
fn automatic_set_name_skips_surviving_names_after_deletion() {
    use flowsheet_core::ReactionKind;
    let mut app = FlowsheetApp::with_demonstration();
    let ed = app.editor_mut();
    let mut library = ed.fs.reactions().clone();
    let first = library
        .add_set("Reaction set 1".into(), ReactionKind::Kinetic)
        .unwrap();
    library
        .add_set("Reaction set 2".into(), ReactionKind::Kinetic)
        .unwrap();
    library.remove_set(first);
    ed.fs.set_reactions(library);
    let mut h = harness(app, egui::Theme::Light);
    h.get_by_role_and_label(egui::accesskit::Role::Tab, "Properties")
        .click();
    h.run();
    select_property_section(&mut h, "Reactions");
    for button in ["New reaction set", "Create set"] {
        h.get_by_label(button).click_accesskit();
        h.run();
    }
    let names = h
        .state()
        .editor()
        .fs
        .reactions()
        .sets()
        .values()
        .map(|s| &s.name)
        .collect::<Vec<_>>();
    assert_eq!(names.len(), 2);
    assert_ne!(names[0], names[1]);
}

#[test]
fn required_k0_accepts_only_explicit_decimal_comma_entries() {
    use egui::accesskit::Role;
    use flowsheet_core::{RateLaw, ReactionDefinition};

    let mut h = kinetic_editor(egui::Theme::Light, None, true);
    open_units_preferences(&mut h);
    choose_preference(&mut h, "Decimal separator", "Comma (,)");
    h.get_by_label("Close").click_accesskit();
    h.run();
    for (index, label) in ["forward k0", "reverse k0", "k0"].into_iter().enumerate() {
        if index == 2 {
            h.get_by_role_and_label(Role::RadioButton, "LHHW")
                .click_accesskit();
        } else {
            h.get_all_by_role_and_label(Role::Button, "Clear k0")
                .nth(index)
                .unwrap()
                .click_accesskit();
        }
        h.run();
        let before = h.state().editor().fs.reactions().clone();
        for action in [Key::Escape, Key::Tab, Key::Enter] {
            h.get_by_role_and_label(Role::Button, &format!("Enter {label}"))
                .click_accesskit();
            h.run();
            assert!(h.get_by_role_and_label(Role::TextInput, label).is_focused());
            assert_eq!(h.state().editor().fs.reactions(), &before);
            if action == Key::Enter {
                h.event(Event::Text("2,5e-3".into()));
                h.run();
                assert_eq!(h.state().editor().fs.reactions(), &before);
            }
            key(&mut h, action);
            if action != Key::Enter {
                assert_eq!(h.state().editor().fs.reactions(), &before);
                assert!(!h.state().editor().is_solving());
            }
        }
        let ed = h.state_mut().editor_mut();
        let ReactionDefinition::Kinetic(r) = &ed
            .fs
            .reactions()
            .reactions()
            .values()
            .next()
            .unwrap()
            .definition
        else {
            unreachable!()
        };
        let constant = match &r.rate {
            RateLaw::PowerLaw { forward, reverse } => {
                if index == 0 {
                    &forward.constant
                } else {
                    &reverse.as_ref().unwrap().constant
                }
            }
            RateLaw::Lhhw { kinetic, .. } => kinetic,
        };
        assert_eq!(constant.pre_exponential, Some(0.0025));
        assert!(ed.undo());
        assert_eq!(ed.fs.reactions(), &before);
        assert!(ed.redo());
        h.run();
    }
}

#[test]
fn capture_solvent_requires_a_decision_on_carriers_and_undo_restores_feed() {
    use egui_kittest::kittest::NodeT;
    use flowsheet_project::{PackageChoice, PackageSelection};
    let roster = [
        "oxygen",
        "monoethanolamine",
        "nitrogen",
        "carbon-dioxide",
        "water",
    ];
    let mut app = FlowsheetApp::default();
    let ed = app.editor_mut();
    ed.new_project(PackageSelection::default_for(
        PackageChoice::ReactiveMea,
        roster.map(String::from).into(),
        "Test",
    ));
    let feed = ed.add_unit_at(UnitKind::Feed, egui::Pos2::ZERO);
    ed.feeds.insert(feed, vec![0.1, 0.1, 0.2, 0.02, 0.58]);
    let before = ed.to_project().unwrap();
    let fill = |h: &mut Harness<FlowsheetApp>| {
        h.get_by_label("Solvent composition helper").focus();
        h.run();
        key(h, Key::Enter);
        enter_analysis_text(h, "Unloaded MEA (wt%)", "30");
        enter_analysis_text(h, "CO₂ loading (mol CO₂/mol MEA)", "0.2");
        enter_analysis_text(h, "Total molar flow (kmol/h)", "36");
    };
    let mut h = harness(app, egui::Theme::Dark);
    fill(&mut h);
    assert!(
        h.get_by_label("Apply solvent composition")
            .accesskit_node()
            .is_disabled()
    );
    h.get_by_label("Replace existing nitrogen and oxygen with zero")
        .click_accesskit();
    h.run();
    h.get_by_label("Apply solvent composition")
        .click_accesskit();
    h.run();
    let ed = h.state_mut().editor_mut();
    let x = &ed.feeds[&feed];
    assert_eq!([x[0], x[2]], [0.0; 2]);
    assert!((x[3] / x[1] - 0.2).abs() < 1e-14);
    assert!(matches!(
        ed.fs.unit(feed).unwrap().spec,
        flowsheet_core::UnitSpec::Feed {
            molar_flow_mol_s: Some(10.0),
            ..
        }
    ));
    assert!(ed.undo());
    assert_eq!(ed.feeds, before.feeds);
    assert_eq!(ed.fs.unit(feed), before.flowsheet.unit(feed));

    let mut h = property_analysis_harness(PackageChoice::ReactiveMea, &roster, egui::Theme::Light);
    fill(&mut h);
    h.get_by_label("Apply solvent composition")
        .click_accesskit();
    h.run();
    h.get_by_label_contains("Sum 100 mol%");
    for gas in ["nitrogen", "oxygen"] {
        let label = format!("{gas} mole fraction (mol%)");
        let field = h.get_by_role_and_label(egui::accesskit::Role::SpinButton, &label);
        assert_eq!(field.accesskit_node().data().numeric_value(), Some(0.0));
    }
}

#[test]
fn reactor_picker_distinguishes_legacy_sets_and_rename_keeps_the_assignment() {
    use egui::accesskit::Role;
    use flowsheet_core::ReactionKind;
    let (mut app, reactor) = reactor_flowsheet();
    let ed = app.editor_mut();
    let mut library = ed.fs.reactions().clone();
    let assigned = ed
        .fs
        .unit(reactor)
        .unwrap()
        .spec
        .reaction_set()
        .unwrap()
        .1
        .unwrap();
    let other = library
        .add_set("Combustion".into(), ReactionKind::Conversion)
        .unwrap();
    let blank = library
        .add_set("  ".into(), ReactionKind::Conversion)
        .unwrap();
    ed.fs.set_reactions(library);
    ed.select(Some(Selection::Unit(reactor)));
    let mut h = harness(app, egui::Theme::Light);
    h.get_by_label("Jump to Reactions").click_accesskit();
    h.run();
    h.get_by_role_and_label(Role::ComboBox, "Reaction set")
        .click_accesskit();
    h.run();
    for (name, id) in [
        ("Combustion", assigned),
        ("Combustion", other),
        ("Unnamed set", blank),
    ] {
        h.get_by_label(&format!("{name} (ID {})", id.0));
    }
    key(&mut h, Key::Escape);
    open_reaction_properties(&mut h);
    enter_analysis_text(&mut h, "Set name", "Renamed");
    let ed = h.state_mut().editor_mut();
    assert_eq!(ed.fs.reactions().sets()[&assigned].name, "Renamed");
    assert_eq!(
        ed.fs.unit(reactor).unwrap().spec.reaction_set().unwrap().1,
        Some(assigned)
    );
    assert!(ed.undo());
    assert_eq!(ed.fs.reactions().sets()[&assigned].name, "Combustion");
    assert_eq!(
        ed.fs.unit(reactor).unwrap().spec.reaction_set().unwrap().1,
        Some(assigned)
    );
}
