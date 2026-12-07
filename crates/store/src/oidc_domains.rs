//! Verified email domains claimed by shared organizations for OIDC SSO routing
//! (`org_verified_domains`).
//!
//! Every write holds the organization's row and checks administrator standing
//! (`org_admin::held_by_admin`). A partial unique index on
//! `(domain) WHERE verified_at IS NOT NULL` guarantees across all organizations that at
//! most one organization holds a verified claim on a domain at any time.

use fvoci_model::{EmailDomain, ORG_VERIFIED_DOMAINS_MAX, OrgVerifiedDomain, is_id};

use crate::Store;
use crate::db::{FromRow, Id, OptId, Row, Scope, Time};
use crate::error::StoreError;
use crate::org_admin;

/// Columns of `org_verified_domains` read by [`OrgVerifiedDomain::from_row`].
const DOMAIN_COLUMNS: &str = "id, domain, verification_token, verified_at, created_at";

/// Unique constraint preventing the same organization from claiming a domain twice.
const ORG_DOMAIN_CONSTRAINT: &str = "org_verified_domains_org_domain_key";

/// Partial unique index ensuring only one organization holds a verified claim on a domain.
const VERIFIED_DOMAIN_INDEX: &str = "org_verified_domains_verified_domain_key";

/// Outcome of claiming an email domain for an organization.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DomainClaimResult {
    /// Domain claim stored as pending verification.
    Claimed(OrgVerifiedDomain),
    /// This organization already has a claim (pending or verified) on this domain.
    AlreadyClaimedByOrg,
    /// The organization already holds [`ORG_VERIFIED_DOMAINS_MAX`] domain claims.
    TooMany,
}

/// Outcome of marking an organization's claimed domain as verified.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DomainVerifyResult {
    /// Domain is verified for this organization.
    Verified(OrgVerifiedDomain),
    /// No such domain claim belongs to this organization.
    NotFound,
    /// Another organization already holds a verified claim on this domain.
    ClaimedByAnotherOrg,
}

impl FromRow for OrgVerifiedDomain {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let raw_domain = row.text(1)?;
        let domain = EmailDomain::parse(&raw_domain).map_err(|error| StoreError::Corrupt {
            column: "domain",
            reason: error.to_string(),
        })?;
        let txt_record_name = domain.txt_record_name();
        Ok(Self {
            id: row.id(0)?,
            domain,
            verification_token: row.text(2)?,
            txt_record_name,
            verified_at: row.opt_time(3)?,
            created_at: row.time(4)?,
        })
    }
}

