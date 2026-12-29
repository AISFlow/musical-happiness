//! The kinds of problem the API answers with, and the pages that describe them.
//!
//! The `type` of a problem is `/problems/<name>` under the path the server is served
//! at, and that address answers with a page of text about the kind. The list is made
//! from [`ErrorKind::ALL`] and [`Reason::ALL`], which is all there is: an error has the
//! type of its reason, or else of its kind.

use std::fmt::Write as _;

use axum::Router;
use axum::extract::{OriginalUri, Path};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS};
use axum::http::{HeaderValue, Uri};
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::routing::get;

use crate::error::{AppError, ErrorKind, PROBLEMS_PATH, Reason, type_reference};
use crate::error_response::problems_only;

mod ai;
mod archive;
mod boards;
mod diary;
mod editing;
mod geo;
mod kinds;
mod organizations;
mod passkeys;
mod plans;
mod seals;
mod sign_in;
mod sites;
mod uploads;
mod webhooks;

/// What a kind of problem is the kind of: every error either has a reason, and is the
/// problem of that reason whatever its status, or has none and is the problem of its
/// status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Basis {
    /// The errors of this status that have no reason.
    Status(u16),
    /// The errors with this `reason`; the description says which statuses they come
    /// with.
    Reason(&'static str),
}

/// One kind of problem.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProblemType {
    /// The last part of the `type`: `not-found`, `last-admin`.
    pub name: String,
    /// The `title` of every problem of the kind.
    pub title: &'static str,
    /// What the kind is the kind of.
    pub basis: Basis,
    /// What the kind means and what a client can do about it, in English.
    pub description: &'static str,
}

impl ProblemType {
    /// The `type` of the problems of this kind, on a server at the root of its host.
    pub fn type_reference(&self) -> String {
        type_reference(&self.name)
    }

    /// The page about the kind, on a server that is served under `base_path`.
    fn page(&self, base_path: &str) -> String {
        let mut page = format!(
            "{}\n\ntype: {base_path}{}\n",
            self.title,
            self.type_reference()
        );
        // Writing to a string cannot fail.
        let _ = match self.basis {
            Basis::Status(status) => writeln!(page, "status: {status}"),
            Basis::Reason(reason) => writeln!(page, "reason: {reason}"),
        };
        let _ = writeln!(page, "\n{}", self.description);
        page
    }
}

impl From<ErrorKind> for ProblemType {
    fn from(kind: ErrorKind) -> Self {
        Self {
            name: kind.name().to_owned(),
            title: kind.title(),
            basis: Basis::Status(kind.status()),
            description: kinds::describe_kind(kind),
        }
    }
}

impl From<Reason> for ProblemType {
    fn from(reason: Reason) -> Self {
        Self {
            name: reason.name(),
            title: reason.title(),
            basis: Basis::Reason(reason.as_str()),
            description: describe_reason(reason),
        }
    }
}

/// Every kind of problem: those of the statuses, in their order, then those of the
/// reasons.
pub fn all() -> Vec<ProblemType> {
    let kinds = ErrorKind::ALL.into_iter().map(ProblemType::from);
    let reasons = Reason::ALL.iter().copied().map(ProblemType::from);
    kinds.chain(reasons).collect()
}

/// The kind of problem with this name, if there is one.
pub fn find(name: &str) -> Option<ProblemType> {
    all().into_iter().find(|problem| problem.name == name)
}

