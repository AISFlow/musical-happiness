//! A spreadsheet file read into the rows of one sheet: a CSV or TSV text in UTF-8 (with
//! or without its byte order mark), UTF-16 (with its mark) or CP949/EUC-KR, or a sheet of
//! an `.xlsx` workbook ([`crate::file_text::read_workbook`]). Every cell is in NFC
//! without control characters but tabs and line breaks, and every bound of
//! [`fvoci_model::spreadsheet_import`] is held.

use encoding_rs::{EUC_KR, Encoding};
use fvoci_model::{
    SPREADSHEET_MAX_BYTES, SPREADSHEET_MAX_CELL_BYTES, SPREADSHEET_MAX_COLUMNS,
    SPREADSHEET_MAX_ROWS, SpreadsheetEncoding, SpreadsheetFormat, SpreadsheetWarningCode,
    SpreadsheetWarnings,
};
use unicode_normalization::UnicodeNormalization as _;

use crate::error::{AppError, Reason};
use crate::file_text::{ReadWorkbookError, is_compound_file, is_encrypted_workbook, read_workbook};

/// The most characters of a header: what a property's name is made of.
pub(super) const MAX_HEADER_CHARS: usize = 200;

/// The start of a ZIP archive, which an `.xlsx` workbook is.
const ZIP_SIGNATURE: &[u8] = b"PK\x03\x04";

/// One row of a sheet with something in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct GridRow {
    /// Its number in the sheet, counted from 1.
    pub(super) number: u32,
    /// Its cells, from the first column to its last with something in it.
    pub(super) cells: Vec<String>,
}

impl GridRow {
    /// The text of the cell of column `index`, empty past the row's last.
    pub(super) fn cell(&self, index: usize) -> &str {
        self.cells.get(index).map_or("", String::as_str)
    }
}

/// A sheet read: its header and the rows below it with something in them.
#[derive(Debug, Clone)]
pub(super) struct Grid {
    pub(super) format: SpreadsheetFormat,
    pub(super) encoding: SpreadsheetEncoding,
    /// The names of the workbook's sheets; one, the file's name without its extension,
    /// for a text.
    pub(super) sheets: Vec<String>,
    pub(super) selected_sheet: String,
    /// The header of each column, none empty and no two alike.
    pub(super) headers: Vec<String>,
    pub(super) rows: Vec<GridRow>,
    /// The rows between the header and the last row with nothing in them.
    pub(super) skipped_empty_rows: u32,
    pub(super) warnings: SpreadsheetWarnings,
}

/// A refusal of a file as no spreadsheet the server reads (422 `spreadsheet_unsupported`).
fn unsupported(message: impl std::fmt::Display) -> AppError {
    AppError::unprocessable_entity(message).with_reason(Reason::SpreadsheetUnsupported)
}

/// A refusal of a spreadsheet that cannot be read (422 `spreadsheet_unreadable`).
fn unreadable(message: impl std::fmt::Display) -> AppError {
    AppError::unprocessable_entity(message).with_reason(Reason::SpreadsheetUnreadable)
}

/// A refusal of a spreadsheet past a bound (422 `spreadsheet_too_large`).
fn too_large(message: impl std::fmt::Display) -> AppError {
    AppError::unprocessable_entity(message).with_reason(Reason::SpreadsheetTooLarge)
}

/// What a file is read as, by its name and its first bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text { tabs: bool },
    Workbook,
}

/// The file's extension, in lowercase.
fn extension(file_name: &str) -> String {
    file_name
        .rsplit_once('.')
        .map_or_else(String::new, |(_, extension)| extension.to_ascii_lowercase())
}

/// The file's name without its extension, in NFC.
pub(super) fn file_stem(file_name: &str) -> String {
    let base = file_name.rsplit(['/', '\\']).next().unwrap_or(file_name);
    let stem = base.rsplit_once('.').map_or(base, |(stem, _)| stem);
    stem.nfc()
        .filter(|character| !character.is_control())
        .collect::<String>()
        .trim()
        .to_owned()
}

fn kind_of(file_name: &str, bytes: &[u8]) -> Result<Kind, AppError> {
    if is_encrypted_workbook(bytes) {
        return Err(AppError::unprocessable_entity(
            "the workbook is encrypted with a password: save it without one and try again",
        )
        .with_reason(Reason::SpreadsheetEncrypted));
    }
    if is_compound_file(bytes) {
        return Err(unsupported(
            "the file is a workbook of Excel 97–2003 (.xls): save it as .xlsx or .csv",
        ));
    }
    if bytes.starts_with(ZIP_SIGNATURE) {
        return Ok(Kind::Workbook);
    }
    match extension(file_name).as_str() {
        "xlsx" | "xlsm" => Err(unreadable(
            "the file is no .xlsx workbook: it is no ZIP archive",
        )),
        "tsv" | "tab" => Ok(Kind::Text { tabs: true }),
        "csv" | "txt" | "" => Ok(Kind::Text { tabs: false }),
        other => Err(unsupported(format_args!(
            "a .{other} file is no spreadsheet the server reads: send .csv, .tsv or .xlsx"
        ))),
    }
}

