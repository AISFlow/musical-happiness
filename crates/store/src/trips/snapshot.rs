//! A trip read whole in one snapshot (`REPEATABLE READ READ ONLY`), so that every part
//! is of the same moment: its settings, travelers, and expenses with their splits in one
//! statement, each a JSON aggregate of a subquery, and its notes with their bodies as
//! rows of a second. A note's body may be as large as a body may be (8 MiB), so the notes
//! are not aggregated: 200 of them would pass the largest value PostgreSQL makes of one
//! `jsonb` (256 MiB).

use fvoci_model::{Block, BlockType, Body, TripExpense, TripNote, TripSettings, TripTraveler};
use serde::Deserialize;
use serde_json::Value;

use crate::Store;
use crate::db::{Id, Row, Scope, Sql};
use crate::error::StoreError;

/// A trip as one snapshot reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct TripRead {
    /// The settings; the defaults if the trip has no row of them.
    pub settings: TripSettings,
    /// Travelers ordered by `(sortOrder, id)`.
    pub travelers: Vec<TripTraveler>,
    /// The notes in their order (`(order, id)`), with their bodies as stored.
    pub notes: Vec<TripNote>,
    /// Expenses ordered by `(expenseDate, createdAt, id)`, with their splits.
    pub expenses: Vec<TripExpense>,
}

/// A trip but its notes, as one statement reads it: its settings, travelers, and
/// expenses with their splits, all of one moment.
#[derive(Debug, Clone, PartialEq)]
pub struct TripRecords {
    /// The settings; the defaults if the trip has no row of them.
    pub settings: TripSettings,
    /// Travelers ordered by `(sortOrder, id)`.
    pub travelers: Vec<TripTraveler>,
    /// Expenses ordered by `(expenseDate, createdAt, id)`, with their splits.
    pub expenses: Vec<TripExpense>,
}

/// A time column in milliseconds since the Unix epoch, as `Row::time` reads one.
macro_rules! millis {
    ($column:literal) => {
        concat!("(floor(extract(epoch FROM ", $column, ") * 1000))::bigint")
    };
}

const SETTINGS: &str = concat!(
    "(SELECT jsonb_build_object('containerId', s.container_id, 'startDate', s.start_date, \
     'endDate', s.end_date, 'homeCurrency', s.home_currency, \
     'defaultTripCurrency', s.default_trip_currency, 'exchangeRates', s.exchange_rates_json, \
     'budgetHomeMinor', s.budget_home_minor, 'allowExternalGeo', s.allow_external_geo, \
     'shareHideExpenses', s.share_hide_expenses, \
     'shareHideSensitiveNotes', s.share_hide_sensitive_notes, 'updatedAt', ",
    millis!("s.updated_at"),
    ") FROM trip_settings s WHERE s.container_id = t.id AND s.org_id = t.org_id)"
);

const TRAVELERS: &str = concat!(
    "(SELECT COALESCE(jsonb_agg(jsonb_build_object('id', r.id, 'containerId', r.container_id, \
     'sortOrder', r.sort_order, 'name', r.name, 'userId', r.user_id, 'role', r.role, \
     'activeFrom', r.active_from, 'activeUntil', r.active_until, 'createdAt', ",
    millis!("r.created_at"),
    ", 'updatedAt', ",
    millis!("r.updated_at"),
    ") ORDER BY r.sort_order, r.id), '[]'::jsonb) \
     FROM trip_travelers r WHERE r.container_id = t.id AND r.org_id = t.org_id)"
);

const EXPENSES: &str = concat!(
    "(SELECT COALESCE(jsonb_agg(jsonb_build_object('id', e.id, 'containerId', e.container_id, \
     'expenseDate', e.expense_date, 'category', e.category, 'title', e.title, \
     'paidByTravelerId', e.paid_by_traveler_id, 'amountMinor', e.amount_minor, \
     'currency', e.currency, 'splitMode', e.split_mode, 'notes', e.notes, \
     'fileIds', e.file_ids_json, 'createdAt', ",
    millis!("e.created_at"),
    ", 'updatedAt', ",
    millis!("e.updated_at"),
    ", 'splits', (SELECT COALESCE(jsonb_agg(jsonb_build_object('travelerId', p.traveler_id, \
     'shareMinor', p.share_minor, 'weight', p.weight) ORDER BY p.traveler_id), '[]'::jsonb) \
     FROM trip_expense_splits p WHERE p.org_id = e.org_id AND p.expense_id = e.id)) \
     ORDER BY e.expense_date, e.created_at, e.id), '[]'::jsonb) \
     FROM trip_expenses e WHERE e.container_id = t.id AND e.org_id = t.org_id)"
);

