//! Presentation metadata for the package choices exposed to engineering applications.

use thermo_data::aqueous::reactive_co2_water::{PRESSURE_PA, TEMPERATURE_RANGE_K};
use thermo_models::{
    ACTIVITY_PRESSURE_RANGE_PA, CubicModel, HENRY_PRESSURE_RANGE_PA, HENRY_TEMPERATURE_RANGE_K,
};
use thermo_types::CaloricReference;

use crate::reactive_analysis::ReactiveModel;

use crate::{
    AminePackage, CUBIC_PRESSURE_RANGE_PA, CUBIC_TEMPERATURE_RANGE_K, EosCgKnockoutPackage,
    EosCgPackage, GergPackage, KclBrinePackage, LiquidSpeciationDescriptor, NrtlPackage,
    PackageBuildError, PackageChoice, ReactiveMeaPackage, RefrigerantPackage, available_components,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageFamily {
    Cubic,
    ReferenceEos,
    ActivityCoefficient,
    Aqueous,
    Electrolyte,
    Utility,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageMaturity {
    Qualified,
    Experimental,
}

impl PackageMaturity {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Qualified => "Qualified",
            Self::Experimental => "Experimental",
        }
    }
}

/// Operations available somewhere within the declared scope. Individual states
/// and components can have stricter limits, especially for transport.
#[derive(Debug, Clone, Copy)]
pub struct PackageCapabilities {
    pub tp: bool,
    pub ph: bool,
    pub ps: bool,
    /// Bubble and dew temperature calculations for column initialization.
    pub saturation: bool,
    pub vlle: bool,
    pub transport: bool,
    pub speciation: bool,
    pub flowsheet_solve: bool,
    /// TP, PH and PS only return states on the homogeneous gas branch.
    pub gas_branch_only: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct PackageEnvelope {
    pub temperature_k: [f64; 2],
    /// Absolute pressure when one common continuous interval applies.
    pub pressure_pa: Option<[f64; 2]>,
}

#[derive(Debug, Clone, Copy)]
pub enum RosterRule {
    /// Uses the shared cubic component catalog and supports stored pseudo-components.
    CubicCatalog,
    /// Any nonempty subset of the listed components.
    Subset(&'static [&'static str]),
    /// Exactly one pure fluid from the list.
    Single(&'static [&'static str]),
    /// Exactly these components, in any order.
    Exact(&'static [&'static str]),
    /// Includes the required components, with any others from the data catalog.
    Requires {
        required: &'static [&'static str],
        supported: fn() -> Result<Vec<String>, PackageBuildError>,
    },
}

impl RosterRule {
    /// Checks the required components. Check membership in the available
    /// component catalog separately when validating an arbitrary roster.
    pub fn meets_requirements(self, components: &[String]) -> bool {
        let required = match self {
            Self::Single(ids) => return matches!(components, [id] if ids.contains(&id.as_str())),
            Self::Exact(required) if required.len() == components.len() => required,
            Self::Exact(_) => return false,
            Self::Requires { required, .. } => required,
            Self::Subset(_) | Self::CubicCatalog => return true,
        };
        required.iter().all(|id| components.iter().any(|c| c == id))
    }

    pub(crate) fn available_components(self) -> Result<Vec<String>, PackageBuildError> {
        match self {
            Self::CubicCatalog => available_components(),
            Self::Single(ids) | Self::Subset(ids) | Self::Exact(ids) => {
                Ok(ids.iter().map(|id| (*id).into()).collect())
            }
            Self::Requires { supported, .. } => supported(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComponentRole {
    Solvent,
    Amine,
    Solute,
    Salt,
    CarrierGas,
}

impl ComponentRole {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Solvent => "Solvent",
            Self::Amine => "Amine",
            Self::Solute => "Solute",
            Self::Salt => "Salt",
            Self::CarrierGas => "Carrier gas",
        }
    }
}

/// Roles for the considered apparent components, independent of any true species.
#[derive(Debug, Clone, Copy)]
pub struct ComponentRoles {
    pub entries: &'static [(&'static str, ComponentRole)],
    /// The role of any other supported component in this package.
    pub default: Option<ComponentRole>,
}

impl ComponentRoles {
    /// The role of a component in the package roster.
    pub fn role(self, id: &str) -> Option<ComponentRole> {
        self.entries
            .iter()
            .find_map(|&(component, role)| (component == id).then_some(role))
            .or(self.default)
    }
}

