//! Pilot comparisons for a temperature-specified MEA capture shortcut.
//! Run with cargo run --release --locked -p thermo-solvers --example mea_pilot_shortcut.

use thermo_data::{ComponentDatabase, LiquidDatabase};
use thermo_solvers::speciation::{MeaCaptureScreen, MeaCaptureStage};
use thermo_types::{CalculationError, MOLAR_GAS_CONSTANT, Pressure, Temperature};

const WATER_MASS_KG_MOL: f64 = 0.018_015_28;
const MEA_MASS_KG_MOL: f64 = 0.061_083;
const CO2_MASS_KG_MOL: f64 = 0.044_009_5;

struct Pilot {
    name: &'static str,
    gas_mol_h: f64,
    gas_co2: f64,
    gas_water: f64,
    absorber_pressure_pa: f64,
    absorber_temperatures_c: [f64; 2],
    lean_mass_kg_h: f64,
    lean_mea_loaded_fraction: f64,
    measured_loadings: Option<[f64; 2]>,
    stripper_pressure_pa: f64,
    hot_lean_temperature_c: f64,
    hot_rich_temperature_c: f64,
    overhead_temperature_c: f64,
    reflux_temperature_c: f64,
    measured_reflux_kg_h: Option<f64>,
    measured_capture_pct: f64,
    measured_duty_kw: f64,
}

fn temperature(celsius: f64) -> Result<Temperature, CalculationError> {
    Ok(Temperature::new(celsius + 273.15)?)
}

fn liquid_enthalpy(
    model: &MeaCaptureScreen,
    moles: [f64; 3],
    t: Temperature,
    p: Pressure,
) -> Result<f64, CalculationError> {
    MeaCaptureStage {
        temperature: t,
        pressure: p,
        liquid_moles: moles,
        vapor_moles: [0.0; 5],
        liquid: model.liquid_phase(moles, t, p)?,
        max_ln_fugacity_residual: 0.0,
    }
    .enthalpy_j()
}

fn absorber(
    model: &MeaCaptureScreen,
    gas: [f64; 5],
    lean: [f64; 3],
    temperatures: [Temperature; 2],
    pressure: Pressure,
) -> Result<([f64; 3], [f64; 5]), CalculationError> {
    let mix = |liquid: [f64; 3], vapor: [f64; 5]| {
        std::array::from_fn(|i| vapor[i] + liquid.get(i).copied().unwrap_or(0.0))
    };
    let total_gas: f64 = gas.iter().sum();
    let mut rising_gas = gas;
    // The Wagner common-offset trial closes Mongstad on iteration 83.
    // Allow slower solvent variants to reach the same gas-transfer tolerance.
    for _ in 0..160 {
        let top = model.tp_stage(mix(lean, rising_gas), temperatures[0], pressure)?;
        let bottom = model.tp_stage(mix(top.liquid_moles, gas), temperatures[1], pressure)?;
        let residual = rising_gas
            .iter()
            .zip(bottom.vapor_moles)
            .map(|(old, new)| (old - new).abs())
            .fold(0.0, f64::max);
        if residual / total_gas < 1e-10 {
            return Ok((bottom.liquid_moles, top.vapor_moles));
        }
        rising_gas = bottom.vapor_moles;
    }
    Err(CalculationError::NonConvergence(
        "Two-stage absorber gas transfer".into(),
    ))
}

