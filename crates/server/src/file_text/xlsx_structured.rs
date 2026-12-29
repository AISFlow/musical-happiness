//! The cells of one sheet of an OOXML workbook (`.xlsx`), read within bounds.
//!
//! The workbook's parts are found as the package says (`_rels/.rels`, then the
//! workbook's relationships), so a sheet is the part its `r:id` names, wherever it
//! is. A cell's text is what it shows as text: a shared or inline string (without the
//! phonetic runs of `<rPh>`), a formula's value as last saved (the formula itself is
//! never read), `TRUE` or `FALSE`, a number, or, where its style (`cellXfs`) formats it
//! as a day, that day as `YYYY-MM-DD` (from either of the workbook's date systems,
//! with the 1900 system's day that never was), and as a time of day, `HH:MM`. Every
//! part is read with [`parse_xml_strict`] against one budget of unpacked bytes, and
//! every bound of [`fvoci_model::spreadsheet_import`] is held while the cells are read.

use std::collections::HashMap;
use std::io::Cursor;

use format::NumberFormat;
use fvoci_model::{
    SPREADSHEET_MAX_CELL_BYTES, SPREADSHEET_MAX_COLUMNS, SPREADSHEET_MAX_ROWS,
    SPREADSHEET_MAX_SHEETS, SPREADSHEET_MAX_TEXT_BYTES, SPREADSHEET_MAX_UNPACKED_BYTES,
};
use sheet::{ReadSheet, SheetHandler};
use unicode_normalization::UnicodeNormalization as _;
use zip::ZipArchive;

use super::cfb::{CFB_SIGNATURE, Cfb};
use super::document::zip_entry_is_encrypted;
use super::xml_strict::{StructuredXmlHandler, XmlStrictError, parse_xml_strict};
use super::zip_docs::{MAX_ZIP_ENTRIES, entry_names};
use super::zip_guard::open_zip_slice;
use parts::{
    NumberKind, Relationship, RelationshipsHandler, SharedStrings, SharedStringsHandler,
    StylesHandler, WorkbookHandler,
};

/// The most cell formats (`cellXfs`) read of a workbook's styles.
const MAX_CELL_FORMATS: usize = 65_536;
/// The most shared strings read of a workbook.
const MAX_SHARED_STRINGS: usize = 1_048_576;
/// The last day of year 9999 as a serial number of the 1900 date system.
const MAX_SERIAL_DAY: f64 = 2_958_465.0;

/// Why a workbook's cells are not read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum ReadWorkbookError {
    /// A part of it is encrypted.
    #[error("the workbook is encrypted")]
    Encrypted,
    /// It is no OOXML workbook.
    #[error("the file is no .xlsx workbook")]
    NotWorkbook,
    /// A part of it is corrupt, truncated or not well-formed.
    #[error("the workbook is corrupt or truncated")]
    Corrupt,
    /// Its parts unpack to more than [`SPREADSHEET_MAX_UNPACKED_BYTES`].
    #[error("the workbook unpacks to more than {SPREADSHEET_MAX_UNPACKED_BYTES} bytes")]
    Unpacked,
    /// It has more than [`SPREADSHEET_MAX_SHEETS`] sheets.
    #[error("the workbook has more than {SPREADSHEET_MAX_SHEETS} sheets")]
    TooManySheets,
    /// It has no sheet of the name asked for, or none at all.
    #[error("the workbook has no sheet named {0:?}")]
    NoSuchSheet(String),
    /// The sheet has something in a column past [`SPREADSHEET_MAX_COLUMNS`].
    #[error("the sheet has more than {SPREADSHEET_MAX_COLUMNS} columns")]
    TooManyColumns,
    /// The sheet has more than [`SPREADSHEET_MAX_ROWS`] rows below its header.
    #[error("the sheet has more than {SPREADSHEET_MAX_ROWS} rows below its header")]
    TooManyRows,
    /// A cell holds more than [`SPREADSHEET_MAX_CELL_BYTES`].
    #[error("cell {0} holds more than {SPREADSHEET_MAX_CELL_BYTES} bytes")]
    CellTooLarge(String),
    /// The cells hold more than [`SPREADSHEET_MAX_TEXT_BYTES`] together.
    #[error("the cells of the sheet hold more than {SPREADSHEET_MAX_TEXT_BYTES} bytes")]
    TooMuchText,
}

