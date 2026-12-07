//! What a board's computed values are made of ([`Store::board_computed_source`]): its
//! cards and the reader's own logged time, read in one snapshot.

use std::collections::HashMap;

use fvoci_model::computed::{BoardSource, CardSource};
use fvoci_model::{BlockType, CARDS_PER_BOARD, JsonMap, TEMPLATE_FIELD, is_id};
use serde_json::Value;

use crate::Store;
use crate::blocks::OLDEST_FIRST;
use crate::containers;
use crate::db::Id;
use crate::error::StoreError;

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
    ) -> Result<BoardSource, StoreError> {
        if !is_id(board_id) || !is_id(user_id) {
            return Ok(BoardSource::default());
        }
        self.read_snapshot(async |snapshot| {
            let scope = snapshot.scope();
            let Some(board) = containers::find_container(scope, board_id).await? else {
                return Ok(BoardSource::default());
            };
            // A board that computes nothing reads no cards for it.
            if !board
                .card_properties
                .iter()
                .any(|definition| definition.property_type.is_computed())
            {
                return Ok(BoardSource::default());
            }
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
                let fields = row.json_map(2, "fields")?;
                let properties = match fields.get("properties") {
                    Some(Value::Object(properties)) => properties.clone(),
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
            Ok(BoardSource {
                definitions: board.card_properties,
                done_when: board.done_when,
                cards,
                logged,
            })
        })
        .await
    }
}
