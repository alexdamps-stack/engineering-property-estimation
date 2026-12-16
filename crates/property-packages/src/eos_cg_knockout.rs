use std::sync::Arc;

use thermo_models::eos_cg_knockout::{COMPONENTS, KnockoutLiquidModel, MOLAR_MASSES};
use thermo_solvers::eos_cg_knockout::{
    KnockoutGas, knockout_gas, knockout_liquid, knockout_tie_line,
};
use thermo_types::{
    CalculationError as Error, CaloricReference, DataMetadata, Diagnostic, DiagnosticSeverity,
    MOLAR_GAS_CONSTANT as R, ModelMetadata, Phase, ValidityStatus,
};

use crate::{
    Convergence, CubicPackage, EquilibriumPhase, EquilibriumState, FlowsheetPackage,
    PhaseProperties, RootSelection, TransportProperties,
};

/// Molecular binary CO₂–fresh-water knockouts at intercooler conditions.
#[derive(Debug, Clone)]
pub struct EosCgKnockoutPackage {
    identity: Arc<()>,
    components: Vec<String>,
    water_index: usize,
    temperature: [f64; 2],
    liquid: KnockoutLiquidModel,
}

impl EosCgKnockoutPackage {
    pub const COMPONENTS: [&str; 2] = COMPONENTS;
    pub const TEMPERATURE_RANGE_K: [f64; 2] = thermo_solvers::eos_cg_knockout::TEMPERATURE_RANGE_K;
    pub const PRESSURE_RANGE_PA: [f64; 2] = thermo_solvers::eos_cg_knockout::PRESSURE_RANGE_PA;
    pub const LABEL: &str = "EOS-CG-2021-Water";
    pub const VERSION: &str = "binary-knockout-v1";
    pub const DATA: &str = "EOS-CG-2021 CO2/H2O, IAPWS G7-04 and IF97 water, dilute CO2 volume";
    pub const DATA_VERSION: &str = "a65b099b891df2c8f315cfbfc57ba820d6d4ca0f+g7-04+if97-v1+mh2015";
    pub const REFERENCE: &str = super::EosCgPackage::REFERENCE;
    pub const ROSTER_REQUIREMENT: &str =
        "CO₂ water knockout requires exactly carbon dioxide and water.";

    pub fn caloric_reference() -> CaloricReference {
        CaloricReference {
            identifier: Self::REFERENCE.into(),
            definition: "EOS-CG pure-fluid offsets and ideal mixing. Liquid uses the Gibbs transfer from that vapor basis.".into(),
        }
    }

    pub fn accepts_roster(components: &[String]) -> bool {
        components.len() == 2
            && COMPONENTS
                .iter()
                .all(|id| components.iter().any(|c| c == id))
    }

    pub fn new(components: Vec<String>, temperature: [f64; 2]) -> Result<Self, Error> {
        if !Self::accepts_roster(&components) {
            return Err(Error::UnsupportedCapability(
                Self::ROSTER_REQUIREMENT.into(),
            ));
        }
        let [lo, hi] = Self::TEMPERATURE_RANGE_K;
        if !(lo <= temperature[0] && temperature[0] < temperature[1] && temperature[1] <= hi) {
            return Err(Error::OutsideValidityDomain(
                "EOS-CG-2021-Water requires ordered TP/PH bounds within 308.15–318.15 K".into(),
            ));
        }
        let water_index = usize::from(components[1] == "water");
        Ok(Self {
            identity: Arc::new(()),
            components,
            water_index,
            temperature,
            liquid: KnockoutLiquidModel::new()?,
        })
    }

    fn ordered(&self, mut canonical: [f64; 2]) -> Vec<f64> {
        if self.water_index == 0 {
            canonical.swap(0, 1);
        }
        canonical.to_vec()
    }

    fn check_temperature(&self, t: f64) -> Result<(), Error> {
        if !(self.temperature[0]..=self.temperature[1]).contains(&t) {
            return Err(Error::OutsideValidityDomain(
                "temperature outside selected knockout TP/PH interval".into(),
            ));
        }
        Ok(())
    }

