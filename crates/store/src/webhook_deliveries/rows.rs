//! How the rows of `webhook_deliveries` are claimed and read: a claimed one, with its
//! endpoint's address and secrets and the event to post, and one of an endpoint's log.

use fvoci_model::{
    OrgRole, WebhookCard, WebhookComment, WebhookDelivery, WebhookDeliveryError,
    WebhookDeliveryState, WebhookEvent, WebhookFormSubmission, WebhookMember, WebhookPayload,
    WebhookTest,
};

use super::{Attempt, ClaimLimits, ClaimedDelivery, DeliveryLimits, PREVIOUS_SECRET_SIGNS_MILLIS};
use crate::db::{FromRow, Id, OptTime, Param, Row, RowLock, Scope, Sql, Time};
use crate::error::StoreError;

/// The columns of a claimed row, as [`ClaimedDelivery::from_row`] reads them, but the
/// secret it was signed with before the last rotation, which comes last.
const CLAIMED_COLUMNS: &str = "d.org_id, d.endpoint_id, d.event_id, d.event_type, \
     d.workspace_id, d.board_id, d.card_id, d.comment_id, d.form_id, d.member_id, \
     d.member_role, d.actor_id, d.created_at, d.attempts, d.claim, e.url, \
     e.secret_sealed, e.payload_format";

/// Which endpoints have rows still to be posted, an endpoint at a time, from the drain's
/// index (`webhook_deliveries_due_idx`), each found from the one before it: as many
/// steps as there are such endpoints, however many rows each has.
const ENDPOINTS_WITH_ROWS: &str = "WITH RECURSIVE owing (org_id, endpoint_id) AS (\
     (SELECT f.org_id, f.endpoint_id FROM webhook_deliveries AS f \
     WHERE f.state = 'pending' AND f.due_at IS NOT NULL \
     ORDER BY f.org_id, f.endpoint_id LIMIT 1) \
     UNION ALL SELECT n.org_id, n.endpoint_id FROM owing AS o CROSS JOIN LATERAL (\
     SELECT x.org_id, x.endpoint_id FROM webhook_deliveries AS x \
     WHERE x.state = 'pending' AND x.due_at IS NOT NULL \
     AND (x.org_id, x.endpoint_id) > (o.org_id, o.endpoint_id) \
     ORDER BY x.org_id, x.endpoint_id LIMIT 1) AS n)";

