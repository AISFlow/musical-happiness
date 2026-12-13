//! HTTP API and MCP wire request/response types for Wave 25B (library items, visibility,
//! page-level search, DOI/arXiv ingest, `.bib`/`.ris` import, card/wiki citations, and
//! Lab Citation Backlinks).

use serde::{Deserialize, Serialize};

use super::passages::PieceKind;
use super::{CitationTargetKind, IngestStatus, PaperVisibilityKind, SkipReason};
use crate::dav::library_item::LibraryAuthor;

/// Summary of a library item returned by listing and detail endpoints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LibraryItemView {
    /// Owning member user UUID.
    pub owner_id: String,
    /// Zotero library identifier (`users/<id>` or `groups/<id>`).
    pub library_id: String,
    /// 8-character uppercase Zotero item key.
    pub item_key: String,
    /// Visibility (`owner` or `workspace`).
    pub visibility: PaperVisibilityKind,
    /// Workspace UUID when shared (`visibility == workspace`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    /// Publication title (or filename fallback).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Bibliographic authors.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authors: Option<Vec<LibraryAuthor>>,
    /// Publication year.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<i32>,
    /// Digital Object Identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doi: Option<String>,
    /// Journal, conference, or publisher venue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub venue: Option<String>,
    /// Better BibTeX / BibTeX citekey.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub citekey: Option<String>,
    /// Linked WebDAV resource node UUID if a file backs this item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dav_node_id: Option<String>,
    /// Backing file name if available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    /// Extraction / indexing state of the backing file.
    pub ingest_status: IngestStatus,
    /// Reason extraction was skipped (`encrypted`, `scanned_no_text`, `over_size`, ...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip_reason: Option<SkipReason>,
    /// Number of indexed pages in `library_pages`.
    pub page_count: u32,
    /// What those pieces are, told by the file's bytes: pages, or passages of an office
    /// document. Absent until the file is read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub piece_kind: Option<PieceKind>,
    /// Whether the caller owns this item and may change its visibility.
    pub is_owner: bool,
    /// Whether the caller may open/download the backing file.
    pub can_open_file: bool,
    /// Count of caller-readable board cards and wiki pages citing this item.
    pub backlink_count: u32,
    /// Creation timestamp (ms since Unix epoch).
    pub created_at: i64,
    /// Last-modified timestamp (ms since Unix epoch).
    pub updated_at: i64,
}

/// Paged list of library items visible to the caller.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LibraryItemListResponse {
    /// Visible library items ordered newest first.
    pub items: Vec<LibraryItemView>,
    /// Total matching visible items.
    pub total: i64,
}

/// Detailed view of a paper including its permission-filtered Lab Citation Backlinks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LibraryItemDetailView {
    /// The library item summary and metadata.
    pub item: LibraryItemView,
    /// Every board card and wiki page in the organization referencing this paper that the
    /// caller is permitted to read.
    pub backlinks: Vec<PaperBacklinkView>,
}

/// Identifies one owned library item in a batch visibility update.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VisibilityItemRef {
    /// Zotero library identifier (`users/<id>` or `groups/<id>`), defaults to `users/1`.
    #[serde(default)]
    pub library_id: Option<String>,
    /// 8-character uppercase Zotero item key.
    pub item_key: String,
}

/// Request to share or unshare one or more of the caller's own library items.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BatchVisibilityRequest {
    /// Owned library item references to update (1..=500).
    #[schema(min_items = 1, max_items = 500)]
    pub items: Vec<VisibilityItemRef>,
    /// Target visibility (`owner` for private, `workspace` to share).
    pub visibility: PaperVisibilityKind,
}

/// Result of a batch visibility update.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BatchVisibilityResponse {
    /// Number of caller-owned library items updated.
    pub updated: usize,
    /// The items shared under a new citation key: their key was another shared item's in
    /// the workspace, which `[@key]` there goes on naming.
    pub rekeyed: Vec<RekeyedItem>,
}

/// An item shared under a new citation key, and the key it had.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RekeyedItem {
    /// Zotero library identifier (`users/<id>` or `groups/<id>`).
    pub library_id: String,
    /// 8-character Zotero item key.
    pub item_key: String,
    /// The key it had.
    pub from: String,
    /// The key it has now.
    pub to: String,
}

