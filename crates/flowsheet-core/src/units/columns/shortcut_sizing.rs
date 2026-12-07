//! Preliminary tray count and shell height for a solved shortcut column.
//! See `docs/a17-columns-shortcut-sizing.md` for the engineering basis.

use serde::{Deserialize, Serialize};

use crate::unit::{Sign, check_optional};

use super::ShortcutCondenser;

/// User-entered design basis. Each value is required when the screen is enabled.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ShortcutTraySizingSpec {
    /// Overall efficiency of the internal tray stack, as a fraction in (0, 1].
    pub overall_tray_efficiency: Option<f64>,
    /// Tray deck-to-deck spacing, m.
    pub tray_spacing_m: Option<f64>,
    /// Top tray deck to upper tangent line, m.
    pub top_allowance_m: Option<f64>,
    /// Lower tangent line to bottom tray deck, m.
    pub bottom_allowance_m: Option<f64>,
    /// Extra height within the stack beyond uniform spacing, m.
    pub extra_stack_allowance_m: Option<f64>,
}

/// FEL-1/FEL-2 geometry estimate for the internal tray stack and straight shell.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShortcutTraySizingEstimate {
    /// Equilibrium stages assigned to the tray stack, before rounding.
    pub internal_theoretical_stages: f64,
    /// Estimated number of physical trays in the shell.
    pub actual_trays: u32,
    /// Bottom tray deck to top tray deck, including the extra stack allowance, m.
    pub tray_stack_height_m: f64,
    /// Lower to upper shell tangent line, excluding heads and skirt, m.
    pub tangent_to_tangent_m: f64,
}

/// Outcome of an enabled sizing screen. An unavailable estimate leaves the
/// shortcut process result and balances usable.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShortcutTraySizing {
    Estimated(ShortcutTraySizingEstimate),
    Unavailable(Vec<String>),
}

impl ShortcutTraySizingSpec {
    /// Supplied numeric inputs, for project finiteness checks.
    pub fn numbers(&self) -> impl Iterator<Item = f64> {
        [
            self.overall_tray_efficiency,
            self.tray_spacing_m,
            self.top_allowance_m,
            self.bottom_allowance_m,
            self.extra_stack_allowance_m,
        ]
        .into_iter()
        .flatten()
    }

