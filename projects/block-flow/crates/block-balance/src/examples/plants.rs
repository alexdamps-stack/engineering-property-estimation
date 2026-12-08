use crate::{Document, EnergyKind, EnergySpec, MassSpec, Role};

use super::{energy, material, megawatts, tonnes_per_hour};

pub(super) fn gas_fired_combined_cycle() -> Document {
    let mut doc = Document::default();
    doc.energy_enabled = true;
    doc.energy_reference = "Illustrative fuel LHV and sensible enthalpy at 25 °C.".into();
    let mut block = |role, name: &str, x, y| {
        doc.add_block(role, name.into(), [x, y])
            .expect("example block")
    };
    let gas = block(Role::Source, "Natural gas", 20.0, 130.0);
    let air = block(Role::Source, "Combustion air", 20.0, 260.0);
    let gas_turbine = block(Role::Process, "Gas turbine", 215.0, 195.0);
    let recovery = block(Role::Process, "Heat recovery", 415.0, 195.0);
    let steam_turbine = block(Role::Process, "Steam turbine", 620.0, 230.0);
    let condenser = block(Role::Process, "Condenser", 825.0, 290.0);
    let generators = block(Role::Process, "Generators & auxiliaries", 620.0, 55.0);
    let stack = block(Role::Sink, "Stack", 825.0, 160.0);
    let grid = block(Role::Sink, "Electric grid", 825.0, 25.0);
    let losses = block(Role::Sink, "Auxiliary losses", 825.0, 90.0);
    let cooling = block(Role::Sink, "Cooling system", 1020.0, 290.0);

    let fuel_kg_s = 2.0;
    let air_kg_s = 100.0;
    let steam_kg_s = 66.0 / 3.6;
    material(
        &mut doc,
        gas,
        gas_turbine,
        "Natural gas fuel",
        MassSpec::Fixed(fuel_kg_s),
        EnergySpec::SpecificEnthalpy(50e6),
    );
    material(
        &mut doc,
        air,
        gas_turbine,
        "Combustion air",
        MassSpec::Fixed(air_kg_s),
        megawatts(0.0),
    );
    energy(
        &mut doc,
        gas_turbine,
        generators,
        "Gas turbine shaft work",
        EnergyKind::ShaftWork,
        EnergySpec::InletShare(0.36),
    );
    material(
        &mut doc,
        gas_turbine,
        recovery,
        "Hot exhaust",
        MassSpec::Remainder,
        EnergySpec::Remainder,
    );

    material(
        &mut doc,
        recovery,
        stack,
        "Stack gas",
        MassSpec::Remainder,
        EnergySpec::SpecificEnthalpy(14e6 / (fuel_kg_s + air_kg_s)),
    );
    material(
        &mut doc,
        recovery,
        steam_turbine,
        "High-pressure steam",
        MassSpec::Fixed(steam_kg_s),
        EnergySpec::Remainder,
    );
    energy(
        &mut doc,
        steam_turbine,
        generators,
        "Steam turbine shaft work",
        EnergyKind::ShaftWork,
        EnergySpec::InletShare(0.40),
    );
    material(
        &mut doc,
        steam_turbine,
        condenser,
        "Turbine exhaust steam",
        MassSpec::Remainder,
        EnergySpec::Remainder,
    );
    material(
        &mut doc,
        condenser,
        recovery,
        "Condensate return",
        MassSpec::Remainder,
        EnergySpec::SpecificEnthalpy(5e6 / steam_kg_s),
    );
    energy(
        &mut doc,
        condenser,
        cooling,
        "Condenser cooling",
        EnergyKind::Cooling,
        EnergySpec::Remainder,
    );
    energy(
        &mut doc,
        generators,
        grid,
        "Net electricity",
        EnergyKind::ElectricalPower,
        EnergySpec::InletShare(56.0 / 58.0),
    );
    energy(
        &mut doc,
        generators,
        losses,
        "Generator and auxiliary heat",
        EnergyKind::Heat,
        EnergySpec::Remainder,
    );
    doc
}

