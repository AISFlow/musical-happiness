//! Structured KS X 6101 OWPML (`.hwpx`) extractor producing headings, paragraphs, and tables.

mod section;

use std::collections::HashMap;
use std::io::Cursor;

use zip::ZipArchive;

use super::document::{
    DocBuilder, DocTableCell, DocTableData, DocTableRow, DocumentFormat, ExtractDocumentError,
    ExtractedDocument, heading_level_from_style_name, outline_level_to_heading,
    zip_entry_is_encrypted,
};
use super::xml::{TagKind, TextMode, local_name};
use super::xml_strict::{StructuredXmlHandler, XmlAttr, attr_value, parse_xml_strict};
use super::zip_docs::numbered_xml_parts;
use section::HwpxSectionHandler;

const HWPX_MANIFEST: &str = "META-INF/manifest.xml";
const HWPX_ENCRYPTION: &str = "META-INF/encryption.xml";
const HWPX_HEADER: &str = "Contents/header.xml";
const MAX_STYLES: usize = 2_048;

/// Extracts a structured [`ExtractedDocument`] from an `.hwpx` ZIP archive.
pub(crate) fn extract_hwpx_document(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    names: &[String],
    budget: &mut u64,
) -> Result<ExtractedDocument, ExtractDocumentError> {
    check_hwpx_encryption(archive, names, budget)?;

    let styles = parse_hwpx_header(archive, names, budget)?;
    let sections = numbered_xml_parts(names, "Contents/section", ".xml");
    if sections.is_empty() {
        return Err(ExtractDocumentError::Corrupt);
    }

    let mut builder = DocBuilder::default();
    for section in &sections {
        if zip_entry_is_encrypted(archive, section) {
            return Err(ExtractDocumentError::Encrypted);
        }
        let file = archive
            .by_name(section)
            .map_err(|_| ExtractDocumentError::Corrupt)?;
        let mut handler = HwpxSectionHandler::new(&styles, &mut builder);
        parse_xml_strict(file, budget, &mut handler).map_err(ExtractDocumentError::from)?;
    }

    Ok(builder.finish(DocumentFormat::Hwpx))
}

fn check_hwpx_encryption(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    names: &[String],
    budget: &mut u64,
) -> Result<(), ExtractDocumentError> {
    if names.iter().any(|name| name == HWPX_ENCRYPTION) {
        return Err(ExtractDocumentError::Encrypted);
    }
    if names.iter().any(|name| name == HWPX_MANIFEST) {
        if zip_entry_is_encrypted(archive, HWPX_MANIFEST) {
            return Err(ExtractDocumentError::Encrypted);
        }
        let file = archive
            .by_name(HWPX_MANIFEST)
            .map_err(|_| ExtractDocumentError::Corrupt)?;
        let mut detector = ManifestEncryptionDetector::default();
        parse_xml_strict(file, budget, &mut detector).map_err(ExtractDocumentError::from)?;
        if detector.encrypted {
            return Err(ExtractDocumentError::Encrypted);
        }
    }
    Ok(())
}

#[derive(Debug, Default)]
struct ManifestEncryptionDetector {
    encrypted: bool,
}