fn describe_reason(reason: Reason) -> &'static str {
    match reason {
        Reason::Csrf => {
            "Status 403. A request that changes something lacks the header `X-Requested-With: XMLHttpRequest`, by which the server knows that no page of another site made a browser send it. A request with a bearer token needs none."
        }
        Reason::ForeignOrigin => {
            "Status 403. The request, or the websocket handshake, has an `Origin` header that is neither the server's own origin nor one the server was configured to accept."
        }
        Reason::InvalidCredentials => {
            "The user name, the email address or the password is wrong; the answer does not say which. Status 401 from a login. Status 400 from a change of the password, whose session is good: `errors` names `/oldPassword`."
        }
        Reason::InvitationRequired
        | Reason::InvitationUnavailable
        | Reason::TooManyRecipients
        | Reason::InvitationMailLimit => describe_invitation(reason).unwrap_or_default(),
        Reason::UsernameTaken => {
            "Status 409. Another user has the user name. `errors` names `/username`."
        }
        Reason::EmailTaken => {
            "Status 409. Another user has the email address. `errors` names `/email`."
        }
        Reason::LastAdmin => {
            "Status 409. The change would leave the board, the workspace or the server without an administrator. Make somebody else one first."
        }
        Reason::AccountDeletionPending => {
            "Status 401, with a session that is good: its account was asked to be deleted and waits. Every operation answers so but `getAccountDeletion`, which says until when it waits, `cancelAccountDeletion`, which puts the account in use again as it was, and `logout`."
        }
        Reason::SignInAgain => {
            "Status 403, asking to delete an account that has no password (`requestAccountDeletion`) or to give it its first one (`setPassword`): the session was not made through a provider in the last five minutes. Sign in through the provider again (`startOidcLogin`) and send the request from the session that comes of it."
        }
        Reason::AdminRequired
        | Reason::PasswordConfirmationRequired
        | Reason::ProcessingSuspended
        | Reason::TeamSelfJoining
        | Reason::GuestRoleLimit
        | Reason::GuestCannotJoinTeam
        | Reason::TokenForbiddenEndpoint
        | Reason::TokenScopeInsufficient
        | Reason::ApiTokensDisallowed
        | Reason::TokenRateLimited
        | Reason::TokenExpiredForOrganization
        | Reason::TooManyApiTokens
        | Reason::ProviderChanged => describe_access(reason).unwrap_or_default(),
        Reason::RelationNotAList
        | Reason::RelationToItself
        | Reason::RelationRepeated
        | Reason::RelationTooMany
        | Reason::RelationNotACard
        | Reason::RelationCardNotFound
        | Reason::RelationCycle => describe_relation(reason).unwrap_or_default(),
        Reason::WorkspaceNameTaken
        | Reason::TeamNameTaken
        | Reason::DefaultWorkspace
        | Reason::LastOrgAdmin
        | Reason::SoleOrgAdmin
        | Reason::AloneInOrganization
        | Reason::LastInstanceAdmin
        | Reason::CannotRemoveSelf
        | Reason::PasswordSignInRequired
        | Reason::PublicLinksOff
        | Reason::CopyOutDisabled
        | Reason::ConsentChanged => describe_organization(reason).unwrap_or_default(),
        // The rest are the reasons of the AI assistant, uploads and archives, of the geo proxy, of the search
        // of bodies, of the limits of a wiki's tree and of a body edited together, which
        // the functions below name one by one: a reason that is none of theirs fails the tests.
        _ => ai::describe_ai(reason).unwrap_or_else(|| describe_the_rest(reason)),
    }
}

/// The description of a reason of uploads and archives, a spreadsheet's import, the geo
/// proxy, a plan, a page's seals, sharing, the search of bodies, a wiki's tree or co-editing.
fn describe_the_rest(reason: Reason) -> &'static str {
    sign_in::describe_sign_in(reason)
        .or_else(|| geo::describe_geo(reason).or_else(|| geo::describe_reader(reason)))
        .or_else(|| plans::describe_plans(reason))
        .or_else(|| describe_transfer(reason))
        .or_else(|| archive::describe_archive(reason))
        .or_else(|| seals::describe_seals(reason).or_else(|| sites::describe_sites(reason)))
        .or_else(|| describe_spreadsheet(reason))
        .or_else(|| describe_search(reason))
        .or_else(|| describe_page_tree(reason))
        .or_else(|| diary::describe_diary(reason))
        .or_else(|| webhooks::describe_webhooks(reason))
        .or_else(|| describe_access(reason))
        .or_else(|| passkeys::describe_passkeys(reason))
        .or_else(|| boards::describe_boards(reason))
        .unwrap_or_else(|| describe_editing_together(reason))
}

/// The descriptions of the reasons of the limits of a wiki's tree, and of how many
/// organizations an account makes.
fn describe_page_tree(reason: Reason) -> Option<&'static str> {
    Some(match reason {
        Reason::PageTooDeep => {
            "Status 400. The page, or the lowest of the pages below it, would be deeper in its \
             wiki than the organization's limit, which `limit` tells (a page at the top is at \
             depth 1; `wiki_page_depth`, 10 unless configured): when a page is made, moved, \
             restored or duplicated. `errors` names `/parentId` when a page is made or moved; a \
             restore and a copy name no parent. Nothing was changed."
        }
        Reason::CardTooDeep => {
            "Status 400. The card, or the lowest sub-card below it, would be deeper on its board \
             than the limit (`limit`, 3: top-level card is depth 1, child is depth 2, grandchild \
             is depth 3): when a card is made, moved, or imported. `errors` names `/parentId`. \
             Nothing was changed."
        }
        Reason::RecurrenceNeedsBoardRules => {
            "Status 400. The card is to repeat (`recurrence`) on a board without a rule of done \
             (`doneWhen`) or a due date it names (`dueDatePropertyId`): the board's settings \
             give it both. `errors` names `/recurrence`. Nothing was changed."
        }
        Reason::TooManyPages => {
            "Status 400. The wiki would have more pages than the organization's limit, which \
             `limit` tells (`wiki_pages`, 5000 unless configured; pages in the trash are not \
             counted): when a page is made, restored or duplicated. Nothing was changed. \
             Deleting pages makes room."
        }
        Reason::TooManyOrganizations => {
            "Status 400. The account made as many organizations as one account may, which \
             `limit` tells: the ones in use that it started, by registering with the name \
             of one or by `createOrganization`. An organization it was invited into is not \
             counted, and neither is its own space. Nothing was made."
        }
        Reason::TooManyFavorites => {
            "Status 400. The user has as many stars in the workspace as a user may, which \
             `limit` tells (100): when a star is put on something (`putFavorite`). Nothing \
             was changed. Taking a star off makes room."
        }
        _ => return None,
    })
}

