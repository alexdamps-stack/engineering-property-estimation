//! Pure-fluid package for mechanically stable refrigeration states.
use crate::{
    Convergence, CubicPackage, EquilibriumPhase, EquilibriumState, FlowsheetPackage,
    PhaseProperties, RootSelection, SaturationKind, SaturationState, TransportProperties,
};
use std::sync::Arc;
use thermo_models::{EosCg2021State, refrigerant::Refrigerant};
use thermo_solvers::refrigerant::{
    Flash, RefrigerantSolver, Saturation, Target, saturation_at_temperature,
};
use thermo_types::{
    CalculationError as Error, CaloricReference, DataMetadata, ModelMetadata, ValidityStatus,
    performance::Work,
};

#[derive(Debug, Clone)]
pub struct RefrigerantPackage {
    identity: Arc<()>,
    fluid: Refrigerant,
    interval: [f64; 2],
    solver: RefrigerantSolver,
}

impl RefrigerantPackage {
    pub const COMPONENTS: [&str; 2] = ["carbon-dioxide", "ammonia"];
    pub const LABEL: &str = "Pure-Refrigerant";
    pub const VERSION: &str = "1";
    pub const DATA_VERSION: &str = crate::EosCgPackage::DATA_VERSION;
    pub const TEMPERATURE_RANGE_K: [f64; 2] = Refrigerant::TEMPERATURE_RANGE_K;
    pub const ROSTER_REQUIREMENT: &str =
        "Select one refrigerant, carbon dioxide (R744) or ammonia (R717).";
    pub const SCOPE: &str = "Pure-fluid TP, PH and PS at 220–500 K. CO₂ supports 0.55–7.21368 and 7.6–14 MPa. NH₃ supports 0.03–5.11641 MPa. Use PH or PS for two-phase states.";

    pub fn accepts_roster(ids: &[String]) -> bool {
        matches!(ids,[id] if Self::COMPONENTS.contains(&id.as_str()))
    }

    pub fn new(ids: &[String], interval: [f64; 2]) -> Result<Self, Error> {
        if !Self::accepts_roster(ids) {
            return Err(Error::OutsideValidityDomain(
                Self::ROSTER_REQUIREMENT.into(),
            ));
        }
        let fluid = if ids[0] == Self::COMPONENTS[0] {
            Refrigerant::R744
        } else {
            Refrigerant::R717
        };
        let solver = RefrigerantSolver::new(fluid, interval)?;
        Ok(Self {
            identity: Arc::new(()),
            fluid,
            interval,
            solver,
        })
    }

    pub fn data(&self) -> DataMetadata {
        let (name, source) = match self.fluid {
            Refrigerant::R744 => (
                "R744 Span–Wagner",
                "Span and Wagner (1996), DOI 10.1063/1.555991",
            ),
            Refrigerant::R717 => (
                "R717 Gao et al.",
                "Gao et al. (2023), DOI 10.1063/5.0128269",
            ),
        };
        DataMetadata {
            identifier: name.into(),
            version: Self::DATA_VERSION.into(),
            source: source.into(),
        }
    }

    pub fn reference(&self) -> CaloricReference {
        let (identifier, definition) = match self.fluid {
            Refrigerant::R744 => (
                "r744-span-wagner-iir",
                "IIR saturated liquid at 273.15 K, h = 200 kJ/kg, s = 1 kJ/(kg K). Source R = 8.31451 J/(mol K).",
            ),
            Refrigerant::R717 => (
                "r717-gao-2023",
                "Gao ideal Helmholtz constants −6.59406093943886 + 5.60101151987913 τ. Source R = 8.314462618 J/(mol K).",
            ),
        };
        CaloricReference {
            identifier: identifier.into(),
            definition: definition.into(),
        }
    }

    fn properties(&self, t: f64, p: f64, point: EosCg2021State) -> PhaseProperties {
        PhaseProperties {
            temperature_k: t,
            pressure_pa: p,
            compressibility: point.compressibility,
            molar_volume: self.fluid.molar_mass() / point.mass_density,
            mass_density: point.mass_density,
            ln_fugacity_coefficients: point.ln_fugacity_coefficients,
            residual_enthalpy: point.residual_enthalpy,
            enthalpy: point.enthalpy,
            entropy: point.entropy,
            cp: point.cp,
            cv: Some(point.cv),
            speed_of_sound: Some(point.speed_of_sound),
            dynamic_viscosity: None,
            thermal_conductivity: None,
            transport: None,
            model: ModelMetadata {
                identifier: Self::LABEL.into(),
                implementation_version: Self::VERSION.into(),
                formulation: format!(
                    "{:?} pure Helmholtz equation with source gas constant",
                    self.fluid
                ),
            },
            data: self.data(),
            caloric_reference: self.reference(),
            validity: ValidityStatus::WithinDeclaredDomain,
            inferred_regression_interval: false,
        }
    }

    fn state(&self, flash: Flash, p: f64) -> EquilibriumState {
        let t = flash.temperature;
        EquilibriumState {
            temperature_k: t,
            pressure_pa: p,
            mole_fractions: vec![1.],
            phases: flash
                .phases
                .into_iter()
                .map(|(phase, phase_fraction, point)| EquilibriumPhase {
                    speciation: None,
                    phase,
                    phase_fraction,
                    composition: vec![1.],
                    state: self.properties(t, p, point),
                })
                .collect(),
            iterations: flash.iterations,
            convergence: Convergence {
                max_ln_fugacity_residual: flash.fugacity_residual,
                max_component_balance_residual: Some(0.),
                scaled_energy_residual: None,
                scaled_entropy_residual: None,
            },
            diagnostics: vec![],
        }
    }

