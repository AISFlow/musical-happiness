//! The bounded accumulator the extractors of each format fill with what they read.

use super::{
    DocBlock, DocTableData, DocumentFormat, ExtractDocumentError, ExtractedDocument,
    MAX_DOC_BLOCKS, MAX_DOC_TABLE_CELLS, MAX_DOC_TEXT_BYTES, normalize_heading_text,
    normalize_paragraph_text,
};

/// Bounded accumulator used by format-specific structured extractors.
///
/// Enforces global caps on blocks, table rows, table cells, and cumulative text bytes
/// incrementally as structures are parsed so hostile uploads abort immediately rather than
/// buffering unbounded memory until a closing table tag.
#[derive(Debug, Default)]
pub(crate) struct DocBuilder {
    blocks: Vec<DocBlock>,
    block_count: usize,
    text_bytes: usize,
    cell_count: usize,
    table_row_count: usize,
}

impl DocBuilder {
    /// Adds a heading block if its normalized text is non-empty.
    pub(crate) fn push_heading(
        &mut self,
        level: u8,
        raw: &str,
    ) -> Result<(), ExtractDocumentError> {
        let text = normalize_heading_text(raw);
        if text.is_empty() {
            return Ok(());
        }
        self.charge_block(text.len())?;
        self.blocks.push(DocBlock::Heading {
            level: level.clamp(1, 3),
            text,
        });
        Ok(())
    }

    /// Adds a paragraph block if its normalized text is non-empty.
    pub(crate) fn push_paragraph(&mut self, raw: &str) -> Result<(), ExtractDocumentError> {
        let text = normalize_paragraph_text(raw);
        if text.is_empty() {
            return Ok(());
        }
        self.charge_block(text.len())?;
        self.blocks.push(DocBlock::Paragraph(text));
        Ok(())
    }

    /// Charges one table row (top-level or nested) against [`MAX_DOC_BLOCKS`].
    pub(crate) fn charge_table_row(&mut self) -> Result<(), ExtractDocumentError> {
        self.charge_table_rows(1)
    }

    /// Charges `count` table rows against [`MAX_DOC_BLOCKS`].
    pub(crate) fn charge_table_rows(&mut self, count: usize) -> Result<(), ExtractDocumentError> {
        self.table_row_count = self.table_row_count.saturating_add(count);
        if self.table_row_count > MAX_DOC_BLOCKS {
            return Err(ExtractDocumentError::LimitsExceeded);
        }
        Ok(())
    }

    /// Charges one table cell (top-level or nested) against [`MAX_DOC_TABLE_CELLS`].
    pub(crate) fn charge_table_cell(&mut self) -> Result<(), ExtractDocumentError> {
        self.cell_count = self.cell_count.saturating_add(1);
        if self.cell_count > MAX_DOC_TABLE_CELLS {
            return Err(ExtractDocumentError::LimitsExceeded);
        }
        Ok(())
    }

    /// Charges one in-cell paragraph (or flattened nested-table line) against both
    /// [`MAX_DOC_BLOCKS`] and [`MAX_DOC_TEXT_BYTES`].
    pub(crate) fn charge_table_paragraph(
        &mut self,
        bytes: usize,
    ) -> Result<(), ExtractDocumentError> {
        self.charge_block(bytes)
    }

    /// Charges `bytes` of extracted text against [`MAX_DOC_TEXT_BYTES`].
    pub(crate) fn charge_text_bytes(&mut self, bytes: usize) -> Result<(), ExtractDocumentError> {
        self.text_bytes = self.text_bytes.saturating_add(bytes);
        if self.text_bytes > MAX_DOC_TEXT_BYTES {
            return Err(ExtractDocumentError::LimitsExceeded);
        }
        Ok(())
    }

    /// Appends one nested-table paragraph to the flattened text of its cell, space-separated,
    /// charging the paragraph and its separator against [`MAX_DOC_TEXT_BYTES`].
    ///
    /// The cell is one `String` rather than a list of paragraphs, so its memory follows its
    /// charged text bytes however many tiny paragraphs it holds. It has no
    /// [`MAX_DOC_PARAGRAPH_BYTES`] cap of its own: several large nested paragraphs may share
    /// one cell within the document's text budget.
    ///
    /// # Errors
    ///
    /// Returns [`ExtractDocumentError::LimitsExceeded`] when the document's text budget runs
    /// out; the cell is then left unchanged.
    pub(crate) fn push_nested_cell_text(
        &mut self,
        cell: &mut String,
        text: &str,
    ) -> Result<(), ExtractDocumentError> {
        let sep = usize::from(!cell.is_empty());
        self.charge_text_bytes(text.len().saturating_add(sep))?;
        if sep == 1 {
            cell.push(' ');
        }
        cell.push_str(text);
        Ok(())
    }

    /// Adds a finalized table block (whose rows, cells, and in-cell paragraphs were already
    /// charged incrementally) if it contains at least one cell.
    pub(crate) fn push_table(&mut self, table: DocTableData) -> Result<(), ExtractDocumentError> {
        let has_cell = table.rows.iter().any(|row| !row.cells.is_empty());
        if !has_cell {
            return Ok(());
        }
        self.charge_block(0)?;
        self.blocks.push(DocBlock::Table(table));
        Ok(())
    }

    fn charge_block(&mut self, bytes: usize) -> Result<(), ExtractDocumentError> {
        self.block_count = self.block_count.saturating_add(1);
        if self.block_count > MAX_DOC_BLOCKS {
            return Err(ExtractDocumentError::LimitsExceeded);
        }
        self.charge_text_bytes(bytes)
    }

    pub(crate) fn finish(self, format: DocumentFormat) -> ExtractedDocument {
        ExtractedDocument {
            format,
            blocks: self.blocks,
        }
    }
}
