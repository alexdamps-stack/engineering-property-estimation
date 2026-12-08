//! Named SI expressions and small, local steady-state equation systems.

use std::collections::BTreeMap;

use crate::MaterialStream;
use crate::numerics::solve_dense;
use crate::units::{CalcContext, UnitOutput};

use super::arithmetic::{Op, Parser, finite, run};
use super::user_unit::calculate_outlet;
use super::{CellError, MaterialCellProperty as Property};

const INLETS: [(&str, Property); 5] = [
    ("T_in", Property::Temperature),
    ("p_in", Property::Pressure),
    ("n_in", Property::MolarFlow),
    ("m_in", Property::MassFlow),
    ("h_in", Property::MolarEnthalpy),
];
const MAX_UNKNOWNS: usize = 12;
const MAX_ITERATIONS: usize = 40;
const RESIDUAL_TOLERANCE: f64 = 1e-9;

/// One material inlet and outlet, with pressure and thermal outputs expressed
/// in terms of inlet properties and named model variables.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EquationModelSpec {
    pub source: String,
}

impl EquationModelSpec {
    pub const MAX_SOURCE_BYTES: usize = 8 * 1024;
    /// Maximum number of nonempty statements, excluding comments.
    pub const MAX_STATEMENTS: usize = 48;

    pub(super) fn valid_identifier(name: &str) -> bool {
        name.len() <= 32
            && name.starts_with(|c: char| c.is_ascii_alphabetic())
            && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
    }

    /// Validate the text and degrees of freedom without a flowsheet solve.
    pub fn validate(&self) -> Result<(), String> {
        Model::compile(&self.source).map(|_| ())
    }

    pub(super) fn calculate(
        &self,
        inlet: &MaterialStream,
        ctx: &CalcContext<'_>,
    ) -> Result<UnitOutput, String> {
        let model = Model::compile(&self.source)?;
        let values = model.solve(inlet)?;
        let output = |name| model.names.get(name).and_then(|&slot| values[slot]);
        let mut result = calculate_outlet(
            inlet,
            ctx,
            output("p_out"),
            output("T_out"),
            output("Q").unwrap_or(0.0),
        )?;
        result.equation_values = Some(
            model
                .names
                .into_iter()
                .filter(|&(_, slot)| slot >= INLETS.len())
                .map(|(name, slot)| (name.to_owned(), values[slot].expect("solved declaration")))
                .collect(),
        );
        Ok(result)
    }
}

type Expression = Vec<Op<usize>>;

enum Binding {
    Inlet(Property),
    Parameter(f64),
    Unknown(usize),
    Definition(usize, Expression),
}

struct Equation {
    line: usize,
    left: Expression,
    right: Expression,
    depends_on: u16,
}

#[derive(Default)]
struct Model<'a> {
    names: BTreeMap<&'a str, usize>,
    bindings: Vec<Binding>,
    dependencies: Vec<u16>,
    guesses: Vec<f64>,
    equations: Vec<Equation>,
}

impl<'a> Model<'a> {
    fn compile(source: &'a str) -> Result<Self, String> {
        if source.len() > EquationModelSpec::MAX_SOURCE_BYTES {
            return Err(format!(
                "Model exceeds {} bytes",
                EquationModelSpec::MAX_SOURCE_BYTES
            ));
        }
        let mut model = Self::default();
        for (name, property) in INLETS {
            model.bind(name, Binding::Inlet(property), 0);
        }
        let statements = source.lines().enumerate().filter_map(|(index, text)| {
            let code = text.split('#').next()?.trim();
            (!code.is_empty()).then_some((index + 1, code))
        });
        for (count, (line, code)) in statements.enumerate() {
            if count == EquationModelSpec::MAX_STATEMENTS {
                return Err(format!(
                    "Model exceeds {} statements",
                    EquationModelSpec::MAX_STATEMENTS
                ));
            }
            model.statement(line, code)?;
        }
        let unknowns = model.guesses.len();
        let equations = model.equations.len();
        if equations != unknowns {
            return Err(format!(
                "Expected one equation per unknown. Found {equations} equations and {unknowns} unknowns."
            ));
        }
        let mut paired = vec![None; unknowns];
        for index in 0..equations {
            let mut visited = 0;
            if !match_equation(index, &model.equations, &mut paired, &mut visited) {
                return Err(format!(
                    "Line {}: equations do not independently cover all unknowns",
                    model.equations[index].line
                ));
            }
        }
        if model.names.contains_key("T_out") && model.names.contains_key("Q") {
            return Err("Specify either T_out or Q as the thermal output.".into());
        }
        if !["p_out", "T_out", "Q"]
            .iter()
            .any(|name| model.names.contains_key(name))
        {
            return Err("Define at least one outlet quantity (p_out, T_out or Q).".into());
        }
        Ok(model)
    }