/// How the project can inspect interaction data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InteractionData {
    CubicMatrix,
    Embedded,
    EmbeddedNrtlPairs,
    None,
}

#[derive(Debug, Clone, Copy)]
pub struct PackageDescriptor {
    pub display_name: &'static str,
    pub short_code: &'static str,
    pub family: PackageFamily,
    pub maturity: PackageMaturity,
    pub capabilities: PackageCapabilities,
    pub envelope: PackageEnvelope,
    pub roster_rule: RosterRule,
    pub roster_message: &'static str,
    pub limitations: &'static str,
    pub embedded_data: &'static str,
    pub interactions: InteractionData,
    pub reference_details: Option<fn() -> CaloricReference>,
    pub component_roles: Option<ComponentRoles>,
    pub liquid_speciation: Option<fn() -> &'static LiquidSpeciationDescriptor>,
    pub solvent_envelope: Option<SolventEnvelope>,
    /// Short status and instructions for packages that run standalone analyses.
    pub analysis_only: Option<AnalysisOnly>,
    pub(crate) legacy_label: Option<&'static str>,
}

#[derive(Debug, Clone, Copy)]
pub struct AnalysisOnly {
    pub status: &'static str,
    pub operating_basis: &'static str,
    pub input_help: &'static str,
}

impl PackageDescriptor {
    /// Secondary label for views that already show the display name.
    pub fn secondary_code(&self) -> Option<&'static str> {
        (self.short_code != self.display_name).then_some(self.short_code)
    }

    /// Analysis-only models have their own capabilities and do not inherit
    /// the selected flowsheet package's capabilities or reference state.
    pub fn reactive_analysis(components: &[String]) -> Option<&'static ReactiveAnalysisDescriptor> {
        REACTIVE_ANALYSES
            .iter()
            .find(|analysis| analysis.roster.meets_requirements(components))
    }
}

#[derive(Debug, Clone, Copy)]
pub struct SolventEnvelope {
    /// None means positive amine with at least as many moles of water.
    pub unloaded_amine_wt_percent: Option<[f64; 2]>,
    pub loading: [f64; 2],
}

#[derive(Debug, Clone, Copy)]
pub struct ReactiveAnalysisDescriptor {
    pub model: ReactiveModel,
    pub display_name: &'static str,
    pub envelope: PackageEnvelope,
    pub roster: RosterRule,
    pub component_roles: ComponentRoles,
    pub solvent_envelope: Option<SolventEnvelope>,
    pub ph_requires_bracket: bool,
    pub caloric_reference: &'static str,
    pub activity_basis: &'static str,
}

const MEA_ROLES: ComponentRoles = ComponentRoles {
    entries: &[
        ("water", ComponentRole::Solvent),
        ("monoethanolamine", ComponentRole::Amine),
        ("carbon-dioxide", ComponentRole::Solute),
    ],
    default: None,
};

const REACTIVE_ANALYSES: &[ReactiveAnalysisDescriptor] = &[
    ReactiveAnalysisDescriptor {
        model: ReactiveModel::Co2Water,
        display_name: "Salt-free CO₂–water",
        envelope: PackageEnvelope {
            temperature_k: TEMPERATURE_RANGE_K,
            pressure_pa: Some([PRESSURE_PA; 2]),
        },
        roster: RosterRule::Exact(&["water", "carbon-dioxide"]),
        component_roles: ComponentRoles {
            entries: &[
                ("water", ComponentRole::Solvent),
                ("carbon-dioxide", ComponentRole::Solute),
            ],
            default: None,
        },
        solvent_envelope: None,
        ph_requires_bracket: false,
        caloric_reference: "Ideal gases at zero enthalpy at 298.15 K, with a zero H⁺ ionic gauge.",
        activity_basis: "Molal solutes at infinite dilution and pure-liquid water.",
    },
    ReactiveAnalysisDescriptor {
        model: ReactiveModel::Mea,
        display_name: "Reduced MEA capture screen",
        envelope: PackageEnvelope {
            temperature_k: [303.15, 403.15],
            pressure_pa: Some([7_000.0, 210_000.0]),
        },
        roster: RosterRule::Exact(&AminePackage::COMPONENTS),
        component_roles: MEA_ROLES,
        solvent_envelope: Some(SolventEnvelope {
            unloaded_amine_wt_percent: None,
            loading: [0.0, 1.0],
        }),
        ph_requires_bracket: true,
        caloric_reference: "Ideal-gas sensible datum at 298.15 K.",
        activity_basis: "Pure-liquid water and MEA. Infinite dilution in pure water on a true mole-fraction basis for CO₂ and ions.",
    },
];

