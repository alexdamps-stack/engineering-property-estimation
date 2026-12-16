//! Standalone reactive analyses on an apparent feed basis. These models do
//! not implement or supply any capabilities to the flowsheet package.

use thermo_data::aqueous::{reactive_co2_water::assemble_co2_water_at, solvent::mea_chemistry};
use thermo_data::enrtl::mixed::reduced_mea_water_pdh;
use thermo_data::{AqueousHenryDatabase, ComponentDatabase, LiquidDatabase};
use thermo_solvers::reactive_co2_water::{reactive_co2_water_ph, reactive_co2_water_thermal_tp};
use thermo_solvers::speciation::{MeaCaptureScreen, REDUCED_MEA_SPECIES_IDS};
use thermo_types::{
    COMPOSITION_SUM_TOLERANCE, CalculationError, DataMetadata, InputError, ModelMetadata, Pressure,
    Temperature,
};

pub use crate::descriptor::{ReactiveAnalysisDescriptor, SolventEnvelope};
use crate::{ComponentRole, ComponentRoles, PackageDescriptor};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReactiveModel {
    Co2Water,
    Mea,
}

#[derive(Debug, Clone, Copy)]
pub enum ReactiveSpecification {
    Tp(f64),
    Ph {
        enthalpy_j_mol: f64,
        bracket_k: Option<[f64; 2]>,
    },
}

impl ReactiveSpecification {
    fn enthalpy(self) -> Option<f64> {
        match self {
            Self::Ph { enthalpy_j_mol, .. } => Some(enthalpy_j_mol),
            Self::Tp(_) => None,
        }
    }
}

pub struct ReactiveSpecies {
    pub id: String,
    /// mol per mol of apparent feed.
    pub amount: f64,
    pub molality: Option<f64>,
    pub activity: f64,
}

pub struct ReactivePoint {
    pub temperature_k: f64,
    pub enthalpy_j_mol: f64,
    /// Phase amounts on the apparent feed basis, liquid then vapor.
    pub phase_amounts: [f64; 2],
    pub ph: Option<f64>,
    pub loading: Option<f64>,
    pub species: Vec<ReactiveSpecies>,
    pub verification: ReactiveVerification,
}

/// Incipient ideal vapor at the specified apparent liquid composition.
pub struct ReactiveBubblePoint {
    pub pressure_pa: f64,
    /// Molecular partial pressures in project component order.
    pub partial_pressures_pa: Vec<f64>,
}

pub struct ReactiveVerification {
    pub mass_action: Option<f64>,
    /// Largest apparent component material balance residual, mol per mol of feed.
    pub phase_balance: f64,
    pub liquid_balance: Option<f64>,
    pub charge: Option<f64>,
    pub phase_equilibrium: Option<f64>,
    pub energy: Option<f64>,
}

enum Backend {
    Co2Water([usize; 2]),
    Mea([usize; 3], Box<MeaCaptureScreen>),
}

pub struct ReactiveAnalysis {
    descriptor: &'static ReactiveAnalysisDescriptor,
    backend: Backend,
    pub model: ModelMetadata,
    pub data: Vec<DataMetadata>,
}

