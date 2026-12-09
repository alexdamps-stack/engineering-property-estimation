//! Rate-based packed absorber (#241) through the project solve entry point.

use std::ops::ControlFlow;

use flowsheet_core::units::columns::sieve_tray::{SieveTrayGeometry, SieveTraySpec};
use flowsheet_core::units::{
    ColumnSpec,
    columns::{
        AbsorberSpec, ColumnInternals,
        packing::{
            PackedCalculation, PackedSectionBasis, PackedSectionSpec, RateBasedSpec,
            SpecifiedPackedHydraulics, StageRounding,
        },
        packing_data::{
            FloodingCorrelation, MassTransferCorrelation, Packing, PressureDropCorrelation,
        },
    },
};
use flowsheet_core::{PortRef, StreamId, UnitId, UnitKind, UnitSpec};
use flowsheet_project::{
    CubicVariantChoice, PackageSelection, Project, ResultSet, SolveFailure, solve_project,
};
use serde_json::Value;

const FIXTURE: &str = include_str!("../../../validation/columns/rate-based-v1.json");
const COUPLED_FIXTURE: &str =
    include_str!("../../../validation/columns/rate-based-coupled-pressure-v1.json");
const SPECIFIED_FIXTURE: &str =
    include_str!("../../../validation/columns/rate-based-specified-hydraulics-v1.json");

fn number(value: &Value) -> f64 {
    value.as_f64().unwrap()
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect()
}

#[derive(Clone, Copy)]
struct Inlet<'a> {
    temperature_k: f64,
    pressure_pa: f64,
    molar_flow_mol_s: f64,
    z: &'a [f64],
}

struct Rig {
    project: Project,
    column: UnitId,
    gas: UnitId,
    outlets: [StreamId; 2],
}

impl Rig {
    fn new(
        variant: CubicVariantChoice,
        ids: &[&str],
        spec: AbsorberSpec,
        gas: Inlet,
        liquid: Inlet,
    ) -> Self {
        let mut project = Project::new(PackageSelection::zero_interactions(
            variant,
            ids.iter().map(|s| s.to_string()).collect(),
            "zero interactions in the independent rate-based references",
        ));
        let fs = &mut project.flowsheet;
        let column = fs.add_unit(UnitKind::Absorber);
        fs.set_spec(column, UnitSpec::Columns(ColumnSpec::Absorber(spec)));
        let mut feeds = Vec::new();
        for (index, inlet) in [gas, liquid].into_iter().enumerate() {
            let fs = &mut project.flowsheet;
            let feed = fs.add_unit(UnitKind::Feed);
            fs.set_spec(
                feed,
                UnitSpec::Feed {
                    temperature_k: Some(inlet.temperature_k),
                    pressure_pa: Some(inlet.pressure_pa),
                    molar_flow_mol_s: Some(inlet.molar_flow_mol_s),
                },
            );
            fs.connect(PortRef::new(feed, 0), PortRef::new(column, index))
                .unwrap();
            project.feeds.insert(feed, inlet.z.to_vec());
            feeds.push(feed);
        }
        let fs = &mut project.flowsheet;
        let outlets = [2, 3].map(|port| {
            let product = fs.add_unit(UnitKind::Product);
            fs.connect(PortRef::new(column, port), PortRef::new(product, 0))
                .unwrap()
        });
        Self {
            project,
            column,
            gas: feeds[0],
            outlets,
        }
    }

    fn solve(&self) -> Result<ResultSet, SolveFailure> {
        solve_project(
            &self.project,
            &self.project.package.prepare().unwrap(),
            |_| ControlFlow::Continue(()),
            0,
        )
    }

    fn spec(&self) -> AbsorberSpec {
        match &self.project.flowsheet.unit(self.column).unwrap().spec {
            UnitSpec::Columns(ColumnSpec::Absorber(spec)) => spec.clone(),
            _ => unreachable!(),
        }
    }

    fn edit(&mut self, change: impl FnOnce(&mut AbsorberSpec)) {
        let mut spec = self.spec();
        change(&mut spec);
        self.project
            .flowsheet
            .set_spec(self.column, UnitSpec::Columns(ColumnSpec::Absorber(spec)));
    }

    fn edit_rate(&mut self, change: impl FnOnce(&mut RateBasedSpec)) {
        self.edit(|spec| match &mut spec.calculation {
            PackedCalculation::RateBased(rate) => change(rate),
            PackedCalculation::Equilibrium => unreachable!(),
        });
    }

    fn issue_fields(&self) -> Vec<&'static str> {
        self.project
            .flowsheet
            .unit(self.column)
            .unwrap()
            .issues()
            .iter()
            .map(|i| i.field)
            .collect()
    }
}

fn packed(height_m: f64, rate: RateBasedSpec) -> AbsorberSpec {
    AbsorberSpec {
        pressure_pa: None,
        internals: ColumnInternals::Packed(PackedSectionSpec {
            packing: None,
            hetp_m: None,
            basis: PackedSectionBasis::PackedHeight {
                height_m: Some(height_m),
                rounding: StageRounding::Nearest,
            },
        }),
        calculation: PackedCalculation::RateBased(rate),
    }
}

#[test]
fn equilibrium_absorber_solves_the_nitrogen_methanol_water_feed() {
    for variant in [
        CubicVariantChoice::PengRobinson,
        CubicVariantChoice::PengRobinsonBostonMathias,
    ] {
        let rig = Rig::new(
            variant,
            &["nitrogen", "methanol", "water"],
            AbsorberSpec {
                pressure_pa: Some(1e6),
                internals: ColumnInternals::Trays(5),
                calculation: PackedCalculation::Equilibrium,
            },
            Inlet {
                temperature_k: 300.0,
                pressure_pa: 1e6,
                molar_flow_mol_s: 60.0,
                z: &[0.995, 0.005, 0.0],
            },
            Inlet {
                temperature_k: 300.0,
                pressure_pa: 1e6,
                molar_flow_mol_s: 35.0,
                z: &[0.0, 0.0, 1.0],
            },
        );
        let result = rig.solve().unwrap();
        let column = &result.units[&rig.column];
        assert!(column.max_scaled_component_residual.unwrap() < 1e-9);
        assert!(column.scaled_energy_residual.unwrap().abs() < 1e-9);
        assert_eq!(
            column.absorber.as_ref().unwrap().stage_temperatures_k.len(),
            5
        );
    }
}

fn inlet(value: &Value) -> (Vec<f64>, [f64; 3]) {
    (
        value["z"].as_array().unwrap().iter().map(number).collect(),
        [
            number(&value["temperature_K"]),
            number(&value["pressure_Pa"]),
            number(&value["molar_flow_mol_s"]),
        ],
    )
}

