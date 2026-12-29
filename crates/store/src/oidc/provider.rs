//! The provider of an organization as its administrator sets it: read, written with what
//! its change admits and ends, removed, and recorded in the organization's audit.

use std::time::Duration;

use fvoci_model::{AuditAction, new_id};

use super::{PROVIDER_COLUMNS, StoredProvider};
use crate::Store;
use crate::audit::{self, AuditActor, AuditEntry};
use crate::db::{FromRow, Id, LockRank, OrganizationHeld, RowLock, Scope, Time};
use crate::error::StoreError;
use crate::oidc_former::{self, Keeping};
use crate::sessions::{self, ProviderPut, SessionsEnded};

impl Store {
    /// The provider of the handle's organization, if it has one.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names none, and
    /// [`StoreError::Database`] if the query fails.
    pub async fn oidc_provider(&self) -> Result<Option<StoredProvider>, StoreError> {
        self.with_conn(async |scope| read_provider(scope).await)
            .await
    }

    /// Stores the provider of the handle's organization, in place of the one it has,
    /// and returns it as stored. A provider whose issuer and client stay keeps its
    /// identifier and the time it was first set; one with another issuer or client is
    /// another provider, under a new identifier, and the sign-ins under way through the
    /// one before end with it. `provider.id`, `org_id` and the times are the store's.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names none, and
    /// [`StoreError::Database`] if a statement fails.
    #[cfg(any(test, feature = "test-util"))]
    pub async fn put_oidc_provider(
        &self,
        provider: &StoredProvider,
    ) -> Result<StoredProvider, StoreError> {
        let put = self
            .put_provider(provider, AsRead::Whatever, Keeping::NOTHING)
            .await?
            .ok_or(StoreError::NoRows)?;
        Ok(put.provider)
    }

    /// Stores the provider of the handle's organization if it still matches `read`, and
    /// returns it with the sessions ended when the issuer changed (`None` if changed
    /// meanwhile). Same issuer and client keep their identifier and `created_at`; another
    /// issuer ends prior sessions and keeps the previous provider as former for
    /// `keep_former`. Each change gets a strictly later `updated_at`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::OverPlan`] if enabling SSO exceeds the organization's plan,
    /// [`StoreError::NoOrganization`] if the handle names none, and
    /// [`StoreError::Database`] if a statement fails.
    pub async fn put_oidc_provider_as_read(
        &self,
        provider: &StoredProvider,
        read: Option<&StoredProvider>,
        actor_id: &str,
        keep_former: Duration,
    ) -> Result<Option<ProviderPut>, StoreError> {
        let read = read.map(|read| (read.id.clone(), read.updated_at));
        let keeping = Keeping {
            time: keep_former,
            actor_id: Some(actor_id),
        };
        self.put_provider(provider, AsRead::Was(read), keeping)
            .await
    }

    async fn put_provider(
        &self,
        provider: &StoredProvider,
        as_read: AsRead,
        keeping: Keeping<'_>,
    ) -> Result<Option<ProviderPut>, StoreError> {
        self.transaction(async |scope| {
            let held = hold_provider_of_organization(scope).await?;
            let before = read_provider(scope).await?;
            let there = before
                .as_ref()
                .map(|before| (before.id.clone(), before.updated_at));
            if let AsRead::Was(read) = &as_read
                && there != *read
            {
                return Ok(None);
            }
            if let Some(existing) = before.as_ref() {
                hold_provider_row(scope, &existing.id).await?;
            }
            if provider.sso_required && !before.as_ref().is_some_and(|b| b.sso_required) {
                crate::entitlements::require_sso_entitlement(scope).await?;
            }
            let written = write_provider(scope, held, before.as_ref(), provider, keeping).await?;
            if let Some(actor_id) = keeping.actor_id {
                record_provider_change(scope, actor_id, before.as_ref(), &written.provider).await?;
                if written.dropped_pending {
                    let entry = AuditEntry::new(
                        "",
                        actor_id,
                        AuditAction::OidcProviderPendingDiscarded,
                        &written.provider.org_id,
                    );
                    audit::record_entry(scope, &entry).await?;
                }
            }
            Ok(Some(ProviderPut {
                provider: written.provider,
                ended: written.ended,
            }))
        })
        .await
    }