impl ReactiveAnalysis {
    pub fn new(components: &[String]) -> Result<Self, CalculationError> {
        use ComponentRole::{Amine, Solute, Solvent};
        let descriptor = PackageDescriptor::reactive_analysis(components).ok_or_else(|| {
            CalculationError::UnsupportedCapability(
                "Reactive analysis for this component roster".into(),
            )
        })?;
        let roles = descriptor.component_roles;
        let [water, carbon] = role_indices(roles, components, [Solvent, Solute])?;
        let components_data =
            ComponentDatabase::embedded()?.metadata_for(["water", "carbon-dioxide"]);
        let water_data = LiquidDatabase::embedded()?.metadata_for(["water"]);
        let (backend, model, data) = match descriptor.model {
            ReactiveModel::Co2Water => {
                let chemistry = assemble_co2_water_at(
                    Temperature::new(298.15)?,
                    Pressure::new(thermo_data::aqueous::reactive_co2_water::PRESSURE_PA)?,
                    1.0,
                    0.0,
                )?;
                let henry_data = AqueousHenryDatabase::embedded()?.metadata();
                (
                    Backend::Co2Water([water, carbon]),
                    ModelMetadata {
                        identifier: "reactive-co2-water-thermal".into(),
                        implementation_version: "1".into(),
                        formulation:
                            "Carbonate speciation with ideal molal solutes and ideal vapor".into(),
                    },
                    vec![
                        chemistry.metadata().clone(),
                        henry_data,
                        water_data,
                        components_data,
                    ],
                )
            }
            ReactiveModel::Mea => {
                let [amine] = role_indices(roles, components, [Amine])?;
                let activity_data = reduced_mea_water_pdh().metadata;
                (
                    Backend::Mea([water, amine, carbon], Box::new(MeaCaptureScreen::new()?)),
                    ModelMetadata {
                        identifier: "reduced-mea-capture-screen".into(),
                        implementation_version: "2".into(),
                        formulation: "Six-species Chen–Song eNRTL with water-only PDH and ideal vapor".into(),
                    },
                    vec![
                        activity_data,
                        DataMetadata {
                            identifier: "reduced-mea-capture-screen-v1".into(),
                            version: "1.0.0".into(),
                            source: "DWSIM Plus composite reactions, Carroll CO₂ Henry constant, Wanderley et al. MEA vapor pressure and Reid ideal MEA enthalpy".into(),
                        },
                        water_data,
                        components_data,
                    ],
                )
            }
        };
        Ok(Self {
            descriptor,
            backend,
            model,
            data,
        })
    }

    /// Standalone bubble calculation at fixed temperature and liquid loading.
    /// Input fractions and output partial pressures both follow project order.
    pub fn bubble_pressure(
        &self,
        liquid_fractions: &[f64],
        temperature_k: f64,
    ) -> Result<ReactiveBubblePoint, CalculationError> {
        let Backend::Mea(indices, screen) = &self.backend else {
            return Err(CalculationError::UnsupportedCapability(
                "Reactive bubble pressure for this model".into(),
            ));
        };
        validate_fractions(liquid_fractions, indices.len())?;
        let bubble = screen.bubble_pressure(
            indices.map(|i| liquid_fractions[i]),
            Temperature::new(temperature_k)?,
        )?;
        let mut partial_pressures_pa = vec![0.0; indices.len()];
        for (&index, partial) in indices.iter().zip(bubble.partial_pressures_pa) {
            partial_pressures_pa[index] = partial;
        }
        Ok(ReactiveBubblePoint {
            pressure_pa: bubble.pressure.value(),
            partial_pressures_pa,
        })
    }

