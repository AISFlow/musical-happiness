//! The webhook endpoints of an organization, as its administrators register and change
//! them (`webhook_endpoints`), through the handle of that organization.
//!
//! Every change holds the organization's row and asks again that its maker administers
//! the organization ([`org_admin::held_by_admin`]): one who stopped being an
//! administrator meanwhile changes nothing, and two registrations do not both find
//! room for the last endpoint. The signing secret is stored as the server sealed it,
//! and read only by the drain ([`crate::webhook_deliveries`]); a rotation keeps the one
//! it replaces, which signs beside it for a day.
//!
//! An endpoint turned off, by an administrator or for its failures, has the rows still
//! to be posted to it due at no time (`due_at` NULL), out of the drain's index, but for
//! those whose post is under way, which settle as they go; turned on again, they are
//! due at once.

mod rows;

use fvoci_model::{
    WEBHOOK_ENDPOINTS_PER_ORG, WebhookEndpoint, WebhookEventType, WebhookPayloadFormat,
};

use self::rows::{events_param, find, mutates_delivery, park_deliveries};
pub(crate) use self::rows::{payload_format, turn_off_failing};
use crate::Store;
use crate::db::{Id, LockRank, OptId, RowLock, Time};
use crate::error::StoreError;
use crate::org_admin;
use crate::org_deletion::policy::{PasskeyStepUpFailure, verify_org_passkey_step_up_in_tx};

/// The columns of an endpoint as [`WebhookEndpoint::from_row`] reads them.
pub(crate) const ENDPOINT_COLUMNS: &str = "id, workspace_id, url, description, events, \
     payload_format, enabled, disabled_reason, failures, created_by, created_at, updated_at, \
     secret_rotated_at";

/// An endpoint to register.
#[derive(Debug, Clone, Copy)]
pub struct NewEndpointRow<'a> {
    /// Its identifier, which its secret was sealed for.
    pub id: &'a str,
    /// The workspace it hears of; `None` for the whole organization.
    pub workspace_id: Option<&'a str>,
    /// Where to post.
    pub url: &'a str,
    /// What it is for.
    pub description: &'a str,
    /// What it hears of.
    pub events: &'a [WebhookEventType],
    /// How deliveries to this endpoint are formatted.
    pub payload_format: WebhookPayloadFormat,
    /// Its signing secret, sealed.
    pub secret_sealed: &'a str,
}

/// A change of an endpoint: `None` keeps what is there.
#[derive(Debug, Clone, Copy, Default)]
pub struct EndpointChange<'a> {
    /// A new address.
    pub url: Option<&'a str>,
    /// A new description.
    pub description: Option<&'a str>,
    /// What it hears of from now on.
    pub events: Option<&'a [WebhookEventType]>,
    /// A new payload format preset.
    pub payload_format: Option<WebhookPayloadFormat>,
    /// Turned on (forgetting its failures) or off.
    pub enabled: Option<bool>,
    /// A new sealed secret; the one it replaces signs beside it for a day.
    pub secret_sealed: Option<&'a str>,
}

/// What came of registering an endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EndpointMade {
    /// It is registered, so.
    Made(WebhookEndpoint),
    /// The organization has as many as it may ([`WEBHOOK_ENDPOINTS_PER_ORG`]).
    TooMany,
    /// The workspace is none of the organization's in use.
    NoSuchWorkspace,
    /// The organization requires a mature passkey step-up that the session does not hold.
    PasskeyStepUpRequired(PasskeyStepUpFailure),
}

/// What came of changing an endpoint in a session-verified transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EndpointChanged {
    /// Endpoint updated as requested.
    Changed(WebhookEndpoint),
    /// No such endpoint in this organization.
    NotFound,
    /// The organization requires a mature passkey step-up that the session does not hold.
    PasskeyStepUpRequired(PasskeyStepUpFailure),
}

/// What came of deleting an endpoint in a session-verified transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndpointDeleted {
    /// Endpoint was deleted.
    Deleted,
    /// No such endpoint in this organization.
    NotFound,
    /// The organization requires a mature passkey step-up that the session does not hold.
    PasskeyStepUpRequired(PasskeyStepUpFailure),
}

