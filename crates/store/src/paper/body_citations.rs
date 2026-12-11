//! Which keys the body of a card or a wiki page cites (`body_citations`): put down again
//! with every write of the body ([`crate::block_derived::refresh`]), as the blocks it
//! names are ([`crate::body_links`]).
//!
//! A row says what the body says and no more: which item a key names, if any, is decided
//! for each reader as they read (`Store::resolve_citekeys`), so that a private paper of
//! one member is never named to another. Only a card and a page cite; a diary's entry,
//! a unit, a comment never do. The rows stay while the block is in the trash, and go
//! when it is gone for good ([`forget_gone_blocks`]); a board or a wiki that goes to the
//! trash takes its rows, and each block that comes back puts them down again.

use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};

use fvoci_model::paper::PaperBacklinkView;
use fvoci_model::paper::citekey::Citekey;
use fvoci_model::paper::inline_citation::cited_keys;
use fvoci_model::{Block, BlockType};

use super::items::decode_backlink_row;
use crate::Store;
use crate::block_derived::Refreshing;
use crate::db::{Id, Scope, SqlFragment};
use crate::error::StoreError;
use crate::pages::front_matter::push_org;

/// How long a question about the blocks citing a key may take before it is given up:
/// the rows read are bounded by the containers asked and [`MAX_BACKLINKS`], and a slow
/// answer is none rather than a held connection.
const READ_DEADLINE: Duration = Duration::from_secs(3);

/// The most citing blocks one question lists.
const MAX_BACKLINKS: i64 = 200;

/// How many rows one statement writes or deletes.
const BATCH: usize = 200;

/// The keys `block` cites, by their fold, each with its first spelling: none for a
/// block that is no card or page.
fn cited_by(block: &Block) -> BTreeMap<String, String> {
    if !matches!(block.block_type, BlockType::Card | BlockType::Page) {
        return BTreeMap::new();
    }
    block.body.as_ref().map_or_default(|body| {
        cited_keys(body)
            .into_iter()
            .map(|key| (key.folded(), key.as_str().to_owned()))
            .collect()
    })
}

/// Puts down the keys the body of `block` cites now, in place of those it cited: only
/// the rows that differ are written, and a block moved to another board or wiki is
/// moved with them.
pub(crate) async fn refresh(
    scope: &mut Scope<'_>,
    block: &Block,
    _: Refreshing,
) -> Result<(), StoreError> {
    let cited = cited_by(block);
    // The writer of a body may be the server's own, of no organization: the documents'
    // upkeep writes what their editors typed.
    let mut sql = scope
        .sql("SELECT citekey, CAST(container_id AS TEXT) FROM body_citations WHERE source_id = ");
    sql.bind(Id(&block.id));
    push_org(scope, &mut sql, "org_id");
    let rows = scope.fetch_all(sql).await?;
    let mut held = BTreeMap::new();
    let mut moved = false;
    for row in &rows {
        let key = row.text(0)?;
        moved |= row.text(1)? != block.container_id;
        held.insert(key.to_ascii_lowercase(), key);
    }
    let gone: Vec<&str> = held
        .iter()
        .filter(|(fold, key)| cited.get(*fold) != Some(*key))
        .map(|(_, key)| key.as_str())
        .collect();
    for batch in gone.chunks(BATCH) {
        let mut sql = scope.sql("DELETE FROM body_citations WHERE source_id = ");
        sql.bind(Id(&block.id));
        push_org(scope, &mut sql, "org_id");
        sql.push(" AND citekey IN (")
            .bind_list(batch.iter().copied())
            .push(")");
        scope.execute(sql).await?;
    }
    if moved {
        let mut sql = scope.sql("UPDATE body_citations SET container_id = ");
        sql.bind(Id(&block.container_id))
            .push_bind(" WHERE source_id = ", Id(&block.id));
        push_org(scope, &mut sql, "org_id");
        scope.execute(sql).await?;
    }
    let new: Vec<&str> = cited
        .iter()
        .filter(|(fold, key)| held.get(*fold) != Some(*key))
        .map(|(_, key)| key.as_str())
        .collect();
    insert(scope, &[(block, new)]).await
}

/// Puts down the keys the bodies of `blocks` cite, blocks that are new and cited
/// nothing before, as [`refresh`] does for each.
pub(crate) async fn put_down_new(
    scope: &mut Scope<'_>,
    blocks: &[Block],
    _: Refreshing,
) -> Result<(), StoreError> {
    let cited: Vec<(&Block, BTreeMap<String, String>)> = blocks
        .iter()
        .map(|block| (block, cited_by(block)))
        .collect();
    let rows: Vec<(&Block, Vec<&str>)> = cited
        .iter()
        .map(|(block, keys)| (*block, keys.values().map(String::as_str).collect()))
        .collect();
    insert(scope, &rows).await
}

async fn insert(scope: &mut Scope<'_>, rows: &[(&Block, Vec<&str>)]) -> Result<(), StoreError> {
    let flat: Vec<(&Block, &str)> = rows
        .iter()
        .flat_map(|(block, keys)| keys.iter().map(move |key| (*block, *key)))
        .collect();
    for batch in flat.chunks(BATCH) {
        let mut sql =
            scope.sql("INSERT INTO body_citations (source_id, container_id, citekey) VALUES ");
        for (index, (block, key)) in batch.iter().enumerate() {
            sql.push(if index == 0 { "(" } else { ", (" })
                .bind(Id(&block.id))
                .push_bind(", ", Id(&block.container_id))
                .push_bind(", ", *key)
                .push(")");
        }
        sql.push(" ON CONFLICT DO NOTHING");
        scope.execute(sql).await?;
    }
    Ok(())
}

