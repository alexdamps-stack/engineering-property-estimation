//! Native, expression-driven User unit modes.

use std::collections::BTreeMap;

use crate::{MaterialStream, SpecIssue, SpecProblem, UnitSpec};

use super::{
    CellAddress, SetQuantity, SetTarget, SimpleLogicalSpec, SpreadsheetCell, SpreadsheetSpec,
};
use crate::units::{CalcContext, UnitOutput};

/// Selects the calculation and port model of a User unit.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum UserUnitSpec {
    #[default]
    Unconfigured,
    Custom(CustomUnitSpec),
    Calculator(CalculatorSpec),
}

impl UserUnitSpec {
    pub(super) fn issues(&self) -> Vec<SpecIssue> {
        let missing = match self {
            Self::Unconfigured => "operating mode",
            Self::Custom(spec) => match spec.thermal {
                CustomThermal::Adiabatic
                | CustomThermal::OutletTemperature(Some(_))
                | CustomThermal::Duty(Some(_)) => return vec![],
                CustomThermal::OutletTemperature(None) => "outlet temperature cell",
                CustomThermal::Duty(None) => "duty cell",
            },
            Self::Calculator(spec) if spec.outputs.is_empty() => "calculator output mapping",
            Self::Calculator(_) => return vec![],
        };
        vec![SpecIssue {
            field: missing,
            problem: SpecProblem::Missing,
        }]
    }
}

/// Custom Unit's mutually exclusive thermal output mappings.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CustomThermal {
    #[default]
    Adiabatic,
    /// TP flash with a mapped outlet temperature in K.
    OutletTemperature(Option<CellAddress>),
    /// PH flash with a mapped signed duty in W, positive into the unit.
    Duty(Option<CellAddress>),
}

/// One material inlet, one outlet, and an optional reporting duty port.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CustomUnitSpec {
    /// Formula and number cells, and material cells bound to the local inlet.
    /// Local inlet cells use `Material { stream: None, .. }`.
    pub sheet: SpreadsheetSpec,
    /// Mapped absolute pressure in Pa, or use the inlet pressure.
    pub outlet_pressure: Option<CellAddress>,
    pub thermal: CustomThermal,
}

impl CustomUnitSpec {
    pub(super) fn calculate(
        &self,
        inlet: &MaterialStream,
        ctx: &CalcContext<'_>,
    ) -> Result<UnitOutput, String> {
        if self.sheet.cells.values().any(|cell| {
            !matches!(
                cell,
                SpreadsheetCell::Formula(_)
                    | SpreadsheetCell::Number(_)
                    | SpreadsheetCell::Material { stream: None, .. }
            )
        }) {
            return Err(
                "Custom Unit cells may only use numbers, formulas and local inlet properties"
                    .into(),
            );
        }
        let values = self.sheet.evaluate_inlet(inlet);
        let output = |address: CellAddress, quantity: SetQuantity| {
            if let Some(actual) = self
                .sheet
                .cells
                .get(&address)
                .and_then(SpreadsheetCell::quantity)
                && actual != quantity
            {
                return Err(format!(
                    "{address}: expected {}, found {}",
                    quantity.label(),
                    actual.label()
                ));
            }
            values
                .get(&address)
                .copied()
                .ok_or_else(|| format!("{address}: expected a numeric cell"))?
                .map_err(|error| format!("{address}: {error}"))
        };
        let pressure = self
            .outlet_pressure
            .map(|address| output(address, SetQuantity::Pressure))
            .transpose()?;
        if pressure.is_some_and(|p| p <= 0.0) {
            return Err("outlet pressure must be positive".into());
        }
        let temperature = match self.thermal {
            CustomThermal::OutletTemperature(address) => {
                let temperature = output(
                    address.ok_or("choose an outlet temperature cell")?,
                    SetQuantity::Temperature,
                )?;
                if temperature <= 0.0 {
                    return Err("outlet temperature must be positive".into());
                }
                Some(temperature)
            }
            _ => None,
        };
        let mut duty_w = match self.thermal {
            CustomThermal::Duty(address) => {
                output(address.ok_or("choose a duty cell")?, SetQuantity::Power)?
            }
            _ => 0.0,
        };
        let flow = inlet.molar_flow_mol_s;
        if flow == 0.0 {
            if duty_w != 0.0 {
                return Err("a zero-flow inlet cannot take nonzero duty".into());
            }
            return Ok(UnitOutput::new(
                vec![crate::engine::empty()],
                0.0,
                vec!["Zero material flow. No outlet state was calculated.".into()],
            ));
        }
        let state = inlet
            .state
            .as_ref()
            .ok_or("flowing inlet has no thermodynamic state")?;
        let pressure = pressure.unwrap_or(state.pressure_pa);
        let fractions = &state.mole_fractions;
        let outlet = if let Some(temperature) = temperature {
            let outlet = ctx.tp(fractions, temperature, pressure)?;
            duty_w = flow * (outlet.enthalpy() - state.enthalpy());
            outlet
        } else if duty_w == 0.0 && pressure == state.pressure_pa {
            state.clone()
        } else {
            ctx.ph(fractions, pressure, state.enthalpy() + duty_w / flow)?
        };
        Ok(UnitOutput::new(
            vec![MaterialStream {
                particles: Vec::new(),
                molar_flow_mol_s: flow,
                state: Some(outlet),
            }],
            duty_w,
            vec![],
        ))
    }
}

/// Portless Calculator. Formula outputs own the selected writable specs for
/// a solve pass, using the target's SI units.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CalculatorSpec {
    pub sheet: SpreadsheetSpec,
    pub outputs: BTreeMap<CellAddress, SetTarget>,
}

impl CalculatorSpec {
    pub fn of(spec: &UnitSpec) -> Option<&Self> {
        match spec {
            UnitSpec::SimpleLogical(SimpleLogicalSpec::UserUnit(UserUnitSpec::Calculator(
                spec,
            ))) => Some(spec),
            _ => None,
        }
    }
}
