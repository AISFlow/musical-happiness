//! The citation keys of library items, and the items keys name for a reader.
//!
//! In a workspace a key names the item shared there under it, and where none is, each
//! reader's own private item ([`Store::resolve_citekeys`]). So that a key names one paper
//! for everyone who reads the workspace, the items shared into one workspace have keys
//! that differ in more than case (`library_items_workspace_citekey_key`), as one member's
//! own items do: an item written shared, or shared later (`share_in_tx`), whose key
//! another item shared there has is given the next free one of `-b`, `-c`…
//! ([`Citekey::candidate`]), and the sharing says so. A citation of a shared paper keeps
//! naming it whatever is shared after. A reader's own private paper is named by its key
//! only where no shared one has it: a citation its owner wrote of it comes to name a paper
//! shared there later under that key, for its owner as for everyone who reads it, since a
//! share that compared its key with another member's private ones would tell of them. Its
//! owner, and no one else, is told so ([`Store::shadowed_own_citekeys`]): the answer of
//! a key names their own item beside the shared one, and its preview says so.
//!
//! An item keeps the key it has: a later write that brings none, or one that is no key,
//! leaves it, so that `[@key]` written in a page goes on naming it however its metadata
//! changes; an item given `-b` because its key was taken keeps `-b` when the key is free
//! again. An item that brings a key of its own (a `.bib` or Zotero's) has it; one that
//! brings none is given one of its metadata ([`Citekey::generate`]). A new private key is
//! also kept from the keys shared into the workspaces its owner works in, so that what the
//! owner cites there names their own. Only items the member sees are asked about, so that
//! the key a member is given says nothing of another's private items. A member's keys are
//! given one write at a time, and so are the keys shared into one workspace (`take_turns`).

use std::collections::HashSet;

use fvoci_model::WorkspaceRole;
use fvoci_model::dav::library_item::{LibraryItem, LibraryVisibility, UpsertLibraryItem};
use fvoci_model::paper::RekeyedItem;
use fvoci_model::paper::citekey::{CITEKEY_MAX_CHARS, Citekey};
use fvoci_model::paper::inline_citation::MAX_BODY_CITEKEYS;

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

/// The most keys one question resolves: all a body may cite.
pub const MAX_RESOLVED_KEYS: usize = MAX_BODY_CITEKEYS;

/// An item whose key is settled: who has it, and the key it has now, if any.
struct Holder<'a> {
    owner_id: &'a str,
    library_id: String,
    item_key: &'a str,
    /// The workspace it is shared into, if it is.
    shared_in: Option<&'a str>,
}

/// The keys, folded, that begin as a key does and that another item the holder's owner
/// sees has: `hard` those it may not have (the owner's own, and those shared into the
/// workspace it is shared into), `soft` those a new private key keeps from (those shared
/// into the owner's workspaces).
#[derive(Default)]
struct Taken {
    hard: HashSet<String>,
    soft: HashSet<String>,
}

/// What settling the key of an item comes to.
pub(crate) enum Settled {
    /// The key the item is to have.
    Key(String),
    /// Every candidate of the key it wanted is taken: it keeps the key it has, if any.
    Taken {
        wanted: String,
        kept: Option<String>,
    },
}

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
    match settle_or_keep_in_tx(scope, item).await? {
        Settled::Key(key) => Ok(key),
        Settled::Taken { .. } => Err(StoreError::InvalidInput(
            "every citation key of this item is taken",
        )),
    }
}

