//! Result-row decoding.

use fvoci_model::Body;
use fvoci_model::product_stats::UtcDay;
use serde::de::DeserializeOwned;
use serde_json::Value;
use sqlx::postgres::{PgRow, Postgres};
use sqlx::types::{Json, Uuid};
use sqlx::{Column as _, Row as _};

use super::time::{PgDate, PgExactTime, PgTime, PgTimeMicros};
use crate::error::StoreError;

/// A result row, read by column position.
///
/// The getters treat SQL `NULL` as the empty value of their type. The columns that may
/// be `NULL` are references that may be absent (a block's parent, a creator), and the
/// model spells "none" as the empty string.
#[derive(Debug)]
pub(crate) struct Row(pub(super) PgRow);

impl Row {
    /// Reads a text column.
    pub(crate) fn text(&self, index: usize) -> Result<String, StoreError> {
        let value: Option<String> = self.0.try_get(index)?;
        Ok(value.unwrap_or_default())
    }

    /// Reads a column of text or an identifier column, as the model holds both: text as
    /// it is, an identifier (`uuid`) in its canonical form. `NULL` reads as the empty
    /// string.
    fn text_or_id(&self, index: usize) -> Result<String, StoreError> {
        if <Uuid as sqlx::Type<Postgres>>::compatible(self.0.try_column(index)?.type_info()) {
            self.id(index)
        } else {
            self.text(index)
        }
    }

    /// Reads a text column that may be `NULL`, as `None`: for where no value and an
    /// empty one are told apart.
    pub(crate) fn opt_text(&self, index: usize) -> Result<Option<String>, StoreError> {
        Ok(self.0.try_get(index)?)
    }

    /// Reads a `text[]` column. `NULL` reads as an empty list.
    pub(crate) fn texts(&self, index: usize) -> Result<Vec<String>, StoreError> {
        let value: Option<Vec<String>> = self.0.try_get(index)?;
        Ok(value.unwrap_or_default())
    }

    /// Reads a 64-bit integer column that may be `NULL`, as `None`.
    pub(crate) fn opt_int(&self, index: usize) -> Result<Option<i64>, StoreError> {
        Ok(self.0.try_get(index)?)
    }

    /// Reads a 32-bit integer (`integer`) column.
    pub(crate) fn int32(&self, index: usize) -> Result<i32, StoreError> {
        let value: Option<i32> = self.0.try_get(index)?;
        Ok(value.unwrap_or_default())
    }

    /// Reads a 32-bit integer (`integer`) column that may be `NULL`, as `None`.
    pub(crate) fn opt_int32(&self, index: usize) -> Result<Option<i32>, StoreError> {
        Ok(self.0.try_get(index)?)
    }

    /// Reads a 16-bit integer (`smallint`) column.
    pub(crate) fn smallint(&self, index: usize) -> Result<i16, StoreError> {
        let value: Option<i16> = self.0.try_get(index)?;
        Ok(value.unwrap_or_default())
    }

    /// Reads a 16-bit integer (`smallint`) column that may be `NULL`, as `None`.
    pub(crate) fn opt_smallint(&self, index: usize) -> Result<Option<i16>, StoreError> {
        Ok(self.0.try_get(index)?)
    }

    /// Reads a PostgreSQL `date` column as a [`UtcDay`].
    pub(crate) fn utc_day(&self, index: usize) -> Result<UtcDay, StoreError> {
        let value: Option<PgDate> = self
            .0
            .try_get(index)
            .map_err(|error| decode_corrupt(error, "day"))?;
        value
            .map(|PgDate(day)| day)
            .ok_or_else(|| StoreError::Corrupt {
                column: "day",
                reason: format!("column {index} is NULL"),
            })
    }

    /// Reads an identifier column, a `uuid`, in its canonical text. `NULL` reads as the
    /// empty string, which is how the model says "none".
    pub(crate) fn id(&self, index: usize) -> Result<String, StoreError> {
        let value: Option<Uuid> = self.0.try_get(index)?;
        Ok(value.map_or_default(|uuid| uuid.hyphenated().to_string()))
    }

    /// Reads an identifier column that may be `NULL`, as `None`: for where no identifier
    /// is told apart from one (a reference its row outlived).
    pub(crate) fn opt_id(&self, index: usize) -> Result<Option<String>, StoreError> {
        let value: Option<Uuid> = self.0.try_get(index)?;
        Ok(value.map(|uuid| uuid.hyphenated().to_string()))
    }

    /// Reads a `timestamptz` column, in milliseconds since the Unix epoch.
    ///
    /// # Errors
    ///
    /// A time read here is one the row has: [`StoreError::Corrupt`] if it is `NULL`. A
    /// time that may be absent is read with [`Self::opt_time`].
    pub(crate) fn time(&self, index: usize) -> Result<i64, StoreError> {
        self.opt_time(index)?.ok_or_else(|| StoreError::Corrupt {
            column: "(a time)",
            reason: format!("column {index} is NULL"),
        })
    }