    pub fn evaluate(
        &self,
        fractions: &[f64],
        pressure_pa: f64,
        specification: ReactiveSpecification,
    ) -> Result<ReactivePoint, CalculationError> {
        validate_fractions(fractions, self.descriptor.component_roles.entries.len())?;
        let total: f64 = fractions.iter().sum();
        match &self.backend {
            Backend::Co2Water(indices) => {
                let [water, carbon] = indices.map(|index| fractions[index] / total);
                let state = match specification {
                    ReactiveSpecification::Tp(t) => {
                        reactive_co2_water_thermal_tp(t, pressure_pa, water, carbon)
                    }
                    ReactiveSpecification::Ph { enthalpy_j_mol, .. } => {
                        reactive_co2_water_ph(pressure_pa, enthalpy_j_mol, water, carbon)
                    }
                }?;
                let eq = state.equilibrium;
                Ok(ReactivePoint {
                    temperature_k: state.temperature_k,
                    enthalpy_j_mol: state.enthalpy_j_per_mol_apparent_feed,
                    phase_amounts: [
                        eq.liquid.water_mol + eq.liquid.carbon_dioxide_mol,
                        eq.vapor.water_mol + eq.vapor.carbon_dioxide_mol,
                    ],
                    ph: eq.ph,
                    loading: None,
                    species: eq
                        .liquid_species
                        .into_iter()
                        .map(|species| ReactiveSpecies {
                            id: species.id,
                            amount: species.moles,
                            molality: species.molality,
                            activity: species.ln_activity.exp(),
                        })
                        .collect(),
                    verification: ReactiveVerification {
                        mass_action: eq.max_mass_action_residual,
                        phase_balance: max_abs([
                            eq.liquid.water_mol + eq.vapor.water_mol - water,
                            eq.liquid.carbon_dioxide_mol + eq.vapor.carbon_dioxide_mol - carbon,
                        ]),
                        liquid_balance: eq.max_liquid_balance_residual,
                        charge: eq.charge_residual_mol_per_kg_feed_water,
                        phase_equilibrium: state.max_phase_equilibrium_residual_pa,
                        energy: state.enthalpy_residual_j_per_mol_apparent_feed,
                    },
                })
            }
            Backend::Mea(indices, screen) => {
                let [water, amine, carbon] = indices.map(|index| fractions[index] / total);
                let feed = [water, amine, carbon, 0.0, 0.0];
                let pressure = Pressure::new(pressure_pa)?;
                let state = match specification {
                    ReactiveSpecification::Tp(t) => {
                        screen.tp_stage(feed, Temperature::new(t)?, pressure)
                    }
                    ReactiveSpecification::Ph {
                        enthalpy_j_mol,
                        bracket_k: Some([lo, hi]),
                    } => screen.ph_stage(
                        feed,
                        pressure,
                        enthalpy_j_mol,
                        [Temperature::new(lo)?, Temperature::new(hi)?],
                    ),
                    ReactiveSpecification::Ph {
                        bracket_k: None, ..
                    } => {
                        return Err(CalculationError::OutsideValidityDomain(
                            "Enter a temperature bracket for the MEA enthalpy solve".into(),
                        ));
                    }
                }?;
                let enthalpy = state.enthalpy_j()?;
                let liquid = state.liquid.liquid;
                let [water, mea, co2, meah, carbamate, bicarbonate] = liquid.species_moles;
                let kg_water = water * mea_chemistry()?.solvent_molar_masses_kg_per_mol()[0];
                let species = REDUCED_MEA_SPECIES_IDS
                    .into_iter()
                    .enumerate()
                    .map(|(i, id)| ReactiveSpecies {
                        id: id.into(),
                        amount: liquid.species_moles[i],
                        molality: (i != 0).then(|| liquid.species_moles[i] / kg_water),
                        activity: liquid.properties.ln_activities[i].map_or(0.0, f64::exp),
                    })
                    .collect();
                let vapor = state.vapor_moles.iter().sum::<f64>();
                Ok(ReactivePoint {
                    temperature_k: state.temperature.value(),
                    enthalpy_j_mol: enthalpy,
                    phase_amounts: [state.liquid_moles.iter().sum(), vapor],
                    // The reduced reaction set eliminates both water ions.
                    ph: None,
                    loading: Some(state.liquid_moles[2] / state.liquid_moles[1]),
                    species,
                    verification: ReactiveVerification {
                        mass_action: liquid.mass_action_residuals.map(max_abs),
                        phase_balance: max_abs(std::array::from_fn::<_, 3, _>(|i| {
                            state.liquid_moles[i] + state.vapor_moles[i] - feed[i]
                        })),
                        liquid_balance: Some(max_abs([
                            water + bicarbonate - state.liquid_moles[0],
                            mea + meah + carbamate - state.liquid_moles[1],
                            co2 + carbamate + bicarbonate - state.liquid_moles[2],
                        ])),
                        charge: Some((meah - carbamate - bicarbonate) / kg_water),
                        phase_equilibrium: (vapor > 0.0).then_some(state.max_ln_fugacity_residual),
                        energy: specification.enthalpy().map(|target| enthalpy - target),
                    },
                })
            }
        }
    }
}

fn max_abs<const N: usize>(values: [f64; N]) -> f64 {
    values.into_iter().map(f64::abs).fold(0.0, f64::max)
}

fn role_indices<const N: usize>(
    roles: ComponentRoles,
    components: &[String],
    required: [ComponentRole; N],
) -> Result<[usize; N], CalculationError> {
    let mut indices = [0; N];
    for (index, role) in indices.iter_mut().zip(required) {
        let mut matches = components
            .iter()
            .enumerate()
            .filter(|(_, id)| roles.role(id) == Some(role));
        let (found, _) = matches.next().ok_or(InputError::ComponentMismatch)?;
        if matches.next().is_some() {
            return Err(InputError::ComponentMismatch.into());
        }
        *index = found;
    }
    Ok(indices)
}

