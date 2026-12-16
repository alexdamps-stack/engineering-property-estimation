//! Published bounded assay comparison and a petroleum fractionator smoke test.
use std::ops::ControlFlow;

use flowsheet_core::units::ColumnSpec;
use flowsheet_core::units::columns::{
    BottomSpecification, ColumnInternals, DistillationCondenser, FractionatorBottom,
    PetroleumFractionatorSpec, TopSpecification,
};
use flowsheet_core::{EnergySourceDuty, PortRef, UnitKind, UnitSpec};
use flowsheet_project::{PackageChoice, PackageSelection, Project, solve_project};
use serde::Deserialize;
use thermo_data::{
    AssayCut, MeasuredAssayCut, characterise_assay_cuts, cut_mole_fractions, cut_tbp_curve,
};

const SOURCE: &str = include_str!("../../../data/source-extracts/doe-big-hill-sweet-1998-v1.json");

#[derive(Deserialize)]
struct Assay {
    whole_crude_uop_k: f64,
    cuts: Vec<PublishedCut>,
}

#[derive(Deserialize)]
struct PublishedCut {
    range_f: [f64; 2],
    mass_percent: f64,
    volume_percent: f64,
    sg_60_60_f: f64,
    molar_mass_g_per_mol: f64,
}

impl PublishedCut {
    fn measured(&self) -> MeasuredAssayCut {
        MeasuredAssayCut {
            boiling_range_k: self.range_f.map(|f| 273.15 + (f - 32.0) * (5.0 / 9.0)),
            mass_yield_percent: self.mass_percent,
            specific_gravity: self.sg_60_60_f,
            molar_mass_kg_per_mol: Some(self.molar_mass_g_per_mol / 1000.0),
        }
    }
}

fn relative_error(result: f64, expected: f64) -> f64 {
    (result / expected - 1.0).abs()
}

#[test]
fn published_mass_yields_and_cut_properties_on_the_same_basis() {
    let assay: Assay = serde_json::from_str(SOURCE).unwrap();
    let measured: Vec<_> = assay.cuts.iter().map(PublishedCut::measured).collect();
    let cuts = characterise_assay_cuts(&measured, "pseudo:big-hill-").unwrap();
    let mole_fractions = cut_mole_fractions(&cuts).unwrap();
    let masses: Vec<_> = cuts
        .iter()
        .zip(mole_fractions)
        .map(|(cut, x)| x * cut.input.characterise().unwrap().molar_mass_kg_per_mol)
        .collect();
    let modeled_total_mass: f64 = masses.iter().sum();
    let assay_total_mass: f64 = assay.cuts.iter().map(|cut| cut.mass_percent).sum();
    let assay_total_volume: f64 = assay.cuts.iter().map(|cut| cut.volume_percent).sum();

    // Give the original workflow the same number of components, the same
    // span, the published volume curve, and the published whole-crude K.
    let mut curve = vec![(0.0, measured[0].boiling_range_k[0])];
    let mut cumulative_volume = 0.0;
    for (published, cut) in assay.cuts.iter().zip(&measured) {
        cumulative_volume += published.volume_percent;
        curve.push((cumulative_volume, cut.boiling_range_k[1]));
    }
    let baseline = cut_tbp_curve(
        &curve,
        cuts.len(),
        assay.whole_crude_uop_k,
        "pseudo:baseline-",
    )
    .unwrap();
    let baseline_total_mass: f64 = baseline
        .iter()
        .map(|cut| cut.liquid_volume_fraction * cut.input.specific_gravity)
        .sum();

    for (i, published) in assay.cuts.iter().enumerate() {
        let expected_mass = published.mass_percent / assay_total_mass;
        let expected_volume = published.volume_percent / assay_total_volume;
        let new_mass = masses[i] / modeled_total_mass;
        let new_volume = cuts[i].liquid_volume_fraction;

        // Rebin the baseline at the published boundaries, with uniform
        // distribution inside each modeled bin as in the petroleum TBP curve.
        let [lo, hi] = measured[i].boiling_range_k;
        let (old_volume, old_mass, old_moles) = rebin(&baseline, lo, hi);
        let old_sg = old_mass / old_volume;
        let old_mm = 1000.0 * old_mass / old_moles;
        let old_mass = old_mass / baseline_total_mass;
        eprintln!(
            "{:?} °F: mass % published {:.4}, original {:.4}, measured-cut {:.4}; volume % {:.4}, {:.4}, {:.4}; SG {:.4}, {:.4}; M g/mol {:.2}, {:.2}",
            published.range_f,
            100.0 * expected_mass,
            100.0 * old_mass,
            100.0 * new_mass,
            100.0 * expected_volume,
            100.0 * old_volume,
            100.0 * new_volume,
            published.sg_60_60_f,
            old_sg,
            published.molar_mass_g_per_mol,
            old_mm,
        );
        assert_eq!(cuts[i].boiling_range_k, measured[i].boiling_range_k);
        assert_eq!(cuts[i].input.specific_gravity, published.sg_60_60_f);
        assert_eq!(
            cuts[i].input.molar_mass_kg_per_mol,
            measured[i].molar_mass_kg_per_mol
        );
        assert!(relative_error(new_mass, expected_mass) < 1e-12);
        assert!(relative_error(new_volume, expected_volume) <= 0.05);
    }
}