const FLASH: PackageCapabilities = PackageCapabilities {
    tp: true,
    ph: true,
    ps: true,
    saturation: true,
    vlle: false,
    transport: true,
    speciation: false,
    flowsheet_solve: true,
    gas_branch_only: false,
};

const fn cubic(code: &'static str) -> PackageDescriptor {
    PackageDescriptor {
        display_name: code,
        short_code: code,
        family: PackageFamily::Cubic,
        maturity: PackageMaturity::Qualified,
        capabilities: PackageCapabilities {
            vlle: true,
            ..FLASH
        },
        envelope: PackageEnvelope {
            temperature_k: CUBIC_TEMPERATURE_RANGE_K,
            pressure_pa: Some(CUBIC_PRESSURE_RANGE_PA),
        },
        roster_rule: RosterRule::CubicCatalog,
        roster_message: "Uses the shared cubic component catalog and stored petroleum pseudo-components.",
        limitations: "The temperature and pressure limits are for homogeneous EOS states. Phase equilibrium, caloric and transport limits depend on the mixture and available data.",
        embedded_data: "Embedded pure-component constants and ideal-gas caloric data",
        interactions: InteractionData::CubicMatrix,
        reference_details: Some(CubicModel::caloric_reference),
        component_roles: None,
        liquid_speciation: None,
        solvent_envelope: None,
        analysis_only: None,
        legacy_label: None,
    }
}

