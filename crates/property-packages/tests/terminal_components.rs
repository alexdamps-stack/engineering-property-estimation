use property_packages::CubicPackage;
use thermo_data::{ComponentDatabase, TERMINAL_COMPONENT_DATA_VERSION};
use thermo_models::{CubicModel, CubicVariant};
use thermo_solvers::{CubicSaturationKind, SaturationOptions};
use thermo_types::{
    CalculationError, ComponentId, Composition, CompositionBasis, NormalizationPolicy, Phase,
    Temperature,
};

struct Reference {
    id: &'static str,
    cas: &'static str,
    formula: &'static str,
    molar_mass_g: f64,
    cp_298: f64,
    formation_enthalpy: f64,
    entropy: f64,
    normal_boiling_temperature: f64,
}

// Poling Cpg at 298.15 K (tabulated separately from the polynomial), Yaws
// formation values, and normal boiling temperatures from NIST SRD 69 or ChemSep.
const REFERENCES: [Reference; 5] = [
    Reference {
        id: "ammonia",
        cas: "7664-41-7",
        formula: "NH3",
        molar_mass_g: 17.03052,
        cp_298: 35.65,
        formation_enthalpy: -45_900.0,
        entropy: 192.78,
        normal_boiling_temperature: 239.82,
    },
    Reference {
        id: "methylcyclohexane",
        cas: "108-87-2",
        formula: "C7H14",
        molar_mass_g: 98.18607,
        cp_298: 135.8,
        formation_enthalpy: -154_700.0,
        entropy: 343.5,
        normal_boiling_temperature: 374.0,
    },
    Reference {
        id: "toluene",
        cas: "108-88-3",
        formula: "C7H8",
        molar_mass_g: 92.13843,
        cp_298: 103.75,
        formation_enthalpy: 50_200.0,
        entropy: 321.08,
        normal_boiling_temperature: 383.8,
    },
    Reference {
        id: "1-dodecene",
        cas: "112-41-4",
        formula: "C12H24",
        molar_mass_g: 168.3190,
        cp_298: 267.38,
        formation_enthalpy: -165_400.0,
        entropy: 621.78,
        normal_boiling_temperature: 486.2,
    },
    Reference {
        id: "n-dodecane",
        cas: "112-40-3",
        formula: "C12H26",
        molar_mass_g: 170.3348,
        cp_298: 278.33,
        formation_enthalpy: -290_830.0,
        entropy: 625.21,
        normal_boiling_temperature: 489.0,
    },
];

#[test]
fn terminal_components_use_published_molecular_and_caloric_data() {
    let database = ComponentDatabase::embedded().unwrap();
    assert_eq!(database.metadata_for(["water"]), database.metadata());
    for reference in &REFERENCES {
        let component = database.get(reference.id).unwrap();
        assert_eq!(component.cas(), reference.cas);
        assert_eq!(component.formula(), reference.formula);
        assert!((component.molar_mass().value() * 1000. - reference.molar_mass_g).abs() < 1e-10);
        assert!(!component.is_pseudo());
        assert!(!component.is_local_catalog());
        assert_eq!(component.ideal_gas_temperature_range(), [200., 1000.]);

        let t = Temperature::new(298.15).unwrap();
        let ideal = component.ideal_gas(t).unwrap();
        assert_eq!(ideal.enthalpy, 0.);
        assert_eq!(ideal.entropy, 0.);
        assert!(
            (ideal.heat_capacity / reference.cp_298 - 1.).abs() < 0.01,
            "{}: Poling cp={}, listed cp={}",
            reference.id,
            ideal.heat_capacity,
            reference.cp_298
        );
        assert!(
            (component.standard_formation_enthalpy() - reference.formation_enthalpy).abs() < 1e-8
        );
        assert!((component.standard_entropy() - reference.entropy).abs() < 1e-9);
        for temperature in [200., 600., 1000.] {
            let endpoint = component
                .ideal_gas(Temperature::new(temperature).unwrap())
                .unwrap();
            assert!(endpoint.heat_capacity.is_finite() && endpoint.heat_capacity > 0.);
        }
        for temperature in [199.9, 1000.1] {
            assert!(matches!(
                component.ideal_gas(Temperature::new(temperature).unwrap()),
                Err(CalculationError::OutsideValidityDomain(_))
            ));
        }
    }
}

#[test]
fn terminal_components_support_native_cubic_saturation_and_caloric_round_trips() {
    let database = ComponentDatabase::embedded().unwrap();
    let pressure = 101_325.;
    for reference in &REFERENCES {
        let composition = Composition::new(
            CompositionBasis::Mole,
            vec![(ComponentId::new(reference.id).unwrap(), 1.)],
            NormalizationPolicy::RequireUnitSum,
        )
        .unwrap();
        for variant in [
            CubicVariant::PengRobinson,
            CubicVariant::PengRobinsonBostonMathias,
            CubicVariant::SoaveRedlichKwong,
        ] {
            let model = CubicModel::new(
                &database,
                &composition,
                variant,
                vec![vec![0.]],
                "pure component",
            )
            .unwrap();
            let package = CubicPackage::new(model, Default::default());
            assert_eq!(package.temperature_interval(), [200., 600.]);
            let saturation = package
                .saturation_temperature(
                    &[1.],
                    pressure,
                    CubicSaturationKind::Bubble,
                    SaturationOptions {
                        minimum_temperature_k: reference.normal_boiling_temperature - 25.,
                        maximum_temperature_k: reference.normal_boiling_temperature + 25.,
                        ..Default::default()
                    },
                )
                .unwrap();
            eprintln!(
                "{} {variant:?} normal boiling point: {:.3} K",
                reference.id, saturation.temperature_k
            );
            assert!(
                (saturation.temperature_k - reference.normal_boiling_temperature).abs() < 6.,
                "{} {variant:?}: predicted Tb={} K, reference={} K",
                reference.id,
                saturation.temperature_k,
                reference.normal_boiling_temperature,
            );
            for (shift, phase) in [(-15., Phase::Liquid), (15., Phase::Vapor)] {
                let temperature = reference.normal_boiling_temperature + shift;
                let tp = package.tp(&[1.], temperature, pressure).unwrap();
                assert_eq!(tp.phases.len(), 1);
                assert_eq!(tp.phases[0].phase, phase);
                assert!(
                    tp.phases[0]
                        .state
                        .data
                        .version
                        .ends_with(TERMINAL_COMPONENT_DATA_VERSION)
                );
                let ph = package.ph(&[1.], pressure, tp.enthalpy()).unwrap();
                let ps = package.ps(&[1.], pressure, tp.entropy()).unwrap();
                for state in [ph, ps] {
                    assert!((state.temperature_k - temperature).abs() < 2e-5);
                    assert_eq!(state.phases.len(), 1);
                    assert_eq!(state.phases[0].phase, phase);
                }
            }
        }
    }
}
