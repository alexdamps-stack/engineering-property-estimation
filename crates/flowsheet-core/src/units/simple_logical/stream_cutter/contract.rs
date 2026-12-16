use property_packages::{EquilibriumState, FlowsheetPackage, StreamCutterModel};
use thermo_models::CubicVariant::{PengRobinson, PengRobinsonBostonMathias, SoaveRedlichKwong};
use thermo_types::{CaloricReference, Diagnostic, DiagnosticSeverity, Phase};

use super::{CalcContext, MaterialStream, check_mass_closure};
use crate::engine::{Balance, balance, empty};

use StreamCutterModel::{Cubic, NrtlIdealGas};

/// Constant pure-component enthalpy offsets (destination minus source).
/// Only independently qualified offsets may be declared in a contract row.
struct ReferenceOffset {
    source: (&'static str, &'static str),
    destination: (&'static str, &'static str),
    components: &'static [(&'static str, f64)],
    evidence: &'static str,
}

type AppliedOffset = (f64, &'static str);

// Each symmetric row is covered by independently generated Clapeyron cases.
// None requires a shared reference and preserves molar enthalpy exactly.
type ContractSpec = (
    (StreamCutterModel, StreamCutterModel),
    Option<ReferenceOffset>,
);
const CUTTER_CONTRACTS: &[ContractSpec] = &[
    (
        (Cubic(PengRobinson), Cubic(PengRobinsonBostonMathias)),
        None,
    ),
    ((Cubic(PengRobinson), Cubic(SoaveRedlichKwong)), None),
    (
        (Cubic(PengRobinsonBostonMathias), Cubic(SoaveRedlichKwong)),
        None,
    ),
    ((Cubic(PengRobinson), NrtlIdealGas), None),
];

const SRK_COMPONENTS: &[&str] = &["methane", "ethane", "propane"];

#[derive(Clone, Copy)]
enum Domain {
    PrVariants,
    LightHydrocarbons,
    MethanolWater,
}

pub(super) struct CutterContract<'a> {
    source_ids: Vec<&'a str>,
    target_to_source: Vec<Option<usize>>,
    source_to_target: Vec<Option<usize>>,
    source_reference: CaloricReference,
    target_reference: CaloricReference,
    offset: Option<(&'static ReferenceOffset, f64)>,
    domain: Domain,
}

impl<'a> CutterContract<'a> {
    pub(super) fn check(
        source: &'a dyn FlowsheetPackage,
        target: &'a dyn FlowsheetPackage,
    ) -> Result<Self, &'static str> {
        let unsupported = "missing stream cutter compatibility contract for these package models and component data";
        let (a, ar) = source.stream_cutter_model().ok_or(unsupported)?;
        let (b, br) = target.stream_cutter_model().ok_or(unsupported)?;
        let ((first, _), declared_offset) = CUTTER_CONTRACTS
            .iter()
            .find(|(pair, _)| *pair == (a, b) || *pair == (b, a))
            .ok_or(unsupported)?;
        let forward = a == *first;
        let matches = |reference: &CaloricReference, (id, definition): (&str, &str)| {
            reference.identifier == id && reference.definition == definition
        };
        let offset = match declared_offset {
            None if ar == br => None,
            Some(offset)
                if forward && matches(&ar, offset.source) && matches(&br, offset.destination) =>
            {
                Some((offset, 1.0))
            }
            Some(offset)
                if !forward && matches(&ar, offset.destination) && matches(&br, offset.source) =>
            {
                Some((offset, -1.0))
            }
            _ => {
                return Err(
                    "incompatible caloric references at stream cutter (no qualified enthalpy offset)",
                );
            }
        };
        let source_ids = source.component_ids();
        let target_ids = target.component_ids();
        let target_to_source: Vec<_> = target_ids
            .iter()
            .map(|id| source_ids.iter().position(|source_id| source_id == id))
            .collect();
        let source_to_target: Vec<_> = source_ids
            .iter()
            .map(|id| target_ids.iter().position(|target_id| target_id == id))
            .collect();
        let pair_has = |model| a == model || b == model;
        let domain = if pair_has(NrtlIdealGas) {
            Domain::MethanolWater
        } else if pair_has(Cubic(SoaveRedlichKwong)) {
            Domain::LightHydrocarbons
        } else {
            Domain::PrVariants
        };
        if matches!(domain, Domain::MethanolWater) {
            let qualified = |ids: &[&str]| {
                ids.len() == 2 && ids.contains(&"methanol") && ids.contains(&"water")
            };
            if !qualified(&source_ids) || !qualified(&target_ids) {
                return Err("PR and NRTL-IG require methanol and water in both packages");
            }
            let cubic = if a == NrtlIdealGas { target } else { source };
            if cubic
                .stream_cutter_interactions()
                .is_none_or(|(matrix, _)| matrix.iter().flatten().any(|&value| value != 0.0))
            {
                return Err("PR and NRTL-IG require zero PR binary interactions");
            }
        } else {
            let err = "stream cutter packages require identical interaction matrices and sources for shared components";
            let (ak, asrc) = source.stream_cutter_interactions().ok_or(err)?;
            let (bk, bsrc) = target.stream_cutter_interactions().ok_or(err)?;
            if asrc != bsrc {
                return Err(err);
            }
            if matches!(domain, Domain::LightHydrocarbons)
                && !SRK_COMPONENTS
                    .iter()
                    .any(|id| source_ids.contains(id) && target_ids.contains(id))
            {
                return Err(
                    "SRK stream transfer requires at least one shared component among methane, ethane and propane",
                );
            }
            for (i, ti) in source_to_target.iter().enumerate() {
                for (j, tj) in source_to_target.iter().enumerate() {
                    if let (Some(ti), Some(tj)) = (ti, tj)
                        && ak.get(i).and_then(|row| row.get(j))
                            != bk.get(*ti).and_then(|row| row.get(*tj))
                    {
                        return Err(err);
                    }
                }
            }
        }
        Ok(Self {
            source_ids,
            target_to_source,
            source_to_target,
            source_reference: ar,
            target_reference: br,
            offset,
            domain,
        })
    }

    fn check_state(
        &self,
        state: &EquilibriumState,
        reference: &CaloricReference,
    ) -> Result<(), String> {
        if state.phases.is_empty()
            || state
                .phases
                .iter()
                .any(|p| p.state.caloric_reference != *reference)
        {
            return Err("stream cutter state has an incompatible caloric reference".into());
        }
        if state
            .phases
            .iter()
            .filter(|p| p.phase == Phase::Liquid && p.phase_fraction > 0.0)
            .count()
            > 1
        {
            return Err("stream cutter does not support multiple liquid phases".into());
        }
        if matches!(self.domain, Domain::MethanolWater)
            && (state.pressure_pa != 100_000.0
                || !(275.0..=425.0).contains(&state.temperature_k)
                || state
                    .mole_fractions
                    .iter()
                    .any(|x| !(0.1 - 1e-14..=0.9 + 1e-14).contains(x)))
        {
            return Err("PR and NRTL-IG stream transfer requires 1 bar, 275 to 425 K and 10 to 90 mol% methanol".into());
        }
        if matches!(self.domain, Domain::LightHydrocarbons)
            && (!(1e6..=5e6).contains(&state.pressure_pa)
                || !(235.0..=435.0).contains(&state.temperature_k))
        {
            return Err("SRK stream transfer requires 10 to 50 bar and 235 to 435 K".into());
        }
        Ok(())
    }

    fn inlet_on_destination_basis(
        &self,
        inlet: &MaterialStream,
    ) -> Result<(MaterialStream, Option<AppliedOffset>), String> {
        if inlet.has_flowing_particles() {
            return Err(
                "unsupported particle or retained-liquid input; this unit requires free fluid only"
                    .into(),
            );
        }
        if inlet.molar_flow_mol_s == 0.0 {
            return Ok((empty(), None));
        }
        let state = inlet
            .state
            .as_ref()
            .ok_or("stream cutter inlet has flow but no state")?;
        self.check_state(state, &self.source_reference)?;
        if state.mole_fractions.len() != self.source_ids.len() {
            return Err("stream cutter inlet composition does not match the source package".into());
        }
        for (i, destination) in self.source_to_target.iter().enumerate() {
            if state.mole_fractions[i] == 0.0 {
                continue;
            }
            if destination.is_none() {
                return Err(format!(
                    "stream cutter specification: flowing component {} is missing from the destination package",
                    self.source_ids[i]
                ));
            }
            if matches!(self.domain, Domain::LightHydrocarbons)
                && !SRK_COMPONENTS.contains(&self.source_ids[i])
            {
                return Err(format!(
                    "SRK stream transfer does not cover flowing component {}",
                    self.source_ids[i]
                ));
            }
        }
        let fractions: Vec<_> = self
            .target_to_source
            .iter()
            .map(|source| source.map_or(0.0, |i| state.mole_fractions[i]))
            .collect();
        let mut audited = inlet.clone();
        let audit_state = audited.state.as_mut().expect("flowing inlet");
        let offset = self
            .offset
            .map(|(offset, sign)| {
                offset
                    .mixture_offset(&self.source_ids, &state.mole_fractions)
                    .map(|shift| (sign * shift, offset.evidence))
            })
            .transpose()?;
        if let Some((shift, _)) = offset {
            for phase in &mut audit_state.phases {
                phase.state.enthalpy += shift;
            }
        }
        // The audit copy supplies extensive quantities on the target basis
        // and is never stored or used as a thermodynamic state.
        audit_state.mole_fractions = fractions;
        Ok((audited, offset))
    }

    pub(super) fn transfer(
        self,
        inlet: &MaterialStream,
        ctx: &CalcContext,
    ) -> Result<(MaterialStream, Balance), String> {
        let (audited, offset) = self.inlet_on_destination_basis(inlet)?;
        let outlet = if let Some(state) = audited.state.as_ref() {
            let mut converted =
                ctx.ph(&state.mole_fractions, state.pressure_pa, state.enthalpy())?;
            self.check_state(&converted, &self.target_reference)?;
            if let Some((shift, evidence)) = offset {
                converted.diagnostics.push(Diagnostic {
                    code: "STREAM-CUTTER-REFERENCE".into(),
                    severity: DiagnosticSeverity::Information,
                    message: format!(
                        "Applied a caloric reference offset of {shift} J/mol ({evidence})."
                    ),
                });
            }
            if converted.pressure_pa != state.pressure_pa {
                return Err(
                    "stream cutter destination flash did not preserve inlet pressure".into(),
                );
            }
            MaterialStream {
                particles: Vec::new(),
                molar_flow_mol_s: inlet.molar_flow_mol_s,
                state: Some(converted),
            }
        } else {
            empty()
        };
        let closure = self.balance_on_destination_basis(&audited, &outlet)?;
        Ok((outlet, closure))
    }

    pub(super) fn audit_closure(
        &self,
        inlet: &MaterialStream,
        outlet: &MaterialStream,
    ) -> Result<Balance, String> {
        let (audited, _) = self.inlet_on_destination_basis(inlet)?;
        if let Some(state) = &outlet.state {
            self.check_state(state, &self.target_reference)?;
        }
        self.balance_on_destination_basis(&audited, outlet)
    }

    fn balance_on_destination_basis(
        &self,
        audited_inlet: &MaterialStream,
        outlet: &MaterialStream,
    ) -> Result<Balance, String> {
        check_mass_closure(audited_inlet, outlet)?;
        balance(
            std::slice::from_ref(audited_inlet),
            std::slice::from_ref(outlet),
            0.0,
            0.0,
            None,
            self.target_to_source.len(),
            None,
        )
    }
}