/// Reads the sheet `sheet` (or the first with cells) of the file `file_name`.
///
/// # Errors
///
/// Returns 422 (`spreadsheet_unsupported`, `spreadsheet_encrypted`,
/// `spreadsheet_unreadable`, `spreadsheet_too_large`, `spreadsheet_sheet_missing`) for a
/// file that is no spreadsheet the server reads, cannot be read, is past a bound, or
/// has no sheet of the name, and for a sheet with nothing in it.
pub(super) fn read_grid(
    file_name: &str,
    bytes: &[u8],
    sheet: Option<&str>,
) -> Result<Grid, AppError> {
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > SPREADSHEET_MAX_BYTES {
        return Err(
            AppError::payload_too_large(SPREADSHEET_MAX_BYTES).with_reason(Reason::FileTooLarge)
        );
    }
    let stem = file_stem(file_name);
    let (raw, mut sheet_of) = match kind_of(file_name, bytes)? {
        Kind::Workbook => {
            let workbook = read_workbook(bytes, sheet).map_err(workbook_refusal)?;
            let mut warnings = SpreadsheetWarnings::new();
            if workbook.formula_cells > 0 {
                warnings.push(
                    SpreadsheetWarningCode::FormulaValue,
                    None,
                    None,
                    format!(
                        "{} cells hold formulas: the values they had when the workbook was last \
                         saved are read",
                        workbook.formula_cells
                    ),
                );
            }
            let rows = workbook
                .rows
                .into_iter()
                .map(|row| GridRow {
                    number: row.number,
                    cells: row.cells,
                })
                .collect();
            let sheets = Sheets {
                format: SpreadsheetFormat::Xlsx,
                encoding: SpreadsheetEncoding::Utf8,
                names: workbook.sheet_names,
                selected: workbook.selected,
                warnings,
            };
            (rows, sheets)
        }
        Kind::Text { tabs } => {
            let (text, encoding) = decode_text(bytes)?;
            let delimiter = if tabs { b'\t' } else { sniff_delimiter(&text) };
            if let Some(asked) = sheet.filter(|asked| asked.nfc().collect::<String>() != stem) {
                return Err(AppError::unprocessable_entity(format_args!(
                    "the file has no sheet named {asked:?}"
                ))
                .with_reason(Reason::SpreadsheetSheetMissing));
            }
            let sheets = Sheets {
                format: if delimiter == b'\t' {
                    SpreadsheetFormat::Tsv
                } else {
                    SpreadsheetFormat::Csv
                },
                encoding,
                names: vec![stem.clone()],
                selected: stem,
                warnings: SpreadsheetWarnings::new(),
            };
            (read_text_rows(&text, delimiter)?, sheets)
        }
    };
    let grid_rows = clean_rows(raw, &mut sheet_of.warnings)?;
    grid_of(grid_rows, sheet_of)
}

/// What a sheet is besides its rows.
struct Sheets {
    format: SpreadsheetFormat,
    encoding: SpreadsheetEncoding,
    names: Vec<String>,
    selected: String,
    warnings: SpreadsheetWarnings,
}

fn workbook_refusal(error: ReadWorkbookError) -> AppError {
    match error {
        ReadWorkbookError::Encrypted => AppError::unprocessable_entity(error.to_string())
            .with_reason(Reason::SpreadsheetEncrypted),
        ReadWorkbookError::NotWorkbook => unsupported(error),
        ReadWorkbookError::Corrupt => unreadable(error),
        ReadWorkbookError::NoSuchSheet(_) => AppError::unprocessable_entity(error.to_string())
            .with_reason(Reason::SpreadsheetSheetMissing),
        ReadWorkbookError::Unpacked
        | ReadWorkbookError::TooManySheets
        | ReadWorkbookError::TooManyColumns
        | ReadWorkbookError::TooManyRows
        | ReadWorkbookError::CellTooLarge(_)
        | ReadWorkbookError::TooMuchText => too_large(error),
    }
}

