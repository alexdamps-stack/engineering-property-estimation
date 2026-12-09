use flowsheet_project::PackageChoice;
use thermo_types::Phase;

use super::*;
use crate::units::DisplayUnits;

fn binary() -> PackageSelection {
    PackageSelection::zero_interactions(
        PackageChoice::PengRobinson,
        vec!["methane".into(), "propane".into()],
        "Synthetic zero-kij fixture",
    )
}

fn measure(text: &str, units: impl Into<UnitDisplay>, quantity: Quantity) -> Measurement {
    let mut field = Measurement {
        text: text.into(),
        si: None,
    };
    let units = units.into();
    if quantity == Quantity::Fraction {
        field.si = units.validate_mole_fraction(text).ok();
    } else {
        field.parse(units, quantity);
    }
    field
}

fn binary_draft() -> Draft {
    let units = DisplayUnits::Si;
    Draft {
        fractions: vec![
            measure("0.5", units, Quantity::Fraction),
            measure("0.5", units, Quantity::Fraction),
        ],
        pressure: measure("3000000", units, Quantity::Pressure),
        first_temperature: measure("250", units, Quantity::Temperature),
        last_temperature: measure("270", units, Quantity::Temperature),
        sweep: true,
        samples: "3".into(),
        units: units.into(),
        ..Draft::default()
    }
}

#[test]
fn property_analysis_reproduces_the_clapeyron_binary_split_and_includes_sweep_endpoints() {
    let selection = binary();
    let draft = binary_draft();
    let input = draft.validate(&selection.components).unwrap();
    let report = Report::calculate(
        0,
        input,
        selection.prepare().unwrap(),
        &AtomicBool::new(false),
    );
    assert!(report.failure.is_none());
    assert_eq!(
        report
            .points
            .iter()
            .map(|p| p.temperature_k)
            .collect::<Vec<_>>(),
        [250.0, 260.0, 270.0],
    );
    assert!(report.points.iter().all(|p| p.pressure_pa == 3.0e6));
    let split = &report.points[0];
    assert_eq!(
        split.phases.iter().map(|p| p.phase).collect::<Vec<_>>(),
        [Phase::Vapor, Phase::Liquid]
    );
    // PR binary-split in validation/fixtures/clapeyron-v1.json, evaluated at
    // the same TP state as its independently calculated PH solution.
    assert!((split.vapor_fraction().unwrap() - 0.389_974_297_296_848_5).abs() < 2e-8);
    assert!((split.enthalpy() - (-11_913.603_741_390_065)).abs() < 1e-4);
    assert!(
        !split.phases[0]
            .state
            .caloric_reference
            .identifier
            .is_empty()
    );
}

#[test]
fn property_analysis_validates_mole_fractions_conditions_and_sample_count() {
    let roster = binary().components;
    for bad in ["", "-0.01", "1.01", "NaN", "inf"] {
        let mut draft = binary_draft();
        draft.fractions[0] = measure(bad, DisplayUnits::Si, Quantity::Fraction);
        assert!(draft.validate(&roster).err().unwrap().contains("methane"));
    }
    let mut draft = binary_draft();
    draft.fractions[1] = measure("0.4", DisplayUnits::Si, Quantity::Fraction);
    assert!(
        draft
            .validate(&roster)
            .err()
            .unwrap()
            .contains("Sum 0.9 mol/mol")
    );
    draft.fractions = [0.0, 1.0]
        .map(|si| Measurement::from_si(Some(si), draft.units, Quantity::Fraction))
        .into();
    assert!(draft.validate(&roster).is_ok());

    for bad in ["0", "-1", "inf", "NaN", "1e308"] {
        let mut draft = binary_draft();
        draft.pressure = measure(bad, DisplayUnits::ProcessMetric, Quantity::Pressure);
        assert!(
            draft
                .validate(&roster)
                .err()
                .unwrap()
                .contains("Absolute pressure")
        );
    }
    let mut draft = binary_draft();
    draft.first_temperature = measure(
        "-273.15",
        DisplayUnits::ProcessMetric,
        Quantity::Temperature,
    );
    assert!(draft.validate(&roster).err().unwrap().contains("above 0 K"));
    let mut draft = binary_draft();
    for bad in ["0", "1", "42", "3.5", "5000000000"] {
        draft.samples = bad.into();
        assert!(
            draft
                .validate(&roster)
                .err()
                .unwrap()
                .contains("whole sample count")
        );
    }
    draft.samples = MAX_SAMPLES.to_string();
    assert_eq!(
        draft.validate(&roster).unwrap().temperatures_k.len(),
        MAX_SAMPLES
    );
    draft.last_temperature = measure("249", draft.units, Quantity::Temperature);
    assert!(
        draft
            .validate(&roster)
            .err()
            .unwrap()
            .contains("above start")
    );
    draft.last_temperature = measure("250.00000000000003", draft.units, Quantity::Temperature);
    assert!(
        draft
            .validate(&roster)
            .err()
            .unwrap()
            .contains("reduce the sample count")
    );
    draft.sweep = false;
    assert_eq!(draft.validate(&roster).unwrap().temperatures_k, [250.0]);
}