fn validate_fractions(fractions: &[f64], count: usize) -> Result<(), CalculationError> {
    if fractions.len() != count {
        return Err(InputError::ComponentMismatch.into());
    }
    if fractions.iter().any(|&value| !(0.0..=1.0).contains(&value))
        || (fractions.iter().sum::<f64>() - 1.0).abs() > COMPOSITION_SUM_TOLERANCE
    {
        return Err(InputError::NotNormalized.into());
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub struct SolventBasis {
    indices: [usize; 3],
    molar_masses: [f64; 2],
    envelope: SolventEnvelope,
}

impl SolventBasis {
    /// Use the selected calculation's solvent limits, falling back to the
    /// standalone reactive model for compatible rosters in other packages.
    pub fn for_roster(
        package: &PackageDescriptor,
        components: &[String],
        reactive: Option<&ReactiveAnalysisDescriptor>,
    ) -> Option<Self> {
        if components.len() != 3 {
            return None;
        }
        let model = reactive.or_else(|| PackageDescriptor::reactive_analysis(components));
        let (envelope, roles) = if reactive.is_none()
            && let Some(envelope) = package.solvent_envelope
            && let Some(roles) = package.component_roles
            && package.roster_rule.meets_requirements(components)
        {
            (envelope, roles)
        } else {
            let model = model.filter(|model| model.roster.meets_requirements(components))?;
            (model.solvent_envelope?, model.component_roles)
        };
        let indices = role_indices(
            roles,
            components,
            [
                ComponentRole::Solvent,
                ComponentRole::Amine,
                ComponentRole::Solute,
            ],
        )
        .ok()?;
        let molar_masses = mea_chemistry().ok()?.solvent_molar_masses_kg_per_mol();
        Some(Self {
            indices,
            molar_masses,
            envelope,
        })
    }

    pub fn wt_percent_range(self) -> [f64; 2] {
        let [water, amine] = self.molar_masses;
        self.envelope
            .unloaded_amine_wt_percent
            .unwrap_or([0.0, 100.0 * amine / (amine + water)])
    }

    pub fn loading_range(self) -> [f64; 2] {
        self.envelope.loading
    }

    pub fn valid_wt_percent(self, wt_percent: f64) -> bool {
        wt_percent > 0.0 && {
            let [lo, hi] = self.wt_percent_range();
            (lo..=hi).contains(&wt_percent)
        }
    }

    pub fn mole_fractions(
        self,
        wt_percent: f64,
        loading: f64,
    ) -> Result<Vec<f64>, CalculationError> {
        let [lo, hi] = self.loading_range();
        if !self.valid_wt_percent(wt_percent) || !(lo..=hi).contains(&loading) {
            return Err(CalculationError::OutsideValidityDomain(
                "Solvent composition".into(),
            ));
        }
        let [water_mass, amine_mass] = self.molar_masses;
        let amine = wt_percent / amine_mass;
        let water = (100.0 - wt_percent) / water_mass;
        let water = if self.envelope.unloaded_amine_wt_percent.is_none() {
            water.max(amine)
        } else {
            water
        };
        let carbon = loading * amine;
        let total = water + amine + carbon;
        let mut fractions = vec![0.0; 3];
        for (index, moles) in self.indices.into_iter().zip([water, amine, carbon]) {
            fractions[index] = moles / total;
        }
        Ok(fractions)
    }

    pub fn unloaded_inputs(self, fractions: &[f64]) -> Option<[f64; 2]> {
        validate_fractions(fractions, 3).ok()?;
        let [water, amine, carbon] = self.indices.map(|index| fractions[index]);
        let [water_mass, amine_mass] = self.molar_masses;
        if amine <= 0.0 {
            return None;
        }
        let wt_percent = 100.0 * (amine * amine_mass) / (water * water_mass + amine * amine_mass);
        Some([
            preserve_boundary(wt_percent, self.wt_percent_range()),
            preserve_boundary(carbon / amine, self.loading_range()),
        ])
    }
}

fn preserve_boundary(value: f64, range: [f64; 2]) -> f64 {
    for boundary in range {
        if (value - boundary).abs() <= 4.0 * f64::EPSILON * boundary.abs() {
            return boundary;
        }
    }
    value
}
