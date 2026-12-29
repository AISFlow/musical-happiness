//! The tables of a DOCX body: the cells as they are read, merged ones included, and the
//! table they resolve to.

use std::collections::HashSet;

use super::super::document::{DocTableCell, DocTableData, DocTableRow, ExtractDocumentError};
use super::super::xml::TagKind;
use super::super::xml_strict::XmlAttr;
use super::{DocxBodyHandler, MAX_VMERGE_COLS};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VMerge {
    None,
    Restart,
    Continue,
}

#[derive(Debug)]
pub(super) struct RawCell {
    colspan: u16,
    vmerge: VMerge,
    pub(super) paragraphs: Vec<String>,
    in_tc_pr: bool,
}

impl Default for RawCell {
    fn default() -> Self {
        Self {
            colspan: 1,
            vmerge: VMerge::None,
            paragraphs: Vec::new(),
            in_tc_pr: false,
        }
    }
}

#[derive(Debug, Default)]
struct RawRow {
    header: bool,
    in_tr_pr: bool,
    cells: Vec<RawCell>,
}

#[derive(Debug, Default)]
pub(super) struct RawTable {
    rows: Vec<RawRow>,
    active_row: Option<RawRow>,
    pub(super) active_cell: Option<RawCell>,
}

#[derive(Debug, Default)]
pub(super) struct NestedRow {
    cells: Vec<String>,
    pub(super) current_cell: String,
}

impl DocxBodyHandler {
    pub(super) fn handle_table_start(
        &mut self,
        word: Option<&str>,
        attrs: &[XmlAttr],
        kind: TagKind,
    ) -> Result<bool, ExtractDocumentError> {
        if word == Some("tbl") {
            if kind == TagKind::Open {
                self.table_depth = self.table_depth.saturating_add(1);
                if self.table_depth == 1 {
                    self.active_table = Some(RawTable::default());
                }
            }
            return Ok(true);
        }
        if self.table_depth == 1 {
            return self.handle_top_table_start(word, attrs, kind);
        }
        if self.table_depth > 1 {
            match word {
                Some("tr") => {
                    self.builder.charge_table_row()?;
                    if kind == TagKind::Open {
                        self.nested_rows.push(NestedRow::default());
                    }
                    return Ok(true);
                }
                Some("tc") => {
                    self.builder.charge_table_cell()?;
                    if kind == TagKind::Open
                        && let Some(row) = self.nested_rows.last_mut()
                    {
                        row.current_cell.clear();
                    }
                    return Ok(true);
                }
                _ => {}
            }
        }
        Ok(false)
    }

