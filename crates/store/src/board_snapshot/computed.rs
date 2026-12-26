//! What a board's computed values are made of ([`Store::board_computed_source`]): its
//! cards and the reader's own logged time, read in one snapshot; the same of any board
//! for a formula's preview ([`Store::board_preview_source`]); and the logged time alone
//! ([`Store::board_logged_time`]), for cards read already.

use std::collections::HashMap;

use fvoci_model::computed::{BoardSource, CardSource};
use fvoci_model::{BlockType, CARDS_PER_BOARD, JsonMap, TEMPLATE_FIELD, UserSettings, is_id};
use serde_json::Value;

use crate::Store;
use crate::blocks::OLDEST_FIRST;
use crate::containers;
use crate::db::{Id, Scope};
use crate::error::StoreError;

/// Whether a board that computes nothing is read for its computed values.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reading {
    /// Only a board with a formula or a rollup: nothing of one without.
    IfComputing,
    /// Any board: a formula's preview reads the properties it names on a board that
    /// computes nothing yet.
    Always,
}

impl Store {
    /// The board's card properties and rule of done, and its cards that are no
    /// templates, oldest first and at most
    /// [`CARDS_PER_BOARD`] of them, and the milliseconds `user_id` logged on each in
    /// finished time entries of the board: theirs alone, as time entries are only their
    /// owner's; nothing for a board without formulas or rollups. Read in one snapshot of the handle's organization, behind its wall, so a
    /// rollup never sums cards of one moment against time of another.
    ///
    /// # Errors
    ///
    /// Returns the database's error, or [`StoreError::Corrupt`] for a row that cannot be
    /// read.
    pub async fn board_computed_source(
        &self,
        board_id: &str,
        user_id: &str,
    ) -> Result<(BoardSource, UserSettings), StoreError> {
        self.computed_source(board_id, user_id, Reading::IfComputing)
            .await
    }

    /// What a formula is previewed on: [`Self::board_computed_source`] of the board
    /// whether it computes anything yet or not, so that the first formula of a board
    /// reads the properties and cards it names.
    ///
    /// # Errors
    ///
    /// As [`Self::board_computed_source`].
    pub async fn board_preview_source(
        &self,
        board_id: &str,
        user_id: &str,
    ) -> Result<(BoardSource, UserSettings), StoreError> {
        self.computed_source(board_id, user_id, Reading::Always)
            .await
    }

    /// The milliseconds `user_id` logged on each card of the board `board_id` in finished
    /// time entries, by card identifier, as [`Self::board_computed_source`] reads them:
    /// for computed values of cards read already, as an export reads them.
    ///
    /// # Errors
    ///
    /// Returns the database's error, or [`StoreError::Corrupt`] for a row that cannot be
    /// read.
    pub async fn board_logged_time(
        &self,
        board_id: &str,
        user_id: &str,
    ) -> Result<HashMap<String, i64>, StoreError> {
        if !is_id(board_id) || !is_id(user_id) {
            return Ok(HashMap::new());
        }
        self.read_snapshot(async |snapshot| logged_time(snapshot.scope(), board_id, user_id).await)
            .await
    }

    async fn computed_source(
        &self,
        board_id: &str,
        user_id: &str,
        reading: Reading,
    ) -> Result<(BoardSource, UserSettings), StoreError> {
        if !is_id(board_id) || !is_id(user_id) {
            return Ok((BoardSource::default(), UserSettings::default()));
        }
        self.read_snapshot(async |snapshot| {
            let scope = snapshot.scope();
            let Some(board) = containers::find_container(scope, board_id).await? else {
                return Ok((BoardSource::default(), UserSettings::default()));
            };
            // A board that computes nothing reads no cards or settings for it, but for a preview.
            if reading == Reading::IfComputing
                && !board
                    .card_properties
                    .iter()
                    .any(|definition| definition.property_type.is_computed())
            {
                return Ok((BoardSource::default(), UserSettings::default()));
            }
            let settings = crate::users::stored_settings(scope, user_id).await?;
            let mut sql = scope
                .sql(["SELECT id, parent_id, fields, created_at, updated_at FROM blocks WHERE "]);
            sql.push_bind("container_id = ", Id(board_id))
                .push_bind(" AND type = ", BlockType::Card.as_str())
                .push(" AND ")
                .push(&scope.json_is_not_true("fields", TEMPLATE_FIELD))
                .push(OLDEST_FIRST)
                .push_bind(" LIMIT ", i64::from(CARDS_PER_BOARD));
            let mut cards = Vec::new();
            for row in scope.fetch_all(sql).await? {
                let mut fields = row.json_map(2, "fields")?;
                let properties = match fields.0.remove("properties") {
                    Some(Value::Object(properties)) => properties.into(),
                    _ => JsonMap::new(),
                };
                cards.push(CardSource {
                    id: row.id(0)?,
                    parent_id: row.opt_id(1)?.unwrap_or_default(),
                    properties,
                    created_at: row.time(3)?,
                    updated_at: row.time(4)?,
                });
            }
            let source = BoardSource {
                definitions: board.card_properties,
                done_when: board.done_when,
                cards,
                logged: logged_time(scope, board_id, user_id).await?,
            };
            Ok((source, settings))
        })
        .await
    }
}

/// The milliseconds `user_id` logged on each card of the board in finished time entries
/// (theirs alone, as time entries are only their owner's), by card identifier.
async fn logged_time(
    scope: &mut Scope<'_>,
    board_id: &str,
    user_id: &str,
) -> Result<HashMap<String, i64>, StoreError> {
    let mut sql = scope.sql(["SELECT block_id, \
         round(EXTRACT(EPOCH FROM sum(ended_at - started_at)) * 1000)::bigint \
         FROM time_entries WHERE "]);
    sql.push_bind("user_id = ", Id(user_id))
        .push_bind(" AND container_id = ", Id(board_id))
        .push(" AND block_id IS NOT NULL AND ended_at IS NOT NULL GROUP BY block_id");
    let mut logged = HashMap::new();
    for row in scope.fetch_all(sql).await? {
        logged.insert(row.id(0)?, row.int(1)?);
    }
    Ok(logged)
}