impl Store {
    /// The endpoints of the handle's organization, the oldest first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn webhook_endpoints(&self) -> Result<Vec<WebhookEndpoint>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(["SELECT ", ENDPOINT_COLUMNS, " FROM webhook_endpoints"]);
            sql.push_bind(" WHERE org_id = ", scope.org()?)
                .push(" ORDER BY created_at, id");
            scope.all(sql).await
        })
        .await
    }

    /// The endpoint `endpoint_id` of the handle's organization.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn webhook_endpoint(
        &self,
        endpoint_id: &str,
    ) -> Result<Option<WebhookEndpoint>, StoreError> {
        self.with_conn(async |scope| find(scope, endpoint_id).await)
            .await
    }

    /// Test-only helper mirroring [`Store::create_webhook_endpoint_for_session`] without
    /// session passkey step-up re-verification.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the actor administers the organization no
    /// more, [`StoreError::OverPlan`] if the plan disallows org webhooks, and
    /// [`StoreError::Database`] if a statement fails.
    #[cfg(any(test, feature = "test-util"))]
    pub async fn create_webhook_endpoint(
        &self,
        new: NewEndpointRow<'_>,
        actor_id: &str,
    ) -> Result<EndpointMade, StoreError> {
        self.create_webhook_endpoint_inner(new, actor_id, None)
            .await
    }

    /// Registers an endpoint of the handle's organization as its administrator `actor_id`,
    /// re-verifying the organization's live `require_passkey` policy against `session_id`
    /// under the org lock.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`], [`StoreError::OverPlan`], or [`StoreError::Database`].
    pub async fn create_webhook_endpoint_for_session(
        &self,
        new: NewEndpointRow<'_>,
        actor_id: &str,
        session_id: &str,
    ) -> Result<EndpointMade, StoreError> {
        self.create_webhook_endpoint_inner(new, actor_id, Some(session_id))
            .await
    }

    async fn create_webhook_endpoint_inner(
        &self,
        new: NewEndpointRow<'_>,
        actor_id: &str,
        session_id: Option<&str>,
    ) -> Result<EndpointMade, StoreError> {
        self.transaction(async |scope| {
            let (_, held) = org_admin::held_by_admin(scope, actor_id).await?;
            // Hold `users(actor_id)` before `Session` so the `created_by` FK `FOR KEY SHARE`
            // follows `Organization -> Users -> Session -> OrgPlan` and cannot deadlock with
            // concurrent passkey removal (`Users (FOR UPDATE) -> Session`).
            let mut lock_user = scope.sql("SELECT 1 FROM users WHERE id = ");
            lock_user.bind(Id(actor_id));
            scope
                .hold(LockRank::Users, actor_id, lock_user, RowLock::KeyShare)
                .await?;
            if let Some(session_id) = session_id
                && let Err(failure) =
                    verify_org_passkey_step_up_in_tx(scope, held, actor_id, session_id).await?
            {
                return Ok(EndpointMade::PasskeyStepUpRequired(failure));
            }
            crate::entitlements::room_for_webhook(scope).await?;
            let mut sql = scope.sql("SELECT COUNT(*) FROM webhook_endpoints WHERE org_id = ");
            sql.bind(scope.org()?);
            let count = scope.fetch_optional(sql).await?.map(|row| row.int(0));
            let limit = i64::try_from(WEBHOOK_ENDPOINTS_PER_ORG).unwrap_or(i64::MAX);
            if count.transpose()?.unwrap_or(0) >= limit {
                return Ok(EndpointMade::TooMany);
            }
            let now = scope.now_millis();
            let mut sql = scope.sql(
                "INSERT INTO webhook_endpoints (id, org_id, workspace_id, url, description, \
                 events, payload_format, secret_sealed, created_by, created_at, updated_at, \
                 secret_rotated_at) SELECT ",
            );
            sql.bind(Id(new.id))
                .push_bind(", o.id, ", OptId(new.workspace_id.unwrap_or_default()))
                .push_bind(", ", new.url)
                .push_bind(", ", new.description)
                .push_bind(", ", events_param(new.events)?)
                .push_bind(", ", new.payload_format.as_str())
                .push_bind(", ", new.secret_sealed)
                .push_bind(", ", OptId(actor_id))
                .push_bind(", ", Time(now))
                .push_bind(", ", Time(now))
                .push_bind(", ", Time(now))
                .push_bind(" FROM organizations AS o WHERE o.id = ", scope.org()?);
            if let Some(workspace_id) = new.workspace_id {
                sql.push(
                    " AND EXISTS (SELECT 1 FROM workspaces AS w WHERE w.org_id = o.id \
                     AND w.deleted_at IS NULL AND w.id = ",
                )
                .bind(Id(workspace_id))
                .push(")");
            }
            if scope.execute(sql).await? == 0 {
                return Ok(EndpointMade::NoSuchWorkspace);
            }
            let made = find(scope, new.id).await?;
            made.map(EndpointMade::Made)
                .ok_or_else(|| StoreError::not_found("webhook endpoint"))
        })
        .await
    }

    /// Test-only helper mirroring [`Store::change_webhook_endpoint_for_session`] without
    /// session passkey step-up re-verification.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the actor administers the organization no
    /// more, [`StoreError::OverPlan`] if the plan disallows enabling or updating an
    /// active endpoint, and [`StoreError::Database`] if a statement fails.
    #[cfg(any(test, feature = "test-util"))]
    pub async fn change_webhook_endpoint(
        &self,
        endpoint_id: &str,
        change: EndpointChange<'_>,
        actor_id: &str,
    ) -> Result<Option<WebhookEndpoint>, StoreError> {
        match self
            .change_webhook_endpoint_inner(endpoint_id, change, actor_id, None)
            .await?
        {
            EndpointChanged::Changed(endpoint) => Ok(Some(endpoint)),
            EndpointChanged::NotFound | EndpointChanged::PasskeyStepUpRequired(_) => Ok(None),
        }
    }

    /// Changes the endpoint `endpoint_id` as `change` says, as administrator `actor_id`,
    /// re-verifying the organization's live `require_passkey` policy against `session_id`
    /// under the org lock. Turning it on forgets its failures; turning it off records a
    /// manual disable.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`], [`StoreError::OverPlan`], or [`StoreError::Database`].
    pub async fn change_webhook_endpoint_for_session(
        &self,
        endpoint_id: &str,
        change: EndpointChange<'_>,
        actor_id: &str,
        session_id: &str,
    ) -> Result<EndpointChanged, StoreError> {
        self.change_webhook_endpoint_inner(endpoint_id, change, actor_id, Some(session_id))
            .await
    }

    async fn change_webhook_endpoint_inner(
        &self,
        endpoint_id: &str,
        change: EndpointChange<'_>,
        actor_id: &str,
        session_id: Option<&str>,
    ) -> Result<EndpointChanged, StoreError> {
        self.transaction(async |scope| {
            let (_, held) = org_admin::held_by_admin(scope, actor_id).await?;
            if let Some(session_id) = session_id
                && let Err(failure) =
                    verify_org_passkey_step_up_in_tx(scope, held, actor_id, session_id).await?
            {
                return Ok(EndpointChanged::PasskeyStepUpRequired(failure));
            }
            let Some(current) = find(scope, endpoint_id).await? else {
                return Ok(EndpointChanged::NotFound);
            };
            let resulting_enabled = change.enabled.unwrap_or(current.enabled);
            if change.enabled == Some(true)
                || (resulting_enabled && mutates_delivery(&current, change))
            {
                crate::entitlements::require_org_webhooks(scope).await?;
            }
            let now = scope.now_millis();
            let mut sql = scope.sql("UPDATE webhook_endpoints SET updated_at = ");
            sql.bind(Time(now));
            if let Some(url) = change.url {
                sql.push_bind(", url = ", url);
            }
            if let Some(description) = change.description {
                sql.push_bind(", description = ", description);
            }
            if let Some(events) = change.events {
                sql.push_bind(", events = ", events_param(events)?);
            }
            if let Some(format) = change.payload_format {
                sql.push_bind(", payload_format = ", format.as_str());
            }
            if let Some(sealed) = change.secret_sealed {
                sql.push(", previous_secret_sealed = secret_sealed")
                    .push_bind(", secret_sealed = ", sealed)
                    .push_bind(", secret_rotated_at = ", Time(now));
            }
            match change.enabled {
                Some(true) => {
                    sql.push(
                        ", enabled = true, disabled_reason = NULL, disabled_at = NULL, \
                         failures = 0",
                    );
                }
                // One the server turned off stays so, as it says why.
                Some(false) => {
                    sql.push_bind(", disabled_reason = CASE WHEN enabled THEN ", "manual")
                        .push_bind(
                            " ELSE disabled_reason END, disabled_at = CASE WHEN enabled THEN ",
                            Time(now),
                        )
                        .push(" ELSE disabled_at END, enabled = false");
                }
                None => {}
            }
            sql.push_bind(" WHERE org_id = ", scope.org()?)
                .push_bind(" AND id = ", Id(endpoint_id));
            if scope.execute(sql).await? == 0 {
                return Ok(EndpointChanged::NotFound);
            }
            if let Some(enabled) = change.enabled {
                let org_id = scope.org_id().ok_or(StoreError::NoOrganization)?;
                let due_at = enabled.then_some(now);
                park_deliveries(scope, &org_id, endpoint_id, due_at, now).await?;
            }
            Ok(match find(scope, endpoint_id).await? {
                Some(endpoint) => EndpointChanged::Changed(endpoint),
                None => EndpointChanged::NotFound,
            })
        })
        .await
    }

    /// Test-only helper mirroring [`Store::delete_webhook_endpoint_for_session`] without
    /// session passkey step-up re-verification.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the actor administers the organization no
    /// more, and [`StoreError::Database`] if a statement fails.
    #[cfg(any(test, feature = "test-util"))]
    pub async fn delete_webhook_endpoint(
        &self,
        endpoint_id: &str,
        actor_id: &str,
    ) -> Result<bool, StoreError> {
        Ok(matches!(
            self.delete_webhook_endpoint_inner(endpoint_id, actor_id, None)
                .await?,
            EndpointDeleted::Deleted
        ))
    }

    /// Deletes the endpoint `endpoint_id` and its deliveries as administrator `actor_id`,
    /// re-verifying the organization's live `require_passkey` policy against `session_id`
    /// under the org lock.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] or [`StoreError::Database`].
    pub async fn delete_webhook_endpoint_for_session(
        &self,
        endpoint_id: &str,
        actor_id: &str,
        session_id: &str,
    ) -> Result<EndpointDeleted, StoreError> {
        self.delete_webhook_endpoint_inner(endpoint_id, actor_id, Some(session_id))
            .await
    }

    async fn delete_webhook_endpoint_inner(
        &self,
        endpoint_id: &str,
        actor_id: &str,
        session_id: Option<&str>,
    ) -> Result<EndpointDeleted, StoreError> {
        self.transaction(async |scope| {
            let (_, held) = org_admin::held_by_admin(scope, actor_id).await?;
            if let Some(session_id) = session_id
                && let Err(failure) =
                    verify_org_passkey_step_up_in_tx(scope, held, actor_id, session_id).await?
            {
                return Ok(EndpointDeleted::PasskeyStepUpRequired(failure));
            }
            let mut sql = scope.sql("DELETE FROM webhook_endpoints WHERE org_id = ");
            sql.bind(scope.org()?)
                .push_bind(" AND id = ", Id(endpoint_id));
            Ok(if scope.execute(sql).await? > 0 {
                EndpointDeleted::Deleted
            } else {
                EndpointDeleted::NotFound
            })
        })
        .await
    }
}