    fn phase_properties(
        &self,
        t: f64,
        p: f64,
        phase: Phase,
        composition: &[f64],
        gas: Option<KnockoutGas>,
    ) -> Result<PhaseProperties, Error> {
        let water = composition[self.water_index];
        let co2 = composition[1 - self.water_index];
        let mut properties = PhaseProperties {
            temperature_k: t,
            pressure_pa: p,
            compressibility: 0.0,
            molar_volume: 0.0,
            mass_density: 0.0,
            ln_fugacity_coefficients: Vec::new(),
            residual_enthalpy: 0.0,
            enthalpy: 0.0,
            entropy: 0.0,
            cp: 0.0,
            cv: None,
            speed_of_sound: None,
            dynamic_viscosity: None,
            thermal_conductivity: None,
            transport: None,
            model: ModelMetadata {
                identifier: Self::LABEL.into(),
                implementation_version: Self::VERSION.into(),
                formulation: match phase {
                    Phase::Vapor => "EOS-CG-2021 low-density CO₂-rich vapor",
                    _ => "Ideal dilute molecular CO₂ in water (IF97, pressure-corrected Henry standard)",
                }.into(),
            },
            data: DataMetadata {
                identifier: Self::DATA.into(),
                version: Self::DATA_VERSION.into(),
                source: "Neumann et al. (2023), IAPWS G7-04 and R7-97(2012), Meyer and Harvey (2015)".into(),
            },
            caloric_reference: Self::caloric_reference(),
            validity: ValidityStatus::Unassessed,
            inferred_regression_interval: false,
        };
        if phase == Phase::Vapor {
            let gas = match gas {
                Some(gas) => gas,
                None => knockout_gas(water, t, p)?,
            };
            properties.molar_volume = gas.density.recip();
            properties.ln_fugacity_coefficients = self.ordered([
                gas.state.ln_fugacity_coefficients[0],
                gas.state.ln_fugacity_coefficients[1],
            ]);
            properties.residual_enthalpy = gas.state.residual_enthalpy;
            properties.enthalpy = gas.state.enthalpy;
            properties.entropy = gas.state.entropy;
            properties.cp = gas.state.cp;
            properties.cv = Some(gas.state.cv);
            properties.speed_of_sound = Some(gas.state.speed_of_sound);
        } else {
            let liquid = knockout_liquid(self.liquid, co2, t, p)?;
            properties.molar_volume = liquid.molar_volume;
            properties.ln_fugacity_coefficients = self.ordered(liquid.ln_phi);
            properties.residual_enthalpy = liquid.residual_enthalpy;
            properties.enthalpy = liquid.enthalpy;
            properties.entropy = liquid.entropy;
            properties.cp = liquid.cp;
        }
        properties.compressibility = p * properties.molar_volume / (R * t);
        properties.mass_density =
            (MOLAR_MASSES[0] * co2 + MOLAR_MASSES[1] * water) / properties.molar_volume;
        Ok(properties)
    }
}

impl FlowsheetPackage for EosCgKnockoutPackage {
    fn identity(&self) -> &Arc<()> {
        &self.identity
    }

    fn component_ids(&self) -> Vec<&str> {
        self.components.iter().map(String::as_str).collect()
    }

    fn component_molar_masses_kg_mol(&self) -> Result<Vec<f64>, Error> {
        Ok(self.ordered(MOLAR_MASSES))
    }

    fn temperature_interval(&self) -> [f64; 2] {
        self.temperature
    }

    fn validate_composition(&self, fractions: &[f64]) -> Result<(), Error> {
        if fractions.len() != 2
            || fractions.iter().any(|x| !(0.0..=1.0).contains(x))
            || (fractions.iter().sum::<f64>() - 1.0).abs() > 1e-10
        {
            return Err(Error::OutsideValidityDomain(
                "knockout requires a normalized binary mole composition".into(),
            ));
        }
        Ok(())
    }

