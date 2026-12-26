//! What the MCP server's trip tools read of trips: a page of those somebody reads with
//! their dates and counts, and the notes of one, first without their bodies and then a
//! body at a time. A body may be 8 MiB and a trip holds 200 notes, of which an answer
//! gives 32 KiB.

use std::collections::HashMap;

use fvoci_model::{
    Block, BlockType, Container, ContainerKinds, PublicContainers, TripNote, TripSettings,
};

use super::{FROM_NOTES, NOTE_COLUMNS, note_of};
use crate::Store;
use crate::containers::{fetch_containers, select_containers_of_user};
use crate::db::{Id, Row, Scope, Sql};
use crate::error::StoreError;

/// A trip as a list of trips shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct TripInShort {
    /// The trip.
    pub container: Container,
    /// Its first day (`YYYY-MM-DD`).
    pub start_date: Option<String>,
    /// Its last day (`YYYY-MM-DD`).
    pub end_date: Option<String>,
    /// The currency it is settled in.
    pub home_currency: String,
    /// How many notes it has.
    pub notes: u32,
    /// How many expenses it has.
    pub expenses: u32,
}

/// A note of a trip without its body.
#[derive(Debug, Clone, PartialEq)]
pub struct TripNoteHead {
    /// The note, its body left out: `tasks_total` and `tasks_done` are the body's.
    pub note: TripNote,
    /// Whether it has a body.
    pub has_body: bool,
}

/// A note of a trip and how large its body is.
#[derive(Debug, Clone, PartialEq)]
pub struct TripNoteRead {
    /// The note, its body as stored.
    pub note: TripNote,
    /// The bytes of the body as JSON text; 0 without one.
    pub body_bytes: usize,
}

/// The dates, currency and counts of a trip, as a row of [`in_short_sql`] says them.
struct ShortRow {
    start_date: Option<String>,
    end_date: Option<String>,
    home_currency: Option<String>,
    notes: u32,
    expenses: u32,
}

/// `count` of a column that counts rows.
fn count(row: &Row, index: usize, column: &'static str) -> Result<u32, StoreError> {
    let count = row.int(index)?;
    u32::try_from(count).map_err(|_| StoreError::Corrupt {
        column,
        reason: format!("{count} is no count"),
    })
}

/// The statement that reads the dates, currency and counts of `trips`, a row each.
fn in_short_sql(scope: &Scope<'_>, trips: &[Container]) -> Result<Sql, StoreError> {
    let mut sql = scope.sql(
        "SELECT t.id, s.start_date, s.end_date, s.home_currency, \
         (SELECT count(*) FROM blocks n WHERE n.container_id = t.id AND n.org_id = t.org_id \
          AND n.type = 'page' AND n.parent_id IS NULL), \
         (SELECT count(*) FROM trip_expenses e WHERE e.container_id = t.id \
          AND e.org_id = t.org_id) \
         FROM containers t \
         LEFT JOIN trip_settings s ON s.container_id = t.id AND s.org_id = t.org_id \
         WHERE t.org_id = ",
    );
    sql.bind(scope.org()?)
        .push(" AND t.id IN (")
        .bind_list(trips.iter().map(|trip| Id(&trip.id)))
        .push(")");
    Ok(sql)
}

/// The statement that reads the notes of the trip `trip_id` without their bodies: all
/// of them, or the note `only`.
fn heads_sql(scope: &Scope<'_>, trip_id: &str, only: Option<&str>) -> Result<Sql, StoreError> {
    let mut sql = scope.sql(
        "SELECT b.id, b.container_id, b.title, b.fields, b.updated_at, b.body IS NOT NULL, \
         b.body_tasks_total, b.body_tasks_done",
    );
    sql.push(FROM_NOTES);
    push_notes_of(&mut sql, scope, trip_id, only)?;
    Ok(sql)
}

/// Pushes which rows `b` of `blocks` are the notes of the trip `trip_id`, or its note
/// `only`, after `b.container_id = `.
fn push_notes_of(
    sql: &mut Sql,
    scope: &Scope<'_>,
    trip_id: &str,
    only: Option<&str>,
) -> Result<(), StoreError> {
    sql.bind(Id(trip_id))
        .push_bind(" AND b.org_id = ", scope.org()?)
        .push(" AND b.type = 'page' AND b.parent_id IS NULL");
    if let Some(note_id) = only {
        sql.push_bind(" AND b.id = ", Id(note_id));
    }
    Ok(())
}

fn head_of(row: &Row) -> Result<TripNoteHead, StoreError> {
    let mut note = TripNote::from(Block {
        id: row.id(0)?,
        container_id: row.id(1)?,
        block_type: BlockType::Page,
        title: row.text(2)?,
        fields: row.json_map(3, "fields")?,
        updated_at: row.time(4)?,
        ..Block::default()
    });
    note.tasks_total = count(row, 6, "body_tasks_total")?;
    note.tasks_done = count(row, 7, "body_tasks_done")?;
    Ok(TripNoteHead {
        note,
        has_body: row.bool(5)?,
    })
}

