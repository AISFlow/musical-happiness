//! Recording body versions on auto, manual, agent, restore, and whole-body writes.

use std::collections::BTreeSet;

use fvoci_model::{Block, BlockPatch, Body, BodyVersionCause};

use super::retention::{forget_over_budget, forget_past, name_editors, take_pending_agent};
use super::{BodyToKeep, BodyWrite, ByAgent, ByHand, Kept, PENDING};
use crate::Store;
use crate::block_derived::{self, Before};
use crate::body_digest::body_digest;
use crate::db::{Id, OptId, Param, Scope, Time, to_json_text};
use crate::error::StoreError;
use crate::file_refs::NewBodyFiles;
use crate::notification_noting::Telling;
use crate::{blocks, containers};

impl Store {
    /// Keeps the body a card holds as a version, and gives the number of the new
    /// version; `None` for a body that is the card's newest version already, for no
    /// body of a card that has no version, and for a card that is not there.
    ///
    /// The new version names who wrote the body since the one before: the users whose
    /// editors sent updates ([`Store::append_body_updates`]), and nobody is left as
    /// having written since. One an agent wrote in since is the agent's
    /// ([`BodyVersionCause::Agent`]), as if kept as soon as it wrote. If nobody is known to have (a body from before versions
    /// were kept, or of an import), it names nobody and is as of the card's last
    /// change. Versions past those kept go, the oldest first, and the files only they
    /// showed are shown no more.
    ///
    /// The card is read with its board held, as a write of the card holds it: the
    /// body kept is one the card had, whatever is written meanwhile.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails and [`StoreError::Corrupt`]
    /// if a stored block column or version column cannot be decoded.
    pub async fn keep_body_version(&self, card_id: &str) -> Result<Option<i64>, StoreError> {
        self.transaction(async |scope| keep_held(scope, card_id).await)
            .await
    }

    /// Keeps the body a card holds as a version an editor asked for
    /// ([`BodyVersionCause::Manual`]), unless it is the card's newest version already
    /// or a version was kept by hand at or after `since` (in milliseconds since the
    /// epoch); `None` for a card that is not there. As [`Store::keep_body_version`]
    /// otherwise, but as of now whoever is named: who asked is not named for asking.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails and [`StoreError::Corrupt`]
    /// if a stored block column or version column cannot be decoded.
    pub async fn keep_body_version_by_hand(
        &self,
        card_id: &str,
        since: i64,
    ) -> Result<Option<ByHand>, StoreError> {
        self.transaction(async |scope| {
            let Some(card) = held_card(scope, card_id).await? else {
                return Ok(None);
            };
            let newest = newest_version(scope, &card.id).await?;
            if !is_kept_already(&card, newest.as_ref()) {
                let mut sql = scope.sql("SELECT version FROM body_versions WHERE block_id = ");
                sql.bind(Id(&card.id))
                    .push_bind(" AND cause = ", BodyVersionCause::Manual.as_str())
                    .push_bind(" AND kept_at >= ", Time(since))
                    .push(" ORDER BY version DESC LIMIT 1");
                if let Some(row) = scope.fetch_optional(sql).await? {
                    return Ok(Some(ByHand::Recent(row.int(0)?)));
                }
            }
            let body = BodyToKeep {
                block: &card,
                written_by: None,
                cause: BodyVersionCause::Manual,
                agent: None,
            };
            let kept = keep_and_refresh(scope, &card, &body).await?;
            Ok(Some(match kept {
                Some(version) => ByHand::Kept(version),
                None => ByHand::Unchanged(newest.map(|(version, _)| version)),
            }))
        })
        .await
    }

    /// Keeps the body a card holds as the version an agent leaves, by `user_id` through
    /// the token `agent` ([`BodyVersionCause::Agent`]), and gives its number; `None` as
    /// for [`Store::keep_body_version`]. Who else wrote the body since the version
    /// before is named with them.
    ///
    /// # Errors
    ///
    /// As [`Store::keep_body_version`].
    pub async fn keep_agent_version(
        &self,
        card_id: &str,
        user_id: &str,
        agent: ByAgent<'_>,
    ) -> Result<Option<i64>, StoreError> {
        self.transaction(async |scope| {
            let Some(card) = held_card(scope, card_id).await? else {
                return Ok(None);
            };
            let body = BodyToKeep {
                block: &card,
                written_by: Some(user_id),
                cause: BodyVersionCause::Agent,
                agent: Some(agent),
            };
            keep_and_refresh(scope, &card, &body).await
        })
        .await
    }

