//! A paper fetched by its DOI or arXiv identifier, written as its owner's one item of the
//! work it names. The item is the owner's of a DOI of the work, in any library, or else
//! the one at the key the identifier gives in `users/1`, if it has no DOI; one there with
//! another DOI is another work, which keeps its key, and the paper takes the next from its
//! identifier. Two fetches of one work find and write the item one after the other, under
//! the turns of the work's names ([`LockRank::RemotePaper`]): neither moves an item shared
//! in one workspace to another.

use fvoci_model::dav::library_item::{
    LibraryItem, LibraryVisibility, UpsertLibraryItem, ZoteroItemKey, ZoteroLibraryId,
};
use fvoci_model::paper::deterministic_item_key;

use super::{
    LIBRARY_ITEM_COLUMNS, check_item_in_tx, lock_library_item_row_in_tx,
    put_library_item_row_in_tx, write_library_item_row_in_tx,
};
use crate::Store;
use crate::db::{Id, LockRank, RowLock, Scope};
use crate::error::StoreError;

/// How many keys from its identifier a paper is tried under: the first is another work's
/// once in some 10^12 of the owner's items, so the last is not reached.
const KEY_TRIES: u32 = 8;

/// A paper fetched by its identifier, whose item [`Store::find_remote_paper`] and
/// [`Store::write_remote_paper`] look for.
#[derive(Debug, Clone, Copy)]
pub struct RemotePaper<'a> {
    /// Whose item it is.
    pub owner_id: &'a str,
    /// The workspace it is fetched in.
    pub workspace_id: &'a str,
    /// The DOIs that name the work, in any letter case.
    pub dois: &'a [String],
    /// The seed of its identifier (`PaperIdentifier::canonical_seed`), of which its item's
    /// key is made ([`deterministic_item_key`]).
    pub seed: &'a str,
}

/// The owner's item of a fetched paper's work, or the place of a new one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemotePaperMatch {
    /// The item, if the owner has one of the work.
    pub item: Option<LibraryItem>,
    /// Its library, or `users/1` for a new one.
    pub library_id: ZoteroLibraryId,
    /// Its key, or the first from the identifier that no item has.
    pub item_key: ZoteroItemKey,
}

impl RemotePaperMatch {
    /// Whether the item is shared in a workspace other than `workspace_id`.
    #[must_use]
    pub fn in_another_workspace(&self, workspace_id: &str) -> bool {
        self.item.as_ref().is_some_and(|item| {
            matches!(&item.visibility, LibraryVisibility::Workspace(ws) if ws != workspace_id)
        })
    }
}

/// What [`Store::write_remote_paper`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemotePaperWrite {
    /// The item was written.
    Written(Box<WrittenPaper>),
    /// The work's item is shared in another workspace: nothing is written.
    InAnotherWorkspace,
    /// Another write changed the item between its read and its hold (shared, unshared, or
    /// given another file or DOI), or put another at its key: nothing is written.
    Changed,
}

/// The item of a fetched paper, as [`Store::write_remote_paper`] wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrittenPaper {
    /// The item as written.
    pub item: LibraryItem,
    /// The item as it was, if there was one.
    pub before: Option<LibraryItem>,
}

impl Store {
    /// The owner's item of the work `paper` names, read without the turns of its names:
    /// a fetch looks first, so that it refuses a paper of another workspace before it
    /// downloads its file.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] if every key from the identifier is another
    /// work's, or [`StoreError::Database`].
    pub async fn find_remote_paper(
        &self,
        paper: RemotePaper<'_>,
    ) -> Result<RemotePaperMatch, StoreError> {
        self.with_conn(async |scope| find_in_tx(scope, paper).await)
            .await
    }

