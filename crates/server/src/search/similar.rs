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
        let dav_node_id = match (locator.item_key, locator.dav_node_id) {
            (Some(key), _) => self
                .resolve_visible_library_item(reader, key, locator.owner_id, locator.library_id)
                .await?
                .item
                .dav_node_id
                .ok_or_else(|| AppError::not_found("library_file"))?,
            (None, Some(id)) => id.to_owned(),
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
            store
                .similar_papers(
                    &caller_id,
                    &workspace_id,
                    &dav_node_id,
                    &model,
                    SIMILAR_PAPERS,
                    by,
                )
                .await
        };
        let (hits, vectors) = match self.search().vector_in_turn(by, ask).await {
            Ok(hits) => (hits, VectorsUsed::On),
            Err(used) => (Vec::new(), used),
        };
        self.metrics().search_vectors(vectors.as_str());
        Ok(SimilarPapers { hits, vectors })
    }
}