    /// Removes the provider, in-flight sign-ins, former provider, and matching sessions/tokens
    /// unless `sso_required` is set (which stays until released). Runs in one transaction
    /// holding the provider so removal serializes with enforcement switches.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names none, and
    /// [`StoreError::Database`] if a statement fails.
    pub async fn delete_oidc_provider(&self, actor_id: &str) -> Result<Removal, StoreError> {
        self.transaction(async |scope| {
            hold_provider_of_organization(scope).await?;
            let provider = match read_provider(scope).await? {
                None => return Ok(Removal::NoneThere),
                Some(provider) if provider.sso_required => return Ok(Removal::Enforced),
                Some(provider) => provider,
            };
            hold_provider_row(scope, &provider.id).await?;
            let mut sql = scope.sql("DELETE FROM oidc_providers WHERE org_id = ");
            sql.bind(Id(&provider.org_id));
            scope.execute(sql).await?;
            let ended =
                sessions::end_sessions_of_origin(scope, &provider.org_id, &provider.issuer).await?;
            crate::api_tokens::follow_provider(scope, Some(&provider), None).await?;
            crate::dav::follow_provider(scope, Some(&provider), None).await?;
            oidc_former::give_way(scope, Some(actor_id)).await?;
            let entry = AuditEntry::new(
                "",
                actor_id,
                AuditAction::OidcProviderRemoved,
                &provider.org_id,
            );
            audit::record_entry(scope, &entry).await?;
            Ok(Removal::Removed { provider, ended })
        })
        .await
    }

    /// Releases the handle's organization from taking only sessions made through its
    /// provider, on the word of whoever runs the server (the administration socket),
    /// whatever the provider is: the way out when nobody gets in through it. It is
    /// recorded as the server operator's; nothing that a person asks for calls it.
    /// Returns the provider as it is then if this released it, `None` if there was
    /// nothing to release. `operator_audit`, if given, is committed into
    /// `operator_audit_log` in the same transaction (also when `sso_required` was
    /// already `false`).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names none, and
    /// [`StoreError::Database`] if a statement fails.
    pub async fn release_sso_by_operator(
        &self,
        operator_audit: Option<&crate::operator_compliance::NewOperatorAudit<'_>>,
    ) -> Result<Option<StoredProvider>, StoreError> {
        self.transaction(async |scope| {
            hold_provider_of_organization(scope).await?;
            let mut sql = scope.sql("SELECT updated_at FROM oidc_providers WHERE org_id = ");
            sql.bind(scope.org()?)
                .push_bind(" AND sso_required = ", true);
            let Some(row) = scope.fetch_optional(sql).await? else {
                if let Some(entry) = operator_audit {
                    crate::operator_compliance::record_operator_audit_in_tx(scope, entry).await?;
                }
                return Ok(None);
            };
            // Another state of the provider, with a later time, as every change is.
            let now = scope.now_millis().max(row.time(0)?.saturating_add(1));
            let mut sql = scope.sql("UPDATE oidc_providers SET sso_required = ");
            sql.bind(false)
                .push_bind(", updated_at = ", Time(now))
                .push_bind(" WHERE org_id = ", scope.org()?)
                .push([" RETURNING ", PROVIDER_COLUMNS]);
            let row = scope.fetch_optional(sql).await?.ok_or(StoreError::NoRows)?;
            let stored = StoredProvider::from_row(&row)?;
            let entry = AuditEntry::by(
                &AuditActor::ServerOperator,
                "",
                AuditAction::SsoReleased,
                &stored.org_id,
            );
            audit::record_entry(scope, &entry).await?;
            if let Some(entry) = operator_audit {
                crate::operator_compliance::record_operator_audit_in_tx(scope, entry).await?;
            }
            Ok(Some(stored))
        })
        .await
    }
}

