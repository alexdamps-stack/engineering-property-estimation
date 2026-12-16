//! Specification forms of the simple/logical group; owned by the
//! simple/logical work package.

use eframe::egui::{ComboBox, Ui};
use flowsheet_core::units::simple_logical::{
    AdjustSpec, AuditDirection, AuditReference, AuditSource, BalanceSolveSpec, BalanceSpec,
    CutterDestination, MAX_SELECTOR_INLETS, MAX_VIRTUAL_STREAM_PORTS, SetQuantity, SetSource,
    SetSpec, SetStreamProperty, SetTarget, SetTargetField, SpreadsheetSpec, StreamCutterSpec,
    TankGeometry, TankSizingSpec,
};
use flowsheet_core::units::{GroupSpec, SimpleLogicalSpec};
use flowsheet_core::{DefaultSpecField, Flowsheet, PortMedium};
use flowsheet_project::{PackageId, PackageSelection, SubflowsheetTree};

use super::{
    DefaultFields, choice, count_field, drawn_only_note, note_row, opt_field, spreadsheet,
    tracked_value_field, vessel_thermal_fields,
};
use crate::units::{Quantity, UnitDisplay};

pub(in crate::panels) fn cutter_form(
    ui: &mut Ui,
    spec: &mut StreamCutterSpec,
    ed: &crate::editor::Editor,
    id: flowsheet_core::UnitId,
) {
    let Some(default) = ed.package.as_ref() else {
        note_row(ui, "Select a project package first.");
        return;
    };
    let assignments =
        SubflowsheetTree::new(&ed.subflowsheets).package_assignments(default, &ed.package_library);
    let inlet_id = ed.fs.preview_cutter_inlet(&assignments, id);
    let alternate = default
        .cutter_alternate_choice()
        .filter(|_| default.pseudo_components.is_empty())
        .map(|model| default.with_model(model, ""));
    let inlet = if inlet_id == PackageId::LEGACY_ALTERNATE {
        alternate.as_ref()
    } else {
        ed.package_selection(inlet_id)
    };
    let mut choices = vec![(
        CutterDestination::Project,
        format!("Project ({})", default.variant.descriptor().short_code),
        default,
    )];
    if (ed.package_library.is_empty() || spec.destination == Some(CutterDestination::Alternate))
        && let Some(alternate) = alternate.as_ref()
    {
        choices.push((
            CutterDestination::Alternate,
            format!("Alternate ({})", alternate.variant.descriptor().short_code),
            alternate,
        ));
    }
    choices.extend(ed.package_library.iter().map(|(&id, entry)| {
        (
            CutterDestination::Package(id),
            entry.display_name().to_owned(),
            &entry.selection,
        )
    }));
    let text = match spec.destination {
        Some(destination) => choices
            .iter()
            .find(|(id, _, _)| id.package_id() == destination.package_id())
            .map_or("Package unavailable", |(_, name, _)| name.as_str()),
        None => "Choose a destination",
    };
    let label = ui.label("Destination package");
    ComboBox::from_id_salt("cutter_destination")
        .selected_text(text)
        .show_ui(ui, |ui| {
            for (destination, name, selection) in &choices {
                let selected = spec.destination.map(CutterDestination::package_id)
                    == Some(destination.package_id());
                if ui.selectable_label(selected, name).clicked() {
                    spec.destination = Some(*destination);
                }
                let status = match inlet {
                    Some(_) if destination.package_id() == inlet_id => {
                        "Already used by the inlet".into()
                    }
                    Some(inlet) => flowsheet_project::package_compatibility(inlet, selection)
                        .map_or_else(
                            |reason| format!("Incompatible · {reason}"),
                            |()| "Compatible".into(),
                        ),
                    None => "Inlet package unavailable".into(),
                };
                ui.label(status);
            }
        })
        .response
        .labelled_by(label.id);
    ui.end_row();
    note_row(
        ui,
        "Recalculates equilibrium at the inlet pressure and enthalpy.",
    );
}

