//! The protocol between the parent and the child, both ends of it.
//!
//! The parent writes a [`Request`] of fixed size to the child's standard input (the
//! length of the collection, the limits, how long the child has and the parent's
//! process id), then the bytes of the collection, as many as the request says, and
//! closes it. The child answers on its standard output with [`REPLY_MAGIC`] and then
//! frames: a tag (one byte), the length of its body (`u32`) and the body. Numbers are
//! little-endian; a string is its length (`u32`) and as many bytes of UTF-8; a list is
//! its count (`u32`) and as many items.
//!
//! * `C`, created: the collection's creation (`i64`, seconds). First, once.
//! * `T`, a note type: its id (`i64`), cloze (`u8`), its fields' names (a list of
//!   strings) and its templates (a list of two lists each, the places among the fields
//!   of those its question shows and of those its answer shows besides, a `u8` each).
//! * `D`, a deck: its id (`i64`) and name (a string).
//! * `N`, a note: its id and note type (`i64` each), its tags (a list of strings), then
//!   `0` and its fields (a list of a text and a list of media names, each), or `1` and
//!   why it was left out (a string).
//! * `K`, a card: eleven `i64`, as [`crate::Card`] has them.
//! * `R`, the last review of a card: the card and when (`i64` each).
//! * `U`, a row left out: what it is and why (two strings).
//! * `E`, the end: an empty body. Nothing follows.
//! * `X`, a refusal: why (`u8`: 1 too many cards, with how many as a `u64`; 2 not an
//!   Anki collection, 3 unreadable, 4 the child could not confine itself, with the
//!   detail as a string). Nothing follows; what came before counts for nothing.
//!
//! The parent reads the frames into the types they stand for as they come, and trusts
//! none of them ([`assemble`]): each length, count and string is checked again against
//! the limits, and the notes are charged to their budget as they are read.

pub(crate) mod assemble;

use std::io::{self, Write};
use std::num::{NonZeroU32, NonZeroU64};
use std::time::Duration;

use crate::Limits;
use crate::collection::{Card, Note, NoteType};

/// What a request begins with.
const REQUEST_MAGIC: [u8; 8] = *b"FVANKQ01";

/// What an answer begins with.
pub(crate) const REPLY_MAGIC: [u8; 8] = *b"FVANKR01";

/// The bytes of a request: the magic, the length of the collection, the eleven limits,
/// the time the child has and the parent's process id.
pub(crate) const REQUEST_BYTES: usize = 8 + 8 + 8 + 4 + 4 + 8 + 4 + 4 + 4 + 4 + 4 + 8 + 4 + 8 + 4;

/// The bytes of a frame's head: its tag and the length of its body.
pub(crate) const FRAME_HEAD_BYTES: usize = 5;

/// The most bytes of the detail of a refusal, and of what a row left out is and why.
pub(crate) const DETAIL_BYTES: usize = 512;

/// The most note types, and the most decks, of a collection.
pub(crate) const MAX_MODELS: usize = 1_000;

/// The most fields and templates of one note type, and fields of one note: a field's
/// place among its type's is written in a byte.
pub(crate) const MAX_FIELDS: usize = 100;

/// What holding a string costs the parent besides its bytes, as the budgets count it:
/// its header and its allocation's rounding.
pub(crate) const HELD_PER_STRING: u64 = 32;

/// The most bytes of the body of a note's frame that says it was left out: its id, its
/// type, no tags, its flag and why.
pub(crate) const LEFT_OUT_NOTE_BYTES: u64 = 8 + 8 + 4 + 1 + 4 + 512;
const _: () = assert!(DETAIL_BYTES == 512, "LEFT_OUT_NOTE_BYTES counts the detail");

/// What a frame of `col` may hold besides its strings' bytes: its id, flag and counts.
const COL_FRAME_SLACK: u64 = 64 * 1024;

/// The tags of the frames.
pub(crate) mod tag {
    pub(crate) const CREATED: u8 = b'C';
    pub(crate) const NOTE_TYPE: u8 = b'T';
    pub(crate) const DECK: u8 = b'D';
    pub(crate) const NOTE: u8 = b'N';
    pub(crate) const CARD: u8 = b'K';
    pub(crate) const REVIEW: u8 = b'R';
    pub(crate) const UNREAD: u8 = b'U';
    pub(crate) const END: u8 = b'E';
    pub(crate) const REFUSAL: u8 = b'X';
}

/// What the parent asks: how many bytes of collection follow, within which limits, and
/// for how long. It says who it is: a child whose parent is another process was
/// orphaned before it could arrange to die with it, and ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Request {
    pub(crate) collection_bytes: u64,
    pub(crate) limits: Limits,
    /// How long the child has, for the deadline of its statements: what is left of the
    /// import's, which the parent holds whatever the child does.
    pub(crate) within: Duration,
    pub(crate) parent: u32,
}

