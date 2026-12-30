//! A completed task brought back to how it was before it was completed.

use fvoci_model::{Block, BlockPatch, BlockType, Body, BodyChange, with_tasks_unchecked};

use crate::Store;
use crate::blocks;
use crate::body_digest::body_digest;
use crate::body_versions::{BodyWrite, held_card};
use crate::db::{Id, Scope};
use crate::error::StoreError;
use crate::notification_noting::Telling;

impl Store {
    /// Gives the card `card_id` of the board `board_id` back the body it had before a
    /// completion that advanced it in place unchecked its task items, written by
    /// `user_id` as a version restored: the body of the version before the newest,
    /// where the newest is the body the card holds and is that one with its task items
    /// unchecked, as the completion's own write kept the two. Whether it was given back:
    /// not for a body written since (typed, written whole, restored), whose newest
    /// version is another or which is no version yet, nor where the version before is
    /// gone. Read and written with the board held, as every write of the card is.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub async fn restore_tasks_before_completion(
        &self,
        board_id: &str,
        card_id: &str,
        user_id: &str,
    ) -> Result<bool, StoreError> {
        self.transaction(async |scope| {
            let Some(card) = held_card(scope, card_id)
                .await?
                .filter(|card| card.container_id == board_id && card.block_type == BlockType::Card)
            else {
                return Ok(false);
            };
            let Some(before) = body_before_completion(scope, &card).await? else {
                return Ok(false);
            };
            let Ok(body) = BodyChange::parse(before.document().clone()) else {
                return Ok(false);
            };
            let patch = BlockPatch {
                body,
                ..BlockPatch::default()
            };
            let how = BodyWrite::Restored;
            blocks::patch_block(scope, card_id, &patch, user_id, how, Telling::Nobody).await?;
            Ok(true)
        })
        .await
    }
}

/// The body of the version before `card`'s newest, where the newest is the body `card`
/// holds and is that body with its task items unchecked: what a completion that
/// advanced the card in place wrote over.
async fn body_before_completion(
    scope: &mut Scope<'_>,
    card: &Block,
) -> Result<Option<Body>, StoreError> {
    let held = body_digest(card.body.as_ref());
    let mut sql = scope.sql("SELECT version, body_digest FROM body_versions WHERE block_id = ");
    sql.bind(Id(&card.id))
        .push(" ORDER BY version DESC LIMIT 2");
    let rows = scope.fetch_all(sql).await?;
    let [newest, before] = rows.as_slice() else {
        return Ok(None);
    };
    if newest.bytes(1)? != held || before.bytes(1)? == held {
        return Ok(None);
    }
    let mut sql = scope.sql("SELECT body FROM body_versions WHERE block_id = ");
    sql.bind(Id(&card.id))
        .push_bind(" AND version = ", before.int(0)?);
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok(None);
    };
    let Some(body) = row.opt_body(0, "body")? else {
        return Ok(None);
    };
    let unchecked = with_tasks_unchecked(&body);
    Ok((body_digest(Some(&unchecked)) == held).then_some(body))
}
