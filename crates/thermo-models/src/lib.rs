//! PR/PR-BM homogeneous roots, native GERG-2008 T-density properties and (A7)
//! the NRTL excess model with a gamma–phi liquid/vapor package.
//! These are homogeneous evaluators; stability and flash live in `thermo-solvers`.
mod activity;
pub mod aqueous_glycol;
pub mod cosmo_sac;
mod cubic;
mod derivatives;
mod dry_air;
pub use dry_air::{
    DRY_AIR_PRESSURE_RANGE_PA, DRY_AIR_TEMPERATURE_RANGE_K, DryAirProperties, lemmon_dry_air,
};
mod enrtl;
mod humid_air;
pub use humid_air::{
    HUMID_AIR_PRESSURE_RANGE_PA, HUMID_AIR_TEMPERATURE_RANGE_K, HumidAirDewPoint,
    HumidAirProperties, MoistureSpec, rp1485_condensate_enthalpy, rp1485_humid_air,
};
pub mod if97;
pub mod kcl_water;
pub mod mea_pressure_screen;
pub mod neutral_co2_standard;
mod nrtl;
pub use activity::*;
pub use cubic::*;
pub use enrtl::*;
mod gerg;
pub use gerg::*;
pub use nrtl::*;

/// Fixed-T,p phase derivatives in the normalized mole-amount basis.
/// Column j differentiates along e_j - x. Fugacity rows follow component order.
#[derive(Debug, Clone)]
pub struct PhaseCompositionDerivatives {
    pub ln_fugacity: Vec<Vec<f64>>,
    /// Molar enthalpy derivatives in J/mol, on the phase's caloric reference.
    pub enthalpy: Vec<f64>,
}

/// NASA7 caloric zero shared by the cubic and gamma–phi models.
pub const IDEAL_GAS_CALORIC_REFERENCE_ID: &str = "ideal-pure-zero-298.15K-1bar-cp-integrated-v1";

fn ideal_gas_caloric_reference() -> thermo_types::CaloricReference {
    thermo_types::CaloricReference {
        identifier: IDEAL_GAS_CALORIC_REFERENCE_ID.into(),
        definition: "NASA7 cp integrals; pure ideal h=s=0 at 298.15 K, 100000 Pa; ideal mixing entropy; J/mol and J/(mol K)".into(),
    }
}
mod eos_cg;
pub use eos_cg::refrigerant;
pub mod eos_cg_knockout;
pub use eos_cg::{EosCg2021, EosCg2021State};
mod liquid_density;
pub use liquid_density::*;
mod transport;
pub use transport::*;
mod diffusivity;
pub use diffusivity::*;
mod solid;
pub use solid::{
    SOLID_ENTHALPY_REFERENCE, SOLID_PROPERTIES_REVISION, SolidProperties, solid_properties,
};
