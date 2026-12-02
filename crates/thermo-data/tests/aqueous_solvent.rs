use thermo_data::aqueous::solvent::{SolventDataset, mea_chemistry};
use thermo_types::{CalculationError, ComponentId, InputError, Pressure, Temperature};

fn id(name: &str) -> ComponentId {
    ComponentId::new(name).unwrap()
}

#[test]
fn mea_reference_reactions_and_phase_transfer_use_published_standard_states() {
    let data = mea_chemistry().unwrap();
    assert_eq!(data.metadata().version, "1.0.0");
    let t = Temperature::new(298.15).unwrap();
    let p = Pressure::new(100_000.0).unwrap();
    let system = data
        .assemble(
            &[(id("H2O"), 10.0), (id("MEA"), 1.0), (id("CO2"), 0.3)],
            t,
            p,
        )
        .unwrap();
    assert_eq!(system.metadata(), data.metadata());
    let expected = [
        ("water-dissociation", -13.994528, 55_586.7),
        ("bicarbonate-association", 10.329345, -14_850.0),
        ("carbon-dioxide-association", 16.695662, -22_490.0),
        ("amine-protonation", 9.685250, -37_298.4),
        ("carbamate-formation", 1.375313, -24_200.0),
    ];
    for (name, log10_k, enthalpy) in expected {
        let reaction = system.reactions().iter().find(|r| r.id == name).unwrap();
        assert!((reaction.log10_k - log10_k).abs() < 1e-6, "{reaction:?}");
        assert!((data.reaction_standard_enthalpy(name).unwrap() - enthalpy).abs() < 1e-6);
    }
    let transfer = data.reference_phase_transfer(&id("CO2")).unwrap();
    assert!((transfer.ln_fugacity_over_reference_pressure - 3.3801).abs() < 1e-4);
    assert!((transfer.enthalpy_j_per_mol - (-20_291.0)).abs() < 1e-6);
}

#[test]
fn mea_domain_and_missing_phase_data_fail_explicitly() {
    let data = mea_chemistry().unwrap();
    let t = Temperature::new(298.15).unwrap();
    let p = Pressure::new(100_000.0).unwrap();
    assert!(data.qualified_package_domain().is_none());
    for missing in [
        data.liquid_interactions(),
        data.volatile_standard_states(),
        data.vapor_fugacity(),
        data.phase_caloric_data(),
    ] {
        assert!(matches!(
            missing,
            Err(CalculationError::MissingParameter(_))
        ));
    }
    let feed = |water, co2| [(id("water"), water), (id("MEA"), 1.0), (id("CO2"), co2)];
    for invalid in [
        data.assemble(&feed(6.0, 0.3), t, p),
        data.assemble(&feed(10.0, 1.3), t, p),
        data.assemble(&feed(10.0, 0.3), Temperature::new(313.15).unwrap(), p),
        data.assemble(&feed(10.0, 0.3), t, Pressure::new(200_000.0).unwrap()),
    ] {
        assert!(matches!(
            invalid,
            Err(CalculationError::OutsideValidityDomain(_))
        ));
    }
    for invalid in [
        data.assemble(&[(id("water"), 1.0)], t, p),
        data.assemble(&[(id("MEA"), 1.0)], t, p),
        data.assemble(
            &[(id("water"), 10.0), (id("MEA"), 1.0), (id("methane"), 1.0)],
            t,
            p,
        ),
    ] {
        assert!(matches!(
            invalid,
            Err(CalculationError::UnsupportedCapability(_))
        ));
    }
    assert!(matches!(
        data.assemble(
            &[
                (id("H2O"), 10.0),
                (id("MEA"), 1.0),
                (id("ethanolamine"), 1.0)
            ],
            t,
            p
        ),
        Err(CalculationError::InvalidInput(
            InputError::DuplicateComponent
        ))
    ));
}

#[test]
fn solvent_schema_rejects_missing_standards_and_unbalanced_carbamate() {
    let source = include_str!("../../../data/source-extracts/aqueous-mea-v1.json");
    let mut broken: serde_json::Value = serde_json::from_str(source).unwrap();
    broken["standard_states"]
        .as_object_mut()
        .unwrap()
        .remove("aqueous:mea-carbamate");
    assert!(matches!(
        SolventDataset::load(&broken.to_string()),
        Err(CalculationError::MissingParameter(message)) if message.contains("standard state")
    ));
    let broken = source.replace("\"C\": 3, \"H\": 6", "\"C\": 3, \"H\": 7");
    assert!(matches!(
        SolventDataset::load(&broken),
        Err(CalculationError::MissingParameter(message)) if message.contains("elemental or charge balance")
    ));
}