impl ReferenceOffset {
    fn mixture_offset(&self, ids: &[&str], fractions: &[f64]) -> Result<f64, String> {
        ids.iter()
            .zip(fractions)
            .filter(|(_, x)| **x != 0.0)
            .try_fold(0.0, |sum, (id, x)| {
                let offset = self
                    .components
                    .iter()
                    .find(|(component, _)| component == id)
                    .map(|(_, offset)| *offset)
                    .filter(|offset| offset.is_finite())
                    .ok_or_else(|| {
                        format!("no qualified caloric reference offset for flowing component {id}")
                    })?;
                Ok(sum + x * offset)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_offset_uses_only_flowing_components_in_canonical_order() {
        // Check the transformation arithmetic without claiming a new package contract.
        let offset = ReferenceOffset {
            source: ("test-source", "Test source reference"),
            destination: ("test-destination", "Test destination reference"),
            components: &[("methane", 10.0), ("propane", -20.0)],
            evidence: "synthetic arithmetic check",
        };
        assert_eq!(
            offset.mixture_offset(&["propane", "methane", "water"], &[0.25, 0.75, 0.0]),
            Ok(2.5)
        );
        assert!(
            offset
                .mixture_offset(&["propane", "methane", "water"], &[0.25, 0.74, 0.01])
                .is_err()
        );
    }
}
