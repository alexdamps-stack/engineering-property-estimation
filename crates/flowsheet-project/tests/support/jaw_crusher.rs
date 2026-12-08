use flowsheet_core::units::{
    SolidsSpec,
    solids::{CrusherSpec, JawCrusherRatingSpec},
};
use flowsheet_core::{
    DryConstituentSpec, ParticleFeedSpec, ParticlePopulationSpec, PortRef, SolidPropertyInput,
    StreamId, UnitId, UnitKind, UnitSpec,
};
use flowsheet_project::{CubicVariantChoice, PackageSelection, Project};

pub(super) fn project(
    css_m: Option<f64>,
    material: &str,
    mesh: [f64; 2],
) -> (Project, UnitId, UnitId, StreamId) {
    let mut project = Project::new(PackageSelection::default_for(
        CubicVariantChoice::NrtlIdealGas,
        ["methanol", "water"].map(str::to_owned).to_vec(),
        "",
    ));
    let feed = project.flowsheet.add_unit(UnitKind::Feed);
    let crusher = project.flowsheet.add_unit(UnitKind::Crusher);
    let product = project.flowsheet.add_unit(UnitKind::Product);
    project.flowsheet.set_spec(
        feed,
        UnitSpec::ParticleFeed(ParticleFeedSpec {
            carrier_temperature_k: None,
            pressure_pa: None,
            carrier_molar_flow_mol_s: 0.0,
            populations: vec![ParticlePopulationSpec {
                mesh_edges_m: mesh.to_vec(),
                dry_constituents: vec![DryConstituentSpec {
                    component: material.into(),
                    class_mass_kg_s: vec![2.0],
                    properties: Some(SolidPropertyInput {
                        source: "Synthetic test calorics at the enthalpy reference temperature"
                            .into(),
                        temperature_range_k: [298.0, 299.0],
                        cp_j_kg_k: 1.0,
                        density_kg_m3: None,
                        formation_enthalpy_j_kg: None,
                    }),
                }],
                ..ParticlePopulationSpec::bulk("Prepared impact-crushed feed".into())
            }],
        }),
    );
    project.flowsheet.set_spec(
        crusher,
        UnitSpec::Solids(SolidsSpec::Crusher(CrusherSpec {
            jaw_rating: css_m.map(|closed_side_setting_m| JawCrusherRatingSpec {
                closed_side_setting_m: Some(closed_side_setting_m),
                reference_apparatus_confirmed: true,
                reference_feed_preparation_confirmed: true,
            }),
            ..CrusherSpec::default()
        })),
    );
    project
        .flowsheet
        .connect(PortRef::new(feed, 0), PortRef::new(crusher, 0))
        .unwrap();
    let outlet = project
        .flowsheet
        .connect(PortRef::new(crusher, 1), PortRef::new(product, 0))
        .unwrap();
    (project, feed, crusher, outlet)
}