/// Form of a [`SimpleLogicalSpec`].
pub(super) fn form(
    ui: &mut Ui,
    spec: &mut SimpleLogicalSpec,
    u: UnitDisplay,
    package: Option<&PackageSelection>,
    fs: &Flowsheet,
) {
    let kind = spec.kind();
    let components = package.map_or(&[][..], |p| p.components.as_slice());
    match spec {
        SimpleLogicalSpec::ComponentSplitter(s) => {
            note_row(
                ui,
                "Enter each component's fraction to overhead. Bottoms receives the rest.",
            );
            for id in components {
                let before = s.overhead_recovery.get(id).copied();
                let mut value = before;
                opt_field(ui, id, &mut value, Quantity::Fraction, u);
                match value {
                    Some(v) if Some(v) != before => {
                        s.overhead_recovery.insert(id.clone(), v);
                    }
                    None if before.is_some() => {
                        s.overhead_recovery.remove(id);
                    }
                    _ => {}
                }
            }
            let unknown: Vec<_> = s
                .overhead_recovery
                .keys()
                .filter(|id| !components.contains(id))
                .cloned()
                .collect();
            for id in unknown {
                ui.label(format!("{id} (outside package)"));
                if ui.small_button("Remove recovery").clicked() {
                    s.overhead_recovery.remove(&id);
                }
                ui.end_row();
            }
            note_row(
                ui,
                "Both outlets use the inlet temperature and pressure. The splitter calculates the duty.",
            );
        }
        SimpleLogicalSpec::Multiplier(s) => {
            opt_field(ui, "Flow factor", &mut s.factor, Quantity::Factor, u);
            note_row(
                ui,
                "Scales flow at the inlet state. Results show the material and enthalpy added or removed.",
            );
        }
        SimpleLogicalSpec::Selector(s) => {
            if count_field(ui, "Inlets", &mut s.inlets, 2..=MAX_SELECTOR_INLETS)
                && s.selected_inlet.is_some_and(|n| n > s.inlets)
            {
                s.selected_inlet = None;
            }
            let label = ui.label("Selected inlet");
            ComboBox::from_id_salt("selected_inlet")
                .selected_text(
                    s.selected_inlet
                        .map_or_else(|| "Choose an inlet".into(), |n| format!("Inlet {n}")),
                )
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut s.selected_inlet, None, "Choose an inlet");
                    for n in 1..=s.inlets.clamp(2, MAX_SELECTOR_INLETS) {
                        ui.selectable_value(&mut s.selected_inlet, Some(n), format!("Inlet {n}"));
                    }
                })
                .response
                .labelled_by(label.id);
            ui.end_row();
            note_row(
                ui,
                "Forwards the selected inlet. Results show the material and enthalpy removed with the other inlets.",
            );
        }
        SimpleLogicalSpec::VirtualStream(s) => {
            if count_field(ui, "Inlets", &mut s.inlets, 1..=MAX_VIRTUAL_STREAM_PORTS)
                && s.selected_inlet.is_some_and(|n| n > s.inlets)
            {
                s.selected_inlet = None;
            }
            let label = ui.label("Source inlet");
            ComboBox::from_id_salt("source_inlet")
                .selected_text(
                    s.selected_inlet
                        .map_or_else(|| "Choose an inlet".into(), |n| format!("Inlet {n}")),
                )
                .show_ui(ui, |ui| {
                    for n in 1..=s.inlets.min(MAX_VIRTUAL_STREAM_PORTS) {
                        ui.selectable_value(&mut s.selected_inlet, Some(n), format!("Inlet {n}"));
                    }
                })
                .response
                .labelled_by(label.id);
            ui.end_row();

            let mut outlets = s.outlet_factors.len() as u16;
            if count_field(ui, "Outlets", &mut outlets, 1..=MAX_VIRTUAL_STREAM_PORTS) {
                for i in s.outlet_factors.len() as u16..outlets {
                    DefaultFields::seed(ui, DefaultSpecField::OutletFactor(i));
                }
                s.outlet_factors.resize(usize::from(outlets), 1.0);
            }
            for (i, factor) in s.outlet_factors.iter_mut().enumerate() {
                let label = format!("Outlet {} flow factor", i + 1);
                tracked_value_field(
                    ui,
                    &label,
                    &label,
                    factor,
                    Quantity::Factor,
                    u,
                    Some(DefaultSpecField::OutletFactor(i as u16)),
                );
            }
            note_row(
                ui,
                "Each outlet copies the source state and scales its flow. Results show the net material and enthalpy added or removed.",
            );
        }
        SimpleLogicalSpec::Tank(s) => {
            vessel_thermal_fields(ui, &mut s.thermal, &mut s.pressure_drop_pa, u);
            note_row(
                ui,
                "Steady state with one bulk outlet. Outlet flow equals inlet flow.",
            );
            tank_sizing_form(ui, &mut s.sizing, u);
        }
        SimpleLogicalSpec::RecycleBlock(_) => note_row(
            ui,
            "Place on a recycle loop to use the outlet stream as the tear. The block passes the inlet through unchanged.",
        ),
        SimpleLogicalSpec::Set(s) => set_form(ui, s, fs),
        SimpleLogicalSpec::Adjust(s) => adjust_form(ui, s, fs, u),
        SimpleLogicalSpec::Balance(s) => balance_form(ui, s, fs, u),
        _ => {}
    }
    drawn_only_note(ui, kind);
}

