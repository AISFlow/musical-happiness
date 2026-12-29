//! The parts of a workbook beside its sheets: the relationships of a part, the list of
//! sheets, the shared strings and the styles.

use std::collections::HashMap;

use fvoci_model::SPREADSHEET_MAX_SHEETS;

use super::super::document::ExtractDocumentError;
use super::super::xml::{TagKind, TextMode, local_name};
use super::super::xml_strict::{StructuredXmlHandler, XmlAttr, attr_value};
use super::super::zip_docs::MAX_ZIP_ENTRIES;

use super::{DateSystem, MAX_CELL_FORMATS, MAX_SHARED_STRINGS, ReadWorkbookError};

/// One relationship of a part.
#[derive(Debug, Clone, Default)]
pub(super) struct Relationship {
    pub(super) id: String,
    pub(super) kind: String,
    pub(super) target: String,
}

#[derive(Debug, Default)]
pub(super) struct RelationshipsHandler {
    pub(super) found: Vec<Relationship>,
}

impl StructuredXmlHandler for RelationshipsHandler {
    fn on_start(
        &mut self,
        name: &str,
        attrs: &[XmlAttr],
        _kind: TagKind,
    ) -> Result<(), ExtractDocumentError> {
        if local_name(name) == "Relationship"
            && attr_value(attrs, "TargetMode") != Some("External")
            && self.found.len() < MAX_ZIP_ENTRIES
        {
            self.found.push(Relationship {
                id: attr_value(attrs, "Id").unwrap_or_default().to_owned(),
                kind: attr_value(attrs, "Type").unwrap_or_default().to_owned(),
                target: attr_value(attrs, "Target").unwrap_or_default().to_owned(),
            });
        }
        Ok(())
    }

    fn on_end(&mut self, _name: &str) -> Result<(), ExtractDocumentError> {
        Ok(())
    }

    fn on_text(&mut self, _text: &str) -> Result<(), ExtractDocumentError> {
        Ok(())
    }

    fn text_mode(&self) -> TextMode {
        TextMode::Skip
    }
}

/// A sheet as `xl/workbook.xml` lists it.
#[derive(Debug, Clone)]
pub(super) struct ListedSheet {
    pub(super) name: String,
    pub(super) rel_id: String,
    pub(super) hidden: bool,
}

#[derive(Debug, Default)]
pub(super) struct WorkbookHandler {
    pub(super) sheets: Vec<ListedSheet>,
    pub(super) days: DateSystem,
    pub(super) failure: Option<ReadWorkbookError>,
    /// Whether the part's first element was read: one that is no `<workbook>` (the main
    /// part of a `.docx`) makes the file no workbook.
    rooted: bool,
}

impl StructuredXmlHandler for WorkbookHandler {
    fn on_start(
        &mut self,
        name: &str,
        attrs: &[XmlAttr],
        _kind: TagKind,
    ) -> Result<(), ExtractDocumentError> {
        if !self.rooted {
            self.rooted = true;
            if local_name(name) != "workbook" {
                self.failure = Some(ReadWorkbookError::NotWorkbook);
                return Err(ExtractDocumentError::LimitsExceeded);
            }
        }
        match local_name(name) {
            "workbookPr" => {
                if matches!(attr_value(attrs, "date1904"), Some("1" | "true")) {
                    self.days = DateSystem::From1904;
                }
            }
            "sheet" => {
                if self.sheets.len() >= SPREADSHEET_MAX_SHEETS {
                    self.failure = Some(ReadWorkbookError::TooManySheets);
                    return Err(ExtractDocumentError::LimitsExceeded);
                }
                self.sheets.push(ListedSheet {
                    name: attr_value(attrs, "name").unwrap_or_default().to_owned(),
                    rel_id: attr_value(attrs, "id").unwrap_or_default().to_owned(),
                    hidden: matches!(attr_value(attrs, "state"), Some("hidden" | "veryHidden")),
                });
            }
            _ => {}
        }
        Ok(())
    }

    fn on_end(&mut self, _name: &str) -> Result<(), ExtractDocumentError> {
        Ok(())
    }

    fn on_text(&mut self, _text: &str) -> Result<(), ExtractDocumentError> {
        Ok(())
    }

    fn text_mode(&self) -> TextMode {
        TextMode::Skip
    }
}