fn rebin(cuts: &[AssayCut], lo: f64, hi: f64) -> (f64, f64, f64) {
    let mut volume = 0.0;
    let mut mass = 0.0;
    let mut moles = 0.0;
    for cut in cuts {
        let [a, b] = cut.boiling_range_k;
        let overlap = (hi.min(b) - lo.max(a)).max(0.0) / (b - a);
        let cut_volume = overlap * cut.liquid_volume_fraction;
        let cut_mass = cut_volume * cut.input.specific_gravity;
        volume += cut_volume;
        mass += cut_mass;
        moles += cut_mass / cut.input.characterise().unwrap().molar_mass_kg_per_mol;
    }
    (volume, mass, moles)
}

#[test]
fn measured_cuts_feed_a_saved_petroleum_fractionator() {
    let assay: Assay = serde_json::from_str(SOURCE).unwrap();
    let measured: Vec<_> = assay.cuts.iter().map(PublishedCut::measured).collect();
    let cuts = characterise_assay_cuts(&measured, "pseudo:big-hill-").unwrap();
    let z = cut_mole_fractions(&cuts).unwrap();
    let n = cuts.len();
    let mut project = Project::new(PackageSelection::with_pseudo_components(
        PackageChoice::PengRobinson,
        vec![],
        cuts.into_iter().map(|cut| cut.input).collect(),
        vec![vec![0.0; n]; n],
        "explicit kij = 0 approximation for hydrocarbon pairs, Fahim et al. (2010), sec. 3.6.1",
    ));

    let fs = &mut project.flowsheet;
    let feed = fs.add_unit(UnitKind::Feed);
    let column = fs.add_unit(UnitKind::PetroleumFractionator);
    let top = fs.add_unit(UnitKind::Product);
    let bottom = fs.add_unit(UnitKind::Product);
    let condenser = fs.add_unit(UnitKind::EnergySink);
    let reboiler = fs.add_unit(UnitKind::EnergySource);
    fs.set_spec(
        feed,
        UnitSpec::Feed {
            temperature_k: Some(440.0),
            pressure_pa: Some(101_325.0),
            molar_flow_mol_s: Some(10.0),
        },
    );
    fs.set_spec(
        reboiler,
        UnitSpec::EnergySource {
            duty: EnergySourceDuty::Calculated,
        },
    );
    fs.set_spec(
        column,
        UnitSpec::Columns(ColumnSpec::PetroleumFractionator(
            PetroleumFractionatorSpec {
                internals: ColumnInternals::Trays(4),
                feed_stages: vec![3],
                pressure_pa: Some(101_325.0),
                condenser: DistillationCondenser::Total,
                top: TopSpecification::RefluxRatio(Some(2.0)).into(),
                bottom: FractionatorBottom::Reboiler(BottomSpecification::DistillateFraction(
                    Some(0.5),
                )),
                ..PetroleumFractionatorSpec::default()
            },
        )),
    );
    let reboiler_port = fs
        .unit(column)
        .unwrap()
        .ports()
        .iter()
        .position(|port| port.label() == "reboiler duty")
        .unwrap();
    project.feeds.insert(feed, z);
    fs.connect(PortRef::new(feed, 0), PortRef::new(column, 0))
        .unwrap();
    let overhead = fs
        .connect(PortRef::new(column, 1), PortRef::new(top, 0))
        .unwrap();
    let bottoms = fs
        .connect(PortRef::new(column, 2), PortRef::new(bottom, 0))
        .unwrap();
    fs.connect(PortRef::new(column, 3), PortRef::new(condenser, 0))
        .unwrap();
    fs.connect(
        PortRef::new(reboiler, 0),
        PortRef::new(column, reboiler_port),
    )
    .unwrap();

    let mut project = Project::from_json(&project.to_json().unwrap()).unwrap();
    let prepared = project.package.prepare().unwrap();
    let result = solve_project(&project, &prepared, |_| ControlFlow::Continue(()), 0).unwrap();
    let balance = &result.units[&column];
    assert!(balance.max_scaled_component_residual.unwrap() < 1e-8);
    assert!(balance.scaled_energy_residual.unwrap().abs() < 2e-9);
    let overhead = result.streams[&overhead].state.as_ref().unwrap();
    let bottoms = result.streams[&bottoms].state.as_ref().unwrap();
    assert!(overhead.mole_fractions[0] > bottoms.mole_fractions[0]);
    assert!(bottoms.mole_fractions[2] > overhead.mole_fractions[2]);
    eprintln!(
        "column product temperatures: {:.3} K overhead, {:.3} K bottoms",
        overhead.temperature_k, bottoms.temperature_k
    );
    project.results = Some(result);
    let reloaded = Project::from_json(&project.to_json().unwrap()).unwrap();
    assert_eq!(
        reloaded
            .results
            .as_ref()
            .unwrap()
            .unit_currency(column, &reloaded.fingerprints()),
        flowsheet_project::Currency::Current
    );
}