    fn boundary(&self, sat: Saturation, kind: SaturationKind) -> Result<SaturationState, Error> {
        let t = sat.temperature;
        let p = sat.pressure;
        if t < self.interval[0] - 1e-9 || t > self.interval[1] + 1e-9 {
            return Err(Error::OutsideValidityDomain(
                "Saturation outside selected temperature interval".into(),
            ));
        }
        Ok(SaturationState {
            kind,
            temperature_k: t,
            pressure_pa: p,
            liquid_composition: vec![1.],
            vapor_composition: vec![1.],
            max_ln_fugacity_residual: sat.residual(),
            iterations: sat.iterations,
            liquid: self.properties(t, p, sat.liquid),
            vapor: self.properties(t, p, sat.vapor),
            second_liquid: None,
            diagnostics: vec![],
        })
    }
}

impl FlowsheetPackage for RefrigerantPackage {
    fn identity(&self) -> &Arc<()> {
        &self.identity
    }
    fn component_ids(&self) -> Vec<&str> {
        vec![match self.fluid {
            Refrigerant::R744 => Self::COMPONENTS[0],
            Refrigerant::R717 => Self::COMPONENTS[1],
        }]
    }
    fn component_molar_masses_kg_mol(&self) -> Result<Vec<f64>, Error> {
        Ok(vec![self.fluid.molar_mass()])
    }
    fn temperature_interval(&self) -> [f64; 2] {
        self.interval
    }
    fn validate_composition(&self, x: &[f64]) -> Result<(), Error> {
        if matches!(x,[fraction] if (1.-1e-10..=1.).contains(fraction)) {
            Ok(())
        } else {
            Err(Error::OutsideValidityDomain(
                "Pure refrigerant requires one unit mole fraction".into(),
            ))
        }
    }
    fn tp(&self, x: &[f64], t: f64, p: f64) -> Result<EquilibriumState, Error> {
        Work::TpRequest.record();
        self.validate_composition(x)?;
        Ok(self.state(self.solver.tp(t, p, RootSelection::MinimumGibbs)?, p))
    }
    fn ph(&self, x: &[f64], p: f64, h: f64) -> Result<EquilibriumState, Error> {
        Work::PhRequest.record();
        self.validate_composition(x)?;
        let mut state = self.state(self.solver.flash(p, Target::Enthalpy(h))?, p);
        state.convergence.scaled_energy_residual = Some((state.enthalpy() - h) / h.abs().max(1.));
        Ok(state)
    }
    fn ps(&self, x: &[f64], p: f64, s: f64) -> Result<EquilibriumState, Error> {
        Work::PsRequest.record();
        self.validate_composition(x)?;
        let mut state = self.state(self.solver.flash(p, Target::Entropy(s))?, p);
        state.convergence.scaled_entropy_residual = Some((state.entropy() - s) / s.abs().max(1.));
        Ok(state)
    }
    fn homogeneous(
        &self,
        x: &[f64],
        t: f64,
        p: f64,
        root: RootSelection,
    ) -> Result<PhaseProperties, Error> {
        self.validate_composition(x)?;
        Ok(self.properties(t, p, self.solver.tp(t, p, root)?.phases.remove(0).2))
    }
    fn ln_fugacity_coefficients(
        &self,
        x: &[f64],
        t: f64,
        p: f64,
        root: RootSelection,
    ) -> Result<Vec<f64>, Error> {
        Ok(self.homogeneous(x, t, p, root)?.ln_fugacity_coefficients)
    }
    fn k_values(&self, x: &[f64], y: &[f64], t: f64, p: f64) -> Result<Vec<f64>, Error> {
        self.validate_composition(y)?;
        let sat = self.saturation_pressure(x, t, SaturationKind::Bubble)?;
        // A unique supercritical root cannot define a liquid/vapor ratio.
        if !p.is_finite() || (p - sat.pressure_pa).abs() > 2e-10 * p {
            return Err(Error::OutsideValidityDomain(
                "Pure refrigerant K is defined only at coexistence".into(),
            ));
        }
        Ok(vec![
            (sat.liquid.ln_fugacity_coefficients[0] - sat.vapor.ln_fugacity_coefficients[0]).exp(),
        ])
    }
    fn saturation_temperature_interval(&self) -> Result<[f64; 2], Error> {
        self.solver.saturation_interval()
    }
    fn saturation_pressure(
        &self,
        x: &[f64],
        t: f64,
        kind: SaturationKind,
    ) -> Result<SaturationState, Error> {
        self.validate_composition(x)?;
        self.boundary(saturation_at_temperature(self.fluid, t)?, kind)
    }
    fn saturation_temperature(
        &self,
        x: &[f64],
        p: f64,
        kind: SaturationKind,
    ) -> Result<SaturationState, Error> {
        self.validate_composition(x)?;
        self.boundary(self.solver.saturation_at_pressure(p)?, kind)
    }
    fn cubic(&self) -> Result<&CubicPackage, Error> {
        Err(Error::UnsupportedCapability(
            "Pure refrigerant uses a Helmholtz equation".into(),
        ))
    }
    fn transport(&self, _: &EquilibriumPhase) -> Result<TransportProperties, Error> {
        Err(Error::UnsupportedCapability(
            "Refrigerant transport is unavailable".into(),
        ))
    }
}
