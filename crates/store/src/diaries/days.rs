//! The days of a diary that have an entry: the rows of `diary_days`, kept beside the
//! blocks, and what reads them.

use std::fmt;

use fvoci_model::{
    Block, BlockError, BlockType, DiaryDate, DiaryDay, DiaryRun, MonthDay, entry_date, entry_mood,
};

use crate::block_derived::Refreshing;
use crate::blocks;
use crate::db::{Id, Param, Scope, Sql};
use crate::{Store, StoreError};

impl Store {
    /// The entries of the diary whose day is `at` in any year, the latest year first.
    /// The rows of the days say which they are: no other entry of the diary is read.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn get_diary_entries_on(
        &self,
        diary_id: &str,
        at: MonthDay,
    ) -> Result<Vec<Block>, StoreError> {
        self.with_conn(async |scope| {
            let sql = entries_on(scope, diary_id, at);
            blocks::fetch_blocks(scope, sql).await
        })
        .await
    }

    /// The days of the diary that have an entry, from `from` to `to` (each included;
    /// `None` for no bound), the earliest first: the day, its entry and its mood, read
    /// from the rows of the days and from no entry.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails, and [`StoreError::Corrupt`]
    /// if a row holds what is no day or no mood.
    pub async fn get_diary_days(
        &self,
        diary_id: &str,
        from: Option<DiaryDate>,
        to: Option<DiaryDate>,
    ) -> Result<Vec<DiaryDay>, StoreError> {
        self.with_conn(async |scope| {
            let sql = days_between(scope, diary_id, from, to);
            let mut days = Vec::new();
            for row in &scope.fetch_all(sql).await? {
                let date = row.text(0)?;
                days.push(DiaryDay {
                    date: date.parse().map_err(|error| corrupt("day", &date, error))?,
                    entry_id: row.id(1)?,
                    mood: match row.opt_text(2)? {
                        Some(mood) => Some(
                            mood.parse()
                                .map_err(|error| corrupt("mood", &mood, error))?,
                        ),
                        None => None,
                    },
                });
            }
            Ok(days)
        })
        .await
    }

    /// The runs of the diary's written days ([`DiaryRun`]), the earliest first, made of
    /// the days alone: of the rows of the days, only their days are read, and no entry;
    /// the database puts them together, and answers a row a run.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails, and [`StoreError::Corrupt`]
    /// if a row holds what is no day or a run count that does not fit in a `u32`.
    pub async fn get_diary_runs(&self, diary_id: &str) -> Result<Vec<DiaryRun>, StoreError> {
        self.with_conn(async |scope| {
            let rows = scope.fetch_all(runs_of(scope, diary_id)).await?;
            rows.iter()
                .map(|row| {
                    let day = |at: usize| -> Result<DiaryDate, StoreError> {
                        let text = row.text(at)?;
                        text.parse().map_err(|error| corrupt("day", &text, error))
                    };
                    let count = row.int(2)?;
                    let days =
                        u32::try_from(count).map_err(|error| corrupt("COUNT(*)", count, error))?;
                    Ok(DiaryRun {
                        from: day(0)?,
                        to: day(1)?,
                        days,
                    })
                })
                .collect()
        })
        .await
    }
}

/// The query of [`Store::get_diary_entries_on`].
fn entries_on(scope: &Scope<'_>, diary_id: &str, at: MonthDay) -> Sql {
    let mut sql = blocks::select_blocks(scope);
    sql.push_bind(" WHERE container_id = ", Id(diary_id))
        .push(" AND id IN (SELECT d.entry_id FROM diary_days AS d WHERE d.container_id = ")
        .bind(Id(diary_id))
        .push_bind(" AND d.month_day = ", at.to_string())
        // The title of an entry is its day, and days compare as their texts do.
        .push(") ORDER BY title DESC");
    sql
}

/// The query of [`Store::get_diary_days`].
fn days_between(
    scope: &Scope<'_>,
    diary_id: &str,
    from: Option<DiaryDate>,
    to: Option<DiaryDate>,
) -> Sql {
    let mut sql = scope.sql("SELECT day, entry_id, mood FROM diary_days WHERE container_id = ");
    sql.bind(Id(diary_id));
    if let Some(from) = from {
        sql.push_bind(" AND day >= ", from.to_string());
    }
    if let Some(to) = to {
        sql.push_bind(" AND day <= ", to.to_string());
    }
    sql.push(" ORDER BY day");
    sql
}

/// A value read from `diary_days` (a column, or the `COUNT(*)` of a run) that is not
/// what it must be: the value, and why.
fn corrupt(column: &'static str, value: impl fmt::Debug, error: impl fmt::Display) -> StoreError {
    StoreError::Corrupt {
        column,
        reason: format!("a read of diary_days yielded {value:?} for {column}: {error}"),
    }
}

