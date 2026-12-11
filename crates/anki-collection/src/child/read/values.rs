//! The values of a row as the reader takes them: integers, the bytes SQLite handed over,
//! a note's fields and tags as a card keeps them, and the rowids of a scan.

use std::collections::HashSet;

use fvoci_model::first_chars;
use rusqlite::Row;
use rusqlite::types::ValueRef;

use super::{Stop, damaged};
use crate::Limits;
use crate::collection::Note;
use crate::notes::note_sides;
use crate::wire::{self, DETAIL_BYTES, MAX_FIELDS};

/// A note left out: why, and no tags.
pub(super) fn left_out(reason: &str) -> Note {
    Note {
        model: 0,
        tags: Vec::new(),
        fields: Err(wire::cut(reason, DETAIL_BYTES).to_owned()),
    }
}

/// The rowids of a table's scan, which rise in a b-tree no page of which is shared.
pub(super) struct Rising {
    table: &'static str,
    last: Option<i64>,
}

impl Rising {
    pub(super) fn new(table: &'static str) -> Self {
        Self { table, last: None }
    }

    pub(super) fn check(&mut self, rowid: i64) -> Result<(), Stop> {
        if self.last.is_some_and(|last| rowid <= last) {
            return Err(damaged(format!(
                "its {} table is damaged: a page of it is shared, and its rows come again",
                self.table
            )));
        }
        self.last = Some(rowid);
        Ok(())
    }
}

/// The value at `index` of `row` if it is an integer.
pub(super) fn integer(row: &Row<'_>, index: usize) -> rusqlite::Result<Option<i64>> {
    Ok(match row.get_ref(index)? {
        ValueRef::Integer(value) => Some(value),
        _ => None,
    })
}

/// The bytes SQLite handed over for `value`.
pub(super) fn bytes_of(value: ValueRef<'_>) -> u64 {
    match value {
        ValueRef::Text(bytes) | ValueRef::Blob(bytes) => {
            u64::try_from(bytes.len()).unwrap_or(u64::MAX)
        }
        ValueRef::Integer(_) | ValueRef::Real(_) => 8,
        ValueRef::Null => 0,
    }
}

/// A note's fields, split at U+001F and read as a card keeps them; why not, when they
/// are not UTF-8 text or hold U+0000.
pub(super) fn fields_of(
    value: ValueRef<'_>,
    limits: &Limits,
) -> Result<Vec<crate::Side>, &'static str> {
    let text = value
        .as_str()
        .map_err(|_| "its fields are not UTF-8 text")?;
    if text.contains('\0') {
        return Err("its fields hold U+0000");
    }
    let fields: Vec<&str> = text.split('\u{1f}').take(MAX_FIELDS).collect();
    let chars = usize::try_from(limits.side_chars.get()).unwrap_or(usize::MAX);
    let media = usize::try_from(limits.field_media.get()).unwrap_or(usize::MAX);
    Ok(note_sides(&fields, chars, media))
}

/// A note's tags as a card keeps them: each once, without a control character, cut to
/// [`Limits::tag_chars`], the first [`Limits::tags`] of them; none if they are not text.
pub(super) fn tags_of(value: ValueRef<'_>, limits: &Limits) -> Vec<String> {
    let Ok(text) = value.as_str() else {
        return Vec::new();
    };
    let most = usize::try_from(limits.tags.get()).unwrap_or(usize::MAX);
    let chars = usize::try_from(limits.tag_chars.get()).unwrap_or(usize::MAX);
    let mut seen = HashSet::new();
    let mut tags = Vec::new();
    for tag in text.split_whitespace() {
        if tags.len() >= most {
            break;
        }
        let tag = first_chars(tag, chars);
        if !tag.chars().any(char::is_control) && seen.insert(tag) {
            tags.push(tag.to_owned());
        }
    }
    tags
}