fn tank_sizing_form(ui: &mut Ui, sizing: &mut Option<TankSizingSpec>, u: UnitDisplay) {
    if let Some(picked) = choice(
        ui,
        "FEL tank sizing",
        usize::from(sizing.is_some()),
        &["Off", "Storage capacity"],
    ) {
        *sizing = (picked == 1).then(TankSizingSpec::default);
    }
    let Some(sizing) = sizing else {
        return;
    };
    opt_field(
        ui,
        "Storage / hold-up interval",
        &mut sizing.interval_s,
        Quantity::Time,
        u,
    );
    opt_field(
        ui,
        "Working fill fraction",
        &mut sizing.working_fill_fraction,
        Quantity::Fraction,
        u,
    );
    if let Some(picked) = choice(
        ui,
        "Internal geometry",
        usize::from(sizing.geometry.is_some()),
        &["Volume only", "Vertical flat-ended cylinder"],
    ) {
        sizing.geometry = (picked == 1).then_some(TankGeometry::VerticalFlatEndCylinder {
            inside_diameter_m: None,
        });
    }
    if let Some(TankGeometry::VerticalFlatEndCylinder { inside_diameter_m }) = &mut sizing.geometry
    {
        opt_field(
            ui,
            "Inside diameter",
            inside_diameter_m,
            Quantity::Length,
            u,
        );
    }
    note_row(
        ui,
        "Uses constant liquid throughput at the solved tank outlet. Working fill is the usable fraction of total capacity.",
    );
}

fn set_form(ui: &mut Ui, spec: &mut SetSpec, fs: &Flowsheet) {
    source_picker(ui, "Source", "Choose a source", &mut spec.source, fs, true);
    spreadsheet_source_picker(ui, &mut spec.source, fs);
    target_picker(
        ui,
        "Target",
        "Choose a target",
        &mut spec.target,
        spec.source,
        fs,
        &SetTargetField::ALL,
    );
    note_row(
        ui,
        "Set copies the source value. Select the target's specification mode and leave its input blank.",
    );
}