/// The query of [`Store::get_diary_runs`]: the days alone, which the key of the table
/// holds in their order, each less its place in that order. That is the same number for
/// the days of one run, which is how they are put together.
fn runs_of(scope: &Scope<'_>, diary_id: &str) -> Sql {
    let mut sql = scope.sql(
        "SELECT MIN(day), MAX(day), CAST(COUNT(*) AS BIGINT) FROM (SELECT day, \
         day::date - CAST(ROW_NUMBER() OVER (ORDER BY day) AS INTEGER) AS run \
         FROM diary_days WHERE container_id = ",
    );
    sql.bind(Id(diary_id))
        .push(") AS written GROUP BY run ORDER BY MIN(day)");
    sql
}

#[cfg(any(test, feature = "test-util"))]
impl Store {
    /// How the database answers [`Store::get_diary_entries_on`],
    /// [`Store::get_diary_days`] and [`Store::get_diary_runs`] for these: the lines of
    /// the plan of each, the very statements the three run. On PostgreSQL the
    /// statements are run, and the plan says what they read. For the tests that a day
    /// is found without reading the diary.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn plans_of_diary_reads(
        &self,
        diary_id: &str,
        at: MonthDay,
        from: DiaryDate,
        to: DiaryDate,
    ) -> Result<[Vec<String>; 3], StoreError> {
        self.with_conn(async |scope| {
            let mut plans: [Vec<String>; 3] = Default::default();
            let queries = [
                entries_on(scope, diary_id, at),
                days_between(scope, diary_id, Some(from), Some(to)),
                runs_of(scope, diary_id),
            ];
            for (plan, query) in plans.iter_mut().zip(queries) {
                for row in &scope.fetch_all(query.explained()).await? {
                    plan.push(row.text(0)?);
                }
            }
            Ok(plans)
        })
        .await
    }
}

/// The entry the diary has of `day`, if it has one.
pub(super) async fn entry_of_day(
    scope: &mut Scope<'_>,
    diary_id: &str,
    day: &str,
) -> Result<Option<String>, StoreError> {
    let mut sql = scope.sql("SELECT entry_id FROM diary_days WHERE container_id = ");
    sql.bind(Id(diary_id)).push_bind(" AND day = ", day);
    scope.first(sql).await
}

/// Brings the row of the day of `block` up to it, as it was just stored, if it is an
/// entry: a new row for an entry that had none (a new entry, one back from the trash,
/// one that came with an archive), and its mood for one that had. Nothing is done for a
/// block of another type.
///
/// The block's container is held by whoever stores a block, so the day that is found
/// free here is free when the row is put down; the key of the table holds it besides.
///
/// # Errors
///
/// Returns [`StoreError::InvalidBlock`] with [`BlockError::DayTaken`] if another entry
/// of the diary has the day, and with [`BlockError::EntryDateChanges`] if the entry is
/// stored with another day than it had.
pub(crate) async fn refresh(
    scope: &mut Scope<'_>,
    block: &Block,
    _: Refreshing,
) -> Result<(), StoreError> {
    if block.block_type != BlockType::Entry {
        return Ok(());
    }
    let invalid = |source| StoreError::InvalidBlock {
        id: block.id.clone(),
        source,
    };
    let date = entry_date(block).ok_or_else(|| {
        invalid(BlockError::InvalidEntryField {
            field: fvoci_model::ENTRY_DATE_FIELD,
            expected: "a day, as `2026-11-21`",
        })
    })?;
    let day = date.to_string();
    let mood = entry_mood(block).map(|mood| mood.as_str().to_owned());
    let mut sql = scope.sql("SELECT day, mood FROM diary_days WHERE entry_id = ");
    sql.bind(Id(&block.id));
    if let Some(row) = scope.fetch_optional(sql).await? {
        if row.text(0)? != day {
            return Err(invalid(BlockError::EntryDateChanges));
        }
        // Most writes of an entry are of its body, and leave its row as it is.
        if row.opt_text(1)? != mood {
            let mut sql = scope.sql("UPDATE diary_days SET mood = ");
            sql.bind(Param::OptText(mood))
                .push_bind(" WHERE entry_id = ", Id(&block.id));
            scope.execute(sql).await?;
        }
        return Ok(());
    }
    if entry_of_day(scope, &block.container_id, &day)
        .await?
        .is_some()
    {
        return Err(invalid(BlockError::DayTaken { date: day }));
    }
    let mut sql =
        scope.sql("INSERT INTO diary_days (container_id, day, month_day, entry_id, mood) VALUES (");
    sql.bind(Id(&block.container_id))
        .push_bind(", ", day)
        .push_bind(", ", date.month_day().to_string())
        .push_bind(", ", Id(&block.id))
        .push_bind(", ", Param::OptText(mood))
        .push(")");
    scope.execute(sql).await?;
    Ok(())
}