/// Holds the provider of the transaction's organization, there or not, until the
/// transaction ends: changes and removals of it are one after the other. The
/// organization's row is held (no key of it changes, so its references are not held
/// up).
pub(crate) async fn hold_provider_of_organization<'c>(
    scope: &mut Scope<'c>,
) -> Result<OrganizationHeld<'c>, StoreError> {
    let org_key = scope.org_id().unwrap_or_default();
    let mut sql = scope.sql("SELECT 1 FROM organizations WHERE id = ");
    sql.bind(scope.org()?);
    scope
        .hold(LockRank::Organization, &org_key, sql, RowLock::NoKeyUpdate)
        .await?;
    Ok(OrganizationHeld::new())
}

/// Holds the row of the provider `provider_id` against its sign-ins and tokens, which
/// hold it for share, and its other writers, until the transaction ends
/// ([`LockRank::Provider`]). A trial of pending settings, which writes the provider and
/// holds the account of its trier, holds the provider first, as a sign-in and a token
/// through it hold it before their account: the other way round, a trial and a token
/// would wait for each other.
pub(crate) async fn hold_provider_row(
    scope: &mut Scope<'_>,
    provider_id: &str,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("SELECT 1 FROM oidc_providers WHERE id = ");
    sql.bind(Id(provider_id));
    scope
        .hold(LockRank::Provider, provider_id, sql, RowLock::Update)
        .await?;
    Ok(())
}

/// The provider of the transaction's organization, as it is stored, if it has one.
pub(crate) async fn read_provider(
    scope: &mut Scope<'_>,
) -> Result<Option<StoredProvider>, StoreError> {
    let mut sql = scope.sql([
        "SELECT ",
        PROVIDER_COLUMNS,
        " FROM oidc_providers WHERE org_id = ",
    ]);
    sql.bind(scope.org()?);
    scope.first(sql).await
}

/// A provider as [`write_provider`] stored it.
pub(crate) struct Written {
    /// The provider as stored.
    pub(crate) provider: StoredProvider,
    /// Whether pending settings of the provider were thrown away with the change.
    pub(crate) dropped_pending: bool,
    /// Sessions ended when the issuer changed.
    pub(crate) ended: SessionsEnded,
}

/// Stores `provider` as the transaction's organization's, in place of `before`, under
/// `held`. A provider whose issuer and client stay keeps its identifier and the time it was
/// first set; one with another issuer or client is another provider, under a new
/// identifier, and the sign-ins under way through the one before end with it; with
/// another issuer, so do the sessions made through a provider of the organization
/// under the issuer before, and the provider before is kept as the former one as
/// `keeping` says (`oidc_former.rs`). A change of what signing in takes raises the
/// revision and throws away the pending settings, which were saved against what
/// signing in took.
pub(crate) async fn write_provider<'c>(
    scope: &mut Scope<'c>,
    held: OrganizationHeld<'c>,
    before: Option<&StoredProvider>,
    provider: &StoredProvider,
    keeping: Keeping<'_>,
) -> Result<Written, StoreError> {
    // Later than the change before, also within one millisecond or when the clock went
    // back: no two states of one provider have one time.
    let base_now = scope.now_millis();
    let now = before.map_or(base_now, |before| {
        base_now.max(before.updated_at.saturating_add(1))
    });
    let signs_in_alike = before.is_some_and(|before| before.signs_in_like(provider));
    // Raised across a replacement too: no session of the one before names it.
    let revision = match before {
        None => 1,
        Some(before) if signs_in_alike => before.revision,
        Some(before) => before.revision.saturating_add(1),
    };
    let dropped_pending = before.is_some() && !signs_in_alike && {
        let mut sql = scope.sql("DELETE FROM oidc_pending_providers WHERE org_id = ");
        sql.bind(scope.org()?);
        scope.execute(sql).await? > 0
    };
    let mut sql = scope.sql("DELETE FROM oidc_providers WHERE org_id = ");
    sql.bind(scope.org()?)
        .push_bind(" AND (issuer <> ", &provider.issuer)
        .push_bind(" OR client_id <> ", &provider.client_id)
        .push(")");
    scope.execute(sql).await?;
    let mut sql = scope.sql([
        "INSERT INTO oidc_providers (",
        PROVIDER_COLUMNS,
        ") VALUES (",
    ]);
    sql.bind(Id(&new_id()))
        .push_bind(", ", scope.org()?)
        .push_bind(", ", &provider.issuer)
        .push_bind(", ", &provider.client_id)
        .push_bind(", ", &provider.sealed_client_secret)
        .push_bind(", ", provider.auto_join)
        .push_bind(", ", provider.enabled)
        .push_bind(", ", Time(now))
        .push_bind(", ", Time(now))
        .push_bind(", ", provider.sso_required)
        .push_bind(", ", revision)
        .push(
            ") ON CONFLICT (org_id) DO UPDATE SET \
             issuer = excluded.issuer, client_id = excluded.client_id, \
             client_secret = excluded.client_secret, \
             auto_join = excluded.auto_join, enabled = excluded.enabled, \
             updated_at = excluded.updated_at, sso_required = excluded.sso_required, \
             revision = excluded.revision",
        )
        .push([" RETURNING ", PROVIDER_COLUMNS]);
    let row = scope.fetch_optional(sql).await?.ok_or(StoreError::NoRows)?;
    let stored = StoredProvider::from_row(&row)?;
    if !before.is_some_and(|b| b.sso_required) && stored.sso_required {
        let mut lock_copy = scope.sql("UPDATE organizations SET allow_copy_out = ");
        lock_copy
            .bind(false)
            .push_bind(" WHERE id = ", scope.org()?)
            .push_bind(" AND allow_copy_out = ", true);
        scope.execute(lock_copy).await?;
    }
    let ended = if let Some(before) = before
        && before.issuer != stored.issuer
    {
        let ended = sessions::end_sessions_of_origin(scope, &before.org_id, &before.issuer).await?;
        oidc_former::keep_after_move(scope, held, before, keeping).await?;
        ended
    } else {
        SessionsEnded::none()
    };
    // After the sessions: any in-flight token commits first, then goes with the rest.
    crate::api_tokens::follow_provider(scope, before, Some(&stored)).await?;
    crate::dav::follow_provider(scope, before, Some(&stored)).await?;
    Ok(Written {
        provider: stored,
        dropped_pending,
        ended,
    })
}