fn pilot(model: &MeaCaptureScreen, case: &Pilot) -> Result<(), CalculationError> {
    let stripper_p = Pressure::new(case.stripper_pressure_pa)?;
    let hot_lean_t = temperature(case.hot_lean_temperature_c)?;
    let hot_rich_t = temperature(case.hot_rich_temperature_c)?;
    let top_t = temperature(case.overhead_temperature_c)?;
    let reflux_t = temperature(case.reflux_temperature_c)?;
    let mea = case.lean_mass_kg_h * case.lean_mea_loaded_fraction / MEA_MASS_KG_MOL;
    let lean_at = |loading: f64| {
        let co2 = mea * loading;
        let water = (case.lean_mass_kg_h - mea * MEA_MASS_KG_MOL - co2 * CO2_MASS_KG_MOL)
            / WATER_MASS_KG_MOL;
        [water, mea, co2]
    };
    let bubble = |loading| -> Result<f64, CalculationError> {
        let liquid = model.liquid_phase(lean_at(loading), hot_lean_t, stripper_p)?;
        Ok(liquid
            .ln_fugacity_pa
            .iter()
            .flatten()
            .map(|ln_f| ln_f.exp())
            .sum())
    };
    let (mut low, mut high) = (0.0, 0.6);
    if bubble(low)? > stripper_p.value() || bubble(high)? < stripper_p.value() {
        return Err(CalculationError::OutsideValidityDomain(
            "Pilot lean loading is outside the bubble-pressure bracket".into(),
        ));
    }
    for _ in 0..40 {
        let mid = 0.5 * (low + high);
        if bubble(mid)? > stripper_p.value() {
            high = mid;
        } else {
            low = mid;
        }
    }
    let lean_loading = 0.5 * (low + high);
    let lean = lean_at(lean_loading);
    let gas = [
        case.gas_water,
        0.0,
        case.gas_co2,
        1.0 - case.gas_water - case.gas_co2,
        0.0,
    ]
    .map(|fraction| fraction * case.gas_mol_h);
    let [upper, lower] = case.absorber_temperatures_c;
    let (rich, exhaust) = absorber(
        model,
        gas,
        lean,
        [temperature(upper)?, temperature(lower)?],
        Pressure::new(case.absorber_pressure_pa)?,
    )?;
    let component_residual = (0..5)
        .map(|i| {
            let incoming = gas[i] + lean.get(i).copied().unwrap_or(0.0);
            let outgoing = exhaust[i] + rich.get(i).copied().unwrap_or(0.0);
            (incoming - outgoing).abs() / incoming.max(1.0)
        })
        .fold(0.0, f64::max);
    if component_residual > 1e-8 {
        return Err(CalculationError::NonConvergence(
            "Pilot absorber component balance".into(),
        ));
    }
    let product_co2 = rich[2] - lean[2];
    let components = ComponentDatabase::embedded()?;
    let water = components.get("water")?;
    let carbon = components.get("carbon-dioxide")?;
    let liquid_database = LiquidDatabase::embedded()?;
    let pure_water = liquid_database.pure("water")?;
    let reflux_vp = pure_water.vapor_pressure(reflux_t)?;
    let reflux_h = water.ideal_gas(reflux_t)?.enthalpy
        - MOLAR_GAS_CONSTANT * reflux_t.value().powi(2) * reflux_vp.d_ln_pressure_dt;
    // Approximate the overhead water fugacity by that of the rich solvent at
    // the top temperature. Condensate is treated as pure water.
    let overhead_water_pa =
        model.liquid_phase(rich, top_t, stripper_p)?.ln_fugacity_pa[0].map_or(0.0, f64::exp);
    if !(reflux_vp.pressure..stripper_p.value()).contains(&overhead_water_pa) {
        return Err(CalculationError::OutsideValidityDomain(
            "Pilot overhead water pressure is outside the condensing branch".into(),
        ));
    }
    let product_water =
        product_co2 * reflux_vp.pressure / (stripper_p.value() - reflux_vp.pressure);
    let top_water = product_co2 * overhead_water_pa / (stripper_p.value() - overhead_water_pa);
    // Close the regenerator amounts on its own boundary. Absorber evaporation
    // and MEA carryover are made up externally in the circulation estimate.
    let regenerator = |rich: [f64; 3], reflux_water: f64| {
        let product_co2 = rich[2] - lean[2];
        let product_water =
            product_co2 * reflux_vp.pressure / (stripper_p.value() - reflux_vp.pressure);
        let lean_out = [rich[0] - product_water, rich[1], lean[2]];
        let top_h = product_co2 * carbon.ideal_gas(top_t)?.enthalpy
            + (reflux_water + product_water) * water.ideal_gas(top_t)?.enthalpy;
        let heat_kw = (liquid_enthalpy(model, lean_out, hot_lean_t, stripper_p)? + top_h
            - liquid_enthalpy(model, rich, hot_rich_t, stripper_p)?
            - reflux_water * reflux_h)
            / 3_600_000.0;
        Ok::<_, CalculationError>((heat_kw, lean_out))
    };
    let reflux_water = top_water - product_water;
    let (heat_kw, lean_out) = regenerator(rich, reflux_water)?;
    println!("{}", case.name);
    println!(
        "  Calculated lean and rich loadings {lean_loading:.4} and {:.4} mol/mol",
        rich[2] / rich[1]
    );
    if let Some(reflux_kg_h) = case.measured_reflux_kg_h {
        let single = model.tp_stage(
            std::array::from_fn(|i| gas[i] + lean.get(i).copied().unwrap_or(0.0)),
            temperature(upper)?,
            Pressure::new(case.absorber_pressure_pa)?,
        )?;
        let (heat_kw, _) = regenerator(single.liquid_moles, reflux_kg_h / WATER_MASS_KG_MOL)?;
        let single_product_kg_h = (single.liquid_moles[2] - lean[2]) * CO2_MASS_KG_MOL;
        println!(
            "  Single stage at {upper:.1} °C, specified reflux {reflux_kg_h:.1} kg/h: {:.2}% capture, {heat_kw:.2} kW, {:.3} MJ/kg CO₂",
            100.0 * (1.0 - single.vapor_moles[2] / gas[2]),
            heat_kw * 3.6 / single_product_kg_h,
        );
    }
    if let Some([lean, rich]) = case.measured_loadings {
        println!("  Measured lean and rich loadings {lean:.3} and {rich:.3} mol/mol");
    }
    println!(
        "  CO₂ removal {:.2}% vs {:.2}%, {:.2} kg/h",
        100.0 * (1.0 - exhaust[2] / gas[2]),
        case.measured_capture_pct,
        product_co2 * CO2_MASS_KG_MOL
    );
    println!(
        "  Reboiler duty {heat_kw:.2} vs {:.2} kW, {:.3} MJ/kg CO₂, reflux {:.1} kg/h",
        case.measured_duty_kw,
        heat_kw * 3.6 / (product_co2 * CO2_MASS_KG_MOL),
        reflux_water * WATER_MASS_KG_MOL
    );
    println!(
        "  Maximum absorber component residual {component_residual:.2e}, net water makeup {:.1} kg/h",
        (lean[0] - lean_out[0]) * WATER_MASS_KG_MOL,
    );
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let model = MeaCaptureScreen::new()?;
    let packing_temperatures = match std::env::args().nth(1).as_deref() {
        None => false,
        Some("--packing-temperatures") => true,
        Some(_) => return Err("Usage: mea_pilot_shortcut [--packing-temperatures]".into()),
    };
    let temperatures = |outlet, packing| {
        if packing_temperatures {
            packing
        } else {
            outlet
        }
    };
    pilot(
        &model,
        &Pilot {
            name: "Mongstad CHP C3-4 (Akula, Tables 47–48)",
            gas_mol_h: 59_430.0 * 101_300.0 / (MOLAR_GAS_CONSTANT * 288.15),
            gas_co2: 0.037 * (1.0 - 0.037),
            gas_water: 0.037,
            absorber_pressure_pa: 102_300.0,
            absorber_temperatures_c: temperatures([37.0, 33.2], [46.9833, 35.4833]),
            lean_mass_kg_h: 57_434.0,
            lean_mea_loaded_fraction: 0.30,
            measured_loadings: Some([0.20, 0.48]),
            stripper_pressure_pa: 192_300.0,
            hot_lean_temperature_c: 121.3,
            hot_rich_temperature_c: 110.7,
            overhead_temperature_c: 96.1,
            reflux_temperature_c: 17.64,
            measured_reflux_kg_h: (!packing_temperatures).then_some(1227.0),
            measured_capture_pct: 83.7,
            measured_duty_kw: 3323.06,
        },
    )?;
    pilot(
        &model,
        &Pilot {
            name: "Lysekil A-004f (Biermann, Paper II supplement, Table S.3)",
            gas_mol_h: 348.0 * 101_325.0 / (MOLAR_GAS_CONSTANT * 273.15),
            gas_co2: 0.191,
            gas_water: 0.042,
            absorber_pressure_pa: 101_775.0,
            absorber_temperatures_c: temperatures([73.2, 45.1], [78.0667, 63.8333]),
            lean_mass_kg_h: 2.084 * 1018.0,
            lean_mea_loaded_fraction: 0.231,
            measured_loadings: Some([0.17, 0.51]),
            stripper_pressure_pa: 191_325.0,
            hot_lean_temperature_c: 120.0,
            hot_rich_temperature_c: 105.9,
            overhead_temperature_c: 102.6,
            reflux_temperature_c: 30.0,
            measured_reflux_kg_h: None,
            measured_capture_pct: 88.6,
            measured_duty_kw: 119.6,
        },
    )?;
    pilot(
        &model,
        &Pilot {
            name: "Lysekil C-001a (Biermann, Paper II supplement, Table S.4)",
            gas_mol_h: 355.0 * 101_325.0 / (MOLAR_GAS_CONSTANT * 273.15),
            gas_co2: 0.199,
            gas_water: 0.042,
            absorber_pressure_pa: 101_675.0,
            absorber_temperatures_c: temperatures([62.2, 39.7], [66.8, 54.7]),
            lean_mass_kg_h: 1.490 * 1041.0,
            lean_mea_loaded_fraction: 0.275,
            measured_loadings: None,
            stripper_pressure_pa: 191_325.0,
            hot_lean_temperature_c: 119.0,
            hot_rich_temperature_c: 104.2,
            overhead_temperature_c: 98.9,
            reflux_temperature_c: 30.0,
            measured_reflux_kg_h: None,
            measured_capture_pct: 61.1,
            measured_duty_kw: 81.9,
        },
    )?;
    Ok(())
}
