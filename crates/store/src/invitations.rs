//! Invitations: the links that let somebody into a workspace, as a member of it or as a
//! guest of one of its boards.
//!
//! A link is found by the digest of its token; the token itself is never here. Every
//! statement names the organization itself: the handle's
//! ([`Tenant::Org`](crate::Tenant::Org)). Which organization a token leads into is asked
//! in `directory.rs`.
//!
//! A link lets somebody in while it is live: not revoked, not ended, and not used as
//! often as it may be. Whether who made it may still invite is the server's to ask,
//! of what the store answers about that user as about any other; an acceptance is
//! stored only if the maker is still what the server found them to be then
//! ([`Inviter`]).

mod accepting;

use fvoci_model::{ContainerRole, Invitation, WorkspaceRole, new_id};

use crate::containers::find_member;
use crate::db::{FromRow, Id, LockRank, OptId, Param, Row, RowLock, Scope, Sql, Time};
use crate::error::StoreError;
use crate::link_locks::{self, Turn};
use crate::trash::{self};
use crate::{Standing, Store};

pub use accepting::{Acceptance, Accepted, Acceptor, Inviter, InviterOfContainer};
pub(crate) use accepting::{count_uses, let_in, take_use};

/// The columns of an invitation, in the order [`Invitation::from_row`] reads them.
const COLUMNS: &str = "id, workspace_id, role, container_id, container_role, created_by, created_at, \
                       expires_at, max_uses, uses, parent_id, recipient";
/// [`COLUMNS`] of the table as `i`.
pub(crate) const COLUMNS_OF_I: &str = "i.id, i.workspace_id, i.role, i.container_id, i.container_role, \
                            i.created_by, i.created_at, i.expires_at, i.max_uses, i.uses, \
                            i.parent_id, i.recipient";

/// A link to store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewLink<'a> {
    /// The workspace the link leads into.
    pub workspace_id: &'a str,
    /// For a guest: the board they are invited to, and their role on it. `None` for a
    /// link that makes a member of the workspace.
    pub guest_of: Option<(&'a str, ContainerRole)>,
    /// The digest of the link's token.
    pub token_hash: &'a str,
    /// The user who makes the link.
    pub created_by: &'a str,
    /// When the link is made, in milliseconds since the Unix epoch.
    pub now: i64,
    /// When the link ends, in milliseconds since the Unix epoch.
    pub expires_at: i64,
    /// How often the link may be used; `None` for as often as it is until it ends.
    pub max_uses: Option<i64>,
    /// For a link made for one recipient of a mailed link: the link it is made like,
    /// of the same workspace, and the address it is mailed to.
    pub mailed: Option<MailedTo<'a>>,
}

/// Where a link made for one recipient of a mailed link comes from.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct MailedTo<'a> {
    /// The link it is made like.
    pub parent_id: &'a str,
    /// The address it is mailed to.
    pub recipient: &'a str,
}

impl std::fmt::Debug for MailedTo<'_> {
    /// Leaves out the address.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MailedTo")
            .field("parent_id", &self.parent_id)
            .finish_non_exhaustive()
    }
}

impl Store {
    /// Stores a link into a workspace in use of the handle's organization, and returns
    /// it as stored. A guest's link names a board of that workspace that is no template.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the organization has no such workspace in
    /// use, or the workspace no such board or invites no guests to it for a guest's
    /// link, or the link it is made like is revoked or ended, or of another board;
    /// [`StoreError::NoOrganization`] if the handle names none; and
    /// [`StoreError::Database`] if a statement fails.
    pub async fn create_invitation(&self, link: &NewLink<'_>) -> Result<Invitation, StoreError> {
        self.transaction(async |scope| {
            link_locks::hold_for_new_link(scope, link).await?;
            let (role, container_id, container_role) = if let Some((id, r)) = link.guest_of {
                (WorkspaceRole::Guest, id, Some(r.as_str()))
            } else {
                crate::entitlements::room_for_new_member(scope).await?;
                (WorkspaceRole::Member, "", None)
            };
            let mut sql = scope.sql(
                "INSERT INTO invitations (id, org_id, workspace_id, role, container_id, container_role, \
                 token_hash, created_by, created_at, expires_at, max_uses, parent_id, \
                 recipient) VALUES (",
            );
            sql.bind(Id(&new_id()))
                .push_bind(", ", scope.org()?)
                .push_bind(", ", Id(link.workspace_id))
                .push_bind(", ", role.as_str())
                .push_bind(", ", OptId(container_id))
                .push_bind(", ", Param::OptText(container_role.map(str::to_owned)))
                .push_bind(", ", link.token_hash)
                .push_bind(", ", Id(link.created_by))
                .push_bind(", ", Time(link.now))
                .push_bind(", ", Time(link.expires_at))
                .push_bind(", ", Param::OptInt(link.max_uses))
                .push_bind(", ", OptId(link.mailed.map_or("", |m| m.parent_id)))
                .push_bind(", ", Param::OptText(link.mailed.map(|m| m.recipient.to_owned())))
                .push([") RETURNING ", COLUMNS]);
            // An insert that returns no row has failed already.
            scope.first(sql).await?.ok_or(StoreError::NoRows)
        })
        .await
    }

