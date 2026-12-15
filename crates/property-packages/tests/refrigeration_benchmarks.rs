//! Published cycle simulations and experimental data reductions.
//! See docs/refrigerants-status.md for input provenance and limitations.
use property_packages::{
    FlowsheetPackage, RefrigerantPackage, SaturationKind,
    water_utility::{WaterStateSpec, WaterUtilityPackage},
};
use thermo_types::{Pressure, Temperature};

fn water(celsius: f64) -> property_packages::water_utility::WaterUtilityState {
    WaterUtilityPackage::new()
        .unwrap()
        .liquid_water(
            Pressure::new(101325.).unwrap(),
            WaterStateSpec::Tp(Temperature::new(celsius + 273.15).unwrap()),
        )
        .unwrap()
}

fn compare(name: &str, value: f64, reference: f64) {
    let error = value / reference - 1.;
    println!("{name}: {value:.5} vs {reference} ({:+.2}%)", 100. * error);
    assert!(error.abs() <= 0.05);
}

#[test]
fn zhang_transcritical_cycle_table_1() {
    // Zhang et al. (2014), Eqs. 1–10. Recompute the optimum on the
    // paper's 0.1 MPa reporting grid, without using it as a model input.
    let model = RefrigerantPackage::new(
        &["carbon-dioxide".into()],
        RefrigerantPackage::TEMPERATURE_RANGE_K,
    )
    .unwrap();
    let x = &[1.];
    let evaporator = model
        .saturation_pressure(x, 278.15, SaturationKind::Dew)
        .unwrap();
    let low = evaporator.pressure_pa;
    let outlet = &evaporator.vapor;
    let kg_per_kmol = model.component_molar_masses_kg_mol().unwrap()[0] * 1000.;
    for (ihe, expander, p_ref, cooling_ref, work_ref, recovery_ref, cop_ref) in [
        (0., 0., 9.8, 111.4, 49.32, 0., 2.259),
        (0.8, 0., 9.5, 148.8, 61.59, 0., 2.416),
        (0., 0.8, 9.4, 113.1, 45.99, 11.24, 3.253),
        (0.8, 0.8, 9.2, 150.2, 59.43, 7.799, 2.91),
    ] {
        let suction = if ihe == 0. {
            outlet.clone()
        } else {
            model
                .tp(x, 278.15 + ihe * (313.15 - 278.15), low)
                .unwrap()
                .phases
                .remove(0)
                .state
        };
        let trial = |bar| {
            let high = f64::from(bar) * 1e5;
            let efficiency = 1.003 - 0.121 * high / low;
            let ideal = model.ps(x, high, suction.entropy).unwrap();
            let work = (ideal.enthalpy() - suction.enthalpy) / efficiency;
            let gas_cooler = model.tp(x, 313.15, high).unwrap();
            let before = gas_cooler.enthalpy() - (suction.enthalpy - outlet.enthalpy);
            let recovered = if expander == 0. {
                0.
            } else {
                let inlet = model.ph(x, high, before).unwrap();
                let exhaust = model.ps(x, low, inlet.entropy()).unwrap();
                expander * (before - exhaust.enthalpy())
            };
            let after = model.ph(x, low, before - recovered).unwrap();
            let cooling = outlet.enthalpy - after.enthalpy();
            let cop = cooling / (work - recovered);
            (
                cop,
                high / 1e6,
                cooling / kg_per_kmol,
                work / kg_per_kmol,
                recovered / kg_per_kmol,
            )
        };
        let (cop, p, cooling, work, recovered) = (76..=140)
            .map(trial)
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .unwrap();
        println!("Internal exchanger effectiveness {ihe}, expander efficiency {expander}");
        compare("Best gas cooler pressure MPa", p, p_ref);
        compare("Cooling kJ/kg", cooling, cooling_ref);
        compare("Compression kJ/kg", work, work_ref);
        if expander > 0. {
            compare("Recovered work kJ/kg", recovered, recovery_ref);
        }
        compare("Cooling COP", cop, cop_ref);
    }
}

