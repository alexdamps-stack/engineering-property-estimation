//! Solids group (#198–#211): cyclone, hydrocyclone, baghouse, rotary
//! filter, simple solids separator, crystallizer, centrifuge, electrostatic
//! precipitator, venturi scrubber, crusher, screen, dryer, granulator and
//! solids washer.
//!
//! Owned by the solids work package (`docs/a17-architecture.md`). Every kind
//! needs a solids substream / particle-size-distribution model.
//! Calcium looping solves a closed solid circuit within one native unit.

use super::{CalcContext, GroupSpec, UnitInputs, UnitOutput, kind_info};
use crate::unit::{CalculationStatus, KindInfo, PaletteCategory, PortSpec, SpecIssue, UnitKind};

mod calcium_looping;
mod calcium_stages;
mod crystallizer;
mod dry_collection;
mod jaw_crusher;
mod separation;
mod size_change;
mod slurry;
mod venturi;
pub use calcium_looping::{CalciumLoopingResult, CalciumLoopingSpec};
pub use calcium_stages::{CalcinerSpec, CalciumStageResult, CarbonatorSpec, calcium_sorbent};
pub use crystallizer::{CrystallizationResult, CrystallizerSpec};
pub use dry_collection::{CycloneSpec, DryCollectionResult, SpecifiedDryCollectorSpec};
pub use jaw_crusher::JawCrusherRatingSpec;
pub use separation::{ScreenSpec, SolidsSeparationResult, SolidsSeparatorSpec};
pub use size_change::{CrusherSpec, GranulationResult, GranulatorSpec};
pub use slurry::{CakeSeparationSpec, DryerSpec, HydrocycloneSpec, SolidsWasherSpec};
pub use venturi::{VenturiScrubberSpec, WetCollectionResult};

/// Specified rotary vacuum filtration (#201).
pub type RotaryFilterSpec = CakeSeparationSpec;

/// Specified centrifugation (#204).
pub type CentrifugeSpec = CakeSeparationSpec;

/// Slurry units can move components between retained liquid and free carrier.
pub(crate) fn transfers_liquor(kind: UnitKind) -> bool {
    matches!(
        kind,
        UnitKind::Hydrocyclone
            | UnitKind::RotaryFilter
            | UnitKind::Centrifuge
            | UnitKind::SolidsWasher
            | UnitKind::Dryer
            | UnitKind::VenturiScrubber
    )
}

const fn split(a: &'static str, b: &'static str) -> [PortSpec; 3] {
    [
        PortSpec::inlet("in"),
        PortSpec::outlet(a),
        PortSpec::outlet(b),
    ]
}

const fn contact(
    in_a: &'static str,
    in_b: &'static str,
    out_a: &'static str,
    out_b: &'static str,
) -> [PortSpec; 4] {
    [
        PortSpec::inlet(in_a),
        PortSpec::inlet(in_b),
        PortSpec::outlet(out_a),
        PortSpec::outlet(out_b),
    ]
}