/// The descriptions of the reasons of the search of bodies.
fn describe_search(reason: Reason) -> Option<&'static str> {
    Some(match reason {
        Reason::SearchUnavailable => {
            "Status 503. The search was not answered within three seconds: the database did \
             not finish it in time, and stopped it. Nothing else of the server depends on it. \
             Try again later."
        }
        _ => return None,
    })
}

/// The descriptions of the reasons a value of a card relation is refused for.
fn describe_relation(reason: Reason) -> Option<&'static str> {
    Some(match reason {
        Reason::RelationNotAList => {
            "Status 400. The value of a card relation property (of the `type` `relation`) is \
             `null` or a list of relation link objects (`{\"card\", \"kind\", \"lagDays\"}`); \
             a string, a legacy list of card identifier strings, or another non-link list is \
             refused here (malformed link objects fail request validation with \
             `/problems/bad-request`). `errors` names where the request has the card's values \
             (a block's `fields` or `updatedFields`, a card's `properties` or \
             `updatedProperties`); the words name the property."
        }
        Reason::RelationToItself => {
            "Status 400. A card relation names its own card. `errors` as for \
             `relation-not-a-list`."
        }
        Reason::RelationRepeated => {
            "Status 400. A card relation names a card twice. `errors` as for \
             `relation-not-a-list`."
        }
        Reason::RelationTooMany => {
            "Status 400. A card relation names more cards than one may (`limit`) and one it \
             did not name before. `errors` as for `relation-not-a-list`."
        }
        Reason::RelationNotACard => {
            "Status 400. A card relation names a block of the board that is no card. \
             `errors` as for `relation-not-a-list`."
        }
        Reason::RelationCardNotFound => {
            "Status 400. A card relation names no card of the board: none of that identifier, \
             one removed from the trash, or another board's, which the answer does not tell \
             apart. A card in the trash may be named, and what a value named before is not \
             asked for again. `errors` as for `relation-not-a-list`."
        }
        Reason::RelationCycle => {
            "Status 400. A card's ordering relation property (`orderingRelations` of the board) \
             would form a dependency cycle among the cards of the board. `errors` as for \
             `relation-not-a-list`."
        }
        _ => return None,
    })
}

/// How long a cache may keep a page: the pages change with a release of the server.
const PAGE_CACHE_CONTROL: &str = "public, max-age=3600";

/// A page of plain text that anyone may read and a cache may keep for a while.
fn text_page(text: String) -> Response {
    (
        [
            (
                CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8"),
            ),
            (X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")),
            (CACHE_CONTROL, HeaderValue::from_static(PAGE_CACHE_CONTROL)),
        ],
        text,
    )
        .into_response()
}

/// The path the server is served under, from the address a page of this module was
/// asked at: what comes before [`PROBLEMS_PATH`].
fn base_path_of(asked: &Uri) -> &str {
    let path = asked.path();
    path.rfind(PROBLEMS_PATH).map_or("", |at| &path[..at])
}

/// The routes of the pages: the list at [`PROBLEMS_PATH`] and a page for each kind
/// below it. A name that is no text is refused as a problem, like any other error.
pub(crate) fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route(PROBLEMS_PATH, get(handle_problems))
        .route(&format!("{PROBLEMS_PATH}/{{name}}"), get(handle_problem))
        .layer(middleware::from_fn(problems_only))
}

/// The page about the kind of problem `name`: what the `type` of a problem points at.
async fn handle_problem(
    OriginalUri(asked): OriginalUri,
    Path(name): Path<String>,
) -> Result<Response, AppError> {
    let problem = find(&name).ok_or_else(|| AppError::not_found("problem type"))?;
    Ok(text_page(problem.page(base_path_of(&asked))))
}

/// The list of every kind of problem, a line for each: its `type` and its title.
async fn handle_problems(OriginalUri(asked): OriginalUri) -> Response {
    let base_path = base_path_of(&asked);
    let mut page =
        "The kinds of problem this API answers with (RFC 9457). Each is described at its type.\n\n"
            .to_owned();
    for problem in all() {
        // Writing to a string cannot fail.
        let _ = writeln!(
            page,
            "{base_path}{}  {}",
            problem.type_reference(),
            problem.title
        );
    }
    text_page(page)
}

mod access;
use self::access::describe_access;
use editing::describe_editing_together;
use organizations::{describe_invitation, describe_organization};
use uploads::{describe_spreadsheet, describe_transfer};

#[cfg(test)]
mod tests;
