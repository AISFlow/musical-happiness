//! A trip read whole in one statement: its settings, travelers, notes with their bodies,
//! and expenses with their splits, each part a JSON aggregate of one subquery, so that
//! every part is of the same moment and the database is asked once.

use fvoci_model::{Block, BlockType, JsonMap, TripExpense, TripNote, TripSettings, TripTraveler};
use serde::Deserialize;
use serde_json::Value;

use crate::Store;
use crate::db::{Id, Scope, Sql};
use crate::error::StoreError;

/// A trip as one statement reads it.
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

const NOTES: &str = concat!(
    "(SELECT COALESCE(jsonb_agg(jsonb_build_object('id', b.id, 'containerId', b.container_id, \
     'title', b.title, 'fields', b.fields, 'body', b.body, \
     'createdBy', COALESCE(b.created_by::text, ''), \
     'modifiedBy', COALESCE(b.modified_by::text, ''), 'createdAt', ",
    millis!("b.created_at"),
    ", 'updatedAt', ",
    millis!("b.updated_at"),
    ")), '[]'::jsonb) FROM blocks b WHERE b.container_id = t.id AND b.org_id = t.org_id \
     AND b.type = 'page' AND b.parent_id IS NULL)"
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

/// A note's page as [`NOTES`] gives it: its body as stored, which is read as it is.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NoteJson {
    id: String,
    container_id: String,
    title: String,
    fields: JsonMap,
    body: Option<Value>,
    created_by: String,
    modified_by: String,
    created_at: i64,
    updated_at: i64,
}

impl From<NoteJson> for TripNote {
    fn from(note: NoteJson) -> Self {
        Self::from(Block {
            id: note.id,
            container_id: note.container_id,
            block_type: BlockType::Page,
            title: note.title,
            fields: note.fields,
            body: note
                .body
                .filter(|body| !body.is_null())
                .map(fvoci_model::Body::from_stored),
            created_by: note.created_by,
            modified_by: note.modified_by,
            created_at: note.created_at,
            updated_at: note.updated_at,
            ..Block::default()
        })
    }
}

/// Reads `value`, one part of the statement's row, as `T`.
fn part<T: for<'de> Deserialize<'de>>(value: Value, column: &'static str) -> Result<T, StoreError> {
    serde_json::from_value(value).map_err(|error| StoreError::Corrupt {
        column,
        reason: error.to_string(),
    })
}

/// The one statement that reads the trip `trip_id` whole.
pub(crate) fn read_trip_sql(scope: &Scope<'_>, trip_id: &str) -> Result<Sql, StoreError> {
    let mut sql = scope.sql([
        "SELECT ", SETTINGS, ", ", TRAVELERS, ", ", NOTES, ", ", EXPENSES,
    ]);
    sql.push(" FROM containers t WHERE t.id = ")
        .bind(Id(trip_id))
        .push_bind(" AND t.org_id = ", scope.org()?)
        .push(" AND t.kind = 'trip'");
    Ok(sql)
}

/// Reads the trip `trip_id` whole in one statement ([`TripRead`]).
pub(super) async fn read_trip(
    scope: &mut Scope<'_>,
    trip_id: &str,
) -> Result<TripRead, StoreError> {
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
    let mut notes: Vec<TripNote> = part::<Vec<NoteJson>>(row.json(2, "blocks")?, "blocks")?
        .into_iter()
        .map(TripNote::from)
        .collect();
    notes.sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.id.cmp(&b.id)));
    Ok(TripRead {
        settings,
        travelers: part(row.json(1, "trip_travelers")?, "trip_travelers")?,
        notes,
        expenses: part(row.json(3, "trip_expenses")?, "trip_expenses")?,
    })
}

impl Store {
    /// Reads a trip whole in one statement: its settings, travelers, notes and expenses
    /// as of one moment.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if `trip_id` is not a live `Trip`, and
    /// [`StoreError::Corrupt`] if a part cannot be read.
    pub async fn read_trip(&self, trip_id: &str) -> Result<TripRead, StoreError> {
        self.with_conn(async |scope| read_trip(scope, trip_id).await)
            .await
    }
}