/// An item no key could be settled for: every candidate of the key it wanted (that key,
/// then `-b` to `-zz`) is taken among the keys its owner may not share. It keeps the key
/// it had, if it had one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UnsettledItem {
    /// Zotero library identifier (`users/<id>` or `groups/<id>`).
    pub library_id: String,
    /// 8-character Zotero item key.
    pub item_key: String,
    /// The key it wanted: the one it brought, or one made of its metadata.
    pub wanted: String,
    /// The key it keeps; absent for an item that has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept: Option<String>,
}

/// Character offset range inside a snippet string (`0..snippet.chars().count()`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SnippetHighlight {
    /// Inclusive start character offset into `snippet`.
    pub start: usize,
    /// Exclusive end character offset into `snippet`.
    pub end: usize,
}

/// One ranked search hit from `library_pages` or `library_item_search`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PaperSearchHit {
    /// Owning user UUID when backed by a `library_items` row (or personal DAV owner).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_id: Option<String>,
    /// Zotero library identifier if backed by a `library_items` row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library_id: Option<String>,
    /// 8-character Zotero item key if backed by a `library_items` row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_key: Option<String>,
    /// Linked WebDAV node UUID if backed by a file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dav_node_id: Option<String>,
    /// Visibility (`owner` or `workspace`).
    pub visibility: PaperVisibilityKind,
    /// Publication title (or filename fallback).
    pub title: String,
    /// Bibliographic authors if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authors: Option<Vec<LibraryAuthor>>,
    /// Publication year if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<i32>,
    /// DOI if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doi: Option<String>,
    /// Venue if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub venue: Option<String>,
    /// Citekey if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub citekey: Option<String>,
    /// 1-based page number of the matched page (`None` for metadata-only hits).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_number: Option<u32>,
    /// What the matched piece is: a page, or a passage of an office document.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub piece_kind: Option<PieceKind>,
    /// Excerpt cut from the original NFC text (never split morphemes).
    pub snippet: String,
    /// Character highlight spans inside `snippet`.
    pub highlights: Vec<SnippetHighlight>,
    /// Fused ranking score (`ts_rank` primary + `pg_trgm` fallback/tie-breaker).
    pub score: f64,
    /// Whether the caller may open/download the file.
    pub can_open_file: bool,
}

/// Paper search response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PaperSearchResponse {
    /// Ranked paper hits.
    pub hits: Vec<PaperSearchHit>,
    /// Whether the answer may leave out what matched best: the query was cut (past the
    /// analyzer's 1,024 characters, or past the 256 a substring is looked for by), or
    /// more matched than are ranked (400 pages or items by their words, four times the
    /// limit by their letters, taken in no order of relevance).
    pub query_cut: bool,
    /// What became of the search's vectors: `on` where the pages nearest what was typed
    /// ranked with those its words found, else why it went by its words alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vectors: Option<crate::search::embedding::VectorsUsed>,
}

/// One page of NFC text returned by `paper_read_pages`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PaperPageView {
    /// 1-based page number.
    pub page_number: u32,
    /// Original NFC page text (bounded by the 32 KiB per-call ceiling).
    pub text: String,
}

/// Bounded page-level read answer (`<= 10` pages, `<= 32 KiB`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PaperPagesResponse {
    /// Linked WebDAV node UUID.
    pub dav_node_id: String,
    /// Library item metadata when backed by a `library_items` row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<LibraryItemView>,
    /// Permission-filtered Lab Citation Backlinks on item reads.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub backlinks: Vec<PaperBacklinkView>,
    /// Pages in ascending page-number order.
    pub pages: Vec<PaperPageView>,
    /// Total indexed pages for this document.
    pub total_pages: u32,
    /// True when output stopped early at the 32 KiB per-call byte ceiling.
    pub truncated: bool,
}

/// Request to ingest one paper by DOI or arXiv identifier/URL.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IngestIdentifierRequest {
    /// Bare DOI, `doi:` URI, `doi.org` URL, bare arXiv ID, `arXiv:` URI, or `arxiv.org` URL.
    pub identifier: String,
    /// Initial visibility (`owner` private by default, or `workspace`).
    #[serde(default)]
    pub visibility: PaperVisibilityKind,
}

/// Result of 1-click DOI / arXiv ingestion.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct IngestIdentifierResponse {
    /// Created or updated library item.
    pub item: LibraryItemView,
    /// True if an Open-Access PDF was downloaded into WebDAV and queued for extraction.
    pub pdf_queued: bool,
}

