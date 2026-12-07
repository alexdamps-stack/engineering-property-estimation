//! The version 1 heat-law interface and its bounded native evaluator.

use std::collections::BTreeMap;

use super::super::arithmetic::{Op, Parser, finite, run};
use super::super::{CellError, EquationModelSpec};
use super::{
    MAX_MODULE_SOURCE_BYTES, MODULE_INTERFACE_VERSION, ModuleDefinition, ModuleImplementation,
    SourceDiagnostic,
};

const INPUT_NAMES: [&str; 5] = ["T_in", "T_out", "p_out", "UA", "T_utility"];
type Expression = Vec<Op<usize>>;

pub(super) enum CompiledLaw<'a> {
    BuiltIn,
    Authored(Program<'a>),
}

pub(super) struct Program<'a> {
    bindings: Vec<Binding<'a>>,
    branches: Vec<Branch<'a>>,
}

struct Binding<'a> {
    line: usize,
    name: &'a str,
    expression: Expression,
}

struct Branch<'a> {
    line: usize,
    condition: Option<(Expression, Comparison, Expression)>,
    output: Output<'a>,
}

enum Output<'a> {
    Duty(Expression),
    DomainError(&'a str),
}

#[derive(Clone, Copy)]
enum Comparison {
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
}

impl Comparison {
    fn test(self, left: f64, right: f64) -> bool {
        match self {
            Self::Lt => left < right,
            Self::Le => left <= right,
            Self::Gt => left > right,
            Self::Ge => left >= right,
            Self::Eq => left == right,
            Self::Ne => left != right,
        }
    }

    fn parse(text: &str) -> Option<(&str, Self, &str)> {
        let index = text.find(['<', '>', '=', '!'])?;
        let (left, rest) = text.split_at(index);
        for (symbol, operator) in [
            ("<=", Self::Le),
            (">=", Self::Ge),
            ("==", Self::Eq),
            ("!=", Self::Ne),
            ("<", Self::Lt),
            (">", Self::Gt),
        ] {
            if let Some(right) = rest.strip_prefix(symbol) {
                return Some((left, operator, right));
            }
        }
        None
    }
}

/// Named SI inputs to a heat-transfer law at one property/energy-balance trial.
pub(super) struct HeatLawInputs {
    pub inlet_temperature_k: f64,
    pub outlet_temperature_k: f64,
    pub outlet_pressure_pa: f64,
    pub ua_w_k: f64,
    pub utility_temperature_k: f64,
}

pub(super) struct HeatLawOutput<'a> {
    pub duty_w: f64,
    pub intermediates: Vec<(&'a str, f64)>,
}

impl<'a> CompiledLaw<'a> {
    pub(super) fn compile(
        definition: Option<&'a ModuleDefinition>,
    ) -> Result<Self, SourceDiagnostic> {
        let Some(definition) = definition else {
            return Ok(Self::BuiltIn);
        };
        if definition.interface_version != MODULE_INTERFACE_VERSION {
            return Err(SourceDiagnostic {
                line: None,
                expression: None,
                message: format!(
                    "definition {} ({}) uses unsupported interface version {} (expected {MODULE_INTERFACE_VERSION})",
                    definition.id, definition.name, definition.interface_version,
                ),
            });
        }
        let routine = matches!(
            definition.implementation,
            ModuleImplementation::Routine { .. }
        );
        Program::compile(definition.implementation.source(), routine)
            .map(Self::Authored)
            .map_err(|mut error| {
                error.message = format!(
                    "definition {} ({}): {error}",
                    definition.id, definition.name
                );
                error
            })
    }

    pub(super) fn evaluate(
        &self,
        inputs: HeatLawInputs,
    ) -> Result<HeatLawOutput<'a>, SourceDiagnostic> {
        let [t_in, t_out, p_out, ua, utility] = [
            inputs.inlet_temperature_k,
            inputs.outlet_temperature_k,
            inputs.outlet_pressure_pa,
            inputs.ua_w_k,
            inputs.utility_temperature_k,
        ];
        match self {
            Self::BuiltIn => Ok(HeatLawOutput {
                duty_w: finite(ua * (utility - (t_in + t_out) / 2.0)).map_err(|error| {
                    SourceDiagnostic {
                        line: None,
                        expression: None,
                        message: error.to_string(),
                    }
                })?,
                intermediates: Vec::new(),
            }),
            Self::Authored(program) => program.evaluate([t_in, t_out, p_out, ua, utility]),
        }
    }
}