fn fixture_rig(case: &Value) -> Rig {
    let variant = match case["variant"].as_str().unwrap() {
        "PR" => CubicVariantChoice::PengRobinson,
        "PR-BM" => CubicVariantChoice::PengRobinsonBostonMathias,
        other => panic!("unexpected variant {other}"),
    };
    let ids = strings(&case["ids"]);
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    let mut spec = packed(
        number(&case["packed_height_m"]),
        RateBasedSpec {
            diameter_m: Some(number(&case["diameter_m"])),
            segments: case["segments"].as_u64().unwrap() as u16,
            packing: match case["packing"].as_str().unwrap() {
                "metal_pall_ring_25" => Packing::MetalPallRing25,
                "metal_pall_ring_50" => Packing::MetalPallRing50,
                other => panic!("unexpected packing {other}"),
            },
            interfacial_area_factor: number(&case["area_factor"]),
            couple_pressure_drop: case["couple_pressure_drop"].as_bool().unwrap_or(false)
                || case["specified_hydraulics"].is_object(),
            pressure_drop_correlation: if case["specified_hydraulics"].is_object() {
                PressureDropCorrelation::VendorRating
            } else {
                PressureDropCorrelation::Robbins1991
            },
            flooding_correlation: if case["specified_hydraulics"].is_object() {
                FloodingCorrelation::VendorRating
            } else {
                FloodingCorrelation::KisterGill
            },
            specified_hydraulics: case["specified_hydraulics"].as_object().map(|rating| {
                SpecifiedPackedHydraulics {
                    pressure_drop_pa: Some(number(&rating["pressure_drop_pa"])),
                    flood_gas_flow_kg_s: Some(number(&rating["flood_gas_flow_kg_s"])),
                }
            }),
            critical_surface_tension_n_m: Some(number(&case["critical_surface_tension_N_m"])),
            gas_transport_neglected: strings(&case["gas_neglected"]),
            liquid_transport_neglected: strings(&case["liquid_neglected"]),
            ..Default::default()
        },
    );
    spec.pressure_pa = Some(number(&case["pressure_Pa"]));
    let (gz, [gt, gp, gf]) = inlet(&case["gas"]);
    let (lz, [lt, lp, lf]) = inlet(&case["liquid"]);
    Rig::new(
        variant,
        &ids,
        spec,
        Inlet {
            temperature_k: gt,
            pressure_pa: gp,
            molar_flow_mol_s: gf,
            z: &gz,
        },
        Inlet {
            temperature_k: lt,
            pressure_pa: lp,
            molar_flow_mol_s: lf,
            z: &lz,
        },
    )
}

