//! What is asked before the organization of a request is known, and what makes an
//! organization: which workspaces a user has, whose a workspace, a shared board or a
//! site is, which other users a user sees, what a user is in an organization, which
//! sign-in through a provider comes back, what a login page shows of an organization,
//! which organization the token of an invitation leads into, and whether an object of
//! the file storage is held, which is asked of every organization.
//!
//! Every function here runs one statement, or one short transaction, that reaches the rows of
//! every organization ([`Tenant::System`](crate::Tenant::System)) and is narrowed by what the
//! caller holds: a user's identifier, a read token, the places of objects. Nothing else of the
//! server asks across organizations on behalf of a request.

use std::collections::BTreeSet;

use fvoci_model::{ContainerKind, ContainerKinds, Workspace};
use subtle::ConstantTimeEq as _;

use crate::Store;
use crate::container_kinds;
use crate::db::{Id, Time};
use crate::entitlements::TrashCutoff;
use crate::error::StoreError;
use crate::loose_objects::LooseState;
use crate::uploads::{OPEN_SESSIONS_AT, OpenUploads, UploadUsage};
pub(crate) use sight::push_seen;
pub use sight::{Looking, Reach, Sight, WorkspaceAccess};

mod board_automations;
mod board_forms;
mod bootstrap;
mod every_organization;
mod public_sites;
mod session_taken;
mod sight;
mod sign_in;

pub use board_forms::OpenForm;
pub use bootstrap::{AccountTodayWorkspace, AccountTodayWorkspaces, BootstrapRead};
pub(crate) use bootstrap::{email_change_of_in, workspace_access_in};
pub(crate) use every_organization::{
    HeldOidcProviders, OpenedWall, close_wall, has_active_oidc_identity,
    hold_active_oidc_providers, is_the_instances_organization, of_people, oldest_organization,
    open_wall, org_kind, organizations_made_by, passkey_in_org_cooldown, space_of,
};
use every_organization::{create_organization, role};
pub use public_sites::OpenSite;
pub(crate) use session_taken::{HAS_PASSWORD, memberships_of, taken};
pub use session_taken::{Making, SessionTaken};

/// The organization that holds what the server ships with and is nobody's: the
/// built-in templates. The schema makes it, under this identifier.
pub const SYSTEM_ORG_ID: &str = "00000000-0000-7000-8000-00000000a000";

/// The workspace of the system organization, which the built-in templates are in.
pub const SYSTEM_WORKSPACE_ID: &str = "00000000-0000-7000-8000-00000000a001";

/// The condition every lookup here ends with: the workspace `t` and its organization
/// `o` are in use, and are not the system's, which is nobody's to work in.
pub(crate) const IN_USE: &str = " AND t.deleted_at IS NULL AND o.deleted_at IS NULL \
                      AND o.is_system = false AND t.is_system = false";

/// The condition that the organization `o`, if it is the space of an account, is of
/// one in use and not processing-suspended (PIPA Article 37).
const OWNER_IN_USE: &str = " AND NOT EXISTS (SELECT 1 FROM users AS owner \
                            WHERE owner.id = o.owner_id AND (owner.deleted_at IS NOT NULL OR owner.processing_suspended_at IS NOT NULL))";

impl Store {
    /// Makes an organization with the given name and its first workspace, which is its
    /// default one, and returns the organization's identifier. Nobody is a member of
    /// either yet.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidId`] if the workspace's identifier is not one, and
    /// [`StoreError::Database`] if a statement fails.
    #[expect(clippy::disallowed_methods, reason = "writes global org directory")]
    pub async fn create_organization(
        &self,
        name: &str,
        workspace: &Workspace,
    ) -> Result<String, StoreError> {
        self.system()
            .transaction(async |scope| create_organization(scope, name, workspace).await)
            .await
    }

    /// The instance's own organization: the oldest non-system organization in use that
    /// people work in together.
    /// This identifies the organization whose administrators follow instance roles;
    /// it does not select an organization for requests or create one.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    #[expect(clippy::disallowed_methods, reason = "instance org lookup spans orgs")]
    pub async fn instance_organization(&self) -> Result<Option<String>, StoreError> {
        self.system()
            .with_conn(async |scope| oldest_organization(scope).await)
            .await
    }