    fn bind(&mut self, name: &'a str, binding: Binding, dependencies: u16) {
        self.names.insert(name, self.bindings.len());
        self.bindings.push(binding);
        self.dependencies.push(dependencies);
    }

    fn statement(&mut self, line: usize, code: &'a str) -> Result<(), String> {
        let at = |message: &str| format!("Line {line}: {message}");
        let (kind, body) = code
            .split_once(char::is_whitespace)
            .ok_or_else(|| at("expected param, let, unknown or eq followed by a statement"))?;
        let (left, right) = body
            .split_once('=')
            .filter(|(_, right)| !right.contains('='))
            .ok_or_else(|| at("expected a single '='"))?;
        let left = left.trim();
        let right = right.trim();
        if kind == "eq" {
            let left = self.expression(line, left)?;
            let right = self.expression(line, right)?;
            let depends_on = self.dependencies(&left) | self.dependencies(&right);
            self.equations.push(Equation {
                line,
                left,
                right,
                depends_on,
            });
            return Ok(());
        }
        if !EquationModelSpec::valid_identifier(left) {
            return Err(at(
                "use a name of up to 32 ASCII letters, digits or underscores, starting with a letter",
            ));
        }
        if self.names.contains_key(left) || matches!(left, "abs" | "exp" | "ln" | "sqrt") {
            return Err(at(&format!("'{left}' is already defined or reserved")));
        }
        let literal = || {
            right
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite())
                .ok_or_else(|| at("expected a finite SI number"))
        };
        let (binding, dependencies) = match kind {
            "param" => (Binding::Parameter(literal()?), 0),
            "let" => {
                let expression = self.expression(line, right)?;
                let dependencies = self.dependencies(&expression);
                (Binding::Definition(line, expression), dependencies)
            }
            "unknown" => {
                let index = self.guesses.len();
                if index == MAX_UNKNOWNS {
                    return Err(at(&format!(
                        "at most {MAX_UNKNOWNS} unknowns are supported"
                    )));
                }
                self.guesses.push(literal()?);
                (Binding::Unknown(index), 1 << index)
            }
            _ => return Err(at("expected param, let, unknown or eq")),
        };
        self.bind(left, binding, dependencies);
        Ok(())
    }

    fn expression(&self, line: usize, text: &str) -> Result<Expression, String> {
        let mut missing = None;
        Parser::parse(text, true, |name| {
            self.names.get(name).copied().ok_or_else(|| {
                missing = Some(name);
                CellError::InvalidFormula
            })
        })
        .map_err(|error| match missing {
            Some(name) => format!("Line {line}: '{name}' must be declared before use"),
            None => format!("Line {line}: {error}"),
        })
    }

    fn dependencies(&self, expression: &Expression) -> u16 {
        expression.iter().fold(0, |mask, op| match *op {
            Op::Reference(slot) => mask | self.dependencies[slot],
            _ => mask,
        })
    }

    fn values(&self, inputs: &[Option<f64>], unknowns: &[f64]) -> Result<Vec<Option<f64>>, String> {
        let mut values = inputs.to_vec();
        for binding in self.bindings.iter().skip(INLETS.len()) {
            let value = match binding {
                Binding::Inlet(_) => unreachable!("inlets precede model declarations"),
                Binding::Parameter(value) => *value,
                Binding::Unknown(index) => unknowns[*index],
                Binding::Definition(line, expression) => evaluate(*line, expression, &values)?,
            };
            values.push(Some(value));
        }
        Ok(values)
    }

    fn solve(&self, inlet: &MaterialStream) -> Result<Vec<Option<f64>>, String> {
        let inputs: Vec<_> = self.bindings[..INLETS.len()]
            .iter()
            .map(|binding| match binding {
                Binding::Inlet(property) => property.read(inlet, CellError::MissingInletState).ok(),
                _ => unreachable!("inlets precede model declarations"),
            })
            .collect();
        if self.guesses.is_empty() {
            return self.values(&inputs, &[]);
        }
        let sides = |values: &[Option<f64>], equation: &Equation| {
            let left = evaluate(equation.line, &equation.left, values)?;
            let right = evaluate(equation.line, &equation.right, values)?;
            Ok::<_, String>((left, right))
        };
        let initial_values = self.values(&inputs, &self.guesses)?;
        let scales: Vec<_> = self
            .equations
            .iter()
            .map(|equation| {
                let (left, right) = sides(&initial_values, equation)?;
                Ok::<_, String>(left.abs().max(right.abs()).max(1.0))
            })
            .collect::<Result<_, _>>()?;
        let variable_scales: Vec<_> = self
            .guesses
            .iter()
            .map(|guess| guess.abs().max(1.0))
            .collect();
        let initial = self
            .guesses
            .iter()
            .zip(&variable_scales)
            .map(|(value, scale)| value / scale)
            .collect();
        let values_at = |scaled: &[f64]| {
            let unknowns: Vec<_> = scaled
                .iter()
                .zip(&variable_scales)
                .map(|(value, scale)| finite(value * scale))
                .collect::<Result<_, _>>()
                .map_err(|error| error.to_string())?;
            self.values(&inputs, &unknowns)
        };
        let residual = |scaled: &[f64]| {
            let values = values_at(scaled)?;
            self.equations
                .iter()
                .zip(&scales)
                .map(|(equation, scale)| {
                    let (left, right) = sides(&values, equation)?;
                    finite(left / scale - right / scale)
                        .map_err(|error| format!("Line {}: {error}", equation.line))
                })
                .collect()
        };
        values_at(&newton(initial, residual)?)
    }
}

