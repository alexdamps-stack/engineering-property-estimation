use std::process::Command;

#[test]
fn executable_saves_reopens_and_exports_the_example_without_a_desktop_session() {
    let output = tempfile::tempdir().unwrap();
    let application = env!("CARGO_BIN_EXE_block-balance-desktop");
    let process = Command::new(application)
        .arg("--self-test")
        .arg(output.path())
        .output()
        .unwrap();
    assert!(
        process.status.success(),
        "{}",
        String::from_utf8_lossy(&process.stderr)
    );
    for (file, title, product) in [
        ("mass.svg", "Mass Sankey (kg/h)", "950 kg/h"),
        ("energy.svg", "Energy Sankey (kW)", "107.5 kW"),
    ] {
        let text = std::fs::read_to_string(output.path().join(file)).unwrap();
        let svg = roxmltree::Document::parse(&text).unwrap();
        let root = svg.root_element();
        assert_eq!(root.tag_name().name(), "svg");
        assert_eq!(root.first_element_child().unwrap().text(), Some(title));
        assert!(root.descendants().any(|node| {
            node.has_tag_name("title") && node.text().is_some_and(|text| text.contains(product))
        }));
    }
    let csv = std::fs::read_to_string(output.path().join("balances.csv")).unwrap();
    assert!(csv.contains(",Energy,kW,107.5,"));
    let property_csv =
        std::fs::read_to_string(output.path().join("properties-balances.csv")).unwrap();
    assert!(property_csv.contains("Temperature-pressure flash"));
    assert!(property_csv.contains("Utility flow and enthalpy change"));
    let property_svg =
        std::fs::read_to_string(output.path().join("properties-energy.svg")).unwrap();
    let svg = roxmltree::Document::parse(&property_svg).unwrap();
    let provenance = svg
        .root_element()
        .children()
        .find(|node| {
            node.has_tag_name("metadata") && node.attribute("id") == Some("calculation-provenance")
        })
        .unwrap()
        .text()
        .unwrap();
    for field in [
        r#""temperature_k":350.0"#,
        r#""mole_fractions":{"methane":1.0}"#,
        r#""kij":[[0.0]]"#,
        r#""interaction_source":"Explicit zero interaction approximation selected in Block Flow & Sankey""#,
        r#""service":"steam_lp""#,
        r#""condition":"saturated_steam""#,
        r#""condition":"saturated_condensate""#,
        r#""mass_rate_kg_s":0.005"#,
        r#""caloric_reference":"iapws-if97-native-mass-v1""#,
        r#""model_version":"#,
        r#""data_version":"#,
    ] {
        assert!(provenance.contains(field), "{field}\n{provenance}");
        assert!(
            property_csv.contains(&field.replace('"', "\"\"")),
            "{field}"
        );
    }
    let examples = output.path().join("unit-examples");
    assert!(examples.join("mixer.balance.json").is_file());
    assert!(examples.join("cooler-energy.svg").is_file());
    assert!(examples.join("cooling-stage.block-template.json").is_file());
    let report = std::fs::read_to_string(output.path().join("status.txt")).unwrap();
    assert_eq!(report.trim(), "Block balance self-test passed.");
}
