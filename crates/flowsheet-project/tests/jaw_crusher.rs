use std::ops::ControlFlow;

use flowsheet_core::units::{
    SolidsSpec,
    solids::{CrusherSpec, JawCrusherRatingSpec},
};
use flowsheet_core::{DiagnosticKind, UnitSpec};
use flowsheet_project::{Project, ResultSet, SolveFailure, solve_project};

#[path = "support/jaw_crusher.rs"]
mod fixture;

fn solve(project: &Project) -> Result<ResultSet, SolveFailure> {
    solve_project(
        project,
        &project.package.prepare().unwrap(),
        |_| ControlFlow::Continue(()),
        123,
    )
}

#[test]
fn calibrated_crusher_rerates_held_out_settings_through_the_flowsheet() {
    let observations = [
        (0.0065, [1314.5, 1140.5, 835.5, 546.0, 268.5, 184.0]),
        (0.0079, [1337.5, 1197.5, 952.5, 702.5, 406.0, 219.0]),
    ];
    for (css, pixels) in observations {
        let (project, _, crusher, outlet) = fixture::project(
            Some(css),
            JawCrusherRatingSpec::MATERIAL_ID,
            JawCrusherRatingSpec::FEED_MESH_M,
        );
        let result = solve(&project).unwrap();
        let stream = &result.streams[&outlet];
        let population = &stream.particle_populations[0];
        assert_eq!(
            population.inventory.mesh_edges_m,
            [0.0, 0.001, 0.002, 0.004, 0.0063, 0.008, 0.010, 0.025]
        );
        assert!((population.dry_mass_flow_kg_s - 2.0).abs() < 1e-14);
        assert_eq!(population.dry_enthalpy_flow_w, 0.0);
        let fractions = population.bin_mass_fractions.as_ref().unwrap();
        let mut passing = 0.0;
        for (&fraction, pixel) in fractions.iter().zip(pixels) {
            passing += fraction;
            assert!((passing - (1537.0 - pixel) / 1367.0).abs() <= 0.03);
        }
        let warnings = result.units[&crusher].warnings.join("\n");
        assert!(warnings.contains(JawCrusherRatingSpec::CALIBRATION_ID));
        assert!(warnings.contains("Capacity, power, and equipment sizing are unavailable"));
    }
}

#[test]
fn calibrated_crusher_rejects_mismatched_feed_and_settings() {
    let material = JawCrusherRatingSpec::MATERIAL_ID;
    let mesh = JawCrusherRatingSpec::FEED_MESH_M;
    for (css, component, edges, field, message) in [
        (
            0.0065,
            "other_dolomite",
            mesh,
            None,
            "sole dry constituent jazwica_dolomite",
        ),
        (
            0.0065,
            material,
            [0.015, 0.025],
            None,
            "single 16–25 mm feed sieve class",
        ),
        (
            0.0058,
            material,
            mesh,
            Some(JawCrusherRatingSpec::CSS_FIELD),
            "Closed-side setting",
        ),
        (
            0.0086,
            material,
            mesh,
            Some(JawCrusherRatingSpec::CSS_FIELD),
            "Closed-side setting",
        ),
    ] {
        let (project, _, crusher, _) = fixture::project(Some(css), component, edges);
        let failure = solve(&project).unwrap_err();
        if let Some(field) = field {
            assert!(project.flowsheet.diagnostics().iter().any(|d| {
                matches!(d.kind, DiagnosticKind::InvalidSpecification(unit, issue)
                    if unit == crusher && issue.field == field)
            }));
        } else {
            assert_eq!(failure.unit, Some(crusher));
        }
        assert!(failure.message.contains(message), "{failure:?}");
    }
    let (mut project, _, crusher, _) = fixture::project(Some(0.0065), material, mesh);
    for (apparatus, preparation, missing) in [
        (false, true, JawCrusherRatingSpec::APPARATUS_FIELD),
        (true, false, JawCrusherRatingSpec::FEED_PREPARATION_FIELD),
    ] {
        project.flowsheet.set_spec(
            crusher,
            UnitSpec::Solids(SolidsSpec::Crusher(CrusherSpec {
                jaw_rating: Some(JawCrusherRatingSpec {
                    closed_side_setting_m: Some(0.0065),
                    reference_apparatus_confirmed: apparatus,
                    reference_feed_preparation_confirmed: preparation,
                }),
                ..CrusherSpec::default()
            })),
        );
        let failure = solve(&project).unwrap_err();
        assert!(failure.message.contains(missing), "{failure:?}");
        assert!(project.flowsheet.diagnostics().iter().any(|d| {
            matches!(&d.kind, DiagnosticKind::MissingSpecification(unit, fields)
                if *unit == crusher && fields.contains(&missing))
        }));
    }
}

#[test]
fn existing_pass_matrix_project_keeps_its_method_and_rows() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/stress-tests/calcium-looping-sized-standard.flowsheet.json");
    let project = Project::load(&path).unwrap();
    let crusher = project.flowsheet.unit(flowsheet_core::UnitId(35)).unwrap();
    let UnitSpec::Solids(SolidsSpec::Crusher(spec)) = &crusher.spec else {
        panic!("legacy crusher");
    };
    assert!(spec.jaw_rating.is_none());
    assert!(!spec.daughter_mass_fractions.is_empty());
    let saved = project.to_json().unwrap();
    assert!(!saved.contains("jaw_rating"));
    let reloaded = Project::from_json(&saved).unwrap();
    assert_eq!(
        reloaded.flowsheet.unit(crusher.id).unwrap().spec,
        crusher.spec
    );
}

#[test]
fn native_crusher_rating_round_trips_and_rejects_unknown_calibration() {
    let (mut project, _, crusher, outlet) = fixture::project(
        Some(0.0065),
        JawCrusherRatingSpec::MATERIAL_ID,
        JawCrusherRatingSpec::FEED_MESH_M,
    );
    project.results = Some(solve(&project).unwrap());
    let path = std::env::temp_dir().join(format!(
        "crusher-rating-{}.flowsheet.json",
        std::process::id()
    ));
    project.save(&path).unwrap();
    let loaded = Project::load(&path).unwrap();
    let json = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    assert!(json.contains(JawCrusherRatingSpec::CALIBRATION_ID));
    assert!(
        Project::from_json(&json.replace(JawCrusherRatingSpec::CALIBRATION_ID, "unknown-jaw"))
            .is_err()
    );
    assert_eq!(
        project.flowsheet.unit(crusher).unwrap().spec,
        loaded.flowsheet.unit(crusher).unwrap().spec
    );
    assert_eq!(project.results, loaded.results);
    let result = solve(&loaded).unwrap();
    assert_eq!(
        result.streams[&outlet],
        loaded.results.unwrap().streams[&outlet]
    );
}
