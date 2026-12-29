//! Reading a section of an HWP document: its records, the paragraphs and tables they
//! make, and the text of a paragraph.

use std::collections::BTreeMap;
use std::io::Read;

use super::super::cfb::{read_u16_le, read_u32_le};
use super::super::document::{
    DocBuilder, DocTableCell, DocTableData, DocTableRow, ExtractDocumentError, append_bounded,
    normalize_paragraph_text,
};
use super::super::hwp::HWPTAG_PARA_TEXT;
use super::super::normalize::decode_utf16le_at;

use super::{
    DocInfoStyles, HWPTAG_CTRL_HEADER, HWPTAG_LIST_HEADER, HWPTAG_PARA_HEADER, HWPTAG_TABLE,
    MAX_TABLE_NESTING, PRESERVE_SPARSE_ROW_LIMIT, TableHeaderMode, read_next_record,
};

#[derive(Debug)]
struct HwpCell {
    row_addr: u16,
    col_addr: u16,
    colspan: u16,
    rowspan: u16,
    paragraphs: Vec<String>,
}

#[derive(Debug)]
struct HwpTableState {
    ctrl_level: u32,
    saw_table_record: bool,
    header_mode: TableHeaderMode,
    declared_rows: Option<u16>,
    cells: Vec<HwpCell>,
    active_cell: Option<HwpCell>,
}

impl HwpTableState {
    fn new(ctrl_level: u32) -> Self {
        Self {
            ctrl_level,
            saw_table_record: false,
            header_mode: TableHeaderMode::None,
            declared_rows: None,
            cells: Vec::new(),
            active_cell: None,
        }
    }

    fn finish_active_cell(&mut self) {
        if let Some(cell) = self.active_cell.take() {
            self.cells.push(cell);
        }
    }
}

struct SectionState<'a> {
    doc_info: &'a DocInfoStyles,
    builder: &'a mut DocBuilder,
    skip_above_level: Option<u32>,
    pending_heading: Option<u8>,
    table_stack: Vec<HwpTableState>,
}

impl<'a> SectionState<'a> {
    fn new(doc_info: &'a DocInfoStyles, builder: &'a mut DocBuilder) -> Self {
        Self {
            doc_info,
            builder,
            skip_above_level: None,
            pending_heading: None,
            table_stack: Vec::new(),
        }
    }

    fn close_tables_above(&mut self, level: u32) -> Result<(), ExtractDocumentError> {
        while self
            .table_stack
            .last()
            .is_some_and(|table| level <= table.ctrl_level)
        {
            if let Some(table) = self.table_stack.pop() {
                self.emit_closed_table(table)?;
            }
        }
        Ok(())
    }

    fn close_all_tables(&mut self) -> Result<(), ExtractDocumentError> {
        while let Some(table) = self.table_stack.pop() {
            self.emit_closed_table(table)?;
        }
        Ok(())
    }

    fn emit_closed_table(&mut self, mut table: HwpTableState) -> Result<(), ExtractDocumentError> {
        table.finish_active_cell();
        let data = build_hwp_table_data(table.cells, table.header_mode, table.declared_rows);
        self.builder.charge_table_rows(data.rows.len())?;
        if self
            .table_stack
            .last()
            .and_then(|parent| parent.active_cell.as_ref())
            .is_some()
        {
            for row in data.rows {
                let line = row
                    .cells
                    .into_iter()
                    .map(|cell| cell.paragraphs.join(" "))
                    .filter(|text| !text.is_empty())
                    .collect::<Vec<_>>()
                    .join(" | ");
                if !line.is_empty() {
                    self.builder.charge_table_paragraph(0)?;
                    if let Some(parent_cell) = self
                        .table_stack
                        .last_mut()
                        .and_then(|parent| parent.active_cell.as_mut())
                    {
                        parent_cell.paragraphs.push(line);
                    }
                }
            }
            return Ok(());
        }
        self.builder.push_table(data)
    }

