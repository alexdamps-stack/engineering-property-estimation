//! Specification forms of the heat-transport group; owned by the
//! heat-transport work package.

use eframe::egui::{ComboBox, Ui};
use engineering_desktop_style::theme::ValueRole;
use flowsheet_core::DefaultSpecField;
use flowsheet_core::units::heat_transport::{
    AirCoolerAirSide, AirCoolerThermal, ExchangerPassDirection, ExchangerPassSpec,
    ExchangerPassThermal, FiredHeaterSizingSpec, FuelHeatingValueBasis, MAX_PASSES,
    MultiStreamExchangerSpec, PipeFlowModel, PipeSegmentSpec, ReliefValveSpec,
};
use flowsheet_core::units::{GroupSpec, HeatTransportSpec};

use super::{
    DefaultFields, FieldLookup, choice, drawn_only_note, named_choice, note_row, opt_field,
    optional_field, optional_field_impl, port_counts, process_thermal_fields, section_row,
    tracked_value_field, value_field,
};
use crate::symbols::Theme;
use crate::units::{Quantity, UnitDisplay};

/// Form of a [`HeatTransportSpec`].
pub(super) fn form(ui: &mut Ui, spec: &mut HeatTransportSpec, u: UnitDisplay) {
    let kind = spec.kind();
    match spec {
        HeatTransportSpec::AirCooler(s) => {
            let current = match s.thermal {
                AirCoolerThermal::OutletTemperature(_) => 0,
                AirCoolerThermal::Duty(_) => 1,
                AirCoolerThermal::HotEndApproach(_) => 2,
                AirCoolerThermal::ColdEndApproach(_) => 3,
                AirCoolerThermal::Ua(_) => 4,
            };
            match choice(
                ui,
                "Specify",
                current,
                &[
                    "Outlet T",
                    "Duty",
                    "Fixed hot-end approach",
                    "Fixed cold-end approach",
                    "UA rating",
                ],
            ) {
                Some(0) => s.thermal = AirCoolerThermal::OutletTemperature(None),
                Some(1) => s.thermal = AirCoolerThermal::Duty(None),
                Some(2) => s.thermal = AirCoolerThermal::HotEndApproach(None),
                Some(3) => s.thermal = AirCoolerThermal::ColdEndApproach(None),
                Some(_) => s.thermal = AirCoolerThermal::Ua(None),
                None => {}
            }
            match &mut s.thermal {
                AirCoolerThermal::OutletTemperature(t) => {
                    opt_field(ui, "Outlet temperature", t, Quantity::Temperature, u);
                }
                AirCoolerThermal::Duty(q) => {
                    opt_field(ui, "Process duty (≤ 0)", q, Quantity::Duty, u);
                }
                AirCoolerThermal::HotEndApproach(dt) => {
                    opt_field(
                        ui,
                        "Process inlet − pre-fan air outlet",
                        dt,
                        Quantity::TemperatureDifference,
                        u,
                    );
                    note_row(
                        ui,
                        "Sets the air outlet before fan heat and solves duty and process outlet.",
                    );
                }
                AirCoolerThermal::ColdEndApproach(dt) => {
                    opt_field(
                        ui,
                        "Process outlet − ambient air inlet",
                        dt,
                        Quantity::TemperatureDifference,
                        u,
                    );
                    note_row(
                        ui,
                        "Sets the process outlet and solves duty and air discharge.",
                    );
                }
                AirCoolerThermal::Ua(ua) => {
                    opt_field(ui, "Effective UA", ua, Quantity::ThermalConductance, u);
                    note_row(
                        ui,
                        "Uses countercurrent terminal temperature differences. Include any flow-arrangement correction in the effective UA.",
                    );
                }
            }
            value_field(
                ui,
                "Pressure drop",
                &mut s.pressure_drop_pa,
                Quantity::PressureDrop,
                u,
            );
            opt_field(
                ui,
                "Ambient air temperature",
                &mut s.ambient_temperature_k,
                Quantity::Temperature,
                u,
            );
            air_side_fields(ui, &mut s.air_side, u);
        }
        HeatTransportSpec::FiredHeater(s) => {
            process_thermal_fields(
                ui,
                &mut s.thermal,
                &mut s.pressure_drop_pa,
                u,
                Some("The energy stream at the duty port supplies the heat."),
            );
            fired_heater_sizing_form(ui, &mut s.sizing, u);
        }
        HeatTransportSpec::MultiStreamExchanger(s) => multi_stream_form(ui, s, u),
        HeatTransportSpec::PipeSegment(s) => pipe_form(ui, s, u),
        HeatTransportSpec::ReliefValve(s) => relief_form(ui, s, u),
    }
    drawn_only_note(ui, kind);
}

