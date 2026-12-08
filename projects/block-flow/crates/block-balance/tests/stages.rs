use std::collections::{BTreeMap, BTreeSet};

use block_balance::{
    Chart, Document, EnergySpec, FlowMedium, FlowSpec, Id, MassSpec, Quantity, Role, StageLayout,
    Status,
};
use engineering_units::{DecimalPreference, Quantity as Measure, UnitOverride};

fn analytical_stage(document: &mut Document) -> Id {
    let members = document
        .blocks
        .iter()
        .filter(|block| block.role == Role::Process)
        .map(|block| block.id)
        .collect();
    document
        .add_stage("Preparation & split".into(), members)
        .unwrap()
}

#[test]
fn collapsing_the_analytical_stage_preserves_crossing_rates_and_closure() {
    let mut document = Document::example();
    let internal = document
        .flows
        .iter()
        .find(|flow| flow.name == "Heated feed")
        .unwrap()
        .id;
    let stage = analytical_stage(&mut document);
    let first_member = document
        .blocks
        .iter()
        .find(|block| block.role == Role::Process)
        .unwrap();
    assert_eq!(
        StageLayout::new(&document)
            .blocks()
            .into_iter()
            .find(|block| block.id == stage)
            .unwrap()
            .position,
        first_member.position,
    );
    let evaluation = document.evaluate();
    let csv = evaluation.csv(&document);
    for (quantity, throughput) in [(Quantity::Mass, 1000.0), (Quantity::Energy, 115.0)] {
        let balance = evaluation.stage(quantity, stage).unwrap();
        assert_eq!(balance.status, Status::Closed);
        for value in [balance.inlet, balance.outlet] {
            assert!((quantity.to_display(value.unwrap()) - throughput).abs() < 1e-8);
        }
        assert!(balance.residual.unwrap().abs() < 1e-8);
        let row: Vec<_> = csv
            .lines()
            .map(|line| line.split(',').collect::<Vec<_>>())
            .find(|row| row[0] == "stage" && row[5] == quantity.label())
            .unwrap();
        assert_eq!(row.len(), csv.lines().next().unwrap().split(',').count());
        assert_eq!(row[1], stage.to_string());
        assert_eq!(row[2], "\"Preparation & split\"");
        assert_eq!(row[6], quantity.unit());
        assert_eq!(row[11], "\"Closed\"");
        let collapsed = Chart::new(&document, &evaluation, quantity);
        let rates = |chart: &Chart| {
            chart
                .ribbons
                .iter()
                .map(|ribbon| (ribbon.id, ribbon.value))
                .collect::<BTreeMap<_, _>>()
        };
        assert!(collapsed.blocks.iter().any(|block| block.id == stage));
        assert!(
            collapsed
                .ribbons
                .iter()
                .all(|ribbon| ribbon.from == stage || ribbon.to == stage)
        );
        let svg = collapsed.svg().unwrap();
        assert!(svg.contains("Preparation &amp; split"));
        assert!(!svg.contains("Heated feed"));
        let stage_record = format!("Preparation &amp; split · Stage (#{stage}), Closed");
        assert_eq!(svg.matches(&stage_record).count(), 1);
        document.set_stage_collapsed(stage, false);
        let expanded = Chart::new(&document, &evaluation, quantity);
        let mut crossing = rates(&expanded);
        assert!(crossing.remove(&internal).is_some());
        assert_eq!(rates(&collapsed), crossing);
        let expanded_svg = expanded.svg().unwrap();
        assert!(expanded_svg.contains("Heated feed"));
        assert_eq!(expanded_svg.matches(&stage_record).count(), 1);
        assert!(!expanded.blocks.iter().any(|block| block.id == stage));
        document.set_stage_collapsed(stage, true);
    }

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("stage.balance.json");
    for collapsed in [true, false] {
        document.set_stage_collapsed(stage, collapsed);
        document.save(&path).unwrap();
        assert_eq!(Document::open(&path).unwrap(), document);
    }
}

#[test]
fn stage_exports_use_project_units_and_decimal_preference() {
    let mut document = Document::example();
    analytical_stage(&mut document);
    document
        .display_units
        .set_override(Measure::Duty, Some(UnitOverride::Megawatt));
    let evaluation = document.evaluate();
    let decimal = DecimalPreference::Comma.resolve();
    let csv = evaluation.csv_with_decimal(&document, decimal);
    let mut lines = csv.lines();
    let headers: Vec<_> = lines.next().unwrap().split(';').collect();
    let row = lines
        .map(|line| line.split(';').collect::<Vec<_>>())
        .find(|row| row[0] == "stage" && row[5] == "Energy")
        .unwrap();
    assert_eq!(row.len(), headers.len());
    assert_eq!(&row[6..10], &["MW", "", "0,115", "0,115"]);
    assert_eq!(row[13], format!("\"{}\"", document.energy_reference));
    assert_eq!(headers[25], "calculation_provenance_json");
    assert_eq!(row[25], "");

    let stage = document.stages()[0].id;
    for collapsed in [true, false] {
        document.set_stage_collapsed(stage, collapsed);
        let svg = Chart::new(&document, &evaluation, Quantity::Energy)
            .with_decimal(decimal)
            .svg()
            .unwrap();
        let rates = format!(
            "Closed · In {} {} · Out {} {} · Residual {} {}",
            row[8], row[6], row[9], row[6], row[10], row[6]
        );
        assert_eq!(svg.matches(&rates).count(), 1);
    }
}