#[test]
fn segment_profiles_match_independent_references() {
    let fixtures = [FIXTURE, COUPLED_FIXTURE, SPECIFIED_FIXTURE]
        .map(|source| serde_json::from_str::<Value>(source).unwrap());
    for (fixture, case) in fixtures.iter().flat_map(|fixture| {
        fixture["cases"]
            .as_array()
            .unwrap()
            .iter()
            .map(move |case| (fixture, case))
    }) {
        let mut rig = fixture_rig(case);
        let result = rig
            .solve()
            .unwrap_or_else(|e| panic!("{}: {}", case["id"], e.message));
        let id = case["id"].as_str().unwrap();
        let compare = |field: &str, what: &str, actual: f64, expected: f64| {
            let range = &fixture["tolerances"][field];
            let tolerance = number(&range[0]) + number(&range[1]) * expected.abs();
            assert!(
                (actual - expected).abs() <= tolerance,
                "{id} {what}: {actual} differs from {expected} by more than {tolerance}"
            );
        };
        let unit = &result.units[&rig.column];
        assert_eq!(unit.duty_w, 0.0);
        assert!(unit.max_scaled_component_residual.unwrap() < 1e-9);
        assert!(unit.scaled_energy_residual.unwrap().abs() < 1e-9);
        let absorber = unit.absorber.as_ref().unwrap();
        let rate = absorber.rate_based.as_ref().unwrap();
        let profiles = &case["profiles"];
        let scalar = |key: &str, actual: &[f64], field: &str| {
            let expected = profiles[key].as_array().unwrap();
            assert_eq!(actual.len(), expected.len(), "{id} {key}");
            for (k, (a, e)) in actual.iter().zip(expected).enumerate() {
                compare(field, &format!("{key}[{k}]"), *a, number(e));
            }
        };
        let vector = |key: &str, actual: &[Vec<f64>], field: &str| {
            let expected = profiles[key].as_array().unwrap();
            for (k, (a, e)) in actual.iter().zip(expected).enumerate() {
                for (i, (a, e)) in a.iter().zip(e.as_array().unwrap()).enumerate() {
                    compare(field, &format!("{key}[{k}][{i}]"), *a, number(e));
                }
            }
        };
        scalar(
            "vapor_temperatures_K",
            &rate.vapor_temperatures_k,
            "temperature_K",
        );
        scalar(
            "liquid_temperatures_K",
            &rate.liquid_temperatures_k,
            "temperature_K",
        );
        scalar(
            "interface_temperatures_K",
            &rate.interface_temperatures_k,
            "temperature_K",
        );
        scalar(
            "vapor_flows_mol_s",
            &rate.vapor_flows_mol_s,
            "molar_flow_mol_s",
        );
        scalar(
            "liquid_flows_mol_s",
            &rate.liquid_flows_mol_s,
            "molar_flow_mol_s",
        );
        vector("vapor_z", &rate.vapor_mole_fractions, "composition");
        vector("liquid_z", &rate.liquid_mole_fractions, "composition");
        vector("fluxes_mol_s", &rate.fluxes_mol_s, "flux_mol_s");
        let (gas_z, [_, _, gas_flow]) = inlet(&case["gas"]);
        let (liquid_z, [_, _, liquid_flow]) = inlet(&case["liquid"]);
        let segments = rate.fluxes_mol_s.len();
        let balance_tol = 2e-10 * (gas_flow + liquid_flow);
        for (j, fluxes) in rate.fluxes_mol_s.iter().enumerate() {
            for (i, &flux) in fluxes.iter().enumerate() {
                let v_out = rate.vapor_mole_fractions[j][i] * rate.vapor_flows_mol_s[j];
                let v_in = if j + 1 == segments {
                    gas_z[i] * gas_flow
                } else {
                    rate.vapor_mole_fractions[j + 1][i] * rate.vapor_flows_mol_s[j + 1]
                };
                let l_out = rate.liquid_mole_fractions[j][i] * rate.liquid_flows_mol_s[j];
                let l_in = if j == 0 {
                    liquid_z[i] * liquid_flow
                } else {
                    rate.liquid_mole_fractions[j - 1][i] * rate.liquid_flows_mol_s[j - 1]
                };
                assert!(
                    (v_in - v_out - flux).abs() <= balance_tol,
                    "{id} vapor {j}/{i}"
                );
                assert!(
                    (l_in - l_out + flux).abs() <= balance_tol,
                    "{id} liquid {j}/{i}"
                );
            }
        }
        scalar(
            "interfacial_area_m2_m3",
            &rate.interfacial_area_m2_m3,
            "hydraulics",
        );
        scalar("flooding_fractions", &rate.flooding_fractions, "hydraulics");
        scalar(
            "pressure_drops_Pa_m",
            &rate.pressure_drops_pa_m,
            "hydraulics",
        );
        compare(
            "hydraulics",
            "pressure drop",
            rate.pressure_drop_pa,
            number(&case["pressure_drop_Pa"]),
        );
        let drops = profiles["pressure_drops_Pa_m"].as_array().unwrap();
        let pressures = &rate.estimated_boundary_pressures_pa;
        let specified = case["specified_hydraulics"].is_object();
        let coupled = case["couple_pressure_drop"].as_bool().unwrap_or(false) || specified;
        assert_eq!(rate.hydraulics_specified, specified);
        assert_eq!(rate.pressure_drop_coupled, coupled);
        let top = number(&case["pressure_Pa"]);
        let segment_height = number(&case["packed_height_m"]) / drops.len() as f64;
        assert_eq!(pressures.len(), drops.len() + 1);
        assert_eq!(pressures[0], top);
        for (boundaries, drop) in pressures.windows(2).zip(drops) {
            compare(
                "hydraulics",
                "segment boundary pressure difference",
                (boundaries[1] - boundaries[0]) / segment_height,
                number(drop),
            );
        }
        let pressure_balance_tolerance = if coupled { 1e-6 } else { 1e-8 };
        assert!(
            (pressures.last().unwrap() - top - rate.pressure_drop_pa).abs()
                <= pressure_balance_tolerance
        );
        if coupled {
            let expected = case["boundary_pressures_Pa"].as_array().unwrap();
            assert_eq!(pressures.len(), expected.len());
            for (index, (&actual, reference)) in pressures.iter().zip(expected).enumerate() {
                // Compare rise relative to the specified top pressure so the
                // tolerance scales with the hydraulic effect, not the base pressure.
                compare(
                    "hydraulics",
                    &format!("boundary pressure rise {index}"),
                    actual - top,
                    number(reference) - top,
                );
            }
        }
        compare(
            "hydraulics",
            "max flooding",
            rate.max_flooding_fraction,
            number(&case["max_flooding_fraction"]),
        );
        assert_eq!(absorber.stage_temperatures_k, rate.liquid_temperatures_k);
        assert_eq!(
            absorber.packed_height_m,
            Some(number(&case["packed_height_m"]))
        );
        assert!(
            unit.warnings
                .iter()
                .any(|w| w.contains("neglect trace components"))
        );
        for (k, expected) in case["outlets"].as_array().unwrap().iter().enumerate() {
            let stream = &result.streams[&rig.outlets[k]];
            compare(
                "molar_flow_mol_s",
                "outlet flow",
                stream.molar_flow_mol_s,
                number(&expected["molar_flow_mol_s"]),
            );
            let state = stream.state.as_ref().unwrap();
            let outlet_boundary = if coupled && k == 1 {
                pressures.len() - 1
            } else {
                0
            };
            assert_eq!(state.pressure_pa, pressures[outlet_boundary]);
            compare(
                "temperature_K",
                "outlet T",
                state.temperature_k,
                number(&expected["temperature_K"]),
            );
            for (a, e) in state
                .mole_fractions
                .iter()
                .zip(expected["z"].as_array().unwrap())
            {
                compare("composition", "outlet z", *a, number(e));
            }
        }
        // Methanol is absorbed: less leaves with the gas than enters.
        let top = &result.streams[&rig.outlets[0]];
        let gas_in = number(&case["gas"]["molar_flow_mol_s"]) * number(&case["gas"]["z"][1]);
        assert!(top.molar_flow_mol_s * top.state.as_ref().unwrap().mole_fractions[1] < gas_in);

        // Project round trip with the rate-based record and its results.
        rig.project.results = Some(result);
        let saved = rig.project.to_json().unwrap();
        let reopened = Project::from_json(&saved).unwrap();
        assert_eq!(reopened.to_json().unwrap(), saved);
        let mut legacy: Value = serde_json::from_str(&saved).unwrap();
        let profile =
            &mut legacy["results"]["units"][rig.column.0.to_string()]["absorber"]["rate_based"];
        assert!(
            profile
                .as_object_mut()
                .unwrap()
                .remove("estimated_boundary_pressures_pa")
                .is_some()
        );
        profile
            .as_object_mut()
            .unwrap()
            .remove("pressure_drop_coupled");
        profile
            .as_object_mut()
            .unwrap()
            .remove("hydraulics_specified");
        let legacy_saved = serde_json::to_string(&legacy).unwrap();
        let reopened_legacy = Project::from_json(&legacy_saved).unwrap();
        let rate = reopened_legacy.results.as_ref().unwrap().units[&rig.column]
            .absorber
            .as_ref()
            .unwrap()
            .rate_based
            .as_ref()
            .unwrap();
        assert!(rate.estimated_boundary_pressures_pa.is_empty());
        assert!(!rate.pressure_drop_coupled);
        assert!(!rate.hydraulics_specified);
        assert_eq!(
            reopened.flowsheet.unit(rig.column).unwrap().spec,
            rig.project.flowsheet.unit(rig.column).unwrap().spec
        );
    }
}

#[test]
fn rating_warnings_identify_the_controlling_segments() {
    let fixture: Value = serde_json::from_str(SPECIFIED_FIXTURE).unwrap();
    let mut rig = fixture_rig(&fixture["cases"][0]);
    rig.edit_rate(|rate| {
        rate.max_pressure_drop_pa_m = Some(1.0);
        rate.max_flooding_fraction = Some(0.001);
    });
    let result = rig.solve().unwrap();
    let unit = &result.units[&rig.column];
    let rate = unit.absorber.as_ref().unwrap().rate_based.as_ref().unwrap();
    assert!(rate.pressure_drop_margin_pa_m.unwrap() < 0.0);
    assert!(rate.flooding_margin.unwrap() < 0.0);
    // The supplied pressure drop is uniform, so the top segment wins the tie.
    assert!(
        unit.warnings
            .iter()
            .any(|w| { w.contains("segment 1: pressure drop exceeds the rating target") })
    );
    let peak = rate
        .flooding_fractions
        .iter()
        .position(|&value| value == rate.max_flooding_fraction)
        .unwrap()
        + 1;
    assert!(unit.warnings.iter().any(|w| {
        w.contains(&format!(
            "segment {peak}: flood fraction exceeds the rating target"
        ))
    }));
}

