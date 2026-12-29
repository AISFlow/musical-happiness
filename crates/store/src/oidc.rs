//! Signing in through an organization's `OpenID Connect` provider: the provider, the
//! sign-ins under way, and who a provider vouches for.
//!
//! The provider and a sign-in that is started are the rows of the handle's organization
//! ([`Tenant::Org`](crate::Tenant::Org)). An identity, like the account it belongs to,
//! is nobody's. What is asked before the organization is known (which sign-in comes
//! back, which organization a login page is for) is in `directory.rs`; tying an
//! identity to an account and removing it, in `oidc_identities.rs`.

mod provider;

use fvoci_model::{InstanceRole, LoginOrigin, OrgRole, Session, User, WorkspaceRole};

use crate::Store;
use crate::accounts::{self, Which};
use crate::db::{FromRow, Id, LockRank, Row, RowLock, Scope};
use crate::error::StoreError;
use crate::oidc_identities::TiedTo;
use crate::sessions::{self};

/// The columns of a provider, in the order [`StoredProvider::from_row`] reads them.
const PROVIDER_COLUMNS: &str = "id, org_id, issuer, client_id, client_secret, auto_join, enabled, \
                                created_at, updated_at, sso_required, revision";

/// The provider of an organization, as it is stored.
#[derive(Clone, PartialEq, Eq)]
pub struct StoredProvider {
    /// The provider's identifier, which a session made through it names.
    pub id: String,
    /// The organization whose provider it is.
    pub org_id: String,
    /// The issuer, exactly as the provider names itself.
    pub issuer: String,
    /// The client identifier.
    pub client_id: String,
    /// The client secret as the server sealed it; empty for none. The store never
    /// sees the secret itself.
    pub sealed_client_secret: String,
    /// Whether somebody it vouches for who is no member becomes one by signing in.
    pub auto_join: bool,
    /// Whether signing in through it is on.
    pub enabled: bool,
    /// When it was first set, in milliseconds since the Unix epoch.
    pub created_at: i64,
    /// When it was last changed, in milliseconds since the Unix epoch.
    pub updated_at: i64,
    /// Whether what is the organization's opens only for a session made through it.
    pub sso_required: bool,
    /// Which state of what signing in through it takes (issuer, client, secret, and
    /// whether it is on): raised by every change of that, kept by the others. A
    /// session made through the provider keeps the revision it was made at, and
    /// proves this one only ([`Self::signs_in_like`]). The store's.
    pub revision: i64,
}

impl StoredProvider {
    /// Whether signing in through `other` takes the same as through this one: the same
    /// issuer, client and sealed secret, on or off alike. A change that keeps it keeps
    /// the revision; any other raises it. A secret given again is sealed anew and
    /// counts as another here; the server keeps the sealed one for a secret sent again
    /// as it is stored.
    #[must_use]
    pub fn signs_in_like(&self, other: &Self) -> bool {
        self.issuer == other.issuer
            && self.client_id == other.client_id
            && self.sealed_client_secret == other.sealed_client_secret
            && self.enabled == other.enabled
    }
}

impl std::fmt::Debug for StoredProvider {
    /// Leaves out the sealed secret.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredProvider")
            .field("id", &self.id)
            .field("org_id", &self.org_id)
            .field("issuer", &self.issuer)
            .field("client_id", &self.client_id)
            .field("auto_join", &self.auto_join)
            .field("enabled", &self.enabled)
            .field("sso_required", &self.sso_required)
            .field("revision", &self.revision)
            .finish_non_exhaustive()
    }
}

/// The identity a provider vouches for: who the subject is at the issuer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Identity<'a> {
    /// The issuer, exactly as in the ID token.
    pub issuer: &'a str,
    /// The subject, exactly as in the ID token.
    pub subject: &'a str,
}

