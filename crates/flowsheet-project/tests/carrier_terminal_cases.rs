//! Carrier terminal dispatch and shipping-delay acceptance cases.
use std::{ops::ControlFlow, path::Path};

use flowsheet_core::{UnitId, UnitKind, UnitSpec};
use flowsheet_project::{Project, ResultSet, StreamResult, solve_project};

const DELAY_H: f64 = 8.0;
const LOHC_HEADROOM_T: f64 = 40.0;
const AMMONIA_HEADROOM_T: f64 = 50.0;

fn stream<'a>(project: &Project, result: &'a ResultSet, name: &str) -> &'a StreamResult {
    let edge = project
        .flowsheet
        .streams()
        .find(|s| s.name == name)
        .unwrap();
    &result.streams[&edge.id]
}

fn component_flow(stream: &StreamResult, index: usize) -> f64 {
    stream.state.as_ref().map_or(0.0, |state| {
        stream.molar_flow_mol_s * state.mole_fractions[index]
    })
}

fn mass_t_h(stream: &StreamResult) -> f64 {
    stream.mass_flow_kg_s * 3.6
}

fn assert_close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-7 * expected.abs().max(1.0),
        "{actual:.12} must match {expected:.12}"
    );
}

fn scale_receipt(project: &mut Project, factor: f64) {
    let id = UnitId(1);
    let mut spec = project.flowsheet.unit(id).unwrap().spec.clone();
    let UnitSpec::Feed {
        molar_flow_mol_s: Some(ref mut rate),
        ..
    } = spec
    else {
        panic!("receipt must have a specified rate");
    };
    *rate *= factor;
    assert!(project.flowsheet.set_spec(id, spec));
}

fn set_dispatch(project: &mut Project, first: f64) {
    assert!(project.flowsheet.set_spec(
        UnitId(3),
        UnitSpec::Splitter {
            fraction_to_first: Some(first),
        }
    ));
}

fn solve(project: &Project) -> ResultSet {
    solve_project(
        project,
        &project.package.prepare().unwrap(),
        |_| ControlFlow::Continue(()),
        0,
    )
    .unwrap_or_else(|e| panic!("{}", e.message))
}

struct Case {
    name: &'static str,
    product: &'static str,
    receipt: &'static str,
    fresh_draw: &'static str,
    reactor: UnitId,
    recycle_divider: UnitId,
    conversion: f64,
    stoichiometry: [f64; 3],
    tight: bool,
}

impl Case {
    fn check(&self, project: &Project, result: &ResultSet) -> f64 {
        let s = |name| stream(project, result, name);
        let receipt = s(self.receipt);
        let reactor_feed = s("Reactor feed");
        let recycle = s("Recycle");
        let fresh_draw = s(self.fresh_draw);
        assert!(recycle.molar_flow_mol_s > 0.0);
        assert!(component_flow(recycle, 0) > 0.0);
        assert!(result.recycle.as_ref().unwrap().max_scaled_residual <= 1e-10);
        assert_close(
            reactor_feed.molar_flow_mol_s,
            fresh_draw.molar_flow_mol_s + recycle.molar_flow_mol_s,
        );
        let reaction = result.units[&self.reactor].reaction.as_ref().unwrap();
        let details = reaction.details.as_ref().unwrap();
        assert_eq!(reaction.extents_mol_s.len(), 1);
        let extent = reaction.extents_mol_s[0];
        assert!(extent > 0.0);
        assert!(reaction.standard_reaction_enthalpy_w > 0.0);
        // The independently tabulated molar masses can differ slightly
        // between reactants and products even when elemental moles close.
        assert!(reaction.mass_residual_kg_s.abs() < 5e-6 * reactor_feed.mass_flow_kg_s);
        assert!(details.max_scaled_element_residual < 1e-9);
        assert_close(
            details.reactions[0].key_conversion.unwrap(),
            self.conversion,
        );
        assert_close(
            extent,
            self.conversion * component_flow(reactor_feed, 0) / -self.stoichiometry[0],
        );

        let products: Vec<_> = project
            .flowsheet
            .streams()
            .filter(|s| project.flowsheet.unit(s.to.unit).unwrap().kind == UnitKind::Product)
            .map(|s| &result.streams[&s.id])
            .collect();
        for (index, coefficient) in self.stoichiometry.into_iter().enumerate() {
            assert_close(reaction.generation_mol_s[index], coefficient * extent);
            assert_close(
                products.iter().map(|s| component_flow(s, index)).sum(),
                component_flow(receipt, index) + coefficient * extent,
            );
        }
        assert_close(
            products.iter().map(|s| mass_t_h(s)).sum(),
            mass_t_h(receipt) + 3.6 * reaction.mass_residual_kg_s,
        );
        let enthalpy_rate = |s: &StreamResult| {
            s.state
                .as_ref()
                .map_or(0.0, |state| s.molar_flow_mol_s * state.enthalpy_j_mol)
        };
        let product_enthalpy: f64 = products.iter().map(|s| enthalpy_rate(s)).sum();
        let duty: f64 = result.units.values().map(|u| u.duty_w).sum();
        assert_close(
            product_enthalpy - enthalpy_rate(receipt) + reaction.standard_reaction_enthalpy_w,
            duty,
        );

        let product = s(self.product);
        assert!(product.molar_flow_mol_s > 0.0);
        let purity = product.state.as_ref().unwrap().mole_fractions[2];
        assert!(
            purity >= 0.999,
            "{} hydrogen mole fraction {purity}",
            self.name
        );
        assert_eq!(
            purity >= 0.9999,
            self.tight,
            "{} hydrogen mole fraction {purity}",
            self.name
        );
        println!(
            "{} at {:.0} t/h: H2 {:.6} mol%, product {:.4} mol/s, reactor feed {:.4} mol/s, recycle {:.4} mol/s, extent {:.4} mol/s",
            self.name,
            mass_t_h(receipt),
            100.0 * purity,
            product.molar_flow_mol_s,
            reactor_feed.molar_flow_mol_s,
            recycle.molar_flow_mol_s,
            extent
        );
        extent
    }