/// Metadata of a solids kind.
pub(crate) fn info(kind: UnitKind) -> KindInfo {
    const GAS_SOLIDS: [PortSpec; 3] = split("gas", "solids");
    const HYDROCYCLONE: [PortSpec; 3] = split("overflow", "underflow");
    const FILTER: [PortSpec; 3] = split("filtrate", "cake");
    const SEPARATOR: [PortSpec; 3] = split("fluid", "solids");
    const CRYSTALLIZER: [PortSpec; 3] = split("vapor", "slurry");
    const CENTRIFUGE: [PortSpec; 3] = split("liquid", "solids");
    const SCREEN: [PortSpec; 3] = split("oversize", "undersize");
    const SINGLE: [PortSpec; 2] = [PortSpec::inlet("in"), PortSpec::outlet("out")];
    const VENTURI: [PortSpec; 4] = contact("gas in", "liquid in", "gas out", "slurry");
    const DRYER: [PortSpec; 4] = contact("wet solids", "gas in", "dry solids", "gas out");
    const WASHER: [PortSpec; 4] = contact("solids in", "wash in", "solids out", "wash out");
    const DUTY: [PortSpec; 1] = [PortSpec::energy_inlet("duty")];
    const CENTRIFUGE_POWER: [PortSpec; 1] = [PortSpec::energy_inlet("power")
        .unavailable("The specified cake separation method does not calculate centrifuge power")];
    const ESP_POWER: [PortSpec; 1] = [PortSpec::energy_inlet("power").unavailable(
        "The specified grade efficiency and pressure drop method does not calculate ESP power",
    )];
    const CRUSHER_POWER: [PortSpec; 1] = [PortSpec::energy_inlet("power").unavailable(
        "The breakage matrix and calibrated jaw gradation methods do not calculate crusher power",
    )];
    const LOOP_GASES: [PortSpec; 3] = split("stack gas", "recovered CO₂");
    const LOOP_HEAT: [PortSpec; 3] = [
        PortSpec::energy_outlet("carbonator heat"),
        PortSpec::energy_inlet("calciner heat"),
        PortSpec::energy_outlet("gas cooling heat"),
    ];
    const CARBONATOR: [PortSpec; 5] = [
        PortSpec::inlet("flue gas"),
        PortSpec::inlet("solids return"),
        PortSpec::inlet("CaO makeup"),
        PortSpec::outlet("stack gas"),
        PortSpec::outlet("carbonated solids and crossover"),
    ];
    const CARBONATOR_HEAT: [PortSpec; 2] = [
        PortSpec::energy_outlet("vessel heat"),
        PortSpec::energy_outlet("gas conditioning"),
    ];
    const CALCINER: [PortSpec; 3] = split("recovered CO₂", "regenerated solids");
    const CALCINER_HEAT: [PortSpec; 2] = [
        PortSpec::energy_inlet("vessel heat"),
        PortSpec::energy_outlet("gas conditioning"),
    ];
    let solids = |label, tag, ports, energy, issue| {
        kind_info(label, tag, PaletteCategory::Solids, ports, energy, issue)
    };
    match kind {
        UnitKind::Cyclone => solids("Cyclone", "CY", &GAS_SOLIDS, &[], 198),
        UnitKind::Hydrocyclone => solids("Hydrocyclone", "HC", &HYDROCYCLONE, &[], 199),
        UnitKind::Baghouse => solids("Baghouse filter", "BH", &GAS_SOLIDS, &[], 200),
        UnitKind::RotaryFilter => solids("Rotary vacuum filter", "F", &FILTER, &[], 201),
        UnitKind::SolidsSeparator => solids("Solids separator", "SS", &SEPARATOR, &[], 202),
        UnitKind::Crystallizer => solids("Crystallizer", "CR", &CRYSTALLIZER, &DUTY, 203),
        UnitKind::Centrifuge => solids("Centrifuge", "CF", &CENTRIFUGE, &CENTRIFUGE_POWER, 204),
        UnitKind::ElectrostaticPrecipitator => solids(
            "Electrostatic precipitator",
            "ESP",
            &GAS_SOLIDS,
            &ESP_POWER,
            205,
        ),
        UnitKind::VenturiScrubber => solids("Venturi scrubber", "VS", &VENTURI, &DUTY, 206),
        UnitKind::Crusher => solids("Crusher", "CRU", &SINGLE, &CRUSHER_POWER, 207),
        UnitKind::Screen => solids("Screen", "SCR", &SCREEN, &[], 208),
        UnitKind::Dryer => solids("Dryer", "DR", &DRYER, &DUTY, 209),
        UnitKind::Granulator => solids("Granulator", "GR", &SINGLE, &[], 210),
        UnitKind::SolidsWasher => solids("Solids washer", "SW", &WASHER, &[], 211),
        UnitKind::CalciumLooping => KindInfo {
            label: "Calcium looping",
            tag_series: "CAL",
            category: PaletteCategory::Solids,
            ports: &LOOP_GASES,
            energy_ports: &LOOP_HEAT,
            issue: None,
        },
        UnitKind::Carbonator => KindInfo {
            label: "Carbonator",
            tag_series: "CBR",
            category: PaletteCategory::Solids,
            ports: &CARBONATOR,
            energy_ports: &CARBONATOR_HEAT,
            issue: None,
        },
        UnitKind::Calciner => KindInfo {
            label: "Calciner",
            tag_series: "CLC",
            category: PaletteCategory::Solids,
            ports: &CALCINER,
            energy_ports: &CALCINER_HEAT,
            issue: None,
        },
        _ => unreachable!("{kind:?} is not a solids kind"),
    }
}