impl Store {
    /// The account a provider vouches for under `identity`, if there is one somebody
    /// can sign in to: in use, or waiting to be deleted (`Store::account_by_id`). A
    /// deactivated account is none.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn user_of_identity(
        &self,
        identity: Identity<'_>,
    ) -> Result<Option<User>, StoreError> {
        Ok(match self.account_of_identity(identity).await? {
            TiedTo::Account(user) => Some(*user),
            TiedTo::Nobody | TiedTo::DeletedAccount => None,
        })
    }

    /// Whether the identity is an account's, whether the account is deleted or not.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn is_identity_known(&self, identity: Identity<'_>) -> Result<bool, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql("SELECT 1 FROM user_identities WHERE issuer = ");
            sql.bind(identity.issuer)
                .push_bind(" AND subject = ", identity.subject);
            scope.exists(sql).await
        })
        .await
    }

    /// Ends a sign-in through the provider `provider_id` of the handle's organization,
    /// at its `revision`, in one transaction: reads the provider again, and holds it on
    /// PostgreSQL, so that a provider switched off, removed, replaced, given another
    /// secret or closed to newcomers while the person was at the provider lets nobody
    /// in, and the session proves the revision it was signed in at; then makes or lets in the account,
    /// and stores `session` (for `account`'s user) under `token_digest`. Says whether
    /// the account joined the organization, or why nothing was stored.
    ///
    /// A new account ([`OidcAccount::New`]) is stored with no password (an empty
    /// hash, which no password matches) and no email address of its own:
    /// `provider_email`, the address the provider gave, is kept with the identity,
    /// unchecked, and holds no account's place.
    ///
    /// A registration by a link of the organization that waits for the address the
    /// provider vouches for is removed with the sign-in, new account or known: the
    /// provider's word stands for the mail's there, and no second account comes of
    /// the registration. The use it took of the link is given back. `user` is updated to what was stored:
    /// the current time as creation and modification time, not deleted, no
    /// administrator of the instance. It joins the organization and its default
    /// workspace. A known account ([`OidcAccount::Known`]) joins them if it has no
    /// place in the organization (a guest of one of its workspaces has one), as often
    /// as that is asked at once.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Conflict`] if another account has the new account's name
    /// in any letter case, the identity is another account's already, or
    /// ([`crate::Taken::Email`]) an account has the provider's address as its own by now;
    /// [`StoreError::NoOrganization`] if the handle names no organization; and
    /// [`StoreError::Database`] if a statement fails. Nothing is stored then.
    pub async fn finish_oidc_sign_in(
        &self,
        provider_id: &str,
        revision: i64,
        account: OidcAccount<'_>,
        session: &mut Session,
        token_digest: &str,
    ) -> Result<Result<bool, OidcRefusal>, StoreError> {
        self.transaction(async |scope| {
            // Before the account it lets in, as a token made through it and a trial of
            // its pending settings hold it ([`LockRank::Provider`]).
            let mut sql = scope.sql(
                "SELECT auto_join, issuer, org_id, revision FROM oidc_providers WHERE org_id = ",
            );
            sql.bind(scope.org()?)
                .push_bind(" AND id = ", Id(provider_id))
                .push_bind(" AND enabled = ", true)
                .push_bind(" AND revision = ", revision);
            sql.push_lock(scope.row_lock(LockRank::Provider, provider_id, RowLock::Share));
            let Some(row) = scope.fetch_optional(sql).await? else {
                return Ok(Err(OidcRefusal::ProviderGone));
            };
            let newcomers = if row.bool(0)? {
                Newcomers::Join
            } else {
                Newcomers::Refused
            };
            let origin = LoginOrigin {
                provider_id: provider_id.to_owned(),
                org_id: row.id(2)?,
                issuer: row.text(1)?,
                subject: account.identity().subject.to_owned(),
                revision: row.int(3)?,
            };
            let joined = match admit(scope, account, newcomers, session).await? {
                Ok(joined) => joined,
                Err(refusal) => return Ok(Err(refusal)),
            };
            session.login = Some(origin);
            sessions::insert_session(scope, session, token_digest).await?;
            Ok(Ok(joined))
        })
        .await
    }

    /// Whether the user is a member of the handle's organization.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names none, and
    /// [`StoreError::Database`] if the query fails.
    #[cfg(any(test, feature = "test-util"))]
    pub async fn is_organization_member(&self, user_id: &str) -> Result<bool, StoreError> {
        self.with_conn(async |scope| is_member(scope, user_id).await)
            .await
    }
}