/// The statement of [`crate::Store::claim_webhook_deliveries`]: the rows due at `now`
/// that `limits` allows, leased until `lease_until`, read as [`ClaimedDelivery`].
///
/// A row under a lease that is not past is not claimed: one asked for again while its
/// post is under way waits for the post to settle ([`free_lease`]), so that no endpoint
/// has more posts under way than `limits` allows.
///
/// Each organization's first row comes before any one's second, and of the first rows,
/// those of the organization served the longest ago (`webhook_endpoints.served_at`,
/// the latest of all its endpoints', those that owe nothing now too), so more
/// organizations than a claim takes have their turns. The endpoints of the rows claimed are noted served at `now`; one another
/// holds meanwhile is passed by, as waiting for it could close a circle with what
/// holds it.
pub(super) fn claim(scope: &Scope<'_>, now: i64, lease_until: i64, limits: ClaimLimits) -> Sql {
    let skip_held = scope.skipping_held(RowLock::Update.of("q"));
    let skip_held_endpoint = scope.skipping_held(RowLock::NoKeyUpdate.of("x"));
    let mut sql = scope.sql([
        ENDPOINTS_WITH_ROWS,
        // The posts under way, few: each endpoint's, and each organization's.
        ", busy AS (SELECT b.org_id, b.endpoint_id, count(*) AS posts \
         FROM webhook_deliveries AS b WHERE b.leased_until > ",
    ]);
    sql.bind(Time(now))
        .push(
            " GROUP BY b.org_id, b.endpoint_id), \
             busy_orgs AS (SELECT org_id, sum(posts) AS posts FROM busy \
             GROUP BY org_id), \
             ready AS (SELECT r.org_id, r.endpoint_id, r.event_id, r.due_at, r.nth, \
             e.served_at FROM owing AS o JOIN webhook_endpoints AS e \
             ON e.org_id = o.org_id AND e.id = o.endpoint_id AND e.enabled \
             LEFT JOIN busy AS b ON b.org_id = o.org_id \
             AND b.endpoint_id = o.endpoint_id CROSS JOIN LATERAL (\
             SELECT w.org_id, w.endpoint_id, w.event_id, w.due_at, \
             row_number() OVER (ORDER BY w.due_at, w.event_id) AS nth \
             FROM webhook_deliveries AS w \
             WHERE w.org_id = o.org_id AND w.endpoint_id = o.endpoint_id \
             AND w.state = 'pending' AND w.due_at IS NOT NULL AND w.due_at <= ",
        )
        .bind(Time(now))
        .push_bind(
            " AND (w.leased_until IS NULL OR w.leased_until <= ",
            Time(now),
        )
        .push(")")
        .push_bind(
            " ORDER BY w.due_at, w.event_id LIMIT GREATEST(",
            limits.per_endpoint,
        )
        .push(
            " - COALESCE(b.posts, 0), 0)) AS r), \
             ranked AS (SELECT y.org_id, y.endpoint_id, y.event_id, y.due_at, y.nth, \
             y.served_at, (SELECT max(g.served_at) FROM webhook_endpoints AS g \
             WHERE g.org_id = y.org_id) AS org_served, \
             COALESCE(bo.posts, 0) + row_number() OVER (PARTITION BY y.org_id \
             ORDER BY y.nth, y.served_at NULLS FIRST, y.due_at, y.endpoint_id) AS org_nth \
             FROM ready AS y LEFT JOIN busy_orgs AS bo ON bo.org_id = y.org_id), \
             picked AS (SELECT org_id, endpoint_id, event_id FROM ranked \
             WHERE org_nth <= ",
        )
        .bind(limits.per_org)
        .push_bind(
            " ORDER BY org_nth, org_served NULLS FIRST, nth, served_at NULLS FIRST, \
             due_at, endpoint_id, event_id LIMIT ",
            limits.rows,
        )
        .push_bind(
            "), claimed AS (UPDATE webhook_deliveries AS d SET due_at = ",
            Time(lease_until),
        )
        .push_bind(", leased_until = ", Time(lease_until))
        .push_bind(", last_attempt_at = ", Time(now))
        .push(
            ", attempts = d.attempts + 1, claim = d.claim + 1 \
             FROM webhook_endpoints AS e \
             WHERE e.org_id = d.org_id AND e.id = d.endpoint_id \
             AND (d.org_id, d.endpoint_id, d.event_id) IN (\
             SELECT q.org_id, q.endpoint_id, q.event_id FROM webhook_deliveries AS q \
             JOIN picked AS p ON p.org_id = q.org_id AND p.endpoint_id = q.endpoint_id \
             AND p.event_id = q.event_id WHERE q.state = 'pending' AND q.due_at <= ",
        )
        .bind(Time(now))
        .push_bind(
            " AND (q.leased_until IS NULL OR q.leased_until <= ",
            Time(now),
        )
        .push(")")
        .push_lock(skip_held)
        .push([") RETURNING ", CLAIMED_COLUMNS])
        .push_bind(
            ", CASE WHEN e.secret_rotated_at > ",
            Time(now.saturating_sub(PREVIOUS_SECRET_SIGNS_MILLIS)),
        )
        .push_bind(
            " THEN e.previous_secret_sealed END AS previous_secret_sealed), \
             served AS (UPDATE webhook_endpoints AS s SET served_at = ",
            Time(now),
        )
        .push(
            " WHERE (s.org_id, s.id) IN (SELECT x.org_id, x.id \
             FROM webhook_endpoints AS x WHERE (x.org_id, x.id) IN \
             (SELECT c.org_id, c.endpoint_id FROM claimed AS c)",
        )
        .push_lock(skip_held_endpoint)
        .push(")) SELECT * FROM claimed");
    sql
}

/// Settles the row of `claimed` as `attempt` went, if it is still under its claim, and
/// ends its lease: delivered, due again at `retry_at` (at no time, `None`, for an
/// endpoint that is off), or failed for good past [`DeliveryLimits::max_attempts`].
/// Returns whether it was.
pub(super) async fn settle_row(
    scope: &mut Scope<'_>,
    claimed: &ClaimedDelivery,
    attempt: Attempt,
    retry_at: Option<i64>,
    limits: DeliveryLimits,
) -> Result<bool, StoreError> {
    let mut sql = scope.sql("UPDATE webhook_deliveries SET leased_until = NULL, last_status = ");
    sql.bind(Param::OptInt(attempt.status.map(i64::from)))
        .push_bind(", last_latency_ms = ", attempt.latency_ms.max(0))
        .push_bind(
            ", last_error = ",
            Param::OptText(attempt.error.map(|error| error_word(error).to_owned())),
        );
    if attempt.error.is_none() {
        sql.push_bind(", state = 'delivered', delivered_at = ", Time(attempt.at))
            .push_bind(", settled_at = ", Time(attempt.at));
    } else {
        sql.push_bind(", state = CASE WHEN attempts >= ", limits.max_attempts)
            .push_bind(
                " THEN 'failed' ELSE 'pending' END, settled_at = CASE WHEN attempts >= ",
                limits.max_attempts,
            )
            .push_bind(" THEN ", Time(attempt.at))
            .push_bind(" END, due_at = ", OptTime(retry_at));
    }
    sql.push_bind(" WHERE org_id = ", Id(&claimed.org_id))
        .push_bind(" AND endpoint_id = ", Id(&claimed.endpoint_id))
        .push_bind(" AND event_id = ", Id(&claimed.event.id))
        .push_bind(" AND state = ", "pending")
        .push_bind(" AND claim = ", claimed.claim);
    Ok(scope.execute(sql).await? > 0)
}

