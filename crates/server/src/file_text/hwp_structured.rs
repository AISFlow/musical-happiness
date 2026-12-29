//! Structured Hancom HWP 5.0 OLE2 binary extractor (`DocInfo` + `BodyText/Section*`).

mod section;

use std::io::Read;

use flate2::read::DeflateDecoder;

use super::cfb::{Cfb, CfbReadError, read_u16_le, read_u32_le};
use super::document::{
    DocBuilder, DocumentFormat, ExtractDocumentError, ExtractedDocument,
    heading_level_from_style_name, outline_level_to_heading,
};
use super::hwp::{
    BLOCKED_FLAGS, EXTENDED_RECORD_SIZE, FILE_HEADER_MIN_LEN, FLAG_COMPRESSED, HWP_SIGNATURE,
    MAX_HWP_RECORDS, MAX_PARA_RECORD_BYTES, SKIP_CHUNK, sorted_sections,
};
use section::parse_section_structured;

/// `DocInfo` record tag for paragraph shape (`HWPTAG_PARA_SHAPE`).
const HWPTAG_PARA_SHAPE: u32 = 25;
/// `DocInfo` record tag for style definition (`HWPTAG_STYLE`).
const HWPTAG_STYLE: u32 = 26;
/// `BodyText` record tag for paragraph header (`HWPTAG_PARA_HEADER`).
const HWPTAG_PARA_HEADER: u32 = 66;
/// `BodyText` record tag for control header (`HWPTAG_CTRL_HEADER`).
const HWPTAG_CTRL_HEADER: u32 = 71;
/// `BodyText` record tag for paragraph list header (`HWPTAG_LIST_HEADER`).
const HWPTAG_LIST_HEADER: u32 = 72;
/// `BodyText` record tag for table properties (`HWPTAG_TABLE`).
const HWPTAG_TABLE: u32 = 77;
/// Maximum nested table depth tracked before flattening.
const MAX_TABLE_NESTING: usize = 8;
/// Maximum `DocInfo` style or para-shape entries kept in memory.
const MAX_DOC_INFO_ENTRIES: usize = 4_096;
/// Row-index ceiling below which sparse empty covered rows are preserved explicitly.
const PRESERVE_SPARSE_ROW_LIMIT: u16 = 200;

fn map_cfb_error(error: CfbReadError) -> ExtractDocumentError {
    match error {
        CfbReadError::Corrupt => ExtractDocumentError::Corrupt,
        CfbReadError::BudgetExceeded => ExtractDocumentError::LimitsExceeded,
    }
}

/// Detects and extracts a structured [`ExtractedDocument`] from an HWP 5.0 compound file.
///
/// Returns `None` if `cfb` is not an HWP 5.0 file (no `FileHeader` with the HWP
/// signature), or `Some(Result<...>)` once identified as HWP 5.0.
pub(crate) fn extract_hwp_document(
    cfb: &Cfb<'_>,
    budget: &mut u64,
) -> Option<Result<ExtractedDocument, ExtractDocumentError>> {
    let header_idx = cfb.root_stream("FileHeader")?;
    let header = match cfb.read_stream_strict(header_idx, budget) {
        Ok(bytes) => bytes,
        Err(error) => return Some(Err(map_cfb_error(error))),
    };
    if header.len() < FILE_HEADER_MIN_LEN
        || header.get(..HWP_SIGNATURE.len()) != Some(HWP_SIGNATURE)
    {
        return None;
    }
    Some(extract_identified_hwp(cfb, &header, budget))
}

/// Whether an HWP 5.0 stream (`DocInfo` / `BodyText/Section*`) is raw-DEFLATE compressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StreamCompression {
    Plain,
    Deflate,
}

/// Whether the first row of an HWP 5.0 table is marked as a repeating header row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TableHeaderMode {
    None,
    FirstRow,
}