/// Result of batch `.bib` / `.ris` metadata import.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImportBibliographyResponse {
    /// Number of new library items inserted.
    pub imported: u32,
    /// Number of existing items updated/deduplicated by DOI or citekey.
    pub updated: u32,
    /// Number of malformed or skipped entries.
    pub skipped: u32,
    /// Resulting items (up to 50 returned for UI refresh).
    pub items: Vec<LibraryItemView>,
}

/// Request to attach a citation from a board card or wiki page to a library item or DAV file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateCitationRequest {
    /// Owner UUID of the cited library item (defaults to caller when omitted/null).
    #[serde(default)]
    pub owner_id: Option<String>,
    /// Zotero library identifier of the cited item (e.g. `users/12345`).
    #[serde(default)]
    pub library_id: Option<String>,
    /// 8-character Zotero item key of the cited library item.
    #[serde(default)]
    pub item_key: Option<String>,
    /// Direct WebDAV resource UUID when citing a plain DAV file.
    #[serde(default)]
    pub dav_node_id: Option<String>,
    /// Optional 1-based page number (`1..=100000`).
    #[serde(default)]
    #[schema(minimum = 1, maximum = 100_000)]
    pub page: Option<u32>,
    /// Optional bounded excerpt quote (`<= 2,000` characters).
    #[serde(default)]
    #[schema(max_length = 2000)]
    pub quote: Option<String>,
}

/// One citation displayed on a board card or wiki page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PaperCitationView {
    /// Citation UUID.
    pub id: String,
    /// Board card UUID when `target_kind == card` (`None` for wiki pages).
    pub card_id: Option<String>,
    /// Citing container UUID (board or wiki).
    pub container_id: String,
    /// Citing block UUID (card or wiki page).
    pub block_id: String,
    /// `card` or `wiki_page`.
    pub target_kind: CitationTargetKind,
    /// Library item owner UUID (present only when `can_open_file` is `true`).
    pub owner_id: Option<String>,
    /// Library ID (present only when `can_open_file` is `true`).
    pub library_id: Option<String>,
    /// Item key (present only when `can_open_file` is `true`).
    pub item_key: Option<String>,
    /// Linked DAV node UUID (present only when `can_open_file` is `true`).
    pub dav_node_id: Option<String>,
    /// Citation title, for every reader of the card or wiki page; a file cited alone
    /// has none for a reader who may not open the file (its title is its name).
    pub title: Option<String>,
    /// Citation authors visible to every reader of the card/wiki page.
    pub authors: Option<Vec<LibraryAuthor>>,
    /// Publication year visible to every reader of the card/wiki page.
    pub year: Option<i32>,
    /// DOI visible to every reader of the card/wiki page.
    pub doi: Option<String>,
    /// Venue visible to every reader of the card/wiki page.
    pub venue: Option<String>,
    /// Citekey visible to every reader of the card/wiki page.
    pub citekey: Option<String>,
    /// Cited 1-based page number if set.
    pub page: Option<u32>,
    /// Bounded citation quote if set.
    pub quote: Option<String>,
    /// Whether the current caller is permitted to open the backing library item / file.
    pub can_open_file: bool,
    /// Creation timestamp (ms since Unix epoch).
    pub created_at: i64,
}

/// One permission-checked Lab Citation Backlink pointing from a board card or wiki page
/// to a paper.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PaperBacklinkView {
    /// Citation UUID.
    pub citation_id: String,
    /// Workspace UUID owning the citing board or wiki.
    pub workspace_id: String,
    /// Board or wiki container UUID.
    pub container_id: String,
    /// Title of the citing board or wiki.
    pub container_title: String,
    /// Card or wiki page block UUID.
    pub block_id: String,
    /// Title of the citing card or wiki page.
    pub block_title: String,
    /// `card` or `wiki_page`.
    pub target_kind: CitationTargetKind,
    /// Optional cited page number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_number: Option<u32>,
    /// Optional bounded quote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
    /// Creation timestamp (ms since Unix epoch); for an inline one, when the citing block
    /// last changed.
    pub created_at: i64,
    /// Whether the block cites the paper in its text (`[@citekey]`) rather than by a
    /// citation attached to it: it goes when the text does, and is removed by editing it.
    #[serde(default)]
    pub inline: bool,
}

/// Response listing all caller-readable Lab Citation Backlinks for a paper.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PaperBacklinksResponse {
    /// Backlinks filtered by `org_wall` RLS and caller container read permissions.
    pub backlinks: Vec<PaperBacklinkView>,
}