    fn handle_top_table_start(
        &mut self,
        word: Option<&str>,
        attrs: &[XmlAttr],
        kind: TagKind,
    ) -> Result<bool, ExtractDocumentError> {
        let Some(word) = word else {
            return Ok(false);
        };
        if self.active_table.is_none() {
            return Ok(false);
        }
        if word == "tr" {
            self.builder.charge_table_row()?;
            if kind == TagKind::Open
                && let Some(table) = self.active_table.as_mut()
            {
                table.active_row = Some(RawRow::default());
            }
            return Ok(true);
        }
        if word == "tc" {
            self.builder.charge_table_cell()?;
            if kind == TagKind::Open
                && let Some(table) = self.active_table.as_mut()
            {
                table.active_cell = Some(RawCell::default());
            }
            return Ok(true);
        }
        let val_attr = self.ns.word_attr(attrs, "val");
        let Some(table) = self.active_table.as_mut() else {
            return Ok(false);
        };
        match word {
            "trPr" if kind == TagKind::Open => {
                if let Some(row) = table.active_row.as_mut() {
                    row.in_tr_pr = true;
                }
            }
            "tblHeader" => {
                if let Some(row) = table.active_row.as_mut()
                    && row.in_tr_pr
                    && val_attr != Some("0")
                    && val_attr != Some("false")
                {
                    row.header = true;
                }
            }
            "tcPr" if kind == TagKind::Open => {
                if let Some(cell) = table.active_cell.as_mut() {
                    cell.in_tc_pr = true;
                }
            }
            "gridSpan" => {
                if let Some(cell) = table.active_cell.as_mut()
                    && cell.in_tc_pr
                    && let Some(span) = val_attr.and_then(|v| v.trim().parse::<u16>().ok())
                {
                    cell.colspan = span.clamp(1, 1000);
                }
            }
            "vMerge" => {
                if let Some(cell) = table.active_cell.as_mut()
                    && cell.in_tc_pr
                {
                    cell.vmerge = if val_attr == Some("restart") {
                        VMerge::Restart
                    } else {
                        VMerge::Continue
                    };
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}

impl DocxBodyHandler {
    pub(super) fn handle_table_end(
        &mut self,
        word: Option<&str>,
    ) -> Result<(), ExtractDocumentError> {
        let Some(word) = word else {
            return Ok(());
        };
        if word == "tbl" {
            if self.table_depth == 1
                && let Some(raw) = self.active_table.take()
            {
                let resolved = resolve_docx_table(raw);
                self.builder.push_table(resolved)?;
            }
            self.table_depth = self.table_depth.saturating_sub(1);
            return Ok(());
        }
        if self.table_depth == 1 {
            let Some(table) = self.active_table.as_mut() else {
                return Ok(());
            };
            match word {
                "tcPr" => {
                    if let Some(cell) = table.active_cell.as_mut() {
                        cell.in_tc_pr = false;
                    }
                }
                "tc" => {
                    if let (Some(row), Some(cell)) =
                        (table.active_row.as_mut(), table.active_cell.take())
                    {
                        row.cells.push(cell);
                    }
                }
                "trPr" => {
                    if let Some(row) = table.active_row.as_mut() {
                        row.in_tr_pr = false;
                    }
                }
                "tr" => {
                    if let Some(row) = table.active_row.take() {
                        table.rows.push(row);
                    }
                }
                _ => {}
            }
        } else if self.table_depth > 1 {
            if word == "tc" {
                if let Some(row) = self.nested_rows.last_mut() {
                    let cell_text = std::mem::take(&mut row.current_cell);
                    row.cells.push(cell_text);
                }
            } else if word == "tr"
                && let Some(row) = self.nested_rows.pop()
            {
                let line = row
                    .cells
                    .into_iter()
                    .filter(|cell| !cell.is_empty())
                    .collect::<Vec<_>>()
                    .join(" | ");
                if !line.is_empty()
                    && self
                        .active_table
                        .as_ref()
                        .and_then(|table| table.active_cell.as_ref())
                        .is_some()
                {
                    self.builder.charge_table_paragraph(0)?;
                    if let Some(outer_cell) = self
                        .active_table
                        .as_mut()
                        .and_then(|table| table.active_cell.as_mut())
                    {
                        outer_cell.paragraphs.push(line);
                    }
                }
            }
        }
        Ok(())
    }
}

/// Converts raw OOXML table rows (using `<w:gridSpan>` and `<w:vMerge>`) into
/// [`DocTableData`] with explicit `colspan` and `rowspan` values.
fn resolve_docx_table(raw: RawTable) -> DocTableData {
    let mut rows: Vec<DocTableRow> = Vec::with_capacity(raw.rows.len());
    let mut active_vmerge: Vec<Option<(usize, usize)>> = Vec::new();

    for raw_row in raw.rows {
        let row_idx = rows.len();
        let mut out_cells: Vec<DocTableCell> = Vec::with_capacity(raw_row.cells.len());
        let mut incremented: HashSet<(usize, usize)> = HashSet::new();
        let mut col = 0_usize;

        for raw_cell in raw_row.cells {
            let colspan = usize::from(raw_cell.colspan.max(1));
            let track_end = col.saturating_add(colspan).min(MAX_VMERGE_COLS);
            if active_vmerge.len() < track_end {
                active_vmerge.resize(track_end, None);
            }
            if raw_cell.vmerge == VMerge::Continue
                && let Some(&(orig_row, orig_col)) = active_vmerge.get(col).and_then(Option::as_ref)
            {
                if incremented.insert((orig_row, orig_col))
                    && let Some(origin) = rows
                        .get_mut(orig_row)
                        .and_then(|row| row.cells.get_mut(orig_col))
                {
                    origin.rowspan = origin.rowspan.saturating_add(1);
                    origin.paragraphs.extend(raw_cell.paragraphs);
                }
                col = col.saturating_add(colspan);
                continue;
            }
            let cell_idx = out_cells.len();
            out_cells.push(DocTableCell {
                header: raw_row.header,
                colspan: raw_cell.colspan.max(1),
                rowspan: 1,
                paragraphs: raw_cell.paragraphs,
            });
            let marker = if raw_cell.vmerge == VMerge::Restart {
                Some((row_idx, cell_idx))
            } else {
                None
            };
            if col < track_end {
                active_vmerge[col..track_end].fill(marker);
            }
            col = col.saturating_add(colspan);
        }
        rows.push(DocTableRow { cells: out_cells });
    }
    DocTableData { rows }
}