fn adjust_form(ui: &mut Ui, spec: &mut AdjustSpec, fs: &Flowsheet, u: UnitDisplay) {
    let previous = spec.measurement.and_then(measurement_quantity);
    source_picker(
        ui,
        "Measurement",
        "Choose a measurement",
        &mut spec.measurement,
        fs,
        false,
    );
    if let Some(q) = spec.measurement.and_then(measurement_quantity) {
        if previous.is_some_and(|old| old != q) {
            spec.setpoint = None;
            spec.tolerance = None;
        }
        opt_field(ui, "Setpoint", &mut spec.setpoint, q, u);
        opt_field(
            ui,
            "Absolute tolerance",
            &mut spec.tolerance,
            difference_quantity(q),
            u,
        );
    } else if previous.is_some() {
        spec.setpoint = None;
        spec.tolerance = None;
    }

    let previous = spec.adjustable.map(|t| adjustable_quantity(t.field));
    target_picker(
        ui,
        "Adjustable input",
        "Choose an input",
        &mut spec.adjustable,
        None,
        fs,
        &SetTargetField::ALL,
    );
    if let Some(q) = spec.adjustable.map(|t| adjustable_quantity(t.field)) {
        if previous.is_some_and(|old| old != q) {
            spec.lower_bound = None;
            spec.upper_bound = None;
        }
        opt_field(ui, "Lower bound", &mut spec.lower_bound, q, u);
        opt_field(ui, "Upper bound", &mut spec.upper_bound, q, u);
    } else if previous.is_some() {
        spec.lower_bound = None;
        spec.upper_bound = None;
    }
    note_row(
        ui,
        "Leave the adjustable input blank on its unit. The endpoint measurements must bracket the setpoint or meet the tolerance.",
    );
}

pub(in crate::panels) fn measurement_quantity(source: SetSource) -> Option<Quantity> {
    Some(match source {
        SetSource::UnitDuty(_) => Quantity::Duty,
        SetSource::MaterialStream { property, .. } => match property {
            SetStreamProperty::Temperature => Quantity::Temperature,
            SetStreamProperty::Pressure => Quantity::Pressure,
            SetStreamProperty::MolarFlow => Quantity::MolarFlow,
            SetStreamProperty::VaporFraction => Quantity::Fraction,
        },
        SetSource::SpreadsheetCell { .. } => return None,
    })
}

pub(in crate::panels) fn adjustable_quantity(field: SetTargetField) -> Quantity {
    match field {
        SetTargetField::Temperature | SetTargetField::OutletTemperature => Quantity::Temperature,
        SetTargetField::Pressure | SetTargetField::OutletPressure => Quantity::Pressure,
        SetTargetField::MolarFlow => Quantity::MolarFlow,
        SetTargetField::Duty => Quantity::Duty,
        SetTargetField::SplitFraction => Quantity::Fraction,
    }
}

pub(in crate::panels) fn difference_quantity(q: Quantity) -> Quantity {
    match q {
        Quantity::Temperature => Quantity::TemperatureDifference,
        Quantity::Pressure => Quantity::PressureDrop,
        _ => q,
    }
}

fn source_picker(
    ui: &mut Ui,
    label: &str,
    placeholder: &str,
    source: &mut Option<SetSource>,
    fs: &Flowsheet,
    allow_spreadsheet: bool,
) {
    let source_name = match *source {
        None => placeholder.into(),
        Some(SetSource::MaterialStream { stream, .. }) => fs
            .stream(stream)
            .map_or_else(|| format!("{stream} (missing)"), |s| s.name.clone()),
        Some(SetSource::UnitDuty(unit)) => fs.unit(unit).map_or_else(
            || format!("{unit} (missing)"),
            |u| format!("{} · duty", u.name),
        ),
        Some(SetSource::SpreadsheetCell { sheet, .. }) => fs.unit(sheet).map_or_else(
            || format!("{sheet} (missing)"),
            |unit| format!("{} · Spreadsheet", unit.name),
        ),
    };
    let label = ui.label(label);
    ComboBox::from_id_salt("set_source")
        .selected_text(source_name)
        .show_ui(ui, |ui| {
            ui.selectable_value(source, None, placeholder);
            let property = match *source {
                Some(SetSource::MaterialStream { property, .. }) => property,
                _ => SetStreamProperty::Temperature,
            };
            for stream in fs.material_streams() {
                ui.selectable_value(
                    source,
                    Some(SetSource::MaterialStream {
                        stream: stream.id,
                        property,
                    }),
                    &stream.name,
                );
            }
            for unit in fs.units() {
                let duty = SetSource::UnitDuty(unit.id);
                if duty.producer(fs).is_some() {
                    ui.selectable_value(source, Some(duty), format!("{} · duty", unit.name));
                }
                if allow_spreadsheet
                    && let Some(sheet) = SpreadsheetSpec::of(&unit.spec)
                    && let Some(choice) = sheet.cells.iter().find_map(|(&cell, input)| spreadsheet::set_source(unit.id, cell, input))
                {
                    let selected = matches!(*source, Some(SetSource::SpreadsheetCell { sheet, .. }) if sheet == unit.id);
                    if ui.selectable_label(selected, format!("{} · Spreadsheet", unit.name)).clicked() && !selected {
                        *source = Some(choice);
                    }
                }
            }
        })
        .response
        .labelled_by(label.id);
    ui.end_row();

    if let Some(SetSource::MaterialStream { property, .. }) = source {
        let label = ui.label("Property");
        ComboBox::from_id_salt("set_property")
            .selected_text(property.label())
            .show_ui(ui, |ui| {
                for option in SetStreamProperty::ALL {
                    ui.selectable_value(property, option, option.label());
                }
            })
            .response
            .labelled_by(label.id);
        ui.end_row();
    }
}

