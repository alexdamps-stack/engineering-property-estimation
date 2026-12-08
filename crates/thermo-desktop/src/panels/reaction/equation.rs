//! Equation input, display and elemental totals for the reaction workspace.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use flowsheet_core::ReactionDefinition;
use thermo_data::{ComponentDatabase, parse_formula};

#[derive(Clone, Copy)]
pub(super) enum Notation {
    Formula,
    Name,
    Input,
}

pub(in crate::panels) struct Chemistry {
    components: BTreeMap<String, Option<String>>,
}

impl Chemistry {
    pub(in crate::panels) fn new(ids: &[String]) -> Self {
        static DATABASE: OnceLock<Option<ComponentDatabase>> = OnceLock::new();
        let database = DATABASE.get_or_init(|| ComponentDatabase::simulation().ok());
        Self {
            components: ids
                .iter()
                .map(|id| {
                    let formula = database
                        .as_ref()
                        .and_then(|db| db.get(id).ok())
                        .filter(|component| !component.is_pseudo())
                        .map(|component| component.formula().to_owned());
                    (id.clone(), formula)
                })
                .collect(),
        }
    }

    pub(super) fn formula(&self, id: &str) -> String {
        self.components
            .get(id)
            .and_then(Option::as_deref)
            .map_or_else(|| component_name(id), display_formula)
    }

    fn resolve(&self, token: &str) -> Result<&str, String> {
        if let Some((id, _)) = self.components.get_key_value(token) {
            return Ok(id);
        }
        let formula = ascii_formula(token);
        let mut matches = self.components.iter().filter(|(id, f)| {
            id.eq_ignore_ascii_case(token)
                || component_name(id).eq_ignore_ascii_case(token)
                || f.as_deref() == Some(&formula)
        });
        match (matches.next(), matches.next()) {
            (Some((id, _)), None) => Ok(id),
            (None, _) => Err(format!("Unknown component ‘{token}’.")),
            _ => Err(format!(
                "‘{token}’ matches multiple components. Use a component ID."
            )),
        }
    }

    pub(super) fn parse(
        &self,
        text: &str,
        number: impl Fn(&str) -> Option<f64>,
    ) -> Result<ParsedEquation, String> {
        let arrows = ["->", "=", "→", "⇌"];
        let Some((left, right, arrow)) = arrows
            .into_iter()
            .find_map(|arrow| text.split_once(arrow).map(|(l, r)| (l, r, arrow)))
        else {
            return Err("Use = or -> between reactants and products.".into());
        };
        if arrows.iter().any(|a| left.contains(a) || right.contains(a)) {
            return Err("Enter one reaction arrow.".into());
        }
        let mut coefficients = Vec::new();
        let mut seen = BTreeSet::new();
        for (side, sign, label) in [(left, -1.0, "reactant"), (right, 1.0, "product")] {
            if side.trim().is_empty() {
                return Err(format!("Enter at least one {label}."));
            }
            let mut start = 0;
            for end in side.match_indices('+').map(|(i, _)| i).chain([side.len()]) {
                let term = side[start..end].trim();
                // A plus immediately after the e in a numeric prefix belongs
                // to the exponent rather than separating two components.
                if end < side.len()
                    && side[end + 1..].starts_with(|c: char| c.is_ascii_digit())
                    && let Some(mantissa) = side[start..end].trim_start().strip_suffix(['e', 'E'])
                    && !mantissa.is_empty()
                    && mantissa
                        .trim_start_matches('-')
                        .chars()
                        .all(|c| c.is_ascii_digit() || matches!(c, '.' | ','))
                {
                    continue;
                }
                start = end + 1;
                if term.is_empty() {
                    return Err(format!("Missing {label} next to +."));
                }
                let (token, coefficient) = if let Ok(id) = self.resolve(term) {
                    (id, 1.0)
                } else {
                    let length = numeric_prefix(term);
                    let (value, token) = term.split_at(length);
                    if value.is_empty() {
                        (self.resolve(term)?, 1.0)
                    } else {
                        if token.trim().is_empty() {
                            return Err(format!("Enter a component after ‘{value}’."));
                        }
                        let coefficient = number(value)
                            .filter(|v| v.is_finite() && *v > 0.0)
                            .ok_or_else(|| format!("Invalid coefficient ‘{value}’."))?;
                        (self.resolve(token.trim())?, coefficient)
                    }
                };
                if !seen.insert(token) {
                    return Err(format!("‘{token}’ appears more than once."));
                }
                coefficients.push((token.to_owned(), sign * coefficient));
            }
        }
        Ok(ParsedEquation {
            coefficients,
            reversible: matches!(arrow, "=" | "⇌"),
        })
    }