/// What the key of `item`, about to be written, comes to: the key it is to have, or,
/// where every candidate of the key it wants is taken, what it wanted and keeps. A write
/// that may not fail for a key (the Zotero plugin's batch) tells its writer so.
///
/// # Errors
///
/// Returns [`StoreError::Database`].
pub(crate) async fn settle_or_keep_in_tx(
    scope: &mut Scope<'_>,
    item: &UpsertLibraryItem,
) -> Result<Settled, StoreError> {
    let holder = Holder {
        owner_id: &item.owner_id,
        library_id: item.library_id.to_string(),
        item_key: item.item_key.as_str(),
        shared_in: shared_in(&item.visibility),
    };
    take_turns(scope, holder.owner_id, holder.shared_in.into_iter()).await?;
    let mut sql = scope.sql("SELECT citekey FROM library_items WHERE owner_id = ");
    sql.bind(Id(holder.owner_id))
        .push_bind(" AND library_id = ", holder.library_id.as_str())
        .push_bind(" AND item_key = ", holder.item_key);
    let kept: Option<Citekey> = match scope.fetch_optional(sql).await? {
        Some(row) => row.opt_text(0)?.and_then(|key| key.parse().ok()),
        None => None,
    };
    let offered: Option<Citekey> = item
        .citekey
        .as_deref()
        .and_then(|key| key.trim().parse().ok());
    let wanted = match (offered, &kept) {
        (Some(offered), _) => offered,
        (None, Some(kept)) => kept.clone(),
        (None, None) => {
            Citekey::generate(item.authors.as_deref(), item.year, item.title.as_deref())
        }
    };
    Ok(
        match settled(scope, &holder, &wanted, kept.as_ref()).await? {
            Some(key) => Settled::Key(key.as_str().to_owned()),
            None => Settled::Taken {
                wanted: wanted.as_str().to_owned(),
                kept: kept.map(|kept| kept.as_str().to_owned()),
            },
        },
    )
}

/// The key of `holder`, which wants `wanted` and has `kept`: `kept` while it is a
/// candidate of `wanted` and no item it may not share a key with has it, else the first
/// candidate of `wanted` free of every key taken; `None` if none is.
async fn settled(
    scope: &mut Scope<'_>,
    holder: &Holder<'_>,
    wanted: &Citekey,
    kept: Option<&Citekey>,
) -> Result<Option<Citekey>, StoreError> {
    let taken = taken_like(scope, holder, wanted).await?;
    let candidates = || (0..).map_while(|attempt| wanted.candidate(attempt));
    if let Some(kept) = kept
        && !taken.hard.contains(&kept.folded())
        && candidates().any(|candidate| candidate.folded() == kept.folded())
    {
        return Ok(Some(kept.clone()));
    }
    Ok(candidates().find(|candidate| {
        let folded = candidate.folded();
        !taken.hard.contains(&folded) && !taken.soft.contains(&folded)
    }))
}

/// Settles again the keys of `items`, `owner_id`'s items held for update and about to be
/// given `visibility`, against the keys shared where they are shared; gives back those
/// whose key changed, which are written. Runs before their visibility changes, as the keys
/// of one workspace's shared items differ. Nothing is settled for items made private.
///
/// # Errors
///
/// Returns [`StoreError::InvalidInput`] when every candidate of a key is taken, and
/// [`StoreError::Database`].
pub(crate) async fn share_in_tx(
    scope: &mut Scope<'_>,
    owner_id: &str,
    visibility: &LibraryVisibility,
    items: &[LibraryItem],
) -> Result<Vec<RekeyedItem>, StoreError> {
    let Some(workspace_id) = shared_in(visibility) else {
        return Ok(Vec::new());
    };
    take_turns(scope, owner_id, std::iter::once(workspace_id)).await?;
    let mut rekeyed = Vec::new();
    for item in items {
        let Some(kept) = item
            .citekey
            .as_deref()
            .and_then(|k| k.parse::<Citekey>().ok())
        else {
            continue;
        };
        let holder = Holder {
            owner_id,
            library_id: item.library_id.to_string(),
            item_key: item.item_key.as_str(),
            shared_in: Some(workspace_id),
        };
        let key =
            settled(scope, &holder, &kept, Some(&kept))
                .await?
                .ok_or(StoreError::InvalidInput(
                    "every citation key of this item is taken",
                ))?;
        if key == kept {
            continue;
        }
        // Another candidate of its key is one no source gave.
        let mut sql =
            scope.sql("UPDATE library_items SET citekey_origin = 'generated', citekey = ");
        sql.bind(key.as_str())
            .push_bind(" WHERE owner_id = ", Id(owner_id))
            .push_bind(" AND library_id = ", holder.library_id.as_str())
            .push_bind(" AND item_key = ", holder.item_key);
        scope.execute(sql).await?;
        rekeyed.push(RekeyedItem {
            library_id: holder.library_id,
            item_key: item.item_key.as_str().to_owned(),
            from: kept.as_str().to_owned(),
            to: key.as_str().to_owned(),
        });
    }
    Ok(rekeyed)
}