impl PackageChoice {
    /// Add one entry here for each new choice, using its model/data limits.
    /// Desktop views consume this metadata directly, independently of serde names.
    pub const fn descriptor(self) -> &'static PackageDescriptor {
        use ComponentRole::{Salt, Solute, Solvent};
        use PackageFamily::*;
        use PackageMaturity::{Experimental, Qualified};
        const PR: PackageDescriptor = cubic("PR");
        const PR_BM: PackageDescriptor = cubic("PR-BM");
        const SRK: PackageDescriptor = cubic("SRK");
        match self {
            Self::PengRobinson => &PR,
            Self::PengRobinsonBostonMathias => &PR_BM,
            Self::SoaveRedlichKwong => &SRK,
            Self::Gerg2008 => &PackageDescriptor {
                display_name: "GERG-2008",
                short_code: "GERG-2008",
                family: ReferenceEos,
                maturity: Qualified,
                capabilities: FLASH,
                envelope: PackageEnvelope {
                    temperature_k: GergPackage::TEMPERATURE_RANGE_K,
                    pressure_pa: Some(thermo_solvers::GERG_EQUILIBRIUM_PRESSURE_RANGE_PA),
                },
                roster_rule: RosterRule::Subset(&GergPackage::COMPONENTS),
                roster_message: "GERG-2008 has qualified flowsheet data for dry gases only.",
                limitations: "Dry-gas equilibrium. Check the phase and validity of each result.",
                embedded_data: "Embedded NIST AGA8 GERG2008 2.01 data",
                interactions: InteractionData::Embedded,
                reference_details: None,
                component_roles: None,
                liquid_speciation: None,
                solvent_envelope: None,
                analysis_only: None,
                legacy_label: None,
            },
            Self::Refrigerant => &PackageDescriptor {
                display_name: "Pure refrigerant (R744 or R717)",
                short_code: RefrigerantPackage::LABEL,
                family: ReferenceEos,
                maturity: Experimental,
                capabilities: PackageCapabilities {
                    transport: false,
                    ..FLASH
                },
                envelope: PackageEnvelope {
                    temperature_k: RefrigerantPackage::TEMPERATURE_RANGE_K,
                    // Disjoint pressure bands depend on the selected fluid.
                    pressure_pa: None,
                },
                roster_rule: RosterRule::Single(&RefrigerantPackage::COMPONENTS),
                roster_message: RefrigerantPackage::ROSTER_REQUIREMENT,
                limitations: RefrigerantPackage::SCOPE,
                embedded_data: "Span–Wagner CO₂ or Gao et al. NH₃ pure-fluid data",
                interactions: InteractionData::None,
                reference_details: None,
                component_roles: None,
                liquid_speciation: None,
                solvent_envelope: None,
                analysis_only: None,
                legacy_label: None,
            },
            Self::EosCg2021 => &PackageDescriptor {
                display_name: "Gas mixtures",
                short_code: "EOS-CG-2021",
                family: ReferenceEos,
                maturity: Experimental,
                capabilities: PackageCapabilities {
                    gas_branch_only: true,
                    saturation: false,
                    ..FLASH
                },
                envelope: PackageEnvelope {
                    temperature_k: EosCgPackage::TEMPERATURE_RANGE_K,
                    pressure_pa: Some(EosCgPackage::PRESSURE_RANGE_PA),
                },
                roster_rule: RosterRule::Subset(&EosCgPackage::COMPONENTS),
                roster_message: "EOS-CG-2021 has no qualified flowsheet data for this component.",
                limitations: "Gas branch only. Independent references cover CO₂/normal H₂. Some mixtures can lack a gas root or return a metastable state. Phase equilibrium is unavailable. Transport is limited to components with gas transport data.",
                embedded_data: "Embedded EOS-CG-2021 pure-fluid and binary coefficients (Neumann et al., 2023)",
                interactions: InteractionData::Embedded,
                reference_details: None,
                component_roles: None,
                liquid_speciation: None,
                solvent_envelope: None,
                analysis_only: None,
                legacy_label: None,
            },
            Self::EosCg2021Water => &PackageDescriptor {
                display_name: "CO₂ water knockout",
                short_code: EosCgKnockoutPackage::LABEL,
                family: ReferenceEos,
                maturity: Experimental,
                capabilities: PackageCapabilities {
                    saturation: false,
                    ps: false,
                    transport: false,
                    ..FLASH
                },
                envelope: PackageEnvelope {
                    temperature_k: EosCgKnockoutPackage::TEMPERATURE_RANGE_K,
                    pressure_pa: Some(EosCgKnockoutPackage::PRESSURE_RANGE_PA),
                },
                roster_rule: RosterRule::Exact(&EosCgKnockoutPackage::COMPONENTS),
                roster_message: EosCgKnockoutPackage::ROSTER_REQUIREMENT,
                limitations: "Molecular CO₂ and fresh water only. Flash is limited to intercooler conditions. Carbonate chemistry, brine and dense CO₂ are outside the scope.",
                embedded_data: EosCgKnockoutPackage::DATA,
                interactions: InteractionData::Embedded,
                reference_details: Some(EosCgKnockoutPackage::caloric_reference),
                component_roles: Some(ComponentRoles {
                    entries: &[("water", Solvent), ("carbon-dioxide", Solute)],
                    default: None,
                }),
                liquid_speciation: None,
                solvent_envelope: None,
                analysis_only: None,
                legacy_label: None,
            },
            Self::NrtlIdealGas => &PackageDescriptor {
                display_name: "Methanol–water (NRTL)",
                short_code: "NRTL-IG",
                family: ActivityCoefficient,
                maturity: Qualified,
                capabilities: PackageCapabilities {
                    vlle: true,
                    ..FLASH
                },
                envelope: PackageEnvelope {
                    temperature_k: NrtlPackage::TEMPERATURE_RANGE_K,
                    pressure_pa: Some(ACTIVITY_PRESSURE_RANGE_PA),
                },
                roster_rule: RosterRule::Subset(&NrtlPackage::COMPONENTS),
                roster_message: "NRTL-IG has mixture data for methanol and water.",
                limitations: "NRTL liquid with ideal-gas vapor and no Poynting correction. Pair-specific regression limits also apply.",
                embedded_data: "Embedded liquid/NRTL source extracts",
                interactions: InteractionData::EmbeddedNrtlPairs,
                reference_details: None,
                component_roles: None,
                liquid_speciation: None,
                solvent_envelope: None,
                analysis_only: None,
                legacy_label: None,
            },
            Self::AqueousHenryIdealGas => &PackageDescriptor {
                display_name: "Dilute gases in water (Henry)",
                short_code: "Aqueous-Henry-IG",
                family: Aqueous,
                maturity: Experimental,
                capabilities: FLASH,
                envelope: PackageEnvelope {
                    temperature_k: HENRY_TEMPERATURE_RANGE_K,
                    pressure_pa: Some(HENRY_PRESSURE_RANGE_PA),
                },
                roster_rule: RosterRule::Requires {
                    required: &["water"],
                    supported: henry_components,
                },
                roster_message: "Henry requires water and has molecular solubility data for selected gases.",
                limitations: "Ideal-gas vapor and molecular solubility in liquid with at least 99 mol% water. Reaction and dissociation are excluded.",
                embedded_data: "Sander v5.0.0, freshwater molecular Henry constants",
                interactions: InteractionData::Embedded,
                reference_details: None,
                component_roles: Some(ComponentRoles {
                    entries: &[("water", Solvent)],
                    default: Some(Solute),
                }),
                liquid_speciation: None,
                solvent_envelope: None,
                analysis_only: None,
                legacy_label: None,
            },
            Self::KclBrine => &PackageDescriptor {
                display_name: "KCl brine",
                short_code: KclBrinePackage::LABEL,
                family: Electrolyte,
                maturity: Qualified,
                capabilities: PackageCapabilities {
                    saturation: false,
                    ps: false,
                    transport: false,
                    ..FLASH
                },
                envelope: PackageEnvelope {
                    temperature_k: KclBrinePackage::TEMPERATURE_RANGE_K,
                    pressure_pa: Some(KclBrinePackage::PRESSURE_RANGE_PA),
                },
                roster_rule: RosterRule::Exact(&KclBrinePackage::COMPONENTS),
                roster_message: "KCl brine requires exactly water and potassium chloride.",
                limitations: "Single liquid with 4.5–5.0 mol KCl/kg water. Supersaturated feed is treated as metastable. Crystal formation is a separate unit operation.",
                embedded_data: "Embedded KCl/water solubility, calorimetry and density",
                interactions: InteractionData::Embedded,
                reference_details: Some(KclBrinePackage::caloric_reference),
                component_roles: Some(ComponentRoles {
                    entries: &[
                        ("water", Solvent),
                        (thermo_data::kcl_water::KCL_COMPONENT_ID, Salt),
                    ],
                    default: None,
                }),
                liquid_speciation: None,
                solvent_envelope: None,
                analysis_only: None,
                legacy_label: None,
            },
            Self::ReactiveMea => &PackageDescriptor {
                display_name: "Aqueous MEA capture",
                short_code: ReactiveMeaPackage::LABEL,
                family: Electrolyte,
                maturity: Experimental,
                capabilities: PackageCapabilities {
                    saturation: false,
                    ps: false,
                    transport: false,
                    speciation: true,
                    ..FLASH
                },
                envelope: PackageEnvelope {
                    temperature_k: ReactiveMeaPackage::TEMPERATURE_RANGE_K,
                    pressure_pa: Some(ReactiveMeaPackage::PRESSURE_RANGE_PA),
                },
                roster_rule: RosterRule::Exact(&ReactiveMeaPackage::COMPONENTS),
                roster_message: ReactiveMeaPackage::ROSTER_REQUIREMENT,
                limitations: "Reactive liquid is limited to 303.15–403.15 K. Nitrogen and oxygen are insoluble. The reduced chemistry does not calculate pH.",
                embedded_data: "Reduced six-species eNRTL, molecular volatility and liquid volume correlations",
                interactions: InteractionData::Embedded,
                reference_details: Some(ReactiveMeaPackage::caloric_reference),
                component_roles: Some(ComponentRoles {
                    entries: MEA_ROLES.entries,
                    default: Some(ComponentRole::CarrierGas),
                }),
                liquid_speciation: Some(ReactiveMeaPackage::speciation_descriptor),
                solvent_envelope: Some(SolventEnvelope {
                    unloaded_amine_wt_percent: Some(ReactiveMeaPackage::UNLOADED_MEA_WT_PERCENT),
                    loading: ReactiveMeaPackage::LIQUID_CO2_LOADING,
                }),
                analysis_only: None,
                legacy_label: None,
            },
            Self::Amine => &PackageDescriptor {
                display_name: "MEA CO₂ pressure screen",
                short_code: "Amine",
                family: Aqueous,
                maturity: Experimental,
                capabilities: PackageCapabilities {
                    tp: false,
                    ph: false,
                    ps: false,
                    vlle: false,
                    saturation: false,
                    transport: false,
                    speciation: false,
                    flowsheet_solve: false,
                    gas_branch_only: false,
                },
                envelope: PackageEnvelope {
                    temperature_k: AminePackage::TEMPERATURE_RANGE_K,
                    pressure_pa: None,
                },
                roster_rule: RosterRule::Exact(&AminePackage::COMPONENTS),
                roster_message: "The MEA pressure screen requires exactly water, monoethanolamine and carbon dioxide.",
                limitations: "CO₂ partial-pressure screening only. Flowsheet solve requires TP and PH, which are unavailable.",
                embedded_data: "CCSI Aspen Plus numerical rows and approximate AspenTech HYSYS curve reads",
                interactions: InteractionData::None,
                reference_details: None,
                component_roles: Some(MEA_ROLES),
                liquid_speciation: None,
                solvent_envelope: Some(SolventEnvelope {
                    unloaded_amine_wt_percent: Some([
                        100.0
                            * (AminePackage::NOMINAL_MEA_MASS_FRACTION
                                - AminePackage::MEA_MASS_FRACTION_TOLERANCE),
                        100.0
                            * (AminePackage::NOMINAL_MEA_MASS_FRACTION
                                + AminePackage::MEA_MASS_FRACTION_TOLERANCE),
                    ]),
                    loading: AminePackage::LOADING_RANGE,
                }),
                analysis_only: Some(AnalysisOnly {
                    status: "Pressure screening · Solve unavailable",
                    operating_basis: "Nominal 30 wt% unloaded MEA · 0.30–0.40 mol CO₂/mol MEA.",
                    input_help: "Use apparent liquid mole fractions at nominal 30 wt% MEA on a CO₂-free water/MEA basis.",
                }),
                legacy_label: Some(AminePackage::LABEL),
            },
        }
    }
}