    fn run(&self, rates_t_h: [f64; 3], check_terminal: impl Fn(&Project, &ResultSet, f64)) {
        let filename = format!("{}.flowsheet.json", self.name);
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/stress-tests")
            .join(filename);
        let saved = std::env::temp_dir().join(format!(
            "{}-{}.flowsheet.json",
            self.name,
            std::process::id()
        ));
        let nominal = Project::load(&path).unwrap();
        let nominal_result = solve(&nominal);
        let nominal_rate = mass_t_h(stream(&nominal, &nominal_result, self.receipt));
        assert_close(nominal_rate, 10.0);
        let mut once_through = nominal.clone();
        assert!(once_through.flowsheet.set_spec(
            self.recycle_divider,
            UnitSpec::Splitter {
                fraction_to_first: Some(0.0),
            },
        ));
        let once_through_result = solve(&once_through);
        assert_eq!(
            stream(&once_through, &once_through_result, "Recycle").molar_flow_mol_s,
            0.0
        );
        let extent = |result: &ResultSet| {
            result.units[&self.reactor]
                .reaction
                .as_ref()
                .unwrap()
                .extents_mol_s[0]
        };
        assert!(extent(&nominal_result) > extent(&once_through_result));
        println!(
            "{}: nominal extent {:.4} mol/s once through and {:.4} mol/s with recycle",
            self.name,
            extent(&once_through_result),
            extent(&nominal_result)
        );
        for rate in rates_t_h {
            let mut project = nominal.clone();
            scale_receipt(&mut project, rate / nominal_rate);
            let result = solve(&project);
            assert_close(mass_t_h(stream(&project, &result, self.receipt)), rate);
            let extent = self.check(&project, &result);
            assert!(
                extent
                    > self.conversion
                        * component_flow(stream(&project, &result, self.fresh_draw), 0)
                        / -self.stoichiometry[0]
            );
            check_terminal(&project, &result, rate);
            project.results = Some(result);
            project.save(&saved).unwrap();
            let reopened = Project::load(&saved).unwrap();
            assert_eq!(reopened.to_json().unwrap(), project.to_json().unwrap());
        }
        std::fs::remove_file(saved).unwrap();
    }
}

fn check_pipe(inlet: &StreamResult, delivery: &StreamResult) {
    let incoming = inlet.state.as_ref().unwrap().pressure_pa;
    let outgoing = delivery.state.as_ref().unwrap().pressure_pa;
    assert!(outgoing < incoming);
    assert_close(delivery.molar_flow_mol_s, inlet.molar_flow_mol_s);
}