#[test]
fn specified_hydraulics_check_the_rating_pressure_and_flood_limits() {
    let fixture: Value = serde_json::from_str(SPECIFIED_FIXTURE).unwrap();
    let case = &fixture["cases"][0];

    let mut rig = fixture_rig(case);
    rig.edit_rate(|rate| rate.specified_hydraulics = Some(SpecifiedPackedHydraulics::default()));
    assert!(rig.issue_fields().contains(&"specified bed pressure drop"));
    assert!(rig.issue_fields().contains(&"rated gas flow at flooding"));

    let mut rig = fixture_rig(case);
    rig.edit_rate(|rate| {
        rate.pressure_drop_correlation = PressureDropCorrelation::Robbins1991;
        rate.flooding_correlation = FloodingCorrelation::KisterGill;
        rate.specified_hydraulics = None;
    });
    let error = rig.solve().unwrap_err();
    assert!(
        error
            .message
            .contains("segment 1: Robbins pressure drop and Kister–Gill flood capacity")
            && error
                .message
                .contains("hydraulic midpoint pressure 800000 Pa"),
        "{}",
        error.message
    );

    for (drop, flood, message) in [
        (20_000.0, 0.8, "exceeds the gas inlet pressure"),
        (1_200.0, 0.1, "flooding exceeded"),
    ] {
        let mut rig = fixture_rig(case);
        rig.edit_rate(|rate| {
            rate.specified_hydraulics = Some(SpecifiedPackedHydraulics {
                pressure_drop_pa: Some(drop),
                flood_gas_flow_kg_s: Some(flood),
            });
        });
        let error = rig.solve().unwrap_err();
        assert!(error.message.contains(message), "{}", error.message);
    }
}

#[test]
fn coupled_supplied_drop_checks_kister_gill_at_the_hydraulic_midpoint() {
    let fixture: Value = serde_json::from_str(SPECIFIED_FIXTURE).unwrap();
    let mut case = fixture["cases"][0].clone();
    // Six segments with 100 Pa of drop each. The final midpoint is at the
    // Kister–Gill limit even though the bed bottom is above it.
    case["pressure_Pa"] = Value::from(299_450.0);
    let mut rig = fixture_rig(&case);
    rig.edit_rate(|rate| {
        rate.flooding_correlation = FloodingCorrelation::KisterGill;
        rate.specified_hydraulics = Some(SpecifiedPackedHydraulics {
            pressure_drop_pa: Some(600.0),
            flood_gas_flow_kg_s: None,
        });
    });
    let result = rig.solve().unwrap();
    let profile = result.units[&rig.column]
        .absorber
        .as_ref()
        .unwrap()
        .rate_based
        .as_ref()
        .unwrap();
    assert_eq!(profile.estimated_boundary_pressures_pa[6], 300_050.0);
    assert_eq!(profile.pressure_drop_pa, 600.0);

    rig.edit(|spec| spec.pressure_pa = Some(299_451.0));
    let error = rig.solve().unwrap_err();
    assert!(
        error
            .message
            .contains("segment 6: Kister–Gill flood capacity")
            && error
                .message
                .contains("hydraulic midpoint pressure 300001 Pa"),
        "{}",
        error.message
    );
}

#[test]
fn fuller_pressure_limit_uses_the_bulk_vapor_outlet() {
    let fixture: Value = serde_json::from_str(SPECIFIED_FIXTURE).unwrap();
    let mut case = fixture["cases"][0].clone();
    let top_pressure = 1_995_000.0_f64;
    case["pressure_Pa"] = Value::from(top_pressure);
    case["gas"]["pressure_Pa"] = Value::from(2_010_000.0);
    case["liquid"]["pressure_Pa"] = Value::from(2_010_000.0);
    let mut rig = fixture_rig(&case);
    rig.edit_rate(|rate| {
        rate.specified_hydraulics.as_mut().unwrap().pressure_drop_pa = Some(6_000.0);
    });
    let result = rig.solve().unwrap();
    let profile = result.units[&rig.column]
        .absorber
        .as_ref()
        .unwrap()
        .rate_based
        .as_ref()
        .unwrap();
    assert_eq!(profile.estimated_boundary_pressures_pa[5], 2_000_000.0);
    assert_eq!(profile.estimated_boundary_pressures_pa[6], 2_001_000.0);
    assert_eq!(profile.pressure_drop_pa, 6_000.0);
    assert!(profile.hydraulics_specified);

    rig.edit(|spec| spec.pressure_pa = Some(top_pressure.next_up()));
    let error = rig.solve().unwrap_err();
    assert!(
        error
            .message
            .contains("segment 6: bulk vapor outlet pressure")
            && error
                .message
                .contains("Fuller gas diffusivity ceiling of 20 bar absolute"),
        "{}",
        error.message
    );

    rig.edit_rate(|rate| rate.couple_pressure_drop = false);
    assert!(rig.solve().is_ok());
    rig.edit(|spec| spec.pressure_pa = Some(2_000_000.0_f64.next_up()));
    let error = rig.solve().unwrap_err();
    assert!(
        error
            .message
            .contains("segment 1: bulk vapor outlet pressure")
            && error
                .message
                .contains("Fuller gas diffusivity ceiling of 20 bar absolute"),
        "{}",
        error.message
    );

    rig.edit(|spec| spec.pressure_pa = Some(2_000_000.0));
    rig.edit_rate(|rate| {
        rate.couple_pressure_drop = true;
        rate.pressure_drop_correlation = PressureDropCorrelation::Stichlmair1989;
        rate.flooding_correlation = FloodingCorrelation::Stichlmair1989;
        rate.specified_hydraulics = None;
    });
    let error = rig.solve().unwrap_err();
    assert!(
        error
            .message
            .contains("segment 2: bulk vapor outlet pressure")
            && error
                .message
                .contains("Fuller gas diffusivity ceiling of 20 bar absolute"),
        "{}",
        error.message
    );
}

