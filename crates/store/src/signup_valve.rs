//! Signup valve (`open | edu_and_invite | waitlist`) state and bounded waitlist storage.

use fvoci_model::signup_valve::{SignupValve, SignupValveState, WaitlistEntry, WaitlistPage};
use fvoci_model::{PrivacyDestructionChannel, PrivacyDestructionKind, new_id};
use serde_json::json;

use crate::Store;
use crate::db::{Id, Row, Scope, Time};
use crate::error::StoreError;
use crate::operator_compliance::{
    self, NewOperatorAudit, NewPrivacyDestruction, RegisterQuery, record_operator_audit_in_tx,
    subject_ref_hash,
};

pub(crate) async fn read_signup_valve_in_tx(
    scope: &mut Scope<'_>,
) -> Result<SignupValveState, StoreError> {
    let sql = scope.sql("SELECT signup_valve, signup_valve_updated_at FROM instance WHERE id = 1");
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok(SignupValveState::default());
    };
    let raw = row.text(0)?;
    let valve: SignupValve = raw.parse().map_err(|error| StoreError::Corrupt {
        column: "signup_valve",
        reason: format!("{error}"),
    })?;
    Ok(SignupValveState {
        valve,
        updated_at: row.opt_time(1)?,
    })
}

async fn waitlist_cursor(
    scope: &mut Scope<'_>,
    before: Option<&str>,
) -> Result<Option<(i64, String)>, StoreError> {
    let Some(cursor_id) = before else {
        return Ok(None);
    };
    if !fvoci_model::is_id(cursor_id) {
        return Ok(None);
    }
    let mut sql = scope.sql("SELECT created_at, id FROM signup_waitlist WHERE id = ");
    sql.bind(Id(cursor_id));
    match scope.fetch_optional(sql).await? {
        Some(row) => Ok(Some((row.time(0)?, row.id(1)?))),
        None => Ok(None),
    }
}

fn waitlist_entry_from_row(row: &Row) -> Result<WaitlistEntry, StoreError> {
    Ok(WaitlistEntry {
        id: row.id(0)?,
        email: row.text(1)?,
        note: row.text(2)?,
        language: row.text(3)?,
        pipa_consented_at: row.time(4)?,
        created_at: row.time(5)?,
    })
}