    fn tp(&self, fractions: &[f64], t: f64, p: f64) -> Result<EquilibriumState, Error> {
        thermo_types::performance::Work::TpRequest.record();
        thermo_types::performance::Work::TpSample.record();
        self.validate_composition(fractions)?;
        self.check_temperature(t)?;
        let tie = knockout_tie_line(self.liquid, t, p)?;
        let feed_water = fractions[self.water_index];
        let liquid_water = 1.0 - tie.liquid_co2;
        let phase = |phase, phase_fraction, composition: Vec<f64>, gas| {
            let state = self.phase_properties(t, p, phase, &composition, gas)?;
            Ok::<_, Error>(EquilibriumPhase {
                phase,
                speciation: None,
                phase_fraction,
                composition,
                state,
            })
        };
        let (phases, fugacity_residual) = if feed_water <= tie.vapor_water {
            (
                vec![phase(Phase::Vapor, 1.0, fractions.to_vec(), None)?],
                0.0,
            )
        } else if feed_water >= liquid_water {
            (
                vec![phase(Phase::Liquid, 1.0, fractions.to_vec(), None)?],
                0.0,
            )
        } else {
            let vapor_water = tie.vapor_water;
            let liquid_co2 = tie.liquid_co2;
            let span = liquid_water - vapor_water;
            let liquid_fraction = (feed_water - vapor_water) / span;
            let vapor_fraction = (liquid_water - feed_water) / span;
            let vapor = phase(
                Phase::Vapor,
                vapor_fraction,
                self.ordered([1.0 - vapor_water, vapor_water]),
                Some(tie.vapor),
            )?;
            let liquid = phase(
                Phase::Liquid,
                liquid_fraction,
                self.ordered([liquid_co2, liquid_water]),
                None,
            )?;
            (vec![vapor, liquid], tie.max_ln_fugacity_residual)
        };
        let balance = (0..2)
            .map(|i| {
                let product = phases
                    .iter()
                    .map(|phase| phase.phase_fraction * phase.composition[i])
                    .sum::<f64>();
                (product - fractions[i]).abs()
            })
            .fold(0.0, f64::max);
        Ok(EquilibriumState {
            temperature_k: t,
            pressure_pa: p,
            mole_fractions: fractions.to_vec(),
            phases,
            iterations: tie.iterations,
            convergence: Convergence {
                max_ln_fugacity_residual: fugacity_residual,
                max_component_balance_residual: Some(balance),
                scaled_energy_residual: None,
                scaled_entropy_residual: None,
            },
            diagnostics: vec![Diagnostic {
                code: "EOS-CG-WATER-KNOCKOUT".into(),
                severity: DiagnosticSeverity::Information,
                message: "Binary molecular VLE between CO₂-rich gas and dilute fresh water. No ionic or transport model.".into(),
            }],
        })
    }

    fn ph(&self, fractions: &[f64], p: f64, h: f64) -> Result<EquilibriumState, Error> {
        thermo_types::performance::Work::PhRequest.record();
        if !h.is_finite() {
            return Err(Error::OutsideValidityDomain(
                "knockout PH requires finite molar enthalpy".into(),
            ));
        }
        let scale = h.abs().max(1.0);
        let (mut lo, mut hi) = (self.temperature[0], self.temperature[1]);
        let finish = |mut state: EquilibriumState, iterations| {
            state.convergence.scaled_energy_residual = Some((state.enthalpy() - h) / scale);
            state.iterations += iterations;
            state
        };
        let cold = self.tp(fractions, lo, p)?;
        let hot = self.tp(fractions, hi, p)?;
        let low_h = cold.enthalpy();
        let high_h = hot.enthalpy();
        if (low_h - h).abs() <= 1e-10 * scale {
            return Ok(finish(cold, 0));
        }
        if (high_h - h).abs() <= 1e-10 * scale {
            return Ok(finish(hot, 0));
        }
        if !(low_h < h && h < high_h) {
            return Err(Error::OutsideValidityDomain(
                "enthalpy outside knockout PH bracket".into(),
            ));
        }
        for iterations in 1..=64 {
            let t = lo.midpoint(hi);
            let state = self.tp(fractions, t, p)?;
            let residual = state.enthalpy() - h;
            if residual.abs() <= 1e-10 * scale {
                return Ok(finish(state, iterations));
            }
            if residual < 0.0 {
                lo = t;
            } else {
                hi = t;
            }
        }
        Err(Error::NonConvergence(
            "knockout PH did not close the enthalpy balance".into(),
        ))
    }

    fn homogeneous(
        &self,
        fractions: &[f64],
        t: f64,
        p: f64,
        root: RootSelection,
    ) -> Result<PhaseProperties, Error> {
        self.validate_composition(fractions)?;
        let phase = match root {
            RootSelection::LargestVolume => Phase::Vapor,
            RootSelection::SmallestVolume => {
                self.check_temperature(t)?;
                Phase::Liquid
            }
            RootSelection::MinimumGibbs => {
                return Err(Error::UnsupportedCapability(
                    "use TP for equilibrium between the two knockout phase models".into(),
                ));
            }
        };
        self.phase_properties(t, p, phase, fractions, None)
    }

    fn ln_fugacity_coefficients(
        &self,
        fractions: &[f64],
        t: f64,
        p: f64,
        root: RootSelection,
    ) -> Result<Vec<f64>, Error> {
        Ok(self
            .homogeneous(fractions, t, p, root)?
            .ln_fugacity_coefficients)
    }

    fn cubic(&self) -> Result<&CubicPackage, Error> {
        Err(Error::UnsupportedCapability(
            "EOS-CG-2021-Water uses Helmholtz vapor and a dilute liquid model".into(),
        ))
    }

    fn transport(&self, _phase: &EquilibriumPhase) -> Result<TransportProperties, Error> {
        Err(Error::UnsupportedCapability(
            "transport properties are unavailable for EOS-CG-2021-Water".into(),
        ))
    }
}
