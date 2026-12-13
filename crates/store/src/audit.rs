//! What was done that is to be accounted for: the audit log of an organization.
//!
//! A record is written in the transaction of what it records, and never changed: the
//! schema refuses a change, and a removal but with its workspace when that goes for
//! good. A record is a workspace's (read by its members) or the organization's (read by
//! its administrators).

mod entry;

pub use entry::{AuditActor, AuditEntry};

use entry::ActorKind;
use fvoci_model::{
    AuditAction, AuditPerson, AuditRecord, AuditRecordActor, AuditSettingChange, new_id,
};

use crate::db::{Bound, Id, OptId, Param, Row, Scope, Sql, Time};
use crate::error::StoreError;
use crate::{Paging, Store};

/// Whose records are read: a workspace's, or those of the organization itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditPlace<'a> {
    /// The records of the workspace.
    Workspace(&'a str),
    /// The records of the organization of the handle, of no workspace.
    Organization,
}

impl Store {
    /// The records of the audit log of a workspace of the handle's organization, the
    /// oldest first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails, and [`StoreError::Corrupt`]
    /// if a stored action or `changes` setting code is unknown.
    #[cfg(any(test, feature = "test-util"))]
    pub async fn get_audit_log(&self, workspace_id: &str) -> Result<Vec<AuditEntry>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT workspace_id, actor_id, action, target_id, subject_id, created_at, \
                 actor_kind, changes, issuer, token_prefix FROM audit_log WHERE org_id = ",
            );
            sql.bind(scope.org()?)
                .push_bind(" AND workspace_id = ", Id(workspace_id))
                .push(" ORDER BY created_at, id");
            scope
                .fetch_all(sql)
                .await?
                .iter()
                .map(|row| {
                    Ok(AuditEntry {
                        workspace_id: row.id(0)?,
                        actor: actor(row, 6, 1)?,
                        action: action(row, 2)?,
                        target_id: row.id(3)?,
                        subject_id: row.id(4)?,
                        created_at: row.time(5)?,
                        changes: changes(row, 7)?,
                        issuer: row.opt_text(8)?,
                        token_prefix: row.opt_text(9)?,
                        // Of the organization's records alone, which are no workspace's.
                        identity: String::new(),
                    })
                })
                .collect()
        })
        .await
    }

    /// One page of the records of a workspace, or of the organization, the newest first
    /// (and by identifier), with the names of who did it and whom it was done to as
    /// their accounts have them now. The target's name is the workspace's for what was
    /// done to a workspace, and none otherwise: what else may be told of a board is the
    /// caller's to say.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails, and [`StoreError::Corrupt`]
    /// if a stored action or `changes` setting code is unknown.
    pub async fn audit_records(
        &self,
        place: AuditPlace<'_>,
        paging: Paging,
    ) -> Result<Vec<AuditRecord>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT a.id, a.action, a.actor_id, actor.username, actor.display_name, \
                 a.subject_id, subject.username, subject.display_name, a.target_id, w.name, \
                 a.created_at, a.actor_kind, a.changes, a.issuer, a.token_prefix, a.identity \
                 FROM audit_log AS a \
                 LEFT JOIN users AS actor ON actor.id = a.actor_id \
                 LEFT JOIN users AS subject ON subject.id = a.subject_id \
                 LEFT JOIN workspaces AS w ON w.id = a.target_id AND w.org_id = a.org_id \
                 WHERE a.org_id = ",
            );
            sql.bind(scope.org()?);
            let identities = Identities::of(place);
            match place {
                AuditPlace::Workspace(workspace_id) => {
                    sql.push_bind(" AND a.workspace_id = ", Id(workspace_id));
                }
                AuditPlace::Organization => {
                    sql.push(" AND a.workspace_id IS NULL");
                }
            }
            sql.push(" ORDER BY a.created_at DESC, a.id DESC")
                .push_page(paging);
            scope
                .fetch_all(sql)
                .await?
                .iter()
                .map(|row| record(row, identities))
                .collect()
        })
        .await
    }
}

fn action(row: &Row, index: usize) -> Result<AuditAction, StoreError> {
    row.text(index)?.parse().map_err(
        |error: fvoci_model::UnknownAuditAction| StoreError::Corrupt {
            column: "action",
            reason: error.to_string(),
        },
    )
}

fn changes(row: &Row, index: usize) -> Result<Vec<AuditSettingChange>, StoreError> {
    row.texts(index)?
        .into_iter()
        .map(|name| {
            name.parse()
                .map_err(
                    |error: fvoci_model::UnknownAuditSettingChange| StoreError::Corrupt {
                        column: "changes",
                        reason: error.to_string(),
                    },
                )
        })
        .collect()
}

/// The actor of a row, from its kind at `kind` and the person's identifier at `id`.
fn actor(row: &Row, kind: usize, id: usize) -> Result<AuditActor, StoreError> {
    Ok(match row.text(kind)?.parse()? {
        ActorKind::Person => AuditActor::Person(row.id(id)?),
        ActorKind::ServerOperator => AuditActor::ServerOperator,
        ActorKind::Server => AuditActor::Server,
    })
}

/// Whether the records read tell who an identity they tied is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Identities {
    /// Told: the organization's records, which its administrators alone read.
    Told,
    /// Not told: a workspace's, read by its members. No such record is a
    /// workspace's; it would not be told if one were.
    Withheld,
}

impl Identities {
    const fn of(place: AuditPlace<'_>) -> Self {
        match place {
            AuditPlace::Organization => Self::Told,
            AuditPlace::Workspace(_) => Self::Withheld,
        }
    }
}

