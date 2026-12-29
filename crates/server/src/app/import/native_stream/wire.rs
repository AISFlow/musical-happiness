//! The lines of an archive as they are read: each within its limit, and its block decoded.

use std::io::{self, BufRead};

use fvoci_model::SHARED_VIEW_MEMBERS;
use fvoci_model::{Block, BlockType, Body, JsonMap};
use serde::Deserialize;
use serde_json::value::RawValue;

use crate::error::{AppError, Reason};

/// Unparsed JSON slice kept verbatim until dispatched to its typed target struct (`H-4`).
#[derive(Deserialize)]
#[serde(transparent)]
pub(in crate::app::import) struct RawJson(Box<RawValue>);

impl RawJson {
    pub(in crate::app::import) fn get(&self) -> &str {
        self.0.get()
    }
}

/// Streaming envelope for a `container.jsonl` line whose `data` payload stays an unparsed
/// [`RawJson`] until dispatched to its typed target struct (`H-4`).
#[derive(Default, Deserialize)]
#[serde(default)]
pub(in crate::app::import) struct RawArchiveLine {
    #[serde(rename = "type")]
    pub(in crate::app::import) line_type: String,
    pub(in crate::app::import) data: Option<RawJson>,
}

/// Typed `block` wire payload keeping `body` as `Option<RawJson>` so large card/page
/// bodies never materialize as untyped `serde_json::Value` trees (`H-4`). Its members are
/// those of [`Block`], read as `Block` reads them but for `deletedAt`: a line may say a
/// deletion time `Block` refuses (zero or less), which the import clears anyway.
/// [`decode_archive_block`] names every member of both, and the test
/// `an_archive_line_reads_back_every_field_of_its_block` writes a block with each field
/// set and reads it back: a field one has and the other lacks fails one or the other.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::app::import) struct ArchiveBlockWire {
    #[serde(default)]
    id: String,
    #[serde(default)]
    parent_id: String,
    #[serde(default)]
    created_by: String,
    #[serde(default)]
    modified_by: String,
    #[serde(rename = "type")]
    block_type: BlockType,
    #[serde(default)]
    title: String,
    #[serde(default)]
    fields: JsonMap,
    #[serde(default)]
    body: Option<RawJson>,
    #[serde(default)]
    created_at: i64,
    #[serde(default)]
    updated_at: i64,
    #[serde(default, deserialize_with = "fvoci_model::non_null")]
    deleted_at: Option<i64>,
    #[serde(default)]
    container_id: String,
    #[serde(default, deserialize_with = "fvoci_model::card_number_as_sent")]
    number: Option<u32>,
    #[serde(default)]
    edited_at: i64,
}

/// Maximum Unicode scalar values echoed for an unknown view key in 400 error details.
const MAX_UNKNOWN_KEY_PREVIEW_CHARS: usize = 64;

fn preview_unknown_key(key: &str) -> std::borrow::Cow<'_, str> {
    match key.char_indices().nth(MAX_UNKNOWN_KEY_PREVIEW_CHARS) {
        Some((byte_idx, _)) => std::borrow::Cow::Owned(format!("{}...", &key[..byte_idx])),
        None => std::borrow::Cow::Borrowed(key),
    }
}

pub(in crate::app::import) fn decode_archive_block(
    raw_data: &str,
    line_number: usize,
) -> Result<Block, AppError> {
    let wire: ArchiveBlockWire = serde_json::from_str(raw_data).map_err(|error| {
        AppError::bad_request(format_args!(
            "invalid block in archive line {line_number}: {error}"
        ))
    })?;
    if wire.block_type == BlockType::View
        && let Some(unknown) = wire
            .fields
            .keys()
            .find(|key| !SHARED_VIEW_MEMBERS.contains(&key.as_str()))
    {
        let preview = preview_unknown_key(unknown);
        return Err(AppError::bad_request(format_args!(
            "view block in archive line {line_number} uses unknown field {preview:?}"
        )));
    }
    // Every member by name, and every field of the block: neither has one the other lacks.
    let ArchiveBlockWire {
        id,
        parent_id,
        created_by,
        modified_by,
        block_type,
        title,
        fields,
        body,
        created_at,
        updated_at,
        deleted_at,
        container_id,
        number,
        edited_at,
    } = wire;
    let body: Option<Body> = match body {
        Some(raw_body) => serde_json::from_str(raw_body.get()).map_err(|error| {
            AppError::bad_request(format_args!(
                "invalid block in archive line {line_number}: {error}"
            ))
        })?,
        None => None,
    };
    Ok(Block {
        id,
        parent_id,
        created_by,
        modified_by,
        block_type,
        title,
        fields,
        body,
        created_at,
        updated_at,
        deleted_at,
        container_id,
        number,
        edited_at,
    })
}

/// Reads the next `\n`-terminated line (or final line at EOF) from `reader` into `buf`
/// without allocating beyond `max_line_bytes` or reading past `max_total_bytes`.
///
/// Returns `Ok(true)` if any bytes were read for this line, or `Ok(false)` at EOF.
pub(in crate::app::import) fn read_bounded_line(
    reader: &mut impl BufRead,
    buf: &mut Vec<u8>,
    max_line_bytes: usize,
    total_read: &mut u64,
    max_total_bytes: u64,
    entry_name: &str,
) -> Result<bool, AppError> {
    buf.clear();
    let mut saw_any = false;
    loop {
        let available = match reader.fill_buf() {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => {
                return Err(AppError::bad_request(format_args!(
                    "cannot read archive entry: {error}"
                )));
            }
        };
        if available.is_empty() {
            return Ok(saw_any);
        }
        saw_any = true;
        let (consume, found_newline) = match available.iter().position(|&byte| byte == b'\n') {
            Some(pos) => (pos + 1, true),
            None => (available.len(), false),
        };
        let consume_u64 = u64::try_from(consume).unwrap_or(u64::MAX);
        *total_read = total_read.saturating_add(consume_u64);
        if *total_read > max_total_bytes {
            return Err(AppError::too_large(
                format_args!(
                    "the archive entry {entry_name} unpacks to more than {max_total_bytes} bytes"
                ),
                max_total_bytes,
            )
            .with_reason(Reason::ArchiveEntryTooLarge));
        }
        let payload_len = if found_newline { consume - 1 } else { consume };
        if buf.len().saturating_add(payload_len) > max_line_bytes {
            let limit = u64::try_from(max_line_bytes).unwrap_or(u64::MAX);
            return Err(AppError::too_large(
                format_args!("a line of {entry_name} exceeds the {max_line_bytes}-byte limit"),
                limit,
            )
            .with_reason(Reason::ArchiveEntryTooLarge));
        }
        buf.extend_from_slice(&available[..payload_len]);
        reader.consume(consume);
        if found_newline {
            return Ok(true);
        }
    }
}