    /// Reads a time column that may be `NULL`, as `None`: a time that has not come (a
    /// notification not read yet, an upload still open).
    pub(crate) fn opt_time(&self, index: usize) -> Result<Option<i64>, StoreError> {
        let value: Option<PgTime> = self.0.try_get(index)?;
        Ok(value.map(|PgTime(millis)| millis))
    }

    /// Reads a `timestamptz` column at PostgreSQL's full microsecond resolution (raw
    /// microseconds since 2000-01-01 UTC), for exact keyset cursors.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`] if the column is `NULL`.
    pub(crate) fn exact_time(&self, index: usize) -> Result<i64, StoreError> {
        self.opt_exact_time(index)?
            .ok_or_else(|| StoreError::Corrupt {
                column: "(an exact time)",
                reason: format!("column {index} is NULL"),
            })
    }

    /// Reads a nullable `timestamptz` column at PostgreSQL's full microsecond resolution.
    pub(crate) fn opt_exact_time(&self, index: usize) -> Result<Option<i64>, StoreError> {
        let value: Option<PgExactTime> = self.0.try_get(index)?;
        Ok(value.map(|PgExactTime(raw)| raw))
    }

    /// Reads a `timestamptz` column in exact microseconds since the Unix epoch (for
    /// lossless keyset pagination cursors).
    pub(crate) fn time_micros(&self, index: usize) -> Result<i64, StoreError> {
        let value: Option<PgTimeMicros> = self.0.try_get(index)?;
        value
            .map(|PgTimeMicros(micros)| micros)
            .ok_or_else(|| StoreError::Corrupt {
                column: "(a time)",
                reason: format!("column {index} is NULL"),
            })
    }
    /// Reads a 64-bit integer column. Narrower integer columns must be cast to `BIGINT`
    /// in the query.
    pub(crate) fn int(&self, index: usize) -> Result<i64, StoreError> {
        let value: Option<i64> = self.0.try_get(index)?;
        Ok(value.unwrap_or_default())
    }

    /// Reads a `DOUBLE PRECISION` column.
    pub(crate) fn float(&self, index: usize) -> Result<f64, StoreError> {
        let value: Option<f64> = self.0.try_get(index)?;
        Ok(value.unwrap_or_default())
    }

    /// Reads a `DOUBLE PRECISION` column that may be `NULL`, as `None`.
    pub(crate) fn opt_float(&self, index: usize) -> Result<Option<f64>, StoreError> {
        Ok(self.0.try_get(index)?)
    }

    /// Reads a `bytea` column. `NULL` reads as no bytes.
    pub(crate) fn bytes(&self, index: usize) -> Result<Vec<u8>, StoreError> {
        let value: Option<Vec<u8>> = self.0.try_get(index)?;
        Ok(value.unwrap_or_default())
    }

    /// Reads a boolean column.
    pub(crate) fn bool(&self, index: usize) -> Result<bool, StoreError> {
        let value: Option<bool> = self.0.try_get(index)?;
        Ok(value.unwrap_or_default())
    }

    /// Reads a boolean column that may be `NULL`, as `None`.
    pub(crate) fn opt_bool(&self, index: usize) -> Result<Option<bool>, StoreError> {
        Ok(self.0.try_get(index)?)
    }

    /// Reads a JSON column directly into `T` without an intermediate [`Value`] tree.
    pub(crate) fn json_as<T: DeserializeOwned>(
        &self,
        index: usize,
        column: &'static str,
    ) -> Result<T, StoreError> {
        let value: Option<Json<T>> = self
            .0
            .try_get(index)
            .map_err(|error| decode_corrupt(error, column))?;
        match value {
            Some(Json(inner)) => Ok(inner),
            None => serde_json::from_str("null").map_err(|error| StoreError::Corrupt {
                column,
                reason: error.to_string(),
            }),
        }
    }

    /// Reads a nullable JSON column (`SQL NULL` or JSON `null`) directly into `Option<T>`.
    pub(crate) fn opt_json_as<T: DeserializeOwned>(
        &self,
        index: usize,
        column: &'static str,
    ) -> Result<Option<T>, StoreError> {
        let value: Option<Json<Option<T>>> = self
            .0
            .try_get(index)
            .map_err(|error| decode_corrupt(error, column))?;
        Ok(value.and_then(|Json(inner)| inner))
    }

    /// Reads an optional rich-text [`Body`] column (`SQL NULL` or JSON `null` -> `None`).
    pub(crate) fn opt_body(
        &self,
        index: usize,
        column: &'static str,
    ) -> Result<Option<Body>, StoreError> {
        Ok(match self.json(index, column)? {
            Value::Null => None,
            value => Some(Body::from_stored(value)),
        })
    }

