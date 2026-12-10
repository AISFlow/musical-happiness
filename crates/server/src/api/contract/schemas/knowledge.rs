//! The schemas of references and of what a wiki knows of its notes: front matter, a
//! declarative question of the notes, a page made for a link by title, and a mention of
//! a note that no link names, and a vault of notes to import.

use super::Members;

/// The schemas of references and notes, as [`super::SCHEMAS`] lists the others.
pub(in crate::api::contract) const KNOWLEDGE: &[(&str, Members)] = &[
    (
        "LinkedBlock",
        Members::AllBut(&["number", "cardKey", "containerTitle", "viewType", "alias"]),
    ),
    ("ReferenceIds", Members::AsWritten),
    ("PageFrontmatter", Members::All),
    ("PageProperty", Members::All),
    ("PropertyKind", Members::AsWritten),
    ("PropertyScalar", Members::AsWritten),
    ("NoteQuery", Members::Only(&[])),
    ("PropertyFilter", Members::Only(&["key", "op"])),
    ("FilterOp", Members::AsWritten),
    ("NoteSortDir", Members::AsWritten),
    ("NotesFound", Members::All),
    ("NoteQueryRow", Members::All),
    ("StubPage", Members::Only(&["title"])),
    ("StubPageMade", Members::All),
    ("UnlinkedMention", Members::All),
    ("UnlinkedMentionLink", Members::Only(&["sourceId", "term"])),
    ("JsonCanvas", Members::Only(&[])),
    (
        "CanvasNode",
        Members::Only(&["id", "type", "x", "y", "width", "height"]),
    ),
    ("CanvasEdge", Members::Only(&["id", "fromNode", "toNode"])),
    ("CanvasImported", Members::All),
    ("VaultImport", Members::Only(&["uploadId"])),
];
