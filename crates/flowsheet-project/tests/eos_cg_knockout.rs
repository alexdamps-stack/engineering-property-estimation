use std::ops::ControlFlow;

use flowsheet_core::{PortRef, UnitKind, UnitSpec};
use flowsheet_project::{PackageChoice, PackageSelection, Project, solve_project};

#[test]
fn jensen_knockout_drums_solve_and_reopen_from_project_json() {
    let pressure = [490_000.0, 1_700_000.0];
    let mut feed = vec![0.971_307, 0.028_693];
    let mut flow = 50_623.0 / (3600.0 * (feed[0] * 0.044_009_8 + feed[1] * 0.018_015_268));
    for p in pressure {
        let selection = PackageSelection::default_for(
            PackageChoice::EosCg2021Water,
            vec!["carbon-dioxide".into(), "water".into()],
            "",
        );
        let mut project = Project::new(selection);
        let fs = &mut project.flowsheet;
        let inlet = fs.add_unit(UnitKind::Feed);
        project.feeds.insert(inlet, feed.clone());
        assert!(fs.set_spec(
            inlet,
            UnitSpec::Feed {
                temperature_k: Some(313.15),
                pressure_pa: Some(p),
                molar_flow_mol_s: Some(flow),
            }
        ));
        let knockout = fs.add_unit(UnitKind::Separator);
        let gas = fs.add_unit(UnitKind::Product);
        let water = fs.add_unit(UnitKind::Product);
        fs.connect(PortRef::new(inlet, 0), PortRef::new(knockout, 0))
            .unwrap();
        let gas_stream = fs
            .connect(PortRef::new(knockout, 1), PortRef::new(gas, 0))
            .unwrap();
        let liquid_stream = fs
            .connect(PortRef::new(knockout, 2), PortRef::new(water, 0))
            .unwrap();
        let run = |project: &Project| {
            let prepared = project.package.prepare().unwrap();
            solve_project(project, &prepared, |_| ControlFlow::Continue(()), 0).unwrap()
        };
        let result = run(&project);
        let unit = &result.units[&knockout];
        assert!(unit.max_scaled_component_residual.unwrap() < 1e-8);
        assert!(unit.scaled_energy_residual.unwrap().abs() < 2e-9);
        let vapor = &result.streams[&gas_stream];
        let liquid = &result.streams[&liquid_stream];
        let vapor_state = vapor.state.as_ref().unwrap();
        let liquid_state = liquid.state.as_ref().unwrap();
        assert_eq!(vapor_state.phases[0].label, "vapor");
        assert_eq!(liquid_state.phases[0].label, "liquid");
        assert!(liquid.molar_flow_mol_s > 0.0);
        flow = vapor.molar_flow_mol_s;
        feed = vapor_state.mole_fractions.clone();

        project.results = Some(result.clone());
        let reloaded = Project::from_json(&project.to_json().unwrap()).unwrap();
        assert_eq!(project.package, reloaded.package);
        assert_eq!(
            reloaded.results.as_ref().unwrap().streams[&gas_stream],
            *vapor
        );
        assert_eq!(run(&reloaded).streams[&gas_stream], *vapor);
    }
}
