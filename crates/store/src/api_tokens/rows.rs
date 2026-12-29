//! The rows of the tokens: as they are read (the token that is asked with, those of a list,
//! the workspaces each opens), and as something besides their owner ends them: an identity
//! unlinked, a provider changed or removed, a workspace or an organization left or removed.

use fvoci_model::{ApiToken, ApiTokenScope, ApiTokenWorkspace};
use sqlx::types::Uuid;

use super::LISTED_COLUMNS;
use crate::db::{FromRow, Id, PgTime, Row, Scope, Time};
use crate::error::StoreError;
use crate::oidc::{Identity, StoredProvider};

/// A workspace a new token is to reach, in its organization.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GrantedWorkspace<'a> {
    /// The workspace, which the maker of the token was let into.
    pub workspace_id: &'a str,
    /// Its organization, as the server found it when it let the maker in.
    pub org_id: &'a str,
}

/// The provider the session that makes a token was made through, at its revision then,
/// as the session's row keeps it: what the token is stored with.
#[derive(Debug)]
pub(super) struct TokenOrigin {
    /// Which of the organization's providers it is.
    pub(super) provider_id: String,
    /// Its revision when the session was made.
    pub(super) revision: i64,
    /// The identity the session was made for: the provider's issuer then.
    pub(super) issuer: String,
    /// The subject of that identity.
    pub(super) subject: String,
}

/// A token to be stored ([`crate::Store::issue_api_token`]).
#[derive(Debug, Clone, Copy)]
pub struct TokenToIssue<'a> {
    /// Its identifier.
    pub id: &'a str,
    /// Whose it is.
    pub user_id: &'a str,
    /// The session of theirs that makes it: one that has ended makes none.
    pub session_id: &'a str,
    /// Its name, as checked.
    pub name: &'a str,
    /// The characters it is shown by.
    pub token_prefix: &'a str,
    /// The digest of the token.
    pub token_digest: &'a str,
    /// What it may do.
    pub scope: ApiTokenScope,
    /// The workspaces of organizations it reaches.
    pub workspaces: &'a [GrantedWorkspace<'a>],
    /// Whether it reaches the owner's own space.
    pub allow_personal_space: bool,
    /// Whether the owner is told of what it does. The provider it was made through, if
    /// any, is the store's to read from the session.
    pub notify_self: bool,
    /// When it is made.
    pub created_at: i64,
    /// When it ends.
    pub expires_at: i64,
}

/// What came of storing a token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Issuance {
    /// Stored, as its list shows it.
    Issued(ApiToken),
    /// Not stored: the maker no longer works in this workspace (left it, was made its
    /// guest, or it went to the trash) since they were let in.
    NoLongerWorksIn(String),
    /// Not stored: the session that makes it ended since it was read, with what ended
    /// the account's sessions (a password changed or reset, the account erased...),
    /// which ends their tokens too.
    SessionEnded,
    /// Not stored: the session that makes it was made through a provider that has been
    /// removed, switched off or changed how signing in through it goes since (its
    /// revision). The session proves the provider only as it was, and a token it made
    /// now would outlive the change that takes back the tokens of the revision before.
    ProviderChanged,
    /// Not stored: the account has [`fvoci_model::API_TOKEN_MAX_LIVE`] tokens that open anything.
    TooMany,
}

/// A token that opens what it names: in use, not past its end, of an account in use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveApiToken {
    /// Its identifier.
    pub id: String,
    /// Whose it is.
    pub user_id: String,
    /// Its name.
    pub name: String,
    /// What it may do.
    pub scope: ApiTokenScope,
    /// Whether it reaches the owner's own space.
    pub allow_personal_space: bool,
    /// Whether the owner is told of what it does.
    pub notify_self: bool,
    /// Whether processing of the owner's account is currently suspended (PIPA Article 37).
    pub processing_suspended: bool,
    /// The provider of the session that made it, if any.
    pub origin_provider_id: Option<String>,
    /// When its use was last recorded.
    pub last_used_at: Option<i64>,
    /// When it was made.
    pub created_at: i64,
    /// When it ends.
    pub expires_at: i64,
}