#[test]
fn property_analysis_stops_at_first_backend_refusal_and_retains_the_completed_prefix() {
    let mut selection = binary();
    selection.ph_maximum_temperature_k = 250.0;
    let input = binary_draft().validate(&selection.components).unwrap();
    let report = Report::calculate(
        0,
        input,
        selection.prepare().unwrap(),
        &AtomicBool::new(false),
    );
    assert_eq!(report.points.len(), 1);
    assert_eq!(report.points[0].temperature_k, 250.0);
    let failure = report.failure.unwrap();
    assert_eq!(failure.temperature_k, 260.0);
    assert!(failure.error.contains("outside package search interval"));
}

#[test]
fn property_grid_matches_serial_results_and_failure_prefix() {
    for maximum_temperature in [600.0, 250.0] {
        let mut selection = binary();
        selection.ph_maximum_temperature_k = maximum_temperature;
        let run = |threads| {
            thermo_types::parallel::with_threads(threads, || {
                thermo_types::performance::measure_work(|| {
                    let report = Report::calculate(
                        0,
                        binary_draft().validate(&selection.components).unwrap(),
                        selection.prepare().unwrap(),
                        &AtomicBool::new(false),
                    );
                    (
                        format!("{:?}", report.points),
                        report
                            .failure
                            .map(|failure| (failure.temperature_k.to_bits(), failure.error)),
                    )
                })
            })
        };
        assert_eq!(run(1), run(4));
    }
}

#[test]
fn property_analysis_redisplays_units_and_versions_only_analysis_inputs() {
    let selection = binary();
    let mut analysis = PropertyAnalysis::default();
    analysis.sync_project(1, Some(&selection));
    analysis.draft = binary_draft();
    let input = analysis.draft.validate(&selection.components).unwrap();
    analysis.result = Some(Report::calculate(
        analysis.revision,
        input,
        selection.prepare().unwrap(),
        &AtomicBool::new(false),
    ));
    analysis.draft.set_units(DisplayUnits::ProcessMetric.into());
    assert_eq!(analysis.draft.pressure.text, "30");
    let converted = analysis.draft.validate(&selection.components).unwrap();
    assert_eq!(converted.temperatures_k, [250.0, 260.0, 270.0]);
    assert_eq!(converted.pressure_pa, 3.0e6);
    assert!(analysis.is_current(analysis.result.as_ref().unwrap()));

    let mut changed_model = selection.clone();
    changed_model.variant = PackageChoice::PengRobinsonBostonMathias;
    analysis.sync_project(1, Some(&changed_model));
    assert!(
        analysis
            .draft
            .fractions
            .iter()
            .all(|value| value.text == "50" && value.si == Some(0.5))
    );
    assert!(!analysis.is_current(analysis.result.as_ref().unwrap()));
    analysis.sync_project(1, Some(&selection));
    assert!(!analysis.is_current(analysis.result.as_ref().unwrap()));
    let mut reordered = selection.clone();
    reordered.components.reverse();
    analysis.draft.fractions[0].text = "50 mol%".into();
    analysis.sync_project(1, Some(&reordered));
    assert_eq!(analysis.draft.fractions.len(), 2);
    assert_eq!(analysis.draft.fractions[0].text, "50");
    assert_eq!(analysis.draft.fractions[1].text, "50 mol%");
    let mut expanded = reordered.clone();
    expanded.components.insert(1, "ethane".into());
    analysis.sync_project(1, Some(&expanded));
    assert_eq!(analysis.draft.fractions[0].text, "50");
    assert!(analysis.draft.fractions[1].text.is_empty());
    assert_eq!(analysis.draft.fractions[2].text, "50 mol%");
    assert!(analysis.draft.new_fractions.contains("ethane"));
    expanded.components.pop();
    analysis.sync_project(1, Some(&expanded));
    assert!(analysis.draft.review_sum);
    assert_eq!(analysis.draft.fractions[0].si, Some(0.5));
    assert_eq!(analysis.draft.pressure.text, "30");
    assert_eq!(
        analysis.result.as_ref().unwrap().package.selection(),
        &selection
    );
    analysis.sync_project(2, Some(&reordered));
    assert!(analysis.result.is_none());
    assert!(analysis.draft.pressure.text.is_empty());
}