impl Store {
    /// Reads the active instance signup valve state (`instance.id = 1`).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub async fn signup_valve(&self) -> Result<SignupValveState, StoreError> {
        self.with_conn(async |scope| read_signup_valve_in_tx(scope).await)
            .await
    }

    /// Updates the instance signup valve and records an `operator_audit_log` entry
    /// atomically in one transaction.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    pub async fn set_signup_valve(
        &self,
        valve: SignupValve,
        now: i64,
        audit: &NewOperatorAudit<'_>,
    ) -> Result<SignupValveState, StoreError> {
        self.transaction(async |scope| {
            let mut upd = scope.sql("UPDATE instance SET signup_valve = ");
            upd.changing_no_access()
                .bind(valve.as_str())
                .push_bind(", signup_valve_updated_at = ", Time(now))
                .push(" WHERE id = 1");
            scope.execute(upd).await?;
            record_operator_audit_in_tx(scope, audit).await?;
            read_signup_valve_in_tx(scope).await
        })
        .await
    }

    /// Records a waitlist signup email idempotently (`ON CONFLICT (lower(email)) DO NOTHING`).
    /// Returns `true` if a new row was inserted, `false` if already present.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    pub async fn join_waitlist(
        &self,
        email: &str,
        note: &str,
        language: &str,
        now: i64,
    ) -> Result<bool, StoreError> {
        self.with_write_conn(async |scope| {
            let id = new_id();
            let mut sql = scope.sql(
                "INSERT INTO signup_waitlist \
                 (id, email, note, language, pipa_consented_at, created_at) VALUES (",
            );
            sql.changing_no_access()
                .bind(Id(&id))
                .push_bind(", ", email)
                .push_bind(", ", note)
                .push_bind(", ", language)
                .push_bind(", ", Time(now))
                .push_bind(", ", Time(now))
                .push(") ON CONFLICT (lower(email)) DO NOTHING");
            Ok(scope.execute(sql).await? > 0)
        })
        .await
    }

    /// Lists waitlist entries in descending `(created_at, id)` order with total count.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    pub async fn list_waitlist(
        &self,
        query: RegisterQuery<'_>,
    ) -> Result<WaitlistPage, StoreError> {
        self.with_conn(async |scope| {
            let limit = usize::try_from(if query.limit == 0 {
                50
            } else {
                query.limit.min(200)
            })
            .unwrap_or(50);
            let fetch = i64::try_from(limit + 1).unwrap_or(201);
            let total_sql = scope.sql("SELECT COUNT(*) FROM signup_waitlist");
            let total: i64 = scope.first(total_sql).await?.unwrap_or(0);
            let cursor = waitlist_cursor(scope, query.before).await?;
            if query.before.is_some() && cursor.is_none() {
                return Ok(WaitlistPage {
                    entries: Vec::new(),
                    total,
                    next_before: None,
                });
            }
            let mut sql = scope.sql(
                "SELECT id, email, note, language, pipa_consented_at, created_at \
                 FROM signup_waitlist WHERE 1 = 1",
            );
            if let Some((ts, id)) = cursor {
                sql.push_bind(" AND (created_at < ", Time(ts))
                    .push_bind(" OR (created_at = ", Time(ts))
                    .push_bind(" AND id < ", Id(&id))
                    .push("))");
            }
            sql.push_bind(" ORDER BY created_at DESC, id DESC LIMIT ", fetch);
            let mut entries = scope
                .fetch_all(sql)
                .await?
                .iter()
                .map(waitlist_entry_from_row)
                .collect::<Result<Vec<_>, _>>()?;
            let next_before = if entries.len() > limit {
                entries.truncate(limit);
                entries.last().map(|entry| entry.id.clone())
            } else {
                None
            };
            Ok(WaitlistPage {
                entries,
                total,
                next_before,
            })
        })
        .await
    }

    /// Hard-deletes a waitlist entry (PIPA erasure), records a 0%-PII entry in
    /// `privacy_destruction_log`, and logs `audit` in `operator_audit_log` atomically.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    pub async fn erase_waitlist_entry(
        &self,
        entry_id: &str,
        actor_user_id: &str,
        now: i64,
        audit: &NewOperatorAudit<'_>,
    ) -> Result<bool, StoreError> {
        if !fvoci_model::is_id(entry_id) {
            return Ok(false);
        }
        self.transaction(async |scope| {
            let mut del = scope.sql("DELETE FROM signup_waitlist WHERE id = ");
            del.changing_no_access()
                .bind(Id(entry_id))
                .push(" RETURNING id");
            if scope.fetch_optional(del).await?.is_none() {
                return Ok(false);
            }
            // The digest of the row's random identifier, as of every other erasure: one
            // of the address would let whoever guesses an address find it in the register.
            let subject_ref = subject_ref_hash("waitlist", entry_id);
            let destruction = NewPrivacyDestruction {
                subject_ref: &subject_ref,
                kind: PrivacyDestructionKind::WaitlistErased,
                actor_channel: PrivacyDestructionChannel::WebAdmin,
                actor_user_id: Some(actor_user_id),
                destroyed_items: json!({ "waitlistEntry": 1 }).into(),
                created_at: now,
            };
            operator_compliance::record_privacy_destruction_in_tx(scope, &destruction).await?;
            record_operator_audit_in_tx(scope, audit).await?;
            Ok(true)
        })
        .await
    }

    /// Permanently purges up to `batch_limit` waitlist entries older than `retention_millis`
    /// at `now`, recording a single 0%-PII summary row in `privacy_destruction_log` when any
    /// entries are removed (PIPA Article 21 retention compliance).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    pub async fn purge_waitlist_due(
        &self,
        now: i64,
        retention_millis: i64,
        batch_limit: i64,
    ) -> Result<u64, StoreError> {
        let limit = batch_limit.clamp(1, 500);
        let cutoff = now.saturating_sub(retention_millis.max(0));
        self.transaction(async |scope| {
            let mut del = scope.sql(
                "DELETE FROM signup_waitlist WHERE id IN (\
                 SELECT id FROM signup_waitlist WHERE created_at < ",
            );
            del.changing_no_access()
                .bind(Time(cutoff))
                .push_bind(" ORDER BY created_at ASC, id ASC LIMIT ", limit)
                .push(")");
            let deleted = scope.execute(del).await?;
            if deleted > 0 {
                let subject_ref =
                    subject_ref_hash("waitlist_retention", &format!("{now}:{deleted}"));
                let destruction = NewPrivacyDestruction {
                    subject_ref: &subject_ref,
                    kind: PrivacyDestructionKind::WaitlistErased,
                    actor_channel: PrivacyDestructionChannel::Housekeeping,
                    actor_user_id: None,
                    destroyed_items: json!({
                        "waitlistEntries": deleted,
                        "reason": "retention_ttl",
                    })
                    .into(),
                    created_at: now,
                };
                operator_compliance::record_privacy_destruction_in_tx(scope, &destruction).await?;
            }
            Ok(deleted)
        })
        .await
    }
}