    pub(super) fn estimate(
        &self,
        theoretical_stages: f64,
        condenser: ShortcutCondenser,
    ) -> ShortcutTraySizing {
        let mut issues = Vec::new();
        for (field, value, sign) in [
            (
                "Overall tray efficiency",
                self.overall_tray_efficiency,
                Sign::Efficiency,
            ),
            ("Tray spacing", self.tray_spacing_m, Sign::Positive),
            ("Top allowance", self.top_allowance_m, Sign::NonNegative),
            (
                "Bottom allowance",
                self.bottom_allowance_m,
                Sign::NonNegative,
            ),
            (
                "Extra tray stack allowance",
                self.extra_stack_allowance_m,
                Sign::NonNegative,
            ),
        ] {
            check_optional(&mut issues, field, value, sign);
        }
        if !issues.is_empty() {
            return ShortcutTraySizing::Unavailable(
                issues
                    .iter()
                    .map(|issue| format!("{} {}.", issue.field, issue.problem))
                    .collect(),
            );
        }

        // The FUG result already counts the partial reboiler and any partial
        // condenser as equilibrium stages. Neither belongs in the tray stack.
        let end_stages = match condenser {
            ShortcutCondenser::Total => 1.0,
            ShortcutCondenser::Partial => 2.0,
        };
        let internal_theoretical_stages = theoretical_stages - end_stages;
        if !internal_theoretical_stages.is_finite() || internal_theoretical_stages <= 0.0 {
            return ShortcutTraySizing::Unavailable(vec![
                "Tray sizing requires a positive internal equilibrium stage count after removing the end stages."
                    .into(),
            ]);
        }
        let trays = (internal_theoretical_stages / self.overall_tray_efficiency.unwrap()).ceil();
        if trays > f64::from(u32::MAX) {
            return ShortcutTraySizing::Unavailable(vec![
                "The stage count and efficiency give a tray count outside the supported numeric range."
                    .into(),
            ]);
        }
        let actual_trays = trays as u32;
        let extra_stack_allowance_m = self.extra_stack_allowance_m.unwrap();
        if actual_trays == 1 && extra_stack_allowance_m > 0.0 {
            return ShortcutTraySizing::Unavailable(vec![
                "Extra tray stack allowance requires at least two actual trays.".into(),
            ]);
        }
        let tray_stack_height_m =
            f64::from(actual_trays - 1) * self.tray_spacing_m.unwrap() + extra_stack_allowance_m;
        let tangent_to_tangent_m =
            tray_stack_height_m + self.top_allowance_m.unwrap() + self.bottom_allowance_m.unwrap();
        if !tangent_to_tangent_m.is_finite() || tangent_to_tangent_m <= 0.0 {
            return ShortcutTraySizing::Unavailable(vec![
                "The tray spacing and allowances must give a positive finite tangent-to-tangent height."
                    .into(),
            ]);
        }
        ShortcutTraySizing::Estimated(ShortcutTraySizingEstimate {
            internal_theoretical_stages,
            actual_trays,
            tray_stack_height_m,
            tangent_to_tangent_m,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn basis() -> ShortcutTraySizingSpec {
        ShortcutTraySizingSpec {
            overall_tray_efficiency: Some(0.5),
            tray_spacing_m: Some(0.5),
            top_allowance_m: Some(1.0),
            bottom_allowance_m: Some(1.5),
            extra_stack_allowance_m: Some(0.25),
        }
    }

    #[test]
    fn shortcut_tray_sizing_removes_only_equilibrium_end_stages_and_rounds_up() {
        for (condenser, internal_stages, actual_trays, stack_height, shell_height) in [
            (ShortcutCondenser::Total, 10.25, 21, 10.25, 12.75),
            (ShortcutCondenser::Partial, 9.25, 19, 9.25, 11.75),
        ] {
            assert_eq!(
                basis().estimate(11.25, condenser),
                ShortcutTraySizing::Estimated(ShortcutTraySizingEstimate {
                    internal_theoretical_stages: internal_stages,
                    actual_trays,
                    tray_stack_height_m: stack_height,
                    tangent_to_tangent_m: shell_height,
                }),
            );
        }
    }

    #[test]
    fn shortcut_tray_sizing_single_tray_has_no_deck_spacing() {
        let basis = ShortcutTraySizingSpec {
            overall_tray_efficiency: Some(1.0),
            extra_stack_allowance_m: Some(0.0),
            ..basis()
        };
        assert_eq!(
            basis.estimate(2.0, ShortcutCondenser::Total),
            ShortcutTraySizing::Estimated(ShortcutTraySizingEstimate {
                internal_theoretical_stages: 1.0,
                actual_trays: 1,
                tray_stack_height_m: 0.0,
                tangent_to_tangent_m: 2.5,
            }),
        );
    }

    #[test]
    fn shortcut_tray_sizing_diagnoses_missing_invalid_and_out_of_range_data() {
        let invalid = ShortcutTraySizingSpec {
            overall_tray_efficiency: Some(1.1),
            tray_spacing_m: Some(0.0),
            top_allowance_m: None,
            bottom_allowance_m: Some(-1.0),
            extra_stack_allowance_m: Some(f64::NAN),
        };
        assert_eq!(
            invalid.estimate(11.25, ShortcutCondenser::Total),
            ShortcutTraySizing::Unavailable(vec![
                "Overall tray efficiency must be greater than 0 and at most 1.".into(),
                "Tray spacing must be positive.".into(),
                "Top allowance is missing.".into(),
                "Bottom allowance must not be negative.".into(),
                "Extra tray stack allowance is not a finite number.".into(),
            ]),
        );
        for (basis, stages, diagnostic) in [
            (basis(), 2.0, "positive internal equilibrium stage count"),
            (basis(), 2.5, "requires at least two actual trays"),
            (basis(), f64::MAX, "outside the supported numeric range"),
            (
                ShortcutTraySizingSpec {
                    tray_spacing_m: Some(f64::MAX),
                    ..basis()
                },
                11.25,
                "positive finite tangent-to-tangent height",
            ),
        ] {
            let ShortcutTraySizing::Unavailable(issues) =
                basis.estimate(stages, ShortcutCondenser::Partial)
            else {
                panic!("expected sizing to be unavailable");
            };
            assert_eq!(issues.len(), 1);
            assert!(issues[0].contains(diagnostic), "{issues:?}");
        }
    }
}