/// Takes the turn of `owner_id`'s keys, then of the keys shared into each of
/// `workspaces`, until the transaction ends: advisory locks, ranked as library items
/// whose keys sort after every item of the owner (`library_items::item_lock_key` joins
/// its parts with `\u{1}`), so that a write that holds the owner's items first, as a
/// batch import does, takes them last; the workspaces in the order of their ids.
pub(crate) async fn take_turns<'w>(
    scope: &mut Scope<'_>,
    owner_id: &str,
    workspaces: impl Iterator<Item = &'w str>,
) -> Result<(), StoreError> {
    let mut turns = vec![(
        "library_citekeys",
        owner_id.to_owned(),
        format!("{owner_id}\u{7f}citekeys"),
    )];
    let mut shared: Vec<&str> = workspaces.collect();
    shared.sort_unstable();
    shared.dedup();
    turns.extend(shared.into_iter().map(|ws| {
        // `\u{7f}` sorts after the digits and letters every owner's id begins with.
        let rank_key = format!("\u{7f}{ws}\u{7f}citekeys");
        ("library_shared_citekeys", ws.to_owned(), rank_key)
    }));
    for (class, id, rank_key) in turns {
        scope.record_lock(LockRank::LibraryItem, &rank_key, RowLock::Update);
        let mut sql = scope.sql("SELECT pg_advisory_xact_lock(hashtext(");
        sql.bind(class).push_bind("), hashtext(", id).push("))");
        scope.fetch_optional(sql).await?;
    }
    Ok(())
}

/// Takes the turns of `owner_id`'s keys and of every workspace `upserts` share into, in
/// order, before any of them is settled: a batch whose items are shared into several
/// workspaces takes their turns as every other write does.
///
/// # Errors
///
/// Returns [`StoreError::Database`].
pub(crate) async fn take_turns_of(
    scope: &mut Scope<'_>,
    owner_id: &str,
    upserts: &[UpsertLibraryItem],
) -> Result<(), StoreError> {
    let shared = upserts
        .iter()
        .filter_map(|item| shared_in(&item.visibility));
    take_turns(scope, owner_id, shared).await
}

/// The workspace `visibility` shares an item into, if it does.
pub(crate) fn shared_in(visibility: &LibraryVisibility) -> Option<&str> {
    match visibility {
        LibraryVisibility::Workspace(ws) => Some(ws.as_str()),
        LibraryVisibility::Owner => None,
    }
}