fn fired_heater_sizing_form(
    ui: &mut Ui,
    sizing: &mut Option<FiredHeaterSizingSpec>,
    u: UnitDisplay,
) {
    let active = usize::from(sizing.is_some());
    if let Some(picked) = choice(
        ui,
        "FEL sizing",
        active,
        &["Off", "Fired input and surface"],
    ) {
        *sizing = (picked == 1).then(FiredHeaterSizingSpec::default);
    }
    let Some(sizing) = sizing else {
        return;
    };
    opt_field(
        ui,
        "Thermal efficiency",
        &mut sizing.thermal_efficiency,
        Quantity::FiredHeaterEfficiency,
        u,
    );
    heating_value_basis(ui, "Efficiency basis", &mut sizing.efficiency_basis);
    opt_field(
        ui,
        "Allowable average absorbed flux",
        &mut sizing.allowable_absorbed_flux_w_m2,
        Quantity::AbsorbedHeatFlux,
        u,
    );
    opt_field(
        ui,
        "Absorbed duty margin",
        &mut sizing.absorbed_duty_margin,
        Quantity::DutyMargin,
        u,
    );
    note_row(
        ui,
        "Use a flux based on the effective exposed surface carrying the entire process duty.",
    );
    optional_field(
        ui,
        "Fuel heating value",
        &mut sizing.fuel_heating_value_j_kg,
        Quantity::FuelHeatingValue,
        u,
        false,
    );
    if sizing.fuel_heating_value_j_kg.is_some() {
        heating_value_basis(
            ui,
            "Fuel heating value basis",
            &mut sizing.fuel_heating_value_basis,
        );
        note_row(
            ui,
            "Use the same LHV or HHV basis for the fuel value and the efficiency.",
        );
    }
}

fn heating_value_basis(ui: &mut Ui, label: &str, basis: &mut Option<FuelHeatingValueBasis>) {
    let options = [
        None,
        Some(FuelHeatingValueBasis::Lhv),
        Some(FuelHeatingValueBasis::Hhv),
    ];
    let current = options
        .iter()
        .position(|option| option == basis)
        .unwrap_or_default();
    if let Some(picked) = choice(ui, label, current, &["Unset", "LHV", "HHV"]) {
        *basis = options[picked];
    }
}

