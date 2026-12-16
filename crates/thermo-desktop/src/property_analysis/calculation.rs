use property_packages::{EquilibriumPhase, FlowsheetPackage, PhaseProperties, SaturationKind};
use thermo_types::{
    CalculationError, CaloricReference, DataMetadata, MOLAR_GAS_CONSTANT, ModelMetadata, Phase,
    ValidityStatus,
};

use crate::units::Quantity;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Calculation {
    #[default]
    Tp,
    Ph,
    Ps,
    Bubble,
    Dew,
    Transport,
    PressureScreen,
    ReactiveTp,
    ReactivePh,
}

impl Calculation {
    pub(super) fn available(package: &dyn FlowsheetPackage) -> Vec<Self> {
        let accepts = |result: Result<(), CalculationError>| {
            !matches!(result, Err(CalculationError::UnsupportedCapability(_)))
        };
        // Invalid inputs let implemented flashes reject the probe before a
        // solver runs. A domain or input error still indicates a capability.
        let tp = accepts(package.tp(&[], 0.0, 0.0).map(|_| ()));
        let saturation = accepts(package.saturation_temperature_interval().map(|_| ()));
        [
            (Self::Tp, tp),
            (
                Self::Ph,
                accepts(package.ph(&[], 0.0, f64::NAN).map(|_| ())),
            ),
            (
                Self::Ps,
                accepts(package.ps(&[], 0.0, f64::NAN).map(|_| ())),
            ),
            (Self::Bubble, saturation),
            (Self::Dew, saturation),
            (Self::Transport, tp && supports_transport(package)),
            (
                Self::PressureScreen,
                package.supports_equilibrium_co2_partial_pressure(),
            ),
            (
                Self::ReactiveTp,
                property_packages::PackageDescriptor::reactive_analysis(
                    &package
                        .component_ids()
                        .into_iter()
                        .map(str::to_owned)
                        .collect::<Vec<_>>(),
                )
                .is_some(),
            ),
        ]
        .into_iter()
        .filter_map(|(calculation, supported)| supported.then_some(calculation))
        .collect()
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Tp => "TP flash",
            Self::Ph => "PH flash",
            Self::Ps => "PS flash",
            Self::Bubble => "Bubble point",
            Self::Dew => "Dew point",
            Self::Transport => "Transport properties",
            Self::PressureScreen => "CO₂ partial pressure",
            Self::ReactiveTp | Self::ReactivePh => "Reactive equilibrium (experimental)",
        }
    }

    pub(super) fn condition(self) -> Option<(Quantity, &'static str)> {
        match self {
            Self::Tp | Self::Transport | Self::ReactiveTp | Self::PressureScreen => {
                Some((Quantity::Temperature, "Temperature"))
            }
            Self::Ph | Self::ReactivePh => Some((Quantity::MolarEnthalpy, "Molar enthalpy")),
            Self::Ps => Some((Quantity::MolarEntropy, "Molar entropy")),
            Self::Bubble | Self::Dew => None,
        }
    }

    pub(super) fn group(self) -> Self {
        if self == Self::ReactivePh {
            Self::ReactiveTp
        } else {
            self
        }
    }

    pub(super) fn is_reactive(self) -> bool {
        self.group() == Self::ReactiveTp
    }

    pub(super) fn saturation(self) -> Option<SaturationKind> {
        match self {
            Self::Bubble => Some(SaturationKind::Bubble),
            Self::Dew => Some(SaturationKind::Dew),
            _ => None,
        }
    }
}

fn supports_transport(package: &dyn FlowsheetPackage) -> bool {
    // Transport is a phase operation. A dilute vapor probe checks the method
    // and roster data independently of whether a particular flash converges.
    let count = package.component_ids().len();
    let phase = EquilibriumPhase {
        speciation: None,
        phase: Phase::Vapor,
        phase_fraction: 1.0,
        composition: vec![1.0 / count as f64; count],
        state: PhaseProperties {
            temperature_k: 300.0,
            pressure_pa: 1e5,
            compressibility: 1.0,
            molar_volume: MOLAR_GAS_CONSTANT * 300.0 / 1e5,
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
                identifier: "Transport availability probe".into(),
                implementation_version: String::new(),
                formulation: String::new(),
            },
            data: DataMetadata {
                identifier: String::new(),
                version: String::new(),
                source: String::new(),
            },
            caloric_reference: CaloricReference {
                identifier: String::new(),
                definition: String::new(),
            },
            validity: ValidityStatus::Unassessed,
            inferred_regression_interval: false,
        },
    };
    // Outside-domain values are possible even when the roster has data.
    !matches!(
        package.transport(&phase),
        Err(CalculationError::UnsupportedCapability(_) | CalculationError::MissingParameter(_))
    )
}