/// A text's characters and its encoding: as its byte order mark says, else UTF-8 where
/// it is, else CP949 (EUC-KR, as the WHATWG Encoding Standard reads it).
///
/// # Errors
///
/// Returns 422 (`spreadsheet_unreadable`) for bytes that are text in none of them.
pub(super) fn decode_text(bytes: &[u8]) -> Result<(String, SpreadsheetEncoding), AppError> {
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
fn sniff_delimiter(text: &str) -> u8 {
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

/// The rows of a CSV text with something in them, numbered as a spreadsheet numbers them:
/// a blank line is a row, a line break in a quoted cell is none.
fn read_text_rows(text: &str, delimiter: u8) -> Result<Vec<GridRow>, AppError> {
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .delimiter(delimiter)
        .from_reader(text.as_bytes());
    let mut rows = Vec::new();
    let mut record = csv::StringRecord::new();
    let mut number: u32 = 0;
    // Where the content of the record read last ends: what is between it and the next
    // record's first character are line breaks, its own and those of blank lines.
    let mut content_end: Option<usize> = None;
    loop {
        let read = reader.read_record(&mut record).map_err(|error| {
            unreadable(format_args!(
                "the text could not be read as CSV after row {number}: {error}"
            ))
        })?;
        if !read {
            break;
        }
        let begun = record.position().map_or(0, byte_of);
        let first = begun.saturating_add(newlines_at(text.as_bytes(), begun));
        let breaks = line_breaks(text.as_bytes(), content_end.unwrap_or(0).min(first), first);
        number = match content_end {
            None => breaks.saturating_add(1),
            Some(_) => number.saturating_add(breaks.max(1)),
        };
        let end = byte_of(reader.position()).min(text.len()).max(first);
        content_end = Some(end - newlines_before(&text.as_bytes()[first..end]));
        // The width up to its last field with something in it, known before a field is copied.
        let width = (0..record.len())
            .rev()
            .find(|&at| record.get(at).is_some_and(|cell| !cell.trim().is_empty()))
            .map_or(0, |last| last + 1);
        if width == 0 {
            continue;
        }
        if width > SPREADSHEET_MAX_COLUMNS {
            return Err(too_large(format_args!(
                "row {number} has more than {SPREADSHEET_MAX_COLUMNS} columns"
            )));
        }
        let cells: Vec<String> = record.iter().take(width).map(str::to_owned).collect();
        check_row(&cells, number)?;
        if rows.len() > SPREADSHEET_MAX_ROWS {
            return Err(too_large(format_args!(
                "the sheet has more than {SPREADSHEET_MAX_ROWS} rows below its header"
            )));
        }
        rows.push(GridRow { number, cells });
    }
    Ok(rows)
}

fn byte_of(position: &csv::Position) -> usize {
    usize::try_from(position.byte()).unwrap_or(usize::MAX)
}

/// How many line-break bytes (`\r`, `\n`) come at `from` in `bytes`.
fn newlines_at(bytes: &[u8], from: usize) -> usize {
    bytes.get(from..).map_or(0, |rest| {
        rest.iter()
            .take_while(|byte| matches!(byte, b'\r' | b'\n'))
            .count()
    })
}

/// How many line-break bytes end `bytes`: the terminator the reader has read past.
fn newlines_before(bytes: &[u8]) -> usize {
    bytes
        .iter()
        .rev()
        .take_while(|byte| matches!(byte, b'\r' | b'\n'))
        .count()
}

/// The line breaks of `bytes[from..to]`: `\r\n`, `\n` or `\r`, each one.
fn line_breaks(bytes: &[u8], from: usize, to: usize) -> u32 {
    let gap = bytes.get(from..to).unwrap_or_default();
    let count = gap
        .iter()
        .enumerate()
        .filter(|(at, byte)| {
            **byte == b'\n' || (**byte == b'\r' && gap.get(at + 1) != Some(&b'\n'))
        })
        .count();
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// Refuses a row past the bounds of columns and of a cell.
fn check_row(cells: &[String], number: u32) -> Result<(), AppError> {
    if cells.len() > SPREADSHEET_MAX_COLUMNS {
        return Err(too_large(format_args!(
            "row {number} has more than {SPREADSHEET_MAX_COLUMNS} columns"
        )));
    }
    if let Some(column) = cells
        .iter()
        .position(|cell| cell.len() > SPREADSHEET_MAX_CELL_BYTES)
    {
        return Err(too_large(format_args!(
            "the cell of row {number}, column {} holds more than {SPREADSHEET_MAX_CELL_BYTES} \
             bytes",
            column + 1
        )));
    }
    Ok(())
}

/// The rows with each cell in NFC, its line breaks as `\n`, and without the control
/// characters it had besides tabs and line breaks, which a warning counts. A row left
/// with nothing in it goes; the others keep their numbers.
///
/// # Errors
///
/// Returns 422 `spreadsheet_too_large` for a cell that NFC makes longer than a cell may
/// be.
fn clean_rows(
    rows: Vec<GridRow>,
    warnings: &mut SpreadsheetWarnings,
) -> Result<Vec<GridRow>, AppError> {
    let mut removed: u64 = 0;
    let mut first_row = None;
    let mut cleaned = Vec::with_capacity(rows.len());
    for row in rows {
        let mut cells = Vec::with_capacity(row.cells.len());
        for (column, cell) in row.cells.iter().enumerate() {
            let (text, count) = clean_cell(cell);
            if count > 0 {
                removed = removed.saturating_add(count);
                first_row.get_or_insert(row.number);
            }
            if text.len() > SPREADSHEET_MAX_CELL_BYTES {
                return Err(too_large(format_args!(
                    "the cell of row {}, column {} holds more than \
                     {SPREADSHEET_MAX_CELL_BYTES} bytes in NFC",
                    row.number,
                    column + 1
                )));
            }
            cells.push(text);
        }
        while cells.last().is_some_and(|cell| cell.trim().is_empty()) {
            cells.pop();
        }
        if !cells.is_empty() {
            cleaned.push(GridRow {
                number: row.number,
                cells,
            });
        }
    }
    if removed > 0 {
        warnings.push(
            SpreadsheetWarningCode::ControlCharacters,
            first_row,
            None,
            format!("{removed} control characters were removed"),
        );
    }
    Ok(cleaned)
}

/// A cell's text as [`clean_rows`] makes it, and how many characters it lost.
fn clean_cell(cell: &str) -> (String, u64) {
    let mut removed = 0_u64;
    let mut kept = String::with_capacity(cell.len());
    let mut characters = cell.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\r' => {
                if characters.peek() != Some(&'\n') {
                    kept.push('\n');
                }
            }
            '\t' | '\n' => kept.push(character),
            other if other.is_control() || other == '\u{feff}' => removed += 1,
            other => kept.push(other),
        }
    }
    (kept.nfc().collect(), removed)
}

