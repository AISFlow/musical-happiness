//! How an account came to be (`users.origin`), and where its data came from
//! ([`CollectionSource`]), as PIPA Article 20 asks a server to tell its person.
//!
//! The origin is written once, in the transaction that stores the account, and read
//! with the identities its person tied at an organization's provider
//! (`user_identities.org_id`). Erasing the account forgets which organization it came
//! from and when (`account_erasure`).

use fvoci_model::{AccountOrigin, CollectionSource, ConsentSource};

use crate::db::{Id, OptId, OptTime, Scope};
use crate::error::StoreError;

/// The most identities of one account read for its sources: one per provider it signed
/// in through, so far fewer in practice.
const SOURCES_LIMIT: i64 = 1_000;

/// How an account is being made, for [`crate::accounts::insert_account_from`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Origin {
    /// Its person signs up.
    Direct,
    /// Its person accepts an invitation of the scope's organization made at
    /// `invited_at`, or confirms a registration begun through one.
    Invitation {
        /// When the invitation was made, in milliseconds since the Unix epoch.
        invited_at: i64,
    },
    /// Its person signs in for the first time through the provider of the scope's
    /// organization.
    Oidc,
}

impl Origin {
    /// The kind kept in `users.origin`.
    const fn kind(self) -> AccountOrigin {
        match self {
            Self::Direct => AccountOrigin::Direct,
            Self::Invitation { .. } => AccountOrigin::Invitation,
            Self::Oidc => AccountOrigin::Oidc,
        }
    }

    /// Where the consent given while the account is made was collected.
    pub(crate) const fn consent_source(self) -> ConsentSource {
        match self {
            Self::Invitation { .. } => ConsentSource::InviteAccept,
            Self::Direct | Self::Oidc => ConsentSource::Signup,
        }
    }
}

/// Writes down how the account `user_id`, stored by this transaction, came to be: a
/// direct one is what the row says already; any other names the scope's organization.
pub(crate) async fn record(
    scope: &mut Scope<'_>,
    user_id: &str,
    origin: Origin,
) -> Result<(), StoreError> {
    if origin == Origin::Direct {
        return Ok(());
    }
    let org_id = scope.org_id().unwrap_or_default();
    let invited_at = match origin {
        Origin::Invitation { invited_at } => Some(invited_at),
        Origin::Direct | Origin::Oidc => None,
    };
    let mut sql = scope.sql("UPDATE users SET origin = ");
    sql.bind(origin.kind().as_str())
        .push_bind(", origin_org_id = ", OptId(&org_id))
        .push_bind(", origin_at = ", OptTime(invited_at))
        .push_bind(" WHERE id = ", Id(user_id));
    scope.execute(sql).await?;
    Ok(())
}

/// Where the data of the account `user_id` came from, oldest first: how it was made,
/// and each identity tied to it at an organization's provider. An account a provider
/// made whose identity is no longer tied still names that provider's organization:
/// what the provider gave may be in the account still. Nothing for an account that is
/// not there.
pub(crate) async fn read_sources(
    scope: &mut Scope<'_>,
    user_id: &str,
) -> Result<Vec<CollectionSource>, StoreError> {
    let mut sql = scope.sql(
        "SELECT u.origin, u.created_at, u.origin_at, u.origin_org_id, o.name \
         FROM users AS u LEFT JOIN organizations AS o ON o.id = u.origin_org_id \
         WHERE u.erased_at IS NULL AND u.id = ",
    );
    sql.bind(Id(user_id));
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok(Vec::new());
    };
    let origin: AccountOrigin =
        row.text(0)?
            .parse()
            .map_err(
                |error: fvoci_model::ParseComplianceValueError| StoreError::Corrupt {
                    column: "users.origin",
                    reason: error.to_string(),
                },
            )?;
    let created_at = row.time(1)?;
    let origin_org_id = row.id(3)?;
    let origin_org = row.opt_text(4)?.filter(|name| !name.is_empty());
    let identities = read_identities(scope, user_id).await?;
    let mut sources = Vec::with_capacity(identities.len() + 1);
    match origin {
        AccountOrigin::Direct => sources.push(CollectionSource::direct(created_at)),
        AccountOrigin::Invitation => {
            let invited_at = row.opt_time(2)?.unwrap_or(created_at);
            sources.push(CollectionSource::invitation(origin_org, invited_at));
        }
        AccountOrigin::Oidc => {
            if !identities
                .iter()
                .any(|identity| identity.org_id == origin_org_id)
            {
                sources.push(CollectionSource::oidc(None, origin_org, created_at));
            }
        }
    }
    sources.extend(identities.into_iter().map(|identity| {
        CollectionSource::oidc(
            Some(identity.issuer),
            identity.organization,
            identity.tied_at,
        )
    }));
    sources.sort_by_key(|source| (source.first_at(), kind_order(source)));
    Ok(sources)
}

/// The order of the kinds among sources of one time: the account, then what came with
/// it.
const fn kind_order(source: &CollectionSource) -> u8 {
    match source {
        CollectionSource::Direct(_) => 0,
        CollectionSource::Invitation(_) => 1,
        CollectionSource::Oidc(_) => 2,
    }
}

/// An identity tied to the account, with the organization whose provider it is.
struct TiedIdentity {
    issuer: String,
    /// The organization's identifier, empty for an identity that names none.
    org_id: String,
    organization: Option<String>,
    tied_at: i64,
}

async fn read_identities(
    scope: &mut Scope<'_>,
    user_id: &str,
) -> Result<Vec<TiedIdentity>, StoreError> {
    let mut sql = scope.sql(
        "SELECT i.issuer, i.org_id, o.name, i.created_at FROM user_identities AS i \
         LEFT JOIN organizations AS o ON o.id = i.org_id WHERE i.user_id = ",
    );
    sql.bind(Id(user_id))
        .push_bind(" ORDER BY i.created_at, i.issuer LIMIT ", SOURCES_LIMIT);
    scope
        .fetch_all(sql)
        .await?
        .iter()
        .map(|row| {
            Ok(TiedIdentity {
                issuer: row.text(0)?,
                org_id: row.id(1)?,
                organization: row.opt_text(2)?.filter(|name| !name.is_empty()),
                tied_at: row.time(3)?,
            })
        })
        .collect()
}