/// A token as [`crate::Store::live_api_token`] finds it: its row, and when its owner's
/// processing was suspended.
pub(super) struct LiveTokenRow {
    pub(super) id: Uuid,
    pub(super) user_id: Uuid,
    pub(super) name: String,
    pub(super) scope: String,
    pub(super) allow_personal_space: bool,
    pub(super) notify_self: bool,
    pub(super) origin_provider_id: Option<Uuid>,
    pub(super) last_used_at: Option<PgTime>,
    pub(super) created_at: PgTime,
    pub(super) expires_at: PgTime,
    pub(super) processing_suspended_at: Option<PgTime>,
}

impl TryFrom<LiveTokenRow> for LiveApiToken {
    type Error = StoreError;

    fn try_from(row: LiveTokenRow) -> Result<Self, StoreError> {
        Ok(Self {
            id: row.id.to_string(),
            user_id: row.user_id.to_string(),
            name: row.name,
            scope: parse_scope(&row.scope)?,
            allow_personal_space: row.allow_personal_space,
            notify_self: row.notify_self,
            processing_suspended: row.processing_suspended_at.is_some(),
            origin_provider_id: row.origin_provider_id.map(|id| id.to_string()),
            last_used_at: row.last_used_at.map(|PgTime(millis)| millis),
            created_at: row.created_at.0,
            expires_at: row.expires_at.0,
        })
    }
}

/// What a workspace's organization says of a token that names the workspace
/// ([`crate::Store::api_token_reach`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TokenReach {
    /// Whether the organization lets its members give its workspaces to tokens, which
    /// it is asked of only while it takes no session but those made through its
    /// provider.
    pub allow_api_tokens: bool,
}

/// A token as its list shows it, by its identifier, with the workspaces it reaches:
/// for the answer to its making, read in its transaction.
pub(super) async fn listed_of(
    scope: &mut Scope<'_>,
    token_id: &str,
) -> Result<Option<ApiToken>, StoreError> {
    let mut sql = scope.sql([
        "SELECT ",
        LISTED_COLUMNS,
        " FROM api_tokens AS t WHERE t.id = ",
    ]);
    sql.bind(Id(token_id));
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok(None);
    };
    let mut tokens = vec![ApiToken::from_row(&row)?];
    let mut sql = scope.sql(
        "SELECT tw.token_id, tw.workspace_id, tw.org_id, w.name \
         FROM api_token_workspaces AS tw JOIN workspaces AS w ON w.id = tw.workspace_id",
    );
    sql.push(&scope.same_organization(&[("tw", "w")]))
        .push_bind(" WHERE tw.token_id = ", Id(token_id))
        .push(" ORDER BY w.name, w.id");
    attach_workspaces(&mut tokens, &scope.fetch_all(sql).await?)?;
    Ok(tokens.pop())
}

/// Reads a token of [`LISTED_COLUMNS`], with no workspace yet.
impl FromRow for ApiToken {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        Ok(ApiToken {
            id: row.id(0)?,
            user_id: row.id(1)?,
            name: row.text(2)?,
            token_prefix: row.text(3)?,
            scope: scope_of(row, 4)?,
            workspaces: Vec::new(),
            allow_personal_space: row.bool(5)?,
            notify_self: row.bool(6)?,
            last_used_at: row.opt_time(7)?,
            last_used_address: row.opt_text(8)?,
            created_at: row.time(9)?,
            expires_at: row.time(10)?,
        })
    }
}

/// Puts rows of `(token_id, workspace_id, org_id, name)` with their tokens.
pub(super) fn attach_workspaces(tokens: &mut [ApiToken], rows: &[Row]) -> Result<(), StoreError> {
    for row in rows {
        let token_id = row.id(0)?;
        if let Some(token) = tokens.iter_mut().find(|token| token.id == token_id) {
            token.workspaces.push(ApiTokenWorkspace {
                workspace_id: row.id(1)?,
                org_id: row.id(2)?,
                name: row.text(3)?,
            });
        }
    }
    Ok(())
}

fn scope_of(row: &Row, index: usize) -> Result<ApiTokenScope, StoreError> {
    parse_scope(&row.text(index)?)
}

/// What a token stored as `text` may do.
fn parse_scope(text: &str) -> Result<ApiTokenScope, StoreError> {
    text.parse().map_err(|_| StoreError::Corrupt {
        column: "api_tokens.scope",
        reason: format!("{text:?} is no scope"),
    })
}