fn evaluate(line: usize, expression: &Expression, values: &[Option<f64>]) -> Result<f64, String> {
    run(expression, |slot| {
        values[slot].ok_or(CellError::MissingInletState)
    })
    .map_err(|error| format!("Line {line}: {error}"))
}

// Find a distinct unknown for each equation, following through named definitions.
fn match_equation(
    index: usize,
    equations: &[Equation],
    pairs: &mut [Option<usize>],
    visited: &mut u16,
) -> bool {
    for unknown in 0..pairs.len() {
        let bit = 1 << unknown;
        if equations[index].depends_on & bit == 0 || *visited & bit != 0 {
            continue;
        }
        *visited |= bit;
        if pairs[unknown].is_none_or(|previous| match_equation(previous, equations, pairs, visited))
        {
            pairs[unknown] = Some(index);
            return true;
        }
    }
    false
}

fn newton(
    mut x: Vec<f64>,
    residual: impl Fn(&[f64]) -> Result<Vec<f64>, String>,
) -> Result<Vec<f64>, String> {
    let norm = |r: &[f64]| r.iter().map(|value| value.abs()).fold(0.0, f64::max);
    let mut r = residual(&x)?;
    for iteration in 0..=MAX_ITERATIONS {
        let n = x.len();
        let mut jacobian = vec![vec![0.0; n]; n];
        let mut trial = x.clone();
        for col in 0..n {
            let h = 1e-6 * x[col].abs().max(1.0);
            trial[col] = x[col] + h;
            let forward = residual(&trial);
            trial[col] = x[col] - h;
            let backward = residual(&trial);
            trial[col] = x[col];
            for (row, (entries, base)) in jacobian.iter_mut().zip(&r).enumerate() {
                entries[col] = match (&forward, &backward) {
                    (Ok(plus), Ok(minus)) => (plus[row] - minus[row]) / (2.0 * h),
                    (Ok(plus), Err(_)) => (plus[row] - base) / h,
                    (Err(_), Ok(minus)) => (base - minus[row]) / h,
                    (Err(error), Err(_)) => {
                        return Err(format!("Cannot differentiate equation model. {error}"));
                    }
                };
            }
        }
        let step = solve_dense(jacobian, r.iter().map(|value| -value).collect())
            .ok_or("Singular equation Jacobian. Check for redundant equations or change the initial guesses.")?;
        let current = norm(&r);
        if current <= RESIDUAL_TOLERANCE {
            return Ok(x);
        }
        if iteration == MAX_ITERATIONS {
            break;
        }
        let accepted = (0..16).find_map(|reduction| {
            let fraction = 0.5_f64.powi(reduction);
            let candidate: Vec<_> = x
                .iter()
                .zip(&step)
                .map(|(value, step)| value + fraction * step)
                .collect();
            let next = residual(&candidate).ok()?;
            (norm(&next) < current).then_some((candidate, next))
        });
        (x, r) = accepted.ok_or_else(|| format!(
            "Equation solve stalled at a scaled residual of {current:.3e}. Check the equations and initial guesses."
        ))?;
    }
    Err(format!(
        "Equation solve exceeded {MAX_ITERATIONS} iterations. Scaled residual {:.3e}.",
        norm(&r)
    ))
}