    /// Applies `patch` to a block as [`Store::patch_block`] does, written by an agent
    /// through a personal API token of `user_id`: a body it writes whole is kept as
    /// the agent's version ([`BodyVersionCause::Agent`]) after the body before.
    ///
    /// # Errors
    ///
    /// As [`Store::patch_block`].
    pub async fn patch_block_by_agent(
        &self,
        block_id: &str,
        patch: &BlockPatch,
        user_id: &str,
        agent: ByAgent<'_>,
    ) -> Result<Block, StoreError> {
        let (block, _) = self
            .patch_block_renumbering(block_id, patch, user_id, Some(agent))
            .await?;
        Ok(block)
    }

    /// Writes the body of a version to a card again, as [`Store::patch_block`] writes
    /// a body by `user_id`: the body written is kept as the card's newest version
    /// ([`BodyVersionCause::Restored`]) after the body it is written over. Whom it
    /// names is told nothing: the words of a version are whose wrote them then, and
    /// not of who brings them back.
    ///
    /// # Errors
    ///
    /// As [`Store::patch_block`].
    pub async fn restore_body(
        &self,
        card_id: &str,
        patch: &BlockPatch,
        user_id: &str,
    ) -> Result<Block, StoreError> {
        self.transaction(async |scope| {
            blocks::patch_block(
                scope,
                card_id,
                patch,
                user_id,
                BodyWrite::Restored,
                Telling::Nobody,
            )
            .await
        })
        .await
    }
}

/// Keeps the body a card holds ([`Store::keep_body_version`]), read with its board
/// held.
pub(crate) async fn keep_held(
    scope: &mut Scope<'_>,
    card_id: &str,
) -> Result<Option<i64>, StoreError> {
    let Some(card) = held_card(scope, card_id).await? else {
        return Ok(None);
    };
    let body = BodyToKeep {
        block: &card,
        written_by: None,
        cause: BodyVersionCause::Auto,
        agent: None,
    };
    keep_and_refresh(scope, &card, &body).await
}

/// A card whose body has a room, read with its board held; `None` if it is not there.
pub(crate) async fn held_card(
    scope: &mut Scope<'_>,
    card_id: &str,
) -> Result<Option<Block>, StoreError> {
    let Some(found) = blocks::find_block(scope, card_id).await? else {
        return Ok(None);
    };
    // Read again once its board is held: what puts down the files a card shows holds
    // the board, and so does what writes its body.
    if !containers::lock_container(scope, &found.container_id).await? {
        return Ok(None);
    }
    Ok(blocks::find_block(scope, card_id)
        .await?
        .filter(|block| block.block_type.has_room()))
}

/// Keeps the body of a card read with its board held ([`keep`]), and puts down the
/// files it shows again if versions past those kept went; the number of the new
/// version, if one was kept.
async fn keep_and_refresh(
    scope: &mut Scope<'_>,
    card: &Block,
    body: &BodyToKeep<'_>,
) -> Result<Option<i64>, StoreError> {
    let kept = keep(scope, body).await?;
    if kept.forgot_some {
        // The files the card shows are put down again with those of the versions
        // that are left.
        block_derived::refresh(scope, card, Before::Unchanged, NewBodyFiles::Unchecked).await?;
    }
    Ok(kept.version)
}

/// Keeps the versions a write of a card's body whole brings, within that write: the
/// body before, if it is not the card's newest version yet (by its editors, if any
/// typed it), and the body after, by `user_id`, as `write` says
/// ([`BodyWrite::kept_after`]). Nothing for a write that keeps no version, that leaves
/// the body as it was, and for a block whose body has no room. The caller puts down
/// the files the card shows after.
pub(crate) async fn record_change(
    scope: &mut Scope<'_>,
    before: &Block,
    after: &Block,
    user_id: &str,
    write: BodyWrite<'_>,
) -> Result<(), StoreError> {
    let Some(cause) = write.kept_after() else {
        return Ok(());
    };
    if !after.block_type.has_room()
        || body_digest(before.body.as_ref()) == body_digest(after.body.as_ref())
    {
        return Ok(());
    }
    if before.block_type.has_room() {
        let before = BodyToKeep {
            block: before,
            written_by: None,
            cause: BodyVersionCause::Auto,
            agent: None,
        };
        keep(scope, &before).await?;
    }
    let after = BodyToKeep {
        block: after,
        written_by: Some(user_id),
        cause,
        agent: match write {
            BodyWrite::ByAgent(agent) => Some(agent),
            _ => None,
        },
    };
    keep(scope, &after).await?;
    Ok(())
}

/// Records the initial body version of a newly duplicated room-bearing block inside the
/// duplication transaction, when the copied block carries a body.
pub(crate) async fn keep_copied_body(
    scope: &mut Scope<'_>,
    block: &Block,
    user_id: &str,
) -> Result<(), StoreError> {
    if !block.block_type.has_room() || block.body.is_none() {
        return Ok(());
    }
    let copied = BodyToKeep {
        block,
        written_by: Some(user_id),
        cause: BodyVersionCause::Auto,
        agent: None,
    };
    keep_and_refresh(scope, block, &copied).await?;
    Ok(())
}