/// The grid of rows: the first is the header, named as [`headers_of`] names it.
fn grid_of(mut rows: Vec<GridRow>, sheets: Sheets) -> Result<Grid, AppError> {
    if rows.is_empty() {
        return Err(AppError::unprocessable_entity(format_args!(
            "the sheet {:?} has nothing in it",
            sheets.selected
        ))
        .with_reason(Reason::SpreadsheetEmpty));
    }
    let header = rows.remove(0);
    let width = rows
        .iter()
        .map(|row| row.cells.len())
        .chain([header.cells.len()])
        .max()
        .unwrap_or(0);
    let Sheets {
        format,
        encoding,
        names,
        selected,
        mut warnings,
    } = sheets;
    let headers = headers_of(&header, width, &mut warnings);
    let skipped_empty_rows = rows.last().map_or(0, |last| {
        let between = last.number.saturating_sub(header.number);
        let rows_between = u32::try_from(rows.len()).unwrap_or(u32::MAX);
        between.saturating_sub(rows_between)
    });
    Ok(Grid {
        format,
        encoding,
        sheets: names,
        selected_sheet: selected,
        headers,
        rows,
        skipped_empty_rows,
        warnings,
    })
}

/// The column's letters as a spreadsheet names it: `A` for 0, `AA` for 26.
pub(super) fn column_letters(index: usize) -> String {
    let mut letters = Vec::new();
    let mut rest = index + 1;
    while rest > 0 {
        let digit = (rest - 1) % 26;
        letters.push(char::from(b'A' + u8::try_from(digit).unwrap_or(0)));
        rest = (rest - 1) / 26;
    }
    letters.iter().rev().collect()
}

/// The headers of `width` columns: the header row's text of each, without white space
/// around it, cut to [`MAX_HEADER_CHARS`]; an empty one named by its column's letters, a
/// repeated one numbered (`Name (2)`), each with a warning.
fn headers_of(header: &GridRow, width: usize, warnings: &mut SpreadsheetWarnings) -> Vec<String> {
    let mut headers: Vec<String> = Vec::with_capacity(width);
    for index in 0..width {
        let text: String = header
            .cell(index)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(MAX_HEADER_CHARS)
            .collect();
        let column = u32::try_from(index).ok();
        let base = if text.is_empty() {
            let letters = column_letters(index);
            warnings.push(
                SpreadsheetWarningCode::HeaderRenamed,
                Some(header.number),
                column,
                format!("column {letters} has no header: it is named {letters}"),
            );
            letters
        } else {
            text
        };
        let mut name = base.clone();
        let mut count = 1_usize;
        while headers
            .iter()
            .any(|seen| seen.to_lowercase() == name.to_lowercase())
        {
            count += 1;
            name = format!("{base} ({count})");
        }
        if count > 1 {
            warnings.push(
                SpreadsheetWarningCode::HeaderRenamed,
                Some(header.number),
                column,
                format!("the header {base:?} is repeated: this one is named {name:?}"),
            );
        }
        headers.push(name);
    }
    headers
}
