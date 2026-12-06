//! The sign-ins under way through an organization's provider, and what a login page
//! may show of an organization: looked up before a request names its organization.

use fvoci_model::{EmailDomain, LoginOrganization, is_id};

use crate::Store;
use crate::db::{Id, Time};
use crate::error::StoreError;
use crate::oidc_flows::{FLOW_COLUMNS, LoginFlow};

impl Store {
    /// Takes the sign-in under way whose `state` has the digest `state_hash`, if the
    /// browser that comes back with it has the digest `browser_hash` of the one that
    /// started it: it is removed, ended or not, so that it comes back once; whether it
    /// ended (`expires_at`) is the caller's to see. `None` if there is none of that
    /// browser; one of another browser stays. The sign-in names its organization: the
    /// request that comes back from the provider does not.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    #[expect(
        clippy::disallowed_methods,
        reason = "OIDC login flow lookup spans orgs"
    )]
    pub async fn take_oidc_login_flow(
        &self,
        state_hash: &str,
        browser_hash: &str,
    ) -> Result<Option<LoginFlow>, StoreError> {
        self.system()
            .with_write_conn(async |scope| {
                let mut sql = scope.sql("DELETE FROM oidc_login_flows WHERE state_hash = ");
                sql.bind(state_hash)
                    .push_bind(" AND browser_hash = ", browser_hash)
                    .push([" RETURNING ", FLOW_COLUMNS]);
                scope.first(sql).await
            })
            .await
    }

    /// The organization of the sign-in under way whose `state` has the digest
    /// `state_hash`, if there is one: for the login page a refused return goes back to.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    #[expect(clippy::disallowed_methods, reason = "OIDC flow org lookup spans orgs")]
    pub async fn oidc_login_flow_org(
        &self,
        state_hash: &str,
    ) -> Result<Option<String>, StoreError> {
        self.system()
            .with_conn(async |scope| {
                let mut sql = scope.sql("SELECT org_id FROM oidc_login_flows WHERE state_hash = ");
                sql.bind(state_hash);
                scope.first(sql).await
            })
            .await
    }

    /// Removes the sign-ins under way, of every organization, that ended before `now`,
    /// and says how many there were; and with them the sign-ins held that ended.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    #[expect(
        clippy::disallowed_methods,
        reason = "expired OIDC flow cleanup spans orgs"
    )]
    pub async fn delete_ended_oidc_login_flows(&self, now: i64) -> Result<u64, StoreError> {
        self.system()
            .transaction(async |scope| {
                let mut sql = scope.sql("DELETE FROM oidc_held_sign_ins WHERE expires_at <= ");
                sql.bind(Time(now));
                scope.execute(sql).await?;
                let mut sql = scope.sql("DELETE FROM oidc_login_flows WHERE expires_at <= ");
                sql.bind(Time(now));
                scope.execute(sql).await
            })
            .await
    }

    /// What a login page may show of an organization: the one with the identifier, or
    /// with none the only organization in use if there is one only. `None` if there is
    /// no such organization, it is not in use, or it is the system's. An account's own
    /// space is none of them: it has no login page and is not counted. Its name, and
    /// whether signing in through its provider is on.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    #[expect(clippy::disallowed_methods, reason = "login org discovery spans orgs")]
    pub async fn login_organization(
        &self,
        org_id: Option<&str>,
    ) -> Result<Option<LoginOrganization>, StoreError> {
        self.system()
            .with_conn(async |scope| {
                let mut sql = scope.sql(
                    "SELECT o.id, o.name, EXISTS (SELECT 1 FROM oidc_providers AS p \
                     WHERE p.org_id = o.id AND p.enabled = ",
                );
                sql.bind(true).push(
                    ") FROM organizations AS o WHERE o.deleted_at IS NULL AND o.is_system = false",
                );
                super::of_people(&mut sql, "o.kind");
                if let Some(org_id) = org_id {
                    sql.push_bind(" AND o.id = ", Id(org_id));
                }
                // Two rows tell that the organization is not the only one.
                sql.push(" ORDER BY o.created_at, o.id LIMIT 2");
                let rows = scope.fetch_all(sql).await?;
                let [row] = rows.as_slice() else {
                    return Ok(None);
                };
                Ok(Some(LoginOrganization {
                    id: row.id(0)?,
                    name: row.text(1)?,
                    oidc: row.bool(2)?,
                }))
            })
            .await
    }

    /// Resolves a normalized email domain to the active shared organization that holds a
    /// verified claim on `domain` and has an enabled OIDC provider.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    #[expect(clippy::disallowed_methods, reason = "SSO domain discovery spans orgs")]
    pub async fn login_organization_by_domain(
        &self,
        domain: &EmailDomain,
    ) -> Result<Option<LoginOrganization>, StoreError> {
        self.system()
            .with_conn(async |scope| {
                let mut sql = scope.sql(
                    "SELECT o.id, o.name, true FROM org_verified_domains AS d \
                     JOIN organizations AS o ON o.id = d.org_id \
                     JOIN oidc_providers AS p ON p.org_id = o.id AND p.enabled = ",
                );
                sql.bind(true)
                    .push_bind(" WHERE d.domain = ", domain.as_str())
                    .push(" AND d.verified_at IS NOT NULL")
                    .push(" AND o.deleted_at IS NULL AND o.is_system = false");
                super::of_people(&mut sql, "o.kind");
                sql.push(" LIMIT 1");
                let Some(row) = scope.fetch_optional(sql).await? else {
                    return Ok(None);
                };
                Ok(Some(LoginOrganization {
                    id: row.id(0)?,
                    name: row.text(1)?,
                    oidc: row.bool(2)?,
                }))
            })
            .await
    }

    /// Returns the identifier of the active organization currently holding a verified
    /// claim on `domain`, if any.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    #[expect(
        clippy::disallowed_methods,
        reason = "domain ownership check spans orgs"
    )]
    pub async fn verified_domain_owner(
        &self,
        domain: &EmailDomain,
    ) -> Result<Option<String>, StoreError> {
        self.system()
            .with_conn(async |scope| {
                let mut sql = scope.sql(
                    "SELECT d.org_id FROM org_verified_domains AS d \
                     JOIN organizations AS o ON o.id = d.org_id \
                     WHERE d.domain = ",
                );
                sql.bind(domain.as_str())
                    .push(" AND d.verified_at IS NOT NULL AND o.deleted_at IS NULL LIMIT 1");
                let Some(row) = scope.fetch_optional(sql).await? else {
                    return Ok(None);
                };
                row.id(0).map(Some)
            })
            .await
    }

    /// Releases (deletes) the verified-domain claim `domain_id` belonging to `org_id` on
    /// behalf of the platform operator under system context, recording `operator_audit`
    /// atomically in the same transaction when a claim is removed. Returns the released
    /// domain name, or `None` if no matching claim exists for `org_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    #[expect(
        clippy::disallowed_methods,
        reason = "operator domain release spans orgs under fvoci.system"
    )]
    pub async fn release_org_verified_domain_as_operator(
        &self,
        org_id: &str,
        domain_id: &str,
        operator_audit: Option<&crate::operator_compliance::NewOperatorAudit<'_>>,
    ) -> Result<Option<String>, StoreError> {
        if !is_id(org_id) || !is_id(domain_id) {
            return Ok(None);
        }
        self.system()
            .transaction(async |scope| {
                let mut sql = scope.sql("DELETE FROM org_verified_domains WHERE org_id = ");
                sql.bind(Id(org_id))
                    .push_bind(" AND id = ", Id(domain_id))
                    .push(" RETURNING domain");
                let Some(domain) = scope.first::<String>(sql).await? else {
                    return Ok(None);
                };
                if let Some(entry) = operator_audit {
                    crate::operator_compliance::record_operator_audit_in_tx(scope, entry).await?;
                }
                Ok(Some(domain))
            })
            .await
    }
}
