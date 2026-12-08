//! A tracker's CSV export, read whole: its header and rows, its columns found by name
//! whatever their case, and a name a header repeats (Jira's `Comment`, `Labels`) read
//! as every column of it.

use super::TrackerLimits;
use super::too_many;
use crate::error::AppError;

/// The rows of a CSV export under its header.
#[derive(Debug, Default)]
pub(crate) struct Table {
    headers: Vec<String>,
    rows: Vec<Vec<String>>,
}

impl Table {
    /// Reads `bytes` (UTF-8, its BOM taken off before) as CSV with a header row.
    ///
    /// # Errors
    ///
    /// Returns 400 for text that is no UTF-8 or no CSV, and 413 past the rows
    /// ([`TrackerLimits::issues`]) or columns ([`TrackerLimits::columns`]).
    pub(crate) fn read(bytes: &[u8], limits: &TrackerLimits) -> Result<Self, AppError> {
        let text = std::str::from_utf8(bytes).map_err(|error| {
            AppError::bad_request(format_args!("the CSV export is not UTF-8: {error}"))
        })?;
        let mut reader = csv::ReaderBuilder::new()
            .flexible(true)
            .has_headers(true)
            .from_reader(text.as_bytes());
        let headers: Vec<String> = reader
            .headers()
            .map_err(|error| bad_csv(&error))?
            .iter()
            .map(|header| header.trim().to_owned())
            .collect();
        if headers.len() > limits.columns {
            return Err(too_many("columns", limits.columns));
        }
        let mut rows = Vec::new();
        for record in reader.records() {
            let record = record.map_err(|error| bad_csv(&error))?;
            if record.iter().all(|cell| cell.trim().is_empty()) {
                continue;
            }
            if rows.len() >= limits.issues {
                return Err(too_many("rows", limits.issues));
            }
            if record.len() > limits.columns {
                return Err(too_many("columns", limits.columns));
            }
            rows.push(record.iter().map(str::to_owned).collect());
        }
        Ok(Self { headers, rows })
    }

    /// The rows, in the order of the file.
    pub(crate) fn rows(&self) -> &[Vec<String>] {
        &self.rows
    }

    /// The first column named one of `names`, whatever their case: `None` where none is.
    pub(crate) fn column(&self, names: &[&str]) -> Option<usize> {
        names.iter().find_map(|name| {
            self.headers
                .iter()
                .position(|header| header.eq_ignore_ascii_case(name))
        })
    }

    /// Every column named one of `names`, whatever their case, in the order of the file.
    pub(crate) fn columns(&self, names: &[&str]) -> Vec<usize> {
        (0..self.headers.len())
            .filter(|&at| {
                names
                    .iter()
                    .any(|name| self.headers[at].eq_ignore_ascii_case(name))
            })
            .collect()
    }

    /// Whether the header names every one of `names`.
    pub(crate) fn has_all(&self, names: &[&str]) -> bool {
        names.iter().all(|name| self.column(&[name]).is_some())
    }
}

/// The cell of `row` in `column`, trimmed: `""` where the row or the column has none.
pub(crate) fn cell(row: &[String], column: Option<usize>) -> &str {
    column
        .and_then(|at| row.get(at))
        .map_or("", |text| text.trim())
}

/// The cells of `row` in `columns` that are not blank, trimmed.
pub(crate) fn cells<'a>(row: &'a [String], columns: &[usize]) -> Vec<&'a str> {
    columns
        .iter()
        .filter_map(|&at| row.get(at))
        .map(|text| text.trim())
        .filter(|text| !text.is_empty())
        .collect()
}

fn bad_csv(error: &csv::Error) -> AppError {
    AppError::bad_request(format_args!("the CSV export cannot be read: {error}"))
}