/// The page of the trips `user_id` reads, and whether more follow it.
async fn page_of_trips(
    scope: &mut Scope<'_>,
    (user_id, public): (&str, PublicContainers),
    workspace_id: &str,
    (skipped, limit): (u64, u32),
) -> Result<(Vec<Container>, bool), StoreError> {
    let mut sql = select_containers_of_user(scope, user_id, public, ContainerKinds::TRIPS);
    sql.push_bind(" AND b.workspace_id = ", Id(workspace_id))
        .push_bind(" AND b.org_id = ", scope.org()?)
        .push_bind(
            " ORDER BY b.created_at DESC, b.id LIMIT ",
            i64::from(limit) + 1,
        )
        .push_bind(" OFFSET ", i64::try_from(skipped).unwrap_or(i64::MAX));
    let mut trips = fetch_containers(scope, sql).await?;
    let wanted = usize::try_from(limit).unwrap_or(usize::MAX);
    let more = trips.len() > wanted;
    trips.truncate(wanted);
    Ok((trips, more))
}

impl Store {
    /// The trips of `workspace_id` that `user_id` reads (`public`: with the open ones,
    /// or without), the newest first and without templates: `limit` of them after the
    /// first `skipped`, each with its dates, currency and counts, and whether more
    /// follow. All of one moment.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn trips_in_short(
        &self,
        (user_id, public): (&str, PublicContainers),
        workspace_id: &str,
        page: (u64, u32),
    ) -> Result<(Vec<TripInShort>, bool), StoreError> {
        self.read_snapshot(async |snapshot| {
            let scope = snapshot.scope();
            let (trips, more) = page_of_trips(scope, (user_id, public), workspace_id, page).await?;
            if trips.is_empty() {
                return Ok((Vec::new(), more));
            }
            let sql = in_short_sql(scope, &trips)?;
            let mut rows: HashMap<String, ShortRow> = HashMap::with_capacity(trips.len());
            for row in scope.fetch_all(sql).await? {
                let short = ShortRow {
                    start_date: row.opt_text(1)?,
                    end_date: row.opt_text(2)?,
                    home_currency: row.opt_text(3)?,
                    notes: count(&row, 4, "notes")?,
                    expenses: count(&row, 5, "expenses")?,
                };
                rows.insert(row.id(0)?, short);
            }
            let trips = trips.into_iter().filter_map(|container| {
                let row = rows.remove(&container.id)?;
                Some(TripInShort {
                    container,
                    start_date: row.start_date,
                    end_date: row.end_date,
                    home_currency: row
                        .home_currency
                        .unwrap_or_else(|| TripSettings::default().home_currency),
                    notes: row.notes,
                    expenses: row.expenses,
                })
            });
            Ok((trips.collect(), more))
        })
        .await
    }

    /// The notes of the trip `trip_id` in their order without their bodies, which are
    /// not read: all of them, or the note `only` alone. Empty for a trip or a note that
    /// is not there.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`] if a row cannot be read.
    pub async fn trip_note_heads(
        &self,
        trip_id: &str,
        only: Option<&str>,
    ) -> Result<Vec<TripNoteHead>, StoreError> {
        self.with_conn(async |scope| {
            let sql = heads_sql(scope, trip_id, only)?;
            let rows = scope.fetch_all(sql).await?;
            let mut heads = rows.iter().map(head_of).collect::<Result<Vec<_>, _>>()?;
            heads.sort_by(|a, b| {
                let (a, b) = (&a.note, &b.note);
                a.order.cmp(&b.order).then_with(|| a.id.cmp(&b.id))
            });
            Ok(heads)
        })
        .await
    }

    /// The note `note_id` of the trip `trip_id` with its body, and the body's size.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the trip has no such note, and
    /// [`StoreError::Corrupt`] if it cannot be read.
    pub async fn trip_note(
        &self,
        trip_id: &str,
        note_id: &str,
    ) -> Result<TripNoteRead, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql([
                NOTE_COLUMNS,
                ", octet_length(b.body::text)::bigint",
                FROM_NOTES,
            ]);
            push_notes_of(&mut sql, scope, trip_id, Some(note_id))?;
            let row = scope
                .fetch_optional(sql)
                .await?
                .ok_or_else(|| StoreError::not_found("note"))?;
            let bytes = row.opt_int(9)?.unwrap_or_default();
            Ok(TripNoteRead {
                note: note_of(&row)?,
                body_bytes: usize::try_from(bytes).unwrap_or(usize::MAX),
            })
        })
        .await
    }
}
