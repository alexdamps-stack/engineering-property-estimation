//! Bounded arithmetic and read-only stream bindings for Spreadsheet (#214).

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use crate::{Calculation, StreamId};

const COLUMNS: u8 = 8;
const ROWS: u8 = 16;
pub const MAX_FORMULA_BYTES: usize = 512;
const MAX_NESTING: usize = 32;

/// A cell in A1:H16, ordered by row then column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct CellAddress(u8);

impl CellAddress {
    pub fn all() -> impl Iterator<Item = Self> {
        (0..COLUMNS * ROWS).map(Self)
    }
}

impl fmt::Display for CellAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}{}",
            char::from(b'A' + self.0 % COLUMNS),
            self.0 / COLUMNS + 1
        )
    }
}

impl FromStr for CellAddress {
    type Err = CellError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if let [column, row @ ..] = text.as_bytes()
            && let Some(column) = column.to_ascii_uppercase().checked_sub(b'A')
            && column < COLUMNS
            && matches!(row, [b'1'..=b'9'] | [b'1', b'0'..=b'6'])
            && let Ok(row) = text[1..].parse::<u8>()
        {
            return Ok(Self((row - 1) * COLUMNS + column));
        }
        Err(CellError::InvalidAddress)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaterialCellProperty {
    MolarFlow,
    MassFlow,
    Temperature,
    Pressure,
    MolarEnthalpy,
}

impl MaterialCellProperty {
    pub const ALL: [Self; 5] = [
        Self::MolarFlow,
        Self::MassFlow,
        Self::Temperature,
        Self::Pressure,
        Self::MolarEnthalpy,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::MolarFlow => "Molar flow (mol/s)",
            Self::MassFlow => "Mass flow (kg/s)",
            Self::Temperature => "Temperature (K)",
            Self::Pressure => "Absolute pressure (Pa)",
            Self::MolarEnthalpy => "Molar enthalpy (J/mol)",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpreadsheetCell {
    Formula(String),
    Material {
        stream: Option<StreamId>,
        property: MaterialCellProperty,
    },
    /// Signed duty in W, positive into the stream destination.
    Energy {
        stream: Option<StreamId>,
    },
}

impl SpreadsheetCell {
    pub fn stream(&self) -> Option<StreamId> {
        match self {
            Self::Formula(_) => None,
            Self::Material { stream, .. } | Self::Energy { stream } => *stream,
        }
    }
}

/// Cell inputs are persisted. All bindings read SI values from one solved flowsheet.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SpreadsheetSpec {
    pub cells: BTreeMap<CellAddress, SpreadsheetCell>,
}

pub type SpreadsheetResults = BTreeMap<CellAddress, Result<f64, CellError>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellError {
    InvalidAddress,
    InvalidFormula,
    FormulaTooLong,
    NestingLimit,
    MissingCell(CellAddress),
    Dependency(CellAddress),
    Cycle,
    DivisionByZero,
    NonFinite,
    Unbound,
    UnavailableStream(StreamId),
    MissingState(StreamId),
}

impl fmt::Display for CellError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidAddress => f.write_str("Cell address must be in A1:H16"),
            Self::InvalidFormula => f.write_str("Invalid arithmetic formula"),
            Self::FormulaTooLong => write!(f, "Formula exceeds {MAX_FORMULA_BYTES} bytes"),
            Self::NestingLimit => write!(f, "Formula nesting exceeds {MAX_NESTING} levels"),
            Self::MissingCell(cell) => write!(f, "Cell {cell} is empty"),
            Self::Dependency(cell) => write!(f, "Cell {cell} has an error"),
            Self::Cycle => f.write_str("Circular cell reference"),
            Self::DivisionByZero => f.write_str("Division by zero"),
            Self::NonFinite => f.write_str("Non-finite value"),
            Self::Unbound => f.write_str("Choose a stream"),
            Self::UnavailableStream(stream) => {
                write!(f, "No solved stream of this type for {stream}")
            }
            Self::MissingState(stream) => write!(f, "Stream {stream} has no thermodynamic state"),
        }
    }
}

impl std::error::Error for CellError {}

impl SpreadsheetSpec {
    pub(crate) fn evaluate(&self, solved: &Calculation) -> SpreadsheetResults {
        let formulas: BTreeMap<_, _> = self
            .cells
            .iter()
            .filter_map(|(&address, cell)| match cell {
                SpreadsheetCell::Formula(text) => Some((address, Parser::parse(text))),
                _ => None,
            })
            .collect();
        let mut evaluator = Evaluator {
            spec: self,
            solved,
            formulas: &formulas,
            results: cycles(&formulas),
        };
        for &address in self.cells.keys() {
            evaluator.cell(address);
        }
        evaluator.results
    }
}

struct Evaluator<'a> {
    spec: &'a SpreadsheetSpec,
    solved: &'a Calculation,
    formulas: &'a BTreeMap<CellAddress, Result<Vec<Op>, CellError>>,
    results: SpreadsheetResults,
}