#[test]
fn pressure_drop_and_flood_capacity_can_use_different_methods() {
    let fixture: Value = serde_json::from_str(SPECIFIED_FIXTURE).unwrap();
    let mut rig = fixture_rig(&fixture["cases"][0]);
    rig.edit_rate(|rate| {
        rate.pressure_drop_correlation = PressureDropCorrelation::BilletSchultes1999;
        rate.max_pressure_drop_pa_m = Some(1.0);
        rate.max_flooding_fraction = Some(0.70);
    });
    let saved = rig.project.to_json().unwrap();
    let reopened = Project::from_json(&saved).unwrap();
    assert_eq!(
        reopened.flowsheet.unit(rig.column).unwrap().spec,
        rig.project.flowsheet.unit(rig.column).unwrap().spec
    );
    let result = rig.solve().unwrap();
    let profile = result.units[&rig.column]
        .absorber
        .as_ref()
        .unwrap()
        .rate_based
        .as_ref()
        .unwrap();
    assert!(profile.pressure_drop_pa > 0.0);
    assert!(profile.pressure_drop_coupled);
    assert!(profile.max_flooding_fraction < 0.70);
    assert_eq!(
        profile.liquid_holdup_fractions.len(),
        profile.pressure_drops_pa_m.len()
    );
    assert!(
        profile
            .liquid_holdup_fractions
            .iter()
            .all(|h| *h > 0.0 && *h < 0.96)
    );
    let max_drop = profile
        .pressure_drops_pa_m
        .iter()
        .copied()
        .fold(0.0, f64::max);
    assert_eq!(profile.pressure_drop_margin_pa_m, Some(1.0 - max_drop));
    assert_eq!(
        profile.flooding_margin,
        Some(0.70 - profile.max_flooding_fraction)
    );
    assert!(
        (profile.estimated_boundary_pressures_pa.last().unwrap()
            - profile.estimated_boundary_pressures_pa[0]
            - profile.pressure_drop_pa)
            .abs()
            < 1e-6
    );
    rig.edit_rate(|rate| rate.flooding_correlation = FloodingCorrelation::KisterGill);
    let error = rig.solve().unwrap_err();
    assert!(
        error
            .message
            .contains("segment 1: Kister–Gill flood capacity")
            && error
                .message
                .contains("hydraulic midpoint pressure 800000 Pa"),
        "{}",
        error.message
    );
    rig.edit_rate(|rate| {
        rate.flooding_correlation = FloodingCorrelation::VendorRating;
        rate.pressure_drop_correlation = PressureDropCorrelation::Robbins1991;
    });
    let error = rig.solve().unwrap_err();
    assert!(
        error
            .message
            .contains("segment 1: Robbins pressure drop not suitable")
            && error
                .message
                .contains("hydraulic midpoint pressure 800000 Pa"),
        "{}",
        error.message
    );

    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    let mut rig = fixture_rig(&fixture["cases"][0]);
    rig.edit_rate(|rate| {
        rate.pressure_drop_correlation = PressureDropCorrelation::VendorRating;
        rate.specified_hydraulics = Some(SpecifiedPackedHydraulics {
            pressure_drop_pa: Some(100.0),
            flood_gas_flow_kg_s: None,
        });
    });
    let result = rig.solve().unwrap();
    let profile = result.units[&rig.column]
        .absorber
        .as_ref()
        .unwrap()
        .rate_based
        .as_ref()
        .unwrap();
    assert!((profile.pressure_drop_pa - 100.0).abs() < 1e-8);
    assert!(profile.liquid_holdup_fractions.is_empty());
    assert!(!profile.pressure_drop_coupled);
}

#[test]
fn stichlmair_couples_pressure_and_predicts_capacity_above_three_bar() {
    let fixture: Value = serde_json::from_str(SPECIFIED_FIXTURE).unwrap();
    for (packing, top_pressure) in [
        (Packing::MetalPallRing25, 8e5),
        (Packing::MetalPallRing50, 8e5),
        (Packing::MetalPallRing50, 1.95e6),
    ] {
        let mut case = fixture["cases"][0].clone();
        case["pressure_Pa"] = Value::from(top_pressure);
        case["gas"]["pressure_Pa"] = Value::from(top_pressure + 10_000.0);
        case["liquid"]["pressure_Pa"] = Value::from(top_pressure + 10_000.0);
        let mut rig = fixture_rig(&case);
        rig.edit_rate(|rate| {
            rate.packing = packing;
            rate.pressure_drop_correlation = PressureDropCorrelation::Stichlmair1989;
            rate.flooding_correlation = FloodingCorrelation::Stichlmair1989;
            rate.specified_hydraulics = None;
        });
        assert!(rig.issue_fields().is_empty());
        let saved = rig.project.to_json().unwrap();
        rig.project = Project::from_json(&saved).unwrap();
        let PackedCalculation::RateBased(rate) = rig.spec().calculation else {
            panic!("expected a rate-based absorber");
        };
        assert_eq!(
            rate.pressure_drop_correlation,
            PressureDropCorrelation::Stichlmair1989
        );
        assert_eq!(
            rate.flooding_correlation,
            FloodingCorrelation::Stichlmair1989
        );
        let result = rig.solve().unwrap();
        let unit = &result.units[&rig.column];
        assert!(unit.max_scaled_component_residual.unwrap() < 1e-9);
        assert!(unit.scaled_energy_residual.unwrap().abs() < 1e-9);
        let profile = unit.absorber.as_ref().unwrap().rate_based.as_ref().unwrap();
        assert!(profile.pressure_drop_coupled);
        assert!(!profile.hydraulics_specified);
        assert!(profile.pressure_drop_pa > 0.0);
        assert_eq!(
            profile.liquid_holdup_fractions.len(),
            profile.pressure_drops_pa_m.len()
        );
        assert!(
            profile
                .liquid_holdup_fractions
                .iter()
                .all(|h| *h > 0.0 && *h < 0.96)
        );
        assert!((0.0..1.0).contains(&profile.max_flooding_fraction));
        let bounds = &profile.estimated_boundary_pressures_pa;
        assert_eq!(bounds[0], top_pressure);
        assert!(bounds.windows(2).all(|p| p[0] < p[1]));
        assert!((bounds.last().unwrap() - bounds[0] - profile.pressure_drop_pa).abs() < 1e-6);
    }
}

#[test]
fn coupled_rate_based_pressures_close_the_hydraulic_and_energy_balances() {
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let mut rig = fixture_rig(case);
        let fixed = rig.solve().unwrap();
        rig.edit_rate(|rate| rate.couple_pressure_drop = true);
        let result = rig.solve().unwrap();
        let unit = &result.units[&rig.column];
        assert!(unit.max_scaled_component_residual.unwrap() < 1e-9);
        assert!(unit.scaled_energy_residual.unwrap().abs() < 1e-9);
        let profile = |result: &ResultSet| {
            result.units[&rig.column]
                .absorber
                .as_ref()
                .unwrap()
                .rate_based
                .as_ref()
                .unwrap()
                .clone()
        };
        let rate = profile(&result);
        assert!(rate.pressure_drop_coupled);
        assert!((rate.pressure_drop_pa - profile(&fixed).pressure_drop_pa).abs() > 1e-6);
        let pressures = &rate.estimated_boundary_pressures_pa;
        assert_eq!(pressures.len(), rate.pressure_drops_pa_m.len() + 1);
        let top = pressures[0];
        let bottom = *pressures.last().unwrap();
        assert_eq!(top, number(&case["pressure_Pa"]));
        assert!(bottom > top && bottom < number(&case["gas"]["pressure_Pa"]));
        for (boundaries, drop) in pressures.windows(2).zip(&rate.pressure_drops_pa_m) {
            let dp = boundaries[1] - boundaries[0];
            assert!(dp > 0.0);
            assert!((dp - drop * rate.segment_height_m).abs() < 2e-6);
        }
        for (stream, pressure) in rig.outlets.iter().zip([top, bottom]) {
            assert_eq!(
                result.streams[stream].state.as_ref().unwrap().pressure_pa,
                pressure
            );
        }
        rig.project.results = Some(result);
        let saved = rig.project.to_json().unwrap();
        let reopened = Project::from_json(&saved).unwrap();
        assert_eq!(reopened.to_json().unwrap(), saved);
        assert_eq!(
            reopened.flowsheet.unit(rig.column).unwrap().spec,
            rig.project.flowsheet.unit(rig.column).unwrap().spec
        );
    }
}

