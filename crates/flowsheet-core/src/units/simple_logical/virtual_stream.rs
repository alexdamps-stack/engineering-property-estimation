use super::{UnitOutput, material_exchange, numbered};
use crate::engine::{MaterialStream, empty};
use crate::unit::{PortSpec, Sign, SpecIssue, SpecProblem, check_optional};

/// Maximum number of ports in either direction on a Virtual Stream block.
pub const MAX_VIRTUAL_STREAM_PORTS: u16 = 12;

/// Selects one material inlet and produces independently scaled copies of its state.
#[derive(Debug, Clone, PartialEq)]
pub struct VirtualStreamSpec {
    /// Number of required material inlets, 1 to 12.
    pub inlets: u16,
    /// One-based source inlet number.
    pub selected_inlet: Option<u16>,
    /// One finite nonnegative multiplier per required outlet, in outlet order.
    pub outlet_factors: Vec<f64>,
}

impl Default for VirtualStreamSpec {
    fn default() -> Self {
        Self {
            inlets: 1,
            selected_inlet: Some(1),
            outlet_factors: vec![1.0],
        }
    }
}

impl VirtualStreamSpec {
    pub(super) fn issues(&self) -> Vec<SpecIssue> {
        let mut issues = Vec::new();
        if !(1..=MAX_VIRTUAL_STREAM_PORTS).contains(&self.inlets) {
            issues.push(SpecIssue {
                field: "inlets",
                problem: SpecProblem::CountOutOfRange,
            });
        }
        match self.selected_inlet {
            None => issues.push(SpecIssue {
                field: "source inlet",
                problem: SpecProblem::Missing,
            }),
            Some(n) if !(1..=self.inlets.min(MAX_VIRTUAL_STREAM_PORTS)).contains(&n) => {
                issues.push(SpecIssue {
                    field: "source inlet",
                    problem: SpecProblem::CountOutOfRange,
                });
            }
            Some(_) => {}
        }
        let max_outlets = usize::from(MAX_VIRTUAL_STREAM_PORTS);
        if !(1..=max_outlets).contains(&self.outlet_factors.len()) {
            issues.push(SpecIssue {
                field: "outlets",
                problem: SpecProblem::CountOutOfRange,
            });
        }
        for &factor in self.outlet_factors.iter().take(max_outlets) {
            check_optional(
                &mut issues,
                "outlet flow factor",
                Some(factor),
                Sign::NonNegative,
            );
        }
        issues
    }

    pub(super) fn ports(&self) -> Vec<PortSpec> {
        let outlets = self
            .outlet_factors
            .len()
            .min(usize::from(MAX_VIRTUAL_STREAM_PORTS));
        numbered(
            PortSpec::inlet("in"),
            self.inlets.min(MAX_VIRTUAL_STREAM_PORTS),
        )
        .chain(numbered(PortSpec::outlet("out"), outlets as u16))
        .collect()
    }

    pub(super) fn calculate(
        &self,
        inlets: &[MaterialStream],
        component_count: usize,
    ) -> Result<UnitOutput, String> {
        let source = self
            .selected_inlet
            .and_then(|n| n.checked_sub(1))
            .map(usize::from)
            .ok_or("select a source inlet")?;
        let selected = inlets.get(source).ok_or("source inlet is out of range")?;
        let outlets: Vec<_> = self
            .outlet_factors
            .iter()
            .map(|&factor| {
                if factor == 0.0 {
                    empty()
                } else {
                    MaterialStream {
                        particles: Vec::new(),
                        molar_flow_mol_s: selected.molar_flow_mol_s * factor,
                        state: selected.state.clone(),
                    }
                }
            })
            .collect();
        // Compare the copies with their source first, then debit each other
        // inlet at its own state. Use actual outlet flows so empty copies
        // contribute zero even if the sum of factors would overflow.
        let removed = inlets
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != source)
            .map(|(_, inlet)| (inlet, -1.0));
        let exchange = material_exchange(
            std::iter::once((selected, -1.0))
                .chain(outlets.iter().map(|outlet| (outlet, 1.0)))
                .chain(removed),
            component_count,
        );
        Ok(UnitOutput {
            material_exchange: Some(exchange),
            ..UnitOutput::new(outlets, 0.0, vec![])
        })
    }
}