impl Evaluator<'_> {
    fn cell(&mut self, address: CellAddress) {
        if self.results.contains_key(&address) {
            return;
        }
        let result = match &self.spec.cells[&address] {
            SpreadsheetCell::Formula(_) => match &self.formulas[&address] {
                Ok(instructions) => self.formula(instructions),
                Err(error) => Err(*error),
            },
            SpreadsheetCell::Material { stream, property } => self.material(*stream, *property),
            SpreadsheetCell::Energy { stream } => stream
                .ok_or(CellError::Unbound)
                .and_then(|id| {
                    self.solved
                        .energy_streams
                        .get(&id)
                        .ok_or(CellError::UnavailableStream(id))
                })
                .and_then(|stream| finite(stream.duty_w)),
        };
        self.results.insert(address, result);
    }

    fn formula(&mut self, instructions: &[Op]) -> Result<f64, CellError> {
        for &op in instructions {
            if let Op::Cell(address) = op
                && self.spec.cells.contains_key(&address)
            {
                self.cell(address);
            }
        }
        run(instructions, |address| {
            self.results
                .get(&address)
                .ok_or(CellError::MissingCell(address))?
                .map_err(|_| CellError::Dependency(address))
        })
    }

    fn material(
        &self,
        id: Option<StreamId>,
        property: MaterialCellProperty,
    ) -> Result<f64, CellError> {
        let id = id.ok_or(CellError::Unbound)?;
        let stream = self
            .solved
            .streams
            .get(&id)
            .ok_or(CellError::UnavailableStream(id))?;
        let state = || stream.state.as_ref().ok_or(CellError::MissingState(id));
        finite(match property {
            MaterialCellProperty::MolarFlow => stream.molar_flow_mol_s,
            MaterialCellProperty::MassFlow => stream.mass_flow_kg_s(),
            MaterialCellProperty::Temperature => state()?.temperature_k,
            MaterialCellProperty::Pressure => state()?.pressure_pa,
            MaterialCellProperty::MolarEnthalpy => state()?.enthalpy(),
        })
    }
}

/// With at most 128 cells, a bit set can hold every cell reachable from one
/// formula. Compute transitive closure before evaluation so every member of
/// a cycle is marked even if another operand would fail first.
fn cycles(formulas: &BTreeMap<CellAddress, Result<Vec<Op>, CellError>>) -> SpreadsheetResults {
    let mut reachable = [0_u128; (COLUMNS as usize) * (ROWS as usize)];
    for (&cell, instructions) in formulas {
        if let Ok(instructions) = instructions {
            for op in instructions {
                if let Op::Cell(reference) = op {
                    reachable[usize::from(cell.0)] |= 1 << reference.0;
                }
            }
        }
    }
    for &via in formulas.keys() {
        let descendants = reachable[usize::from(via.0)];
        for &cell in formulas.keys() {
            let row = &mut reachable[usize::from(cell.0)];
            if *row & (1 << via.0) != 0 {
                *row |= descendants;
            }
        }
    }
    formulas
        .keys()
        .filter_map(|&cell| {
            (reachable[usize::from(cell.0)] & (1 << cell.0) != 0)
                .then_some((cell, Err(CellError::Cycle)))
        })
        .collect()
}

fn finite(value: f64) -> Result<f64, CellError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(CellError::NonFinite)
    }
}

#[derive(Clone, Copy)]
enum Op {
    Number(f64),
    Cell(CellAddress),
    Negate,
    Binary(u8),
}

fn run(
    instructions: &[Op],
    read: impl Fn(CellAddress) -> Result<f64, CellError>,
) -> Result<f64, CellError> {
    let mut values: Vec<f64> = Vec::new();
    for &op in instructions {
        let value = match op {
            Op::Number(value) => finite(value)?,
            Op::Cell(address) => read(address)?,
            Op::Negate => -values.pop().expect("parsed operand"),
            Op::Binary(operator) => {
                let right = values.pop().expect("parsed right operand");
                let left = values.pop().expect("parsed left operand");
                finite(match operator {
                    b'+' => left + right,
                    b'-' => left - right,
                    b'*' => left * right,
                    b'/' if right == 0.0 => return Err(CellError::DivisionByZero),
                    b'/' => left / right,
                    _ => unreachable!("parsed operator"),
                })?
            }
        };
        values.push(value);
    }
    Ok(values.pop().expect("parsed formula"))
}

/// Recursive descent emits postfix instructions, keeping arithmetic and cell
/// traversal out of the parser stack. Only parentheses and unary signs nest.
struct Parser<'a> {
    rest: &'a str,
    ops: Vec<Op>,
}

impl<'a> Parser<'a> {
    fn parse(text: &'a str) -> Result<Vec<Op>, CellError> {
        if text.len() > MAX_FORMULA_BYTES {
            return Err(CellError::FormulaTooLong);
        }
        let text = text.trim_ascii_start();
        let mut parser = Self {
            rest: text.strip_prefix('=').unwrap_or(text),
            ops: Vec::new(),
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
        while let Some(operator @ (b'+' | b'-' | b'*' | b'/')) = self.peek() {
            let priority = if matches!(operator, b'*' | b'/') {
                2
            } else {
                1
            };
            if priority < minimum_priority {
                break;
            }
            self.rest = &self.rest[1..];
            self.expression(priority + 1, depth)?;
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
                self.operand(depth + 1)?;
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
                let word = self.take_while(|b| b.is_ascii_alphanumeric());
                self.ops.push(Op::Cell(word.parse()?));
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