    /// The live link of the handle's organization whose token has the digest
    /// `token_hash`, if there is one at `now`; live also if only the registration made
    /// from the browser whose marker has the digest `replacing` uses it up: what the
    /// browser does next replaces that registration.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names none, and
    /// [`StoreError::Database`] if the query fails.
    pub async fn live_invitation(
        &self,
        token_hash: &str,
        now: i64,
        replacing: Option<&str>,
    ) -> Result<Option<Invitation>, StoreError> {
        self.with_conn(async |scope| {
            let sql = select_live_by_token(scope, token_hash, now, replacing)?;
            scope.first(sql).await
        })
        .await
    }

    /// The links into a workspace of the handle's organization listed at `now` (the
    /// live ones, and a used one while an unused child of it is live), the newest
    /// first: all of them, or those `created_by` made.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names none, and
    /// [`StoreError::Database`] if the query fails.
    pub async fn live_invitations(
        &self,
        workspace_id: &str,
        created_by: Option<&str>,
        now: i64,
    ) -> Result<Vec<Invitation>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = select_listed(scope, now)?;
            sql.push_bind(" AND i.workspace_id = ", Id(workspace_id));
            if let Some(user_id) = created_by {
                sql.push_bind(" AND i.created_by = ", Id(user_id));
            }
            sql.push(" ORDER BY i.created_at DESC, i.id DESC");
            scope.all(sql).await
        })
        .await
    }

    /// Revokes a link into a workspace of the handle's organization that is neither
    /// revoked nor ended, used or not, any of them or one `created_by` made; says
    /// whether there was such a link. A revoked link
    /// lets nobody in from then on, and nor do the links made like it for the
    /// recipients of its mail that nobody used yet, whoever made them.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names none, and
    /// [`StoreError::Database`] if the statement fails.
    pub async fn revoke_invitation(
        &self,
        workspace_id: &str,
        invitation_id: &str,
        created_by: Option<&str>,
        now: i64,
    ) -> Result<bool, StoreError> {
        self.transaction(async |scope| {
            // The link and its children: against an acceptance of a child that replaces
            // a registration by the link, and a deletion of their board.
            link_locks::hold_links_of_organization(scope).await?;
            let mut sql = scope.sql("UPDATE invitations AS i SET revoked_at = ");
            sql.bind(Time(now))
                .push_bind(" WHERE i.id = ", Id(invitation_id))
                .push_bind(" AND i.workspace_id = ", Id(workspace_id))
                .push_bind(" AND i.org_id = ", scope.org()?)
                // A used link may still have children to go with it.
                .push(" AND i.revoked_at IS NULL")
                .push_bind(" AND i.expires_at > ", Time(now));
            if let Some(user_id) = created_by {
                sql.push_bind(" AND i.created_by = ", Id(user_id));
            }
            if scope.execute(sql).await? == 0 {
                return Ok(false);
            }
            let mut sql = scope.sql("UPDATE invitations AS i SET revoked_at = ");
            sql.bind(Time(now))
                .push_bind(" WHERE i.parent_id = ", Id(invitation_id))
                .push_bind(" AND i.org_id = ", scope.org()?)
                .push_bind(" AND i.uses = ", 0_i64);
            push_live(&mut sql, now);
            scope.execute(sql).await?;
            Ok(true)
        })
        .await
    }

    /// The link of the handle's organization whose token has the digest `token_hash`,
    /// if it is neither revoked nor ended at `now`, however often it was used: what the
    /// links of a mailed guest link are made like, which go out whether or not the
    /// link itself was used.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names none, and
    /// [`StoreError::Database`] if the query fails.
    pub async fn unended_invitation(
        &self,
        token_hash: &str,
        now: i64,
    ) -> Result<Option<Invitation>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql([
                "SELECT ",
                COLUMNS_OF_I,
                " FROM invitations AS i WHERE i.org_id = ",
            ]);
            sql.bind(scope.org()?)
                .push_bind(" AND i.token_hash = ", token_hash)
                .push(" AND i.revoked_at IS NULL")
                .push_bind(" AND i.expires_at > ", Time(now));
            scope.first(sql).await
        })
        .await
    }
}

