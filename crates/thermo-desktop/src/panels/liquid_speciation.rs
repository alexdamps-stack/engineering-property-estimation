use eframe::egui::{self, RichText, Ui};
use flowsheet_project::{PackageId, PhaseResult, StreamResult};
use property_packages::{LiquidSpeciation, LiquidSpeciationDescriptor};

use super::result_value;
use crate::component_display::species_label;
use crate::editor::Editor;
use crate::property_analysis::tables::named_table;
use crate::units::{Quantity, UnitDisplay};

pub(super) fn descriptor(
    ed: &Editor,
    result: Option<&StreamResult>,
) -> Option<&'static LiquidSpeciationDescriptor> {
    let id = result
        .and_then(|result| result.package_id)
        .unwrap_or(PackageId::DEFAULT);
    let selection = ed.package_selection(id)?;
    selection
        .variant
        .descriptor()
        .liquid_speciation
        .map(|get| get())
}

pub(super) struct LiquidReadings<'a> {
    pub(super) descriptor: &'static LiquidSpeciationDescriptor,
    pub(super) result: &'a LiquidSpeciation,
    apparent_flow_mol_s: f64,
}

impl<'a> LiquidReadings<'a> {
    pub(super) fn new(
        descriptor: &'static LiquidSpeciationDescriptor,
        stream: &StreamResult,
        phase: &'a PhaseResult,
    ) -> Option<Self> {
        Some(Self {
            descriptor,
            result: phase.speciation.as_ref()?,
            apparent_flow_mol_s: stream.molar_flow_mol_s * phase.fraction,
        })
    }

    pub(super) fn amount(&self, id: &str, units: UnitDisplay) -> Option<f64> {
        Some(units.si_to_display(
            Quantity::MolarFlow,
            self.result.amount(id)? * self.apparent_flow_mol_s,
        ))
    }

    pub(super) fn molality(&self, id: &str) -> Option<f64> {
        self.descriptor.molality(self.result, id)
    }

    pub(super) fn ionic_strength(&self) -> Option<f64> {
        self.descriptor.ionic_strength(self.result)
    }

    pub(super) fn ph_reason(&self) -> Option<&'static str> {
        self.descriptor
            .ph_unavailable_reason
            .filter(|_| self.result.ph.is_none())
    }
}

pub(super) fn show(
    ui: &mut Ui,
    descriptor: &'static LiquidSpeciationDescriptor,
    stream: &StreamResult,
    phases: &[PhaseResult],
    units: UnitDisplay,
    stale: bool,
) {
    egui::CollapsingHeader::new("Liquid speciation")
        .default_open(true)
        .show(ui, |ui| {
            let mut liquids = phases
                .iter()
                .filter_map(|phase| {
                    LiquidReadings::new(descriptor, stream, phase).map(|liquid| (phase, liquid))
                })
                .peekable();
            if liquids.peek().is_none() {
                ui.label("No liquid speciation result.");
                return;
            }
            for (phase, liquid) in liquids {
                ui.push_id(&phase.label, |ui| show_liquid(ui, &liquid, units, stale));
            }
        });
}

fn show_liquid(ui: &mut Ui, liquid: &LiquidReadings<'_>, units: UnitDisplay, stale: bool) {
    let molality_unit = liquid.descriptor.molality_unit;
    for (name, value, unit) in [
        ("pH", liquid.result.ph, ""),
        (
            "CO₂ loading",
            Some(liquid.result.co2_loading_mol_per_mol_mea),
            "mol CO₂/mol amine",
        ),
        ("Ionic strength", liquid.ionic_strength(), molality_unit),
    ] {
        ui.horizontal_wrapped(|ui| {
            ui.label(name);
            if let Some(value) = value {
                result_value(
                    ui,
                    format!("{} {unit}", units.compact_value(value)).trim_end(),
                    stale,
                );
            } else {
                ui.weak("Unavailable");
            }
        });
        if name == "pH"
            && let Some(reason) = liquid.ph_reason()
        {
            ui.label(RichText::new(reason).small());
        }
    }

    let species = &liquid.result.species;
    let amounts = units.table_decimals(species.iter().filter_map(|s| liquid.amount(&s.id, units)));
    let molalities = units.table_decimals(species.iter().filter_map(|s| liquid.molality(&s.id)));
    let solvent = liquid.descriptor.molality_solvent.map(|(id, _)| id);
    let rows = species
        .iter()
        .map(|s| {
            vec![
                species_label(&s.id).into(),
                liquid
                    .amount(&s.id, units)
                    .map_or_else(|| "Unavailable".into(), |n| units.table_value(n, amounts)),
                liquid
                    .molality(&s.id)
                    .map_or_else(|| "—".into(), |n| units.table_value(n, molalities)),
            ]
        })
        .collect::<Vec<_>>();
    named_table(
        ui,
        "True liquid species results",
        &[
            "True species".into(),
            format!("Amount ({})", units.symbol(Quantity::MolarFlow)),
            format!("Molality ({molality_unit})"),
        ],
        &rows,
        !stale,
        |_, name, _| egui::Label::new(name).truncate(),
        |row, col| {
            (col == 2 && Some(species[row].id.as_str()) == solvent)
                .then_some("Molality is undefined for the reference solvent")
        },
    );
}

pub(super) fn verification(
    ui: &mut Ui,
    descriptor: &'static LiquidSpeciationDescriptor,
    phase: &PhaseResult,
    units: UnitDisplay,
    stale: bool,
) {
    let Some(speciation) = &phase.speciation else {
        return;
    };
    ui.strong("Liquid speciation verification");
    let verification = speciation.verification.as_ref();
    for (label, value, unit) in [
        (
            "Maximum mass-action residual",
            verification.and_then(|v| v.max_mass_action_residual),
            "ln activity ratio",
        ),
        (
            "Charge residual",
            verification.and_then(|v| v.charge_residual),
            descriptor.molality_unit,
        ),
    ] {
        ui.horizontal_wrapped(|ui| {
            ui.label(label);
            if let Some(value) = value {
                result_value(
                    ui,
                    format!("{} {unit}", units.decimal().format(format!("{value:.3e}"))),
                    stale,
                );
            } else {
                ui.weak("Unavailable");
            }
        });
    }
}
