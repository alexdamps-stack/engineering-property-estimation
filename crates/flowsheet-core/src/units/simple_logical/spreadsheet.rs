//! Bounded arithmetic and typed input bindings for Spreadsheet (#214).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::str::FromStr;

use crate::{
    Calculation, EnergyRole, Flowsheet, MaterialStream, PortMedium, StreamId, UnitId, UnitSpec,
};

use super::{CalculatorSpec, SetQuantity, SetTarget, SimpleLogicalSpec};

pub const SPREADSHEET_COLUMNS: usize = 8;
pub const SPREADSHEET_ROWS: usize = 16;
const COLUMNS: u8 = SPREADSHEET_COLUMNS as u8;
const ROWS: u8 = SPREADSHEET_ROWS as u8;
pub const MAX_FORMULA_BYTES: usize = 512;
const MAX_NESTING: usize = 32;

/// A cell in A1:H16, ordered by row then column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct CellAddress(u8);

impl CellAddress {
    pub fn all() -> impl Iterator<Item = Self> {
        (0..COLUMNS * ROWS).map(Self)
    }

    /// Address of a zero-based row and column.
    pub fn at(row: usize, column: usize) -> Option<Self> {
        (row < SPREADSHEET_ROWS && column < SPREADSHEET_COLUMNS)
            .then(|| Self((row * SPREADSHEET_COLUMNS + column) as u8))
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

    fn read(self, stream: &MaterialStream, missing_state: CellError) -> Result<f64, CellError> {
        let state = || stream.state.as_ref().ok_or(missing_state);
        finite(match self {
            Self::MolarFlow => stream.molar_flow_mol_s,
            Self::MassFlow => stream.mass_flow_kg_s(),
            Self::Temperature => state()?.temperature_k,
            Self::Pressure => state()?.pressure_pa,
            Self::MolarEnthalpy => state()?.enthalpy(),
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum SpreadsheetCell {
    Formula(String),
    Number(f64),
    Text(String),
    /// A fixed, saved input in its current specification mode.
    Specification(Option<SetTarget>),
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
            Self::Formula(_) | Self::Number(_) | Self::Text(_) | Self::Specification(_) => None,
            Self::Material { stream, .. } | Self::Energy { stream } => *stream,
        }
    }

    /// Units already known from the cell's binding.
    pub fn quantity(&self) -> Option<SetQuantity> {
        use MaterialCellProperty as P;
        match self {
            Self::Specification(Some(input)) => Some(input.field.quantity()),
            Self::Material { property, .. } => Some(match property {
                P::MolarFlow => SetQuantity::MolarFlow,
                P::MassFlow => SetQuantity::MassFlow,
                P::Temperature => SetQuantity::Temperature,
                P::Pressure => SetQuantity::Pressure,
                P::MolarEnthalpy => SetQuantity::MolarEnthalpy,
            }),
            Self::Energy { .. } => Some(SetQuantity::Power),
            _ => None,
        }
    }

    /// Process unit that determines a bound stream value.
    pub fn producer(&self, fs: &Flowsheet) -> Option<UnitId> {
        let stream = fs.stream(self.stream()?)?;
        match (self, fs.stream_medium(stream.id)?) {
            (Self::Material { .. }, PortMedium::Material) => Some(stream.from.unit),
            (Self::Energy { .. }, PortMedium::Energy) => {
                let source = fs.unit(stream.from.unit)?;
                let port = source.ports().get(stream.from.port).copied()?;
                Some(
                    if source.spec.energy_role(&port) == EnergyRole::Determines {
                        source.id
                    } else {
                        stream.to.unit
                    },
                )
            }
            _ => None,
        }
    }
}

/// Cell inputs are persisted. Bindings use SI values.
#[derive(Debug, Clone, Default, PartialEq)]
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
    MissingInletState,
    TextCell(CellAddress),
    ChooseSpecification,
    UnavailableSpecification(SetTarget),
    UnsetSpecification(SetTarget),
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
            Self::MissingInletState => f.write_str("The material inlet has no thermodynamic state"),
            Self::TextCell(cell) => write!(f, "Cell {cell} contains text"),
            Self::ChooseSpecification => f.write_str("Choose a process input"),
            Self::UnavailableSpecification(input) => {
                write!(
                    f,
                    "{} on {} is unavailable",
                    input.field.label(),
                    input.unit
                )
            }
            Self::UnsetSpecification(input) => {
                write!(
                    f,
                    "{} on {} has no fixed input value",
                    input.field.label(),
                    input.unit
                )
            }
        }
    }
}

impl std::error::Error for CellError {}

impl SpreadsheetSpec {
    pub fn of(spec: &UnitSpec) -> Option<&Self> {
        match spec {
            UnitSpec::SimpleLogical(SimpleLogicalSpec::Spreadsheet(spec)) => Some(spec),
            _ => None,
        }
    }

    /// Cells that can show solved values or supply a typed process write.
    pub fn for_report(spec: &UnitSpec) -> Option<&Self> {
        Self::of(spec).or_else(|| CalculatorSpec::of(spec).map(|calculator| &calculator.sheet))
    }

