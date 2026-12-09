//! Positional, literal CSV interchange for the bounded Spreadsheet grid.

use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::Path;

use flowsheet_core::units::simple_logical::{
    CellAddress, SPREADSHEET_COLUMNS, SPREADSHEET_ROWS, SpreadsheetCell, SpreadsheetSpec,
};

const MAX_CSV_BYTES: usize = 256 * 1024;

/// Supported worksheet CSV number and field separators.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SpreadsheetCsvDialect {
    CommaDot,
    SemicolonComma,
}

impl SpreadsheetCsvDialect {
    pub fn label(self) -> &'static str {
        match self {
            Self::CommaDot => "Comma fields, decimal dots",
            Self::SemicolonComma => "Semicolon fields, decimal commas",
        }
    }

    fn delimiter(self) -> char {
        match self {
            Self::CommaDot => ',',
            Self::SemicolonComma => ';',
        }
    }
}

/// A bounded file that can be previewed in either worksheet CSV dialect.
pub struct SpreadsheetCsvSource(Vec<u8>);

impl SpreadsheetCsvSource {
    pub fn read(path: &Path) -> Result<Self, String> {
        let read = || -> std::io::Result<Vec<u8>> {
            let mut bytes = Vec::new();
            std::fs::File::open(path)?
                .take((MAX_CSV_BYTES + 1) as u64)
                .read_to_end(&mut bytes)?;
            Ok(bytes)
        };
        let bytes = read().map_err(|e| format!("{}: {e}", path.display()))?;
        check_size(bytes.len())?;
        Ok(Self(bytes))
    }

    /// Validates the selected dialect and requires quoting for text that
    /// could be mistaken for an alternate field or decimal separator.
    pub fn parse(&self, dialect: SpreadsheetCsvDialect) -> Result<SpreadsheetSpec, String> {
        parse_csv(&self.0, dialect, true)
    }
}

/// Reads a bounded UTF-8 CSV file as a complete replacement sheet.
pub fn read_spreadsheet_csv(path: &Path) -> Result<SpreadsheetSpec, String> {
    parse_spreadsheet_csv(&SpreadsheetCsvSource::read(path)?.0)
}

/// Imports a headerless grid from A1. Empty unquoted fields leave holes.
/// Quoted fields are text, as are unquoted fields that are not numbers.
pub fn parse_spreadsheet_csv(bytes: &[u8]) -> Result<SpreadsheetSpec, String> {
    parse_csv(bytes, SpreadsheetCsvDialect::CommaDot, false)
}

fn parse_csv(
    bytes: &[u8],
    dialect: SpreadsheetCsvDialect,
    check_dialect: bool,
) -> Result<SpreadsheetSpec, String> {
    check_size(bytes.len())?;
    let text = std::str::from_utf8(bytes).map_err(|e| format!("CSV is not UTF-8: {e}"))?;
    let delimiter = dialect.delimiter();
    let mut rest = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut spec = SpreadsheetSpec::default();
    let (mut row, mut column) = (0, 0);
    while !rest.is_empty() || column != 0 {
        let location =
            |message: &str| format!("CSV row {}, column {}: {message}", row + 1, column + 1);
        let address = CellAddress::at(row, column).ok_or_else(|| location("outside A1:H16"))?;
        let (field, next, quoted) = if let Some(after_quote) = rest.strip_prefix('"') {
            let (mut field, next) = quoted_field(after_quote).map_err(location)?;
            // Undo the text marker emitted by this exporter.
            if field.strip_prefix('\'').is_some_and(needs_text_marker) {
                field.remove(0);
            }
            (field, next, true)
        } else {
            let end = rest
                .find([delimiter, '\r', '\n', '"'])
                .unwrap_or(rest.len());
            if rest[end..].starts_with('"') {
                return Err(location("unexpected quote in an unquoted field"));
            }
            (rest[..end].to_owned(), &rest[end..], false)
        };
        if quoted || !field.is_empty() {
            let cell = if quoted {
                SpreadsheetCell::Text(field)
            } else {
                parse_unquoted(field, dialect, check_dialect).map_err(location)?
            };
            spec.cells.insert(address, cell);
        }
        if let Some(tail) = next.strip_prefix(delimiter) {
            column += 1;
            rest = tail;
        } else if let Some(tail) = next
            .strip_prefix("\r\n")
            .or_else(|| next.strip_prefix('\n'))
        {
            row += 1;
            column = 0;
            rest = tail;
        } else if next.is_empty() {
            break;
        } else {
            return Err(location(if delimiter == ',' {
                "expected a comma or line ending after the field"
            } else {
                "expected a semicolon or line ending after the field"
            }));
        }
    }
    Ok(spec)
}