#[test]
fn lohc_import_and_carrier_return() {
    for tight in [false, true] {
        let name = if tight {
            "lohc-simultaneous"
        } else {
            "lohc-unloading"
        };
        Case {
            name,
            product: "Hydrogen pipeline delivery",
            receipt: "Rich carrier receipt",
            fresh_draw: "Fresh carrier draw",
            reactor: UnitId(6),
            recycle_divider: UnitId(14),
            conversion: 0.72,
            stoichiometry: [-1.0, 1.0, 3.0],
            tight,
        }
        .run([5.0, 10.0, 15.0], |project, result, receipt| {
            let s = |name| stream(project, result, name);
            check_pipe(s("Hydrogen line inlet"), s("Hydrogen pipeline delivery"));
            assert_close(
                component_flow(s("Recycle"), 0),
                0.99 * 0.93 * component_flow(s("Knockout liquid"), 0),
            );
            let rich = mass_t_h(s("Rich tank accumulation"));
            let draw = mass_t_h(s("Fresh carrier draw"));
            assert_close(rich, if tight { 0.0 } else { 0.80 } * receipt);
            assert_close(receipt, rich + draw);
            let lean_name = if tight { "Lean carrier backloading" } else { "Lean tank accumulation" };
            let lean = s(lean_name);
            assert!(lean.state.as_ref().unwrap().mole_fractions[1] > 0.99);
            assert_eq!(lean.state.as_ref().unwrap().vapor_fraction, Some(0.0));
            let lean_rate = mass_t_h(lean);
            let demand = lean_rate * DELAY_H;
            let fills_in = LOHC_HEADROOM_T / lean_rate;
            let planned_draw = draw * (LOHC_HEADROOM_T / demand).min(1.0);
            let overflows = tight && receipt >= 10.0;
            assert_eq!(fills_in < DELAY_H, overflows);
            if overflows {
                let mut delayed = project.clone();
                set_dispatch(&mut delayed, 1.0 - planned_draw / receipt);
                let reduced = solve(&delayed);
                assert_close(
                    mass_t_h(stream(&delayed, &reduced, lean_name)) * DELAY_H,
                    LOHC_HEADROOM_T,
                );
                assert_close(
                    mass_t_h(stream(&delayed, &reduced, "Rich tank accumulation")) * DELAY_H,
                    (receipt - planned_draw) * DELAY_H,
                );
            }
            println!(
                "{name} delay at {receipt:.0} t/h: lean {lean_rate:.4} t/h, eight-hour inventory {demand:.3} t, headroom fills in {fills_in:.3} h, planned rich draw {planned_draw:.3} t/h"
            );
        });
    }
}

#[test]
fn ammonia_import_and_cracking() {
    for tight in [false, true] {
        let name = if tight {
            "ammonia-cracker-priority"
        } else {
            "ammonia-liquid-priority"
        };
        Case {
            name,
            product: "Hydrogen product",
            receipt: "Ammonia receipt",
            fresh_draw: "Fresh cracker draw",
            reactor: UnitId(8),
            recycle_divider: UnitId(14),
            conversion: 0.75,
            stoichiometry: [-2.0, 1.0, 3.0],
            tight,
        }
        .run([5.0, 10.0, 20.0], |project, result, receipt| {
            let s = |name| stream(project, result, name);
            let liquid = s("Liquid export");
            assert_close(
                component_flow(s("Recycle"), 0),
                0.98 * 0.92 * component_flow(s("Cooled effluent"), 0),
            );
            let cracker = mass_t_h(s("Fresh cracker draw"));
            let ppm = s("Hydrogen product").state.as_ref().unwrap().mole_fractions[0] * 1e6;
            assert!(ppm <= 10.0);
            assert_eq!(ppm <= 1.0, tight);
            check_pipe(s("Liquid header inlet"), liquid);
            assert_eq!(liquid.state.as_ref().unwrap().vapor_fraction, Some(0.0));
            assert_close(mass_t_h(liquid) / receipt, if tight { 0.30 } else { 0.80 });

            // During the shipping delay the export flow goes to inventory and
            // the cracker continues to draw the same amount.
            let inventory = (receipt - cracker) * DELAY_H;
            assert_close(inventory, mass_t_h(liquid) * DELAY_H);
            let fills_in = AMMONIA_HEADROOM_T / mass_t_h(liquid);
            let overflows = !tight && receipt >= 10.0;
            assert_eq!(fills_in < DELAY_H, overflows);
            let max_receipt = receipt.min(cracker + AMMONIA_HEADROOM_T / DELAY_H);
            if overflows {
                let mut delayed = project.clone();
                scale_receipt(&mut delayed, max_receipt / receipt);
                set_dispatch(&mut delayed, (max_receipt - cracker) / max_receipt);
                let reduced = solve(&delayed);
                assert_close(mass_t_h(stream(&delayed, &reduced, "Fresh cracker draw")), cracker);
                assert_close(
                    mass_t_h(stream(&delayed, &reduced, "Liquid export")) * DELAY_H,
                    AMMONIA_HEADROOM_T,
                );
            }
            println!(
                "{name} delay at {receipt:.0} t/h: NH3 {ppm:.4} ppm mol, liquid export {:.2} t/h, eight-hour inventory {inventory:.2} t, headroom fills in {fills_in:.3} h, planned receipt {max_receipt:.3} t/h",
                mass_t_h(liquid)
            );
        });
    }
}
