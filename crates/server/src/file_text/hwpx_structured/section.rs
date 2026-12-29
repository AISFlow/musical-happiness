//! Reading a section of an HWPX document: its paragraphs, and its tables with the tables
//! nested in their cells.

use super::super::document::{
    DocBuilder, ExtractDocumentError, append_bounded, normalize_paragraph_text,
};
use super::super::xml::{TagKind, TextMode, local_name};
use super::super::xml_strict::{StructuredXmlHandler, XmlAttr, attr_value};

use super::{HwpxCell, HwpxPara, HwpxStyles, HwpxTable, NestedRow, finalize_hwpx_table};

pub(super) struct HwpxSectionHandler<'a> {
    styles: &'a HwpxStyles,
    builder: &'a mut DocBuilder,
    skip_depth: usize,
    switch_depth: usize,
    text_depth: usize,
    para_stack: Vec<HwpxPara>,
    table_depth: usize,
    active_table: Option<HwpxTable>,
    nested_rows: Vec<NestedRow>,
}

impl<'a> HwpxSectionHandler<'a> {
    pub(super) fn new(styles: &'a HwpxStyles, builder: &'a mut DocBuilder) -> Self {
        Self {
            styles,
            builder,
            skip_depth: 0,
            switch_depth: 0,
            text_depth: 0,
            para_stack: Vec::new(),
            table_depth: 0,
            active_table: None,
            nested_rows: Vec::new(),
        }
    }

    fn resolve_heading(&self, attrs: &[XmlAttr]) -> Option<u8> {
        attr_value(attrs, "paraPrIDRef")
            .and_then(|id| self.styles.para_pr_heading.get(id).copied())
            .or_else(|| {
                attr_value(attrs, "styleIDRef")
                    .and_then(|id| self.styles.style_heading.get(id).copied())
            })
    }

    fn flush_enclosing_para_before_table(&mut self) -> Result<(), ExtractDocumentError> {
        let Some(para) = self.para_stack.last_mut() else {
            return Ok(());
        };
        if para.text.is_empty() || para.table_depth != self.table_depth {
            return Ok(());
        }
        let raw = std::mem::take(&mut para.text);
        if para.table_depth == 0 {
            if let Some(level) = para.heading {
                return self.builder.push_heading(level, &raw);
            }
            return self.builder.push_paragraph(&raw);
        }
        let text = normalize_paragraph_text(&raw);
        if text.is_empty() {
            return Ok(());
        }
        if para.table_depth == 1 {
            if self
                .active_table
                .as_ref()
                .and_then(|table| table.active_cell.as_ref())
                .is_some()
            {
                self.builder.charge_table_paragraph(text.len())?;
                if let Some(cell) = self
                    .active_table
                    .as_mut()
                    .and_then(|table| table.active_cell.as_mut())
                {
                    cell.paragraphs.push(text);
                }
            }
        } else if let Some(row) = self
            .nested_rows
            .last_mut()
            .filter(|row| row.table_depth == para.table_depth)
        {
            self.builder
                .push_nested_cell_text(&mut row.current_cell, &text)?;
        }
        Ok(())
    }