#[test]
fn stage_export_lists_each_stage_with_signed_rates_in_a_mixed_projection() {
    let mut document = Document::default();
    document.energy_enabled = true;
    document.energy_reference = "Test basis".into();
    let nodes = [
        ("Source", Role::Source),
        ("A", Role::Process),
        ("B", Role::Process),
        ("C", Role::Process),
        ("D", Role::Process),
        ("Sink", Role::Sink),
    ]
    .map(|(name, role)| document.add_block(role, name.into(), [0.0; 2]).unwrap());
    for (index, endpoints) in nodes.windows(2).enumerate() {
        document
            .add_flow(
                endpoints[0],
                endpoints[1],
                format!("Link {index}"),
                FlowSpec::Material {
                    mass: Some(MassSpec::Fixed(1.0)),
                    energy: Some(EnergySpec::Fixed(-10_000.0)),
                },
            )
            .unwrap();
    }
    let expanded = document
        .add_stage("Expanded".into(), BTreeSet::from([nodes[1], nodes[2]]))
        .unwrap();
    let collapsed = document
        .add_stage("Collapsed".into(), BTreeSet::from([nodes[3], nodes[4]]))
        .unwrap();
    document.set_stage_collapsed(expanded, false);
    let evaluation = document.evaluate();
    let svg = Chart::new(&document, &evaluation, Quantity::Energy)
        .svg()
        .unwrap();
    assert!(svg.contains("Link 1"));
    assert!(!svg.contains("Link 3"));
    for (name, id) in [("Expanded", expanded), ("Collapsed", collapsed)] {
        let row =
            format!("{name} · Stage (#{id}), Closed · In -10 kW · Out -10 kW · Residual 0 kW");
        assert_eq!(svg.matches(&row).count(), 1);
    }
}

#[test]
fn an_unresolved_internal_link_cannot_hide_member_diagnostics_or_block_stage_closure() {
    let mut document = Document::example();
    let stage = analytical_stage(&mut document);
    let mut internal = 0;
    for flow in &mut document.flows {
        match flow.name.as_str() {
            "Heated feed" => {
                internal = flow.id;
                flow.spec = FlowMedium::Material.empty_spec();
            }
            "Waste" => {
                flow.spec = FlowSpec::Material {
                    mass: Some(MassSpec::Fixed(50.0 / 3600.0)),
                    energy: Some(EnergySpec::SpecificEnthalpy(360_000.0)),
                }
            }
            "Product" => {
                flow.spec = FlowSpec::Material {
                    mass: Some(MassSpec::Fixed(950.0 / 3600.0)),
                    energy: Some(EnergySpec::Fixed(107_500.0)),
                }
            }
            _ => {}
        }
        flow.confirm_material_energy(&document.energy_reference);
    }
    let evaluation = document.evaluate();
    for quantity in [Quantity::Mass, Quantity::Energy] {
        assert_eq!(
            evaluation.stage(quantity, stage).unwrap().status,
            Status::Closed
        );
        assert_eq!(evaluation.status(quantity), Status::Incomplete);
        assert!(evaluation.rate(quantity, internal).value().is_none());
        for &member in &document.stage(stage).unwrap().members {
            assert_eq!(
                evaluation.block(quantity, member).unwrap().status,
                Status::Incomplete
            );
        }
        assert!(Chart::new(&document, &evaluation, quantity).svg().is_err());
    }
}

#[test]
fn stage_membership_rejects_invalid_groups_and_stays_connected_after_deletion() {
    let mut document = Document::default();
    let [a, b, c, d] = ["A", "B", "C", "D"].map(|name| {
        document
            .add_block(Role::Process, name.into(), [0.0; 2])
            .unwrap()
    });
    let source = document
        .add_block(Role::Source, "Source".into(), [0.0; 2])
        .unwrap();
    let mut link = |from, to| {
        document
            .add_flow(from, to, "Link".into(), FlowMedium::Material.empty_spec())
            .unwrap()
    };
    link(a, b);
    let bridge = link(b, c);
    link(c, d);
    link(source, a);
    for invalid in [
        BTreeSet::from([a]),
        BTreeSet::from([a, c]),
        BTreeSet::from([source, a]),
        BTreeSet::from([a, 999]),
    ] {
        assert!(document.add_stage("Invalid".into(), invalid).is_err());
    }
    let stage = document
        .add_stage("AB C".into(), BTreeSet::from([a, b, c]))
        .unwrap();
    assert!(
        document
            .add_stage("Overlapping".into(), BTreeSet::from([c, d]))
            .is_err()
    );

    let mut invalid: serde_json::Value =
        serde_json::from_str(&document.to_json().unwrap()).unwrap();
    invalid["stages"][0]["members"] = serde_json::json!([a, c]);
    assert!(Document::from_json(&invalid.to_string()).is_err());
    invalid["stages"][0]["members"] = serde_json::json!([a, b, c]);
    invalid["format_version"] = 7.into();
    assert_eq!(
        Document::from_json(&invalid.to_string()).unwrap_err(),
        "Stage groups require format 8."
    );

    let mut disconnected = document.clone();
    disconnected.remove(bridge);
    assert!(disconnected.stages().is_empty());
    assert!(disconnected.to_json().is_ok());
    document.remove(c);
    assert_eq!(
        document.stage(stage).unwrap().members,
        BTreeSet::from([a, b])
    );
    assert!(document.to_json().is_ok());
    document.remove(b);
    assert!(document.stages().is_empty());
}
