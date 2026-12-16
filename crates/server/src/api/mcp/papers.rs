//! MCP tools for Wave 25B Paper RAG: `paper_search` (`read`), `paper_read_pages` (`read`,
//! bounded to `<= 10` pages and `<= 32 KiB`, returning permission-filtered Lab Citation
//! Backlinks on item reads), `paper_ingest_identifier` (`write`, gated by
//! `can_ingest_doi_arxiv`), and of Wave 28A `paper_resolve_citations` and
//! `paper_export_bibliography` (`read`): what `[@key]` names for the caller, and items as
//! BibTeX or RIS; and of Wave 26B `paper_similar` (`read`): the papers likest one.

use fvoci_model::paper::inline_citation::CitekeyResolutionResponse;
use fvoci_model::paper::{
    BibliographyFormat, IngestIdentifierRequest, PAPER_SEARCH_DEFAULT_LIMIT,
    PAPER_SEARCH_MAX_LIMIT, PAPER_SEARCH_MAX_QUERY_CHARS, PageRange, PaperScope,
    PaperVisibilityKind,
};
use fvoci_model::{ApiTokenScope, ContainerKinds, is_id};
use serde::Deserialize;
use utoipa::ToSchema;

use super::reads::to_json;
use super::tools::{McpPayload, ToolError, enter};
use crate::app::bibliography::write_bibliography;
use crate::app::{App, Caller, LibraryItemLocator, PaperReader};

/// Arguments for `paper_search`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct PaperSearchArguments {
    /// The workspace, as `list_workspaces` names it.
    pub(super) workspace_id: String,
    /// Query text in Korean, English, or mixed scripts (1..=400 characters).
    pub(super) query: String,
    /// Optional visibility scope: `all` (default), `mine`, or `shared`.
    #[serde(default)]
    pub(super) scope: Option<String>,
    /// Maximum hits to return (`1..=50`, default `20`).
    #[serde(default)]
    pub(super) limit: Option<u32>,
}

/// Arguments for `paper_read_pages`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct PaperReadPagesArguments {
    /// The workspace, as `list_workspaces` names it.
    pub(super) workspace_id: String,
    /// 8-character uppercase Zotero item key (provide either `itemKey` or `davNodeId`).
    #[serde(default)]
    pub(super) item_key: Option<String>,
    /// Optional owning member user UUID when disambiguating shared library items.
    #[serde(default)]
    pub(super) owner_id: Option<String>,
    /// Optional Zotero library identifier (`users/<id>` or `groups/<id>`), default `users/1`.
    #[serde(default)]
    pub(super) library_id: Option<String>,
    /// WebDAV file UUID (provide either `itemKey` or `davNodeId`).
    #[serde(default)]
    pub(super) dav_node_id: Option<String>,
    /// Inclusive 1-based starting page number (`1..=100000`).
    pub(super) from_page: u32,
    /// Inclusive 1-based ending page number (at most 10 pages per call, total capped at 32 KiB).
    pub(super) to_page: u32,
}

/// Arguments for `paper_similar`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct PaperSimilarArguments {
    /// The workspace, as `list_workspaces` names it.
    pub(super) workspace_id: String,
    /// 8-character uppercase Zotero item key (provide either `itemKey` or `davNodeId`).
    #[serde(default)]
    pub(super) item_key: Option<String>,
    /// Optional owning member user UUID when disambiguating shared library items.
    #[serde(default)]
    pub(super) owner_id: Option<String>,
    /// Optional Zotero library identifier (`users/<id>` or `groups/<id>`), default `users/1`.
    #[serde(default)]
    pub(super) library_id: Option<String>,
    /// WebDAV file UUID (provide either `itemKey` or `davNodeId`).
    #[serde(default)]
    pub(super) dav_node_id: Option<String>,
}

/// Arguments for `paper_ingest_identifier`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct PaperIngestIdentifierArguments {
    /// The workspace, as `list_workspaces` names it.
    pub(super) workspace_id: String,
    /// Bare DOI, `doi:` URI, `doi.org` URL, bare arXiv ID, `arXiv:` URI, or `arxiv.org` URL.
    pub(super) identifier: String,
    /// Initial visibility: `owner` (private by default) or `workspace`.
    #[serde(default)]
    pub(super) visibility: Option<String>,
}

