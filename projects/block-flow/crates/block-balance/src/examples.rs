use crate::{Document, EnergyKind, EnergySpec, FlowSpec, Id, MassSpec, Quantity, Role};

mod plants;

#[derive(Clone, Copy)]
pub enum ProcessExample {
    PowerToLiquid(PtlExample),
    GasFiredCombinedCycle,
    BiomassToBiomethane,
}

impl ProcessExample {
    pub fn power_to_liquid() -> impl Iterator<Item = Self> {
        PtlExample::ALL.into_iter().map(Self::PowerToLiquid)
    }

    pub const PLANTS: [Self; 2] = [Self::GasFiredCombinedCycle, Self::BiomassToBiomethane];

    pub fn label(self) -> &'static str {
        match self {
            Self::PowerToLiquid(route) => route.label(),
            Self::GasFiredCombinedCycle => "Gas-fired combined cycle",
            Self::BiomassToBiomethane => "Biomass to biomethane",
        }
    }

    pub fn file_stem(self) -> &'static str {
        match self {
            Self::PowerToLiquid(route) => route.file_stem(),
            Self::GasFiredCombinedCycle => "gas-fired-combined-cycle",
            Self::BiomassToBiomethane => "biomass-to-biomethane",
        }
    }

    pub fn document(self) -> Document {
        match self {
            Self::PowerToLiquid(route) => route.document(),
            Self::GasFiredCombinedCycle => plants::gas_fired_combined_cycle(),
            Self::BiomassToBiomethane => plants::biomass_to_biomethane(),
        }
    }
}

/// Comparable block-level Power-to-Liquid examples inspired by Eyberg et al.
/// (2024). The rates are illustrative and share a 100 MW electrical input.
#[derive(Clone, Copy)]
pub enum PtlExample {
    FischerTropsch,
    MethanolToJet,
}

impl PtlExample {
    pub const ALL: [Self; 2] = [Self::FischerTropsch, Self::MethanolToJet];