/// Forgets the rows of `block_id`, a block removed for good.
pub(crate) async fn forget_block(scope: &mut Scope<'_>, block_id: &str) -> Result<(), StoreError> {
    let mut sql = scope.sql("DELETE FROM body_citations WHERE source_id = ");
    sql.bind(Id(block_id));
    push_org(scope, &mut sql, "org_id");
    scope.execute(sql).await?;
    Ok(())
}

/// Forgets the rows of the blocks that are gone for good: neither on a board nor in
/// the trash of the organization of the row.
pub(crate) async fn forget_gone_blocks(scope: &mut Scope<'_>) -> Result<(), StoreError> {
    let mut statement = SqlFragment::of(&[
        "DELETE FROM body_citations WHERE NOT EXISTS (SELECT 1 FROM blocks b \
         WHERE b.id = body_citations.source_id",
    ]);
    statement
        .push_fragment(&scope.same_organization(&[("b", "body_citations")]))
        .push(") AND NOT EXISTS (SELECT 1 FROM deleted_blocks d WHERE d.id = body_citations.source_id")
        .push_fragment(&scope.same_organization(&[("d", "body_citations")]))
        .push(")");
    scope.execute(scope.sql(&statement)).await?;
    Ok(())
}

impl Store {
    /// The cards and pages of `container_ids` (boards and wikis of the workspace the
    /// reader reads) whose bodies cite `key`, newest change first, as Lab Citation
    /// Backlinks marked `inline`. Which item the key names is the caller's to have
    /// decided for the reader: these rows say only that the key is written there.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] when the read runs past its deadline, and
    /// [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub async fn list_inline_backlinks(
        &self,
        key: &Citekey,
        container_ids: &[String],
    ) -> Result<Vec<PaperBacklinkView>, StoreError> {
        if container_ids.is_empty() {
            return Ok(Vec::new());
        }
        let by = Instant::now() + READ_DEADLINE;
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT bc.source_id, c.workspace_id, c.id, c.title, b.id, b.title, \
                 CASE c.kind WHEN 'board' THEN 'card' ELSE 'wiki_page' END, \
                 NULL::bigint, NULL::text, b.updated_at \
                 FROM body_citations AS bc \
                 JOIN containers AS c ON c.org_id = bc.org_id AND c.id = bc.container_id \
                 JOIN workspaces AS w ON w.org_id = c.org_id AND w.id = c.workspace_id \
                 JOIN blocks AS b ON b.org_id = bc.org_id AND b.id = bc.source_id \
                 WHERE bc.org_id = ",
            );
            sql.bind(scope.org()?)
                .push(" AND w.deleted_at IS NULL AND c.kind IN ('board', 'wiki') AND lower(bc.citekey) = ")
                .bind(key.folded())
                .push(" AND bc.container_id IN (")
                .bind_list(container_ids.iter().map(|id| Id(id)))
                .push_bind(") ORDER BY b.updated_at DESC, b.id LIMIT ", MAX_BACKLINKS);
            let rows = scope
                .fetch_all_by(sql, by)
                .await?
                .ok_or(StoreError::InvalidInput(
                    "the citing blocks took too long to read",
                ))?;
            rows.iter()
                .map(|row| {
                    let mut view = decode_backlink_row(row)?;
                    view.inline = true;
                    Ok(view)
                })
                .collect()
        })
        .await
    }

    /// How many cards and pages of `container_ids` cite each of `named`'s keys in their
    /// text, by the key's fold, leaving out those that cite the item the key names by a
    /// citation attached to them too: a block is counted once, as its item's detail lists
    /// it. `named` pairs each key with the item it names for the reader: its owner, library
    /// and item key.
    ///
    /// # Errors
    ///
    /// As [`Store::list_inline_backlinks`].
    pub async fn count_inline_backlinks(
        &self,
        named: &[(Citekey, [&str; 3])],
        container_ids: &[String],
    ) -> Result<HashMap<String, u32>, StoreError> {
        if named.is_empty() || container_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let by = Instant::now() + READ_DEADLINE;
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT lower(bc.citekey), count(*)::bigint FROM body_citations AS bc \
                 JOIN blocks AS b ON b.org_id = bc.org_id AND b.id = bc.source_id \
                 JOIN (VALUES ",
            );
            for (at, (key, [owner_id, library_id, item_key])) in named.iter().enumerate() {
                sql.push(if at == 0 { "(" } else { ", (" })
                    .bind(key.folded())
                    .push_bind(", ", Id(owner_id))
                    .push_bind(", ", *library_id)
                    .push_bind(", ", *item_key)
                    .push(")");
            }
            sql.push(
                ") AS n (citekey, owner_id, library_id, item_key) \
                 ON lower(bc.citekey) = n.citekey WHERE bc.org_id = ",
            )
            .bind(scope.org()?)
            .push(" AND bc.container_id IN (")
            .bind_list(container_ids.iter().map(|id| Id(id)))
            .push(
                ") AND NOT EXISTS (SELECT 1 FROM paper_citations AS pc \
                 WHERE pc.org_id = bc.org_id AND pc.block_id = bc.source_id \
                 AND pc.item_owner_id = n.owner_id AND pc.item_library_id = n.library_id \
                 AND pc.item_key = n.item_key) GROUP BY lower(bc.citekey)",
            );
            let rows = scope
                .fetch_all_by(sql, by)
                .await?
                .ok_or(StoreError::InvalidInput(
                    "the citing blocks took too long to read",
                ))?;
            rows.iter()
                .map(|row| {
                    let count = u32::try_from(row.int(1)?.max(0)).unwrap_or(u32::MAX);
                    Ok((row.text(0)?, count))
                })
                .collect()
        })
        .await
    }
}