/// Takes back the tokens of an account that were made by a session made for
/// `identity`, as its sessions are ended (`sessions::end_sessions_of_identity`). A token
/// made through another identity, or with the password, stays.
pub(crate) async fn revoke_of_identity(
    scope: &mut Scope<'_>,
    user_id: &str,
    identity: Identity<'_>,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("UPDATE api_tokens SET revoked_at = ");
    sql.bind(Time(scope.now_millis()))
        .push_bind(" WHERE user_id = ", Id(user_id))
        .push_bind(" AND origin_issuer = ", identity.issuer)
        .push_bind(" AND origin_subject = ", identity.subject)
        .push(" AND revoked_at IS NULL");
    scope.execute(sql).await?;
    Ok(())
}

/// Where the name of a token is copied, found by the token's owner through the token:
/// what an agent wrote through it, kept as a version of a body or waiting in a body's
/// document.
const TOKEN_NAMES_BY_TOKEN: [&str; 2] = [
    "UPDATE body_versions SET actor_token_name = NULL WHERE actor_token_name IS NOT NULL \
     AND actor_token_id IN (SELECT id FROM api_tokens WHERE user_id = ",
    "UPDATE body_docs SET agent_token_name = NULL WHERE agent_token_name IS NOT NULL \
     AND agent_token_id IN (SELECT id FROM api_tokens WHERE user_id = ",
];

/// Where the name of a token is copied, found by its owner: what others are told, or
/// are to be told, of what the owner did through it.
const TOKEN_NAMES_BY_ACTOR: [&str; 2] = [
    "UPDATE notifications SET actor_token_name = NULL WHERE actor_token_name IS NOT NULL \
     AND actor_id = ",
    "UPDATE notification_outbox SET actor_token_name = NULL WHERE actor_token_name IS NOT NULL \
     AND actor_id = ",
];

/// Takes the names of the tokens of `user_id` out of every copy, in every organization,
/// before the tokens go: a name is what the person wrote, as their own name is. What
/// was written through a token stays, and says no more than that an agent wrote it;
/// a comment, no more than a person's comment does.
/// The last step of account erasure calls it with a scope of system reach, so the
/// organizations the account left before it was erased are reached too.
pub(crate) async fn forget_names_of_tokens_of(
    scope: &mut Scope<'_>,
    user_id: &str,
) -> Result<(), StoreError> {
    for update in TOKEN_NAMES_BY_TOKEN {
        let mut sql = scope.sql(update);
        sql.bind(Id(user_id)).push(")");
        scope.execute(sql).await?;
    }
    for update in TOKEN_NAMES_BY_ACTOR {
        let mut sql = scope.sql(update);
        sql.bind(Id(user_id));
        scope.execute(sql).await?;
    }
    forget_names_in_comments_of(scope, user_id).await
}

/// How a comment that says which agent wrote it (`fields.agentTokenName`,
/// [`crate::comment_places::sign`]) is found and unsigned, live and in the trash: by the
/// name, whatever the block is now, since a comment made a card for a while keeps it.
struct SignedComments {
    /// The statement up to the names it takes away: those of the user's tokens.
    unsign: &'static str,
    /// Who made the comment and who changed it last, as the row has them.
    made_by: &'static str,
    changed_by: &'static str,
    /// Whether those are text in JSON rather than identifiers.
    authors_in_json: bool,
}

/// The comments of live blocks, then of blocks in the trash, which keep the whole block
/// as JSON.
const SIGNED_COMMENTS: [SignedComments; 2] = [
    SignedComments {
        unsign: "UPDATE blocks SET fields = fields - 'agentTokenName' \
                 WHERE fields->>'agentTokenName' IN ",
        made_by: ") AND (created_by = ",
        changed_by: " OR modified_by = ",
        authors_in_json: false,
    },
    SignedComments {
        unsign: "UPDATE deleted_blocks SET block = block #- '{fields,agentTokenName}' \
                 WHERE block->'fields'->>'agentTokenName' IN ",
        made_by: ") AND (block->>'createdBy' = ",
        changed_by: " OR block->>'modifiedBy' = ",
        authors_in_json: true,
    },
];

