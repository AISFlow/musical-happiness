//! A collection as its parent holds it: what the child read of it, each part within
//! [`crate::Limits`].

use std::collections::HashMap;

/// A note type: cloze or standard, its fields by order, its templates by order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NoteType {
    /// Whether its cards are clozes, one card each `{{cN::…}}`.
    pub cloze: bool,
    /// Its fields' names, in order.
    pub fields: Vec<String>,
    /// Each template, as the fields its sides show.
    pub templates: Vec<Template>,
}

/// A template of a note type, read once (by the child, from its question and answer
/// formats): the fields each side of its cards shows, by their place among the note
/// type's fields, each once and in the order the template names them. A card's sides
/// are put together from them ([`crate::card_sides`]) at the cost of its fields, however
/// long the template was.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Template {
    /// The fields its question shows.
    pub front: Vec<usize>,
    /// The fields its answer shows that its question does not.
    pub back: Vec<usize>,
}

/// A side of a card, or a field of a note as a card keeps it: its text and the media
/// files it names, each once and in order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Side {
    /// Plain text: a line break where a block ended, a marker where a picture or a
    /// sound was.
    pub text: String,
    /// The media it names.
    pub media: Vec<String>,
}

/// A note: its type, its tags and its fields as text, or why they were not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    /// Its note type.
    pub model: i64,
    /// Its tags, each once, without control characters, cut as a card keeps them.
    pub tags: Vec<String>,
    /// Its fields as a card keeps them (as [`crate::card_sides`] reads them), or why it was left out.
    pub fields: Result<Vec<Side>, String>,
}

/// A card as Anki schedules it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Card {
    /// Its identifier.
    pub id: i64,
    /// Its note.
    pub note: i64,
    /// Its deck.
    pub deck: i64,
    /// Its template, or its cloze's number less one.
    pub ord: i64,
    /// `type`: 0 new, 1 learning, 2 review, 3 relearning.
    pub kind: i64,
    /// `queue`: -1 suspended, -2 and -3 buried.
    pub queue: i64,
    /// When it is due: days from the collection's creation, or a time in seconds.
    pub due: i64,
    /// Its interval, in days.
    pub ivl: i64,
    /// Its ease, in ‰.
    pub factor: i64,
    /// How many times it was reviewed.
    pub reps: i64,
    /// How many times it lapsed.
    pub lapses: i64,
}

/// A row left out: what it is and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unread {
    /// The row: `card 7`, `note row 3`.
    pub item: String,
    /// Why it was left out.
    pub reason: String,
}

/// A collection, read.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Collection {
    /// When the collection was created, in seconds: a review card's `due` counts days
    /// from it.
    pub created_secs: i64,
    /// Its note types, by identifier.
    pub note_types: HashMap<i64, NoteType>,
    /// Its decks' names, by identifier.
    pub decks: HashMap<i64, String>,
    /// Its notes, by identifier.
    pub notes: HashMap<i64, Note>,
    /// The cards, by identifier.
    pub cards: Vec<Card>,
    /// The last review of each card, in milliseconds, from `revlog`.
    pub last_reviews: HashMap<i64, i64>,
    /// The notes and cards that could not be read, beyond a note's own cards.
    pub unread: Vec<Unread>,
}
