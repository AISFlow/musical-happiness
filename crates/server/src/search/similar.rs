//! The papers of the library likest one: by the vectors the job already made of their
//! pages, so that asking spends nothing on a provider, and only of the organization's
//! active model.
//!
//! A paper is asked by its item or its file, as its pages are; the papers like it are
//! those the caller reads in the workspace, as the search's are, the paper and its copies
//! aside. Where the organization makes no vectors, or its model is being changed, nothing
//! is asked and the answer says why. The asking is one of the caller's searches: their
//! allowance, one of the turns the vectors may hold of the database's searches, and the
//! search's three seconds; where it has none, or no answer in time, the answer is empty
//! and says why (`busy`, `timeout`).

use fvoci_model::WorkspaceRole;
use fvoci_model::search::embedding::{SimilarPapers, VectorsUsed};

use crate::app::{App, LibraryItemLocator, PaperReader};
use crate::error::AppError;

/// How many papers are shown like one.
pub const SIMILAR_PAPERS: usize = 5;

/// The paper asked of, as the locator names it, before the search is admitted.
enum Seed<'a> {
    /// By the key of its item in a library.
    Item(&'a str),
    /// By its file.
    File(&'a str),
}

impl App {
    /// The papers likest the one `locator` names (its item, or its file), of those
    /// `reader` reads, by the vectors already made of their pages: none, and why, where
    /// the organization's vectors are not to be read.
    ///
    /// # Errors
    ///
    /// Returns 404 for a guest, or an item the reader does not read or that has no file;
    /// 400 where `locator` names neither; 429 past the reader's allowance of searches.
    pub async fn similar_papers(
        &self,
        reader: PaperReader<'_>,
        locator: LibraryItemLocator<'_>,
    ) -> Result<SimilarPapers, AppError> {
        if reader.role == WorkspaceRole::Guest {
            return Err(AppError::not_found("workspace"));
        }
        let seed = match (locator.item_key, locator.dav_node_id) {
            (Some(key), _) => Seed::Item(key),
            (None, Some(id)) => Seed::File(id),
            (None, None) => {
                return Err(AppError::bad_request(
                    "either itemKey or davNodeId must be provided",
                ));
            }
        };
        let by = self
            .search()
            .admit(reader.user_id)
            .map_err(AppError::rate_limited)?;
        let dav_node_id = match seed {
            Seed::Item(key) => {
                let Some(_turn) = self.search().database_turn(by.into()).await else {
                    return Err(super::unavailable());
                };
                let resolved = tokio::time::timeout_at(
                    by.into(),
                    self.resolve_visible_library_item(
                        reader,
                        key,
                        locator.owner_id,
                        locator.library_id,
                    ),
                )
                .await
                .map_err(|_| super::unavailable())??;
                resolved
                    .item
                    .dav_node_id
                    .ok_or_else(|| AppError::not_found("library_file"))?
            }
            Seed::File(id) => id.to_owned(),
        };
        let model = match self.active_route(by).await {
            Ok(active) => active.model,
            Err(used) => {
                self.metrics().search_vectors(used.as_str());
                return Ok(SimilarPapers {
                    hits: Vec::new(),
                    vectors: used,
                });
            }
        };
        let store = self.store().clone();
        let (caller_id, workspace_id) = (reader.user_id.to_owned(), reader.workspace_id.to_owned());
        let ask = async move {
            let Some(hits) = store
                .similar_papers(
                    &caller_id,
                    &workspace_id,
                    &dav_node_id,
                    &model,
                    SIMILAR_PAPERS,
                    by,
                )
                .await?
            else {
                return Ok(None);
            };
            if hits.is_empty() {
                let Some(pending) = store
                    .paper_seed_pending(&caller_id, &workspace_id, &dav_node_id, &model, by)
                    .await?
                else {
                    return Ok(None);
                };
                if pending {
                    return Ok(Some((Vec::new(), VectorsUsed::Indexing)));
                }
            }
            Ok(Some((hits, VectorsUsed::On)))
        };
        let (hits, vectors) = match self.search().vector_in_turn(by, ask).await {
            Ok((hits, used)) => (hits, used),
            Err(used) => (Vec::new(), used),
        };
        self.metrics().search_vectors(vectors.as_str());
        Ok(SimilarPapers { hits, vectors })
    }
}