#[test]
fn coupled_rate_based_pressures_check_gas_inlet_and_local_hydraulic_limits() {
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    let case = &fixture["cases"][0];
    let mut rig = fixture_rig(case);
    rig.edit_rate(|rate| rate.couple_pressure_drop = true);
    let [temperature, _, flow] = inlet(&case["gas"]).1;
    rig.project.flowsheet.set_spec(
        rig.gas,
        UnitSpec::Feed {
            temperature_k: Some(temperature),
            pressure_pa: Some(number(&case["pressure_Pa"])),
            molar_flow_mol_s: Some(flow),
        },
    );
    let error = rig.solve().unwrap_err();
    assert!(
        error.message.contains("exceeds the gas inlet pressure"),
        "{}",
        error.message
    );

    let mut rig = co2_wash(true);
    rig.edit_rate(|rate| rate.couple_pressure_drop = true);
    let error = rig.solve().unwrap_err();
    assert!(
        error
            .message
            .contains("segment 1: Robbins pressure drop and Kister–Gill flood capacity")
            && error.message.contains("hydraulic midpoint pressure"),
        "{}",
        error.message
    );
}

/// Nitrogen/carbon dioxide gas washed with water: the second system, used
/// for the limiting behaviour (the package's PH flash of this feed blend
/// succeeds, so the equilibrium mode solves the same column).
fn co2_wash(rate_based: bool) -> Rig {
    let mut spec = packed(
        2.0,
        RateBasedSpec {
            diameter_m: Some(0.8),
            segments: 4,
            packing: Packing::MetalPallRing50,
            // Case input of the Onda wetted area (no library value).
            critical_surface_tension_n_m: Some(0.075),
            gas_transport_neglected: vec!["water".into()],
            liquid_transport_neglected: vec!["nitrogen".into(), "carbon-dioxide".into()],
            ..Default::default()
        },
    );
    spec.pressure_pa = Some(3e5);
    if !rate_based {
        spec.calculation = PackedCalculation::Equilibrium;
    }
    Rig::new(
        CubicVariantChoice::PengRobinson,
        &["nitrogen", "carbon-dioxide", "water"],
        spec,
        Inlet {
            temperature_k: 300.0,
            pressure_pa: 3e5,
            molar_flow_mol_s: 10.0,
            z: &[0.8, 0.2, 0.0],
        },
        Inlet {
            temperature_k: 288.0,
            pressure_pa: 3.1e5,
            molar_flow_mol_s: 200.0,
            z: &[0.0, 0.0, 1.0],
        },
    )
}

#[test]
fn rate_based_probes_match_serial_report_and_work() {
    let rig = co2_wash(true);
    let package = rig.project.package.prepare().unwrap();
    let feeds = rig.project.feed_compositions().unwrap();
    let run = |threads| {
        thermo_types::parallel::with_threads(threads, || {
            rig.project
                .flowsheet
                .solve(package.package(), &feeds)
                .unwrap()
        })
    };
    let serial = run(1);
    let parallel = run(4);
    assert!(serial.performance.work.column_jacobian_builds > 0);
    assert_eq!(serial.performance.work, parallel.performance.work);
    assert_eq!(
        format!("{:?}", serial.units),
        format!("{:?}", parallel.units)
    );
    assert_eq!(
        format!("{:?}", serial.streams),
        format!("{:?}", parallel.streams)
    );

    let mut unsupported = co2_wash(true);
    unsupported.edit_rate(|rate| rate.couple_pressure_drop = true);
    let failure = |threads| {
        thermo_types::parallel::with_threads(threads, || unsupported.solve().unwrap_err().message)
    };
    assert_eq!(failure(1), failure(4));
}

#[test]
fn large_transfer_rates_approach_the_equilibrium_stages() {
    let mut rig = co2_wash(true);
    let finite = rig.solve().unwrap();
    rig.edit_rate(|rate| rate.interfacial_area_factor = 1e5);
    let limit = rig.solve().unwrap();
    // The same column with one ideal stage per segment.
    let mut ideal = co2_wash(false);
    ideal.edit(|spec| spec.internals = ColumnInternals::Trays(4));
    let ideal_result = ideal.solve().unwrap();
    let stages = &ideal_result.units[&ideal.column]
        .absorber
        .as_ref()
        .unwrap()
        .stage_temperatures_k;
    let rate = limit.units[&rig.column].absorber.as_ref().unwrap();
    let profile = rate.rate_based.as_ref().unwrap();
    for (k, &t) in stages.iter().enumerate() {
        for actual in [
            profile.vapor_temperatures_k[k],
            profile.liquid_temperatures_k[k],
            profile.interface_temperatures_k[k],
        ] {
            assert!((actual - t).abs() < 2e-3, "segment {k}: {actual} vs {t}");
        }
    }
    let co2_out = |result: &ResultSet, rig: &Rig| {
        let s = &result.streams[&rig.outlets[0]];
        s.molar_flow_mol_s * s.state.as_ref().unwrap().mole_fractions[1]
    };
    let (ideal_co2, limit_co2, finite_co2) = (
        co2_out(&ideal_result, &ideal),
        co2_out(&limit, &rig),
        co2_out(&finite, &rig),
    );
    assert!(
        (limit_co2 / ideal_co2 - 1.0).abs() < 1e-4,
        "{limit_co2} vs {ideal_co2}"
    );
    // Finite transfer rates absorb less than ideal stages.
    assert!(
        finite_co2 > limit_co2 * (1.0 + 1e-6),
        "{finite_co2} {limit_co2}"
    );
}

