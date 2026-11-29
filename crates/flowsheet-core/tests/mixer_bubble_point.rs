//! Regression for #274: an adiabatic mixer joining a saturated separator
//! liquid with an empty recycle (an automatic tear starts at zero flow) is a
//! PH flash exactly at the bubble point and must not fail.
#[path = "../examples/support/mod.rs"]
mod support;

use flowsheet_core::*;
use thermo_models::CubicVariant;

#[test]
fn saturated_liquid_recycled_to_a_mixer_through_an_empty_tear_converges() {
    let (_, pkg, _) = support::demonstration(CubicVariant::PengRobinsonBostonMathias, 1.0);
    let mut fs = Flowsheet::new();
    let feed = fs.add_unit(UnitKind::Feed);
    let sep = fs.add_unit(UnitKind::Separator);
    let mix = fs.add_unit(UnitKind::Mixer);
    let split = fs.add_unit(UnitKind::Splitter);
    let vapor = fs.add_unit(UnitKind::Product);
    let product = fs.add_unit(UnitKind::Product);
    fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(235.0),
            pressure_pa: Some(4.35e6),
            molar_flow_mol_s: Some(100.0),
        },
    );
    fs.set_spec(
        split,
        UnitSpec::Splitter {
            fraction_to_first: Some(0.3),
        },
    );
    for (from, fp, to, tp) in [
        (feed, 0, sep, 0),
        (sep, 1, vapor, 0),
        (sep, 2, mix, 0),
        (mix, 2, split, 0),
        (split, 1, mix, 1),
        (split, 2, product, 0),
    ] {
        fs.connect(PortRef::new(from, fp), PortRef::new(to, tp))
            .unwrap();
    }
    let tears = fs.automatic_tears();
    assert_eq!(tears.len(), 1);
    let tear = *tears.first().unwrap();
    assert_eq!(fs.stream(tear).unwrap().to, PortRef::new(mix, 1));
    let feeds: FeedCompositions = [(
        feed,
        support::composition(&[0.549, 0.192, 0.197, 0.0, 0.062]),
    )]
    .into();

    let report = fs.solve_network(&pkg, &feeds).unwrap();
    let closure = report.recycle.as_ref().unwrap();
    assert!(closure.max_scaled_residual <= 1e-10, "{closure:?}");

    let stream = |port| &report.streams[&fs.stream_at(port).unwrap().id];
    let liquid = stream(PortRef::new(sep, 2));
    let mixed = stream(PortRef::new(mix, 2));
    let out = stream(PortRef::new(split, 2));
    let l = liquid.state.as_ref().unwrap();
    let m = mixed.state.as_ref().unwrap();
    // The feed is inside the envelope, so the drum has both outlets.
    assert!(liquid.molar_flow_mol_s > 1.0 && liquid.molar_flow_mol_s < 99.0);
    // Adiabatic mixing of a bubble-point liquid with itself returns it: same
    // temperature, pressure and composition, still liquid.
    assert_eq!(m.pressure_pa, l.pressure_pa);
    assert!((m.temperature_k - l.temperature_k).abs() < 1e-6);
    for (a, b) in m.mole_fractions.iter().zip(&l.mole_fractions) {
        assert!((a - b).abs() < 1e-9);
    }
    let vapor_fraction: f64 = m
        .phases
        .iter()
        .filter(|p| p.phase == thermo_types::Phase::Vapor)
        .map(|p| p.phase_fraction)
        .sum();
    assert!(vapor_fraction < 1e-8, "{:?}", m.phases);
    // Steady state: the loop carries L / (1 − 0.3) and the product returns L.
    assert!((mixed.molar_flow_mol_s * 0.7 / liquid.molar_flow_mol_s - 1.0).abs() < 1e-8);
    assert!((out.molar_flow_mol_s / liquid.molar_flow_mol_s - 1.0).abs() < 1e-8);
    for u in report.units.values() {
        if let Some(b) = &u.balance {
            assert!(b.max_scaled_component_residual <= 1e-8);
            assert!(b.scaled_energy_residual.abs() <= 1e-8);
        }
    }
}
