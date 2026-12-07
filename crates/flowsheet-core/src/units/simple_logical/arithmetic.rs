//! Bounded arithmetic for spreadsheet cells and custom equations.

use super::{CellError, MAX_FORMULA_BYTES};

/// Maximum arithmetic parser nesting depth for formulas and authored source.
pub const MAX_NESTING: usize = 32;

pub(super) fn finite(value: f64) -> Result<f64, CellError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(CellError::NonFinite)
    }
}

#[derive(Clone, Copy)]
pub(super) enum Op<R> {
    Number(f64),
    Reference(R),
    Negate,
    Function(Function),
    Binary(u8),
}

pub(super) fn run<R: Copy>(
    instructions: &[Op<R>],
    read: impl Fn(R) -> Result<f64, CellError>,
) -> Result<f64, CellError> {
    let mut values: Vec<f64> = Vec::new();
    for &op in instructions {
        let value = match op {
            Op::Number(value) => finite(value)?,
            Op::Reference(address) => read(address)?,
            Op::Negate => -values.pop().expect("parsed operand"),
            Op::Function(function) => {
                let value = values.pop().expect("parsed argument");
                finite(match function {
                    Function::Abs => value.abs(),
                    Function::Exp => value.exp(),
                    Function::Ln => value.ln(),
                    Function::Sqrt => value.sqrt(),
                })?
            }
            Op::Binary(operator) => {
                let right = values.pop().expect("parsed right operand");
                let left = values.pop().expect("parsed left operand");
                finite(match operator {
                    b'+' => left + right,
                    b'-' => left - right,
                    b'*' => left * right,
                    b'/' if right == 0.0 => return Err(CellError::DivisionByZero),
                    b'/' => left / right,
                    b'^' => left.powf(right),
                    _ => unreachable!("parsed operator"),
                })?
            }
        };
        values.push(value);
    }
    Ok(values.pop().expect("parsed formula"))
}

#[derive(Clone, Copy)]
pub(super) enum Function {
    Abs,
    Exp,
    Ln,
    Sqrt,
}

/// Recursive descent emits postfix instructions shared by cells and models.
pub(super) struct Parser<'a, R, F> {
    rest: &'a str,
    ops: Vec<Op<R>>,
    engineering: bool,
    resolve: F,
}

impl<'a, R, F: FnMut(&'a str) -> Result<R, CellError>> Parser<'a, R, F> {
    pub(super) fn parse(
        text: &'a str,
        engineering: bool,
        resolve: F,
    ) -> Result<Vec<Op<R>>, CellError> {
        if text.len() > MAX_FORMULA_BYTES {
            return Err(CellError::FormulaTooLong);
        }
        let text = text.trim_ascii_start();
        let mut parser = Self {
            rest: if engineering {
                text
            } else {
                text.strip_prefix('=').unwrap_or(text)
            },
            ops: Vec::new(),
            engineering,
            resolve,
        };
        parser.expression(0, 0)?;
        if !parser.rest.trim_ascii().is_empty() {
            return Err(CellError::InvalidFormula);
        }
        Ok(parser.ops)
    }

    fn peek(&mut self) -> Option<u8> {
        self.rest = self.rest.trim_ascii_start();
        self.rest.as_bytes().first().copied()
    }

    fn expression(&mut self, minimum_priority: u8, depth: usize) -> Result<(), CellError> {
        self.operand(depth)?;
        while let Some(operator) = self.peek() {
            let (priority, associativity, nesting) = match operator {
                b'+' | b'-' => (1, 1, 0),
                b'*' | b'/' => (2, 1, 0),
                b'^' if self.engineering => (3, 0, 1),
                _ => break,
            };
            if priority < minimum_priority {
                break;
            }
            self.rest = &self.rest[1..];
            self.expression(priority + associativity, depth + nesting)?;
            self.ops.push(Op::Binary(operator));
        }
        Ok(())
    }

    fn operand(&mut self, depth: usize) -> Result<(), CellError> {
        if depth > MAX_NESTING {
            return Err(CellError::NestingLimit);
        }
        match self.peek() {
            Some(sign @ (b'+' | b'-')) => {
                self.rest = &self.rest[1..];
                self.expression(3, depth + 1)?;
                if sign == b'-' {
                    self.ops.push(Op::Negate);
                }
            }
            Some(b'(') => {
                self.rest = &self.rest[1..];
                self.expression(0, depth + 1)?;
                if self.peek() != Some(b')') {
                    return Err(CellError::InvalidFormula);
                }
                self.rest = &self.rest[1..];
            }
            Some(c) if c.is_ascii_alphabetic() => {
                let engineering = self.engineering;
                let word =
                    self.take_while(|b| b.is_ascii_alphanumeric() || (engineering && b == b'_'));
                if engineering && self.peek() == Some(b'(') {
                    let function = match word {
                        "abs" => Function::Abs,
                        "exp" => Function::Exp,
                        "ln" => Function::Ln,
                        "sqrt" => Function::Sqrt,
                        _ => return Err(CellError::InvalidFormula),
                    };
                    self.operand(depth)?;
                    self.ops.push(Op::Function(function));
                } else {
                    self.ops.push(Op::Reference((self.resolve)(word)?));
                }
            }
            Some(b'0'..=b'9' | b'.') => self.number()?,
            _ => return Err(CellError::InvalidFormula),
        }
        Ok(())
    }

    fn number(&mut self) -> Result<(), CellError> {
        let start = self.rest;
        self.take_while(|b| b.is_ascii_digit());
        if let Some(rest) = self.rest.strip_prefix('.') {
            self.rest = rest;
            self.take_while(|b| b.is_ascii_digit());
        }
        if let Some(rest) = self.rest.strip_prefix(['e', 'E']) {
            self.rest = rest.strip_prefix(['+', '-']).unwrap_or(rest);
            self.take_while(|b| b.is_ascii_digit());
        }
        let number = start[..start.len() - self.rest.len()]
            .parse()
            .map_err(|_| CellError::InvalidFormula)?;
        self.ops.push(Op::Number(number));
        Ok(())
    }

    fn take_while(&mut self, accept: impl Fn(u8) -> bool) -> &'a str {
        let n = self.rest.bytes().take_while(|&b| accept(b)).count();
        let (token, rest) = self.rest.split_at(n);
        self.rest = rest;
        token
    }
}