/// Calculation status of a solids kind.
pub(crate) fn status(_kind: UnitKind) -> CalculationStatus {
    CalculationStatus::Calculated
}

/// Specifications of the solids kinds.
#[derive(Debug, Clone, PartialEq)]
pub enum SolidsSpec {
    /// Cyclone (#198).
    Cyclone(CycloneSpec),
    /// Hydrocyclone (#199).
    Hydrocyclone(HydrocycloneSpec),
    /// Baghouse / fabric filter (#200).
    Baghouse(SpecifiedDryCollectorSpec),
    /// Rotary vacuum / cake filter (#201).
    RotaryFilter(RotaryFilterSpec),
    /// Simple solids separator (#202).
    SolidsSeparator(SolidsSeparatorSpec),
    /// Crystallizer (#203).
    Crystallizer(CrystallizerSpec),
    /// Centrifuge (#204).
    Centrifuge(CentrifugeSpec),
    /// Electrostatic precipitator (#205).
    ElectrostaticPrecipitator(SpecifiedDryCollectorSpec),
    /// Venturi scrubber (#206).
    VenturiScrubber(VenturiScrubberSpec),
    /// Crusher (#207).
    Crusher(CrusherSpec),
    /// Screen / classifier (#208).
    Screen(ScreenSpec),
    /// Dryer (#209).
    Dryer(DryerSpec),
    /// Granulator / fluidised bed (#210).
    Granulator(GranulatorSpec),
    /// Solids washer / CCD (#211).
    SolidsWasher(SolidsWasherSpec),
    /// Integrated CaO/CaCO₃/CaSO₄ loop.
    CalciumLooping(CalciumLoopingSpec),
    Carbonator(CarbonatorSpec),
    Calciner(CalcinerSpec),
}

/// Default specification of a solids kind.
pub(crate) fn default_spec(kind: UnitKind) -> SolidsSpec {
    use SolidsSpec as S;
    match kind {
        UnitKind::Cyclone => S::Cyclone(Default::default()),
        UnitKind::Hydrocyclone => S::Hydrocyclone(Default::default()),
        UnitKind::Baghouse => S::Baghouse(Default::default()),
        UnitKind::RotaryFilter => S::RotaryFilter(Default::default()),
        UnitKind::SolidsSeparator => S::SolidsSeparator(Default::default()),
        UnitKind::Crystallizer => S::Crystallizer(Default::default()),
        UnitKind::Centrifuge => S::Centrifuge(Default::default()),
        UnitKind::ElectrostaticPrecipitator => S::ElectrostaticPrecipitator(Default::default()),
        UnitKind::VenturiScrubber => S::VenturiScrubber(Default::default()),
        UnitKind::Crusher => S::Crusher(Default::default()),
        UnitKind::Screen => S::Screen(Default::default()),
        UnitKind::Dryer => S::Dryer(Default::default()),
        UnitKind::Granulator => S::Granulator(Default::default()),
        UnitKind::SolidsWasher => S::SolidsWasher(Default::default()),
        UnitKind::CalciumLooping => S::CalciumLooping(Default::default()),
        UnitKind::Carbonator => S::Carbonator(Default::default()),
        UnitKind::Calciner => S::Calciner(Default::default()),
        _ => unreachable!("{kind:?} has no SolidsSpec"),
    }
}

impl GroupSpec for SolidsSpec {
    fn kind(&self) -> UnitKind {
        use SolidsSpec as S;
        match self {
            S::Cyclone(_) => UnitKind::Cyclone,
            S::Hydrocyclone(_) => UnitKind::Hydrocyclone,
            S::Baghouse(_) => UnitKind::Baghouse,
            S::RotaryFilter(_) => UnitKind::RotaryFilter,
            S::SolidsSeparator(_) => UnitKind::SolidsSeparator,
            S::Crystallizer(_) => UnitKind::Crystallizer,
            S::Centrifuge(_) => UnitKind::Centrifuge,
            S::ElectrostaticPrecipitator(_) => UnitKind::ElectrostaticPrecipitator,
            S::VenturiScrubber(_) => UnitKind::VenturiScrubber,
            S::Crusher(_) => UnitKind::Crusher,
            S::Screen(_) => UnitKind::Screen,
            S::Dryer(_) => UnitKind::Dryer,
            S::Granulator(_) => UnitKind::Granulator,
            S::SolidsWasher(_) => UnitKind::SolidsWasher,
            S::CalciumLooping(_) => UnitKind::CalciumLooping,
            S::Carbonator(_) => UnitKind::Carbonator,
            S::Calciner(_) => UnitKind::Calciner,
        }
    }

