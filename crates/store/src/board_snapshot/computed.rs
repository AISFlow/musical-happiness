//! What a board's computed values are made of ([`Store::board_computed_source`]): its
//! cards, the reader's own logged time and what they read of the cards of other boards
//! that its rollups gather, read in one snapshot; the same of any board for a formula's
//! preview ([`Store::board_preview_source`]); and of cards read already
//! ([`Store::board_source_of_cards`]).

use std::collections::{BTreeSet, HashMap};

use fvoci_model::computed::{
    BoardSource, CardSource, LINKED_CARDS_MAX, LINKED_NAMES_MAX, LinkedBoard, LinkedBoards,
    linked_card_ids, reads_stored_values, rolled_up_boards,
};
use fvoci_model::{
    BlockType, CARDS_PER_BOARD, Container, ContainerKinds, JsonMap, PublicContainers,
    TEMPLATE_FIELD, UserSettings, is_id,
};
use serde_json::Value;

use crate::Store;
use crate::blocks::OLDEST_FIRST;
use crate::containers;
use crate::db::{Id, Ids, Scope};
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
    /// owner's; and, where its rollups gather linked cards, those of the boards of its
    /// workspace that `user_id` reads. Nothing for a board without formulas or rollups.
    /// Read in one snapshot of the handle's organization, behind its wall, so a rollup
    /// never sums cards of one moment against time of another.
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

    /// [`Self::board_computed_source`] of `cards`, the cards of `board` read already, as
    /// an export reads them: the logged time and the linked cards are read beside them.
    ///
    /// # Errors
    ///
    /// Returns the database's error, or [`StoreError::Corrupt`] for a row that cannot be
    /// read.
    pub async fn board_source_of_cards(
        &self,
        board: &Container,
        cards: Vec<CardSource>,
        user_id: &str,
    ) -> Result<BoardSource, StoreError> {
        // Nobody's identifier logged no time and reads no board: the rest computes as ever.
        let (logged, linked) = if is_id(&board.id) && is_id(user_id) {
            self.read_snapshot(async |snapshot| {
                let scope = snapshot.scope();
                let logged = logged_time(scope, &board.id, user_id).await?;
                Ok((logged, linked_boards(scope, board, &cards, user_id).await?))
            })
            .await?
        } else {
            (HashMap::new(), LinkedBoards::new())
        };
        Ok(BoardSource {
            id: board.id.clone(),
            definitions: board.card_properties.clone(),
            done_when: board.done_when.clone(),
            cards,
            logged,
            linked,
        })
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
            let logged = logged_time(scope, board_id, user_id).await?;
            let linked = linked_boards(scope, &board, &cards, user_id).await?;
            let source = BoardSource {
                id: board.id,
                definitions: board.card_properties,
                done_when: board.done_when,
                cards,
                logged,
                linked,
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

/// What `user_id` reads of the boards whose cards the rollups of `board` gather, with
/// those of their cards that `cards` name: the boards of its workspace they may read, as
/// their list of boards holds them, and nothing that tells of another. Two statements at
/// most however many relations there are, none for a board that gathers no linked cards
/// but its own.
///
/// Together at most [`LINKED_CARDS_MAX`] cards that are there: the boards are read in the
/// order of their identifiers, and the one that goes past it is [`LinkedBoard::TooMany`]
/// with those after it.
async fn linked_boards(
    scope: &mut Scope<'_>,
    board: &Container,
    cards: &[CardSource],
    user_id: &str,
) -> Result<LinkedBoards, StoreError> {
    let definitions = &board.card_properties;
    let named: Vec<&str> = rolled_up_boards(definitions, &board.id)
        .into_iter()
        .collect();
    if named.is_empty() {
        return Ok(LinkedBoards::new());
    }
    let mut sql = containers::select_containers_of_user(
        scope,
        user_id,
        PublicContainers::Include,
        ContainerKinds::BOARDS,
    );
    sql.push_bind(" AND b.workspace_id = ", Id(&board.workspace_id))
        .push_bind(" AND b.id = ANY(", Ids(&named))
        .push(") ORDER BY b.id");
    let mut linked = LinkedBoards::new();
    let mut wanted: BTreeSet<&str> = BTreeSet::new();
    // The boards of which a rollup reads what their cards store.
    let mut of_values: Vec<String> = Vec::new();
    for row in scope.fetch_all(sql).await? {
        let other = containers::container_from_row_at(&row, 0)?;
        // What is left of the bound once the boards before it took theirs.
        let left = LINKED_NAMES_MAX.saturating_sub(wanted.len());
        let read = match linked_card_ids(definitions, cards, &other.id, left) {
            Some(ids) => {
                wanted.extend(ids);
                if reads_stored_values(definitions, &other) {
                    of_values.push(other.id.clone());
                }
                LinkedBoard::Read {
                    definitions: other.card_properties,
                    done_when: other.done_when,
                    cards: Vec::new(),
                }
            }
            None => LinkedBoard::TooMany,
        };
        linked.insert(other.id, read);
    }
    if wanted.is_empty() {
        return Ok(linked);
    }
    let boards: Vec<&str> = linked
        .iter()
        .filter(|(_, board)| **board != LinkedBoard::TooMany)
        .map(|(id, _)| id.as_str())
        .collect();
    let wanted: Vec<&str> = wanted.into_iter().collect();
    let of_values: Vec<&str> = of_values.iter().map(String::as_str).collect();
    let mut sql = scope.sql("SELECT id, container_id, CASE WHEN container_id = ANY(");
    sql.bind(Ids(&of_values))
        .push_bind(
            ") THEN fields -> 'properties' END, created_at, updated_at FROM blocks \
             WHERE id = ANY(",
            Ids(&wanted),
        )
        .push_bind(") AND container_id = ANY(", Ids(&boards))
        .push_bind(") AND type = ", BlockType::Card.as_str())
        .push(" AND ")
        .push(&scope.json_is_not_true("fields", TEMPLATE_FIELD))
        .push(" ORDER BY container_id, created_at, id")
        // One more than is gathered tells that there are more.
        .push_bind(
            " LIMIT ",
            i64::try_from(LINKED_CARDS_MAX + 1).unwrap_or(i64::MAX),
        );
    for (at, row) in scope.fetch_all(sql).await?.iter().enumerate() {
        let on: String = row.id(1)?;
        if at == LINKED_CARDS_MAX {
            for (_, unread) in linked.iter_mut().filter(|(id, _)| **id >= on) {
                *unread = LinkedBoard::TooMany;
            }
        } else if let Some(LinkedBoard::Read { cards, .. }) = linked.get_mut(&on) {
            cards.push(CardSource {
                id: row.id(0)?,
                parent_id: String::new(),
                properties: row.json_map(2, "fields")?,
                created_at: row.time(3)?,
                updated_at: row.time(4)?,
            });
        }
    }
    Ok(linked)
}