    pub(super) fn format(
        &self,
        coefficients: &[(String, f64)],
        reversible: bool,
        notation: Notation,
    ) -> String {
        let side = |sign: f64| {
            coefficients
                .iter()
                .filter(|(_, v)| v.is_finite() && *v * sign > 0.0)
                .map(|(id, value)| {
                    let term = match notation {
                        Notation::Formula => self.formula(id),
                        Notation::Name => component_name(id),
                        Notation::Input => self
                            .components
                            .get(id)
                            .and_then(Option::as_ref)
                            .filter(|formula| {
                                self.resolve(formula).is_ok_and(|resolved| resolved == id)
                            })
                            .unwrap_or(id)
                            .clone(),
                    };
                    let magnitude = value.abs();
                    if magnitude == 1.0 {
                        term
                    } else {
                        format!("{magnitude} {term}")
                    }
                })
                .collect::<Vec<_>>()
                .join(" + ")
        };
        let arrow = match (notation, reversible) {
            (Notation::Input, true) => "=",
            (Notation::Input, false) => "->",
            (_, true) => "⇌",
            (_, false) => "→",
        };
        format!("{} {arrow} {}", side(-1.0), side(1.0))
    }

    pub(in crate::panels) fn summary(&self, definition: &ReactionDefinition) -> (String, String) {
        let coefficients = definition.coefficients();
        let reversible = definition.is_reversible();
        (
            self.format(coefficients, reversible, Notation::Formula),
            self.format(coefficients, reversible, Notation::Name),
        )
    }

    pub(super) fn balance(&self, coefficients: &[(String, f64)]) -> Balance {
        let mut totals: BTreeMap<String, [f64; 2]> = BTreeMap::new();
        let mut sides = [false; 2];
        let mut seen = BTreeSet::new();
        for (id, coefficient) in coefficients {
            if !coefficient.is_finite() {
                return Balance::Problem(format!(
                    "Invalid coefficient for {}.",
                    component_name(id)
                ));
            }
            if *coefficient == 0.0 {
                continue;
            }
            if !seen.insert(id) {
                return Balance::Problem(format!("{} appears more than once.", component_name(id)));
            }
            let Some(formula) = self.components.get(id) else {
                return Balance::Problem(format!("{} is outside the package.", component_name(id)));
            };
            let Some(elements) = formula.as_deref().and_then(|f| parse_formula(f).ok()) else {
                return Balance::NotCheckable(component_name(id));
            };
            let side = usize::from(*coefficient > 0.0);
            sides[side] = true;
            for (element, count) in elements {
                let total = &mut totals.entry(element).or_default()[side];
                *total += coefficient.abs() * f64::from(count);
                if !total.is_finite() {
                    return Balance::Problem(format!(
                        "Coefficient too large for {}.",
                        component_name(id)
                    ));
                }
            }
        }
        match sides {
            [false, _] => Balance::Problem("Add a reactant.".into()),
            [_, false] => Balance::Problem("Add a product.".into()),
            _ => Balance::Totals(totals),
        }
    }
}

#[derive(Debug, PartialEq)]
pub(super) struct ParsedEquation {
    pub(super) coefficients: Vec<(String, f64)>,
    pub(super) reversible: bool,
}

pub(super) enum Balance {
    Problem(String),
    NotCheckable(String),
    Totals(BTreeMap<String, [f64; 2]>),
}

impl Balance {
    pub(super) const BALANCED: &str = "✔ Balanced";

    pub(super) fn status(&self) -> String {
        match self {
            Self::Problem(problem) => problem.clone(),
            Self::NotCheckable(_) => "Not checkable".into(),
            Self::Totals(totals) => totals
                .iter()
                .find(|(_, [left, right])| !balanced(*left, *right))
                .map_or_else(|| Self::BALANCED.into(), |(e, _)| format!("{e} unbalanced")),
        }
    }

    pub(super) fn line(&self) -> String {
        match self {
            Self::Problem(problem) => problem.clone(),
            Self::NotCheckable(name) => format!("Not checkable · {name} has no formula."),
            Self::Totals(totals) => totals
                .iter()
                .map(|(element, &[left, right])| {
                    let sign = if balanced(left, right) { "=" } else { "≠" };
                    format!("{element} {left} {sign} {right}")
                })
                .collect::<Vec<_>>()
                .join(" · "),
        }
    }
}

fn balanced(left: f64, right: f64) -> bool {
    // Same atom-balance tolerance as the reactor's stoichiometry check.
    (left - right).abs() <= (1e-9 * left + 1e-9 * right).max(1e-9)
}

