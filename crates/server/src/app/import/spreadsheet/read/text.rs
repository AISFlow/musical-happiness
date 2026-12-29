//! A CSV or TSV text read into rows: its encoding, its delimiter, and its fields with
//! their quotes.

use encoding_rs::{EUC_KR, Encoding};
use fvoci_model::{SPREADSHEET_MAX_COLUMNS, SPREADSHEET_MAX_ROWS, SpreadsheetEncoding};

use super::{GridRow, check_row, too_large, unreadable};
use crate::error::AppError;

/// A text's characters and its encoding: as its byte order mark says, else UTF-8 where
/// it is, else CP949 (EUC-KR, as the WHATWG Encoding Standard reads it).
///
/// # Errors
///
/// Returns 422 (`spreadsheet_unreadable`) for bytes that are text in none of them.
pub(in crate::app::import::spreadsheet) fn decode_text(
    bytes: &[u8],
) -> Result<(String, SpreadsheetEncoding), AppError> {
    if let Some((encoding, mark)) = Encoding::for_bom(bytes) {
        let (text, malformed) = encoding.decode_without_bom_handling(&bytes[mark..]);
        if malformed {
            return Err(unreadable(format_args!(
                "the file is not well-formed {}",
                encoding.name()
            )));
        }
        let read = if encoding == encoding_rs::UTF_8 {
            SpreadsheetEncoding::Utf8
        } else {
            SpreadsheetEncoding::Utf16
        };
        return Ok((text.into_owned(), read));
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Ok((text.to_owned(), SpreadsheetEncoding::Utf8));
    }
    let (text, malformed) = EUC_KR.decode_without_bom_handling(bytes);
    if malformed {
        return Err(unreadable(
            "the file is text neither in UTF-8 nor in CP949 (EUC-KR): save it as UTF-8 CSV",
        ));
    }
    Ok((text.into_owned(), SpreadsheetEncoding::EucKr))
}

/// The delimiter of a CSV text: of a comma, a semicolon and a tab, the one its first
/// line with something in it has most of outside quotes (a line break in quotes is of
/// the line); a comma where it has none.
pub(super) fn sniff_delimiter(text: &str) -> u8 {
    let mut counts = [0_usize; 3];
    let mut quoted = false;
    let mut something = false;
    for character in text.chars() {
        match character {
            '"' => {
                quoted = !quoted;
                something = true;
            }
            '\n' | '\r' if !quoted => {
                if something {
                    break;
                }
                counts = [0; 3];
            }
            ',' if !quoted => counts[0] += 1,
            ';' if !quoted => counts[1] += 1,
            '\t' if !quoted => counts[2] += 1,
            other => something |= !other.is_whitespace(),
        }
    }
    let delimiters = *b",;\t";
    let most = counts.iter().copied().max().unwrap_or(0);
    if most == 0 {
        return b',';
    }
    counts
        .iter()
        .position(|count| *count == most)
        .map_or(b',', |at| delimiters[at])
}

/// The rows of a CSV or TSV text, read as the `csv` crate reads one of no header and of
/// any width: a field in quotes holds delimiters and line breaks, `""` in it is one
/// quote and what follows its closing quote is part of it; a line ends at `\r`, `\n` or
/// `\r\n`, and a blank line is no row. A row is numbered as a spreadsheet shows it: one
/// past the row before, and one more for each blank line between.
///
/// Only the first [`SPREADSHEET_MAX_COLUMNS`] fields of a row are kept. A field past them
/// with something in it refuses the sheet; a blank one is let go, so a line of thousands
/// of delimiters costs no more than one field.
pub(super) fn read_text_rows(text: &str, delimiter: u8) -> Result<Vec<GridRow>, AppError> {
    let mut reader = TextReader {
        text,
        at: 0,
        line: 1,
        delimiter,
    };
    let mut rows = Vec::new();
    let (mut number, mut next_line) = (0_usize, 1_usize);
    while reader.at < text.len() {
        if reader.newline() {
            continue;
        }
        number = number.saturating_add(reader.line - next_line + 1);
        let row = u32::try_from(number).unwrap_or(u32::MAX);
        let mut cells = Vec::new();
        loop {
            let (cell, more) = reader.field();
            if cells.len() < SPREADSHEET_MAX_COLUMNS {
                cells.push(cell);
            } else if !cell.trim().is_empty() {
                return Err(too_large(format_args!(
                    "row {row} has more than {SPREADSHEET_MAX_COLUMNS} columns"
                )));
            }
            if !more {
                break;
            }
        }
        next_line = reader.line;
        while cells.last().is_some_and(|cell| cell.trim().is_empty()) {
            cells.pop();
        }
        if cells.is_empty() {
            continue;
        }
        check_row(&cells, row)?;
        if rows.len() > SPREADSHEET_MAX_ROWS {
            return Err(too_large(format_args!(
                "the sheet has more than {SPREADSHEET_MAX_ROWS} rows below its header"
            )));
        }
        rows.push(GridRow { number: row, cells });
    }
    Ok(rows)
}

/// Where [`read_text_rows`] is in its text, and on which line.
struct TextReader<'a> {
    text: &'a str,
    /// The byte read next: always at a character's start, as only ASCII is stepped over.
    at: usize,
    line: usize,
    delimiter: u8,
}

impl TextReader<'_> {
    /// Steps over one line break (`\r\n`, `\r` or `\n`), if one is next.
    fn newline(&mut self) -> bool {
        let bytes = self.text.as_bytes();
        match bytes.get(self.at) {
            Some(b'\r') => {
                self.at += if bytes.get(self.at + 1) == Some(&b'\n') {
                    2
                } else {
                    1
                };
            }
            Some(b'\n') => self.at += 1,
            _ => return false,
        }
        self.line += 1;
        true
    }

    /// The field next and whether another follows it in its row: after a delimiter. The
    /// line break that ends the row, if any, is read with it.
    fn field(&mut self) -> (String, bool) {
        let bytes = self.text.as_bytes();
        let mut cell = String::new();
        if bytes.get(self.at) == Some(&b'"') {
            self.at += 1;
            loop {
                let rest = &self.text[self.at..];
                let Some(quote) = rest.find('"') else {
                    self.take(&mut cell, rest.len());
                    break;
                };
                self.take(&mut cell, quote);
                self.at += 1;
                if bytes.get(self.at) != Some(&b'"') {
                    break;
                }
                cell.push('"');
                self.at += 1;
            }
        }
        let delimiter = self.delimiter;
        let tail = bytes[self.at..]
            .iter()
            .position(|&byte| byte == delimiter || matches!(byte, b'\r' | b'\n'))
            .unwrap_or(bytes.len() - self.at);
        cell.push_str(&self.text[self.at..self.at + tail]);
        self.at += tail;
        if bytes.get(self.at) == Some(&delimiter) {
            self.at += 1;
            return (cell, true);
        }
        self.newline();
        (cell, false)
    }

    /// Adds the next `length` bytes, inside quotes, to `cell`, counting their lines.
    fn take(&mut self, cell: &mut String, length: usize) {
        let quoted = &self.text[self.at..self.at + length];
        self.line += quoted.bytes().filter(|&byte| byte == b'\n').count();
        cell.push_str(quoted);
        self.at += length;
    }
}
