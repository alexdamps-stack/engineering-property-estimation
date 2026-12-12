//! Equilibrium-stage and fixed-boundary comparisons with Mongstad CHP C3-4.
//! Run with cargo run --release --locked -p thermo-solvers --example mongstad_mea_stage.

use thermo_data::{ComponentDatabase, LiquidDatabase};
use thermo_solvers::speciation::{MeaCaptureScreen, MeaCaptureStage};
use thermo_types::{CalculationError, MOLAR_GAS_CONSTANT, Pressure, Temperature};

const WATER_MASS_KG_MOL: f64 = 0.018_015_28;
const MEA_MASS_KG_MOL: f64 = 0.061_083;
const CO2_MASS_KG_MOL: f64 = 0.044_009_5;

fn solvent(mass_kg_h: f64, loading: f64) -> [f64; 5] {
    let apparent_mea = mass_kg_h / (MEA_MASS_KG_MOL / 0.31 + loading * CO2_MASS_KG_MOL);
    let water = apparent_mea * MEA_MASS_KG_MOL * (1.0 / 0.31 - 1.0) / WATER_MASS_KG_MOL;
    [water, apparent_mea, loading * apparent_mea, 0.0, 0.0]
}

fn liquid_stream(
    model: &MeaCaptureScreen,
    moles: [f64; 3],
    temperature: Temperature,
    pressure: Pressure,
) -> Result<MeaCaptureStage, CalculationError> {
    Ok(MeaCaptureStage {
        temperature,
        pressure,
        liquid_moles: moles,
        vapor_moles: [0.0; 5],
        liquid: model.liquid_phase(moles, temperature, pressure)?,
        max_ln_fugacity_residual: 0.0,
    })
}

fn stripper_boundary(
    model: &MeaCaptureScreen,
    rich: [f64; 3],
    pressure: Pressure,
) -> Result<(), CalculationError> {
    let reflux_mol_h = 1227.0 / WATER_MASS_KG_MOL;
    let product_carbon = 3305.0 / CO2_MASS_KG_MOL;
    let product_water = product_carbon * 0.013 / (1.0 - 0.013);
    let lean = [rich[0] - product_water, rich[1], rich[2] - product_carbon];
    let rich_enthalpy =
        liquid_stream(model, rich, Temperature::new(383.85)?, pressure)?.enthalpy_j()?;
    let lean_enthalpy =
        liquid_stream(model, lean, Temperature::new(394.45)?, pressure)?.enthalpy_j()?;
    let components = ComponentDatabase::embedded()?;
    let water = components.get("water")?;
    let carbon = components.get("carbon-dioxide")?;
    let overhead = Temperature::new(369.25)?;
    let reflux = Temperature::new(290.79)?;
    let water_vp = LiquidDatabase::embedded()?
        .pure("water")?
        .vapor_pressure(reflux)?;
    let reflux_h = water.ideal_gas(reflux)?.enthalpy
        - MOLAR_GAS_CONSTANT * reflux.value().powi(2) * water_vp.d_ln_pressure_dt;
    let top_h = product_carbon * carbon.ideal_gas(overhead)?.enthalpy
        + (reflux_mol_h + product_water) * water.ideal_gas(overhead)?.enthalpy;
    let heat_kw = (lean_enthalpy + top_h - rich_enthalpy - reflux_mol_h * reflux_h) / 3_600_000.0;
    println!("Stripper energy balance at fixed measured product and reflux");
    println!(
        "  Lean loading {:.4} vs 0.20 mol/mol measured",
        lean[2] / lean[1]
    );
    println!("  Predicted boundary duty {heat_kw:.2} kW vs 3323.06 kW measured");
    for (location, t) in [("sump", 394.15), ("reboiler solution", 398.25)] {
        let state = model.liquid_phase(lean, Temperature::new(t)?, pressure)?;
        let calculated_kpa = state
            .ln_fugacity_pa
            .iter()
            .flatten()
            .map(|&ln_f| ln_f.exp())
            .sum::<f64>()
            / 1000.0;
        println!(
            "  Lean liquid at {location} temperature: {calculated_kpa:.2} kPa summed fugacity"
        );
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let model = MeaCaptureScreen::new()?;
    let absorber_p = Pressure::new(102_300.0)?;
    let gas_mol_h = 59_430.0 * 101_300.0 / (MOLAR_GAS_CONSTANT * 288.15);
    let gas =
        [0.037, 0.0, 0.037 * (1.0 - 0.037), 0.781_369, 0.146].map(|fraction| fraction * gas_mol_h);
    let lean = solvent(57_434.0, 0.20);
    let mixed = std::array::from_fn(|i| lean[i] + gas[i]);
    let absorber = model.tp_stage(mixed, Temperature::new(310.15)?, absorber_p)?;
    let removal = (1.0 - absorber.vapor_moles[2] / gas[2]) * 100.0;
    println!("Isothermal absorber stage at 37.0 °C");
    println!("  Gas-side CO₂ removal {removal:.2}% vs 83.7% measured");
    println!(
        "  Rich loading {:.4} vs 0.48 mol/mol measured",
        absorber.liquid_moles[2] / absorber.liquid_moles[1]
    );
    println!(
        "  Fugacity residual {:.3e}",
        absorber.max_ln_fugacity_residual
    );

    let stripper_p = Pressure::new(192_300.0)?;
    let rich = solvent(60_775.0, 0.48);
    stripper_boundary(&model, [rich[0], rich[1], rich[2]], stripper_p)?;
    let rich_t = Temperature::new(383.85)?;
    let rich_state = model.tp_stage(rich, rich_t, stripper_p)?;
    let h_in = rich_state.enthalpy_j()?;
    println!("Rich-feed equilibrium stage at the published stripper pressure");
    for t in [383.85, 390.0, 394.15] {
        let stage = model.tp_stage(rich, Temperature::new(t)?, stripper_p)?;
        let vapor_carbon = stage.vapor_moles[2] * CO2_MASS_KG_MOL;
        println!(
            "  {:.2} °C, liquid loading {:.4}, vapor CO₂ {:.1} kg/h, incremental heat {:.2} kW",
            t - 273.15,
            stage.liquid_moles[2] / stage.liquid_moles[1],
            vapor_carbon,
            (stage.enthalpy_j()? - h_in) / 3_600_000.0,
        );
    }
    let heat_kw = 3323.06;
    let stage = model.ph_stage(
        rich,
        stripper_p,
        h_in + heat_kw * 3_600_000.0,
        [Temperature::new(390.0)?, Temperature::new(394.15)?],
    )?;
    println!(
        "  Fixed-duty flash ({heat_kw:.2} kW): {:.2} °C, loading {:.4}, vapor CO₂ {:.1} kg/h",
        stage.temperature.value() - 273.15,
        stage.liquid_moles[2] / stage.liquid_moles[1],
        stage.vapor_moles[2] * CO2_MASS_KG_MOL,
    );
    Ok(())
}