pub(super) async fn paper_search(
    app: &App,
    caller: &Caller,
    args: PaperSearchArguments,
) -> Result<McpPayload, ToolError> {
    let ws = enter(
        app,
        caller,
        &args.workspace_id,
        ApiTokenScope::Read,
        ContainerKinds::LINKED,
    )
    .await?
    .require_no_guest()?;
    if args.query.trim().is_empty() || args.query.chars().count() > PAPER_SEARCH_MAX_QUERY_CHARS {
        return Err(ToolError::arguments(
            "query must be between 1 and 400 characters",
        ));
    }
    let scope = args
        .scope
        .as_deref()
        .unwrap_or("all")
        .parse::<PaperScope>()
        .map_err(|e| ToolError::arguments(&e.to_string()))?;
    let limit = match args.limit {
        Some(n) => usize::try_from(n)
            .ok()
            .filter(|v| (1..=PAPER_SEARCH_MAX_LIMIT).contains(v))
            .ok_or_else(|| ToolError::arguments("limit must be between 1 and 50"))?,
        None => PAPER_SEARCH_DEFAULT_LIMIT,
    };
    let reader = PaperReader {
        user_id: &ws.caller.user_id,
        workspace_id: &ws.workspace_id,
        role: ws.role,
        org_kind: ws.kind,
    };
    let res = ws
        .app
        .search_library_papers(reader, &args.query, scope, limit)
        .await?;
    Ok(to_json(&res)?)
}

pub(super) async fn paper_read_pages(
    app: &App,
    caller: &Caller,
    args: PaperReadPagesArguments,
) -> Result<McpPayload, ToolError> {
    let ws = enter(
        app,
        caller,
        &args.workspace_id,
        ApiTokenScope::Read,
        ContainerKinds::LINKED,
    )
    .await?
    .require_no_guest()?;
    let range = PageRange::new(args.from_page, args.to_page)
        .map_err(|e| ToolError::arguments(&e.to_string()))?;
    if args.item_key.is_none() && args.dav_node_id.is_none() {
        return Err(ToolError::arguments(
            "either itemKey or davNodeId must be provided",
        ));
    }
    if let Some(ref oid) = args.owner_id
        && !is_id(oid)
    {
        return Err(ToolError::arguments("ownerId must be a UUID"));
    }
    if let Some(ref nid) = args.dav_node_id
        && !is_id(nid)
    {
        return Err(ToolError::arguments("davNodeId must be a UUID"));
    }
    let reader = PaperReader {
        user_id: &ws.caller.user_id,
        workspace_id: &ws.workspace_id,
        role: ws.role,
        org_kind: ws.kind,
    };
    let locator = LibraryItemLocator {
        item_key: args.item_key.as_deref(),
        owner_id: args.owner_id.as_deref(),
        library_id: args.library_id.as_deref(),
        dav_node_id: args.dav_node_id.as_deref(),
    };
    let res = ws.app.read_library_pages(reader, locator, range).await?;
    Ok(to_json(&res)?)
}

pub(super) async fn paper_similar(
    app: &App,
    caller: &Caller,
    args: PaperSimilarArguments,
) -> Result<McpPayload, ToolError> {
    let ws = enter(
        app,
        caller,
        &args.workspace_id,
        ApiTokenScope::Read,
        ContainerKinds::LINKED,
    )
    .await?
    .require_no_guest()?;
    let item_key = args
        .item_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let library_id = args
        .library_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let owner_id = args
        .owner_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let dav_node_id = args
        .dav_node_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if item_key.is_none() && dav_node_id.is_none() {
        return Err(ToolError::arguments(
            "either itemKey or davNodeId must be provided",
        ));
    }
    for (id, name) in [(owner_id, "ownerId"), (dav_node_id, "davNodeId")] {
        if id.is_some_and(|id| !is_id(id)) {
            return Err(ToolError::arguments(&format!("{name} must be a UUID")));
        }
    }
    let reader = PaperReader {
        user_id: &ws.caller.user_id,
        workspace_id: &ws.workspace_id,
        role: ws.role,
        org_kind: ws.kind,
    };
    let locator = LibraryItemLocator {
        item_key,
        owner_id,
        library_id,
        dav_node_id,
    };
    let res = Box::pin(ws.app.similar_papers(reader, locator)).await?;
    Ok(to_json(&res)?)
}

pub(super) async fn paper_ingest_identifier(
    app: &App,
    caller: &Caller,
    args: PaperIngestIdentifierArguments,
) -> Result<McpPayload, ToolError> {
    let ws = enter(
        app,
        caller,
        &args.workspace_id,
        ApiTokenScope::Write,
        ContainerKinds::LINKED,
    )
    .await?
    .require_people()?;
    let visibility = match args.visibility.as_deref() {
        None | Some("owner") => PaperVisibilityKind::Owner,
        Some("workspace") => PaperVisibilityKind::Workspace,
        Some(_) => {
            return Err(ToolError::arguments(
                "visibility must be \"owner\" or \"workspace\"",
            ));
        }
    };
    let reader = PaperReader {
        user_id: &ws.caller.user_id,
        workspace_id: &ws.workspace_id,
        role: ws.role,
        org_kind: ws.kind,
    };
    let res = ws
        .app
        .ingest_paper_identifier(
            reader,
            IngestIdentifierRequest {
                identifier: args.identifier,
                visibility,
            },
        )
        .await?;
    Ok(to_json(&res)?)
}