fn extract_identified_hwp(
    cfb: &Cfb<'_>,
    header: &[u8],
    budget: &mut u64,
) -> Result<ExtractedDocument, ExtractDocumentError> {
    let flags = read_u32_le(header, 36).ok_or(ExtractDocumentError::Corrupt)?;
    if (flags & BLOCKED_FLAGS) != 0 {
        return Err(ExtractDocumentError::Encrypted);
    }
    let compression = if (flags & FLAG_COMPRESSED) != 0 {
        StreamCompression::Deflate
    } else {
        StreamCompression::Plain
    };
    let doc_info = parse_doc_info(cfb, compression, budget)?;

    let body_storage = cfb
        .root_storage("BodyText")
        .ok_or(ExtractDocumentError::Corrupt)?;
    let sections = sorted_sections(cfb, body_storage);
    if sections.is_empty() {
        return Err(ExtractDocumentError::Corrupt);
    }

    let mut builder = DocBuilder::default();
    for section_idx in sections {
        let raw = cfb
            .read_stream_strict(section_idx, budget)
            .map_err(map_cfb_error)?;
        match compression {
            StreamCompression::Deflate => {
                let mut decoder = DeflateDecoder::new(raw.as_slice());
                parse_section_structured(&mut decoder, &doc_info, budget, &mut builder)?;
            }
            StreamCompression::Plain => {
                // `read_stream_strict` already deducted `raw.len()` from the shared budget.
                let mut stream_budget = u64::try_from(raw.len()).unwrap_or(u64::MAX);
                let mut cursor = raw.as_slice();
                parse_section_structured(&mut cursor, &doc_info, &mut stream_budget, &mut builder)?;
            }
        }
    }

    Ok(builder.finish(DocumentFormat::Hwp))
}

#[derive(Debug, Default)]
struct DocInfoStyles {
    para_shapes: Vec<Option<u8>>,
    styles: Vec<Option<u8>>,
}

impl DocInfoStyles {
    fn resolve(&self, para_shape_id: usize, style_id: usize) -> Option<u8> {
        self.para_shapes
            .get(para_shape_id)
            .copied()
            .flatten()
            .or_else(|| self.styles.get(style_id).copied().flatten())
    }
}

fn parse_doc_info(
    cfb: &Cfb<'_>,
    compression: StreamCompression,
    budget: &mut u64,
) -> Result<DocInfoStyles, ExtractDocumentError> {
    let Some(doc_info_idx) = cfb.root_stream("DocInfo") else {
        return Ok(DocInfoStyles::default());
    };
    let raw = cfb
        .read_stream_strict(doc_info_idx, budget)
        .map_err(map_cfb_error)?;
    let mut info = DocInfoStyles::default();
    match compression {
        StreamCompression::Deflate => {
            let mut decoder = DeflateDecoder::new(raw.as_slice());
            scan_doc_info_records(&mut decoder, budget, &mut info)?;
        }
        StreamCompression::Plain => {
            // `read_stream_strict` already deducted `raw.len()` from the shared budget.
            let mut stream_budget = u64::try_from(raw.len()).unwrap_or(u64::MAX);
            let mut cursor = raw.as_slice();
            scan_doc_info_records(&mut cursor, &mut stream_budget, &mut info)?;
        }
    }
    Ok(info)
}

fn scan_doc_info_records<R: Read>(
    reader: &mut R,
    budget: &mut u64,
    info: &mut DocInfoStyles,
) -> Result<(), ExtractDocumentError> {
    let mut payload = Vec::new();
    let mut records = 0_usize;
    while let Some((tag_id, _level, has_payload)) =
        read_next_record(reader, budget, &mut records, &mut payload, |tag| {
            tag == HWPTAG_PARA_SHAPE || tag == HWPTAG_STYLE
        })?
    {
        if !has_payload {
            continue;
        }
        if tag_id == HWPTAG_PARA_SHAPE && info.para_shapes.len() < MAX_DOC_INFO_ENTRIES {
            let level = read_u32_le(&payload, 0).and_then(|prop1| {
                let heading_type = (prop1 >> 23) & 0x3;
                let heading_level = (prop1 >> 25) & 0x7;
                (heading_type == 1)
                    .then(|| outline_level_to_heading(heading_level))
                    .flatten()
            });
            info.para_shapes.push(level);
        } else if tag_id == HWPTAG_STYLE && info.styles.len() < MAX_DOC_INFO_ENTRIES {
            let level = parse_style_heading(&payload, &info.para_shapes);
            info.styles.push(level);
        }
    }
    Ok(())
}

fn parse_style_heading(payload: &[u8], para_shapes: &[Option<u8>]) -> Option<u8> {
    let (local_name, after_local) = read_utf16_prefixed(payload, 0)?;
    let (eng_name, after_eng) = read_utf16_prefixed(payload, after_local)?;
    // After local_name and eng_name: kind (1), next_id (1), lang_id (2), para_shape_id (2).
    let para_shape_id = read_u16_le(payload, after_eng.checked_add(4)?).map(usize::from);
    para_shape_id
        .and_then(|id| para_shapes.get(id).copied().flatten())
        .or_else(|| heading_level_from_style_name(&eng_name))
        .or_else(|| heading_level_from_style_name(&local_name))
}