impl ReadWorkbookError {
    /// Whether it is a bound of one sheet (its columns, rows, a cell, its text), which
    /// another sheet of the workbook may keep.
    fn is_of_the_sheet(&self) -> bool {
        matches!(
            self,
            Self::TooManyColumns | Self::TooManyRows | Self::CellTooLarge(_) | Self::TooMuchText
        )
    }
}

impl From<XmlStrictError> for ReadWorkbookError {
    fn from(error: XmlStrictError) -> Self {
        match error {
            XmlStrictError::BudgetExhausted => Self::Unpacked,
            XmlStrictError::Io | XmlStrictError::Malformed | XmlStrictError::Handler(_) => {
                Self::Corrupt
            }
        }
    }
}

/// Whether `bytes` are a compound file (CFB): a workbook of Excel 97–2003 (`.xls`), or
/// an encrypted OOXML workbook ([`is_encrypted_workbook`]).
#[must_use]
pub(crate) fn is_compound_file(bytes: &[u8]) -> bool {
    bytes.starts_with(&CFB_SIGNATURE)
}

/// Whether `bytes` are an OOXML workbook encrypted with a password: a compound file
/// holding an `EncryptedPackage` stream.
#[must_use]
pub(crate) fn is_encrypted_workbook(bytes: &[u8]) -> bool {
    is_compound_file(bytes)
        && Cfb::parse(bytes).is_some_and(|cfb| cfb.root_stream("EncryptedPackage").is_some())
}

/// One row of a sheet with something in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SheetRow {
    /// Its number in the sheet, counted from 1.
    pub(crate) number: u32,
    /// The text of its cells, from column A to its last with something in it.
    pub(crate) cells: Vec<String>,
}

/// One sheet of a workbook, read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WorkbookSheet {
    /// The names of the workbook's worksheets, in its order, in NFC.
    pub(crate) sheet_names: Vec<String>,
    /// The name of the sheet read.
    pub(crate) selected: String,
    /// Its rows with something in them, in order.
    pub(crate) rows: Vec<SheetRow>,
    /// How many of its cells hold a formula, whose value as last saved was read.
    pub(crate) formula_cells: u32,
    /// The visible sheets before it that were past a bound of their own, and why: with
    /// no sheet asked for, they are passed over for the first that fits.
    pub(crate) passed_over: Vec<(String, ReadWorkbookError)>,
}

/// One worksheet as the workbook lists it.
#[derive(Debug, Clone)]
struct SheetEntry {
    name: String,
    part: String,
    hidden: bool,
}

/// Reads the sheet named `sheet` of the workbook `bytes`, or, without a name, its first
/// visible sheet with something in it (else its first).
///
/// # Errors
///
/// Returns a [`ReadWorkbookError`] for a file that is no workbook, an encrypted, corrupt
/// or oversized one, a name it has no sheet of, and a sheet past a bound.
pub(crate) fn read_workbook(
    bytes: &[u8],
    sheet: Option<&str>,
) -> Result<WorkbookSheet, ReadWorkbookError> {
    let mut archive = open_zip_slice(bytes, MAX_ZIP_ENTRIES).map_err(|err| {
        if err.is_too_many_entries() {
            ReadWorkbookError::Unpacked
        } else {
            ReadWorkbookError::NotWorkbook
        }
    })?;
    let names = entry_names(&archive);
    let mut package = Package {
        archive: &mut archive,
        names: &names,
        budget: SPREADSHEET_MAX_UNPACKED_BYTES,
    };
    let workbook_part = package
        .relationships("_rels/.rels", "")?
        .into_iter()
        .find(|rel| rel.kind.ends_with("/officeDocument"))
        .map_or_else(|| "xl/workbook.xml".to_owned(), |rel| rel.target);
    if package.find(&workbook_part).is_none() {
        return Err(ReadWorkbookError::NotWorkbook);
    }
    let mut workbook = WorkbookHandler::default();
    let parsed = package.parse(&workbook_part, &mut workbook);
    settle(parsed, workbook.failure.take())?;
    let rels = package.relationships(&relationships_of(&workbook_part), &workbook_part)?;
    let by_id: HashMap<&str, &Relationship> =
        rels.iter().map(|rel| (rel.id.as_str(), rel)).collect();
    let sheets: Vec<SheetEntry> = workbook
        .sheets
        .iter()
        .filter_map(|listed| {
            let rel = by_id.get(listed.rel_id.as_str())?;
            rel.kind.ends_with("/worksheet").then(|| SheetEntry {
                name: listed.name.nfc().collect(),
                part: rel.target.clone(),
                hidden: listed.hidden,
            })
        })
        .collect();
    let shared = match rels.iter().find(|rel| rel.kind.ends_with("/sharedStrings")) {
        Some(rel) => package.shared_strings(&rel.target)?,
        None => SharedStrings::default(),
    };
    let formats = match rels.iter().find(|rel| rel.kind.ends_with("/styles")) {
        Some(rel) => package.cell_formats(&rel.target)?,
        None => Vec::new(),
    };
    let context = CellContext {
        shared: &shared,
        formats: &formats,
        days: workbook.days,
    };
    let sheet_names: Vec<String> = sheets.iter().map(|entry| entry.name.clone()).collect();
    let selected = select_sheet(&mut package, &sheets, sheet, &context)?;
    Ok(WorkbookSheet {
        sheet_names,
        selected: selected.name,
        rows: selected.read.rows,
        formula_cells: selected.read.formulas,
        passed_over: selected.passed_over,
    })
}