/// The columns of a note's page that [`note_of`] reads.
const NOTE_COLUMNS: &str = "SELECT b.id, b.container_id, b.title, b.fields, b.body, \
     b.created_by, b.modified_by, b.created_at, b.updated_at FROM blocks b WHERE b.container_id = ";

/// The note of a row of [`notes_sql`], its body as stored.
fn note_of(row: &Row) -> Result<TripNote, StoreError> {
    Ok(TripNote::from(Block {
        id: row.id(0)?,
        container_id: row.id(1)?,
        block_type: BlockType::Page,
        title: row.text(2)?,
        fields: row.json_map(3, "fields")?,
        body: match row.json(4, "body")? {
            Value::Null => None,
            document => Some(Body::from_stored(document)),
        },
        created_by: row.id(5)?,
        modified_by: row.id(6)?,
        created_at: row.time(7)?,
        updated_at: row.time(8)?,
        ..Block::default()
    }))
}

/// Reads `value`, one part of the statement's row, as `T`.
fn part<T: for<'de> Deserialize<'de>>(value: Value, column: &'static str) -> Result<T, StoreError> {
    serde_json::from_value(value).map_err(|error| StoreError::Corrupt {
        column,
        reason: error.to_string(),
    })
}

/// The statement that reads the trip `trip_id` but its notes: its settings, travelers
/// and expenses.
pub(crate) fn read_trip_sql(scope: &Scope<'_>, trip_id: &str) -> Result<Sql, StoreError> {
    let mut sql = scope.sql(["SELECT ", SETTINGS, ", ", TRAVELERS, ", ", EXPENSES]);
    sql.push(" FROM containers t WHERE t.id = ")
        .bind(Id(trip_id))
        .push_bind(" AND t.org_id = ", scope.org()?)
        .push(" AND t.kind = 'trip'");
    Ok(sql)
}

/// The statement that reads the notes of the trip `trip_id`: the pages at its top, a
/// row each.
pub(crate) fn notes_sql(scope: &Scope<'_>, trip_id: &str) -> Result<Sql, StoreError> {
    let mut sql = scope.sql(NOTE_COLUMNS);
    sql.bind(Id(trip_id))
        .push_bind(" AND b.org_id = ", scope.org()?)
        .push(" AND b.type = 'page' AND b.parent_id IS NULL");
    Ok(sql)
}

/// Reads the trip `trip_id` but its notes ([`TripRecords`]) in `scope`: one statement.
async fn read_records(scope: &mut Scope<'_>, trip_id: &str) -> Result<TripRecords, StoreError> {
    let sql = read_trip_sql(scope, trip_id)?;
    let row = scope
        .fetch_optional(sql)
        .await?
        .ok_or_else(|| StoreError::not_found("trip"))?;
    let settings = match row.json(0, "trip_settings")? {
        Value::Null => TripSettings {
            container_id: trip_id.to_owned(),
            ..TripSettings::default()
        },
        value => part(value, "trip_settings")?,
    };
    Ok(TripRecords {
        settings,
        travelers: part(row.json(1, "trip_travelers")?, "trip_travelers")?,
        expenses: part(row.json(2, "trip_expenses")?, "trip_expenses")?,
    })
}

/// Reads the trip `trip_id` whole ([`TripRead`]) in `scope`, which is to be one
/// snapshot: its two statements see the same moment.
async fn read_trip(scope: &mut Scope<'_>, trip_id: &str) -> Result<TripRead, StoreError> {
    let records = read_records(scope, trip_id).await?;
    let sql = notes_sql(scope, trip_id)?;
    let mut notes = scope
        .fetch_all(sql)
        .await?
        .iter()
        .map(note_of)
        .collect::<Result<Vec<TripNote>, StoreError>>()?;
    notes.sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.id.cmp(&b.id)));
    Ok(TripRead {
        settings: records.settings,
        travelers: records.travelers,
        notes,
        expenses: records.expenses,
    })
}

impl Store {
    /// Reads a trip whole in one snapshot: its settings, travelers, notes and expenses
    /// as of one moment.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if `trip_id` is not a live `Trip`, and
    /// [`StoreError::Corrupt`] if a part cannot be read.
    pub async fn read_trip(&self, trip_id: &str) -> Result<TripRead, StoreError> {
        self.read_snapshot(async |snapshot| read_trip(snapshot.scope(), trip_id).await)
            .await
    }

    /// Reads a trip but its notes in one statement: its settings, travelers, and
    /// expenses with their splits as of one moment, without the notes' bodies (up to
    /// 8 MiB each) that [`Store::read_trip`] holds.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if `trip_id` is not a live `Trip`, and
    /// [`StoreError::Corrupt`] if a part cannot be read.
    pub async fn read_trip_records(&self, trip_id: &str) -> Result<TripRecords, StoreError> {
        self.with_conn(async |scope| read_records(scope, trip_id).await)
            .await
    }
}