fn spreadsheet_source_picker(ui: &mut Ui, selected: &mut Option<SetSource>, fs: &Flowsheet) {
    if let Some(mut source @ SetSource::SpreadsheetCell { sheet, cell, .. }) = *selected
        && let Some(sheet_spec) = fs
            .unit(sheet)
            .and_then(|unit| SpreadsheetSpec::of(&unit.spec))
    {
        let label = ui.label("Spreadsheet cell");
        ComboBox::from_id_salt("set_sheet_cell")
            .selected_text(cell.to_string())
            .show_ui(ui, |ui| {
                for (&address, input) in &sheet_spec.cells {
                    if let Some(choice) = spreadsheet::set_source(sheet, address, input)
                        && ui
                            .selectable_label(address == cell, address.to_string())
                            .clicked()
                        && address != cell
                    {
                        source = choice;
                    }
                }
            })
            .response
            .labelled_by(label.id);
        ui.end_row();

        if let SetSource::SpreadsheetCell { cell, quantity, .. } = &mut source {
            let bound = sheet_spec.cells.get(cell).and_then(|cell| cell.quantity());
            let label = ui.label("Output units");
            ComboBox::from_id_salt("set_sheet_quantity")
                .selected_text(quantity.map_or("Choose SI units", SetQuantity::label))
                .show_ui(ui, |ui| {
                    for option in SetQuantity::WRITABLE {
                        if bound.is_none_or(|bound| bound == option) {
                            ui.selectable_value(quantity, Some(option), option.label());
                        }
                    }
                })
                .response
                .labelled_by(label.id);
            ui.end_row();
        }
        *selected = Some(source);
    }
}

fn target_picker(
    ui: &mut Ui,
    label: &str,
    placeholder: &str,
    target: &mut Option<SetTarget>,
    compatible_with: Option<SetSource>,
    fs: &Flowsheet,
    fields: &[SetTargetField],
) {
    let target_name = target.map_or_else(
        || placeholder.into(),
        |target| {
            let name = fs
                .unit(target.unit)
                .map_or_else(|| format!("{} (missing)", target.unit), |u| u.name.clone());
            format!("{name} · {}", target.field.label())
        },
    );
    let label = ui.label(label);
    ComboBox::from_id_salt("set_target")
        .selected_text(target_name)
        .show_ui(ui, |ui| {
            ui.selectable_value(target, None, placeholder);
            for unit in fs.units() {
                for &field in fields {
                    if compatible_with.is_some_and(|source| !source.is_compatible(field)) {
                        continue;
                    }
                    if let Some(value) = field.input(&unit.spec) {
                        let input = SetTarget {
                            unit: unit.id,
                            field,
                        };
                        let fixed = if value.is_some() { " (fixed)" } else { "" };
                        ui.selectable_value(
                            target,
                            Some(input),
                            format!("{} · {}{fixed}", unit.name, field.label()),
                        );
                    }
                }
            }
        })
        .response
        .labelled_by(label.id);
    ui.end_row();
}