/// The reason a handler gave for stopping, before the parser's.
fn settle(
    parsed: Result<(), ReadWorkbookError>,
    failure: Option<ReadWorkbookError>,
) -> Result<(), ReadWorkbookError> {
    failure.map_or(parsed, Err)
}

/// A sheet chosen and read, and the sheets passed over before it.
struct Selected {
    name: String,
    read: ReadSheet,
    passed_over: Vec<(String, ReadWorkbookError)>,
}

/// The sheet asked for by name, or the first visible one with something in it
/// ([`has_something`]). A visible sheet past a bound of its own is passed over for the
/// next; where none fits, the first one's bound is the answer.
fn select_sheet(
    package: &mut Package<'_, '_>,
    sheets: &[SheetEntry],
    asked: Option<&str>,
    context: &CellContext<'_>,
) -> Result<Selected, ReadWorkbookError> {
    let selected = |name: &str, read, passed_over| Selected {
        name: name.to_owned(),
        read,
        passed_over,
    };
    if let Some(asked) = asked {
        let asked: String = asked.nfc().collect();
        let entry = sheets
            .iter()
            .find(|entry| entry.name == asked)
            .ok_or_else(|| ReadWorkbookError::NoSuchSheet(asked.clone()))?;
        let read = package.sheet(&entry.part, context)?;
        return Ok(selected(&entry.name, read, Vec::new()));
    }
    let first = sheets
        .first()
        .ok_or_else(|| ReadWorkbookError::NoSuchSheet(String::new()))?;
    let mut passed_over = Vec::new();
    for entry in sheets.iter().filter(|entry| !entry.hidden) {
        match package.sheet(&entry.part, context) {
            Ok(read) if has_something(&read) => {
                return Ok(selected(&entry.name, read, passed_over));
            }
            Ok(_) => {}
            Err(error) if error.is_of_the_sheet() => passed_over.push((entry.name.clone(), error)),
            Err(error) => return Err(error),
        }
    }
    if let Some((_, error)) = passed_over.into_iter().next() {
        return Err(error);
    }
    // No visible sheet has cells: the first is read, hidden as it may be (one visible
    // was read above, and has none).
    let read = if first.hidden {
        package.sheet(&first.part, context)?
    } else {
        ReadSheet::default()
    };
    Ok(selected(&first.name, read, Vec::new()))
}

/// Whether a sheet has something in it once a reader leaves out the control characters
/// and the byte order marks its cells hold: a character that is none of those and no
/// white space. A sheet of nothing else is passed over as one with no cells is.
fn has_something(read: &ReadSheet) -> bool {
    read.rows.iter().any(|row| {
        row.cells.iter().any(|cell| {
            cell.chars().any(|character| {
                !character.is_control() && !character.is_whitespace() && character != '\u{feff}'
            })
        })
    })
}