    fn handle_table_start(
        &mut self,
        local: &str,
        attrs: &[XmlAttr],
        kind: TagKind,
    ) -> Result<bool, ExtractDocumentError> {
        if local == "tbl" {
            if kind == TagKind::Open {
                self.flush_enclosing_para_before_table()?;
                if self.table_depth == 0 {
                    self.active_table = Some(HwpxTable::default());
                }
                self.table_depth = self.table_depth.saturating_add(1);
            }
            return Ok(true);
        }
        if self.table_depth == 1 {
            return self.handle_top_table_start(local, attrs, kind);
        }
        if self.table_depth > 1 {
            if local == "tr" {
                self.builder.charge_table_row()?;
                if kind == TagKind::Open {
                    self.nested_rows.push(NestedRow {
                        table_depth: self.table_depth,
                        ..NestedRow::default()
                    });
                }
                return Ok(true);
            }
            if local == "tc" {
                self.builder.charge_table_cell()?;
                if kind == TagKind::Open
                    && let Some(row) = self
                        .nested_rows
                        .last_mut()
                        .filter(|row| row.table_depth == self.table_depth)
                {
                    row.current_cell.clear();
                }
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn handle_top_table_start(
        &mut self,
        local: &str,
        attrs: &[XmlAttr],
        kind: TagKind,
    ) -> Result<bool, ExtractDocumentError> {
        if self.active_table.is_none() {
            return Ok(false);
        }
        match local {
            "tr" => {
                self.builder.charge_table_row()?;
                if kind == TagKind::Open
                    && let Some(table) = self.active_table.as_mut()
                {
                    table.active_row = Some(Vec::new());
                }
                return Ok(true);
            }
            "tc" => {
                self.builder.charge_table_cell()?;
                if kind == TagKind::Open {
                    let header = attr_value(attrs, "header")
                        .is_some_and(|val| val == "1" || val.eq_ignore_ascii_case("true"));
                    if let Some(table) = self.active_table.as_mut() {
                        table.active_cell = Some(HwpxCell {
                            header,
                            ..HwpxCell::default()
                        });
                    }
                }
                return Ok(true);
            }
            "cellAddr" => {
                if let Some(cell) = self
                    .active_table
                    .as_mut()
                    .and_then(|table| table.active_cell.as_mut())
                    && let Some(col) = attr_value(attrs, "colAddr")
                    && let Ok(parsed) = col.trim().parse::<u16>()
                {
                    cell.col_addr = Some(parsed);
                }
                return Ok(true);
            }
            "cellSpan" => {
                if let Some(cell) = self
                    .active_table
                    .as_mut()
                    .and_then(|table| table.active_cell.as_mut())
                {
                    if let Some(cs) = attr_value(attrs, "colSpan")
                        && let Ok(parsed) = cs.trim().parse::<u16>()
                    {
                        cell.colspan = parsed.clamp(1, 1000);
                    }
                    if let Some(rs) = attr_value(attrs, "rowSpan")
                        && let Ok(parsed) = rs.trim().parse::<u16>()
                    {
                        cell.rowspan = parsed.clamp(1, 1000);
                    }
                }
                return Ok(true);
            }
            _ => {}
        }
        Ok(false)
    }

    fn flush_para(&mut self, para: &HwpxPara) -> Result<(), ExtractDocumentError> {
        if para.table_depth == 1 {
            let text = normalize_paragraph_text(&para.text);
            if !text.is_empty()
                && self
                    .active_table
                    .as_ref()
                    .and_then(|table| table.active_cell.as_ref())
                    .is_some()
            {
                self.builder.charge_table_paragraph(text.len())?;
                if let Some(cell) = self
                    .active_table
                    .as_mut()
                    .and_then(|table| table.active_cell.as_mut())
                {
                    cell.paragraphs.push(text);
                }
            }
            return Ok(());
        }
        if para.table_depth > 1 {
            let text = normalize_paragraph_text(&para.text);
            if !text.is_empty()
                && let Some(row) = self
                    .nested_rows
                    .last_mut()
                    .filter(|row| row.table_depth == para.table_depth)
            {
                self.builder
                    .push_nested_cell_text(&mut row.current_cell, &text)?;
            }
            return Ok(());
        }
        if let Some(level) = para.heading {
            self.builder.push_heading(level, &para.text)
        } else {
            self.builder.push_paragraph(&para.text)
        }
    }

    fn handle_table_end(&mut self, local: &str) -> Result<(), ExtractDocumentError> {
        if local == "tbl" {
            if self.table_depth == 1
                && let Some(raw) = self.active_table.take()
            {
                let table = finalize_hwpx_table(raw);
                self.builder.push_table(table)?;
            }
            self.table_depth = self.table_depth.saturating_sub(1);
            return Ok(());
        }
        if self.table_depth == 1 {
            let Some(table) = self.active_table.as_mut() else {
                return Ok(());
            };
            if local == "tc" {
                if let (Some(row), Some(cell)) =
                    (table.active_row.as_mut(), table.active_cell.take())
                {
                    row.push(cell);
                }
            } else if local == "tr"
                && let Some(row) = table.active_row.take()
            {
                table.rows.push(row);
            }
        } else if self.table_depth > 1 {
            if local == "tc" {
                if let Some(row) = self
                    .nested_rows
                    .last_mut()
                    .filter(|row| row.table_depth == self.table_depth)
                {
                    row.cells.push(std::mem::take(&mut row.current_cell));
                }
            } else if local == "tr"
                && self
                    .nested_rows
                    .last()
                    .is_some_and(|row| row.table_depth == self.table_depth)
                && let Some(row) = self.nested_rows.pop()
            {
                self.finish_nested_row(row)?;
            }
        }
        Ok(())
    }

    fn finish_nested_row(&mut self, row: NestedRow) -> Result<(), ExtractDocumentError> {
        let non_empty: Vec<String> = row.cells.into_iter().filter(|c| !c.is_empty()).collect();
        if non_empty.is_empty() {
            return Ok(());
        }
        let join_bytes = non_empty.len().saturating_sub(1).saturating_mul(3);
        self.builder.charge_text_bytes(join_bytes)?;
        let line = non_empty.join(" | ");
        let parent_depth = self.table_depth;
        if let Some(parent_row) = self
            .nested_rows
            .iter_mut()
            .rev()
            .find(|candidate| candidate.table_depth < parent_depth)
        {
            // `line`'s bytes were charged as its paragraphs and separators came in: only the
            // space before it is new.
            if !parent_row.current_cell.is_empty() {
                self.builder.charge_text_bytes(1)?;
                parent_row.current_cell.push(' ');
            }
            parent_row.current_cell.push_str(&line);
            return Ok(());
        }
        if self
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
        Ok(())
    }
}

impl StructuredXmlHandler for HwpxSectionHandler<'_> {
    fn on_start(
        &mut self,
        name: &str,
        attrs: &[XmlAttr],
        kind: TagKind,
    ) -> Result<(), ExtractDocumentError> {
        let local = local_name(name);
        if matches!(local, "header" | "footer") || (local == "case" && self.switch_depth > 0) {
            if kind == TagKind::Open {
                self.skip_depth = self.skip_depth.saturating_add(1);
            }
            return Ok(());
        }
        if self.skip_depth > 0 {
            return Ok(());
        }
        if local == "switch" {
            if kind == TagKind::Open {
                self.switch_depth = self.switch_depth.saturating_add(1);
            }
            return Ok(());
        }
        if self.handle_table_start(local, attrs, kind)? {
            return Ok(());
        }
        match local {
            "p" if kind == TagKind::Open => {
                let heading = if self.table_depth == 0 {
                    self.resolve_heading(attrs)
                } else {
                    None
                };
                self.para_stack.push(HwpxPara {
                    heading,
                    text: String::new(),
                    table_depth: self.table_depth,
                });
            }
            "t" if kind == TagKind::Open => {
                self.text_depth = self.text_depth.saturating_add(1);
            }
            "fwSpace" | "nbSpace" | "tab" => {
                if let Some(para) = self.para_stack.last_mut() {
                    append_bounded(&mut para.text, " ")?;
                }
            }
            "lineBreak" => {
                if let Some(para) = self.para_stack.last_mut() {
                    append_bounded(&mut para.text, "\n")?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn on_end(&mut self, name: &str) -> Result<(), ExtractDocumentError> {
        let local = local_name(name);
        if matches!(local, "header" | "footer") || (local == "case" && self.switch_depth > 0) {
            self.skip_depth = self.skip_depth.saturating_sub(1);
            return Ok(());
        }
        if self.skip_depth > 0 {
            return Ok(());
        }
        if local == "switch" {
            self.switch_depth = self.switch_depth.saturating_sub(1);
            return Ok(());
        }
        match local {
            "t" => self.text_depth = self.text_depth.saturating_sub(1),
            "p" => {
                if let Some(para) = self.para_stack.pop() {
                    self.flush_para(&para)?;
                }
            }
            _ => self.handle_table_end(local)?,
        }
        Ok(())
    }

    fn on_text(&mut self, text: &str) -> Result<(), ExtractDocumentError> {
        if let Some(para) = self.para_stack.last_mut() {
            append_bounded(&mut para.text, text)?;
        }
        Ok(())
    }

    fn text_mode(&self) -> TextMode {
        if self.skip_depth == 0 && self.text_depth > 0 {
            TextMode::Emit
        } else {
            TextMode::Skip
        }
    }
}