pub(super) fn component_name(id: &str) -> String {
    id.replace('-', " ")
}

fn numeric_prefix(term: &str) -> usize {
    let mantissa = term
        .bytes()
        .enumerate()
        .take_while(|&(i, b)| {
            b.is_ascii_digit() || matches!(b, b'.' | b',') || (i == 0 && b == b'-')
        })
        .count();
    let remainder = &term[mantissa..];
    if mantissa > 0
        && let Some(exponent) = remainder.strip_prefix(['e', 'E'])
    {
        let digits = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
        let count = digits.bytes().take_while(u8::is_ascii_digit).count();
        if count > 0 {
            return mantissa + 1 + exponent.len() - digits.len() + count;
        }
    }
    mantissa
}

const SUBSCRIPTS: &str = "₀₁₂₃₄₅₆₇₈₉";

pub(super) fn ascii_formula(formula: &str) -> String {
    formula
        .chars()
        .map(|c| {
            SUBSCRIPTS
                .chars()
                .position(|s| s == c)
                .map_or(c, |i| char::from(b'0' + i as u8))
        })
        .collect()
}

fn display_formula(formula: &str) -> String {
    formula
        .chars()
        .map(|c| {
            c.to_digit(10)
                .and_then(|i| SUBSCRIPTS.chars().nth(i as usize))
                .unwrap_or(c)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chemistry() -> Chemistry {
        Chemistry::new(
            &[
                "carbon-monoxide",
                "water",
                "carbon-dioxide",
                "hydrogen",
                "pseudo:cut",
            ]
            .map(str::to_owned),
        )
    }

    fn number(text: &str) -> Option<f64> {
        text.replace(',', ".").parse().ok()
    }

    #[test]
    fn equations_accept_formulas_names_ids_and_coefficients() {
        let chemistry = chemistry();
        let expected = [
            ("carbon-monoxide".into(), -2.0),
            ("water".into(), -2.0),
            ("carbon-dioxide".into(), 2.0),
            ("hydrogen".into(), 2.0),
        ];
        let parsed = chemistry
            .parse("2CO+2 H₂O=2 carbon dioxide + 2e+0 Hydrogen", number)
            .unwrap();
        assert_eq!(parsed.coefficients, expected);
        assert!(parsed.reversible);
        let parsed = chemistry
            .parse("2 carbon-monoxide + 2,0 water -> 2 CO2 + 2H2", number)
            .unwrap();
        assert_eq!(parsed.coefficients, expected);
        assert!(!parsed.reversible);
        assert_eq!(
            chemistry.format(&expected, true, Notation::Formula),
            "2 CO + 2 H₂O ⇌ 2 CO₂ + 2 H₂"
        );
    }

    #[test]
    fn errors_report_the_token_or_missing_syntax() {
        let chemistry = chemistry();
        for (text, error) in [
            ("CO + Imaginary -> CO2", "Imaginary"),
            ("CO + 2Qq -> CO2", "Qq"),
            ("CO + CO -> CO2", "more than once"),
            ("CO + 0H2O -> CO2", "Invalid coefficient"),
            ("CO = CO2 -> H2", "one reaction arrow"),
            ("CO + -> CO2", "Missing reactant"),
        ] {
            assert!(
                chemistry.parse(text, number).unwrap_err().contains(error),
                "{text}"
            );
        }
    }

    #[test]
    fn balances_display_equal_different_and_unknown_totals() {
        let chemistry = chemistry();
        let balanced = chemistry.parse("CO + H2O = CO2 + H2", number).unwrap();
        let unbalanced = chemistry.parse("CO + H2O = CO2 + 2H2", number).unwrap();
        let pseudo = chemistry
            .parse("pseudo:cut + H2O = CO2 + H2", number)
            .unwrap();
        assert_eq!(
            chemistry.balance(&balanced.coefficients).line(),
            "C 1 = 1 · H 2 = 2 · O 2 = 2"
        );
        assert_eq!(
            chemistry.balance(&unbalanced.coefficients).status(),
            "H unbalanced"
        );
        assert_eq!(
            chemistry.balance(&unbalanced.coefficients).line(),
            "C 1 = 1 · H 2 ≠ 4 · O 2 = 2"
        );
        assert_eq!(
            chemistry.balance(&pseudo.coefficients).status(),
            "Not checkable"
        );
        assert_eq!(
            chemistry.balance(&pseudo.coefficients).line(),
            "Not checkable · pseudo:cut has no formula."
        );
    }
}