    /// Writes the item `make` gives of the work's item, found again under the turns of the
    /// paper's names; refused if that item is shared in another workspace or changed before
    /// its row is held. `make` keeps the owner, library and key of the match it is given.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] if `make` gives another owner, library or key,
    /// or otherwise as [`Store::find_remote_paper`] and [`Store::upsert_library_item`] do.
    pub async fn write_remote_paper(
        &self,
        paper: RemotePaper<'_>,
        make: impl FnOnce(&RemotePaperMatch) -> UpsertLibraryItem,
    ) -> Result<RemotePaperWrite, StoreError> {
        self.transaction(async |scope| {
            take_turns_in_tx(scope, paper).await?;
            let found = find_in_tx(scope, paper).await?;
            if found.in_another_workspace(paper.workspace_id) {
                return Ok(RemotePaperWrite::InAnotherWorkspace);
            }
            let item = make(&found);
            if item.owner_id != paper.owner_id
                || item.library_id != found.library_id
                || item.item_key != found.item_key
            {
                return Err(StoreError::InvalidInput(
                    "a fetched paper is written as the item found for it",
                ));
            }
            check_item_in_tx(scope, &item).await?;
            // Held as found, or put down where none was: a write that is not under the
            // turns (a share, the plugin's sync) may have come between.
            let unchanged = match &found.item {
                None => put_library_item_row_in_tx(scope, &item).await?,
                Some(before) => lock_library_item_row_in_tx(scope, &item)
                    .await?
                    .is_some_and(|now| same_place(before, &now)),
            };
            if !unchanged {
                return Ok(RemotePaperWrite::Changed);
            }
            let analyzed = crate::paper::analyze_item_metadata(&item);
            let written = write_library_item_row_in_tx(scope, &item, &analyzed).await?;
            Ok(RemotePaperWrite::Written(Box::new(WrittenPaper {
                item: written,
                before: found.item,
            })))
        })
        .await
    }
}

/// Takes the turns of the names of `paper`'s work until the transaction ends: its DOIs,
/// in lower case, and the first key from its identifier, each the owner's, in their order.
async fn take_turns_in_tx(scope: &mut Scope<'_>, paper: RemotePaper<'_>) -> Result<(), StoreError> {
    let mut names: Vec<String> = paper
        .dois
        .iter()
        .map(|doi| {
            format!(
                "{}\u{1}doi\u{1}{}",
                paper.owner_id,
                doi.to_ascii_lowercase()
            )
        })
        .collect();
    let key = deterministic_item_key(paper.seed);
    names.push(format!("{}\u{1}key\u{1}{}", paper.owner_id, key.as_str()));
    names.sort_unstable();
    names.dedup();
    for name in names {
        scope.record_lock(LockRank::RemotePaper, &name, RowLock::Update);
        let mut sql =
            scope.sql("SELECT pg_advisory_xact_lock(hashtext('remote_papers'), hashtext(");
        sql.bind(name.as_str()).push("))");
        scope.fetch_optional(sql).await?;
    }
    Ok(())
}

/// The owner's item of `paper`'s work, unheld: by a DOI of the work, else at the first key
/// from its identifier whose item has no DOI, or none.
async fn find_in_tx(
    scope: &mut Scope<'_>,
    paper: RemotePaper<'_>,
) -> Result<RemotePaperMatch, StoreError> {
    let dois: Vec<String> = paper.dois.iter().map(|d| d.to_ascii_lowercase()).collect();
    if !dois.is_empty() {
        let mut sql = scope.sql([
            "SELECT ",
            LIBRARY_ITEM_COLUMNS,
            " FROM library_items WHERE owner_id = ",
        ]);
        sql.bind(Id(paper.owner_id))
            .push(" AND lower(doi) IN (")
            .bind_list(dois.iter().map(String::as_str))
            .push(
                ") ORDER BY (library_id = 'users/1') DESC, updated_at DESC, library_id, \
                 item_key LIMIT 1",
            );
        if let Some(item) = scope.first::<LibraryItem>(sql).await? {
            return Ok(RemotePaperMatch {
                library_id: item.library_id,
                item_key: item.item_key.clone(),
                item: Some(item),
            });
        }
    }
    let library_id = ZoteroLibraryId::User(1);
    for n in 0..KEY_TRIES {
        let item_key = if n == 0 {
            deterministic_item_key(paper.seed)
        } else {
            deterministic_item_key(&format!("{}#{n}", paper.seed))
        };
        let mut sql = scope.sql([
            "SELECT ",
            LIBRARY_ITEM_COLUMNS,
            " FROM library_items WHERE owner_id = ",
        ]);
        sql.bind(Id(paper.owner_id))
            .push_bind(" AND library_id = ", library_id.to_string())
            .push_bind(" AND item_key = ", item_key.as_str());
        match scope.first::<LibraryItem>(sql).await? {
            // Another work's: its DOI is none of this one's.
            Some(item) if item.doi.is_some() => {}
            item => {
                return Ok(RemotePaperMatch {
                    item,
                    library_id,
                    item_key,
                });
            }
        }
    }
    Err(StoreError::InvalidInput(
        "every key from the paper's identifier is another work's",
    ))
}

/// Whether `now` is `before` in what a fetch decided by: its place, file and DOI.
fn same_place(before: &LibraryItem, now: &LibraryItem) -> bool {
    before.visibility == now.visibility
        && before.dav_node_id == now.dav_node_id
        && before.doi == now.doi
}