/// Arguments for `paper_resolve_citations`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct PaperResolveCitationsArguments {
    /// The workspace, as `list_workspaces` names it.
    pub(super) workspace_id: String,
    /// Citation keys as `[@key]` writes them (1..=50), without the `@`.
    pub(super) keys: Vec<String>,
}

/// Arguments for `paper_export_bibliography`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct PaperExportBibliographyArguments {
    /// The workspace, as `list_workspaces` names it.
    pub(super) workspace_id: String,
    /// `bibtex` or `ris`.
    pub(super) format: String,
    /// The items these citation keys name (1..=50); when absent, every item of `scope`.
    #[serde(default)]
    pub(super) keys: Option<Vec<String>>,
    /// The items exported when no keys are given: `all` (default), `mine` or `shared`.
    #[serde(default)]
    pub(super) scope: Option<String>,
}

pub(super) async fn paper_resolve_citations(
    app: &App,
    caller: &Caller,
    args: PaperResolveCitationsArguments,
) -> Result<McpPayload, ToolError> {
    let ws = enter(
        app,
        caller,
        &args.workspace_id,
        ApiTokenScope::Read,
        ContainerKinds::LINKED,
    )
    .await?
    .require_no_guest()?;
    if args.keys.is_empty() {
        return Err(ToolError::arguments("keys must name at least one key"));
    }
    let reader = PaperReader {
        user_id: &ws.caller.user_id,
        workspace_id: &ws.workspace_id,
        role: ws.role,
        org_kind: ws.kind,
    };
    let citations = ws.app.resolve_citekeys(reader, &args.keys).await?;
    Ok(to_json(&CitekeyResolutionResponse { citations })?)
}

pub(super) async fn paper_export_bibliography(
    app: &App,
    caller: &Caller,
    args: PaperExportBibliographyArguments,
) -> Result<McpPayload, ToolError> {
    let ws = enter(
        app,
        caller,
        &args.workspace_id,
        ApiTokenScope::Read,
        ContainerKinds::LINKED,
    )
    .await?
    .require_no_guest()?;
    let format = match args.format.as_str() {
        "bibtex" | "bib" => BibliographyFormat::BibTex,
        "ris" => BibliographyFormat::Ris,
        _ => return Err(ToolError::arguments("format must be \"bibtex\" or \"ris\"")),
    };
    let reader = PaperReader {
        user_id: &ws.caller.user_id,
        workspace_id: &ws.workspace_id,
        role: ws.role,
        org_kind: ws.kind,
    };
    let _slot = ws.app.start_export(&ws.caller.user_id)?;
    let mut shadowed = Vec::new();
    let rows = match args.keys {
        Some(keys) if keys.is_empty() => {
            return Err(ToolError::arguments("keys must name at least one key"));
        }
        Some(keys) => {
            // One read of what the keys name: the notice is of the entries written.
            let rows = ws.app.cited_items_by_keys(reader, &keys).await?;
            shadowed = ws.app.shadowed_of(reader, &rows).await?;
            rows
        }
        None => {
            let scope = args
                .scope
                .as_deref()
                .unwrap_or("all")
                .parse::<PaperScope>()
                .map_err(|e| ToolError::arguments(&e.to_string()))?;
            ws.app.scoped_items(reader, scope).await?
        }
    };
    let written = write_bibliography(&rows, format);
    let (text, count, truncated) = within_answer(written.text, format);
    Ok(McpPayload(serde_json::json!({
        "format": written.extension,
        "count": count,
        "total": rows.len(),
        "truncated": truncated,
        "text": text,
        "shadowed": shadowed
            .iter()
            .map(|(key, yours)| serde_json::json!({"key": key, "yours": yours}))
            .collect::<Vec<_>>(),
    })))
}

#[cfg(test)]
mod tests;

/// The most text of one bibliography the tool answers with (64 KiB), as the other read
/// tools hold theirs: a longer one is cut after its last whole entry, and says so.
const MAX_EXPORT_TEXT_BYTES: usize = 64 * 1024;

/// `text`, a bibliography of `format`, cut after its last whole entry within
/// [`MAX_EXPORT_TEXT_BYTES`]; and how many entries it keeps, and whether it was cut.
fn within_answer(mut text: String, format: BibliographyFormat) -> (String, usize, bool) {
    // EndNote's formats are never written: their text is BibTeX's ([`write_bibliography`]).
    let end = match format {
        BibliographyFormat::BibTex | BibliographyFormat::Enw | BibliographyFormat::EndNoteXml => {
            "\n}\n\n"
        }
        BibliographyFormat::Ris => "ER  - \r\n\r\n",
    };
    let cut = text.len() > MAX_EXPORT_TEXT_BYTES;
    if cut {
        let room = text.floor_char_boundary(MAX_EXPORT_TEXT_BYTES);
        let kept = text[..room].rfind(end).map_or(0, |at| at + end.len());
        text.truncate(kept);
    }
    let count = text.matches(end).count();
    (text, count, cut)
}