impl Request {
    /// The request as it is written.
    pub(crate) fn encode(&self) -> [u8; REQUEST_BYTES] {
        let limits = &self.limits;
        let mut bytes = Vec::with_capacity(REQUEST_BYTES);
        bytes.extend_from_slice(&REQUEST_MAGIC);
        bytes.extend_from_slice(&self.collection_bytes.to_le_bytes());
        bytes.extend_from_slice(&limits.collection_bytes.get().to_le_bytes());
        for small in [limits.cards, limits.note_bytes] {
            bytes.extend_from_slice(&small.get().to_le_bytes());
        }
        bytes.extend_from_slice(&limits.notes_bytes.get().to_le_bytes());
        for small in [
            limits.col_value_bytes,
            limits.side_chars,
            limits.field_media,
            limits.tags,
            limits.tag_chars,
        ] {
            bytes.extend_from_slice(&small.get().to_le_bytes());
        }
        bytes.extend_from_slice(&limits.address_space_bytes.get().to_le_bytes());
        bytes.extend_from_slice(&limits.cpu_seconds.get().to_le_bytes());
        let within = u64::try_from(self.within.as_millis()).unwrap_or(u64::MAX);
        bytes.extend_from_slice(&within.to_le_bytes());
        bytes.extend_from_slice(&self.parent.to_le_bytes());
        bytes
            .try_into()
            .expect("the fields of a request add up to REQUEST_BYTES")
    }

    /// The request in `bytes`, unless they are not one.
    pub(crate) fn decode(bytes: &[u8; REQUEST_BYTES]) -> Option<Self> {
        let mut reader = Reader::new(bytes);
        if reader.take(REQUEST_MAGIC.len())? != REQUEST_MAGIC {
            return None;
        }
        let collection_bytes = reader.u64()?;
        let collection_limit = NonZeroU64::new(reader.u64()?)?;
        if collection_bytes > collection_limit.get() {
            return None;
        }
        let small = |reader: &mut Reader<'_>| NonZeroU32::new(reader.u32()?);
        let (cards, note_bytes) = (small(&mut reader)?, small(&mut reader)?);
        let notes_budget = NonZeroU64::new(reader.u64()?)?;
        let col_value_bytes = small(&mut reader)?;
        let side_chars = small(&mut reader)?;
        let field_media = small(&mut reader)?;
        let tags = small(&mut reader)?;
        let tag_chars = small(&mut reader)?;
        let address_space_bytes = NonZeroU64::new(reader.u64()?)?;
        let cpu_seconds = small(&mut reader)?;
        let within = Duration::from_millis(reader.u64()?);
        let parent = reader.u32()?;
        let limits = Limits {
            collection_bytes: collection_limit,
            cards,
            note_bytes,
            notes_bytes: notes_budget,
            col_value_bytes,
            side_chars,
            field_media,
            tags,
            tag_chars,
            address_space_bytes,
            cpu_seconds,
        };
        Some(Self {
            collection_bytes,
            limits,
            within,
            parent,
        })
    }
}

/// Why the child gives no collection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// More cards or notes than the limit: as many as were counted.
    TooManyCards(u64),
    /// Not a collection Anki writes: the detail.
    NotAnki(String),
    /// SQLite could not read it, or it is damaged: the detail.
    Unreadable(String),
    /// The child could not confine itself: the detail.
    Unavailable(String),
}

/// A frame's body, written up.
#[derive(Debug, Default)]
pub(crate) struct Body(Vec<u8>);

impl Body {
    pub(crate) fn i64(&mut self, value: i64) -> &mut Self {
        self.0.extend_from_slice(&value.to_le_bytes());
        self
    }

    pub(crate) fn u8(&mut self, value: u8) -> &mut Self {
        self.0.push(value);
        self
    }

    /// A count of a list.
    pub(crate) fn count(&mut self, count: usize) -> &mut Self {
        let count = u32::try_from(count).expect("a list of the protocol is bounded");
        self.0.extend_from_slice(&count.to_le_bytes());
        self
    }

    pub(crate) fn str(&mut self, text: &str) -> &mut Self {
        self.count(text.len());
        self.0.extend_from_slice(text.as_bytes());
        self
    }

    /// The body's length, in bytes.
    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    /// Writes the frame of `tag` with this body.
    pub(crate) fn write(&self, output: &mut impl Write, tag: u8) -> io::Result<()> {
        let length = u32::try_from(self.0.len()).map_err(io::Error::other)?;
        output.write_all(&[tag])?;
        output.write_all(&length.to_le_bytes())?;
        output.write_all(&self.0)
    }
}

/// The body of a note type's frame.
pub(crate) fn note_type_body(id: i64, kind: &NoteType) -> Body {
    let mut body = Body::default();
    body.i64(id)
        .u8(u8::from(kind.cloze))
        .count(kind.fields.len());
    for name in &kind.fields {
        body.str(name);
    }
    body.count(kind.templates.len());
    for template in &kind.templates {
        for side in [&template.front, &template.back] {
            body.count(side.len());
            for &place in side {
                body.u8(u8::try_from(place).expect("a place among at most MAX_FIELDS fields"));
            }
        }
    }
    body
}