    /// Returns a pre-existing shared organization when the instance has not yet had its
    /// first user (`bootstrapped = false`), or `None` once bootstrapped or on a fresh
    /// multi-organization database.
    #[expect(clippy::disallowed_methods, reason = "bootstrap checks unclaimed org")]
    pub(crate) async fn unclaimed_instance_organization(
        &self,
    ) -> Result<Option<String>, StoreError> {
        self.system()
            .with_conn(async |scope| {
                let mut sql = scope.sql(
                    "SELECT o.id FROM organizations AS o \
                     JOIN instance AS i ON i.id = 1 \
                     WHERE i.bootstrapped = ",
                );
                sql.bind(false)
                    .push_bind(" AND o.is_system = ", false)
                    .push(" AND o.deleted_at IS NULL");
                of_people(&mut sql, "o.kind");
                sql.push(" ORDER BY o.created_at, o.id LIMIT 1");
                scope.first(sql).await
            })
            .await
    }

    /// The organization that is the space of the account `user_id`, in use or not;
    /// `None` for an account that has none. An account's space is the same one for as
    /// long as the account is there.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    #[expect(clippy::disallowed_methods, reason = "resolves personal space org")]
    pub(crate) async fn space_of(&self, user_id: &str) -> Result<Option<String>, StoreError> {
        self.system()
            .with_conn(async |scope| space_of(scope, user_id).await)
            .await
    }

    /// Reads the user, pending email change, workspaces, and settings in one consistent
    /// snapshot (`REPEATABLE READ READ ONLY`), skipping workspaces and settings while
    /// processing is suspended.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the user is absent, and [`StoreError::Database`]
    /// or [`StoreError::Corrupt`] if a read fails.
    #[expect(clippy::disallowed_methods, reason = "session bootstrap snapshot")]
    pub async fn session_bootstrap(
        &self,
        user_id: &str,
        making: Making<&str>,
        now: i64,
    ) -> Result<BootstrapRead, StoreError> {
        self.system()
            .read_snapshot(async |s| {
                bootstrap::read_bootstrap(s.scope(), user_id, making, now).await
            })
            .await
    }

    /// Reads user settings and workspaces with organization names in one connection checkout
    /// for account-wide `'Today'`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`] if a query fails.
    #[expect(
        clippy::disallowed_methods,
        reason = "lists today workspaces and settings"
    )]
    pub async fn account_today_workspaces(
        &self,
        user_id: &str,
        making: Making<&str>,
    ) -> Result<AccountTodayWorkspaces, StoreError> {
        self.system()
            .with_conn(async |s| bootstrap::read_account_today_workspaces(s, user_id, making).await)
            .await
    }

    /// What the user is in the workspace, and whose the workspace is; `None` if the
    /// user is no member of it, whether it exists or not. The user is the one of a
    /// session: whether the account is still in use is the session's to say.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails, and [`StoreError::Corrupt`]
    /// if a stored role is none.
    #[expect(clippy::disallowed_methods, reason = "resolves workspace org and role")]
    pub async fn resolve_workspace(
        &self,
        user_id: &str,
        workspace_id: &str,
    ) -> Result<Option<WorkspaceAccess>, StoreError> {
        self.system()
            .with_conn(async |scope| workspace_access_in(scope, user_id, workspace_id).await)
            .await
    }

    /// The board of a live block in the named workspace, for the holder of its read
    /// token. The lookup reaches across organizations but returns nothing without a
    /// valid public link to that board.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if either lookup fails.
    #[expect(clippy::disallowed_methods, reason = "resolves shared block via token")]
    pub async fn board_of_shared_block(
        &self,
        workspace_id: &str,
        block_id: &str,
        read_token: &str,
    ) -> Result<Option<String>, StoreError> {
        let container_id: Option<String> = self
            .system()
            .with_conn(async |scope| {
                let mut sql = scope.sql(
                    "SELECT bl.container_id FROM blocks AS bl JOIN containers AS b ON b.id = bl.container_id \
                 WHERE bl.id = ",
                );
                sql.bind(Id(block_id))
                    .push_bind(" AND b.workspace_id = ", Id(workspace_id))
                    .push(&scope.same_organization(&[("bl", "b")]));
                scope.first(sql).await
            })
            .await?;
        let Some(container_id) = container_id else {
            return Ok(None);
        };
        // The blocks a token follows are a board's: a wiki's token reads its pages only.
        let shared = self.shared_container(&container_id, read_token).await?;
        Ok(shared
            .filter(|shared| shared.kind == ContainerKind::Board)
            .map(|_| container_id))
    }

    /// The board or the wiki that is shared, for whoever holds its read token: its
    /// organization and its kind, which says what the token reads of it (a board's
    /// cards, a wiki's pages). `None` if it is not shared, is not there, or the token
    /// is not its own. Nothing of the system organization is shared, nothing of a
    /// workspace or an organization that was deleted, nothing of an organization
    /// that turned its public links off, and nothing of the space of an account that
    /// is out of use: one that waits to be deleted has its links closed meanwhile, and
    /// they open again if it takes the deletion back.
    ///
    /// The tokens are compared without showing through timing where they differ.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    #[expect(clippy::disallowed_methods, reason = "resolves shared container")]
    pub async fn shared_container(
        &self,
        container_id: &str,
        read_token: &str,
    ) -> Result<Option<SharedContainer>, StoreError> {
        self.system()
            .with_conn(async |scope| {
                let mut sql = scope.sql(
                    "SELECT t.org_id, s.token, b.kind, o.owner_id FROM public_links AS s \
                     JOIN containers AS b ON b.id = s.container_id \
                     JOIN workspaces AS t ON t.id = b.workspace_id \
                     JOIN organizations AS o ON o.id = t.org_id WHERE s.container_id = ",
                );
                sql.bind(Id(container_id))
                    .push_bind(" AND s.enabled = ", true)
                    .push_bind(" AND o.public_links = ", true)
                    .push(IN_USE)
                    .push(OWNER_IN_USE)
                    .push(&scope.same_organization(&[("s", "b"), ("b", "t")]));
                let Some(row) = scope.fetch_optional(sql).await? else {
                    return Ok(None);
                };
                let token = row.text(1)?;
                // A board that is not shared has no token; nothing matches that, not
                // even nothing.
                let held: bool = token.as_bytes().ct_eq(read_token.as_bytes()).into();
                if token.is_empty() || !held {
                    return Ok(None);
                }
                let kind = container_kinds::kind_from_text(&row.text(2)?)?;
                if !ContainerKinds::LINKED.holds(kind) {
                    return Ok(None);
                }
                Ok(Some(SharedContainer {
                    org_id: row.id(0)?,
                    kind,
                    owner_id: row.id(3)?,
                }))
            })
            .await
    }
}

