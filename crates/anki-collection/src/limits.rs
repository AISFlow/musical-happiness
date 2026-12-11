//! What one reading of a collection is held to: each limit with its default and the
//! reason for it. The child holds itself to them and the parent checks what comes back
//! against the same numbers, so that neither trusts the other to.

use std::num::{NonZeroU32, NonZeroU64};

use fvoci_model::fsrs::{FSRS_CARD_TEXT_MAX_CHARS, FSRS_MAX_TAGS, FSRS_TAG_MAX_CHARS};

/// A mebibyte.
const MIB: u64 = 1024 * 1024;

/// The limits of one reading. No limit can be zero; [`Limits::default`] gives the
/// defaults, and a caller changes a field with struct update syntax.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The largest collection read, in bytes: what the server copies out of a package
    /// at most. Default 256 MiB, as many as the copy holds.
    pub collection_bytes: NonZeroU64,
    /// The most cards, and the most notes, of a deck. Default 5,000.
    pub cards: NonZeroU32,
    /// The most bytes of one note's fields and tags, as SQLite returns them: a note past
    /// it is left out. Default 256 KiB: the two sides of a card keep 2 × 10,000
    /// characters of up to four bytes, with room for their markup.
    pub note_bytes: NonZeroU32,
    /// The most bytes of the notes, twice over: of their fields and tags as SQLite
    /// returns them (what the child reads), and of what is kept of them (what the parent
    /// holds, each string counted with what holding it costs). A note past either is
    /// left out. Default 64 MiB.
    pub notes_bytes: NonZeroU64,
    /// The most bytes of `col`'s note types and of its decks, each, as JSON. Default
    /// 8 MiB.
    pub col_value_bytes: NonZeroU32,
    /// The most characters of a field's text kept: what a card's side keeps.
    pub side_chars: NonZeroU32,
    /// The most media a field keeps, each named once: one more than a card shows, so
    /// that a card knows it shows more.
    pub field_media: NonZeroU32,
    /// The most tags of a note kept, and the most characters of a tag.
    pub tags: NonZeroU32,
    /// The most characters of a tag kept.
    pub tag_chars: NonZeroU32,
    /// The child's address space (`RLIMIT_AS`, on Linux only), for the whole
    /// collection. Default 1 GiB: the collection held once (256 MiB at most), SQLite's
    /// pages and statements, the notes read and kept (64 MiB each) and the server's own
    /// executable mapped, with room to spare: the largest honest deck of the tests, a
    /// collection of 256 MiB, is read in some 600 MiB.
    pub address_space_bytes: NonZeroU64,
    /// The child's CPU time (`RLIMIT_CPU`), in seconds, for the whole collection.
    /// Default 30 s: a deck of 5,000 cards and 64 MiB of notes is read in about a
    /// second.
    pub cpu_seconds: NonZeroU32,
}

/// The most media a card shows.
pub const CARD_MEDIA: usize = 32;

impl Default for Limits {
    fn default() -> Self {
        let count = |value: usize| {
            NonZeroU32::new(u32::try_from(value).expect("a limit of FSRS's is a u32"))
                .expect("a limit of FSRS's is not zero")
        };
        Self {
            collection_bytes: NonZeroU64::new(256 * MIB).expect("256 MiB is not zero"),
            cards: NonZeroU32::new(5_000).expect("5,000 is not zero"),
            note_bytes: NonZeroU32::new(256 * 1024).expect("256 KiB is not zero"),
            notes_bytes: NonZeroU64::new(64 * MIB).expect("64 MiB is not zero"),
            col_value_bytes: NonZeroU32::new(8 * 1024 * 1024).expect("8 MiB is not zero"),
            side_chars: count(FSRS_CARD_TEXT_MAX_CHARS),
            field_media: count(CARD_MEDIA + 1),
            tags: count(FSRS_MAX_TAGS),
            tag_chars: count(FSRS_TAG_MAX_CHARS),
            address_space_bytes: NonZeroU64::new(1024 * MIB).expect("1 GiB is not zero"),
            cpu_seconds: NonZeroU32::new(30).expect("30 is not zero"),
        }
    }
}