    fn handle_list_header(
        &mut self,
        level: u32,
        payload: &[u8],
    ) -> Result<(), ExtractDocumentError> {
        let matches_cell = self.table_stack.last().is_some_and(|table| {
            table.saw_table_record
                && level == table.ctrl_level.saturating_add(1)
                && payload.len() >= 16
        });
        if !matches_cell {
            return Ok(());
        }
        self.builder.charge_table_cell()?;
        if let Some(table) = self.table_stack.last_mut() {
            table.finish_active_cell();
            table.active_cell = Some(HwpCell {
                col_addr: read_u16_le(payload, 8).unwrap_or(0),
                row_addr: read_u16_le(payload, 10).unwrap_or(0),
                colspan: read_u16_le(payload, 12).unwrap_or(1).clamp(1, 1000),
                rowspan: read_u16_le(payload, 14).unwrap_or(1).clamp(1, 1000),
                paragraphs: Vec::new(),
            });
        }
        Ok(())
    }

    fn handle_record(
        &mut self,
        tag_id: u32,
        level: u32,
        payload: &[u8],
    ) -> Result<(), ExtractDocumentError> {
        if let Some(skip_level) = self.skip_above_level {
            if level > skip_level {
                return Ok(());
            }
            self.skip_above_level = None;
        }
        self.close_tables_above(level)?;

        match tag_id {
            HWPTAG_PARA_HEADER => {
                self.pending_heading = if self.table_stack.is_empty() && payload.len() >= 11 {
                    let para_shape_id = read_u16_le(payload, 8).map_or(usize::MAX, usize::from);
                    let style_id = usize::from(payload[10]);
                    self.doc_info.resolve(para_shape_id, style_id)
                } else {
                    None
                };
            }
            HWPTAG_PARA_TEXT => {
                let raw_text = decode_hwp_para_text_structured(payload)?;
                let heading = self.pending_heading.take();
                if self
                    .table_stack
                    .last()
                    .and_then(|table| table.active_cell.as_ref())
                    .is_some()
                {
                    let normalized = normalize_paragraph_text(&raw_text);
                    if !normalized.is_empty() {
                        self.builder.charge_table_paragraph(normalized.len())?;
                        if let Some(cell) = self
                            .table_stack
                            .last_mut()
                            .and_then(|table| table.active_cell.as_mut())
                        {
                            cell.paragraphs.push(normalized);
                        }
                    }
                } else if let Some(lvl) = heading {
                    self.builder.push_heading(lvl, &raw_text)?;
                } else {
                    self.builder.push_paragraph(&raw_text)?;
                }
            }
            HWPTAG_CTRL_HEADER => {
                if payload.len() >= 4 {
                    let ctrl = [payload[3], payload[2], payload[1], payload[0]];
                    if ctrl == *b"tbl " && self.table_stack.len() < MAX_TABLE_NESTING {
                        self.table_stack.push(HwpTableState::new(level));
                    } else if ctrl == *b"head" || ctrl == *b"foot" {
                        self.skip_above_level = Some(level);
                    }
                }
            }
            HWPTAG_TABLE => {
                if let Some(table) = self.table_stack.last_mut()
                    && level == table.ctrl_level.saturating_add(1)
                {
                    table.saw_table_record = true;
                    table.declared_rows = read_u16_le(payload, 4);
                    if let Some(props) = read_u32_le(payload, 0) {
                        // Bit 2 of table properties indicates "repeat title row" in HWP 5.0.
                        table.header_mode = if (props & (1 << 2)) != 0 {
                            TableHeaderMode::FirstRow
                        } else {
                            TableHeaderMode::None
                        };
                    }
                }
            }
            HWPTAG_LIST_HEADER => self.handle_list_header(level, payload)?,
            _ => {}
        }
        Ok(())
    }
}

pub(super) fn parse_section_structured<R: Read>(
    reader: &mut R,
    doc_info: &DocInfoStyles,
    budget: &mut u64,
    builder: &mut DocBuilder,
) -> Result<(), ExtractDocumentError> {
    let mut state = SectionState::new(doc_info, builder);
    let mut payload = Vec::new();
    let mut records = 0_usize;

    while let Some((tag_id, level, has_payload)) =
        read_next_record(reader, budget, &mut records, &mut payload, |tag| {
            matches!(
                tag,
                HWPTAG_PARA_HEADER
                    | HWPTAG_PARA_TEXT
                    | HWPTAG_CTRL_HEADER
                    | HWPTAG_LIST_HEADER
                    | HWPTAG_TABLE
            )
        })?
    {
        let slice = if has_payload { payload.as_slice() } else { &[] };
        state.handle_record(tag_id, level, slice)?;
    }

    state.close_all_tables()
}