/// A board or a wiki that a read token opens ([`Store::shared_container`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedContainer {
    /// The organization it is of, which it is read in.
    pub org_id: String,
    /// Which of the two it is.
    pub kind: ContainerKind,
    /// The account whose own space the organization is, whose going closes the link;
    /// empty for an organization that is no account's space.
    pub owner_id: String,
}

impl Store {
    /// The organization of the live link whose token has the digest `token_hash`, at
    /// `now`: one that is not revoked, has not ended and was not used as often as it
    /// may be, into a workspace and an organization in use. `None` for any other, and
    /// for no link at all: one read, the same whatever is wrong with a link. The use a
    /// registration made from the browser whose marker has the digest `replacing`
    /// took of the link does not count: what the browser does next replaces it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    #[expect(clippy::disallowed_methods, reason = "resolves org of live invitation")]
    pub async fn org_of_live_invitation(
        &self,
        token_hash: &str,
        now: i64,
        replacing: Option<&str>,
    ) -> Result<Option<String>, StoreError> {
        self.system()
            .with_conn(async |s| {
                every_organization::org_of_live_invitation(s, token_hash, now, replacing).await
            })
            .await
    }

    /// Returns the upload sessions open at `now`, all users' together and of every
    /// organization, as [`Store::upload_usage`] counts them for the server: a number
    /// of the whole server, for its metrics.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    #[expect(clippy::disallowed_methods, reason = "counts server open uploads")]
    pub async fn open_uploads(&self, now: i64) -> Result<OpenUploads, StoreError> {
        self.system()
            .with_conn(async |scope| {
                let mut sql = scope.sql([
                    "SELECT CAST(COUNT(*) AS BIGINT), CAST(COALESCE(SUM(size), 0) AS BIGINT)",
                    OPEN_SESSIONS_AT,
                ]);
                sql.bind(Time(now));
                let row = scope.fetch_optional(sql).await?.ok_or(StoreError::NoRows)?;
                Ok(OpenUploads {
                    sessions: row.int(0)?,
                    bytes: row.int(1)?,
                })
            })
            .await
    }

    /// Returns what the open upload sessions hold back at `now`: those that are not
    /// closed and have not ended. A session that was closed and is not thrown away yet,
    /// as after a crash, does not count.
    ///
    /// The limits these figures are for are the user's and the server's, not an
    /// organization's: the sessions of every organization are counted, the user's own
    /// by the user's identifier. Nothing of another's session is told but its size in
    /// the server's sum.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    #[expect(clippy::disallowed_methods, reason = "counts user upload usage")]
    pub async fn upload_usage(&self, user_id: &str, now: i64) -> Result<UploadUsage, StoreError> {
        self.system()
            .with_conn(async |scope| {
                let mut sql = scope.sql("SELECT CAST(COALESCE(SUM(CASE WHEN user_id = ");
                sql.bind(Id(user_id))
                .push(" THEN 1 ELSE 0 END), 0) AS BIGINT), CAST(COALESCE(SUM(CASE WHEN user_id = ")
                .bind(Id(user_id))
                .push(" THEN size ELSE 0 END), 0) AS BIGINT), CAST(COALESCE(SUM(size), 0) AS BIGINT)")
                .push(OPEN_SESSIONS_AT)
                .bind(Time(now));
                let row = scope.fetch_optional(sql).await?.ok_or(StoreError::NoRows)?;
                Ok(UploadUsage {
                    user_sessions: row.int(0)?,
                    user_bytes: row.int(1)?,
                    server_bytes: row.int(2)?,
                })
            })
            .await
    }