/// Holds the live link of the scope's organization whose token has the digest
/// `token_hash` at `now`, against the other acceptances of it, after what it hangs
/// from (`link_locks::hold_for_letting_in`), and its maker's
/// membership of the workspace if they are still `found`: the link, or what the
/// acceptance is to answer instead.
pub(crate) async fn hold_live_link(
    scope: &mut Scope<'_>,
    token_hash: &str,
    now: i64,
    found: Standing<'_>,
    replacing: Option<(&str, Turn)>,
) -> Result<Result<Invitation, Acceptance>, StoreError> {
    let (browser, turn) = (replacing.map(|(b, _)| b), replacing.map(|(_, t)| t));
    // What the link hangs from before the link, its invitation and membership: the
    // acceptor's role then stays what was read until its write.
    let sql = select_live_by_token(scope, token_hash, now, browser)?;
    let Some(link) = scope.first::<Invitation>(sql).await? else {
        return Ok(Err(Acceptance::Unavailable));
    };
    if !link_locks::hold_for_letting_in(scope, &link, turn).await? {
        return Ok(Err(Acceptance::Unavailable));
    }
    // The link itself, held against the other acceptances of it: read again,
    // it is live still, and its workspace still invites guests if it is for one.
    let mut sql = select_live_by_token(scope, token_hash, now, browser)?;
    push_invites(&mut sql);
    sql.push_lock(scope.row_lock(LockRank::Invitation, &link.id, RowLock::Update.of("i")));
    let Some(link) = scope.first::<Invitation>(sql).await? else {
        return Ok(Err(Acceptance::Unavailable));
    };
    if !inviter_still(scope, &link, found).await? {
        return Ok(Err(Acceptance::InviterChanged));
    }
    Ok(Ok(link))
}

/// Pushes the condition that the link `i` is for members, or that its workspace still
/// invites guests.
pub(crate) fn push_invites(sql: &mut Sql) {
    sql.push_bind(" AND (i.role <> ", WorkspaceRole::Guest.as_str())
        .push_bind(
            " OR EXISTS (SELECT 1 FROM workspaces AS t WHERE t.id = i.workspace_id \
             AND t.guest_invitations = ",
            true,
        )
        .push("))");
}

/// Whether the maker of the link is still what the server found them to be: the same
/// in the link's workspace, and the same on the board of a guest's link, which the
/// acceptance holds already. Read with the link held, and their membership of the
/// workspace is held from here on: who takes them out, or makes them something else
/// there, waits for the acceptance. The boards of the trash are held before the
/// membership, as whoever changes a membership has them.
pub(crate) async fn inviter_still(
    scope: &mut Scope<'_>,
    link: &Invitation,
    found: Standing<'_>,
) -> Result<bool, StoreError> {
    if found.user_id != link.created_by {
        return Ok(false);
    }
    trash::hold_deleted_containers(scope, &link.workspace_id).await?;
    let mut sql = scope.sql("SELECT role FROM workspace_members WHERE workspace_id = ");
    sql.bind(Id(&link.workspace_id))
        .push_bind(" AND user_id = ", Id(&link.created_by))
        .push_lock(scope.row_lock(
            LockRank::WorkspaceMembers,
            &format!("{}:{}", link.workspace_id, link.created_by),
            RowLock::Share,
        ));
    let role =
        match scope.fetch_optional(sql).await? {
            Some(row) => Some(row.text(0)?.parse::<WorkspaceRole>().map_err(|error| {
                StoreError::Corrupt {
                    column: "role",
                    reason: error.to_string(),
                }
            })?),
            None => None,
        };
    let member = match &link.container_id {
        Some(container_id) => find_member(scope, container_id, &link.created_by).await?,
        None => None,
    };
    let team_role = match &link.container_id {
        Some(container_id) => {
            crate::container_team_access::role_for(scope, container_id, &link.created_by).await?
        }
        None => None,
    };
    Ok(role == found.workspace_role
        && member.as_ref().map(|m| m.role) == found.member.map(|m| m.role)
        && team_role == found.team_role)
}

