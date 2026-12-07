//! Project file records of the reaction library and reactor
//! specifications (JSON spelling in SI units; `null` means unset).

use flowsheet_core::units::reactors::conversion_sizing::ConversionReactorSizing;
use flowsheet_core::{
    Arrhenius, BatchSizingSpec, BatchThermal, BatchVolumeBasis, ConcentrationBasis, Correlation,
    EquilibriumConstant, EquilibriumOptions, EquilibriumReaction, FugacityBasis, KineticOptions,
    KineticReaction, Kinetics, LhhwTerm, LiquidVolumeBasis, PlugFlowThermal, RateBasis, RateLaw,
    RateTerm, ReactingPhase,
};
use serde::{Deserialize, Serialize};

use crate::records::{
    CoefficientRecord, ReactionRecord, SpecRecord, ThermalRecord, check_identifier,
};
use flowsheet_core::{
    NamedReaction, ReactionDefinition, ReactionId, ReactionKind, ReactionLibrary, ReactionSet,
    ReactionSetId, ResolvedReactions, UnitSpec,
};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BatchSizingRecord {
    cycle_time_s: Option<f64>,
    parallel_vessels: Option<u32>,
    fill_fraction: Option<f64>,
    volume_basis: Option<BatchVolumeRecord>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum BatchVolumeRecord {
    SpecifiedPeak {
        peak_m3_per_mol_charged: Option<f64>,
    },
    SampledLiquidTrajectory {},
}

impl BatchSizingRecord {
    pub(crate) fn numbers(self) -> [Option<f64>; 3] {
        let peak = match self.volume_basis {
            Some(BatchVolumeRecord::SpecifiedPeak {
                peak_m3_per_mol_charged,
            }) => peak_m3_per_mol_charged,
            _ => None,
        };
        [self.cycle_time_s, self.fill_fraction, peak]
    }
}

impl From<BatchSizingSpec> for BatchSizingRecord {
    fn from(sizing: BatchSizingSpec) -> Self {
        Self {
            cycle_time_s: sizing.cycle_time_s,
            parallel_vessels: sizing.parallel_vessels,
            fill_fraction: sizing.fill_fraction,
            volume_basis: sizing.volume_basis.map(|basis| match basis {
                BatchVolumeBasis::SpecifiedPeak {
                    peak_m3_per_mol_charged,
                } => BatchVolumeRecord::SpecifiedPeak {
                    peak_m3_per_mol_charged,
                },
                BatchVolumeBasis::SampledLiquidTrajectory => {
                    BatchVolumeRecord::SampledLiquidTrajectory {}
                }
            }),
        }
    }
}

impl From<BatchSizingRecord> for BatchSizingSpec {
    fn from(sizing: BatchSizingRecord) -> Self {
        Self {
            cycle_time_s: sizing.cycle_time_s,
            parallel_vessels: sizing.parallel_vessels,
            fill_fraction: sizing.fill_fraction,
            volume_basis: sizing.volume_basis.map(|basis| match basis {
                BatchVolumeRecord::SpecifiedPeak {
                    peak_m3_per_mol_charged,
                } => BatchVolumeBasis::SpecifiedPeak {
                    peak_m3_per_mol_charged,
                },
                BatchVolumeRecord::SampledLiquidTrajectory {} => {
                    BatchVolumeBasis::SampledLiquidTrajectory
                }
            }),
        }
    }
}

pub(crate) fn coefficients_to(c: Vec<(String, f64)>) -> Vec<CoefficientRecord> {
    c.into_iter()
        .map(|(component, coefficient)| CoefficientRecord {
            component,
            coefficient,
        })
        .collect()
}

pub(crate) fn coefficients_from(c: Vec<CoefficientRecord>) -> Vec<(String, f64)> {
    c.into_iter()
        .map(|r| (r.component, r.coefficient))
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CorrelationRecord {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
}

impl From<Correlation> for CorrelationRecord {
    fn from(c: Correlation) -> Self {
        Self {
            a: c.a,
            b: c.b,
            c: c.c,
            d: c.d,
        }
    }
}

impl From<CorrelationRecord> for Correlation {
    fn from(c: CorrelationRecord) -> Self {
        Self {
            a: c.a,
            b: c.b,
            c: c.c,
            d: c.d,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum ConstantRecord {
    GibbsEnergy,
    Correlation(CorrelationRecord),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EquilibriumReactionRecord {
    pub coefficients: Vec<CoefficientRecord>,
    pub constant: ConstantRecord,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FugacityRecord {
    Package,
    IdealGas,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EquilibriumOptionsRecord {
    pub fugacity: FugacityRecord,
    pub temperature_approach_k: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ArrheniusRecord {
    pub pre_exponential: Option<f64>,
    pub activation_energy_j_mol: f64,
    pub temperature_exponent: f64,
    pub reference_temperature_k: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OrderRecord {
    pub component: String,
    pub order: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RateTermRecord {
    pub constant: ArrheniusRecord,
    pub orders: Vec<OrderRecord>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LhhwTermRecord {
    pub constant: CorrelationRecord,
    pub orders: Vec<OrderRecord>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum RateLawRecord {
    PowerLaw {
        forward: RateTermRecord,
        reverse: Option<RateTermRecord>,
    },
    Lhhw {
        kinetic: ArrheniusRecord,
        driving_forward: LhhwTermRecord,
        driving_reverse: Option<LhhwTermRecord>,
        adsorption: Vec<LhhwTermRecord>,
        exponent: f64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PhaseRecord {
    Vapor,
    Liquid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum BasisRecord {
    MolarConcentrationMolM3,
    MassConcentrationKgM3,
    MoleFraction,
    MassFraction,
    PartialPressurePa,
    FugacityPa,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RateBasisRecord {
    ReactorVolume,
    CatalystMass,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct KineticReactionRecord {
    pub coefficients: Vec<CoefficientRecord>,
    pub phase: PhaseRecord,
    pub basis: BasisRecord,
    pub rate_basis: RateBasisRecord,
    /// Existing records omit this field and use their explicit orders.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orders_from_stoichiometry: Option<bool>,
    pub rate: RateLawRecord,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct KineticsRecord {
    pub reactions: Vec<KineticReactionRecord>,
    pub catalyst_bulk_density_kg_m3: Option<f64>,
    /// Liquid volume basis (#228). Omitted when it is the EOS default, so
    /// older projects and their fingerprints are unchanged.
    #[serde(default, skip_serializing_if = "LiquidVolumeRecord::is_default")]
    pub liquid_volume: LiquidVolumeRecord,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct KineticOptionsRecord {
    pub catalyst_bulk_density_kg_m3: Option<f64>,
    #[serde(default, skip_serializing_if = "LiquidVolumeRecord::is_default")]
    pub liquid_volume: LiquidVolumeRecord,
}

impl From<KineticOptions> for KineticOptionsRecord {
    fn from(options: KineticOptions) -> Self {
        Self {
            catalyst_bulk_density_kg_m3: options.catalyst_bulk_density_kg_m3,
            liquid_volume: options.liquid_volume.into(),
        }
    }
}

impl From<KineticOptionsRecord> for KineticOptions {
    fn from(options: KineticOptionsRecord) -> Self {
        Self {
            catalyst_bulk_density_kg_m3: options.catalyst_bulk_density_kg_m3,
            liquid_volume: options.liquid_volume.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LiquidVolumeRecord {
    #[default]
    EquationOfState,
    EngineeringDensity,
}

impl LiquidVolumeRecord {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum PlugFlowThermalRecord {
    IsothermalK(Option<f64>),
    Adiabatic,
    Coolant {
        temperature_k: Option<f64>,
        u_w_m2_k: Option<f64>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum BatchThermalRecord {
    IsothermalK(Option<f64>),
    Adiabatic,
}

// ----- conversions -----

impl From<EquilibriumReaction> for EquilibriumReactionRecord {
    fn from(r: EquilibriumReaction) -> Self {
        Self {
            coefficients: coefficients_to(r.coefficients),
            constant: match r.constant {
                EquilibriumConstant::GibbsEnergy => ConstantRecord::GibbsEnergy,
                EquilibriumConstant::Correlation(c) => ConstantRecord::Correlation(c.into()),
            },
        }
    }
}

impl From<EquilibriumReactionRecord> for EquilibriumReaction {
    fn from(r: EquilibriumReactionRecord) -> Self {
        Self {
            coefficients: coefficients_from(r.coefficients),
            constant: match r.constant {
                ConstantRecord::GibbsEnergy => EquilibriumConstant::GibbsEnergy,
                ConstantRecord::Correlation(c) => EquilibriumConstant::Correlation(c.into()),
            },
        }
    }
}

impl From<EquilibriumOptions> for EquilibriumOptionsRecord {
    fn from(o: EquilibriumOptions) -> Self {
        Self {
            fugacity: match o.fugacity {
                FugacityBasis::Package => FugacityRecord::Package,
                FugacityBasis::IdealGas => FugacityRecord::IdealGas,
            },
            temperature_approach_k: o.temperature_approach_k,
        }
    }
}

impl From<EquilibriumOptionsRecord> for EquilibriumOptions {
    fn from(o: EquilibriumOptionsRecord) -> Self {
        Self {
            fugacity: match o.fugacity {
                FugacityRecord::Package => FugacityBasis::Package,
                FugacityRecord::IdealGas => FugacityBasis::IdealGas,
            },
            temperature_approach_k: o.temperature_approach_k,
        }
    }
}

impl From<Arrhenius> for ArrheniusRecord {
    fn from(a: Arrhenius) -> Self {
        Self {
            pre_exponential: a.pre_exponential,
            activation_energy_j_mol: a.activation_energy_j_mol,
            temperature_exponent: a.temperature_exponent,
            reference_temperature_k: a.reference_temperature_k,
        }
    }
}

impl From<ArrheniusRecord> for Arrhenius {
    fn from(a: ArrheniusRecord) -> Self {
        Self {
            pre_exponential: a.pre_exponential,
            activation_energy_j_mol: a.activation_energy_j_mol,
            temperature_exponent: a.temperature_exponent,
            reference_temperature_k: a.reference_temperature_k,
        }
    }
}

fn orders_to(o: Vec<(String, f64)>) -> Vec<OrderRecord> {
    o.into_iter()
        .map(|(component, order)| OrderRecord { component, order })
        .collect()
}

fn orders_from(o: Vec<OrderRecord>) -> Vec<(String, f64)> {
    o.into_iter().map(|r| (r.component, r.order)).collect()
}

fn term_to(t: RateTerm) -> RateTermRecord {
    RateTermRecord {
        constant: t.constant.into(),
        orders: orders_to(t.orders),
    }
}

fn term_from(t: RateTermRecord) -> RateTerm {
    RateTerm {
        constant: t.constant.into(),
        orders: orders_from(t.orders),
    }
}

fn lhhw_to(t: LhhwTerm) -> LhhwTermRecord {
    LhhwTermRecord {
        constant: t.constant.into(),
        orders: orders_to(t.orders),
    }
}

fn lhhw_from(t: LhhwTermRecord) -> LhhwTerm {
    LhhwTerm {
        constant: t.constant.into(),
        orders: orders_from(t.orders),
    }
}

impl From<Kinetics> for KineticsRecord {
    fn from(k: Kinetics) -> Self {
        Self {
            catalyst_bulk_density_kg_m3: k.catalyst_bulk_density_kg_m3,
            liquid_volume: k.liquid_volume.into(),
            reactions: k.reactions.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<KineticsRecord> for Kinetics {
    fn from(k: KineticsRecord) -> Self {
        Self {
            catalyst_bulk_density_kg_m3: k.catalyst_bulk_density_kg_m3,
            liquid_volume: k.liquid_volume.into(),
            reactions: k.reactions.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<PlugFlowThermal> for PlugFlowThermalRecord {
    fn from(t: PlugFlowThermal) -> Self {
        match t {
            PlugFlowThermal::Isothermal(t) => Self::IsothermalK(t),
            PlugFlowThermal::Adiabatic => Self::Adiabatic,
            PlugFlowThermal::Coolant {
                temperature_k,
                u_w_m2_k,
            } => Self::Coolant {
                temperature_k,
                u_w_m2_k,
            },
        }
    }
}

impl From<PlugFlowThermalRecord> for PlugFlowThermal {
    fn from(t: PlugFlowThermalRecord) -> Self {
        match t {
            PlugFlowThermalRecord::IsothermalK(t) => Self::Isothermal(t),
            PlugFlowThermalRecord::Adiabatic => Self::Adiabatic,
            PlugFlowThermalRecord::Coolant {
                temperature_k,
                u_w_m2_k,
            } => Self::Coolant {
                temperature_k,
                u_w_m2_k,
            },
        }
    }
}

impl From<BatchThermal> for BatchThermalRecord {
    fn from(t: BatchThermal) -> Self {
        match t {
            BatchThermal::Isothermal(t) => Self::IsothermalK(t),
            BatchThermal::Adiabatic => Self::Adiabatic,
        }
    }
}

impl From<BatchThermalRecord> for BatchThermal {
    fn from(t: BatchThermalRecord) -> Self {
        match t {
            BatchThermalRecord::IsothermalK(t) => Self::Isothermal(t),
            BatchThermalRecord::Adiabatic => Self::Adiabatic,
        }
    }
}

// ----- numbers for the finite-value check -----

fn kinetic_numbers(r: &KineticReactionRecord) -> Vec<Option<f64>> {
    let mut v = Vec::new();
    let arrhenius = |v: &mut Vec<Option<f64>>, a: &ArrheniusRecord| {
        v.extend([
            a.pre_exponential,
            Some(a.activation_energy_j_mol),
            Some(a.temperature_exponent),
            a.reference_temperature_k,
        ])
    };
    let orders =
        |v: &mut Vec<Option<f64>>, o: &[OrderRecord]| v.extend(o.iter().map(|o| Some(o.order)));
    let lhhw = |v: &mut Vec<Option<f64>>, t: &LhhwTermRecord| {
        v.extend([t.constant.a, t.constant.b, t.constant.c, t.constant.d].map(Some));
        orders(v, &t.orders);
    };
    {
        v.extend(r.coefficients.iter().map(|c| Some(c.coefficient)));
        match &r.rate {
            RateLawRecord::PowerLaw { forward, reverse } => {
                for t in std::iter::once(forward).chain(reverse) {
                    arrhenius(&mut v, &t.constant);
                    orders(&mut v, &t.orders);
                }
            }
            RateLawRecord::Lhhw {
                kinetic,
                driving_forward,
                driving_reverse,
                adsorption,
                exponent,
            } => {
                arrhenius(&mut v, kinetic);
                for t in std::iter::once(driving_forward)
                    .chain(driving_reverse)
                    .chain(adsorption)
                {
                    lhhw(&mut v, t);
                }
                v.push(Some(*exponent));
            }
        }
    }
    v
}

/// Format 4 reactor records, also used to preserve numerical fingerprints on migration.
#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum LegacyReactorSpec {
    ConversionReactor {
        reactions: Vec<ReactionRecord>,
        thermal: ThermalRecord,
        pressure_drop_pa: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sizing: Option<ConversionReactorSizing>,
    },
    EquilibriumReactor {
        reactions: Vec<EquilibriumReactionRecord>,
        equilibrium: EquilibriumOptionsRecord,
        thermal: ThermalRecord,
        pressure_drop_pa: f64,
    },
    Cstr {
        kinetics: KineticsRecord,
        volume_m3: Option<f64>,
        thermal: ThermalRecord,
        pressure_drop_pa: f64,
    },
    PlugFlow {
        kinetics: KineticsRecord,
        length_m: Option<f64>,
        diameter_m: Option<f64>,
        thermal: PlugFlowThermalRecord,
        pressure_drop_pa: f64,
    },
    Batch {
        kinetics: KineticsRecord,
        reaction_time_s: Option<f64>,
        thermal: BatchThermalRecord,
    },
}

impl From<KineticReaction> for KineticReactionRecord {
    fn from(r: KineticReaction) -> Self {
        Self {
            orders_from_stoichiometry: r.orders_from_stoichiometry.then_some(true),
            coefficients: coefficients_to(r.coefficients),
            phase: match r.phase {
                ReactingPhase::Vapor => PhaseRecord::Vapor,
                ReactingPhase::Liquid => PhaseRecord::Liquid,
            },
            basis: match r.basis {
                ConcentrationBasis::MolarConcentration => BasisRecord::MolarConcentrationMolM3,
                ConcentrationBasis::MassConcentration => BasisRecord::MassConcentrationKgM3,
                ConcentrationBasis::MoleFraction => BasisRecord::MoleFraction,
                ConcentrationBasis::MassFraction => BasisRecord::MassFraction,
                ConcentrationBasis::PartialPressure => BasisRecord::PartialPressurePa,
                ConcentrationBasis::Fugacity => BasisRecord::FugacityPa,
            },
            rate_basis: match r.rate_basis {
                RateBasis::ReactorVolume => RateBasisRecord::ReactorVolume,
                RateBasis::CatalystMass => RateBasisRecord::CatalystMass,
            },
            rate: match r.rate {
                RateLaw::PowerLaw { forward, reverse } => RateLawRecord::PowerLaw {
                    forward: term_to(forward),
                    reverse: reverse.map(term_to),
                },
                RateLaw::Lhhw {
                    kinetic,
                    driving_forward,
                    driving_reverse,
                    adsorption,
                    exponent,
                } => RateLawRecord::Lhhw {
                    kinetic: kinetic.into(),
                    driving_forward: lhhw_to(driving_forward),
                    driving_reverse: driving_reverse.map(lhhw_to),
                    adsorption: adsorption.into_iter().map(lhhw_to).collect(),
                    exponent,
                },
            },
        }
    }
}

impl From<KineticReactionRecord> for KineticReaction {
    fn from(r: KineticReactionRecord) -> Self {
        Self {
            orders_from_stoichiometry: r.orders_from_stoichiometry.unwrap_or_default(),
            coefficients: coefficients_from(r.coefficients),
            phase: match r.phase {
                PhaseRecord::Vapor => ReactingPhase::Vapor,
                PhaseRecord::Liquid => ReactingPhase::Liquid,
            },
            basis: match r.basis {
                BasisRecord::MolarConcentrationMolM3 => ConcentrationBasis::MolarConcentration,
                BasisRecord::MassConcentrationKgM3 => ConcentrationBasis::MassConcentration,
                BasisRecord::MoleFraction => ConcentrationBasis::MoleFraction,
                BasisRecord::MassFraction => ConcentrationBasis::MassFraction,
                BasisRecord::PartialPressurePa => ConcentrationBasis::PartialPressure,
                BasisRecord::FugacityPa => ConcentrationBasis::Fugacity,
            },
            rate_basis: match r.rate_basis {
                RateBasisRecord::ReactorVolume => RateBasis::ReactorVolume,
                RateBasisRecord::CatalystMass => RateBasis::CatalystMass,
            },
            rate: match r.rate {
                RateLawRecord::PowerLaw { forward, reverse } => RateLaw::PowerLaw {
                    forward: term_from(forward),
                    reverse: reverse.map(term_from),
                },
                RateLawRecord::Lhhw {
                    kinetic,
                    driving_forward,
                    driving_reverse,
                    adsorption,
                    exponent,
                } => RateLaw::Lhhw {
                    kinetic: kinetic.into(),
                    driving_forward: lhhw_from(driving_forward),
                    driving_reverse: driving_reverse.map(lhhw_from),
                    adsorption: adsorption.into_iter().map(lhhw_from).collect(),
                    exponent,
                },
            },
        }
    }
}

impl From<LiquidVolumeBasis> for LiquidVolumeRecord {
    fn from(basis: LiquidVolumeBasis) -> Self {
        match basis {
            LiquidVolumeBasis::EquationOfState => Self::EquationOfState,
            LiquidVolumeBasis::EngineeringDensity => Self::EngineeringDensity,
        }
    }
}

impl From<LiquidVolumeRecord> for LiquidVolumeBasis {
    fn from(basis: LiquidVolumeRecord) -> Self {
        match basis {
            LiquidVolumeRecord::EquationOfState => Self::EquationOfState,
            LiquidVolumeRecord::EngineeringDensity => Self::EngineeringDensity,
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReactionLibraryRecord {
    reactions: BTreeMap<u64, NamedReactionRecord>,
    sets: BTreeMap<u64, ReactionSetRecord>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct NamedReactionRecord {
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<String>,
    definition: ReactionDefinitionRecord,
}

#[derive(Serialize, Deserialize)]
#[serde(
    tag = "type",
    content = "reaction",
    rename_all = "snake_case",
    deny_unknown_fields
)]
enum ReactionDefinitionRecord {
    Conversion(Vec<CoefficientRecord>),
    Equilibrium(EquilibriumReactionRecord),
    Kinetic(KineticReactionRecord),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReactionSetRecord {
    name: String,
    kind: ReactionKindRecord,
    reactions: Vec<u64>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ReactionKindRecord {
    Conversion,
    Equilibrium,
    Kinetic,
}

impl From<&ReactionLibrary> for ReactionLibraryRecord {
    fn from(library: &ReactionLibrary) -> Self {
        let reactions = library
            .reactions()
            .iter()
            .map(|(id, r)| {
                let definition = match r.definition.clone() {
                    ReactionDefinition::Conversion(c) => {
                        ReactionDefinitionRecord::Conversion(coefficients_to(c))
                    }
                    ReactionDefinition::Equilibrium(r) => {
                        ReactionDefinitionRecord::Equilibrium(r.into())
                    }
                    ReactionDefinition::Kinetic(r) => ReactionDefinitionRecord::Kinetic(r.into()),
                };
                (
                    id.0,
                    NamedReactionRecord {
                        name: r.name.clone(),
                        source: r.source.clone(),
                        definition,
                    },
                )
            })
            .collect();
        let sets = library
            .sets()
            .iter()
            .map(|(id, set)| {
                (
                    id.0,
                    ReactionSetRecord {
                        name: set.name.clone(),
                        kind: match set.kind {
                            ReactionKind::Conversion => ReactionKindRecord::Conversion,
                            ReactionKind::Equilibrium => ReactionKindRecord::Equilibrium,
                            ReactionKind::Kinetic => ReactionKindRecord::Kinetic,
                        },
                        reactions: set.reactions.iter().map(|id| id.0).collect(),
                    },
                )
            })
            .collect();
        Self { reactions, sets }
    }
}

impl From<ReactionLibraryRecord> for ReactionLibrary {
    fn from(library: ReactionLibraryRecord) -> Self {
        Self::restore(
            library
                .reactions
                .into_iter()
                .map(|(id, r)| {
                    (
                        ReactionId(id),
                        NamedReaction {
                            name: r.name,
                            source: r.source,
                            definition: match r.definition {
                                ReactionDefinitionRecord::Conversion(c) => {
                                    ReactionDefinition::Conversion(coefficients_from(c))
                                }
                                ReactionDefinitionRecord::Equilibrium(r) => {
                                    ReactionDefinition::Equilibrium(r.into())
                                }
                                ReactionDefinitionRecord::Kinetic(r) => {
                                    ReactionDefinition::Kinetic(r.into())
                                }
                            },
                        },
                    )
                })
                .collect(),
            library
                .sets
                .into_iter()
                .map(|(id, set)| {
                    (
                        ReactionSetId(id),
                        ReactionSet {
                            name: set.name,
                            kind: match set.kind {
                                ReactionKindRecord::Conversion => ReactionKind::Conversion,
                                ReactionKindRecord::Equilibrium => ReactionKind::Equilibrium,
                                ReactionKindRecord::Kinetic => ReactionKind::Kinetic,
                            },
                            reactions: set.reactions.into_iter().map(ReactionId).collect(),
                        },
                    )
                })
                .collect(),
        )
    }
}

impl ReactionLibraryRecord {
    pub(crate) fn is_empty(&self) -> bool {
        self.reactions.is_empty() && self.sets.is_empty()
    }

    pub(crate) fn check_identifiers(&self) -> Result<(), String> {
        for &id in self.reactions.keys() {
            check_identifier(id, "reaction ID")?;
        }
        for (&id, set) in &self.sets {
            check_identifier(id, "reaction set ID")?;
            for &reaction in &set.reactions {
                check_identifier(reaction, "set member reaction ID")
                    .map_err(|e| format!("reaction set {}: {e}", set.name))?;
            }
        }
        Ok(())
    }

    pub(crate) fn first_non_finite(&self) -> Option<&str> {
        self.reactions.values().find_map(|r| {
            let invalid = match &r.definition {
                ReactionDefinitionRecord::Conversion(c) => invalid_coefficients(c),
                ReactionDefinitionRecord::Equilibrium(r) => {
                    invalid_coefficients(&r.coefficients)
                        || match r.constant {
                            ConstantRecord::GibbsEnergy => false,
                            ConstantRecord::Correlation(c) => {
                                [c.a, c.b, c.c, c.d].iter().any(|v| !v.is_finite())
                            }
                        }
                }
                ReactionDefinitionRecord::Kinetic(r) => kinetic_numbers(r)
                    .into_iter()
                    .flatten()
                    .any(|v| !v.is_finite()),
            };
            invalid.then_some(r.name.as_str())
        })
    }
}

pub(crate) fn check_reactor_identifiers(spec: &UnitSpec) -> Result<(), String> {
    if let Some((_, Some(set))) = spec.reaction_set() {
        check_identifier(set.0, "reaction set reference")?;
    }
    if let UnitSpec::ConversionReactor { extents, .. } = spec {
        for reaction in extents.keys() {
            check_identifier(reaction.0, "extent reaction ID")?;
        }
    }
    Ok(())
}

fn invalid_coefficients(coefficients: &[CoefficientRecord]) -> bool {
    coefficients.iter().any(|c| !c.coefficient.is_finite())
}

impl LegacyReactorSpec {
    pub(crate) fn from_resolved(spec: SpecRecord, resolved: ResolvedReactions) -> Option<Self> {
        Some(match (spec, resolved) {
            (
                SpecRecord::ConversionReactor {
                    thermal,
                    pressure_drop_pa,
                    sizing,
                    ..
                },
                ResolvedReactions::Conversion(reactions),
            ) => Self::ConversionReactor {
                reactions: reactions
                    .into_iter()
                    .map(|r| ReactionRecord {
                        coefficients: coefficients_to(r.coefficients),
                        extent: r.extent.into(),
                    })
                    .collect(),
                thermal,
                pressure_drop_pa,
                sizing,
            },
            (
                SpecRecord::EquilibriumReactor {
                    equilibrium,
                    thermal,
                    pressure_drop_pa,
                    ..
                },
                ResolvedReactions::Equilibrium(reactions),
            ) => Self::EquilibriumReactor {
                reactions: reactions.into_iter().map(Into::into).collect(),
                equilibrium,
                thermal,
                pressure_drop_pa,
            },
            (
                SpecRecord::Cstr {
                    volume_m3,
                    thermal,
                    pressure_drop_pa,
                    ..
                },
                ResolvedReactions::Kinetic(kinetics),
            ) => Self::Cstr {
                kinetics: kinetics.into(),
                volume_m3,
                thermal,
                pressure_drop_pa,
            },
            (
                SpecRecord::PlugFlow {
                    length_m,
                    diameter_m,
                    thermal,
                    pressure_drop_pa,
                    ..
                },
                ResolvedReactions::Kinetic(kinetics),
            ) => Self::PlugFlow {
                kinetics: kinetics.into(),
                length_m,
                diameter_m,
                thermal,
                pressure_drop_pa,
            },
            (
                SpecRecord::Batch {
                    reaction_time_s,
                    thermal,
                    ..
                },
                ResolvedReactions::Kinetic(kinetics),
            ) => Self::Batch {
                kinetics: kinetics.into(),
                reaction_time_s,
                thermal,
            },
            _ => return None,
        })
    }

    pub(crate) fn migrate(self, tag: &str, library: &mut ReactionLibrary) -> SpecRecord {
        let kind = match self {
            Self::ConversionReactor { .. } => ReactionKind::Conversion,
            Self::EquilibriumReactor { .. } => ReactionKind::Equilibrium,
            _ => ReactionKind::Kinetic,
        };
        let set = library
            .add_set(tag.to_owned(), kind)
            .expect("migration starts with empty library");
        let reaction_set = Some(set.0);
        let mut count = 0;
        let mut add = |definition| {
            count += 1;
            let name = format!("{tag} reaction {count}");
            let id = library
                .add_reaction(NamedReaction {
                    name,
                    source: None,
                    definition,
                })
                .expect("file size bounds reaction count");
            library.include(set, id);
            id.0
        };
        let mut kinetics_to_options = |k: KineticsRecord| {
            for r in k.reactions {
                add(ReactionDefinition::Kinetic(r.into()));
            }
            KineticOptionsRecord {
                catalyst_bulk_density_kg_m3: k.catalyst_bulk_density_kg_m3,
                liquid_volume: k.liquid_volume,
            }
        };
        match self {
            Self::ConversionReactor {
                reactions,
                thermal,
                pressure_drop_pa,
                sizing,
            } => SpecRecord::ConversionReactor {
                reaction_set,
                extents: reactions
                    .into_iter()
                    .map(|r| {
                        (
                            add(ReactionDefinition::Conversion(coefficients_from(
                                r.coefficients,
                            )))
                            .to_string(),
                            r.extent,
                        )
                    })
                    .collect(),
                thermal,
                pressure_drop_pa,
                sizing,
            },
            Self::EquilibriumReactor {
                reactions,
                equilibrium,
                thermal,
                pressure_drop_pa,
            } => {
                for r in reactions {
                    add(ReactionDefinition::Equilibrium(r.into()));
                }
                SpecRecord::EquilibriumReactor {
                    reaction_set,
                    equilibrium,
                    thermal,
                    pressure_drop_pa,
                }
            }
            Self::Cstr {
                kinetics,
                volume_m3,
                thermal,
                pressure_drop_pa,
            } => SpecRecord::Cstr {
                reaction_set,
                kinetics: kinetics_to_options(kinetics),
                volume_m3,
                thermal,
                pressure_drop_pa,
            },
            Self::PlugFlow {
                kinetics,
                length_m,
                diameter_m,
                thermal,
                pressure_drop_pa,
            } => SpecRecord::PlugFlow {
                reaction_set,
                kinetics: kinetics_to_options(kinetics),
                length_m,
                diameter_m,
                thermal,
                pressure_drop_pa,
            },
            Self::Batch {
                kinetics,
                reaction_time_s,
                thermal,
            } => SpecRecord::Batch {
                reaction_set,
                kinetics: kinetics_to_options(kinetics),
                reaction_time_s,
                thermal,
                sizing: None,
            },
        }
    }
}
