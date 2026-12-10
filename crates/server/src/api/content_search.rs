//! Searching what the cards and the pages of a workspace say, and its papers.

use axum::http::{HeaderName, HeaderValue};
use fvoci_model::search::SearchScope;
use fvoci_model::{SearchHit, SearchKind, WorkspaceRole};
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::contract::params::{
    ContentKind, ContentLimit, ContentScope, ContentText, MemberWorkspaceId,
};
use super::contract::tag;
use super::query::{QueryParams, int_param};
use super::workspace::{InContainer, InWorkspace};
use super::{ApiResult, json_response};
use super::{Delegated, Read};
use crate::app::App;
use crate::error::AppError;
use crate::search::{Asked, AskedError, Found, Sources};

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct ContentSearchQuery {
    q: String,
    kind: String,
    scope: String,
    limit: String,
}

/// Whom the papers of a search are looked at for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reach {
    /// The caller, where `searchLibraryPapers` would answer them: a session of one who
    /// works in the workspace, no guest and no token.
    Caller,
    /// Nobody: the cards, pages, entries, units and trips alone (the assistant's tool).
    Blocks,
}

/// How many hits a search answers with unless it asks for another number.
const DEFAULT_LIMIT: i64 = 20;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(handle_search_content))
}

/// Search what the cards, pages, entries and units of a workspace say, and its papers
///
/// The cards of the boards, the pages of the wikis and the units of the courses of the
/// workspace that the user has a role on, their own or a team's, the pages of its open
/// wikis and the units of its open courses for who works there (an open board they have
/// not joined is not searched), and, in the workspace of the user's own space, the
/// entries of its diaries, whose title and body, or one file they show, hold every word
/// of `q`. When `q` is `#` followed only by ASCII digits (such as `#12`, or `#00012`
/// normalized to `12`) and `kind` is omitted or `card`, it matches non-template cards
/// across every readable board of the workspace whose `number` equals that positive
/// integer; any other text (including non-digits mixed in) or other `kind` runs ordinary
/// word search. The title of an entry is its day (`2026-11-21`). Chapters, comments and
/// property values are not searched, and neither are templates; the names and the
/// extracted text of the files a card or a page shows are searched with it. The words
/// are read as the index read the text: Korean by its morphemes, whatever particles and
/// endings they carry, and a compound by its parts too ("환불 규정" finds "환불규정을",
/// "배포하다" finds "배포합니다"), other scripts by their words in either case. Where that
/// finds fewer than `limit`, a `q` of three characters or more is also looked for by its
/// letters: a part of a word in a title or a body, and a file's name by a part or a
/// typo. A file's text is found once the server analyzed it, within seconds of its
/// upload. Each hit is the card, the page, the entry or the unit as it is now: its
/// `kind`, its `title`, the container it is in (`containerId`, `containerKind`, and
/// `containerTitle`, by which a client tells their addresses and names apart), and
/// `snippet`, a piece of its body in stretches of plain text, those that matched marked;
/// the snippet is empty for a body that has nothing to show; where it is a file the
/// block shows that matched and not its own text, `file` names that file. The best match
/// first: the words in the title above those in the body, and both above a file's, then
/// the most recently changed. Nothing says how many match in all: fewer than `limit`
/// means that no more of what the user reads matches among the 400 that match first.
///
/// `scope` says where to look: everywhere (`all`), the boards' cards, the wikis' pages,
/// the papers, or the blocks by the files they show alone (`files`). The papers are
/// those `searchLibraryPapers` finds for the user, each once, at the page that matched
/// best: `kind` `paper`, no container, `page`, `paper` (how the library opens it) and a
/// snippet of that page. They are looked at for a session of one who works in the
/// workspace: for a guest or a personal API token, the papers find nothing. Where both
/// are looked at, the cards and pages and the papers are one list, ranked by their
/// places in their own lists (reciprocal rank fusion, k = 60): the first of each come
/// first, and the search is one of the user's allowance, under one time.
///
/// A `q` of more than 200 characters, a `kind` that is none, a `scope` that is none or
/// that holds no such `kind`, and a `limit` outside 1 to 50 are 400; a `q` that is empty
/// finds nothing. A user who searches more often
/// than the server lets one is told to wait (429, `Retry-After`). Where a search takes
/// more than three seconds, the database stops it and the answer is 503 with the reason
/// `search_unavailable`, whether the cards and pages or the papers were late: nothing
/// else of the server waits for it.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/search",
    operation_id = "searchWorkspaceContent",
    tag = tag::WORKSPACES,
    params(MemberWorkspaceId, ContentText, ContentKind, ContentScope, ContentLimit),
    responses((
        status = 200,
        description = "What was found.",
        body = Vec<SearchHit>,
        headers(("search-vectors" = String, description = "What became of the search's \
            vectors, where it asked for them: `on`, or why it went by its words alone \
            (`vectors_off`, `indexing`, `busy`, `breaker_open`, `timeout`, `rate_limited`, \
            `provider_failed`).")),
    )),
)]
async fn handle_search_content(
    Delegated(InContainer(ws), ..): Delegated<Read, InContainer>,
    QueryParams(query): QueryParams<ContentSearchQuery>,
) -> ApiResult {
    let found = search_content(&ws, &query, None, Reach::Caller).await?;
    let mut response = json_response(&found.hits);
    if let Some(used) = found.vectors {
        response.headers_mut().insert(
            HeaderName::from_static("search-vectors"),
            HeaderValue::from_static(used.as_str()),
        );
    }
    Ok(response)
}

