//! Positional, literal CSV interchange for the bounded Spreadsheet grid.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Read as _;
use std::path::Path;

use flowsheet_core::units::simple_logical::{
    CellAddress, SPREADSHEET_COLUMNS, SPREADSHEET_ROWS, SpreadsheetCell, SpreadsheetSpec,
};

const MAX_CSV_BYTES: usize = 256 * 1024;

/// Reads a bounded UTF-8 CSV file as a complete replacement sheet.
pub fn read_spreadsheet_csv(path: &Path) -> Result<SpreadsheetSpec, String> {
    let read = || -> std::io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        std::fs::File::open(path)?
            .take((MAX_CSV_BYTES + 1) as u64)
            .read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    let bytes = read().map_err(|e| format!("{}: {e}", path.display()))?;
    parse_spreadsheet_csv(&bytes)
}

/// Imports a headerless grid from A1. Empty unquoted fields leave holes.
/// Quoted fields are text, as are unquoted fields that are not numbers.
pub fn parse_spreadsheet_csv(bytes: &[u8]) -> Result<SpreadsheetSpec, String> {
    check_size(bytes.len())?;
    let text = std::str::from_utf8(bytes).map_err(|e| format!("CSV is not UTF-8: {e}"))?;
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
            let end = rest.find([',', '\r', '\n', '"']).unwrap_or(rest.len());
            if rest[end..].starts_with('"') {
                return Err(location("unexpected quote in an unquoted field"));
            }
            (rest[..end].to_owned(), &rest[end..], false)
        };
        if quoted || !field.is_empty() {
            let cell = if !quoted && let Ok(number) = field.parse::<f64>() {
                if !number.is_finite() {
                    return Err(location("expected a finite number"));
                }
                SpreadsheetCell::Number(number)
            } else {
                SpreadsheetCell::Text(field)
            };
            spec.cells.insert(address, cell);
        }
        if let Some(tail) = next.strip_prefix(',') {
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
            return Err(location("expected a comma or line ending after the field"));
        }
    }
    Ok(spec)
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
    let mut csv = String::new();
    for row in rows.into_iter().take(height) {
        for (column, (address, cell)) in row.into_iter().take(width).enumerate() {
            if column != 0 {
                csv.push(',');
            }
            match cell {
                None => {}
                Some(SpreadsheetCell::Text(text)) => write_text(&mut csv, text),
                Some(_) => match values.get(&address.to_string()) {
                    Some(Ok(value)) if value.is_finite() => {
                        write!(csv, "{value}").expect("write to string")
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
