//! The citation keys of library items, and the items keys name for a reader.
//!
//! An item keeps the key it has: a later write that brings none, or one that is no key,
//! leaves it, so that `[@key]` written in a page goes on naming it however its metadata
//! changes. An item that brings a key of its own (a `.bib` or Zotero's) has it; one that
//! brings none is given one of its metadata ([`Citekey::generate`]). A key another item
//! of the member has, or one shared into the same workspace, is taken: the item has the
//! next of `-b`, `-c`… ([`Citekey::candidate`]). Only items the member sees are asked
//! about, so that the key a member is given says nothing of another's private items.
//! A member's keys are given one write at a time (`take_turn`).

use fvoci_model::dav::library_item::{LibraryVisibility, UpsertLibraryItem};
use fvoci_model::paper::citekey::{CITEKEY_MAX_CHARS, Citekey};

use crate::Store;
use crate::db::{Id, LockRank, OptId, RowLock, Scope};
use crate::error::StoreError;
use crate::paper::items::{VISIBLE_SELECT, VisibleLibraryItemRow, decode_visible_item_row};

/// How many characters of a key the keys taken are looked up by: every candidate of a
/// key begins with them ([`Citekey::candidate`] cuts a key to fit its suffix, never
/// shorter than this).
const PREFIX_CHARS: usize = CITEKEY_MAX_CHARS - 10;

/// The most keys of one prefix read to find a free one.
const MAX_TAKEN: i64 = 2_000;

/// The most keys one question resolves.
pub const MAX_RESOLVED_KEYS: usize = 100;

/// The key `item`, about to be written, is to have.
///
/// # Errors
///
/// Returns [`StoreError::InvalidInput`] when every candidate of its key is taken, and
/// [`StoreError::Database`].
pub(crate) async fn settle_in_tx(
    scope: &mut Scope<'_>,
    item: &UpsertLibraryItem,
) -> Result<String, StoreError> {
    take_turn(scope, &item.owner_id).await?;
    let mut sql = scope.sql("SELECT citekey FROM library_items WHERE owner_id = ");
    sql.bind(Id(&item.owner_id))
        .push_bind(" AND library_id = ", item.library_id.to_string())
        .push_bind(" AND item_key = ", item.item_key.as_str());
    let kept: Option<Citekey> = match scope.fetch_optional(sql).await? {
        Some(row) => row.opt_text(0)?.and_then(|key| key.parse().ok()),
        None => None,
    };
    let offered: Option<Citekey> = item
        .citekey
        .as_deref()
        .and_then(|key| key.trim().parse().ok());
    let wanted = match (offered, kept) {
        (Some(offered), _) => offered,
        (None, Some(kept)) => return Ok(kept.as_str().to_owned()),
        (None, None) => {
            Citekey::generate(item.authors.as_deref(), item.year, item.title.as_deref())
        }
    };
    let taken = taken_like(scope, item, &wanted).await?;
    (0..)
        .map_while(|attempt| wanted.candidate(attempt))
        .find(|candidate| !taken.contains(&candidate.folded()))
        .map(|key| key.as_str().to_owned())
        .ok_or(StoreError::InvalidInput(
            "every citation key of this item is taken",
        ))
}

/// Takes the turn of `owner_id`'s keys until the transaction ends: an advisory lock,
/// ranked as a library item whose key sorts after every item of the owner
/// (`library_items::item_lock_key` joins its parts with `\u{1}`), so that a write that
/// holds the owner's items first, as a batch import does, takes it last.
async fn take_turn(scope: &mut Scope<'_>, owner_id: &str) -> Result<(), StoreError> {
    let turn = format!("{owner_id}\u{7f}citekeys");
    scope.record_lock(LockRank::LibraryItem, &turn, RowLock::Update);
    let mut sql = scope.sql("SELECT pg_advisory_xact_lock(hashtext('library_citekeys'), hashtext(");
    sql.bind(owner_id).push("))");
    scope.fetch_optional(sql).await?;
    Ok(())
}

/// The keys, folded, that begin as `wanted` does and that another item `item`'s owner
/// sees where it is shown has: the owner's own, and those shared into its workspace.
async fn taken_like(
    scope: &mut Scope<'_>,
    item: &UpsertLibraryItem,
    wanted: &Citekey,
) -> Result<std::collections::HashSet<String>, StoreError> {
    let folded = wanted.folded();
    let prefix = folded[..folded.len().min(PREFIX_CHARS)].trim_end_matches([':', '.', '+', '-']);
    let shared_in = match &item.visibility {
        LibraryVisibility::Workspace(ws) => ws.as_str(),
        LibraryVisibility::Owner => "",
    };
    let mut sql = scope.sql(
        "SELECT lower(citekey) FROM library_items WHERE citekey IS NOT NULL \
         AND starts_with(lower(citekey), ",
    );
    sql.bind(prefix)
        .push_bind(") AND NOT (owner_id = ", Id(&item.owner_id))
        .push_bind(" AND library_id = ", item.library_id.to_string())
        .push_bind(" AND item_key = ", item.item_key.as_str())
        .push_bind(") AND (owner_id = ", Id(&item.owner_id))
        .push_bind(
            " OR (visibility = 'workspace' AND workspace_id = ",
            OptId(shared_in),
        )
        .push_bind(")) LIMIT ", MAX_TAKEN);
    let taken: Vec<String> = scope.all(sql).await?;
    Ok(taken.into_iter().collect())
}

impl Store {
    /// The items `keys` name for `reader_id` in `workspace_id`, at most one a key by its
    /// fold: an item shared into the workspace before the reader's own private one, and
    /// of several shared, the one shared first. An item the reader does not see there is
    /// never one ([`MAX_RESOLVED_KEYS`] keys at most are asked; the rest are not).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub async fn resolve_citekeys(
        &self,
        reader_id: &str,
        workspace_id: &str,
        keys: &[Citekey],
    ) -> Result<Vec<VisibleLibraryItemRow>, StoreError> {
        let mut folded: Vec<String> = keys.iter().map(Citekey::folded).collect();
        folded.sort_unstable();
        folded.dedup();
        folded.truncate(MAX_RESOLVED_KEYS);
        if folded.is_empty() {
            return Ok(Vec::new());
        }
        let select = VISIBLE_SELECT
            .strip_prefix("SELECT ")
            .unwrap_or(VISIBLE_SELECT);
        self.with_conn(async |scope| {
            let mut sql = scope.sql("SELECT DISTINCT ON (lower(li.citekey)) ");
            sql.push(select)
                .push("WHERE lower(li.citekey) IN (")
                .bind_list(folded.iter().map(String::as_str))
                .push_bind(
                    ") AND ((li.visibility = 'workspace' AND li.workspace_id = ",
                    Id(workspace_id),
                )
                .push_bind(
                    ") OR (li.visibility = 'owner' AND li.owner_id = ",
                    Id(reader_id),
                )
                .push(
                    ")) ORDER BY lower(li.citekey), (li.visibility = 'workspace') DESC, \
                       li.created_at, li.owner_id, li.library_id, li.item_key",
                );
            scope
                .fetch_all(sql)
                .await?
                .iter()
                .map(decode_visible_item_row)
                .collect()
        })
        .await
    }
}
