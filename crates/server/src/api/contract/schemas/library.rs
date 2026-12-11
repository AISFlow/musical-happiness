//! OpenAPI schema member-presence table for Wave 25B Paper RAG and citation wire types, and
//! the inline `[@citekey]` citations of Wave 28A.

use super::Members;

pub(super) const LIBRARY: &[(&str, Members)] = &[
    ("LibraryAuthor", Members::Only(&[])),
    ("PaperPlace", Members::Only(&[])),
    ("PaperVisibilityKind", Members::AsWritten),
    ("IngestStatus", Members::AsWritten),
    ("SkipReason", Members::AsWritten),
    ("PieceKind", Members::AsWritten),
    ("CitationTargetKind", Members::AsWritten),
    (
        "LibraryItemView",
        Members::AllBut(&[
            "workspaceId",
            "title",
            "authors",
            "year",
            "doi",
            "venue",
            "citekey",
            "davNodeId",
            "fileName",
            "skipReason",
            "pieceKind",
        ]),
    ),
    ("LibraryItemListResponse", Members::All),
    ("LibraryItemDetailView", Members::All),
    ("VisibilityItemRef", Members::Only(&["itemKey"])),
    (
        "BatchVisibilityRequest",
        Members::Only(&["items", "visibility"]),
    ),
    ("BatchVisibilityResponse", Members::All),
    ("RekeyedItem", Members::All),
    // `kept` is left out for an item that had no key.
    ("UnsettledItem", Members::AllBut(&["kept"])),
    ("SnippetHighlight", Members::All),
    (
        "PaperSearchHit",
        Members::AllBut(&[
            "ownerId",
            "libraryId",
            "itemKey",
            "davNodeId",
            "authors",
            "year",
            "doi",
            "venue",
            "citekey",
            "pageNumber",
            "pieceKind",
        ]),
    ),
    ("PaperSearchResponse", Members::AllBut(&["vectors"])),
    ("VectorsUsed", Members::AsWritten),
    ("SimilarPapers", Members::All),
    ("PaperPageView", Members::All),
    (
        "PaperPagesResponse",
        Members::AllBut(&["item", "backlinks"]),
    ),
    ("IngestIdentifierRequest", Members::Only(&["identifier"])),
    ("IngestIdentifierResponse", Members::All),
    ("ImportBibliographyResponse", Members::All),
    ("CreateCitationRequest", Members::Only(&[])),
    ("PaperCitationView", Members::All),
    ("CitekeyResolution", Members::AllBut(&["shadowedOwn"])),
    ("CitekeyResolutionResponse", Members::All),
    (
        "PaperBacklinkView",
        Members::AllBut(&["pageNumber", "quote"]),
    ),
    ("PaperBacklinksResponse", Members::All),
];