fn read_utf16_prefixed(payload: &[u8], offset: usize) -> Option<(String, usize)> {
    let len = usize::from(read_u16_le(payload, offset)?);
    let start = offset.checked_add(2)?;
    let byte_len = len.checked_mul(2)?;
    let end = start.checked_add(byte_len)?;
    let slice = payload.get(start..end)?;
    let units: Vec<u16> = slice
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    Some((String::from_utf16_lossy(&units), end))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StrictRead {
    Complete,
    CleanEof,
}

/// Reads the next HWP 5.0 record strictly under `budget`, returning `Ok(None)` at clean EOF.
fn read_next_record<R: Read, F: Fn(u32) -> bool>(
    reader: &mut R,
    budget: &mut u64,
    records: &mut usize,
    payload: &mut Vec<u8>,
    want_payload: F,
) -> Result<Option<(u32, u32, bool)>, ExtractDocumentError> {
    let mut header_buf = [0_u8; 4];
    match read_exact_strict(reader, &mut header_buf, budget)? {
        StrictRead::CleanEof => return Ok(None),
        StrictRead::Complete => {}
    }
    *records = records.saturating_add(1);
    if *records > MAX_HWP_RECORDS {
        return Err(ExtractDocumentError::LimitsExceeded);
    }

    let header = u32::from_le_bytes(header_buf);
    let tag_id = header & 0x3FF;
    let level = (header >> 10) & 0x3FF;
    let raw_size = (header >> 20) & 0xFFF;
    let size = if raw_size == EXTENDED_RECORD_SIZE {
        let mut ext_buf = [0_u8; 4];
        match read_exact_strict(reader, &mut ext_buf, budget)? {
            StrictRead::Complete => u32::from_le_bytes(ext_buf),
            StrictRead::CleanEof => return Err(ExtractDocumentError::Corrupt),
        }
    } else {
        raw_size
    };

    let size_u64 = u64::from(size);
    if want_payload(tag_id) {
        let size_usize = usize::try_from(size).map_err(|_| ExtractDocumentError::Corrupt)?;
        if size_usize > MAX_PARA_RECORD_BYTES || size_u64 > *budget {
            return Err(ExtractDocumentError::LimitsExceeded);
        }
        payload.resize(size_usize, 0);
        match read_exact_strict(reader, payload, budget)? {
            StrictRead::Complete => Ok(Some((tag_id, level, true))),
            StrictRead::CleanEof => Err(ExtractDocumentError::Corrupt),
        }
    } else {
        skip_strict(reader, size_u64, budget)?;
        payload.clear();
        Ok(Some((tag_id, level, false)))
    }
}

fn read_exact_strict<R: Read>(
    reader: &mut R,
    buf: &mut [u8],
    budget: &mut u64,
) -> Result<StrictRead, ExtractDocumentError> {
    if buf.is_empty() {
        return Ok(StrictRead::Complete);
    }
    let want = u64::try_from(buf.len()).unwrap_or(u64::MAX);
    if want > *budget {
        // Distinguish exact-budget clean EOF from an overflow bomb.
        let mut probe = [0_u8; 1];
        return match reader.read(&mut probe) {
            Ok(0) => Ok(StrictRead::CleanEof),
            Ok(_) => Err(ExtractDocumentError::LimitsExceeded),
            Err(_) => Err(ExtractDocumentError::Corrupt),
        };
    }
    let mut filled = 0_usize;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => {
                return if filled == 0 {
                    Ok(StrictRead::CleanEof)
                } else {
                    Err(ExtractDocumentError::Corrupt)
                };
            }
            Err(_) => return Err(ExtractDocumentError::Corrupt),
            Ok(read) => {
                filled += read;
                *budget = budget.saturating_sub(u64::try_from(read).unwrap_or(0));
            }
        }
    }
    Ok(StrictRead::Complete)
}

fn skip_strict<R: Read>(
    reader: &mut R,
    mut count: u64,
    budget: &mut u64,
) -> Result<(), ExtractDocumentError> {
    if count == 0 {
        return Ok(());
    }
    if count > *budget {
        return Err(ExtractDocumentError::LimitsExceeded);
    }
    let mut scratch = [0_u8; SKIP_CHUNK];
    while count > 0 {
        let take = usize::try_from(count).unwrap_or(SKIP_CHUNK).min(SKIP_CHUNK);
        match reader.read(&mut scratch[..take]) {
            Ok(0) | Err(_) => return Err(ExtractDocumentError::Corrupt),
            Ok(read) => {
                let read_u64 = u64::try_from(read).unwrap_or(0);
                count = count.saturating_sub(read_u64);
                *budget = budget.saturating_sub(read_u64);
            }
        }
    }
    Ok(())
}
