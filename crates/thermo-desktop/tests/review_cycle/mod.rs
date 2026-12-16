use std::ops::ControlFlow;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use eframe::egui::{self, Event, Key, Modifiers, accesskit::Role};
use egui_kittest::{Harness, kittest::Queryable};
use flowsheet_project::review::{ReviewAction, ReviewStore};
use flowsheet_project::review_package::{restore_package, write_review_package};
use flowsheet_project::revisions::RevisionStore;
use flowsheet_project::study_run::{RunCapture, list_runs};
use flowsheet_project::{PackageChoice, demonstration, solve_project};
use thermo_desktop::FlowsheetApp;

use super::{harness, key_with_modifiers, open_menu_path};

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("thermo-review-ui-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

fn open_review(window: &mut Harness<FlowsheetApp>) {
    open_menu_path(window, &["File"]);
    window
        .get_by_role_and_label(Role::MenuItem, "Revision history…")
        .click();
    window.run();
    button(window, "Review");
}

fn button(window: &mut Harness<FlowsheetApp>, label: &str) {
    window.get_by_role_and_label(Role::Button, label).click();
    window.run();
}

fn enter(window: &mut Harness<FlowsheetApp>, field: &str, value: &str) {
    let role = if field == "Creator" {
        Role::TextInput
    } else {
        Role::MultilineTextInput
    };
    window.get_by_role_and_label(role, field).click();
    window.run();
    key_with_modifiers(window, Key::A, Modifiers::COMMAND);
    window.event(Event::Text(value.into()));
    window.run();
}

#[test]
fn review_comment_drafts_follow_requests() {
    use egui_kittest::kittest::NodeT;
    let scratch = Scratch::new();
    let path = scratch.0.join("requests.flowsheet.json");
    let project = demonstration(PackageChoice::PengRobinson);
    project.save(&path).unwrap();
    let store = RevisionStore::for_project(&path).unwrap();
    let revision = store
        .save_revision(None, &project, "Author", "Initial design", None)
        .unwrap();
    let feedback = ReviewStore::new(&store);
    for actor in ["First engineer", "Second engineer"] {
        feedback
            .append(
                actor,
                ReviewAction::Request {
                    revision: revision.number,
                    snapshot: revision.snapshot.clone(),
                    message: "Check duty".into(),
                },
            )
            .unwrap();
    }
    let mut h = harness(FlowsheetApp::with_file(path), egui::Theme::Light);
    open_review(&mut h);
    button(&mut h, "New comment");
    let select = |h: &mut Harness<FlowsheetApp>, actor: &str| {
        h.get_by_role_and_label(Role::ComboBox, "Review request")
            .click();
        h.run();
        h.get_by_label_contains(actor).click();
        h.run();
    };
    let comment = |h: &Harness<FlowsheetApp>| {
        h.get_by_role_and_label(Role::MultilineTextInput, "Review comment")
            .accesskit_node()
            .data()
            .value()
            .unwrap_or_default()
            .to_owned()
    };
    enter(&mut h, "Creator", "Reviewer");
    enter(&mut h, "Review comment", "Second draft");
    select(&mut h, "First engineer");
    assert!(comment(&h).is_empty());
    enter(&mut h, "Review comment", "First draft");
    select(&mut h, "Second engineer");
    assert_eq!(comment(&h), "Second draft");
    button(&mut h, "Post comment");
    assert!(comment(&h).is_empty());
    select(&mut h, "First engineer");
    assert_eq!(comment(&h), "First draft");
    let events = feedback.events().unwrap();
    assert!(
        matches!(&events[2].action, ReviewAction::Comment {request_id, message, ..}
        if request_id == &events[1].id && message == "Second draft")
    );
}

#[test]
fn review_cycle_returns_feedback_from_a_package_and_closes_the_comment() {
    let scratch = Scratch::new();
    let project_path = scratch.0.join("author.flowsheet.json");
    let mut project = demonstration(PackageChoice::PengRobinson);
    project.save(&project_path).unwrap();
    let store = RevisionStore::for_project(&project_path).unwrap();
    let first = store
        .save_revision(None, &project, "Author", "Initial design", None)
        .unwrap();
    let unit = project.flowsheet.units().next().unwrap().id;
    project.flowsheet.rename_unit(unit, "Review feed");
    let second = store
        .save_revision(Some(first.number), &project, "Author", "Review", None)
        .unwrap();
    let package = project.package.prepare().unwrap();
    let run = RunCapture::flowsheet(&store, &project, &package).unwrap();
    let result = solve_project(&project, &package, |_| ControlFlow::Continue(()), 0).unwrap();
    run.complete_flowsheet(&result).unwrap();
    let recorded_run = list_runs(&store).unwrap().remove(0);
    let run_id = &recorded_run.id;
    store
        .issue_revision_with_run(
            Some(second.number),
            second.number,
            "Author",
            "Design review",
            Some(run_id),
        )
        .unwrap();

    let mut author = harness(
        FlowsheetApp::with_file(project_path.clone()),
        egui::Theme::Light,
    );
    open_review(&mut author);
    button(&mut author, "Request review…");
    enter(&mut author, "Creator", "Author");
    enter(
        &mut author,
        "Review instructions",
        "Check the cooling margin.",
    );
    button(&mut author, "Save request");
    author.get_by_label("Check the cooling margin.");
    drop(author);

    let archive = scratch.0.join("review.flowpack");
    write_review_package(&store, second.number, Some(first.number), &archive).unwrap();
    let copy = restore_package(&archive, &scratch.0.join("reviewer")).unwrap();
    let copy_store = RevisionStore::for_project(&copy).unwrap();
    assert!(copy_store.is_review_copy().unwrap());
    let mut review = harness(FlowsheetApp::with_file(copy), egui::Theme::Light);
    open_review(&mut review);
    review.get_by_label("Check the cooling margin.");
    button(&mut review, "New comment");
    enter(&mut review, "Creator", "Reviewer");
    enter(
        &mut review,
        "Review comment",
        "Confirm the condenser duty limit.",
    );
    button(&mut review, "Post comment");
    review.get_by_label("Review comments · 1 open");
    enter(&mut review, "Creator", "Reviewer");
    enter(&mut review, "Review comment", "Check flow.");
    button(&mut review, "Post comment");

    let feedback_file = scratch.0.join("feedback.flowfeedback");
    let reviewer_feedback = ReviewStore::new(&copy_store);
    reviewer_feedback
        .export_revision_feedback(second.number, &feedback_file)
        .unwrap();
    let feedback = ReviewStore::new(&store);
    assert_eq!(feedback.import_feedback(&feedback_file).unwrap(), 2);
    assert_eq!(feedback.import_feedback(&feedback_file).unwrap(), 0);

    let mut author = harness(FlowsheetApp::with_file(project_path), egui::Theme::Light);
    open_review(&mut author);
    author
        .get_by_label_contains("Open · Reviewer · Confirm the condenser duty limit.")
        .click();
    author.run();
    assert!(author.query_by_label("Reply or resolution note").is_none());
    button(&mut author, "Reply");
    button(&mut author, "New comment");
    author.get_by_role_and_label(Role::MultilineTextInput, "Review comment");
    button(&mut author, "Reply");
    enter(&mut author, "Creator", "Author");
    enter(
        &mut author,
        "Reply or resolution note",
        "Reviewed the limit against the cited run.",
    );
    author
        .get_by_role_and_label(Role::ComboBox, "Response run")
        .click();
    author.run();
    author
        .get_by_label_contains(" · Flowsheet solve · Completed")
        .click();
    author.run();
    let select_thread = |h: &mut Harness<FlowsheetApp>, message: &str| {
        h.get_by_label_contains(&format!("Open · Reviewer · {message}"))
            .click();
        h.run();
        button(h, "Reply");
    };
    let draft = |h: &Harness<FlowsheetApp>| {
        use egui_kittest::kittest::NodeT;
        h.get_by_role_and_label(Role::MultilineTextInput, "Reply or resolution note")
            .accesskit_node()
            .data()
            .value()
            .unwrap_or_default()
            .to_owned()
    };
    select_thread(&mut author, "Check flow.");
    assert!(draft(&author).is_empty());
    enter(&mut author, "Reply or resolution note", "Flow draft");
    select_thread(&mut author, "Confirm the condenser");
    assert_eq!(draft(&author), "Reviewed the limit against the cited run.");
    button(&mut author, "Post reply");
    assert!(draft(&author).is_empty());
    select_thread(&mut author, "Check flow.");
    assert_eq!(draft(&author), "Flow draft");

    let reply_file = scratch.0.join("reply.flowfeedback");
    feedback
        .export_revision_feedback(second.number, &reply_file)
        .unwrap();
    assert_eq!(reviewer_feedback.import_feedback(&reply_file).unwrap(), 1);
    button(&mut review, "Refresh review comments");
    review
        .get_by_label_contains("Open · Reviewer · Confirm the condenser")
        .click();
    review.run();
    review.get_by_label_contains("Reviewed the limit against the cited run.");
    button(&mut review, "Reply");
    enter(&mut review, "Creator", "Reviewer");
    enter(
        &mut review,
        "Reply or resolution note",
        "Reviewer confirmed closure.",
    );
    button(&mut review, "Resolve comment");
    let resolution_file = scratch.0.join("resolution.flowfeedback");
    reviewer_feedback
        .export_revision_feedback(second.number, &resolution_file)
        .unwrap();
    assert_eq!(feedback.import_feedback(&resolution_file).unwrap(), 1);
    button(&mut author, "Refresh review comments");
    author.get_by_label("Review comments · 1 open");
    author.get_by_label_contains("Resolved · Reviewer · Confirm the condenser duty limit.");
    let events = feedback.events().unwrap();
    assert_eq!(events.len(), 5);
    assert!(matches!(
        &events[3].action,
        ReviewAction::Reply { addressed_run: Some(id), comment_id, .. } if id == run_id && comment_id == &events[1].id
    ));
    assert!(matches!(
        events[4].action,
        ReviewAction::Resolve { resolved: true, .. }
    ));
    assert_eq!(
        store.history().unwrap().current_issue_revision(),
        Some(second.number)
    );

    author
        .get_by_label_contains("Resolved · Reviewer · Confirm the condenser")
        .click();
    author.run();
    button(&mut author, "Reply");
    author.get_by_role_and_label(Role::Button, "Reopen comment");
}
