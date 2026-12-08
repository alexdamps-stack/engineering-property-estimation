use block_balance::{Chart, Document, Quantity, SankeyColor, SankeySpacing, SankeyTheme};

#[test]
fn customized_sankey_round_trips_and_exports_without_changing_the_balance() {
    let mut document = Document::example();
    let original = document.evaluate();
    let standard = Chart::new(&document, &original, Quantity::Energy);
    let appearance = &mut document.sankey_appearance;
    appearance.theme = SankeyTheme::Dark;
    appearance.spacing = SankeySpacing::Compact;
    appearance.label_size = 18;
    appearance.ribbon_opacity_percent = 42;
    appearance.show_legend = false;
    appearance.rounded_blocks = false;
    appearance.colors.insert(SankeyColor::Heat, [193, 72, 10]);
    appearance.colors.insert(SankeyColor::Mass, [0, 100, 120]);
    appearance
        .colors
        .insert(SankeyColor::Blocks, [120, 115, 150]);
    appearance.colors.insert(SankeyColor::Text, [244, 224, 212]);

    let reopened = Document::from_json(&document.to_json().unwrap()).unwrap();
    assert_eq!(reopened, document);
    let evaluation = reopened.evaluate();
    assert_eq!(evaluation.csv(&reopened), original.csv(&document));
    let energy = Chart::new(&reopened, &evaluation, Quantity::Energy);
    assert!(energy.width < standard.width);
    for (custom, original) in energy.ribbons.iter().zip(&standard.ribbons) {
        assert_eq!(
            (custom.id, custom.value, custom.width),
            (original.id, original.value, original.width)
        );
    }

    let svg = energy.svg().unwrap();
    assert!(svg.contains("fill=\"#141920\""));
    assert!(svg.contains("fill=\"#f4e0d4\""));
    assert!(svg.contains("rx=\"0\" fill=\"#787396\""));
    assert!(svg.contains("stroke=\"#c1480a\" stroke-opacity=\"0.42\""));
    assert!(svg.contains("font-size=\"18\">Preheat</text>"));
    assert!(!svg.contains(">Heat</text>"));
    assert!(
        Chart::new(&reopened, &evaluation, Quantity::Mass)
            .svg()
            .unwrap()
            .contains("stroke=\"#006478\"")
    );

    document.sankey_appearance.show_labels = false;
    let hidden = Chart::new(&document, &evaluation, Quantity::Energy)
        .svg()
        .unwrap();
    assert!(!hidden.contains(">Preheat</text>"));
    assert!(hidden.contains("<title>Preheat</title>"));
}