fn parse_unquoted(
    field: String,
    dialect: SpreadsheetCsvDialect,
    check_dialect: bool,
) -> Result<SpreadsheetCell, &'static str> {
    let parsed = match dialect {
        SpreadsheetCsvDialect::CommaDot => {
            if check_dialect && field.contains(';') {
                return Err("unquoted semicolon. Check the CSV format or quote the text field.");
            }
            field.parse::<f64>()
        }
        SpreadsheetCsvDialect::SemicolonComma => {
            if field.contains('.') {
                if field.parse::<f64>().is_ok() || field.contains(',') {
                    return Err(
                        "expected a decimal comma. Check the CSV format or quote the text field.",
                    );
                }
                return Ok(SpreadsheetCell::Text(field));
            }
            let parsed = field.replace(',', ".").parse::<f64>();
            if parsed.is_err() && field.contains(',') {
                return Err("unexpected comma. Check the CSV format or quote the text field.");
            }
            parsed
        }
    };
    match parsed {
        Ok(number) if number.is_finite() => Ok(SpreadsheetCell::Number(number)),
        Ok(_) => Err("expected a finite number"),
        Err(_) => Ok(SpreadsheetCell::Text(field)),
    }
}

fn quoted_field(mut rest: &str) -> Result<(String, &str), &'static str> {
    let mut field = String::new();
    loop {
        let end = rest.find('"').ok_or("unterminated quoted field")?;
        field.push_str(&rest[..end]);
        rest = &rest[end + 1..];
        let Some(tail) = rest.strip_prefix('"') else {
            return Ok((field, rest));
        };
        field.push('"');
        rest = tail;
    }
}

/// Exports the occupied rectangle from A1 as UTF-8 with CRLF record endings.
/// Formulas and bindings export their current results. Errors export as text.
pub fn export_spreadsheet_csv(
    spec: &SpreadsheetSpec,
    values: &BTreeMap<String, Result<f64, String>>,
) -> Result<String, String> {
    export_spreadsheet_csv_with_dialect(spec, values, SpreadsheetCsvDialect::CommaDot)
}

pub fn export_spreadsheet_csv_with_dialect(
    spec: &SpreadsheetSpec,
    values: &BTreeMap<String, Result<f64, String>>,
    dialect: SpreadsheetCsvDialect,
) -> Result<String, String> {
    let mut rows = Vec::new();
    for row in 0..SPREADSHEET_ROWS {
        let cells: Vec<_> = (0..SPREADSHEET_COLUMNS)
            .map(|column| {
                let address = CellAddress::at(row, column).expect("grid address");
                (address, spec.cells.get(&address))
            })
            .collect();
        rows.push(cells);
    }
    let width = rows
        .iter()
        .filter_map(|row| row.iter().rposition(|(_, cell)| cell.is_some()))
        .max()
        .map_or(0, |index| index + 1);
    let height = rows
        .iter()
        .rposition(|row| row.iter().any(|(_, cell)| cell.is_some()))
        .map_or(0, |index| index + 1);
    let mut csv = match dialect {
        SpreadsheetCsvDialect::CommaDot => String::new(),
        // Excel uses the BOM to identify UTF-8 on direct open.
        SpreadsheetCsvDialect::SemicolonComma => String::from('\u{feff}'),
    };
    for row in rows.into_iter().take(height) {
        for (column, (address, cell)) in row.into_iter().take(width).enumerate() {
            if column != 0 {
                csv.push(dialect.delimiter());
            }
            match cell {
                None => {}
                Some(SpreadsheetCell::Text(text)) => write_text(&mut csv, text),
                Some(_) => match values.get(&address.to_string()) {
                    Some(Ok(value)) if value.is_finite() => {
                        let number = value.to_string();
                        match dialect {
                            SpreadsheetCsvDialect::CommaDot => csv.push_str(&number),
                            SpreadsheetCsvDialect::SemicolonComma => {
                                csv.push_str(&number.replace('.', ","));
                            }
                        }
                    }
                    Some(Err(error)) => write_text(&mut csv, &format!("Error: {error}")),
                    _ => write_text(&mut csv, "Error: No current value"),
                },
            }
        }
        csv.push_str("\r\n");
        check_size(csv.len())?;
    }
    Ok(csv)
}

fn write_text(csv: &mut String, text: &str) {
    csv.push('"');
    if needs_text_marker(text) {
        csv.push('\'');
    }
    csv.push_str(&text.replace('"', "\"\""));
    csv.push('"');
}

fn needs_text_marker(text: &str) -> bool {
    text.starts_with(['\'', '\t', '\r', '\n'])
        || text.trim_start().starts_with(['=', '+', '-', '@'])
}

fn check_size(bytes: usize) -> Result<(), String> {
    if bytes > MAX_CSV_BYTES {
        return Err(format!("CSV exceeds {} KiB", MAX_CSV_BYTES / 1024));
    }
    Ok(())
}