/// Starts the query for the live links of the scope's organization at `now`, as
/// [`push_live_but_for`] counts them, of makers whose account is in use
/// ([`push_maker_in_use`]); conditions follow with `AND`.
fn select_live(scope: &Scope<'_>, now: i64, replacing: Option<&str>) -> Result<Sql, StoreError> {
    let mut sql = scope.sql([
        "SELECT ",
        COLUMNS_OF_I,
        " FROM invitations AS i WHERE i.org_id = ",
    ]);
    sql.bind(scope.org()?);
    push_live_but_for(&mut sql, now, replacing);
    push_maker_in_use(&mut sql);
    Ok(sql)
}

/// Pushes the condition that the account of who made the link `i` is in use: a link
/// lets nobody in while its maker's account waits to be deleted, and does again once
/// the asking is taken back.
pub(crate) fn push_maker_in_use(sql: &mut Sql) {
    sql.push(
        " AND EXISTS (SELECT 1 FROM users AS maker WHERE maker.id = i.created_by \
         AND maker.deleted_at IS NULL)",
    );
}

/// The query for the links of the scope's organization that are listed at `now`: the
/// live ones, and a used one while a child of it nobody used is live, so that it can
/// be revoked with its children.
fn select_listed(scope: &Scope<'_>, now: i64) -> Result<Sql, StoreError> {
    let mut sql = scope.sql([
        "SELECT ",
        COLUMNS_OF_I,
        " FROM invitations AS i WHERE i.org_id = ",
    ]);
    sql.bind(scope.org()?)
        .push(" AND i.revoked_at IS NULL")
        .push_bind(" AND i.expires_at > ", Time(now))
        .push(" AND (i.max_uses IS NULL OR i.uses < i.max_uses OR EXISTS (SELECT 1 FROM invitations AS c WHERE c.parent_id = i.id AND c.org_id = i.org_id")
        .push(" AND c.revoked_at IS NULL")
        .push_bind(" AND c.expires_at > ", Time(now))
        .push(" AND c.uses = 0))");
    Ok(sql)
}

/// The query for the live link of the scope's organization with the token's digest.
fn select_live_by_token(
    scope: &Scope<'_>,
    token_hash: &str,
    now: i64,
    replacing: Option<&str>,
) -> Result<Sql, StoreError> {
    let mut sql = select_live(scope, now, replacing)?;
    sql.push_bind(" AND i.token_hash = ", token_hash);
    Ok(sql)
}

/// Pushes the conditions that the link `i` is live at `now`, as [`push_live`] does,
/// for the browser whose marker has the digest `replacing`: the use a registration
/// made from that browser took of the link does not count against it, since what the
/// browser does next replaces that registration and gives the use back.
pub(crate) fn push_live_but_for(sql: &mut Sql, now: i64, replacing: Option<&str>) {
    sql.push(" AND i.revoked_at IS NULL")
        .push_bind(" AND i.expires_at > ", Time(now))
        .push(" AND (i.max_uses IS NULL OR i.uses");
    if let Some(browser) = replacing {
        sql.push_bind(
            " - (SELECT count(*) FROM signups AS s WHERE s.invitation_id = i.id \
             AND s.invitation_org_id = i.org_id AND s.browser_hash = ",
            browser,
        )
        .push(")");
    }
    sql.push(" < i.max_uses)");
}

/// Pushes the conditions that the link `i` is live at `now`: not revoked, not ended,
/// and not used as often as it may be.
pub(crate) fn push_live(sql: &mut Sql, now: i64) {
    push_live_but_for(sql, now, None);
}

impl FromRow for Invitation {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let corrupt = |column: &'static str| {
            move |error: fvoci_model::UnknownRole| StoreError::Corrupt {
                column,
                reason: error.to_string(),
            }
        };
        let container_id = row.id(3)?;
        let container_role = row.text(4)?;
        let max_uses = row.int(8)?;
        Ok(Invitation {
            id: row.id(0)?,
            workspace_id: row.id(1)?,
            role: row.text(2)?.parse().map_err(corrupt("role"))?,
            container_id: (!container_id.is_empty()).then_some(container_id),
            container_role: if container_role.is_empty() {
                None
            } else {
                Some(container_role.parse().map_err(corrupt("container_role"))?)
            },
            created_by: row.id(5)?,
            created_at: row.time(6)?,
            expires_at: row.time(7)?,
            // No link may be used zero times: a column without a number is one without
            // such an end.
            max_uses: (max_uses > 0).then_some(max_uses),
            uses: row.int(9)?,
            parent_id: Some(row.id(10)?).filter(|id| !id.is_empty()),
            recipient: Some(row.text(11)?).filter(|recipient| !recipient.is_empty()),
            token: None,
        })
    }
}