/// The shared strings of a workbook, one after the other in one text.
#[derive(Debug, Default)]
pub(super) struct SharedStrings {
    text: String,
    ends: Vec<usize>,
}

impl SharedStrings {
    pub(super) fn get(&self, index: usize) -> Option<&str> {
        let end = *self.ends.get(index)?;
        let start = index.checked_sub(1).map_or(0, |before| self.ends[before]);
        self.text.get(start..end)
    }
}

#[derive(Debug, Default)]
pub(super) struct SharedStringsHandler {
    pub(super) strings: SharedStrings,
    in_item: bool,
    phonetic: usize,
    capturing: bool,
    pub(super) failure: Option<ReadWorkbookError>,
}

impl StructuredXmlHandler for SharedStringsHandler {
    fn on_start(
        &mut self,
        name: &str,
        _attrs: &[XmlAttr],
        kind: TagKind,
    ) -> Result<(), ExtractDocumentError> {
        match (local_name(name), kind) {
            ("si", TagKind::Open) => self.in_item = true,
            ("si", TagKind::SelfClosing) => self.close_item()?,
            ("rPh", TagKind::Open) => self.phonetic += 1,
            ("t", TagKind::Open) if self.in_item && self.phonetic == 0 => self.capturing = true,
            _ => {}
        }
        Ok(())
    }

    fn on_end(&mut self, name: &str) -> Result<(), ExtractDocumentError> {
        match local_name(name) {
            "si" => {
                self.in_item = false;
                self.close_item()?;
            }
            "rPh" => self.phonetic = self.phonetic.saturating_sub(1),
            "t" => self.capturing = false,
            _ => {}
        }
        Ok(())
    }

    fn on_text(&mut self, text: &str) -> Result<(), ExtractDocumentError> {
        self.strings.text.push_str(text);
        Ok(())
    }

    fn text_mode(&self) -> TextMode {
        if self.capturing {
            TextMode::Emit
        } else {
            TextMode::Skip
        }
    }
}

impl SharedStringsHandler {
    fn close_item(&mut self) -> Result<(), ExtractDocumentError> {
        if self.strings.ends.len() >= MAX_SHARED_STRINGS {
            self.failure = Some(ReadWorkbookError::Unpacked);
            return Err(ExtractDocumentError::LimitsExceeded);
        }
        self.strings.ends.push(self.strings.text.len());
        Ok(())
    }
}

/// How a cell's number is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NumberKind {
    /// As a number.
    Number,
    /// As a day.
    Date,
    /// As a day and its time.
    DateTime,
    /// As a time of day.
    Time,
    /// As a span of time, whole days in its hours (`[h]:mm`, `[mm]:ss`).
    Elapsed,
}

#[derive(Debug, Default)]
pub(super) struct StylesHandler {
    pub(super) custom: HashMap<u32, String>,
    pub(super) cell_formats: Vec<u32>,
    in_cell_xfs: bool,
}

impl StructuredXmlHandler for StylesHandler {
    fn on_start(
        &mut self,
        name: &str,
        attrs: &[XmlAttr],
        kind: TagKind,
    ) -> Result<(), ExtractDocumentError> {
        let format_id = || {
            attr_value(attrs, "numFmtId")
                .and_then(|id| id.trim().parse::<u32>().ok())
                .unwrap_or(0)
        };
        match local_name(name) {
            "numFmt" if self.custom.len() < MAX_CELL_FORMATS => {
                let code = attr_value(attrs, "formatCode")
                    .unwrap_or_default()
                    .to_owned();
                self.custom.insert(format_id(), code);
            }
            "cellXfs" if kind == TagKind::Open => self.in_cell_xfs = true,
            "xf" if self.in_cell_xfs && self.cell_formats.len() < MAX_CELL_FORMATS => {
                self.cell_formats.push(format_id());
            }
            _ => {}
        }
        Ok(())
    }

    fn on_end(&mut self, name: &str) -> Result<(), ExtractDocumentError> {
        if local_name(name) == "cellXfs" {
            self.in_cell_xfs = false;
        }
        Ok(())
    }

    fn on_text(&mut self, _text: &str) -> Result<(), ExtractDocumentError> {
        Ok(())
    }

    fn text_mode(&self) -> TextMode {
        TextMode::Skip
    }
}