/// Whether a provider lets somebody who has no place in the organization in, a member
/// of it from then on (`auto_join`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Newcomers {
    /// They join.
    Join,
    /// They are refused.
    Refused,
}

impl From<&StoredProvider> for Newcomers {
    fn from(provider: &StoredProvider) -> Self {
        if provider.auto_join {
            Self::Join
        } else {
            Self::Refused
        }
    }
}

/// Lets the account a sign-in through the provider ends in into the transaction's
/// organization: makes a new one, a member of it, or holds a known one, which joins
/// it if it has no place in it and `newcomers` lets it; and sets the user of
/// `session`. Says whether the account joined the organization, or why it is not let
/// in.
pub(crate) async fn admit(
    scope: &mut Scope<'_>,
    account: OidcAccount<'_>,
    newcomers: Newcomers,
    session: &mut Session,
) -> Result<Result<bool, OidcRefusal>, StoreError> {
    let auto_join = newcomers == Newcomers::Join;
    Ok(Ok(match account {
        OidcAccount::New {
            user,
            identity,
            provider_email,
        } => {
            if !auto_join {
                return Ok(Err(OidcRefusal::JoinClosed));
            }
            accounts::take_address_from_signup(scope, provider_email).await?;
            user.password_hash = String::new();
            user.email = String::new();
            let origin = crate::account_origin::Origin::Oidc;
            accounts::insert_account_from(scope, user, InstanceRole::User, origin, None).await?;
            // Tied at the account's own time, which no identity tied later has: how the
            // account's sources tell the identity that made it (`account_origin`).
            insert_identity(scope, identity, &user.id, provider_email, user.created_at).await?;
            join_as_member(scope, &user.id).await?;
            session.user_id.clone_from(&user.id);
            true
        }
        OidcAccount::Known {
            user_id,
            password_hash,
            identity,
            proved_email,
        } => {
            // Held, the account waits for an unlinking under way, which ends the
            // sessions of the identity: one made after it is refused here.
            let Some(signed_into) =
                sessions::hold_unchanged_account_for_provider(scope, user_id, password_hash)
                    .await?
            else {
                return Ok(Err(OidcRefusal::AccountChanged));
            };
            if !is_identity_of(scope, identity, user_id).await? {
                return Ok(Err(OidcRefusal::AccountChanged));
            }
            user_id.clone_into(&mut session.user_id);
            // A data subject whose processing is suspended may have zero organization
            // memberships and must still be able to sign in through a closed provider to
            // exercise statutory self-access and account deletion without mutating
            // memberships or discarding pending signups.
            if matches!(signed_into, sessions::SignedInto::Suspended) {
                return Ok(Ok(false));
            }
            // A guest of one of its workspaces is let in as they are, and joins
            // nothing: their board is what they have there.
            let has_place = has_place(scope, user_id).await?;
            if !has_place && !auto_join {
                return Ok(Err(OidcRefusal::JoinClosed));
            }
            // An account that waits to be deleted comes in only by a door open to it
            // (`JoinClosed` above still refuses a closed organization in which it has no
            // place), and once let in joins nothing and leaves any pending registration.
            if matches!(signed_into, sessions::SignedInto::Waiting) {
                return Ok(Ok(false));
            }
            // Let in: only now does a registration at the address go, its link held
            // before the account joins anything, as an acceptance holds it.
            if let Some(email) = proved_email {
                accounts::discard_signup_at(scope, email).await?;
            }
            !has_place && join_as_member(scope, user_id).await?
        }
    }))
}

/// The account a sign-in through a provider ends in.
#[derive(Debug)]
pub enum OidcAccount<'a> {
    /// The account of the identity, with the password hash it was read with: a
    /// password set, the account deleted, or the identity unlinked meanwhile stops the
    /// sign-in.
    Known {
        /// The account.
        user_id: &'a str,
        /// Its password hash as it was read: empty for an account without one.
        password_hash: &'a str,
        /// Who the provider vouches for, which must still be the account's.
        identity: Identity<'a>,
        /// The address the provider vouches for at this sign-in, if it does: a
        /// registration by a link of the organization that waits at it is removed.
        /// None for a trial of pending settings, which removes nothing.
        proved_email: Option<&'a str>,
    },
    /// A new account for the identity, with the address the provider gave.
    New {
        /// The account to store; updated to what was stored.
        user: &'a mut User,
        /// Who the provider vouches for.
        identity: Identity<'a>,
        /// The address the provider vouches for: the caller has seen that it reads as
        /// one and is not called unverified. Kept with the identity, and a
        /// registration by a link of the organization that waits at it is removed.
        provider_email: &'a str,
    },
}

