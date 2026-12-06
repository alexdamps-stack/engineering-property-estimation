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
        ("mass.svg", "Mass Sankey (kg/h)", "950.000000 kg/h"),
        ("energy.svg", "Energy Sankey (kW)", "107.500000 kW"),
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
    assert!(roxmltree::Document::parse(&property_svg).is_ok());
    assert!(property_svg.contains("iapws"));
    let examples = output.path().join("unit-examples");
    assert!(examples.join("mixer.balance.json").is_file());
    assert!(examples.join("cooler-energy.svg").is_file());
    assert!(examples.join("cooling-stage.block-template.json").is_file());
    let report = std::fs::read_to_string(output.path().join("status.txt")).unwrap();
    assert_eq!(report.trim(), "Block balance self-test passed.");
}