fn air_side_fields(ui: &mut Ui, air_side: &mut AirCoolerAirSide, u: UnitDisplay) {
    let current = usize::from(matches!(air_side, AirCoolerAirSide::FanRating(_)));
    match choice(
        ui,
        "Air side",
        current,
        &["Specified airflow", "Fan curve rating"],
    ) {
        Some(0) => {
            *air_side = AirCoolerAirSide::default();
            DefaultFields::seed(ui, DefaultSpecField::FanPower);
        }
        Some(_) => *air_side = AirCoolerAirSide::FanRating(Box::default()),
        None => {}
    }
    match air_side {
        AirCoolerAirSide::Specified {
            air_mass_flow_kg_s,
            fan_power_w,
        } => {
            opt_field(
                ui,
                "Dry-air mass flow",
                air_mass_flow_kg_s,
                Quantity::MassFlow,
                u,
            );
            value_field(ui, "Fan power (≥ 0)", fan_power_w, Quantity::Duty, u);
        }
        AirCoolerAirSide::FanRating(rating) => {
            for (label, value, quantity) in [
                (
                    "Ambient air pressure",
                    &mut rating.ambient_pressure_pa,
                    Quantity::Pressure,
                ),
                (
                    "Fan curve reference density",
                    &mut rating.reference_density_kg_m3,
                    Quantity::Density,
                ),
                (
                    "Lower fan airflow",
                    &mut rating.low_flow_m3_s,
                    Quantity::VolumeFlow,
                ),
                (
                    "Total pressure rise at lower flow",
                    &mut rating.low_flow_total_pressure_pa,
                    Quantity::PressureDrop,
                ),
                (
                    "Upper fan airflow",
                    &mut rating.high_flow_m3_s,
                    Quantity::VolumeFlow,
                ),
                (
                    "Total pressure rise at upper flow",
                    &mut rating.high_flow_total_pressure_pa,
                    Quantity::PressureDrop,
                ),
                (
                    "Air-path reference flow area",
                    &mut rating.reference_flow_area_m2,
                    Quantity::Area,
                ),
                (
                    "Air-path total loss coefficient",
                    &mut rating.total_loss_coefficient,
                    Quantity::Factor,
                ),
                (
                    "Fan total efficiency",
                    &mut rating.total_efficiency,
                    Quantity::Fraction,
                ),
            ] {
                opt_field(ui, label, value, quantity, u);
            }
            note_row(
                ui,
                "Use two points on a stable descending curve at one speed. Match the flow area to the calibrated loss coefficient for the full air path, including exit loss.",
            );
        }
    }
    note_row(
        ui,
        "Fan power warms the discharge air. A calculated energy source can report it.",
    );
}

fn relief_form(ui: &mut Ui, spec: &mut ReliefValveSpec, u: UnitDisplay) {
    let (current, pressure, gamma) = match *spec {
        ReliefValveSpec::DrawingOnly => (0, None, None),
        ReliefValveSpec::ChokedIdealGas {
            back_pressure_pa,
            heat_capacity_ratio,
        } => (1, back_pressure_pa, heat_capacity_ratio),
        ReliefValveSpec::SubcriticalIdealGas {
            back_pressure_pa,
            heat_capacity_ratio,
        } => (2, back_pressure_pa, heat_capacity_ratio),
    };
    if let Some(picked) = choice(
        ui,
        "Sizing basis",
        current,
        &["Drawing only", "Choked ideal gas", "Subcritical ideal gas"],
    ) {
        *spec = match picked {
            0 => ReliefValveSpec::DrawingOnly,
            1 => ReliefValveSpec::ChokedIdealGas {
                back_pressure_pa: pressure,
                heat_capacity_ratio: gamma,
            },
            _ => ReliefValveSpec::SubcriticalIdealGas {
                back_pressure_pa: pressure,
                heat_capacity_ratio: gamma,
            },
        };
    }
    let subcritical = matches!(spec, ReliefValveSpec::SubcriticalIdealGas { .. });
    if let ReliefValveSpec::ChokedIdealGas {
        back_pressure_pa,
        heat_capacity_ratio,
    }
    | ReliefValveSpec::SubcriticalIdealGas {
        back_pressure_pa,
        heat_capacity_ratio,
    } = spec
    {
        opt_field(
            ui,
            "Absolute back pressure",
            back_pressure_pa,
            Quantity::Pressure,
            u,
        );
        opt_field(ui, "Gas cp/cv", heat_capacity_ratio, Quantity::Factor, u);
        note_row(
            ui,
            "Supply the relief load, stagnation temperature and absolute stagnation pressure on the inlet. This basis assumes dry gas and constant cp/cv through the expansion.",
        );
        if subcritical {
            note_row(
                ui,
                "Supply the static receiver pressure, strictly between the ideal choking limit and the inlet stagnation pressure.",
            );
        }
    }
}