impl<'a> Program<'a> {
    fn compile(source: &'a str, routine: bool) -> Result<Self, SourceDiagnostic> {
        if source.len() > MAX_MODULE_SOURCE_BYTES {
            return Err(SourceDiagnostic {
                line: None,
                expression: None,
                message: format!("source exceeds {MAX_MODULE_SOURCE_BYTES} bytes"),
            });
        }
        let mut names: BTreeMap<&str, usize> = INPUT_NAMES.into_iter().zip(0..).collect();
        let mut program = Self {
            bindings: Vec::new(),
            branches: Vec::new(),
        };
        let mut has_fallback = false;
        let statements = source.lines().enumerate().filter_map(|(index, text)| {
            let code = text.split('#').next()?.trim();
            (!code.is_empty()).then_some((index + 1, code))
        });
        for (count, (line, code)) in statements.enumerate() {
            let at = |message: &str| SourceDiagnostic::at(line, message);
            if count == EquationModelSpec::MAX_STATEMENTS {
                return Err(at(&format!(
                    "source exceeds {} statements",
                    EquationModelSpec::MAX_STATEMENTS
                )));
            }
            if has_fallback {
                return Err(at("the duty output must be the final statement"));
            }
            let expr = |text: &'a str| {
                expression(line, text, &names).map_err(|mut error| {
                    // The statement parser passes slices of the original source.
                    // Use that offset to distinguish repeated expressions on one line.
                    let text = text.trim_ascii();
                    let start = text.as_ptr() as usize - source.as_ptr() as usize;
                    error.expression = Some(start..start + text.len());
                    error
                })
            };
            if routine && (code.starts_with("if ") || code.starts_with("else")) {
                let (test, duty) = code.split_once("=>").ok_or_else(|| {
                    at("expected 'if comparison => expression' or 'else => expression'")
                })?;
                let test = test.trim();
                let condition = if test == "else" {
                    has_fallback = true;
                    None
                } else {
                    let (left, operator, right) = test
                        .strip_prefix("if ")
                        .and_then(Comparison::parse)
                        .ok_or_else(|| at("use a comparison (<, <=, >, >=, ==, !=) after 'if'"))?;
                    Some((expr(left)?, operator, expr(right)?))
                };
                let duty = duty.trim();
                let output = if let Some(message) = duty.strip_prefix("error ") {
                    Output::DomainError(message.trim())
                } else {
                    Output::Duty(expr(duty)?)
                };
                program.branches.push(Branch {
                    line,
                    condition,
                    output,
                });
                continue;
            }
            if !program.branches.is_empty() {
                return Err(at("expected another 'if' branch or the final 'else'"));
            }
            let (left, right) = code.split_once('=').ok_or_else(|| {
                at(if routine {
                    "expected a let binding or duty branch"
                } else {
                    "expected 'Q = expression' or a let binding"
                })
            })?;
            let left = left.trim();
            if !routine && matches!(left, "Q" | "eq Q" | "let Q") {
                has_fallback = true;
                program.branches.push(Branch {
                    line,
                    condition: None,
                    output: Output::Duty(expr(right)?),
                });
                continue;
            }
            let name = left
                .strip_prefix("let ")
                .map(str::trim)
                .ok_or_else(|| at("intermediates must start with 'let'"))?;
            if !EquationModelSpec::valid_identifier(name)
                || names.contains_key(name)
                || matches!(name, "Q" | "abs" | "exp" | "ln" | "sqrt")
            {
                return Err(at(&format!(
                    "invalid or reserved intermediate name '{name}'"
                )));
            }
            program.bindings.push(Binding {
                line,
                name,
                expression: expr(right)?,
            });
            let slot = names.len();
            names.insert(name, slot);
        }
        if !has_fallback {
            return Err(if routine {
                "routine requires a final 'else => expression' branch"
            } else {
                "equation must define the Q output"
            }
            .into());
        }
        Ok(program)
    }

    fn evaluate(
        &self,
        inputs: [f64; INPUT_NAMES.len()],
    ) -> Result<HeatLawOutput<'a>, SourceDiagnostic> {
        let mut values = Vec::from(inputs);
        for binding in &self.bindings {
            values.push(evaluate(binding.line, &binding.expression, &values)?);
        }
        for branch in &self.branches {
            if let Some((left, operator, right)) = &branch.condition
                && !operator.test(
                    evaluate(branch.line, left, &values)?,
                    evaluate(branch.line, right, &values)?,
                )
            {
                continue;
            }
            return match &branch.output {
                Output::Duty(expression) => Ok(HeatLawOutput {
                    duty_w: evaluate(branch.line, expression, &values)?,
                    intermediates: self
                        .bindings
                        .iter()
                        .map(|binding| binding.name)
                        .zip(values.into_iter().skip(INPUT_NAMES.len()))
                        .collect(),
                }),
                Output::DomainError(message) => Err(SourceDiagnostic::at(
                    branch.line,
                    format!("outside routine domain ({message})"),
                )),
            };
        }
        unreachable!("compiled programs have a fallback")
    }
}

fn expression(
    line: usize,
    code: &str,
    names: &BTreeMap<&str, usize>,
) -> Result<Expression, SourceDiagnostic> {
    let mut missing = None;
    Parser::parse(code, true, |name| {
        names.get(name).copied().ok_or_else(|| {
            missing = Some(name);
            CellError::InvalidFormula
        })
    })
    .map_err(|error| match missing {
        Some(name) => SourceDiagnostic::at(line, format!("unknown or forward reference '{name}'")),
        None => SourceDiagnostic::at(line, error),
    })
}

fn evaluate(
    line: usize,
    expression: &[Op<usize>],
    values: &[f64],
) -> Result<f64, SourceDiagnostic> {
    run(expression, |slot| finite(values[slot])).map_err(|error| SourceDiagnostic::at(line, error))
}