    /// The places among `paths` whose object something of any organization holds: a
    /// file's record, of a board or of a board in the trash, an object being written
    /// there, or an upload session that makes its file there, but for `except_upload`.
    /// Whatever a row says of its board or organization, an object it names is not
    /// removed under it: whether one may go is asked here, of every organization,
    /// before it is removed.
    ///
    /// A place is compared as it is spelled, which is the one way the storage takes
    /// ([`fvoci_model::is_storage_path`]). One among `paths` spelled otherwise is held:
    /// what another spelling would name is not known, and nothing is removed under it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a query fails.
    #[expect(clippy::disallowed_methods, reason = "checks held paths across orgs")]
    pub async fn held_objects(
        &self,
        paths: &[&str],
        except_upload: Option<&str>,
    ) -> Result<BTreeSet<String>, StoreError> {
        let (paths, unknown): (Vec<&str>, Vec<&str>) = paths
            .iter()
            .copied()
            .partition(|path| fvoci_model::is_storage_path(path));
        let held: BTreeSet<String> = unknown.into_iter().map(str::to_owned).collect();
        if paths.is_empty() {
            return Ok(held);
        }
        let mut held = held;
        self.system()
            .with_conn(async |scope| {
                let trashed_path = scope.json_element_text("f", "path");
                let trashed_files = scope.json_elements("d.files", "f");
                let mut sql = scope.sql("SELECT path FROM files WHERE path IN (");
                sql.bind_list(paths.iter().copied())
                    .push(") UNION SELECT ")
                    .push(&trashed_path)
                    .push(" FROM deleted_containers AS d, ")
                    .push(&trashed_files)
                    .push(" WHERE ")
                    .push(&trashed_path)
                    .push(" IN (")
                    .bind_list(paths.iter().copied())
                    .push(") UNION SELECT path FROM file_versions WHERE path IN (")
                    .bind_list(paths.iter().copied())
                    .push(") UNION SELECT path FROM loose_objects WHERE path IN (")
                    .bind_list(paths.iter().copied())
                    .push_bind(") AND state = ", LooseState::Writing.as_str())
                    .push(" UNION SELECT path FROM signed_uploads WHERE path IN (")
                    .bind_list(paths.iter().copied())
                    .push(") UNION SELECT path FROM uploads WHERE path IN (")
                    .bind_list(paths.iter().copied())
                    .push(")");
                if let Some(upload_id) = except_upload {
                    sql.push_bind(" AND id <> ", Id(upload_id));
                }
                for row in scope.fetch_all(sql).await? {
                    held.insert(row.text(0)?);
                }
                held.extend(crate::blobs::held_blob_paths(scope, &paths).await?);
                Ok(held)
            })
            .await
    }

    /// The workspaces of every organization that were put in the trash before
    /// `deleted_before`, by organization and identifier: what the housekeeping removes
    /// for good, each in its organization ([`Store::purge_workspace`]).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn workspaces_to_purge(
        &self,
        deleted_before: i64,
    ) -> Result<Vec<(String, String)>, StoreError> {
        self.workspaces_to_purge_with(TrashCutoff::Before(deleted_before))
            .await
    }

    /// As [`Store::workspaces_to_purge`], applying `default_retention_millis` when plans
    /// are off or each organization's resolved `trash_retention_days` at `now` when on.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn workspaces_to_purge_due(
        &self,
        now: i64,
        default_retention_millis: i64,
    ) -> Result<Vec<(String, String)>, StoreError> {
        let cutoff = TrashCutoff::observe(self, now, default_retention_millis).await?;
        self.workspaces_to_purge_with(cutoff).await
    }

    #[expect(clippy::disallowed_methods, reason = "lists trashed workspaces")]
    async fn workspaces_to_purge_with(
        &self,
        cutoff: TrashCutoff,
    ) -> Result<Vec<(String, String)>, StoreError> {
        self.system()
            .with_conn(async |s| every_organization::workspaces_to_purge_in(s, &cutoff).await)
            .await
    }
}