/// Takes the names of the tokens of `user_id` out of the comments their agents wrote,
/// live and in the trash. A comment is theirs to unsign if they made it, changed it
/// last or wrote one of its texts (anyone who edits a board may write a comment's
/// text), and it names one of their tokens: a token of somebody else's that is named
/// the same stays on what that one's agent wrote.
async fn forget_names_in_comments_of(
    scope: &mut Scope<'_>,
    user_id: &str,
) -> Result<(), StoreError> {
    for comments in &SIGNED_COMMENTS {
        let mut sql = scope.sql(comments.unsign);
        sql.push_bind("(SELECT name FROM api_tokens WHERE user_id = ", Id(user_id));
        if comments.authors_in_json {
            sql.push_bind(comments.made_by, user_id)
                .push_bind(comments.changed_by, user_id);
        } else {
            sql.push_bind(comments.made_by, Id(user_id))
                .push_bind(comments.changed_by, Id(user_id));
        }
        sql.push_bind(
            " OR id IN (SELECT block_id FROM comment_versions WHERE written_by = ",
            Id(user_id),
        )
        .push("))");
        scope.execute(sql).await?;
    }
    Ok(())
}

/// Takes back the tokens made through the provider `before` that its change to `after`
/// ends: every one where it is removed (`after` is `None`), and those of another
/// revision where it signs in otherwise. A token proves what the session that made it
/// proved, the revision it was made at; a change that replaced the row gave the
/// provider another identifier, so the tokens are found by the one before.
pub(crate) async fn follow_provider(
    scope: &mut Scope<'_>,
    before: Option<&StoredProvider>,
    after: Option<&StoredProvider>,
) -> Result<(), StoreError> {
    let Some(before) = before else {
        return Ok(());
    };
    match after {
        None => revoke_of_provider(scope, &before.id, None).await,
        Some(after) if after.revision != before.revision => {
            revoke_of_provider(scope, &before.id, Some(after.revision)).await
        }
        Some(_) => Ok(()),
    }
}

/// Takes back the tokens made by sessions made through `provider_id`, but those of
/// `keeping_revision` if one is given: with the provider removed, given another issuer,
/// or given a revision that signs in otherwise.
async fn revoke_of_provider(
    scope: &mut Scope<'_>,
    provider_id: &str,
    keeping_revision: Option<i64>,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("UPDATE api_tokens SET revoked_at = ");
    sql.bind(Time(scope.now_millis()))
        .push_bind(" WHERE origin_provider_id = ", Id(provider_id))
        .push(" AND revoked_at IS NULL");
    if let Some(revision) = keeping_revision {
        sql.push_bind(" AND origin_provider_revision <> ", revision);
    }
    scope.execute(sql).await?;
    Ok(())
}

/// Takes back the tokens made through a provider of the scope's organization: with the
/// organization, as it is erased.
pub(crate) async fn revoke_of_organization_providers(
    scope: &mut Scope<'_>,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("UPDATE api_tokens SET revoked_at = ");
    sql.bind(Time(scope.now_millis()))
        .push(" WHERE revoked_at IS NULL AND origin_provider_id IN (SELECT id FROM oidc_providers WHERE org_id = ")
        .bind(scope.org()?)
        .push(")");
    scope.execute(sql).await?;
    Ok(())
}

/// Forgets that the tokens of `user_id` reach a workspace of the scope's organization:
/// they leave it, or are made its guest.
pub(crate) async fn forget_workspace_of_user(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    user_id: &str,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("DELETE FROM api_token_workspaces WHERE workspace_id = ");
    sql.bind(Id(workspace_id))
        .push_bind(" AND org_id = ", scope.org()?)
        .push(" AND token_id IN (SELECT id FROM api_tokens WHERE user_id = ")
        .bind(Id(user_id))
        .push(")");
    scope.execute(sql).await?;
    Ok(())
}

/// Forgets that any token reaches a workspace of the scope's organization: it goes to
/// the trash, and coming back from it gives it to no token again.
pub(crate) async fn forget_workspace(
    scope: &mut Scope<'_>,
    workspace_id: &str,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("DELETE FROM api_token_workspaces WHERE workspace_id = ");
    sql.bind(Id(workspace_id))
        .push_bind(" AND org_id = ", scope.org()?);
    scope.execute(sql).await?;
    Ok(())
}

/// Forgets that the tokens of `user_id` reach any workspace of the scope's
/// organization: they leave it.
pub(crate) async fn forget_organization_of_user(
    scope: &mut Scope<'_>,
    user_id: &str,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("DELETE FROM api_token_workspaces WHERE org_id = ");
    sql.bind(scope.org()?)
        .push(" AND token_id IN (SELECT id FROM api_tokens WHERE user_id = ")
        .bind(Id(user_id))
        .push(")");
    scope.execute(sql).await?;
    Ok(())
}