/// Keeps one body ([`Store::keep_body_version`]) and forgets the versions past those
/// kept.
async fn keep(scope: &mut Scope<'_>, body: &BodyToKeep<'_>) -> Result<Kept, StoreError> {
    let block = body.block;
    let digest = body_digest(block.body.as_ref());
    let newest = newest_version(scope, &block.id).await?;
    let kept_already = is_kept_already(block, newest.as_ref());
    let mut sql = scope.sql("DELETE FROM body_version_editors WHERE block_id = ");
    sql.bind(Id(&block.id))
        .push_bind(" AND version = ", PENDING)
        .push(" RETURNING user_id");
    let mut editors: BTreeSet<String> = scope.all(sql).await?;
    let pending_agent = take_pending_agent(scope, &block.id).await?;
    if kept_already {
        return Ok(Kept {
            version: None,
            forgot_some: false,
        });
    }
    // A writer without an identifier (the server itself) is nobody to name.
    if let Some(written_by) = body.written_by.filter(|by| !by.is_empty()) {
        editors.insert(written_by.to_owned());
    }
    // Nobody is known to have written it: the body is as old as the card's last
    // change at the latest, and who made that change may have changed something else.
    // One asked for is kept when it was asked for.
    let kept_at = if editors.is_empty() && body.cause != BodyVersionCause::Manual {
        block.updated_at
    } else {
        scope.now_millis()
    };
    // A body an agent wrote in since the newest version is the agent's, whoever wrote
    // it to the card and whoever else typed in it: as the version kept as soon as the
    // agent wrote would have been.
    let (cause, agent) = match (&pending_agent, body.agent) {
        (Some((token_id, token_name)), None) if body.cause == BodyVersionCause::Auto => (
            BodyVersionCause::Agent,
            Some(ByAgent {
                token_id,
                token_name,
                notify_self: false,
            }),
        ),
        _ => (body.cause, body.agent),
    };
    let version = newest.as_ref().map_or(1, |(version, _)| version + 1);
    let body_json = block
        .body
        .as_ref()
        .map(|doc| to_json_text(doc.document()))
        .transpose()?;
    let body_bytes = body_json
        .as_deref()
        .map_or(0_i64, |json| i64::try_from(json.len()).unwrap_or(i64::MAX));
    let files: Vec<&str> = block.body.as_ref().map_or_default(Body::file_ids);
    let mut sql = scope.sql(
        "INSERT INTO body_versions (block_id, version, body, body_bytes, body_digest, \
         files, kept_at, cause, actor_token_id, actor_token_name) VALUES (",
    );
    sql.bind(Id(&block.id))
        .push_bind(", ", version)
        .push_bind(", ", Param::OptJsonb(body_json))
        .push_bind(", ", body_bytes)
        .push_bind(", ", Param::Bytes(digest))
        .push_bind(", ", Param::jsonb(&files)?)
        .push_bind(", ", Time(kept_at))
        .push_bind(", ", cause.as_str())
        .push_bind(", ", OptId(agent.map_or("", |agent| agent.token_id)))
        .push_bind(
            ", ",
            Param::OptText(agent.map(|agent| agent.token_name.to_owned())),
        )
        .push(")");
    scope.execute(sql).await?;
    name_editors(scope, &block.id, version, &editors).await?;
    let through = version.saturating_sub(scope.body_versions_kept());
    let forgot_by_count = forget_past(scope, &block.id, through).await?;
    let forgot_by_bytes = if newest.is_some() && scope.body_versions_kept() > 1 {
        forget_over_budget(scope, &block.id, version).await?
    } else {
        false
    };
    Ok(Kept {
        version: Some(version),
        forgot_some: forgot_by_count || forgot_by_bytes,
    })
}

/// The number and the body digest of a card's newest version, if it has one.
async fn newest_version(
    scope: &mut Scope<'_>,
    block_id: &str,
) -> Result<Option<(i64, Vec<u8>)>, StoreError> {
    let mut sql = scope.sql("SELECT version, body_digest FROM body_versions WHERE block_id = ");
    sql.bind(Id(block_id))
        .push(" ORDER BY version DESC LIMIT 1");
    match scope.fetch_optional(sql).await? {
        Some(row) => Ok(Some((row.int(0)?, row.bytes(1)?))),
        None => Ok(None),
    }
}

/// Whether the body a block holds is kept already: it is that of its newest version,
/// or it is no body and the block has no version. No body is no first version: there
/// is nothing in it to go back to.
fn is_kept_already(block: &Block, newest: Option<&(i64, Vec<u8>)>) -> bool {
    match newest {
        Some((_, digest)) => *digest == body_digest(block.body.as_ref()),
        None => block.body.is_none(),
    }
}