fn build_hwp_table_data(
    mut cells: Vec<HwpCell>,
    header_mode: TableHeaderMode,
    declared_rows: Option<u16>,
) -> DocTableData {
    if cells.is_empty() {
        return DocTableData::default();
    }
    cells.sort_by_key(|cell| (cell.row_addr, cell.col_addr));
    let max_row_addr = cells.iter().map(|cell| cell.row_addr).max().unwrap_or(0);
    let max_span_end = cells
        .iter()
        .map(|cell| {
            cell.row_addr
                .saturating_add(cell.rowspan.max(1))
                .saturating_sub(1)
        })
        .max()
        .unwrap_or(0);
    let declared_last = declared_rows.and_then(|count| count.checked_sub(1));
    let bounded_span_end = match declared_last {
        Some(last) => max_span_end.min(last.max(max_row_addr)),
        None => max_span_end,
    };
    let effective_end = max_row_addr.max(bounded_span_end);

    let mut by_row: BTreeMap<u16, Vec<DocTableCell>> = BTreeMap::new();
    for cell in cells {
        let header = header_mode == TableHeaderMode::FirstRow && cell.row_addr == 0;
        by_row.entry(cell.row_addr).or_default().push(DocTableCell {
            header,
            colspan: cell.colspan.max(1),
            rowspan: cell.rowspan.max(1),
            paragraphs: cell.paragraphs,
        });
    }

    let rows = if effective_end < PRESERVE_SPARSE_ROW_LIMIT {
        (0..=effective_end)
            .map(|row_idx| DocTableRow {
                cells: by_row.remove(&row_idx).unwrap_or_default(),
            })
            .collect()
    } else {
        by_row
            .into_values()
            .map(|row_cells| DocTableRow { cells: row_cells })
            .collect()
    };
    DocTableData { rows }
}

/// Decodes one `HWPTAG_PARA_TEXT` UTF-16LE payload into a UTF-8 string preserving line breaks.
fn decode_hwp_para_text_structured(bytes: &[u8]) -> Result<String, ExtractDocumentError> {
    let pairs = bytes.as_chunks::<2>().0;
    let unit_at = |i: usize| pairs.get(i).copied().map(u16::from_le_bytes);
    let mut out = String::new();
    let mut idx = 0_usize;

    while idx < pairs.len() {
        let code = u16::from_le_bytes(pairs[idx]);
        match code {
            1..=3 | 11..=12 | 14..=18 | 21..=23 => {
                idx = idx.saturating_add(8);
            }
            9 => {
                append_bounded(&mut out, " ")?;
                let step = if unit_at(idx.saturating_add(7)) == Some(9) {
                    8
                } else {
                    1
                };
                idx = idx.saturating_add(step);
            }
            10 => {
                append_bounded(&mut out, "\n")?;
                idx = idx.saturating_add(1);
            }
            4..=8 | 19..=20 => {
                let step = if unit_at(idx.saturating_add(7)) == Some(code) {
                    8
                } else {
                    1
                };
                idx = idx.saturating_add(step);
            }
            30 | 31 => {
                append_bounded(&mut out, " ")?;
                idx = idx.saturating_add(1);
            }
            0 | 13 | 24..=29 => {
                idx = idx.saturating_add(1);
            }
            _ => {
                let (decoded, consumed) = decode_utf16le_at(pairs, idx);
                if let Some(ch) = decoded {
                    let mut ch_buf = [0_u8; 4];
                    append_bounded(&mut out, ch.encode_utf8(&mut ch_buf))?;
                }
                idx = idx.saturating_add(consumed.max(1));
            }
        }
    }
    Ok(out)
}