fn balance_form(ui: &mut Ui, spec: &mut BalanceSpec, fs: &Flowsheet, u: UnitDisplay) {
    if matches!(spec, BalanceSpec::Legacy) {
        note_row(
            ui,
            "Disconnect the legacy Balance ports before switching to Audit mode.",
        );
        ui.label("Mode");
        if ui.button("Switch to Audit").clicked() {
            *spec = BalanceSpec::default();
        }
        ui.end_row();
        return;
    }
    let current = matches!(spec, BalanceSpec::SolveTotalMolarFlow(_)) as usize;
    if let Some(mode) = choice(ui, "Mode", current, &["Audit", "Solve total molar flow"]) {
        let references = spec.references().to_vec();
        *spec = if mode == 0 {
            BalanceSpec::Audit { references }
        } else {
            BalanceSpec::SolveTotalMolarFlow(BalanceSolveSpec {
                references,
                ..Default::default()
            })
        };
    }
    let (references, material_only) = match spec {
        BalanceSpec::Audit { references } => {
            note_row(
                ui,
                "Audit reads converged results. Choose each crossing and its direction.",
            );
            (references, false)
        }
        BalanceSpec::SolveTotalMolarFlow(s) => {
            target_picker(
                ui,
                "Adjustable feed",
                "Choose a feed",
                &mut s.adjustable,
                None,
                fs,
                &[SetTargetField::MolarFlow],
            );
            for (label, value) in [
                ("Lower flow bound", &mut s.lower_bound_mol_s),
                ("Upper flow bound", &mut s.upper_bound_mol_s),
                ("Absolute flow tolerance", &mut s.tolerance_mol_s),
            ] {
                opt_field(ui, label, value, Quantity::MolarFlow, u);
            }
            note_row(
                ui,
                "Leave the feed molar flow blank. The solver matches total inlet and outlet molar flow across the selected streams.",
            );
            (&mut s.references, true)
        }
        BalanceSpec::Legacy => unreachable!(),
    };
    let streams = fs.streams().filter_map(|s| {
        let (source, medium) = match fs.stream_medium(s.id)? {
            PortMedium::Material => (AuditSource::Material(s.id), "material"),
            PortMedium::Energy if material_only => return None,
            PortMedium::Energy => (AuditSource::Energy(s.id), "energy"),
        };
        Some((source, format!("{} ({medium}, {})", s.name, s.id)))
    });
    let terms = fs.units().filter(|_| !material_only).filter_map(|u| {
        let source = AuditSource::UnitTerms(u.id);
        source
            .is_available(fs)
            .then(|| (source, format!("{} (process terms, {})", u.name, u.id)))
    });
    let choices: Vec<_> = streams.chain(terms).collect();
    let mut remove = None;
    for (i, reference) in references.iter_mut().enumerate() {
        let label = choices
            .iter()
            .find(|(source, _)| *source == reference.source)
            .map(|(_, label)| label.clone())
            .unwrap_or_else(|| format!("Unavailable {}", reference.source));
        ui.label(label);
        ui.push_id(i, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut reference.direction, AuditDirection::In, "In");
                ui.selectable_value(&mut reference.direction, AuditDirection::Out, "Out");
                if ui.small_button("Remove").clicked() {
                    remove = Some(i);
                }
            });
        });
        ui.end_row();
    }
    if let Some(i) = remove {
        references.remove(i);
    }
    let label = ui.label("Add reference");
    ComboBox::from_id_salt("audit_source")
        .selected_text(if material_only {
            "Choose a material stream"
        } else {
            "Choose a stream or unit"
        })
        .show_ui(ui, |ui| {
            for (source, name) in choices {
                if !references.iter().any(|r| r.source == source)
                    && ui.selectable_label(false, name).clicked()
                {
                    references.push(AuditReference {
                        source,
                        direction: AuditDirection::In,
                    });
                }
            }
        })
        .response
        .labelled_by(label.id);
    ui.end_row();
    if !material_only {
        note_row(
            ui,
            "Use process terms as In for equipment inside the envelope. They include unstreamed duty, material exchange, elevation work and reaction generation.",
        );
    }
}