    pub fn label(self) -> &'static str {
        match self {
            Self::FischerTropsch => "Fischer–Tropsch",
            Self::MethanolToJet => "Methanol-to-Jet",
        }
    }

    pub fn file_stem(self) -> &'static str {
        match self {
            Self::FischerTropsch => "fischer-tropsch",
            Self::MethanolToJet => "methanol-to-jet",
        }
    }

    pub fn document(self) -> Document {
        let mut doc = Document::default();
        doc.energy_enabled = true;
        doc.energy_reference = "Illustrative LHV at 25 °C. Water, CO₂ and O₂ carry 0 kW.".into();
        let (synthesis_label, syngas_mw, recycle_t_h, recovered_mw, purge_t_h) = match self {
            Self::FischerTropsch => ("FT synthesis", 57.4, 1.2, 3.0, 0.60),
            Self::MethanolToJet => ("Methanol synthesis", 56.9, 0.8, 2.0, 0.55),
        };
        let mut block = |role, name: &str, x, y| {
            doc.add_block(role, name.into(), [x, y])
                .expect("PtL example block")
        };
        let power = block(Role::Source, "Electricity", 20.0, 180.0);
        let air = block(Role::Source, "CO₂ in air (net)", 20.0, 65.0);
        let makeup = block(Role::Source, "Water feed", 20.0, 295.0);
        let capture = block(Role::Process, "Direct air capture", 220.0, 65.0);
        let electrolysis = block(Role::Process, "Solid oxide electrolysis", 220.0, 295.0);
        let syngas = block(Role::Process, "Syngas preparation", 420.0, 180.0);
        let synthesis = block(Role::Process, synthesis_label, 620.0, 180.0);
        let upgrading = match self {
            Self::FischerTropsch => synthesis,
            Self::MethanolToJet => block(Role::Process, "Olefins & upgrading", 820.0, 180.0),
        };
        let split_x = if upgrading == synthesis {
            820.0
        } else {
            1020.0
        };
        let split = block(Role::Process, "Fuel fractionation", split_x, 180.0);
        let oxygen = block(Role::Sink, "Oxygen", 420.0, 320.0);
        let water = block(Role::Sink, "Process water", split_x, 320.0);
        let rejected = block(Role::Sink, "Rejected heat", 620.0, 440.0);
        let purge = block(Role::Sink, "Light-gas purge", 820.0, 65.0);
        let jet = block(Role::Sink, "Jet-range product", split_x + 200.0, 130.0);
        let other = block(Role::Sink, "Other hydrocarbons", split_x + 200.0, 240.0);

        material(
            &mut doc,
            air,
            capture,
            "Net CO₂ from air",
            tonnes_per_hour(12.0),
            megawatts(0.0),
        );
        material(
            &mut doc,
            capture,
            syngas,
            "Captured CO₂",
            MassSpec::Remainder,
            megawatts(0.0),
        );
        material(
            &mut doc,
            makeup,
            electrolysis,
            "Electrolysis water",
            tonnes_per_hour(14.85),
            megawatts(0.0),
        );
        material(
            &mut doc,
            electrolysis,
            oxygen,
            "Oxygen",
            MassSpec::Remainder,
            megawatts(0.0),
        );
        material(
            &mut doc,
            electrolysis,
            syngas,
            "Hydrogen",
            tonnes_per_hour(1.65),
            EnergySpec::SpecificEnthalpy(120e6),
        );

        energy(
            &mut doc,
            power,
            electrolysis,
            "Electrolysis power",
            EnergyKind::ElectricalPower,
            megawatts(70.0),
        );
        energy(
            &mut doc,
            power,
            capture,
            "Capture power",
            EnergyKind::ElectricalPower,
            megawatts(16.0),
        );
        energy(
            &mut doc,
            power,
            syngas,
            "Syngas preparation power",
            EnergyKind::ElectricalPower,
            megawatts(14.0),
        );
        energy(
            &mut doc,
            synthesis,
            capture,
            "Heat recovery to capture",
            EnergyKind::Heat,
            megawatts(recovered_mw),
        );
        material(
            &mut doc,
            synthesis,
            syngas,
            "Light-gas recycle",
            tonnes_per_hour(recycle_t_h),
            EnergySpec::SpecificEnthalpy(14.4e6),
        );
        material(
            &mut doc,
            syngas,
            water,
            "Syngas preparation water",
            tonnes_per_hour(3.8),
            megawatts(0.0),
        );
        material(
            &mut doc,
            syngas,
            synthesis,
            "Syngas",
            MassSpec::Remainder,
            megawatts(syngas_mw),
        );
        material(
            &mut doc,
            synthesis,
            purge,
            "Light-gas purge",
            tonnes_per_hour(purge_t_h),
            EnergySpec::SpecificEnthalpy(15e6),
        );
        material(
            &mut doc,
            synthesis,
            water,
            "Synthesis water",
            MassSpec::Remainder,
            megawatts(0.0),
        );

        let (syncrude, syncrude_t_h, jet_t_h) = match self {
            Self::FischerTropsch => ("FT syncrude", 3.40, 1.09),
            Self::MethanolToJet => {
                material(
                    &mut doc,
                    synthesis,
                    upgrading,
                    "Methanol",
                    tonnes_per_hour(7.85),
                    EnergySpec::SpecificEnthalpy(19.9e6),
                );
                material(
                    &mut doc,
                    upgrading,
                    water,
                    "Upgrading water",
                    MassSpec::Remainder,
                    megawatts(0.0),
                );
                energy(
                    &mut doc,
                    upgrading,
                    rejected,
                    "Upgrading heat rejected",
                    EnergyKind::Cooling,
                    EnergySpec::Remainder,
                );
                ("MtJ syncrude", 3.37, 1.08)
            }
        };
        material(
            &mut doc,
            upgrading,
            split,
            syncrude,
            tonnes_per_hour(syncrude_t_h),
            EnergySpec::SpecificEnthalpy(43e6),
        );
        material(
            &mut doc,
            split,
            jet,
            "Jet-range product",
            MassSpec::Share(jet_t_h / syncrude_t_h),
            EnergySpec::FollowMassSplit,
        );
        material(
            &mut doc,
            split,
            other,
            "Other hydrocarbons",
            MassSpec::Remainder,
            EnergySpec::Remainder,
        );

        for (stage, name) in [
            (capture, "Capture heat rejected"),
            (electrolysis, "Electrolysis heat rejected"),
            (syngas, "Syngas preparation heat rejected"),
            (synthesis, "Synthesis heat rejected"),
        ] {
            energy(
                &mut doc,
                stage,
                rejected,
                name,
                EnergyKind::Cooling,
                EnergySpec::Remainder,
            );
        }
        doc
    }
}

fn tonnes_per_hour(value: f64) -> MassSpec {
    MassSpec::Fixed(Quantity::Mass.from_display(value * 1000.0))
}

fn megawatts(value: f64) -> EnergySpec {
    EnergySpec::Fixed(value * 1e6)
}

fn material(doc: &mut Document, from: Id, to: Id, name: &str, mass: MassSpec, energy: EnergySpec) {
    doc.add_flow(
        from,
        to,
        name.into(),
        FlowSpec::Material {
            mass: Some(mass),
            energy: Some(energy),
        },
    )
    .expect("example material flow");
}

fn energy(doc: &mut Document, from: Id, to: Id, name: &str, kind: EnergyKind, spec: EnergySpec) {
    doc.add_energy_flow(from, to, name.into(), kind, spec)
        .expect("example energy flow");
}