#[test]
fn dopazo_fernandez_seara_cascade_table_3() {
    // Measured flows, subcooling and suction superheat. Indicated
    // efficiencies are reported experimental inputs (Eqs. 7–10).
    let circuits = [
        (
            "carbon-dioxide",
            682000.,
            2127000.,
            0.34,
            0.579,
            9.45,
            13.2,
            3.93,
            2.40,
        ),
        (
            "ammonia", 182000., 1158000., 4.74, 0.588, 13.5, 17.2, 6.32, 2.14,
        ),
    ];
    let mut freezer_kw = 0.;
    let mut cascade_kw = 0.;
    let mut total_electric_kw = 0.;
    for (id, low, high, subcooling, efficiency, evap_ref, cond_ref, electric_kw, cop_ref) in
        circuits
    {
        let model =
            RefrigerantPackage::new(&[id.into()], RefrigerantPackage::TEMPERATURE_RANGE_K).unwrap();
        let x = &[1.];
        let evaporator = model
            .saturation_temperature(x, low, SaturationKind::Dew)
            .unwrap();
        let condenser = model
            .saturation_temperature(x, high, SaturationKind::Bubble)
            .unwrap();
        let suction = model.tp(x, evaporator.temperature_k + 15., low).unwrap();
        let isentropic = model.ps(x, high, suction.entropy()).unwrap();
        let liquid = model
            .tp(x, condenser.temperature_k - subcooling, high)
            .unwrap();
        let valve = model.ph(x, low, liquid.enthalpy()).unwrap();
        let (kg_s, jacket_w) = if id == "carbon-dioxide" {
            (124.4 / 3600., 0.)
        } else {
            let flow = 1.23e-3 / 60. * liquid.phases[0].state.mass_density;
            let jacket =
                900. / 3600. * (water(28.9).enthalpy().value() - water(26.2).enthalpy().value());
            (flow, jacket)
        };
        let mol_s = kg_s / model.component_molar_masses_kg_mol().unwrap()[0];
        let work_w = mol_s * (isentropic.enthalpy() - suction.enthalpy()) / efficiency;
        let discharge = model
            .ph(x, high, suction.enthalpy() + (work_w - jacket_w) / mol_s)
            .unwrap();
        // Eqs. 11–13 exclude line superheat from useful cooling.
        let cooling_kw = mol_s * (evaporator.vapor.enthalpy - valve.enthalpy()) / 1000.;
        let heating_kw = mol_s * (discharge.enthalpy() - liquid.enthalpy()) / 1000.;
        println!(
            "{id} indicated work {:.4} kW, jacket load {:.4} kW",
            work_w / 1000.,
            jacket_w / 1000.
        );
        compare("evaporator kW", cooling_kw, evap_ref);
        compare("condenser kW", heating_kw, cond_ref);
        compare(
            "COP using measured electrical power",
            cooling_kw / electric_kw,
            cop_ref,
        );
        total_electric_kw += electric_kw;
        if id == "carbon-dioxide" {
            freezer_kw = cooling_kw;
            cascade_kw = heating_kw;
        } else {
            println!(
                "Independent circuit heat mismatch {:.3} kW",
                cooling_kw - cascade_kw
            );
            // Hold the measured end states fixed and solve the exchanger
            // energy balance for the required ammonia liquid volume flow.
            let balanced_mol_s =
                cascade_kw * 1000. / (evaporator.vapor.enthalpy - valve.enthalpy());
            let balanced_l_min = balanced_mol_s * model.component_molar_masses_kg_mol().unwrap()[0]
                / liquid.phases[0].state.mass_density
                * 60000.;
            compare("Balanced NH3 liquid flow L/min", balanced_l_min, 1.23);
        }
    }
    compare(
        "System COP using measured power",
        freezer_kw / total_electric_kw,
        0.92,
    );
}

#[test]
fn passamonti_factory_water_side_table_6() {
    // Measured water-side mean readings and measured shaft power.
    let inlet = water(45.1);
    let outlet = water(50.3);
    let kg_s = 71. / 3600. * inlet.density_kg_m3();
    let heating_kw = kg_s * (outlet.enthalpy().value() - inlet.enthalpy().value()) / 1000.;
    compare("Factory water-side heating kW", heating_kw, 425.);
    compare(
        "Heating COP using measured shaft power",
        heating_kw / 100.3,
        4.23,
    );
}
