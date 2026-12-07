//! RFC-4180 / Anki-compatible quoted TSV cell formatting, record parsing, and lossless
//! spreadsheet formula-prefix guarding.

use std::borrow::Cow;

use crate::csv_cell::runs_as_formula;

use super::{ANKI_TSV_MAX_COLUMNS, AnkiTsvError};

/// Returns whether `text` requires a leading apostrophe to keep spreadsheets from running
/// it as a formula while remaining bijectively reversible on re-import.
///
/// Checking `runs_as_formula` after stripping all leading `'` characters guarantees an
/// exact bijection:
/// - `=x` -> `'=x` -> `=x`
/// - `'+` -> `''+` -> `'+`
/// - `''=x` -> `'''=x` -> `''=x`
/// - `'quoted'` -> `'quoted'` -> `'quoted'`
#[must_use]
pub(super) fn needs_formula_apostrophe(text: &str) -> bool {
    runs_as_formula(text.trim_start_matches('\''))
}

/// Reverses one leading formula-guard apostrophe added by [`write_export_cell`].
#[must_use]
pub(super) fn unguard_formula_cell(text: &str) -> &str {
    text.strip_prefix('\'')
        .filter(|rest| needs_formula_apostrophe(rest))
        .unwrap_or(text)
}

/// Appends one Anki-compatible TSV cell to `out`, preserving backslashes verbatim,
/// stripping disallowed control characters, applying the lossless apostrophe formula
/// guard, and RFC-quoting any cell containing `\t`, `\n`, `\r`, or `"`.
pub(super) fn write_export_cell(out: &mut String, raw: &str) {
    let cleaned: Cow<'_, str> = if raw
        .chars()
        .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'))
    {
        Cow::Owned(
            raw.chars()
                .filter(|&ch| !ch.is_control() || matches!(ch, '\n' | '\r' | '\t'))
                .collect(),
        )
    } else {
        Cow::Borrowed(raw)
    };
    let guard = needs_formula_apostrophe(&cleaned);
    let needs_quotes = cleaned
        .bytes()
        .any(|b| matches!(b, b'\t' | b'\n' | b'\r' | b'"'));

    if !needs_quotes {
        if guard {
            out.push('\'');
        }
        out.push_str(&cleaned);
        return;
    }

    out.push('"');
    if guard {
        out.push('\'');
    }
    let mut start = 0;
    for (idx, b) in cleaned.bytes().enumerate() {
        if b == b'"' {
            out.push_str(&cleaned[start..idx]);
            out.push_str("\"\"");
            start = idx + 1;
        }
    }
    out.push_str(&cleaned[start..]);
    out.push('"');
}

/// One parsed logical item from an Anki `.tsv` document.
pub(super) enum TsvRecord<'a> {
    /// Unquoted `#key:value` directive or `#` comment line (without leading `#`).
    Directive(&'a str),
    /// Tab-separated data row with RFC-unquoted fields and 1-based starting line number.
    Row { line_no: usize, cols: Vec<String> },
}

/// Linear-time scanner splitting an Anki `.tsv` document into directives and RFC-quoted
/// data records (splitting records on unquoted newlines only).
pub(super) struct TsvRecordScanner<'a> {
    input: &'a str,
    pos: usize,
    line_no: usize,
}

impl<'a> TsvRecordScanner<'a> {
    #[must_use]
    pub(super) const fn new(input: &'a str) -> Self {
        Self {
            input,
            pos: 0,
            line_no: 1,
        }
    }

    pub(super) fn next_record(&mut self) -> Result<Option<TsvRecord<'a>>, AnkiTsvError> {
        while self.pos < self.input.len() {
            let line_end = self.input[self.pos..]
                .find('\n')
                .map_or(self.input.len(), |rel| self.pos + rel);
            let raw_line = self.input[self.pos..line_end]
                .strip_suffix('\r')
                .unwrap_or(&self.input[self.pos..line_end]);
            if raw_line.trim().is_empty() {
                self.pos = (line_end + 1).min(self.input.len());
                self.line_no += 1;
                continue;
            }
            if let Some(directive) = raw_line.strip_prefix('#') {
                self.pos = (line_end + 1).min(self.input.len());
                self.line_no += 1;
                return Ok(Some(TsvRecord::Directive(directive)));
            }
            return self.parse_data_record().map(Some);
        }
        Ok(None)
    }

    fn parse_data_record(&mut self) -> Result<TsvRecord<'a>, AnkiTsvError> {
        let bytes = self.input.as_bytes();
        let start_line = self.line_no;
        let mut cols = Vec::with_capacity(5);
        loop {
            if cols.len() >= ANKI_TSV_MAX_COLUMNS {
                return Err(AnkiTsvError::TooManyColumns {
                    line: start_line,
                    columns: cols.len() + 1,
                    limit: ANKI_TSV_MAX_COLUMNS,
                });
            }
            let field = if self.pos < bytes.len() && bytes[self.pos] == b'"' {
                self.parse_quoted_field()
            } else {
                self.parse_unquoted_field()
            };
            cols.push(field);
            match bytes.get(self.pos).copied() {
                Some(b'\t') => {
                    self.pos += 1;
                }
                Some(b'\r') => {
                    self.pos += if bytes.get(self.pos + 1) == Some(&b'\n') {
                        2
                    } else {
                        1
                    };
                    self.line_no += 1;
                    break;
                }
                Some(b'\n') => {
                    self.pos += 1;
                    self.line_no += 1;
                    break;
                }
                _ => break,
            }
        }
        Ok(TsvRecord::Row {
            line_no: start_line,
            cols,
        })
    }

    fn parse_quoted_field(&mut self) -> String {
        let bytes = self.input.as_bytes();
        self.pos += 1; // skip opening quote
        let mut out = String::new();
        let mut chunk_start = self.pos;
        while self.pos < bytes.len() {
            match bytes[self.pos] {
                b'"' => {
                    out.push_str(&self.input[chunk_start..self.pos]);
                    if bytes.get(self.pos + 1) == Some(&b'"') {
                        out.push('"');
                        self.pos += 2;
                        chunk_start = self.pos;
                    } else {
                        self.pos += 1;
                        let tail_start = self.pos;
                        while self.pos < bytes.len() && !is_unquoted_delimiter(bytes, self.pos) {
                            self.pos += 1;
                        }
                        if self.pos > tail_start {
                            out.push_str(&self.input[tail_start..self.pos]);
                        }
                        return out;
                    }
                }
                b'\r' if bytes.get(self.pos + 1) == Some(&b'\n') => {
                    out.push_str(&self.input[chunk_start..self.pos]);
                    out.push('\n');
                    self.pos += 2;
                    self.line_no += 1;
                    chunk_start = self.pos;
                }
                b'\n' => {
                    self.pos += 1;
                    self.line_no += 1;
                }
                _ => {
                    self.pos += 1;
                }
            }
        }
        out.push_str(&self.input[chunk_start..self.pos]);
        out
    }

    fn parse_unquoted_field(&mut self) -> String {
        let bytes = self.input.as_bytes();
        let start = self.pos;
        while self.pos < bytes.len() && !is_unquoted_delimiter(bytes, self.pos) {
            self.pos += 1;
        }
        self.input[start..self.pos].to_owned()
    }
}

fn is_unquoted_delimiter(bytes: &[u8], pos: usize) -> bool {
    matches!(bytes[pos], b'\t' | b'\n')
        || (bytes[pos] == b'\r' && matches!(bytes.get(pos + 1), Some(&b'\n') | None))
}