/// The body of a note's frame.
pub(crate) fn note_body(id: i64, note: &Note) -> Body {
    let mut body = Body::default();
    body.i64(id).i64(note.model).count(note.tags.len());
    for tag in &note.tags {
        body.str(tag);
    }
    match &note.fields {
        Ok(fields) => {
            body.u8(0).count(fields.len());
            for field in fields {
                body.str(&field.text).count(field.media.len());
                for name in &field.media {
                    body.str(name);
                }
            }
        }
        Err(reason) => {
            body.u8(1).str(reason);
        }
    }
    body
}

/// What holding `note`, whose frame's body is `body_bytes` long, costs the parent, as
/// the notes' budget counts it: the body and every string of it. A note left out costs
/// nothing of it: it holds no tags and is no longer than [`LEFT_OUT_NOTE_BYTES`].
pub(crate) fn held(body_bytes: usize, note: &Note) -> u64 {
    let Ok(fields) = &note.fields else {
        return 0;
    };
    let strings = note.tags.len()
        + fields
            .iter()
            .map(|field| 1 + field.media.len())
            .sum::<usize>();
    cost(body_bytes, strings)
}

/// What a body of `bytes` holding `strings` strings costs the parent.
fn cost(bytes: usize, strings: usize) -> u64 {
    let bytes = u64::try_from(bytes).unwrap_or(u64::MAX);
    let strings = u64::try_from(strings).unwrap_or(u64::MAX);
    bytes.saturating_add(strings.saturating_mul(HELD_PER_STRING))
}

/// The bytes the note types and decks of a collection may cost the parent together:
/// twice what one value of `col` may have, and room for their ids and counts.
pub(crate) fn col_budget(limits: &Limits) -> u64 {
    u64::from(limits.col_value_bytes.get())
        .saturating_add(COL_FRAME_SLACK)
        .saturating_mul(2)
}

/// What the frame of a note type or a deck, of `bytes` holding `strings` strings, costs
/// of [`col_budget`].
pub(crate) fn col_cost(bytes: usize, strings: usize) -> u64 {
    cost(bytes, strings)
}

/// The body of a card's frame.
pub(crate) fn card_body(card: &Card) -> Body {
    let mut body = Body::default();
    for value in [
        card.id,
        card.note,
        card.deck,
        card.ord,
        card.kind,
        card.queue,
        card.due,
        card.ivl,
        card.factor,
        card.reps,
        card.lapses,
    ] {
        body.i64(value);
    }
    body
}

/// The body of a refusal's frame, its detail cut to [`DETAIL_BYTES`].
pub(crate) fn refusal_body(refusal: &Refusal) -> Body {
    let mut body = Body::default();
    let (code, detail) = match refusal {
        Refusal::TooManyCards(count) => {
            body.u8(1).0.extend_from_slice(&count.to_le_bytes());
            return body;
        }
        Refusal::NotAnki(detail) => (2, detail),
        Refusal::Unreadable(detail) => (3, detail),
        Refusal::Unavailable(detail) => (4, detail),
    };
    body.u8(code).str(cut(detail, DETAIL_BYTES));
    body
}

/// The longest start of `text` of at most `most` bytes that ends on a character.
pub(crate) fn cut(text: &str, most: usize) -> &str {
    if text.len() <= most {
        return text;
    }
    let mut end = most;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Bytes read from the front.
pub(crate) struct Reader<'bytes> {
    bytes: &'bytes [u8],
}

impl<'bytes> Reader<'bytes> {
    pub(crate) fn new(bytes: &'bytes [u8]) -> Self {
        Self { bytes }
    }

    /// The next `count` bytes, if there are as many.
    pub(crate) fn take(&mut self, count: usize) -> Option<&'bytes [u8]> {
        let (taken, rest) = self.bytes.split_at_checked(count)?;
        self.bytes = rest;
        Some(taken)
    }

    pub(crate) fn u8(&mut self) -> Option<u8> {
        self.take(1)?.first().copied()
    }

    pub(crate) fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    pub(crate) fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    pub(crate) fn i64(&mut self) -> Option<i64> {
        Some(i64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    /// A count of at most `most` items.
    pub(crate) fn count(&mut self, most: usize) -> Option<usize> {
        usize::try_from(self.u32()?)
            .ok()
            .filter(|count| *count <= most)
    }

    /// A string of at most `most` bytes of UTF-8.
    pub(crate) fn str(&mut self, most: usize) -> Option<String> {
        let length = self.count(most)?;
        let bytes = self.take(length)?;
        std::str::from_utf8(bytes).ok().map(str::to_owned)
    }

    /// Nothing is left.
    pub(crate) fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }
}

#[cfg(test)]
mod tests;
