//! Inline `[@citekey]` citations as each reader reads them: which item a key names in a
//! workspace (`resolveCitekeys`), the cards and pages whose bodies cite an item (merged
//! into Lab Citation Backlinks and their counts), and the items a body cites.
//!
//! Whose item a key names is decided here, for the reader and as things are now, never
//! when the body is written (`Store::resolve_citekeys`): an item shared into the
//! workspace before the reader's own private one, and nothing the reader does not see.
//! A key that names no item the reader sees stays the text it is, and says nothing of
//! whether another member has a private item of that key.

use std::collections::HashMap;

use fvoci_model::Body;
use fvoci_model::paper::citekey::Citekey;
use fvoci_model::paper::inline_citation::{CitekeyResolution, cited_keys};
use fvoci_model::paper::{PaperBacklinkView, PaperScope};
use fvoci_store::paper::VisibleLibraryItemRow;

use super::{PaperReader, require_non_guest, to_item_view};
use crate::app::App;
use crate::error::AppError;

/// The most keys one question resolves.
pub(crate) const MAX_RESOLVE_KEYS: usize = 50;

/// The most items one export of a library writes.
pub(crate) const MAX_EXPORT_ITEMS: i64 = 1_000;

/// The key of an item: its owner, library and item key.
type ItemId = (String, String, String);

fn item_id(row: &VisibleLibraryItemRow) -> ItemId {
    (
        row.item.owner_id.clone(),
        row.item.library_id.to_string(),
        row.item.item_key.as_str().to_owned(),
    )
}

/// The row of `rows` whose key is `key` in any case.
fn named<'r>(
    rows: &'r [VisibleLibraryItemRow],
    key: &Citekey,
) -> Option<&'r VisibleLibraryItemRow> {
    rows.iter().find(|row| {
        row.item
            .citekey
            .as_deref()
            .is_some_and(|own| own.eq_ignore_ascii_case(key.as_str()))
    })
}

/// `raw` as keys, each once in any case, in the order given.
///
/// # Errors
///
/// Returns 400 for more than [`MAX_RESOLVE_KEYS`] keys or one that is no key.
fn parse_keys(raw: &[String]) -> Result<Vec<Citekey>, AppError> {
    if raw.len() > MAX_RESOLVE_KEYS {
        return Err(AppError::bad_request(format_args!(
            "at most {MAX_RESOLVE_KEYS} citation keys are resolved at once"
        ))
        .with_parameter("keys"));
    }
    let mut keys: Vec<Citekey> = Vec::with_capacity(raw.len());
    for text in raw {
        let key: Citekey = text.parse().map_err(|error| {
            AppError::bad_request(format_args!("{error}: {text:?}")).with_parameter("keys")
        })?;
        if !keys.iter().any(|seen| seen.folded() == key.folded()) {
            keys.push(key);
        }
    }
    Ok(keys)
}

impl App {
    /// What `raw` keys name for `reader`, each once (in any case) and in the order asked:
    /// the item, or none where the reader sees no item of that key.
    ///
    /// # Errors
    ///
    /// Returns 400 for more than 50 keys or one that is no key, 404 for a guest of the
    /// workspace, and the store's error.
    pub async fn resolve_citekeys(
        &self,
        reader: PaperReader<'_>,
        raw: &[String],
    ) -> Result<Vec<CitekeyResolution>, AppError> {
        require_non_guest(reader)?;
        let keys = parse_keys(raw)?;
        let rows = self.cited_rows(reader, &keys).await?;
        let shadowed = self
            .store()
            .shadowed_own_citekeys(reader.user_id, reader.workspace_id, &keys)
            .await?;
        let view = |row: &VisibleLibraryItemRow| to_item_view(row.clone(), reader.user_id, 0);
        Ok(keys
            .iter()
            .map(|key| {
                let item = named(&rows, key);
                // Told only where the key names another's paper, not the reader's own.
                let shadowed_own = item
                    .filter(|row| row.item.owner_id != reader.user_id)
                    .and_then(|_| named(&shadowed, key))
                    .map(view);
                CitekeyResolution {
                    key: key.as_str().to_owned(),
                    item: item.map(view),
                    shadowed_own,
                }
            })
            .collect())
    }

    /// The items `raw` keys name for `reader`, in the order asked, those that name none
    /// left out.
    ///
    /// # Errors
    ///
    /// As [`App::resolve_citekeys`].
    pub(crate) async fn cited_items_by_keys(
        &self,
        reader: PaperReader<'_>,
        raw: &[String],
    ) -> Result<Vec<VisibleLibraryItemRow>, AppError> {
        require_non_guest(reader)?;
        let keys = parse_keys(raw)?;
        let rows = self.cited_rows(reader, &keys).await?;
        Ok(keys
            .iter()
            .filter_map(|key| named(&rows, key).cloned())
            .collect())
    }