fn pipe_form(ui: &mut Ui, spec: &mut PipeSegmentSpec, u: UnitDisplay) {
    let theme = Theme::for_ui(ui);
    section_row(ui, "Pipe geometry", theme.numeric_ink);
    opt_field(ui, "Pipe length", &mut spec.length_m, Quantity::Length, u);
    opt_field(
        ui,
        "Inside diameter",
        &mut spec.inside_diameter_m,
        Quantity::Length,
        u,
    );
    value_field(
        ui,
        "Elevation change (+ uphill)",
        &mut spec.elevation_change_m,
        Quantity::ElevationChange,
        u,
    );

    section_row(ui, "Flow calculation", theme.method_ink);
    let current = match spec.flow_model {
        PipeFlowModel::IncompressibleLiquid { .. } => 0,
        PipeFlowModel::LowMachGas => 1,
        PipeFlowModel::HomogeneousVaporLiquid => 2,
    };
    match choice(
        ui,
        "Flow model",
        current,
        &[
            "Incompressible liquid",
            "Low-Mach compressible gas",
            "Homogeneous vapor–liquid",
        ],
    ) {
        Some(0) => spec.flow_model = PipeFlowModel::default(),
        Some(1) => spec.flow_model = PipeFlowModel::LowMachGas,
        Some(_) => spec.flow_model = PipeFlowModel::HomogeneousVaporLiquid,
        None => {}
    }
    note_row(
        ui,
        "Adiabatic, constant-diameter pipe at uniform grade. Enter the Darcy factor for the operating flow.",
    );
    section_row(ui, "Operating inputs", theme.operating_ink);
    opt_field(
        ui,
        "Darcy friction factor",
        &mut spec.darcy_friction_factor,
        Quantity::Factor,
        u,
    );
    match &mut spec.flow_model {
        PipeFlowModel::IncompressibleLiquid {
            reference_density_kg_m3,
        } => {
            optional_field(
                ui,
                "Reference density",
                reference_density_kg_m3,
                Quantity::Density,
                u,
                false,
            );
            note_row(
                ui,
                "With reference density unset, the pipe uses the package’s engineering liquid density.",
            );
        }
        PipeFlowModel::LowMachGas => note_row(
            ui,
            "Uses package vapor density and speed of sound. Requires one vapor phase, Mach ≤ 0.2 and Z between 0.8 and 1.2. Neglects acceleration and kinetic energy changes.",
        ),
        PipeFlowModel::HomogeneousVaporLiquid => note_row(
            ui,
            "Requires one vapor and one liquid phase throughout, with equal phase velocities and negligible acceleration. Enter the effective two-phase Darcy factor.",
        ),
    }
}

