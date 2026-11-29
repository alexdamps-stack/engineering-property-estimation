//! Specification forms of the simple/logical group; owned by the
//! simple/logical work package.

use eframe::egui::{ComboBox, Ui};
use flowsheet_core::Flowsheet;
use flowsheet_core::units::simple_logical::{
    MAX_SELECTOR_INLETS, MAX_VIRTUAL_STREAM_PORTS, SetSource, SetSpec, SetStreamProperty, SetTarget,
    SetTargetField,
};
use flowsheet_core::units::{GroupSpec, SimpleLogicalSpec};

use super::{
    count_field, drawn_only_note, note_row, opt_field, value_field, vessel_thermal_fields,
};
use crate::units::{DisplayUnits, Quantity};

/// Form of a [`SimpleLogicalSpec`].
pub(super) fn form(
    ui: &mut Ui,
    spec: &mut SimpleLogicalSpec,
    u: DisplayUnits,
    components: &[String],
    fs: &Flowsheet,
) {
    let kind = spec.kind();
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
                s.outlet_factors.resize(usize::from(outlets), 1.0);
            }
            for (i, factor) in s.outlet_factors.iter_mut().enumerate() {
                value_field(
                    ui,
                    &format!("Outlet {} flow factor", i + 1),
                    factor,
                    Quantity::Factor,
                    u,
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
        }
        SimpleLogicalSpec::RecycleBlock(_) => note_row(
            ui,
            "Place on a recycle loop to use the outlet stream as the tear. The block passes the inlet through unchanged.",
        ),
        SimpleLogicalSpec::Set(s) => set_form(ui, s, fs),
        _ => {}
    }
    drawn_only_note(ui, kind);
}

fn set_form(ui: &mut Ui, spec: &mut SetSpec, fs: &Flowsheet) {
    let source_name = match spec.source {
        None => "Choose a source".into(),
        Some(SetSource::MaterialStream { stream, .. }) => fs
            .stream(stream)
            .map_or_else(|| format!("{stream} (missing)"), |s| s.name.clone()),
        Some(SetSource::UnitDuty(unit)) => fs.unit(unit).map_or_else(
            || format!("{unit} (missing)"),
            |u| format!("{} · duty", u.name),
        ),
    };
    let label = ui.label("Source");
    ComboBox::from_id_salt("set_source")
        .selected_text(source_name)
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut spec.source, None, "Choose a source");
            let property = match spec.source {
                Some(SetSource::MaterialStream { property, .. }) => property,
                _ => SetStreamProperty::Temperature,
            };
            for stream in fs.material_streams() {
                ui.selectable_value(
                    &mut spec.source,
                    Some(SetSource::MaterialStream {
                        stream: stream.id,
                        property,
                    }),
                    &stream.name,
                );
            }
            for unit in fs.units() {
                let source = SetSource::UnitDuty(unit.id);
                if source.producer(fs).is_some() {
                    ui.selectable_value(
                        &mut spec.source,
                        Some(source),
                        format!("{} · duty", unit.name),
                    );
                }
            }
        })
        .response
        .labelled_by(label.id);
    ui.end_row();

    if let Some(SetSource::MaterialStream { property, .. }) = &mut spec.source {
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

    let target_name = spec.target.map_or_else(
        || "Choose a target".into(),
        |target| {
            let name = fs
                .unit(target.unit)
                .map_or_else(|| format!("{} (missing)", target.unit), |u| u.name.clone());
            format!("{name} · {}", target.field.label())
        },
    );
    let label = ui.label("Target");
    ComboBox::from_id_salt("set_target")
        .selected_text(target_name)
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut spec.target, None, "Choose a target");
            for unit in fs.units() {
                for field in SetTargetField::ALL {
                    if spec
                        .source
                        .is_some_and(|source| !source.is_compatible(field))
                    {
                        continue;
                    }
                    if let Some(value) = field.input(&unit.spec) {
                        let target = SetTarget {
                            unit: unit.id,
                            field,
                        };
                        let fixed = if value.is_some() { " (fixed)" } else { "" };
                        ui.selectable_value(
                            &mut spec.target,
                            Some(target),
                            format!("{} · {}{fixed}", unit.name, field.label()),
                        );
                    }
                }
            }
        })
        .response
        .labelled_by(label.id);
    ui.end_row();
    note_row(
        ui,
        "Set copies the source value. Select the target's specification mode and leave its input blank.",
    );
}
