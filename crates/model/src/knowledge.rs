//! What a wiki knows of its notes besides their titles and bodies, as a vault of notes
//! keeps it: the front matter of a page ([`PageFrontmatter`]: other names, tags of
//! levels, properties of a kind each), the notes a body links to by title before any of
//! them is there (`[[Title]]`, [`wiki_link_titles`]), a declarative question over the
//! notes of a workspace ([`NoteQuery`]), and a mention of a note that no link names
//! ([`UnlinkedMention`]).

mod canvas;
mod frontmatter;
mod linking;
mod note_query;

use crate::refusal::{Refusal, RefusalReason};

pub use canvas::{
    CANVAS_CARD_SIZE, CANVAS_EDGES_MAX, CANVAS_GRID_COLUMNS, CANVAS_IMPORT_MAX_BYTES,
    CANVAS_NODES_MAX, CANVAS_PLACE_MAX, CanvasEdge, CanvasImported, CanvasNode, JsonCanvas,
    grid_place, whole_coordinate,
};
pub(crate) use frontmatter::is_frontmatter_field;
pub use frontmatter::{
    ALIAS_MAX_CHARS, ALIASES_MAX, PAGE_FRONTMATTER_FIELD, PROPERTIES_MAX, PROPERTY_KEY_MAX_CHARS,
    PROPERTY_TEXT_MAX_CHARS, PageFrontmatter, PageProperty, PropertyKind, PropertyScalar,
    TAG_MAX_CHARS, TAGS_MAX, check_alias, check_property, check_tag, frontmatter_of, is_address,
    name_key, tag_key,
};
pub use linking::{
    WIKI_LINK_TITLE_MAX_CHARS, WIKI_LINKS_MAX, find_body_mention, find_mention, link_mention,
    link_titled, wiki_link_titles,
};
pub use note_query::{
    FilterOp, NOTE_QUERY_FILTERS_MAX, NOTE_QUERY_LIMIT_MAX, NoteQuery, NoteQueryRow, NoteSort,
    NoteSortDir, NotesFound, PropertyFilter, StubPage, StubPageMade, UNLINKED_MENTIONS_MAX,
    UnlinkedMention, UnlinkedMentionLink,
};

/// Why front matter, a canvas or a question of the notes is refused, and where in it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{pointer}: {message}")]
pub struct NoteRefusal {
    /// The JSON pointer of what is refused, from the front matter or the question.
    pub pointer: String,
    /// Why, as a client words it: the `reason` of the entry of `errors`.
    pub reason: RefusalReason,
    /// What it should have been, in English, for logs and tests.
    pub message: &'static str,
}

impl NoteRefusal {
    /// What is at `pointer` refused for `reason`.
    pub fn new(pointer: impl Into<String>, reason: RefusalReason, message: &'static str) -> Self {
        Self {
            pointer: pointer.into(),
            reason,
            message,
        }
    }

    /// The refusal of a part of what is at `pointer`: under it, where this one's own
    /// pointer (a member of it, or none) says.
    #[must_use]
    pub fn under(self, pointer: &str) -> Self {
        let pointer = if self.pointer.is_empty() {
            pointer.to_owned()
        } else {
            format!("{pointer}/{}", self.pointer)
        };
        Self { pointer, ..self }
    }
}

impl From<NoteRefusal> for Refusal {
    fn from(refusal: NoteRefusal) -> Self {
        Self {
            pointer: refusal.pointer,
            reason: refusal.reason,
            detail: refusal.message.to_owned(),
        }
    }
}