    /// Reads a JSON column: `jsonb`, or a `json` value a statement makes.
    ///
    /// `NULL` reads as JSON `null`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`], naming `column`, if what the column holds does
    /// not decode as JSON, and [`StoreError::Database`] if there is no such column.
    pub(crate) fn json(&self, index: usize, column: &'static str) -> Result<Value, StoreError> {
        let value: Option<Value> = self
            .0
            .try_get(index)
            .map_err(|error| decode_corrupt(error, column))?;
        Ok(value.unwrap_or(Value::Null))
    }

    /// Reads a JSON column that holds an object. Anything else, including `null`, reads
    /// as an empty object.
    pub(crate) fn json_map(
        &self,
        index: usize,
        column: &'static str,
    ) -> Result<fvoci_model::JsonMap, StoreError> {
        match self.json(index, column)? {
            Value::Object(map) => Ok(map),
            _ => Ok(fvoci_model::JsonMap::new()),
        }
    }
}

fn decode_corrupt(error: sqlx::Error, column: &'static str) -> StoreError {
    match error {
        sqlx::Error::ColumnDecode { source, .. } => StoreError::Corrupt {
            column,
            reason: source.to_string(),
        },
        other => StoreError::from(other),
    }
}

/// A value read from a result row: a model type from the columns its query selects, or
/// a [`Column`] or a tuple of them from the first columns in their order.
pub(crate) trait FromRow: Sized {
    /// Reads the value.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a column is missing or of another type, and
    /// [`StoreError::Corrupt`] if what it holds is no value of `Self`.
    fn from_row(row: &Row) -> Result<Self, StoreError>;
}

/// A value of one column, read as [`Row`]'s getters read it: `NULL` as the empty value.
pub(crate) trait Column: Sized {
    /// Reads column `index`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if there is no such column or it is of another
    /// type.
    fn column(row: &Row, index: usize) -> Result<Self, StoreError>;
}

/// Text, or an identifier in its canonical form.
impl Column for String {
    fn column(row: &Row, index: usize) -> Result<Self, StoreError> {
        row.text_or_id(index)
    }
}

impl Column for i64 {
    fn column(row: &Row, index: usize) -> Result<Self, StoreError> {
        row.int(index)
    }
}

impl Column for f64 {
    fn column(row: &Row, index: usize) -> Result<Self, StoreError> {
        row.float(index)
    }
}

impl Column for bool {
    fn column(row: &Row, index: usize) -> Result<Self, StoreError> {
        row.bool(index)
    }
}

impl<T: Column> FromRow for T {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        T::column(row, 0)
    }
}

impl<A: Column, B: Column> FromRow for (A, B) {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        Ok((A::column(row, 0)?, B::column(row, 1)?))
    }
}

impl<A: Column, B: Column, C: Column> FromRow for (A, B, C) {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        Ok((A::column(row, 0)?, B::column(row, 1)?, C::column(row, 2)?))
    }
}

#[cfg(test)]
mod tests {
    use super::{Column, FromRow, Row};

    /// The one row of `select`.
    async fn row_of(select: &'static str) -> Row {
        let mut conn = crate::testing::connect_to_the_server().await;
        Row(sqlx::query(select)
            .fetch_one(&mut conn)
            .await
            .expect("a row"))
    }

    #[tokio::test]
    #[ignore = "needs PostgreSQL: cargo xtask test runs it"]
    async fn a_row_is_read_as_its_columns_in_order() {
        let row = row_of("SELECT 'a'::text, 2::bigint, true, 0.5::float8").await;
        let first: String = FromRow::from_row(&row).expect("read");
        assert_eq!(first, "a");
        let two: (String, i64) = FromRow::from_row(&row).expect("read");
        assert_eq!(two, ("a".to_owned(), 2));
        let three: (String, i64, bool) = FromRow::from_row(&row).expect("read");
        assert_eq!(three, ("a".to_owned(), 2, true));
        assert_eq!(f64::column(&row, 3).expect("read"), 0.5);
    }

    #[tokio::test]
    #[ignore = "needs PostgreSQL: cargo xtask test runs it"]
    async fn null_is_read_as_the_empty_value() {
        let row = row_of("SELECT NULL::text, NULL::bigint, NULL::boolean").await;
        let three: (String, i64, bool) = FromRow::from_row(&row).expect("read");
        assert_eq!(three, (String::new(), 0, false));
    }

    #[tokio::test]
    #[ignore = "needs PostgreSQL: cargo xtask test runs it"]
    async fn a_column_of_another_type_is_an_error() {
        let row = row_of("SELECT 'a'::text").await;
        assert!(<i64 as FromRow>::from_row(&row).is_err());
    }

    #[tokio::test]
    #[ignore = "needs PostgreSQL: cargo xtask test runs it"]
    async fn an_identifier_is_read_as_text_in_its_canonical_form() {
        let row = row_of("SELECT '01890000-0000-7000-8000-00000000000A'::uuid").await;
        let id: String = FromRow::from_row(&row).expect("read");
        assert_eq!(id, "01890000-0000-7000-8000-00000000000a");
    }
}