/// Holds the row of the endpoint `endpoint_id` of the scope's organization, as a
/// settling that turns it off holds it, and says whether it is on: `None` for none.
/// What the caller writes of it after is what turning it off parks, or none.
pub(super) async fn hold_endpoint(
    scope: &mut Scope<'_>,
    endpoint_id: &str,
) -> Result<Option<bool>, StoreError> {
    let mut sql = scope.sql("UPDATE webhook_endpoints SET failures = failures WHERE org_id = ");
    sql.bind(scope.org()?)
        .push_bind(" AND id = ", Id(endpoint_id))
        .push(" RETURNING enabled");
    match scope.fetch_optional(sql).await? {
        Some(row) => Ok(Some(row.bool(0)?)),
        None => Ok(None),
    }
}

/// Ends the lease of a post that settles after its row was asked for again and not
/// claimed since (`attempts` is 0 until it is): the post has ended, and its place is
/// free. The endpoint's row is held first, as a settling holds it, and the row is
/// parked if the endpoint is off: turning it off passed the row by while it was leased.
pub(super) async fn free_lease(
    scope: &mut Scope<'_>,
    claimed: &ClaimedDelivery,
) -> Result<(), StoreError> {
    let mut sql =
        scope.sql("UPDATE webhook_endpoints AS e SET failures = e.failures WHERE e.org_id = ");
    sql.bind(Id(&claimed.org_id))
        .push_bind(" AND e.id = ", Id(&claimed.endpoint_id))
        .push(
            " AND EXISTS (SELECT 1 FROM webhook_deliveries AS d WHERE d.org_id = e.org_id \
             AND d.endpoint_id = e.id AND d.state = 'pending' AND d.attempts = 0 \
             AND d.leased_until IS NOT NULL AND d.event_id = ",
        )
        .bind(Id(&claimed.event.id))
        .push(") RETURNING e.enabled");
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok(());
    };
    let mut sql = scope.sql("UPDATE webhook_deliveries SET leased_until = NULL");
    if !row.bool(0)? {
        sql.push(", due_at = NULL");
    }
    sql.push_bind(" WHERE org_id = ", Id(&claimed.org_id))
        .push_bind(" AND endpoint_id = ", Id(&claimed.endpoint_id))
        .push_bind(" AND event_id = ", Id(&claimed.event.id))
        .push(" AND state = 'pending' AND attempts = 0 AND leased_until IS NOT NULL");
    scope.execute(sql).await?;
    Ok(())
}

/// Parks the rows of endpoints that are off that are due with no lease: a write noted
/// as its endpoint was turned off (the turning off holds the endpoint's row as no
/// key update, which does not wait for the share key its key took), or a test noted or
/// a delivery asked for again as a settling turned it off, which the turning off did
/// not see. An endpoint whose row another holds, turning it on or off, waits for the
/// next upkeep; one turned on since this statement began is read again, on, and passed by.
pub(super) async fn park_strays(scope: &mut Scope<'_>) -> Result<u64, StoreError> {
    let skip_held = scope.skipping_held(RowLock::Share.of("e"));
    let mut sql = scope.sql(
        "UPDATE webhook_deliveries AS d SET due_at = NULL WHERE d.state = 'pending' \
         AND d.due_at IS NOT NULL AND d.leased_until IS NULL \
         AND (d.org_id, d.endpoint_id) IN (SELECT e.org_id, e.id \
         FROM webhook_endpoints AS e WHERE NOT e.enabled",
    );
    sql.push_lock(skip_held).push(")");
    scope.execute(sql).await
}

