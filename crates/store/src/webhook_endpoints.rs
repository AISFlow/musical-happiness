//! The webhook endpoints of an organization, as its administrators register and change
//! them (`webhook_endpoints`), through the handle of that organization.
//!
//! Every change holds the organization's row and asks again that its maker administers
//! the organization ([`org_admin::held_by_admin`]): one who stopped being an
//! administrator meanwhile changes nothing, and two registrations do not both find
//! room for the last endpoint. The signing secret is stored as the server sealed it,
//! and read only by the drain ([`crate::webhook_deliveries`]).

use fvoci_model::{
    WEBHOOK_ENDPOINTS_PER_ORG, WebhookDisabledReason, WebhookEndpoint, WebhookEventType,
};

use crate::Store;
use crate::db::{FromRow, Id, OptId, Param, Row, Scope, Time};
use crate::error::StoreError;
use crate::org_admin;

/// The columns of an endpoint as [`WebhookEndpoint::from_row`] reads them.
pub(crate) const ENDPOINT_COLUMNS: &str = "id, workspace_id, url, description, events, enabled, \
     disabled_reason, failures, created_by, created_at, updated_at, secret_rotated_at";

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
    /// Turned on (forgetting its failures) or off.
    pub enabled: Option<bool>,
    /// A new sealed secret.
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
}

impl FromRow for WebhookEndpoint {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let events = serde_json::from_value(row.json(4, "events")?).map_err(|error| {
            StoreError::Corrupt {
                column: "events",
                reason: error.to_string(),
            }
        })?;
        Ok(Self {
            id: row.id(0)?,
            workspace_id: row.opt_id(1)?,
            url: row.text(2)?,
            description: row.text(3)?,
            events,
            enabled: row.bool(5)?,
            disabled_reason: row
                .opt_text(6)?
                .as_deref()
                .map(disabled_reason)
                .transpose()?,
            failures: row.int(7)?,
            created_by: row.opt_id(8)?,
            created_at: row.time(9)?,
            updated_at: row.time(10)?,
            secret_rotated_at: row.time(11)?,
        })
    }
}

fn disabled_reason(text: &str) -> Result<WebhookDisabledReason, StoreError> {
    match text {
        "manual" => Ok(WebhookDisabledReason::Manual),
        "failing" => Ok(WebhookDisabledReason::Failing),
        other => Err(StoreError::Corrupt {
            column: "disabled_reason",
            reason: format!("unknown reason {other:?}"),
        }),
    }
}

/// The events as their column holds them: each once, in one order.
fn events_param(events: &[WebhookEventType]) -> Result<Param, StoreError> {
    let mut words: Vec<&str> = events.iter().map(|kind| kind.as_str()).collect();
    words.sort_unstable();
    words.dedup();
    Param::jsonb(&words)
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

    /// Registers an endpoint of the handle's organization, as its administrator
    /// `actor_id`, unless it has as many as it may or the workspace is none of its own.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the actor administers the organization no
    /// more, and [`StoreError::Database`] if a statement fails.
    pub async fn create_webhook_endpoint(
        &self,
        new: NewEndpointRow<'_>,
        actor_id: &str,
    ) -> Result<EndpointMade, StoreError> {
        self.transaction(async |scope| {
            org_admin::held_by_admin(scope, actor_id).await?;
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
                 events, secret_sealed, created_by, created_at, updated_at, \
                 secret_rotated_at) SELECT ",
            );
            sql.bind(Id(new.id))
                .push_bind(", o.id, ", OptId(new.workspace_id.unwrap_or_default()))
                .push_bind(", ", new.url)
                .push_bind(", ", new.description)
                .push_bind(", ", events_param(new.events)?)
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

    /// Changes the endpoint `endpoint_id` as `change` says, as the administrator
    /// `actor_id`. Turning it on forgets its failures; turning it off says an
    /// administrator did. Returns it as it is then; `None` if there is no such endpoint.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the actor administers the organization no
    /// more, and [`StoreError::Database`] if a statement fails.
    pub async fn change_webhook_endpoint(
        &self,
        endpoint_id: &str,
        change: EndpointChange<'_>,
        actor_id: &str,
    ) -> Result<Option<WebhookEndpoint>, StoreError> {
        self.transaction(async |scope| {
            org_admin::held_by_admin(scope, actor_id).await?;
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
            if let Some(sealed) = change.secret_sealed {
                sql.push_bind(", secret_sealed = ", sealed)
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
                return Ok(None);
            }
            find(scope, endpoint_id).await
        })
        .await
    }

    /// Deletes the endpoint `endpoint_id`, and its deliveries with it, as the
    /// administrator `actor_id`. Returns whether there was one.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the actor administers the organization no
    /// more, and [`StoreError::Database`] if a statement fails.
    pub async fn delete_webhook_endpoint(
        &self,
        endpoint_id: &str,
        actor_id: &str,
    ) -> Result<bool, StoreError> {
        self.transaction(async |scope| {
            org_admin::held_by_admin(scope, actor_id).await?;
            let mut sql = scope.sql("DELETE FROM webhook_endpoints WHERE org_id = ");
            sql.bind(scope.org()?)
                .push_bind(" AND id = ", Id(endpoint_id));
            Ok(scope.execute(sql).await? > 0)
        })
        .await
    }
}

/// The endpoint `endpoint_id` of the scope's organization.
async fn find(
    scope: &mut Scope<'_>,
    endpoint_id: &str,
) -> Result<Option<WebhookEndpoint>, StoreError> {
    let mut sql = scope.sql(["SELECT ", ENDPOINT_COLUMNS, " FROM webhook_endpoints"]);
    sql.push_bind(" WHERE org_id = ", scope.org()?)
        .push_bind(" AND id = ", Id(endpoint_id));
    scope.first(sql).await
}
