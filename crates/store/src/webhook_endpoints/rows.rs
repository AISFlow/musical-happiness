//! Row decoding, delivery parking, and failure auto-disable helpers for
//! [`crate::webhook_endpoints`].

use fvoci_model::{
    NotificationKind, OrgRole, WebhookDisabledReason, WebhookEndpoint, WebhookEventType,
    WebhookPayloadFormat,
};

use super::{ENDPOINT_COLUMNS, EndpointChange};
use crate::db::{FromRow, Id, OptTime, Param, Row, Scope, Time};
use crate::error::StoreError;

impl FromRow for WebhookEndpoint {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let events = row.json_as(4, "events")?;
        let payload_format = payload_format(&row.text(5)?)?;
        Ok(Self {
            id: row.id(0)?,
            workspace_id: row.opt_id(1)?,
            url: row.text(2)?,
            description: row.text(3)?,
            events,
            payload_format,
            enabled: row.bool(6)?,
            disabled_reason: row
                .opt_text(7)?
                .as_deref()
                .map(disabled_reason)
                .transpose()?,
            failures: row.int(8)?,
            created_by: row.opt_id(9)?,
            created_at: row.time(10)?,
            updated_at: row.time(11)?,
            secret_rotated_at: row.time(12)?,
        })
    }
}

pub(crate) fn payload_format(text: &str) -> Result<WebhookPayloadFormat, StoreError> {
    text.parse().map_err(|_| StoreError::Corrupt {
        column: "payload_format",
        reason: format!("unknown payload format {text:?}"),
    })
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

/// Canonical sorted, deduplicated wire names of `events`.
pub(super) fn canonical_events(events: &[WebhookEventType]) -> Vec<&'static str> {
    let mut words: Vec<&'static str> = events.iter().map(|kind| kind.as_str()).collect();
    words.sort_unstable();
    words.dedup();
    words
}

/// The events as their column holds them: each once, in one order.
pub(super) fn events_param(events: &[WebhookEventType]) -> Result<Param, StoreError> {
    Param::jsonb(&canonical_events(events))
}

/// Whether `change` actually modifies delivery parameters (`url`, `events`, or
/// `payload_format`) compared against the stored `current` endpoint.
pub(super) fn mutates_delivery(current: &WebhookEndpoint, change: EndpointChange<'_>) -> bool {
    change.url.is_some_and(|url| url != current.url)
        || change
            .events
            .is_some_and(|events| canonical_events(events) != canonical_events(&current.events))
        || change
            .payload_format
            .is_some_and(|format| format != current.payload_format)
}

/// Makes the rows still to be posted to the endpoint `endpoint_id` of `org_id` due at
/// `due_at`: at no time (`None`) for one turned off, but for those whose post is under
/// way at `now`, which settle as they go; at once for one turned on again, those due at
/// no time and those whose post was under way and never settled (a server stopped),
/// whose lease is past and goes.
pub(crate) async fn park_deliveries(
    scope: &mut Scope<'_>,
    org_id: &str,
    endpoint_id: &str,
    due_at: Option<i64>,
    now: i64,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("UPDATE webhook_deliveries SET due_at = ");
    sql.bind(OptTime(due_at));
    if due_at.is_some() {
        sql.push(", leased_until = NULL");
    }
    sql.push_bind(" WHERE org_id = ", Id(org_id))
        .push_bind(" AND endpoint_id = ", Id(endpoint_id))
        .push(" AND state = 'pending'");
    if due_at.is_some() {
        sql.push_bind(" AND (due_at IS NULL OR leased_until <= ", Time(now))
            .push(")");
    } else {
        sql.push_bind(
            " AND due_at IS NOT NULL AND (leased_until IS NULL OR leased_until <= ",
            Time(now),
        )
        .push(")");
    }
    scope.execute(sql).await?;
    Ok(())
}

/// Turns the endpoint `endpoint_id` of `org_id` off for its failures in a row, at `at`,
/// takes the rows still to be posted to it out of the drain's way, and notes its
/// administrators to be told.
pub(crate) async fn turn_off_failing(
    scope: &mut Scope<'_>,
    org_id: &str,
    endpoint_id: &str,
    at: i64,
) -> Result<(), StoreError> {
    let mut sql = scope.sql(
        "UPDATE webhook_endpoints SET enabled = false, disabled_reason = 'failing', \
         disabled_at = ",
    );
    sql.bind(Time(at))
        .push_bind(", updated_at = ", Time(at))
        .push_bind(" WHERE org_id = ", Id(org_id))
        .push_bind(" AND id = ", Id(endpoint_id));
    scope.execute(sql).await?;
    park_deliveries(scope, org_id, endpoint_id, None, at).await?;
    note_disabled(scope, org_id, endpoint_id, at).await
}

/// Notes each administrator of the organization `org_id` to be told its endpoint
/// `endpoint_id` was turned off: of the endpoint itself, which a notification of it
/// names in every place.
async fn note_disabled(
    scope: &mut Scope<'_>,
    org_id: &str,
    endpoint_id: &str,
    now: i64,
) -> Result<(), StoreError> {
    let mut sql = scope.sql(
        "INSERT INTO notification_outbox (org_id, recipient_id, kind, source_id, block_id, \
         container_id, seq, due_at) SELECT om.org_id, om.user_id, ",
    );
    sql.bind(NotificationKind::WebhookDisabled.as_str())
        .push_bind(", ", Id(endpoint_id))
        .push_bind(", ", Id(endpoint_id))
        .push_bind(", ", Id(endpoint_id))
        .push_bind(", ", now)
        .push_bind(", ", Time(now))
        .push(" FROM organization_members AS om JOIN users AS u ON u.id = om.user_id")
        .push_bind(" WHERE om.org_id = ", Id(org_id))
        .push_bind(" AND om.role = ", OrgRole::Admin.as_str())
        .push(
            " AND u.erased_at IS NULL ORDER BY om.user_id \
             ON CONFLICT (org_id, recipient_id, kind, source_id) DO UPDATE SET \
             seq = notification_outbox.seq + 1, due_at = excluded.due_at, attempts = 0",
        );
    scope.execute(sql).await?;
    Ok(())
}

/// The endpoint `endpoint_id` of the scope's organization.
pub(super) async fn find(
    scope: &mut Scope<'_>,
    endpoint_id: &str,
) -> Result<Option<WebhookEndpoint>, StoreError> {
    let mut sql = scope.sql(["SELECT ", ENDPOINT_COLUMNS, " FROM webhook_endpoints"]);
    sql.push_bind(" WHERE org_id = ", scope.org()?)
        .push_bind(" AND id = ", Id(endpoint_id));
    scope.first(sql).await
}