/// The archive of a workbook and what is left of its budget of unpacked bytes.
struct Package<'a, 'b> {
    archive: &'a mut ZipArchive<Cursor<&'b [u8]>>,
    names: &'a [String],
    budget: u64,
}

impl Package<'_, '_> {
    /// The name of the entry of `part`, matched without case where it is not exact.
    fn find(&self, part: &str) -> Option<String> {
        self.names
            .iter()
            .find(|name| *name == part)
            .or_else(|| {
                self.names
                    .iter()
                    .find(|name| name.eq_ignore_ascii_case(part))
            })
            .cloned()
    }

    fn parse<H: StructuredXmlHandler>(
        &mut self,
        part: &str,
        handler: &mut H,
    ) -> Result<(), ReadWorkbookError> {
        let name = self.find(part).ok_or(ReadWorkbookError::Corrupt)?;
        if zip_entry_is_encrypted(self.archive, &name) {
            return Err(ReadWorkbookError::Encrypted);
        }
        let entry = self
            .archive
            .by_name(&name)
            .map_err(|_| ReadWorkbookError::Corrupt)?;
        parse_xml_strict(entry, &mut self.budget, handler)?;
        Ok(())
    }

    /// The relationships of the part whose relationships part is `rels_part`, their
    /// targets resolved against `source`; none where there is no such part.
    fn relationships(
        &mut self,
        rels_part: &str,
        source: &str,
    ) -> Result<Vec<Relationship>, ReadWorkbookError> {
        if self.find(rels_part).is_none() {
            return Ok(Vec::new());
        }
        let mut handler = RelationshipsHandler::default();
        self.parse(rels_part, &mut handler)?;
        Ok(handler
            .found
            .into_iter()
            .map(|rel| Relationship {
                target: resolve_part(source, &rel.target),
                ..rel
            })
            .collect())
    }

    fn shared_strings(&mut self, part: &str) -> Result<SharedStrings, ReadWorkbookError> {
        let mut handler = SharedStringsHandler::default();
        let parsed = self.parse(part, &mut handler);
        settle(parsed, handler.failure.take())?;
        Ok(handler.strings)
    }

    fn cell_formats(&mut self, part: &str) -> Result<Vec<NumberFormat>, ReadWorkbookError> {
        let mut handler = StylesHandler::default();
        self.parse(part, &mut handler)?;
        Ok(handler
            .cell_formats
            .iter()
            .map(|id| {
                handler.custom.get(id).map_or_else(
                    || NumberFormat::builtin(*id),
                    |code| NumberFormat::custom(code),
                )
            })
            .collect())
    }

    fn sheet(
        &mut self,
        part: &str,
        context: &CellContext<'_>,
    ) -> Result<ReadSheet, ReadWorkbookError> {
        let mut handler = SheetHandler::new(*context);
        let parsed = self.parse(part, &mut handler);
        handler.finish(parsed)
    }
}

/// The relationships part of a part: `xl/workbook.xml` has `xl/_rels/workbook.xml.rels`.
fn relationships_of(part: &str) -> String {
    match part.rsplit_once('/') {
        Some((folder, file)) => format!("{folder}/_rels/{file}.rels"),
        None => format!("_rels/{part}.rels"),
    }
}

/// A relationship's target resolved against the folder of the part that names it,
/// without a leading `/`.
fn resolve_part(source: &str, target: &str) -> String {
    let mut segments: Vec<&str> = if target.starts_with('/') {
        Vec::new()
    } else {
        source
            .rsplit_once('/')
            .map_or_else(Vec::new, |(folder, _)| folder.split('/').collect())
    };
    for segment in target.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            other => segments.push(other),
        }
    }
    segments.join("/")
}

/// What the cells of a sheet are read with.
#[derive(Debug, Clone, Copy)]
struct CellContext<'a> {
    shared: &'a SharedStrings,
    formats: &'a [NumberFormat],
    days: DateSystem,
}

/// The day a workbook's serial numbers count from (`workbookPr date1904`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum DateSystem {
    /// Day 1 is 1900-01-01, and day 60 the 1900-02-29 that never was.
    #[default]
    From1900,
    /// Day 0 is 1904-01-01.
    From1904,
}

mod format;
mod parts;
mod sheet;

#[cfg(test)]
mod tests;