pub(crate) fn record(row: &Row, identities: Identities) -> Result<AuditRecord, StoreError> {
    let subject_id = row.id(5)?;
    let target_name = row.text(9)?;
    let action = action(row, 1)?;
    Ok(AuditRecord {
        id: row.id(0)?,
        action,
        actor: match actor(row, 11, 2)? {
            AuditActor::Person(id) => AuditRecordActor::Person(AuditPerson {
                id,
                username: row.text(3)?,
                display_name: row.text(4)?,
            }),
            AuditActor::ServerOperator => AuditRecordActor::ServerOperator,
            AuditActor::Server => AuditRecordActor::Server,
        },
        subject: if subject_id.is_empty() {
            None
        } else {
            Some(AuditPerson {
                id: subject_id,
                username: row.text(6)?,
                display_name: row.text(7)?,
            })
        },
        target_id: row.id(8)?,
        // A board's identifier is no workspace's: the join finds none for it.
        target_name: (!target_name.is_empty()).then_some(target_name),
        created_at: row.time(10)?,
        changes: changes(row, 12)?,
        issuer: row.opt_text(13)?,
        token_prefix: row.opt_text(14)?,
        identity: match identities {
            Identities::Told => row.opt_text(15)?,
            Identities::Withheld => None,
        },
    })
}

/// Writes a record, in the handle's organization, at this moment.
pub(crate) async fn record_entry(
    scope: &mut Scope<'_>,
    entry: &AuditEntry,
) -> Result<(), StoreError> {
    let org = scope.org()?;
    insert_entry(scope, org, entry).await
}

/// Writes a record in the organization `org_id`, at this moment: for a handle with the
/// system's reach, which names no organization of its own. Nothing here checks that
/// the caller may write there; the caller has chosen
/// `org_id` by what it read in the same transaction.
pub(crate) async fn record_entry_in(
    scope: &mut Scope<'_>,
    org_id: &str,
    entry: &AuditEntry,
) -> Result<(), StoreError> {
    insert_entry(scope, Id(org_id), entry).await
}

/// How many records one statement of [`record_entries_in`] writes: thirteen values each,
/// far within what PostgreSQL binds to one statement.
const ENTRIES_PER_STATEMENT: usize = 500;

/// Writes the records `entries`, each in the organization it is paired with, at this
/// moment, a few hundred to a statement: as [`record_entry_in`] writes one, for a
/// handle with the system's reach, in one round trip where that would take one a
/// record. The same as to whom it may write: the caller chose each organization by
/// what it read in the same transaction.
pub(crate) async fn record_entries_in(
    scope: &mut Scope<'_>,
    entries: &[(String, AuditEntry)],
) -> Result<(), StoreError> {
    if entries.is_empty() {
        return Ok(());
    }
    let now = scope.now_millis();
    for chunk in entries.chunks(ENTRIES_PER_STATEMENT) {
        let mut sql = scope.sql([INSERT_ENTRY, " VALUES "]);
        for (index, (org_id, entry)) in chunk.iter().enumerate() {
            sql.push(if index == 0 { "(" } else { ", (" });
            push_entry(&mut sql, Id(org_id), entry, now);
            sql.push(")");
        }
        scope.execute(sql).await?;
    }
    Ok(())
}

/// The statement that writes records, up to its values.
pub(crate) const INSERT_ENTRY: &str = "INSERT INTO audit_log (id, org_id, workspace_id, actor_id, \
     action, target_id, subject_id, created_at, actor_kind, changes, issuer, token_prefix, \
     identity)";

async fn insert_entry(
    scope: &mut Scope<'_>,
    org: impl Into<Bound>,
    entry: &AuditEntry,
) -> Result<(), StoreError> {
    let mut sql = scope.sql([INSERT_ENTRY, " VALUES ("]);
    push_entry(&mut sql, org, entry, scope.now_millis());
    sql.push(")");
    scope.execute(sql).await?;
    Ok(())
}

/// The values of one record, under a new identifier, written at `now`.
fn push_entry(sql: &mut Sql, org: impl Into<Bound>, entry: &AuditEntry, now: i64) {
    push_entry_with_id(sql, &new_id(), org, entry, now);
}

pub(crate) fn push_entry_with_id(
    sql: &mut Sql,
    id: &str,
    org: impl Into<Bound>,
    entry: &AuditEntry,
    now: i64,
) {
    sql.bind(Id(id))
        .push_bind(", ", org)
        .push_bind(", ", OptId(&entry.workspace_id))
        .push_bind(", ", OptId(entry.actor.person_id().unwrap_or_default()))
        .push_bind(", ", entry.action.as_str())
        .push_bind(", ", Id(&entry.target_id))
        .push_bind(", ", OptId(&entry.subject_id))
        .push_bind(", ", Time(now))
        .push_bind(", ", entry.actor.kind().as_str())
        .push_bind(
            ", ",
            Param::OptTexts((!entry.changes.is_empty()).then(|| {
                entry
                    .changes
                    .iter()
                    .map(|change| change.as_str().to_owned())
                    .collect()
            })),
        )
        .push_bind(
            ", ",
            Param::OptText(entry.issuer.clone().filter(|issuer| !issuer.is_empty())),
        )
        .push_bind(
            ", ",
            Param::OptText(
                entry
                    .token_prefix
                    .clone()
                    .filter(|prefix| !prefix.is_empty()),
            ),
        )
        .push_bind(
            ", ",
            Param::OptText((!entry.identity.is_empty()).then(|| entry.identity.clone())),
        );
}