impl Store {
    /// Lists every domain claimed by the handle's organization, oldest first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names none, and
    /// [`StoreError::Database`] if the query fails.
    pub async fn org_verified_domains(&self) -> Result<Vec<OrgVerifiedDomain>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(["SELECT ", DOMAIN_COLUMNS, " FROM org_verified_domains"]);
            sql.push_bind(" WHERE org_id = ", scope.org()?)
                .push(" ORDER BY created_at, id");
            scope.all(sql).await
        })
        .await
    }

    /// Reads one domain claim of the handle's organization by identifier.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names none, and
    /// [`StoreError::Database`] if the query fails.
    pub async fn org_verified_domain(
        &self,
        domain_id: &str,
    ) -> Result<Option<OrgVerifiedDomain>, StoreError> {
        if !is_id(domain_id) {
            return Ok(None);
        }
        self.with_conn(async |scope| find_domain(scope, domain_id).await)
            .await
    }

    /// Claims `domain` as pending verification for the handle's organization on behalf
    /// of administrator `actor_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the actor no longer administers the
    /// organization, and [`StoreError::Database`] if a statement fails.
    pub async fn claim_org_domain(
        &self,
        id: &str,
        domain: &EmailDomain,
        verification_token: &str,
        actor_id: &str,
    ) -> Result<DomainClaimResult, StoreError> {
        let result = self
            .transaction(async |scope| {
                org_admin::held_by_admin(scope, actor_id).await?;
                crate::entitlements::require_sso_entitlement(scope).await?;
                let mut count_sql =
                    scope.sql("SELECT COUNT(*) FROM org_verified_domains WHERE org_id = ");
                count_sql.bind(scope.org()?);
                let count = scope
                    .fetch_optional(count_sql)
                    .await?
                    .map(|row| row.int(0))
                    .transpose()?
                    .unwrap_or(0);
                let limit = i64::try_from(ORG_VERIFIED_DOMAINS_MAX).unwrap_or(i64::MAX);
                if count >= limit {
                    return Ok(DomainClaimResult::TooMany);
                }
                let now = scope.now_millis();
                let mut sql = scope.sql(
                    "INSERT INTO org_verified_domains (id, org_id, domain, verification_token, \
                     created_by, created_at) SELECT ",
                );
                sql.bind(Id(id))
                    .push_bind(", o.id, ", domain.as_str())
                    .push_bind(", ", verification_token)
                    .push_bind(", ", OptId(actor_id))
                    .push_bind(", ", Time(now))
                    .push_bind(" FROM organizations AS o WHERE o.id = ", scope.org()?)
                    .push(
                        " AND o.kind = 'shared' AND o.is_system = false AND o.deleted_at IS NULL",
                    );
                if scope.execute(sql).await? == 0 {
                    return Err(StoreError::not_found("organization"));
                }
                let claimed = find_domain(scope, id)
                    .await?
                    .ok_or_else(|| StoreError::not_found("verified domain"))?;
                Ok(DomainClaimResult::Claimed(claimed))
            })
            .await;
        match result {
            Err(error) if is_unique_constraint(&error, ORG_DOMAIN_CONSTRAINT) => {
                Ok(DomainClaimResult::AlreadyClaimedByOrg)
            }
            other => other,
        }
    }

    /// Marks `domain_id` verified for the handle's organization on behalf of
    /// administrator `actor_id`. Enforces global uniqueness via the partial unique index
    /// across all organizations so a concurrent claim by another org never wins twice.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the actor no longer administers the
    /// organization, and [`StoreError::Database`] if a statement fails.
    pub async fn mark_org_domain_verified(
        &self,
        domain_id: &str,
        actor_id: &str,
    ) -> Result<DomainVerifyResult, StoreError> {
        if !is_id(domain_id) {
            return Ok(DomainVerifyResult::NotFound);
        }
        let result = self
            .transaction(async |scope| {
                org_admin::held_by_admin(scope, actor_id).await?;
                crate::entitlements::require_sso_entitlement(scope).await?;
                let now = scope.now_millis();
                let mut sql = scope.sql(
                    "UPDATE org_verified_domains \
                     SET verified_at = COALESCE(verified_at, ",
                );
                sql.bind(Time(now))
                    .push_bind("), verified_by = COALESCE(verified_by, ", OptId(actor_id))
                    .push_bind(") WHERE org_id = ", scope.org()?)
                    .push_bind(" AND id = ", Id(domain_id))
                    .push([" RETURNING ", DOMAIN_COLUMNS]);
                Ok(match scope.first::<OrgVerifiedDomain>(sql).await? {
                    Some(domain) => DomainVerifyResult::Verified(domain),
                    None => DomainVerifyResult::NotFound,
                })
            })
            .await;
        match result {
            Err(error) if is_unique_constraint(&error, VERIFIED_DOMAIN_INDEX) => {
                Ok(DomainVerifyResult::ClaimedByAnotherOrg)
            }
            other => other,
        }
    }

    /// Deletes the domain claim `domain_id` from the handle's organization on behalf of
    /// administrator `actor_id`. Returns whether a row was removed.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the actor no longer administers the
    /// organization, and [`StoreError::Database`] if a statement fails.
    pub async fn delete_org_verified_domain(
        &self,
        domain_id: &str,
        actor_id: &str,
    ) -> Result<bool, StoreError> {
        if !is_id(domain_id) {
            return Ok(false);
        }
        self.transaction(async |scope| {
            org_admin::held_by_admin(scope, actor_id).await?;
            let mut sql = scope.sql("DELETE FROM org_verified_domains WHERE org_id = ");
            sql.bind(scope.org()?)
                .push_bind(" AND id = ", Id(domain_id));
            Ok(scope.execute(sql).await? > 0)
        })
        .await
    }
}

/// Removes every domain claim of `org_id` when the organization is put out of use.
pub(crate) async fn delete_for_org(scope: &mut Scope<'_>, org_id: &str) -> Result<(), StoreError> {
    let mut sql = scope.sql("DELETE FROM org_verified_domains WHERE org_id = ");
    sql.bind(Id(org_id));
    scope.execute(sql).await?;
    Ok(())
}

/// Clears `created_by` and `verified_by` references to an account being erased.
pub(crate) async fn forget_actor(scope: &mut Scope<'_>, user_id: &str) -> Result<(), StoreError> {
    let mut sql =
        scope.sql("UPDATE org_verified_domains SET created_by = NULL WHERE created_by = ");
    sql.bind(Id(user_id));
    scope.execute(sql).await?;
    let mut sql =
        scope.sql("UPDATE org_verified_domains SET verified_by = NULL WHERE verified_by = ");
    sql.bind(Id(user_id));
    scope.execute(sql).await?;
    Ok(())
}

async fn find_domain(
    scope: &mut Scope<'_>,
    domain_id: &str,
) -> Result<Option<OrgVerifiedDomain>, StoreError> {
    let mut sql = scope.sql(["SELECT ", DOMAIN_COLUMNS, " FROM org_verified_domains"]);
    sql.push_bind(" WHERE org_id = ", scope.org()?)
        .push_bind(" AND id = ", Id(domain_id));
    scope.first(sql).await
}

fn is_unique_constraint(error: &StoreError, constraint: &str) -> bool {
    matches!(
        error,
        StoreError::Database(sqlx::Error::Database(db))
            if db.is_unique_violation() && db.constraint() == Some(constraint)
    )
}