impl StructuredXmlHandler for ManifestEncryptionDetector {
    fn on_start(
        &mut self,
        name: &str,
        _attrs: &[XmlAttr],
        _kind: TagKind,
    ) -> Result<(), ExtractDocumentError> {
        if local_name(name) == "encryption-data" {
            self.encrypted = true;
            return Err(ExtractDocumentError::Encrypted);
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

#[derive(Debug, Default)]
struct HwpxStyles {
    para_pr_heading: HashMap<String, u8>,
    style_heading: HashMap<String, u8>,
}

fn parse_hwpx_header(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    names: &[String],
    budget: &mut u64,
) -> Result<HwpxStyles, ExtractDocumentError> {
    if !names.iter().any(|name| name == HWPX_HEADER) {
        return Ok(HwpxStyles::default());
    }
    if zip_entry_is_encrypted(archive, HWPX_HEADER) {
        return Err(ExtractDocumentError::Encrypted);
    }
    let file = archive
        .by_name(HWPX_HEADER)
        .map_err(|_| ExtractDocumentError::Corrupt)?;
    let mut handler = HeaderHandler::default();
    parse_xml_strict(file, budget, &mut handler).map_err(ExtractDocumentError::from)?;
    Ok(handler.finish())
}

#[derive(Debug)]
struct PendingStyle {
    id: String,
    para_pr_ref: Option<String>,
    name: Option<String>,
    eng_name: Option<String>,
}

#[derive(Debug, Default)]
struct HeaderHandler {
    current_para_pr_id: Option<String>,
    para_pr_heading: HashMap<String, u8>,
    pending_styles: Vec<PendingStyle>,
}

impl HeaderHandler {
    fn finish(self) -> HwpxStyles {
        let mut style_heading = HashMap::new();
        for style in self.pending_styles {
            let level = style
                .para_pr_ref
                .as_deref()
                .and_then(|id| self.para_pr_heading.get(id).copied())
                .or_else(|| {
                    style
                        .eng_name
                        .as_deref()
                        .and_then(heading_level_from_style_name)
                })
                .or_else(|| {
                    style
                        .name
                        .as_deref()
                        .and_then(heading_level_from_style_name)
                });
            if let Some(lvl) = level {
                style_heading.insert(style.id, lvl);
            }
        }
        HwpxStyles {
            para_pr_heading: self.para_pr_heading,
            style_heading,
        }
    }
}

impl StructuredXmlHandler for HeaderHandler {
    fn on_start(
        &mut self,
        name: &str,
        attrs: &[XmlAttr],
        kind: TagKind,
    ) -> Result<(), ExtractDocumentError> {
        match local_name(name) {
            "paraPr" => {
                if kind == TagKind::Open
                    && self.para_pr_heading.len() < MAX_STYLES
                    && let Some(id) = attr_value(attrs, "id")
                {
                    self.current_para_pr_id = Some(id.to_owned());
                }
            }
            "heading" => {
                if let Some(para_id) = self.current_para_pr_id.as_ref()
                    && attr_value(attrs, "type")
                        .is_some_and(|kind_val| kind_val.eq_ignore_ascii_case("OUTLINE"))
                    && let Some(raw_level) = attr_value(attrs, "level")
                    && let Ok(num) = raw_level.trim().parse::<u32>()
                    && let Some(level) = outline_level_to_heading(num)
                {
                    self.para_pr_heading.insert(para_id.clone(), level);
                }
            }
            "style" => {
                let style_type = attr_value(attrs, "type");
                if (style_type.is_none() || style_type == Some("PARA"))
                    && self.pending_styles.len() < MAX_STYLES
                    && let Some(id) = attr_value(attrs, "id")
                {
                    self.pending_styles.push(PendingStyle {
                        id: id.to_owned(),
                        para_pr_ref: attr_value(attrs, "paraPrIDRef").map(str::to_owned),
                        name: attr_value(attrs, "name").map(str::to_owned),
                        eng_name: attr_value(attrs, "engName").map(str::to_owned),
                    });
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn on_end(&mut self, name: &str) -> Result<(), ExtractDocumentError> {
        if local_name(name) == "paraPr" {
            self.current_para_pr_id = None;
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

#[derive(Debug)]
struct HwpxPara {
    heading: Option<u8>,
    text: String,
    /// Table nesting depth at which this `<hp:p>` opened.
    table_depth: usize,
}

#[derive(Debug)]
struct HwpxCell {
    header: bool,
    col_addr: Option<u16>,
    colspan: u16,
    rowspan: u16,
    paragraphs: Vec<String>,
}

impl Default for HwpxCell {
    fn default() -> Self {
        Self {
            header: false,
            col_addr: None,
            colspan: 1,
            rowspan: 1,
            paragraphs: Vec::new(),
        }
    }
}

#[derive(Debug, Default)]
struct HwpxTable {
    rows: Vec<Vec<HwpxCell>>,
    active_row: Option<Vec<HwpxCell>>,
    active_cell: Option<HwpxCell>,
}

#[derive(Debug, Default)]
struct NestedRow {
    table_depth: usize,
    cells: Vec<String>,
    current_cell: String,
}

fn finalize_hwpx_table(raw: HwpxTable) -> DocTableData {
    let mut rows = Vec::with_capacity(raw.rows.len());
    for mut raw_row in raw.rows {
        if raw_row.iter().all(|cell| cell.col_addr.is_some()) {
            raw_row.sort_by_key(|cell| cell.col_addr.unwrap_or(u16::MAX));
        }
        let cells = raw_row
            .into_iter()
            .map(|cell| DocTableCell {
                header: cell.header,
                colspan: cell.colspan.max(1),
                rowspan: cell.rowspan.max(1),
                paragraphs: cell.paragraphs,
            })
            .collect();
        rows.push(DocTableRow { cells });
    }
    DocTableData { rows }
}