fn multi_stream_form(ui: &mut Ui, spec: &mut MultiStreamExchangerSpec, u: UnitDisplay) {
    use ExchangerPassDirection::{Cold, Hot};
    use ExchangerPassThermal::{AutomaticDuty, Balance, Duty, OutletTemperature, TerminalApproach};

    let theme = Theme::for_ui(ui);
    section_row(ui, "Pass setup", theme.numeric_ink);
    let mut count = spec.passes.len() as u16;
    if port_counts::field(ui, "Passes", &mut count, 2..=MAX_PASSES) {
        for i in spec.passes.len() as u16..count {
            DefaultFields::seed(ui, DefaultSpecField::PassPressureDrop(i));
        }
        spec.passes.resize(
            usize::from(count),
            ExchangerPassSpec {
                direction: Cold,
                thermal: OutletTemperature(None),
                pressure_drop_pa: 0.0,
            },
        );
    }
    let automatic = spec.passes.iter().any(|p| p.thermal == AutomaticDuty);
    note_row(
        ui,
        if automatic {
            "Countercurrent flow. Numbered inlets feed matching outlets."
        } else {
            "Countercurrent flow. Numbered inlets feed matching outlets. Assign one pass to heat balance."
        },
    );
    section_row(ui, "Approach limits", theme.operating_ink);
    if automatic {
        note_row(
            ui,
            "Automatic duty requires at least two passes on one side, with every other pass specified. Full-span zone checks apply.",
        );
    } else if let Some(pick) = choice(
        ui,
        "Approach check",
        usize::from(spec.check_internal_zones),
        &["Terminals", "Full-span zones"],
    ) {
        spec.check_internal_zones = pick == 1;
    }
    value_field(
        ui,
        "Minimum approach",
        &mut spec.minimum_approach_k,
        Quantity::TemperatureDifference,
        u,
    );
    if spec.uses_internal_zones() {
        note_row(
            ui,
            "Each zone uses the same fraction of each pass duty. The check uses equilibrium temperatures at zone boundaries.",
        );
    }

    section_row(ui, "Pass specifications", theme.method_ink);
    for i in 0..spec.passes.len() {
        let number = i + 1;
        let pass_name = format!("Pass {number}");
        let cold = spec.passes[i].direction == Cold;
        if let Some(pick) = named_choice(
            ui,
            &pass_name,
            &format!("{pass_name} direction"),
            usize::from(cold),
            &["Hot", "Cold"],
            ValueRole::Specified,
        ) {
            spec.passes[i].direction = if pick == 0 { Hot } else { Cold };
        }
        let references: Vec<u16> = spec
            .passes
            .iter()
            .enumerate()
            .filter(|(_, p)| p.direction != spec.passes[i].direction)
            .map(|(j, _)| (j + 1) as u16)
            .collect();
        let mode = match spec.passes[i].thermal {
            OutletTemperature(_) => 0,
            Duty(_) => 1,
            TerminalApproach { .. } => 2,
            Balance => 3,
            AutomaticDuty => 4,
        };
        if let Some(pick) = named_choice(
            ui,
            "Specify",
            &format!("{pass_name} specification"),
            mode,
            &[
                "Outlet T",
                "Duty",
                "Fixed approach",
                "Heat balance",
                "Automatic duty",
            ],
            ValueRole::Specified,
        ) {
            let thermal = match pick {
                0 => OutletTemperature(None),
                1 => Duty(None),
                2 => TerminalApproach {
                    reference_pass: references.first().copied().unwrap_or(0),
                    approach_k: None,
                },
                3 => {
                    for pass in &mut spec.passes {
                        if pass.thermal == Balance {
                            pass.thermal = OutletTemperature(None);
                        }
                    }
                    Balance
                }
                _ => AutomaticDuty,
            };
            spec.passes[i].thermal = thermal;
        }
        let pass = &mut spec.passes[i];
        let field = |ui: &mut Ui, label, name, value, quantity| {
            optional_field_impl(
                ui,
                label,
                value,
                quantity,
                u,
                (true, None),
                Some(&format!("{pass_name} {name}")),
            );
        };
        match &mut pass.thermal {
            OutletTemperature(t) => field(
                ui,
                "Outlet temperature",
                "outlet temperature",
                t,
                Quantity::Temperature,
            ),
            Duty(q) => {
                let label = match pass.direction {
                    Hot => "Duty (≤ 0)",
                    Cold => "Duty (≥ 0)",
                };
                field(ui, label, "duty", q, Quantity::Duty);
            }
            TerminalApproach {
                reference_pass,
                approach_k,
            } => {
                let label = ui.label("Reference inlet");
                let selected = if references.contains(reference_pass) {
                    format!("Pass {reference_pass} inlet")
                } else {
                    "Select opposite-direction inlet".into()
                };
                let response = ComboBox::from_id_salt(("exchanger-reference-inlet", number))
                    .selected_text(selected)
                    .show_ui(ui, |ui| {
                        for reference in &references {
                            ui.selectable_value(
                                reference_pass,
                                *reference,
                                format!("Pass {reference} inlet"),
                            );
                        }
                    })
                    .response
                    .labelled_by(label.id)
                    .accessible_name(format!("{pass_name} reference inlet"));
                FieldLookup::record(
                    ui,
                    &format!("{pass_name} valid opposite-direction reference inlet"),
                    &response,
                );
                ui.end_row();
                let label = if pass.direction == Hot {
                    "Hot outlet − cold inlet"
                } else {
                    "Hot inlet − cold outlet"
                };
                field(
                    ui,
                    label,
                    "fixed terminal approach",
                    approach_k,
                    Quantity::TemperatureDifference,
                );
            }
            Balance => note_row(
                ui,
                "Calculates duty and outlet temperature from the other passes.",
            ),
            AutomaticDuty => note_row(
                ui,
                "Shares the remaining duty in proportion to terminal enthalpy capacity.",
            ),
        }
        tracked_value_field(
            ui,
            "Pressure drop",
            &format!("{pass_name} pressure drop"),
            &mut pass.pressure_drop_pa,
            Quantity::PressureDrop,
            u,
            Some(DefaultSpecField::PassPressureDrop(i as u16)),
        );
    }
}