impl OidcAccount<'_> {
    /// Who the provider vouches for.
    #[must_use]
    pub fn identity(&self) -> Identity<'_> {
        match self {
            Self::Known { identity, .. } | Self::New { identity, .. } => *identity,
        }
    }
}

/// Why a sign-in through a provider stored nothing at its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OidcRefusal {
    /// The provider is switched off, removed, another one, or given another secret,
    /// since the sign-in began.
    ProviderGone,
    /// The organization lets no newcomer in through its provider.
    JoinClosed,
    /// The account was deleted, given a password, or its identity unlinked, while
    /// signing in.
    AccountChanged,
    /// A trial of the pending settings vouched for somebody who is not the
    /// administrator who started it (an identity of another account, or one that is
    /// nobody's where the settings do not move the organization to its issuer), or
    /// that administrator administers the organization no more.
    NotTheTrier,
    /// A trial of pending settings of another issuer vouched for an identity tied to
    /// no account, and the session it was started from does not show that the trier
    /// signed in through the provider just now: nothing is tied.
    NotFresh,
}

/// Whether the identity is still the account's.
async fn is_identity_of(
    scope: &mut Scope<'_>,
    identity: Identity<'_>,
    user_id: &str,
) -> Result<bool, StoreError> {
    let mut sql = scope.sql("SELECT user_id FROM user_identities WHERE issuer = ");
    sql.bind(identity.issuer)
        .push_bind(" AND subject = ", identity.subject)
        .push_bind(" AND user_id = ", Id(user_id));
    scope.exists(sql).await
}

/// Makes `user_id` a member of the scope's organization and default workspace unless
/// already in the organization; returns whether the user newly joined.
async fn join_as_member(scope: &mut Scope<'_>, user_id: &str) -> Result<bool, StoreError> {
    if !accounts::join_organization(scope, user_id, OrgRole::Member).await? {
        return Ok(false);
    }
    let which = Which::DefaultWorkspace;
    accounts::join_workspace(scope, which, user_id, WorkspaceRole::Member).await?;
    Ok(true)
}

/// Whether `user_id` is a member of the transaction's organization or of a live workspace in it.
pub(crate) async fn has_place(scope: &mut Scope<'_>, user_id: &str) -> Result<bool, StoreError> {
    if is_member(scope, user_id).await? {
        return Ok(true);
    }
    let mut sql = scope.sql(
        "SELECT 1 FROM workspace_members AS wm JOIN workspaces AS t ON t.id = wm.workspace_id \
         WHERE t.deleted_at IS NULL AND t.org_id = ",
    );
    sql.bind(scope.org()?)
        .push_bind(" AND wm.user_id = ", Id(user_id));
    scope.exists(sql).await
}

async fn is_member(scope: &mut Scope<'_>, user_id: &str) -> Result<bool, StoreError> {
    let mut sql = scope.sql("SELECT 1 FROM organization_members WHERE org_id = ");
    sql.bind(scope.org()?)
        .push_bind(" AND user_id = ", Id(user_id));
    scope.exists(sql).await
}

pub(crate) use crate::oidc_identities::insert_identity;

pub use provider::Removal;
pub(crate) use provider::{
    hold_provider_of_organization, hold_provider_row, read_provider, record_provider_change,
    write_provider,
};

impl FromRow for StoredProvider {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        Ok(StoredProvider {
            id: row.id(0)?,
            org_id: row.id(1)?,
            issuer: row.text(2)?,
            client_id: row.text(3)?,
            sealed_client_secret: row.text(4)?,
            auto_join: row.bool(5)?,
            enabled: row.bool(6)?,
            created_at: row.time(7)?,
            updated_at: row.time(8)?,
            sso_required: row.bool(9)?,
            revision: row.int(10)?,
        })
    }
}
