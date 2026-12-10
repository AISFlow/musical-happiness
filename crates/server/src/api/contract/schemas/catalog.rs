//! Taste and place catalog schemas for the OpenAPI contract document.

use super::Members;

/// The catalogs of a workspace, their entries, and the recap of a year.
pub(in crate::api::contract) const CATALOG: &[(&str, Members)] = &[
    ("CatalogCategory", Members::AsWritten),
    ("CoverImageType", Members::AsWritten),
    ("Catalog", Members::All),
    ("CatalogCover", Members::All),
    ("CatalogEntry", Members::All),
    ("CatalogEntryPage", Members::All),
    ("CatalogTally", Members::All),
    ("CatalogRecap", Members::All),
    ("CreateCatalog", Members::Only(&["title", "category"])),
    ("PatchCatalog", Members::Only(&[])),
    ("CreateCatalogEntry", Members::Only(&["title"])),
    ("PatchCatalogEntry", Members::Only(&[])),
    ("ParseCatalogLocation", Members::Only(&["text"])),
    ("CatalogPlacesImported", Members::All),
    ("ImportCatalogPlacesForm", Members::Only(&["file"])),
];