    async fn cited_rows(
        &self,
        reader: PaperReader<'_>,
        keys: &[Citekey],
    ) -> Result<Vec<VisibleLibraryItemRow>, AppError> {
        Ok(self
            .store()
            .resolve_citekeys(reader.user_id, reader.workspace_id, keys)
            .await?)
    }

    /// `manual`, the backlinks of `row` by citations attached to blocks, with the cards
    /// and pages of `readable` whose text cites `row` where its key names it for the
    /// reader; a block already among them is not listed twice.
    pub(crate) async fn with_inline_backlinks(
        &self,
        reader: PaperReader<'_>,
        row: &VisibleLibraryItemRow,
        readable: &[String],
        mut manual: Vec<PaperBacklinkView>,
    ) -> Result<Vec<PaperBacklinkView>, AppError> {
        let Some(key) = row.item.citekey.as_deref().and_then(|k| k.parse().ok()) else {
            return Ok(manual);
        };
        let rows = self.cited_rows(reader, std::slice::from_ref(&key)).await?;
        if named(&rows, &key).map(item_id) != Some(item_id(row)) {
            return Ok(manual);
        }
        let inline = self.store().list_inline_backlinks(&key, readable).await?;
        for view in inline {
            if !manual.iter().any(|seen| seen.block_id == view.block_id) {
                manual.push(view);
            }
        }
        Ok(manual)
    }

    /// How many cards and pages of `readable` cite each of `rows`: by a citation attached
    /// to them, and in their text ([`Self::inline_backlink_counts`]).
    pub(crate) async fn backlink_counts(
        &self,
        reader: PaperReader<'_>,
        rows: &[VisibleLibraryItemRow],
        readable: &[String],
    ) -> Result<HashMap<ItemId, u32>, AppError> {
        let mut counts = self.store().count_paper_backlinks_by_item(readable).await?;
        for (item, inline) in self.inline_backlink_counts(reader, rows, readable).await? {
            *counts.entry(item).or_default() += inline;
        }
        Ok(counts)
    }

    /// How many cards and pages of `readable` cite each of `rows` in their text, for the
    /// rows whose keys name them for the reader; a block that cites the row by a citation
    /// attached to it too is not counted again, as the row's detail lists it once.
    pub(crate) async fn inline_backlink_counts(
        &self,
        reader: PaperReader<'_>,
        rows: &[VisibleLibraryItemRow],
        readable: &[String],
    ) -> Result<HashMap<ItemId, u32>, AppError> {
        let mut keys: Vec<Citekey> = rows
            .iter()
            .filter_map(|row| row.item.citekey.as_deref()?.parse().ok())
            .collect();
        keys.sort_unstable_by_key(Citekey::folded);
        keys.dedup_by_key(|key| key.folded());
        if keys.is_empty() || readable.is_empty() {
            return Ok(HashMap::new());
        }
        let resolved = self.cited_rows(reader, &keys).await?;
        let ids: Vec<(Citekey, ItemId)> = keys
            .into_iter()
            .filter_map(|key| {
                let id = item_id(named(&resolved, &key)?);
                Some((key, id))
            })
            .collect();
        let named_items: Vec<(Citekey, [&str; 3])> = ids
            .iter()
            .map(|(key, (owner, library, item))| {
                (
                    key.clone(),
                    [owner.as_str(), library.as_str(), item.as_str()],
                )
            })
            .collect();
        let counts = self
            .store()
            .count_inline_backlinks(&named_items, readable)
            .await?;
        Ok(ids
            .into_iter()
            .filter_map(|(key, id)| Some((id, *counts.get(&key.folded())?)))
            .collect())
    }

    /// The items of `body` the reader sees by the keys it cites, in the order cited.
    pub(crate) async fn cited_items(
        &self,
        reader: PaperReader<'_>,
        body: Option<&Body>,
    ) -> Result<Vec<VisibleLibraryItemRow>, AppError> {
        let keys = body.map_or_default(cited_keys);
        let rows = self.cited_rows(reader, &keys).await?;
        Ok(keys
            .iter()
            .filter_map(|key| named(&rows, key).cloned())
            .collect())
    }

    /// The items of `scope` the reader sees, at most [`MAX_EXPORT_ITEMS`], newest first.
    ///
    /// # Errors
    ///
    /// Returns 404 for a guest of the workspace, and the store's error.
    pub(crate) async fn scoped_items(
        &self,
        reader: PaperReader<'_>,
        scope: PaperScope,
    ) -> Result<Vec<VisibleLibraryItemRow>, AppError> {
        require_non_guest(reader)?;
        let (rows, _) = self
            .store()
            .list_visible_library_items(
                reader.user_id,
                reader.workspace_id,
                scope,
                MAX_EXPORT_ITEMS,
                0,
            )
            .await?;
        Ok(rows)
    }
}
