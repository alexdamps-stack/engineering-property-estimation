use std::path::Path;

use block_balance::{Chart, Document, Quantity, Status};

/// Expected workbook results in the app's display units.
const BASELINES: &[(&str, Quantity, &str, f64)] = &[
    (
        "f01-pem-hydrogen",
        Quantity::Mass,
        "06 Pipeline hydrogen",
        2_000.0,
    ),
    (
        "f02-e-methanol-recycle",
        Quantity::Mass,
        "06 Methanol product",
        3_022.830_188_679_245_6,
    ),
    (
        "f03-ammonia-synthesis",
        Quantity::Mass,
        "06 Ammonia to export",
        2_160.888_157_894_736_7,
    ),
    (
        "f04-e-saf-carbon",
        Quantity::Mass,
        "11 Carbon in jet cut",
        475.635_6,
    ),
    (
        "f05-e-methane",
        Quantity::Mass,
        "05 Dry gas at benchmark point",
        1_784.45,
    ),
    (
        "t01-ammonia-terminal",
        Quantity::Mass,
        "09 Combined vapor load",
        230.0,
    ),
    (
        "t02-methanol-terminal",
        Quantity::Mass,
        "Net 840 t increase averaged over 14 h",
        60_000.0,
    ),
    (
        "t03-lng-terminal",
        Quantity::Energy,
        "13 Vaporizer and warm-up heat",
        58_333.333_333_333_336,
    ),
    (
        "t04-liquid-hydrogen-terminal",
        Quantity::Mass,
        "07 Heat-driven H₂ BOG",
        121.076_233_183_856_5,
    ),
    (
        "p01-hydrogen-pipeline",
        Quantity::Mass,
        "04 Pipe outlet gas",
        2_000.0,
    ),
    (
        "p02-hydrogen-linepack-hour-4",
        Quantity::Mass,
        "04 Hydrogen delivery",
        2_100.0,
    ),
    (
        "p03-hydrogen-methane-blending",
        Quantity::Energy,
        "03 Mixed gas at benchmark point",
        229_578.611_111_111_12,
    ),
    (
        "p04-methanol-transfer-pump",
        Quantity::Energy,
        "Pump shaft input",
        26.169_436_326_152_53,
    ),
    (
        "p05-dense-phase-carbon-dioxide",
        Quantity::Mass,
        "05 CO₂ at pipe outlet",
        108_000.0,
    ),
];

#[test]
fn future_fuel_documents_open_balance_and_export() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/future-fuels");
    for &(stem, quantity, stream, expected) in BASELINES {
        let path = dir.join(format!("{stem}.balance.json"));
        let doc = Document::open(&path).unwrap_or_else(|error| panic!("{stem}: {error}"));
        let doc = Document::from_json(&doc.to_json().unwrap()).unwrap();
        let evaluation = doc.evaluate();
        let quantities = if doc.energy_enabled {
            &[Quantity::Mass, Quantity::Energy][..]
        } else {
            &[Quantity::Mass][..]
        };

        for &tracked in quantities {
            assert_eq!(
                evaluation.status(tracked),
                Status::Closed,
                "{stem} {tracked:?}"
            );
            let balance = evaluation.boundary(tracked);
            assert!(balance.inlet.is_some_and(|value| value > 0.0), "{stem}");
            assert!(balance.outlet.is_some_and(|value| value > 0.0), "{stem}");
            let chart = Chart::new(&doc, &evaluation, tracked);
            assert!(!chart.ribbons.is_empty(), "{stem} {tracked:?}");
            assert!(chart.svg().unwrap().contains("<svg"), "{stem} {tracked:?}");
            if stem.starts_with("f02-") || stem.starts_with("f03-") {
                assert!(
                    chart.ribbons.iter().any(|ribbon| ribbon.is_return),
                    "{stem}"
                );
            }
        }

        let id = doc
            .flows
            .iter()
            .find(|flow| flow.name == stream)
            .unwrap_or_else(|| panic!("{stem} has no benchmark stream {stream:?}"))
            .id;
        let rate = evaluation.rate(quantity, id).value().unwrap();
        let actual = quantity.to_display(rate);
        assert!(
            (actual - expected).abs() <= 1e-8 * expected.abs().max(1.0),
            "{stem} {stream}: {actual} instead of {expected}"
        );
        assert!(evaluation.csv(&doc).contains(stream), "{stem} CSV export");
    }
}