/// What came of removing the provider of an organization.
#[derive(Debug, PartialEq, Eq)]
pub enum Removal {
    /// It is removed, and the sessions made through a provider of the organization
    /// under its issuer ended with it.
    Removed {
        /// The provider as it was.
        provider: StoredProvider,
        /// Sessions ended with the provider.
        ended: SessionsEnded,
    },
    /// The organization had none.
    NoneThere,
    /// It stays: the organization takes only sessions made through it.
    Enforced,
}

/// Records what this save changed from `before`, in the transaction that stores it:
/// the provider's settings, and the switch of enforcement, each when it changed. A
/// save that changes nothing records nothing.
pub(crate) async fn record_provider_change(
    scope: &mut Scope<'_>,
    actor_id: &str,
    before: Option<&StoredProvider>,
    stored: &StoredProvider,
) -> Result<(), StoreError> {
    let configured = before.is_none_or(|before| {
        (
            &before.issuer,
            &before.client_id,
            &before.sealed_client_secret,
            before.auto_join,
            before.enabled,
        ) != (
            &stored.issuer,
            &stored.client_id,
            &stored.sealed_client_secret,
            stored.auto_join,
            stored.enabled,
        )
    });
    let was_required = before.is_some_and(|before| before.sso_required);
    let enforcement = match (was_required, stored.sso_required) {
        (false, true) => Some(AuditAction::SsoRequired),
        (true, false) => Some(AuditAction::SsoReleased),
        _ => None,
    };
    let actions = configured
        .then_some(AuditAction::OidcProviderConfigured)
        .into_iter()
        .chain(enforcement);
    for action in actions {
        let entry = AuditEntry::new("", actor_id, action, &stored.org_id);
        audit::record_entry(scope, &entry).await?;
    }
    Ok(())
}

/// What a provider that is replaced must still be.
#[derive(Debug, Clone)]
enum AsRead {
    /// Anything: only for the tests, which set a provider without reading it first.
    #[cfg(any(test, feature = "test-util"))]
    Whatever,
    /// The provider of this identifier, last changed at this time; or none for `None`.
    Was(Option<(String, i64)>),
}