impl FromRow for ClaimedDelivery {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let id = |index: usize, column: &'static str| {
            row.opt_id(index)?.ok_or_else(|| StoreError::Corrupt {
                column,
                reason: "missing for its event type".to_owned(),
            })
        };
        let card = || -> Result<WebhookCard, StoreError> {
            Ok(WebhookCard {
                board_id: id(5, "board_id")?,
                card_id: id(6, "card_id")?,
            })
        };
        let event_type = row.text(3)?;
        let payload = match event_type.as_str() {
            "card.created" => WebhookPayload::CardCreated(card()?),
            "card.updated" => WebhookPayload::CardUpdated(card()?),
            "card.deleted" => WebhookPayload::CardDeleted(card()?),
            "comment.added" => WebhookPayload::CommentAdded(WebhookComment {
                board_id: id(5, "board_id")?,
                card_id: id(6, "card_id")?,
                comment_id: id(7, "comment_id")?,
            }),
            "form.submitted" => WebhookPayload::FormSubmitted(WebhookFormSubmission {
                board_id: id(5, "board_id")?,
                form_id: id(8, "form_id")?,
                card_id: id(6, "card_id")?,
            }),
            "member.joined" | "member.left" => {
                let member = WebhookMember {
                    user_id: id(9, "member_id")?,
                    role: row.opt_text(10)?.as_deref().map(org_role).transpose()?,
                };
                if event_type == "member.joined" {
                    WebhookPayload::MemberJoined(member)
                } else {
                    WebhookPayload::MemberLeft(member)
                }
            }
            "webhook.test" => WebhookPayload::WebhookTest(WebhookTest {}),
            other => {
                return Err(StoreError::Corrupt {
                    column: "event_type",
                    reason: format!("unknown event type {other:?}"),
                });
            }
        };
        let org_id = row.id(0)?;
        Ok(Self {
            endpoint_id: row.id(1)?,
            attempt: row.int(13)?,
            claim: row.int(14)?,
            url: row.text(15)?,
            secret_sealed: row.text(16)?,
            payload_format: crate::webhook_endpoints::payload_format(&row.text(17)?)?,
            previous_secret_sealed: row.opt_text(18)?,
            event: WebhookEvent {
                id: row.id(2)?,
                created_at: row.time(12)?,
                organization_id: org_id.clone(),
                workspace_id: row.opt_id(4)?,
                actor_id: row.opt_id(11)?,
                payload,
            },
            org_id,
        })
    }
}

fn org_role(text: &str) -> Result<OrgRole, StoreError> {
    match text {
        "admin" => Ok(OrgRole::Admin),
        "member" => Ok(OrgRole::Member),
        other => Err(StoreError::Corrupt {
            column: "member_role",
            reason: format!("unknown role {other:?}"),
        }),
    }
}

impl FromRow for WebhookDelivery {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let state = match row.text(3)?.as_str() {
            "pending" => WebhookDeliveryState::Pending,
            "delivered" => WebhookDeliveryState::Delivered,
            "failed" => WebhookDeliveryState::Failed,
            other => {
                return Err(StoreError::Corrupt {
                    column: "state",
                    reason: format!("unknown state {other:?}"),
                });
            }
        };
        let event_type = row.text(1)?;
        let event_type =
            serde_json::from_value(serde_json::Value::String(event_type)).map_err(|error| {
                StoreError::Corrupt {
                    column: "event_type",
                    reason: error.to_string(),
                }
            })?;
        let last_error = row
            .opt_text(9)?
            .map(|text| {
                serde_json::from_value(serde_json::Value::String(text)).map_err(|error| {
                    StoreError::Corrupt {
                        column: "last_error",
                        reason: error.to_string(),
                    }
                })
            })
            .transpose()?;
        Ok(Self {
            event_id: row.id(0)?,
            event_type,
            created_at: row.time(2)?,
            // None for one of an endpoint that is off, which is due at no time.
            next_attempt_at: if state == WebhookDeliveryState::Pending {
                row.opt_time(5)?
            } else {
                None
            },
            state,
            attempts: row.int(4)?,
            last_attempt_at: row.opt_time(6)?,
            last_status: row.opt_int(7)?,
            last_latency_ms: row.opt_int(8)?,
            last_error,
            delivered_at: row.opt_time(10)?,
        })
    }
}

/// The word of an error, as its column holds it.
pub(super) fn error_word(error: WebhookDeliveryError) -> &'static str {
    match error {
        WebhookDeliveryError::Timeout => "timeout",
        WebhookDeliveryError::Unreachable => "unreachable",
        WebhookDeliveryError::RefusedAddress => "refused_address",
        WebhookDeliveryError::Status => "status",
        WebhookDeliveryError::Redirect => "redirect",
        WebhookDeliveryError::SecretUnreadable => "secret_unreadable",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_error_is_written_as_its_wire_word() {
        for error in [
            WebhookDeliveryError::Timeout,
            WebhookDeliveryError::Unreachable,
            WebhookDeliveryError::RefusedAddress,
            WebhookDeliveryError::Status,
            WebhookDeliveryError::Redirect,
            WebhookDeliveryError::SecretUnreadable,
        ] {
            assert_eq!(
                serde_json::to_value(error).expect("a word"),
                serde_json::json!(error_word(error))
            );
        }
    }
}
