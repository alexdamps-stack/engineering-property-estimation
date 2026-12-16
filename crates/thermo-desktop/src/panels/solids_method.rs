use eframe::egui::Ui;
use flowsheet_core::UnitKind;

/// Equipment loads omitted by solids methods, including methods without
/// dedicated energy ports. Keep the inspector and scope totals in agreement.
pub(crate) fn unavailable_loads(kind: UnitKind) -> (bool, bool) {
    let heat = kind == UnitKind::Granulator;
    let power = matches!(kind, UnitKind::Granulator | UnitKind::Baghouse)
        || kind
            .energy_ports()
            .iter()
            .any(|port| port.name == "power" && port.unavailable_reason.is_some());
    (heat, power)
}

pub(super) fn show(ui: &mut Ui, kind: UnitKind) {
    use UnitKind::*;

    let (scope, evidence, duty, guide) = match kind {
        CalciumLooping | Carbonator | Calciner => (
            "Steady-state calcium screening at 0.8–2 bar absolute. CaO utilization and calcination conversion are prescribed.",
            "Combined and explicit circuits agree on the case matrix. Sorbent ageing and attrition are omitted.",
            "Vessel duties include reaction heat and sensible heat. Gas conditioning is reported separately.",
            "docs/calcium-looping.md",
        ),
        Crystallizer => (
            "Already-cooled binary KCl brine at 298.15 K and 100 kPa. Seed growth uses geometric volume allocation.",
            "Measured saturation and independent material enthalpy checks support equilibrium yield and heat calculations. Seed growth kinetics are outside the evidence.",
            "Isothermal precipitation duty is outlet minus inlet enthalpy. Sensible cooling to the feed temperature is outside this balance.",
            "docs/solids-size-change.md#binary-kcl-and-water",
        ),
        Crusher => (
            "The specified matrix applies to a matching dry mesh. Calibrated jaw gradation applies to the reference jaw and 16–25 mm Jaźwica dolomite at 5.9–8.5 mm closed-side settings.",
            "Matrix benchmarks check mass transfer. Held-out jaw tests check cumulative sieve passing.",
            "The specified balance preserves material enthalpy.",
            "docs/solids-size-change.md",
        ),
        Granulator => (
            "Dry single-constituent seeds in one occupied class at the calibration concentration.",
            "The size distribution matches the constant-kernel equation. The glass-bead holdout failed the physical prediction limits.",
            "The balance preserves material enthalpy.",
            "docs/solids-size-change.md#constant-kernel-granulator",
        ),
        Cyclone => (
            "Reverse-flow cyclone screening for a single vapor with dry dust at 5–25 m/s, 273.15–450 K and up to 1 g/m³ inlet dust.",
            "Grade and pressure equations reproduce independent arithmetic. Experimental oil-mist comparisons missed the grade and pressure screens.",
            "The gas pressure drop is isenthalpic. The solids retain their sensible enthalpy.",
            "docs/dry-particulate-collection.md#cyclone-screening-rating",
        ),
        Baghouse | ElectrostaticPrecipitator => (
            "Prescribed grade and pressure drop for one matched single-vapor and dry-dust operating point.",
            "Reacting cases verify dry-class, pressure and energy balances. Equipment rating requires matched grade and pressure data.",
            "The gas pressure drop is isenthalpic.",
            "docs/dry-particulate-collection.md#baghouse-and-esp-specifications",
        ),
        VenturiScrubber => (
            "Prescribed grade, drop and liquid transfer for single-phase gas and water-based liquor at the entered operating point.",
            "Reacting cases verify dry and liquid balances. The EPA pilot comparison documents geometry and condition dependence.",
            "Duty is outlet minus inlet enthalpy at the common outlet temperature, including sensible heat and evaporation.",
            "docs/wet-particulate-collection.md",
        ),
        Hydrocyclone | RotaryFilter | Centrifuge | SolidsWasher => (
            "Prescribed slurry separation or complete-mix washing with single-phase liquor. Solids are inert during liquid contact.",
            "Independent filter and washer calculations and reacting purge cases check mass closure at prescribed operating points.",
            "The balance is adiabatic at the lowest flowing fluid pressure.",
            "docs/slurry-purge-treatment.md",
        ),
        Dryer => (
            "Prescribed retained-water evaporation and outlet temperature with single-phase exhaust vapor and remaining cake liquor.",
            "An isothermal water-evaporation check compares duty with the IAPWS latent-heat estimate. Drying kinetics are outside the method.",
            "Duty includes evaporation and sensible heating or cooling.",
            "docs/slurry-purge-treatment.md",
        ),
        SolidsSeparator | Screen => (
            "Prescribed solids recovery. The screen uses one oversize recovery per inlet size bin.",
            "The method accounts for mass at the specified split. Equipment rating requires measured recovery data.",
            "Solids carry their sensible enthalpy through the split.",
            "docs/particle-material-streams.md#specified-solids-separator-and-screen",
        ),
        _ => return,
    };
    ui.collapsing("Method, evidence and duty basis", |ui| {
        ui.label(scope);
        ui.label(evidence);
        let suffix = match unavailable_loads(kind) {
            (true,true) => " Equipment heat and power are unavailable.",
            (_,true) if kind == Crusher => " Crusher power is unavailable.",
            (_,true) if kind == Centrifuge => " Centrifuge power is unavailable.",
            (_,true) => " Collection power is unavailable.",
            _ => "",
        };
        ui.label(format!("{duty}{suffix}"));
        let link = ui.hyperlink_to(
            "Read the method guide",
            format!("https://github.com/alexdamps-stack/engineering-property-estimation/blob/main/{guide}"),
        );
        if link.gained_focus() {
            link.scroll_to_me(None);
        }
    });
}