fn henry_components() -> Result<Vec<String>, PackageBuildError> {
    NrtlPackage::aqueous_henry_components().map_err(|error| PackageBuildError(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptors_cover_every_package_choice() {
        for choice in PackageChoice::ALL {
            let d = choice.descriptor();
            for value in [
                d.display_name,
                d.short_code,
                d.roster_message,
                d.limitations,
                d.embedded_data,
            ] {
                assert!(!value.trim().is_empty(), "{choice:?}");
            }
            assert_ne!(d.display_name, d.maturity.label());
            let [t_lo, t_hi] = choice.temperature_range();
            assert_within(d.envelope.temperature_k, [t_lo, t_hi], choice);
            let pressure_limit = match choice {
                PackageChoice::PengRobinson
                | PackageChoice::PengRobinsonBostonMathias
                | PackageChoice::SoaveRedlichKwong => Some(CUBIC_PRESSURE_RANGE_PA),
                PackageChoice::Gerg2008 => Some(thermo_solvers::GERG_EQUILIBRIUM_PRESSURE_RANGE_PA),
                PackageChoice::EosCg2021 => Some(EosCgPackage::PRESSURE_RANGE_PA),
                PackageChoice::EosCg2021Water => Some(EosCgKnockoutPackage::PRESSURE_RANGE_PA),
                PackageChoice::NrtlIdealGas => Some(ACTIVITY_PRESSURE_RANGE_PA),
                PackageChoice::AqueousHenryIdealGas => Some(HENRY_PRESSURE_RANGE_PA),
                PackageChoice::KclBrine => Some(KclBrinePackage::PRESSURE_RANGE_PA),
                PackageChoice::ReactiveMea => Some(ReactiveMeaPackage::PRESSURE_RANGE_PA),
                PackageChoice::Amine | PackageChoice::Refrigerant => None,
            };
            if let Some(limit) = pressure_limit {
                assert_within(d.envelope.pressure_pa.unwrap(), limit, choice);
            } else {
                assert!(d.envelope.pressure_pa.is_none(), "{choice:?}");
            }
            assert!(!d.capabilities.flowsheet_solve || (d.capabilities.tp && d.capabilities.ph));
            let supported = d.roster_rule.available_components().unwrap();
            assert!(!supported.is_empty());
            if matches!(d.roster_rule, RosterRule::Single(_)) {
                assert!(!d.roster_rule.meets_requirements(&[]));
                assert!(!d.roster_rule.meets_requirements(&supported));
                for id in &supported {
                    assert!(d.roster_rule.meets_requirements(std::slice::from_ref(id)));
                }
            } else {
                assert!(d.roster_rule.meets_requirements(&supported), "{choice:?}");
            }
            if let Some(roles) = d.component_roles {
                for id in supported {
                    assert!(roles.role(&id).is_some(), "{choice:?} {id}");
                }
            }
        }
    }

    fn assert_within([lo, hi]: [f64; 2], [min, max]: [f64; 2], choice: PackageChoice) {
        assert!(min <= lo && lo < hi && hi <= max, "{choice:?} {lo}–{hi}");
    }
}