    /// Cell inputs reachable from a selected output, including the output itself.
    pub fn dependencies(&self, root: CellAddress) -> BTreeSet<CellAddress> {
        let mut cells = BTreeSet::new();
        let mut pending = vec![root];
        while let Some(address) = pending.pop() {
            if cells.insert(address)
                && let Some(SpreadsheetCell::Formula(text)) = self.cells.get(&address)
                && let Ok(ops) = Parser::parse(text)
            {
                pending.extend(ops.into_iter().filter_map(|op| match op {
                    Op::Cell(cell) => Some(cell),
                    _ => None,
                }));
            }
        }
        cells
    }

    pub fn uses_streams(&self) -> bool {
        self.cells.values().any(|cell| {
            matches!(
                cell,
                SpreadsheetCell::Material { .. } | SpreadsheetCell::Energy { .. }
            )
        })
    }

    /// Live values for formulas and saved inputs before a process solve.
    /// Stream bindings return unavailable until solved values are supplied.
    pub fn preview(&self, fs: &Flowsheet) -> SpreadsheetResults {
        self.evaluate_with(Some(fs), None, None, self.cells.keys().copied())
    }

    pub(crate) fn evaluate(&self, solved: &Calculation) -> SpreadsheetResults {
        self.evaluate_with(
            Some(solved.saved_topology()),
            Some(solved),
            None,
            self.cells.keys().copied(),
        )
    }

    pub(super) fn evaluate_inlet(&self, inlet: &MaterialStream) -> SpreadsheetResults {
        self.evaluate_with(None, None, Some(inlet), self.cells.keys().copied())
    }

    pub(crate) fn evaluate_cell(
        &self,
        address: CellAddress,
        solved: &Calculation,
    ) -> Result<f64, CellError> {
        self.evaluate_with(
            Some(solved.saved_topology()),
            Some(solved),
            None,
            self.dependencies(address).iter().copied(),
        )
        .remove(&address)
        .unwrap_or(Err(CellError::MissingCell(address)))
    }

    fn evaluate_with(
        &self,
        fs: Option<&Flowsheet>,
        solved: Option<&Calculation>,
        inlet: Option<&MaterialStream>,
        addresses: impl Iterator<Item = CellAddress> + Clone,
    ) -> SpreadsheetResults {
        let formulas: BTreeMap<_, _> = addresses
            .clone()
            .filter_map(|address| match self.cells.get(&address) {
                Some(SpreadsheetCell::Formula(text)) => Some((address, Parser::parse(text))),
                _ => None,
            })
            .collect();
        let mut evaluator = Evaluator {
            spec: self,
            fs,
            solved,
            inlet,
            formulas: &formulas,
            results: cycles(&formulas),
        };
        for address in addresses {
            if self.has_numeric_input(address) {
                evaluator.cell(address);
            }
        }
        evaluator.results
    }

    fn has_numeric_input(&self, address: CellAddress) -> bool {
        self.cells
            .get(&address)
            .is_some_and(|cell| !matches!(cell, SpreadsheetCell::Text(_)))
    }
}

struct Evaluator<'a> {
    spec: &'a SpreadsheetSpec,
    fs: Option<&'a Flowsheet>,
    solved: Option<&'a Calculation>,
    inlet: Option<&'a MaterialStream>,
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
            SpreadsheetCell::Number(value) => finite(*value),
            SpreadsheetCell::Text(_) => unreachable!("text is outside numeric evaluation"),
            SpreadsheetCell::Specification(input) => {
                let read = || {
                    let input = input.ok_or(CellError::ChooseSpecification)?;
                    let value = self
                        .fs
                        .and_then(|fs| fs.unit(input.unit))
                        .and_then(|unit| input.field.input(&unit.spec));
                    finite(
                        value
                            .ok_or(CellError::UnavailableSpecification(input))?
                            .ok_or(CellError::UnsetSpecification(input))?,
                    )
                };
                read()
            }
            SpreadsheetCell::Material { stream, property } => self.material(*stream, *property),
            SpreadsheetCell::Energy { stream } => stream
                .ok_or(CellError::Unbound)
                .and_then(|id| {
                    self.solved
                        .and_then(|solved| solved.energy_streams.get(&id))
                        .ok_or(CellError::UnavailableStream(id))
                })
                .and_then(|stream| finite(stream.duty_w)),
        };
        self.results.insert(address, result);
    }

    fn formula(&mut self, instructions: &[Op]) -> Result<f64, CellError> {
        for &op in instructions {
            if let Op::Cell(address) = op
                && self.spec.has_numeric_input(address)
            {
                self.cell(address);
            }
        }
        run(instructions, |address| {
            if matches!(
                self.spec.cells.get(&address),
                Some(SpreadsheetCell::Text(_))
            ) {
                return Err(CellError::TextCell(address));
            }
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
        if let (None, Some(inlet)) = (id, self.inlet) {
            return property.read(inlet, CellError::MissingInletState);
        }
        let id = id.ok_or(CellError::Unbound)?;
        let stream = self
            .solved
            .and_then(|solved| solved.streams.get(&id))
            .ok_or(CellError::UnavailableStream(id))?;
        property.read(stream, CellError::MissingState(id))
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