/// The keys, folded, that begin as `wanted` does and that another item `holder`'s owner
/// sees has ([`Taken`]).
async fn taken_like(
    scope: &mut Scope<'_>,
    holder: &Holder<'_>,
    wanted: &Citekey,
) -> Result<Taken, StoreError> {
    let folded = wanted.folded();
    let prefix = folded[..folded.len().min(PREFIX_CHARS)].trim_end_matches([':', '.', '+', '-']);
    let shared_in = holder.shared_in.unwrap_or_default();
    let mut sql = scope.sql("SELECT lower(citekey), owner_id = ");
    sql.bind(Id(holder.owner_id))
        .push_bind(
            " OR (visibility = 'workspace' AND workspace_id IS NOT DISTINCT FROM ",
            OptId(shared_in),
        )
        .push_bind(
            ") FROM library_items WHERE citekey IS NOT NULL AND starts_with(lower(citekey), ",
            prefix,
        )
        .push_bind(") AND NOT (owner_id = ", Id(holder.owner_id))
        .push_bind(" AND library_id = ", holder.library_id.as_str())
        .push_bind(" AND item_key = ", holder.item_key)
        .push_bind(") AND (owner_id = ", Id(holder.owner_id))
        .push_bind(
            " OR (visibility = 'workspace' AND workspace_id IS NOT DISTINCT FROM ",
            OptId(shared_in),
        )
        .push_bind(
            ") OR (visibility = 'workspace' AND workspace_id IN (SELECT wm.workspace_id \
             FROM workspace_members AS wm WHERE wm.role <> ",
            WorkspaceRole::Guest.as_str(),
        )
        .push_bind(" AND wm.user_id = ", Id(holder.owner_id))
        .push_bind(")) AND ", holder.shared_in.is_none())
        .push_bind(") LIMIT ", MAX_TAKEN);
    let mut taken = Taken::default();
    for row in scope.fetch_all(sql).await? {
        let key = row.text(0)?;
        if row.bool(1)? {
            taken.hard.insert(key);
        } else {
            taken.soft.insert(key);
        }
    }
    Ok(taken)
}

impl Store {
    /// The items `keys` name for `reader_id` in `workspace_id`, at most one a key by its
    /// fold: the item shared into the workspace under it (one at most), else the reader's
    /// own private one. An item the reader does not see there is never one.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for more than [`MAX_RESOLVED_KEYS`] keys (all
    /// a body may cite), [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub async fn resolve_citekeys(
        &self,
        reader_id: &str,
        workspace_id: &str,
        keys: &[Citekey],
    ) -> Result<Vec<VisibleLibraryItemRow>, StoreError> {
        let mut folded: Vec<String> = keys.iter().map(Citekey::folded).collect();
        folded.sort_unstable();
        folded.dedup();
        if folded.len() > MAX_RESOLVED_KEYS {
            return Err(StoreError::InvalidInput(
                "at most 200 citation keys are resolved at once",
            ));
        }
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

    /// The reader's own private items of `keys` that a paper shared into `workspace_id`
    /// has the key of too, one a key by its fold: the key names that paper, there and for
    /// them, and they are to be told. Only the reader's own items are asked about.
    ///
    /// # Errors
    ///
    /// As [`Store::resolve_citekeys`].
    pub async fn shadowed_own_citekeys(
        &self,
        reader_id: &str,
        workspace_id: &str,
        keys: &[Citekey],
    ) -> Result<Vec<VisibleLibraryItemRow>, StoreError> {
        let mut folded: Vec<String> = keys.iter().map(Citekey::folded).collect();
        folded.sort_unstable();
        folded.dedup();
        if folded.len() > MAX_RESOLVED_KEYS {
            return Err(StoreError::InvalidInput(
                "at most 200 citation keys are resolved at once",
            ));
        }
        if folded.is_empty() {
            return Ok(Vec::new());
        }
        let select = VISIBLE_SELECT
            .strip_prefix("SELECT ")
            .unwrap_or(VISIBLE_SELECT);
        self.with_conn(async |scope| {
            let mut sql = scope.sql("SELECT DISTINCT ON (lower(li.citekey)) ");
            sql.push(select)
                .push_bind(
                    "WHERE li.visibility = 'owner' AND li.owner_id = ",
                    Id(reader_id),
                )
                .push(" AND lower(li.citekey) IN (")
                .bind_list(folded.iter().map(String::as_str))
                .push_bind(
                    ") AND EXISTS (SELECT 1 FROM library_items AS s \
                     WHERE s.org_id = li.org_id AND s.visibility = 'workspace' \
                     AND s.citekey IS NOT NULL AND s.workspace_id = ",
                    Id(workspace_id),
                )
                .push(
                    " AND lower(s.citekey) = lower(li.citekey)) \
                     ORDER BY lower(li.citekey), li.created_at, li.library_id, li.item_key",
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