#[test]
fn experimental_sieve_trays_solve_with_coupled_pressure_and_reload() {
    let mut rig = co2_wash(true);
    rig.edit(|spec| {
        spec.internals = ColumnInternals::Trays(4);
        spec.pressure_pa = Some(2.95e5);
    });
    rig.edit_rate(|rate| {
        rate.sieve_tray = Some(Box::new(SieveTraySpec {
            geometry: SieveTrayGeometry {
                bubbling_area_m2: 0.2,
                hole_area_fraction: 0.1,
                hole_pitch_m: 0.012,
                weir_length_m: 0.35,
                weir_height_m: 0.04,
                discharge_coefficient: 0.65,
            },
            spacing_m: 0.5,
            relative_froth_density: 0.4,
            liquid_residence_s: 2.0,
            minimum_vapor_velocity_m_s: 0.05,
            flood_vapor_velocity_m_s: 1.6,
        }));
        rate.critical_surface_tension_n_m = None;
        rate.couple_pressure_drop = true;
    });
    let result = rig.solve().unwrap();
    let unit = &result.units[&rig.column];
    assert!(unit.max_scaled_component_residual.unwrap() < 1e-9);
    assert!(unit.scaled_energy_residual.unwrap().abs() < 1e-9);
    let absorber = unit.absorber.as_ref().unwrap();
    assert_eq!(absorber.packed_height_m, None);
    let profile = absorber.rate_based.as_ref().unwrap();
    assert!(profile.sieve_trays);
    assert_eq!(profile.pressure_drops_pa_m.len(), 4);
    assert_eq!(profile.liquid_holdup_fractions.len(), 4);
    assert!(profile.interfacial_area_m2_m3.iter().all(|v| *v > 0.0));
    for (p, drop) in profile
        .estimated_boundary_pressures_pa
        .windows(2)
        .zip(&profile.pressure_drops_pa_m)
    {
        assert!(p[1] > p[0]);
        assert!((p[1] - p[0] - drop * 0.5).abs() < 2e-6);
    }
    rig.project.results = Some(result);
    let saved = rig.project.to_json().unwrap();
    rig.project = Project::from_json(&saved).unwrap();
    assert_eq!(rig.project.to_json().unwrap(), saved);
    let reopened = rig.solve().unwrap();
    assert!(
        reopened.units[&rig.column]
            .absorber
            .as_ref()
            .unwrap()
            .rate_based
            .as_ref()
            .unwrap()
            .sieve_trays
    );
    rig.edit_rate(|rate| rate.sieve_tray.as_mut().unwrap().flood_vapor_velocity_m_s = 0.08);
    assert!(rig.solve().unwrap_err().message.contains("flood limit"));
}

#[test]
fn experimental_billet_schultes_area_solves_and_survives_reload() {
    let mut rig = co2_wash(true);
    rig.edit_rate(|rate| {
        rate.correlation = MassTransferCorrelation::OndaWithBilletSchultesArea;
        rate.critical_surface_tension_n_m = None;
    });
    let result = rig.solve().unwrap();
    let unit = &result.units[&rig.column];
    assert!(
        unit.warnings
            .iter()
            .any(|w| w.contains("Experimental mass transfer"))
    );
    let area = &unit
        .absorber
        .as_ref()
        .unwrap()
        .rate_based
        .as_ref()
        .unwrap()
        .interfacial_area_m2_m3;
    assert_eq!(area.len(), 4);
    assert!(area.iter().all(|a| a.is_finite() && *a > 0.0));

    let saved = rig.project.to_json().unwrap();
    let reopened = Project::from_json(&saved).unwrap();
    assert_eq!(
        reopened.flowsheet.unit(rig.column).unwrap().spec,
        rig.project.flowsheet.unit(rig.column).unwrap().spec
    );

    rig.edit_rate(|rate| {
        rate.flooding_correlation = FloodingCorrelation::VendorRating;
        rate.specified_hydraulics = Some(SpecifiedPackedHydraulics {
            pressure_drop_pa: None,
            flood_gas_flow_kg_s: Some(0.39),
        });
    });
    let error = rig.solve().unwrap_err();
    assert!(
        error.message.contains("experimental Billet-Schultes area"),
        "{}",
        error.message
    );
}

#[test]
fn experimental_billet_schultes_films_change_transfer_and_survive_reload() {
    let mut rig = co2_wash(true);
    rig.edit_rate(|rate| {
        rate.correlation = MassTransferCorrelation::OndaWithBilletSchultesArea;
        rate.critical_surface_tension_n_m = None;
    });
    let hybrid = rig.solve().unwrap();
    rig.edit_rate(|rate| rate.correlation = MassTransferCorrelation::BilletSchultes1999);
    let billet = rig.solve().unwrap();
    let unit = &billet.units[&rig.column];
    assert!(
        unit.warnings
            .iter()
            .any(|w| w.contains("pre-loading films and area"))
    );
    let gas_out = rig.outlets[0];
    let hybrid_vapor = hybrid.streams[&gas_out].molar_flow_mol_s;
    let billet_vapor = billet.streams[&gas_out].molar_flow_mol_s;
    assert!((hybrid_vapor - billet_vapor).abs() > 1e-6);

    let saved = rig.project.to_json().unwrap();
    let reopened = Project::from_json(&saved).unwrap();
    assert_eq!(
        reopened.flowsheet.unit(rig.column).unwrap().spec,
        rig.project.flowsheet.unit(rig.column).unwrap().spec
    );
}

#[test]
fn mellapak_rate_based_method_combinations_solve_and_survive_reload() {
    let mut rig = co2_wash(true);
    rig.project.flowsheet.set_spec(
        rig.gas,
        UnitSpec::Feed {
            temperature_k: Some(300.0),
            pressure_pa: Some(3.05e5),
            molar_flow_mol_s: Some(10.0),
        },
    );
    rig.edit_rate(|rate| {
        rate.packing = Packing::Mellapak250Y;
        rate.critical_surface_tension_n_m = None;
    });
    for field in [
        "mass-transfer method for this packing",
        "pressure-drop method for this packing",
        "flooding method for this packing",
    ] {
        assert!(rig.issue_fields().contains(&field));
    }
    rig.edit_rate(|rate| {
        rate.correlation = MassTransferCorrelation::RochaBravoFair1996;
        rate.pressure_drop_correlation = PressureDropCorrelation::RochaBravoFair1993;
        rate.flooding_correlation = FloodingCorrelation::RochaBravoFair1993;
        rate.couple_pressure_drop = true;
    });
    assert!(
        rig.issue_fields()
            .contains(&"packing contact angle (degrees)")
    );
    rig.edit_rate(|rate| rate.packing_contact_angle_deg = Some(50.0));
    assert!(rig.issue_fields().is_empty());

    for drop in [
        PressureDropCorrelation::RochaBravoFair1993,
        PressureDropCorrelation::BilletSchultes1999,
        PressureDropCorrelation::VendorRating,
    ] {
        for flood in [
            FloodingCorrelation::RochaBravoFair1993,
            FloodingCorrelation::VendorRating,
        ] {
            rig.edit_rate(|rate| {
                rate.pressure_drop_correlation = drop;
                rate.flooding_correlation = flood;
                rate.specified_hydraulics = Some(SpecifiedPackedHydraulics {
                    pressure_drop_pa: (drop == PressureDropCorrelation::VendorRating)
                        .then_some(18.0),
                    flood_gas_flow_kg_s: (flood == FloodingCorrelation::VendorRating)
                        .then_some(1.0),
                });
            });
            let saved = rig.project.to_json().unwrap();
            let before = rig.spec();
            rig.project = Project::from_json(&saved).unwrap();
            assert_eq!(rig.spec(), before);
            let result = rig.solve().unwrap();
            let unit = &result.units[&rig.column];
            assert!(
                unit.warnings
                    .iter()
                    .any(|w| w.contains("Experimental Mellapak 250Y"))
            );
            let bed = unit.absorber.as_ref().unwrap().rate_based.as_ref().unwrap();
            assert_eq!(bed.packing, "Mellapak 250Y");
            assert_eq!(bed.liquid_holdup_fractions.len(), 4);
            assert!(
                bed.liquid_holdup_fractions
                    .iter()
                    .all(|h| (0.0..0.95).contains(h))
            );
            assert!(bed.interfacial_area_m2_m3.iter().all(|area| *area > 0.0));
            assert!(
                bed.flooding_fractions
                    .iter()
                    .all(|f| (0.0..1.0).contains(f))
            );
            assert!(bed.pressure_drop_coupled);
            assert!(bed.pressure_drop_pa > 0.0);
            if drop == PressureDropCorrelation::VendorRating {
                assert!((bed.pressure_drop_pa - 18.0).abs() < 1e-8);
            }
            if flood == FloodingCorrelation::VendorRating {
                assert!(
                    bed.flooding_fractions
                        .iter()
                        .all(|f| (0.21..0.32).contains(f))
                );
            }
            let total_out: f64 = rig
                .outlets
                .iter()
                .map(|id| result.streams[id].molar_flow_mol_s)
                .sum();
            assert!((total_out - 210.0).abs() < 1e-7);
        }
    }
}