    fn issues(&self) -> Vec<SpecIssue> {
        match self {
            Self::CalciumLooping(spec) => spec.issues(),
            Self::Carbonator(spec) => spec.issues(),
            Self::Calciner(spec) => spec.issues(),
            Self::SolidsSeparator(spec) => spec.issues(),
            Self::Screen(spec) => spec.issues(),
            Self::Cyclone(spec) => spec.issues(),
            Self::Baghouse(spec) | Self::ElectrostaticPrecipitator(spec) => spec.issues(),
            Self::Hydrocyclone(spec) => spec.issues(),
            Self::RotaryFilter(spec) | Self::Centrifuge(spec) => spec.issues(),
            Self::SolidsWasher(spec) => spec.issues(),
            Self::Dryer(spec) => spec.issues(),
            Self::VenturiScrubber(spec) => spec.issues(),
            Self::Crusher(spec) => spec.issues(),
            Self::Granulator(spec) => spec.issues(),
            Self::Crystallizer(spec) => spec.issues(),
        }
    }
}

/// Calculates a solids unit.
pub(crate) fn calculate(
    _kind: UnitKind,
    spec: &SolidsSpec,
    inputs: &UnitInputs,
    ctx: &CalcContext,
) -> Result<UnitOutput, String> {
    match spec {
        SolidsSpec::CalciumLooping(spec) => spec.calculate(&inputs.material[0], ctx),
        SolidsSpec::Carbonator(spec) => spec.calculate(
            &inputs.material[0],
            &inputs.material[1],
            &inputs.material[2],
            ctx,
        ),
        SolidsSpec::Calciner(spec) => spec.calculate(&inputs.material[0], ctx),
        SolidsSpec::SolidsSeparator(spec) => spec.calculate(&inputs.material[0]),
        SolidsSpec::Screen(spec) => spec.calculate(&inputs.material[0]),
        SolidsSpec::Crusher(spec) => spec.calculate(&inputs.material[0]),
        SolidsSpec::Granulator(spec) => spec.calculate(&inputs.material[0]),
        SolidsSpec::Crystallizer(spec) => spec.calculate(&inputs.material[0], ctx),
        SolidsSpec::Cyclone(spec) => spec.calculate(&inputs.material[0], ctx),
        SolidsSpec::Hydrocyclone(spec) => spec.calculate(&inputs.material[0], ctx),
        SolidsSpec::RotaryFilter(spec) | SolidsSpec::Centrifuge(spec) => {
            spec.calculate(&inputs.material[0], ctx)
        }
        SolidsSpec::SolidsWasher(spec) => {
            spec.calculate(&inputs.material[0], &inputs.material[1], ctx)
        }
        SolidsSpec::Dryer(spec) => spec.calculate(&inputs.material[0], &inputs.material[1], ctx),
        SolidsSpec::VenturiScrubber(spec) => {
            spec.calculate(&inputs.material[0], &inputs.material[1], ctx)
        }
        SolidsSpec::Baghouse(spec) => spec.calculate(
            &inputs.material[0],
            ctx,
            "Baghouse uses specified grade and pressure loss at the entered operating point.",
        ),
        SolidsSpec::ElectrostaticPrecipitator(spec) => spec.calculate(
            &inputs.material[0],
            ctx,
            "ESP uses specified grade and pressure loss at the entered operating point.",
        ),
    }
}

#[cfg(test)]
mod tests {
    use crate::UnitGroup;

    #[test]
    fn solids_kinds_follow_the_scaffolding_contract() {
        super::super::testing::check_drawn_only_contract(UnitGroup::Solids);
    }
}