/// What the assistant's tool `search_workspace` finds for `q`, of `kind` if one is given,
/// at most `limit`, in the container `within` alone if one is given: the cards, pages,
/// entries, units and trips alone, never a paper (`paper_search` is the papers' own).
///
/// # Errors
///
/// As `searchWorkspaceContent` answers.
pub(super) async fn search_blocks(
    ws: &InWorkspace,
    q: String,
    kind: String,
    limit: String,
    within: Option<&str>,
) -> Result<Vec<SearchHit>, AppError> {
    let query = ContentSearchQuery {
        q,
        kind,
        scope: String::new(),
        limit,
    };
    Ok(search_content(ws, &query, within, Reach::Blocks)
        .await?
        .hits)
}

/// What `query` finds in the workspace `ws` was entered for, as
/// `searchWorkspaceContent` finds it: in the container `within` alone if one is given,
/// and the papers for whom `reach` says, where the scope looks at them.
///
/// # Errors
///
/// As `searchWorkspaceContent` answers.
async fn search_content(
    ws: &InWorkspace,
    query: &ContentSearchQuery,
    within: Option<&str>,
    reach: Reach,
) -> Result<Found, AppError> {
    let kind = match query.kind.as_str() {
        "" => None,
        word => Some(
            word.parse::<SearchKind>()
                .map_err(|error| AppError::bad_request(error).with_parameter("kind"))?,
        ),
    };
    let scope = match query.scope.as_str() {
        "" => SearchScope::All,
        word => word
            .parse::<SearchScope>()
            .map_err(|error| AppError::bad_request(error).with_parameter("scope"))?,
    };
    let sources = Sources::new(scope, kind)
        .map_err(|error| AppError::bad_request(error).with_parameter("kind"))?;
    let papers = reach == Reach::Caller
        && within.is_none()
        && ws.caller.session().is_some()
        && ws.role != WorkspaceRole::Guest;
    let sources = if papers {
        sources
    } else {
        sources.without_papers()
    };
    let limit = int_param(&query.limit, "limit", DEFAULT_LIMIT)?;
    let limit = usize::try_from(limit).unwrap_or(0);
    let asked = Asked::new(&query.q, sources, limit).map_err(|error| {
        AppError::bad_request(error).with_parameter(match error {
            AskedError::TextTooLong => "q",
            AskedError::LimitOutOfRange => "limit",
        })
    })?;
    let asked = match within {
        Some(container_id) => asked.within(container_id),
        None => asked,
    };
    let found = ws
        .app
        .search_workspace(&ws.caller.user_id, &ws.workspace_id, &asked)
        .await?;
    tracing::debug!(found = found.hits.len(), "SearchContent");
    Ok(found)
}