pub(super) fn biomass_to_biomethane() -> Document {
    let mut doc = Document::default();
    doc.energy_enabled = true;
    doc.energy_reference =
        "Illustrative lower heating values. Water enters at the reference state.".into();
    let mut block = |role, name: &str, x, y| {
        doc.add_block(role, name.into(), [x, y])
            .expect("example block")
    };
    let biomass = block(Role::Source, "Wet biomass", 20.0, 75.0);
    let water = block(Role::Source, "Dilution water", 20.0, 190.0);
    let prep = block(Role::Process, "Feed preparation", 220.0, 105.0);
    let digester = block(Role::Process, "Anaerobic digester", 425.0, 140.0);
    let heat = block(Role::Source, "Heating utility", 220.0, 240.0);
    let power = block(Role::Source, "Electricity", 425.0, 335.0);
    let upgrading = block(Role::Process, "Biogas upgrading", 630.0, 140.0);
    let digestate = block(Role::Sink, "Digestate", 630.0, 255.0);
    let heat_loss = block(Role::Sink, "Heat losses", 630.0, 340.0);
    let product = block(Role::Sink, "Biomethane", 830.0, 70.0);
    let offgas = block(Role::Sink, "CO₂-rich offgas", 830.0, 170.0);
    let cooling = block(Role::Sink, "Cooling system", 830.0, 280.0);

    material(
        &mut doc,
        biomass,
        prep,
        "Wet organic feed",
        tonnes_per_hour(10.0),
        EnergySpec::SpecificEnthalpy(3.6e6),
    );
    material(
        &mut doc,
        water,
        prep,
        "Dilution water",
        tonnes_per_hour(2.0),
        megawatts(0.0),
    );
    material(
        &mut doc,
        prep,
        digester,
        "Prepared slurry",
        MassSpec::Remainder,
        EnergySpec::Remainder,
    );
    energy(
        &mut doc,
        heat,
        digester,
        "Digester heating",
        EnergyKind::Heat,
        megawatts(0.45),
    );

    // Illustrative gas split on a dry CH₄–CO₂ basis.
    let raw_gas_t_h = 1.0;
    let product_t_h = 0.33;
    let raw_methane_t_h = 0.32;
    let product_methane_t_h = 0.314;
    let methane_lhv_j_kg = 50e6;
    material(
        &mut doc,
        digester,
        upgrading,
        "Raw biogas",
        tonnes_per_hour(raw_gas_t_h),
        EnergySpec::SpecificEnthalpy(methane_lhv_j_kg * raw_methane_t_h / raw_gas_t_h),
    );
    material(
        &mut doc,
        digester,
        digestate,
        "Wet digestate",
        MassSpec::Remainder,
        megawatts(5.2),
    );
    energy(
        &mut doc,
        digester,
        heat_loss,
        "Digester heat loss",
        EnergyKind::Heat,
        EnergySpec::Remainder,
    );
    energy(
        &mut doc,
        power,
        upgrading,
        "Upgrading power",
        EnergyKind::ElectricalPower,
        megawatts(0.25),
    );
    material(
        &mut doc,
        upgrading,
        product,
        "Biomethane product",
        MassSpec::Share(product_t_h / raw_gas_t_h),
        EnergySpec::SpecificEnthalpy(methane_lhv_j_kg * product_methane_t_h / product_t_h),
    );
    material(
        &mut doc,
        upgrading,
        offgas,
        "CO₂-rich offgas",
        MassSpec::Remainder,
        EnergySpec::SpecificEnthalpy(
            methane_lhv_j_kg * (raw_methane_t_h - product_methane_t_h)
                / (raw_gas_t_h - product_t_h),
        ),
    );
    energy(
        &mut doc,
        upgrading,
        cooling,
        "Upgrading cooling",
        EnergyKind::Cooling,
        EnergySpec::Remainder,
    );
    doc
}