#[test]
fn mellapak_equilibrium_assignment_requires_case_hetp_and_survives_reload() {
    let mut rig = co2_wash(false);
    rig.edit(|spec| {
        let ColumnInternals::Packed(section) = &mut spec.internals else {
            panic!("expected packed section");
        };
        section.packing = Some(Packing::Mellapak250Y);
    });
    assert!(rig.issue_fields().contains(&"HETP"));
    rig.edit(|spec| {
        let ColumnInternals::Packed(section) = &mut spec.internals else {
            panic!("expected packed section");
        };
        section.hetp_m = Some(0.5);
    });
    let before = rig.spec();
    rig.project = Project::from_json(&rig.project.to_json().unwrap()).unwrap();
    assert_eq!(rig.spec(), before);
    let result = rig.solve().unwrap();
    let profile = result.units[&rig.column].absorber.as_ref().unwrap();
    assert_eq!(profile.stage_temperatures_k.len(), 4);
    assert!(profile.rate_based.is_none());
}

#[test]
fn hydraulic_and_transport_limits_fail_explicitly() {
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    let case = &fixture["cases"][0];
    // Narrow column: the gas load exceeds flooding.
    let mut rig = fixture_rig(case);
    rig.edit_rate(|rate| rate.diameter_m = Some(0.15));
    let error = rig.solve().unwrap_err();
    assert!(
        error.message.contains("flooding exceeded"),
        "{}",
        error.message
    );
    // Wide column: the liquid no longer wets the packing.
    let mut rig = fixture_rig(case);
    rig.edit_rate(|rate| rate.diameter_m = Some(1.2));
    let error = rig.solve().unwrap_err();
    assert!(
        error.message.contains("below the minimum"),
        "{}",
        error.message
    );
    // Without the trace basis the liquid transport properties are outside
    // their domain (dissolved nitrogen above 0.75 Tc).
    let mut rig = fixture_rig(case);
    rig.edit_rate(|rate| rate.liquid_transport_neglected.clear());
    let error = rig.solve().unwrap_err();
    assert!(
        error.message.contains("outside validity domain"),
        "{}",
        error.message
    );
    // A neglected component above the allowed trace fraction.
    let mut rig = fixture_rig(case);
    rig.project.flowsheet.set_spec(
        rig.gas,
        UnitSpec::Feed {
            temperature_k: Some(300.0),
            pressure_pa: Some(2.6e5),
            molar_flow_mol_s: Some(15.0),
        },
    );
    rig.project.feeds.insert(rig.gas, vec![0.975, 0.025, 0.0]);
    let error = rig.solve().unwrap_err();
    assert!(
        error.message.contains("allowed for a component neglected"),
        "{}",
        error.message
    );
    // An unknown component in the transport basis.
    let mut rig = fixture_rig(case);
    rig.edit_rate(|rate| rate.gas_transport_neglected.push("argon".into()));
    let error = rig.solve().unwrap_err();
    assert!(error.message.contains("argon"), "{}", error.message);
    // Above 3 bar absolute the Robbins correlation is not applicable.
    let mut rig = co2_wash(true);
    rig.edit(|spec| spec.pressure_pa = Some(3.05e5));
    rig.project.flowsheet.set_spec(
        rig.gas,
        UnitSpec::Feed {
            temperature_k: Some(300.0),
            pressure_pa: Some(3.1e5),
            molar_flow_mol_s: Some(10.0),
        },
    );
    let error = rig.solve().unwrap_err();
    assert!(
        error.message.contains("not suitable above 3 bar"),
        "{}",
        error.message
    );
}

#[test]
fn rate_based_mode_needs_a_packed_height_and_valid_inputs() {
    let mut rig = co2_wash(true);
    assert!(rig.issue_fields().is_empty(), "{:?}", rig.issue_fields());
    rig.edit(|spec| spec.internals = ColumnInternals::Trays(4));
    assert_eq!(rig.issue_fields(), ["packed height"]);
    rig.edit_rate(|rate| {
        rate.diameter_m = None;
        rate.critical_surface_tension_n_m = None;
        rate.segments = 0;
        rate.interfacial_area_factor = 0.0;
        rate.gas_transport_neglected = vec!["water".into(), "water".into()];
    });
    assert_eq!(
        rig.issue_fields(),
        [
            "packed height",
            "column diameter",
            "packing critical surface tension",
            "segments",
            "interfacial area factor",
            "gas transport neglected components"
        ]
    );
}

#[test]
fn legacy_absorber_records_load_as_equilibrium_stages() {
    let rig = co2_wash(false);
    let saved = rig.project.to_json().unwrap();
    assert!(!saved.contains("rate_based"));
    let reopened = Project::from_json(&saved).unwrap();
    match &reopened.flowsheet.unit(rig.column).unwrap().spec {
        UnitSpec::Columns(ColumnSpec::Absorber(spec)) => {
            assert_eq!(spec.calculation, PackedCalculation::Equilibrium)
        }
        other => panic!("{other:?}"),
    }
}
