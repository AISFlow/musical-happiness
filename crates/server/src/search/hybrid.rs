//! The vectors of a search, beside its words.
//!
//! Where the organization embeds its text (a shared one, whose plan lets it, with a
//! model active and the same model its route resolves to), what was typed is embedded
//! by the query lane ([`Embedder::embed_query`](super::embed::Embedder::embed_query):
//! a few calls at once, a second at most, a breaker), and the blocks and the papers
//! nearest it are asked of the database as the words ask theirs: the same containers,
//! kinds and readers, in a turn of the searches of the database by the search's time,
//! each block checked as a hit of the words is. Their lists join those of the words
//! where every list joins ([`super::fuse`]), the same hit once.
//!
//! The vectors never fail a search. Whatever keeps them (a space of a person, no plan
//! for them, a model still being made, the lane busy, late or failing, the database
//! late) the search goes on by its words alone, as it would without them, and says why
//! ([`VectorsUsed`], counted in `search_vectors_total`). A search of a card's number or
//! key, or of words the analysis leaves nothing of, asks no vector at all.

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use fvoci_model::SearchHit;
use fvoci_model::card_key::{parse_card_key, parse_hash_card_key};
use fvoci_model::paper::{PaperScope, PaperSearchHit, PaperSearchResponse};
use fvoci_model::search::embedding::{Embedding, ModelId, VectorsUsed, query_text};
use fvoci_store::embeddings::{EmbeddingOrg, VectorFound, VectorQuery};
use fvoci_store::paper::PaperSearchInput;
use fvoci_store::{StoreError, TextSearch};

use super::PapersAsked;
use super::database::words;
use super::embed::Route;
use super::find::{ASKED_FOR_ALL, ASKED_FOR_LISTED, Asked, Check, found_hit};
use super::fuse::{RRF_K, fuse};
use super::papers::{pages_asked, paper_hits};
use super::query::card_number_query;
use super::snippet::snippet_for_document;
use super::sources::Blocks;
use crate::app::App;
use crate::error::AppError;

/// Whether `asked` is an exact card-number (`#12`) or card-key (`#LAB-42` / `LAB-42`)
/// query: none of these ask the embedding provider or fuse semantic hits.
fn is_exact_card_query(asked: &Asked) -> bool {
    card_number_query(&asked.text).is_some()
        || parse_hash_card_key(&asked.text).is_some()
        || parse_card_key(&asked.text).is_some()
}

/// Bounds a vector permission/hydration recheck by `by`, mapping deadline expiry or
/// store failure to [`VectorsUsed::Timeout`] so lexical search is never held up.
async fn bound_recheck<T>(
    by: Instant,
    work: impl Future<Output = Result<T, AppError>>,
) -> Result<T, VectorsUsed> {
    match tokio::time::timeout_at(by.into(), work).await {
        Ok(Ok(kept)) => Ok(kept),
        Ok(Err(error)) => {
            tracing::warn!(%error, "the blocks nearest a search were not checked");
            Err(VectorsUsed::Timeout)
        }
        Err(_) => Err(VectorsUsed::Timeout),
    }
}

/// What a search found, and what it says of its vectors: `None` where it asked none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// The hits, the best first.
    pub hits: Vec<SearchHit>,
    /// What became of the vectors.
    pub vectors: Option<VectorsUsed>,
}

/// What the vectors of a search found: their lists, the nearest first, and what the
/// search says of them.
#[derive(Debug, Default)]
pub(super) struct VectorLists {
    pub(super) lists: Vec<Vec<SearchHit>>,
    pub(super) used: Option<VectorsUsed>,
}

/// Who searches where, among what: what the vectors are asked with.
#[derive(Debug, Clone, Copy)]
pub(super) struct Near<'a> {
    pub(super) user_id: &'a str,
    pub(super) workspace_id: &'a str,
    /// The containers the user reads that the search looks in.
    pub(super) theirs: &'a HashSet<String>,
    /// Whether the search is of a card's number or key: no vector is asked.
    pub(super) by_number: bool,
}

/// What the vectors of an organization are read by: its route, and the model of its
/// vectors, the same as its route's.
pub(super) struct ActiveRoute {
    org: EmbeddingOrg,
    route: Route,
    pub(super) model: ModelId,
}

/// A query's vector, owned: a search of the database is asked in a task of its own.
#[derive(Debug, Clone)]
struct QueryVector {
    model: ModelId,
    embedding: Embedding,
}

impl QueryVector {
    const fn query(&self) -> VectorQuery<'_> {
        VectorQuery {
            model: &self.model,
            embedding: &self.embedding,
        }
    }
}

impl App {
    /// What the vectors find for `asked`, as the module says: never an error.
    pub(super) async fn vector_lists(
        &self,
        near: Near<'_>,
        asked: &Asked,
        by: Instant,
    ) -> VectorLists {
        if near.by_number || is_exact_card_query(asked) {
            return VectorLists::default();
        }
        let blocks = asked.sources.finds_blocks() && !near.theirs.is_empty();
        let papers = asked.sources.papers;
        if !(blocks || papers) || fvoci_analyzer::analyze_query(&asked.text).is_none() {
            return VectorLists::default();
        }
        let vector = match self.query_vector(&asked.text, by).await {
            Ok(vector) => vector,
            Err(used) => return self.vectors_were(Vec::new(), used),
        };
        // Hold a single vector-search slot for the whole workspace search so two
        // concurrent workspace searches can both use vectors without starving each other.
        let Ok(_slot) = self.search().try_vector_slot() else {
            return self.vectors_were(Vec::new(), VectorsUsed::Busy);
        };
        let block_res = if blocks {
            self.nearest_blocks(near, asked, &vector, by).await
        } else {
            Ok(Vec::new())
        };
        let paper_res = if papers {
            self.nearest_pages_held(near, asked, &vector, by)
                .await
                .map(|pages| paper_hits(pages, asked.limit))
        } else {
            Ok(Vec::new())
        };
        let mut first_err = None;
        let mut lists = Vec::new();
        for list in [block_res, paper_res] {
            match list {
                Ok(list) if !list.is_empty() => lists.push(list),
                Ok(_) => {}
                Err(why) => {
                    first_err.get_or_insert(why);
                }
            }
        }
        // Only report a failure status when no vector hits were fused into the response.
        let used = if lists.is_empty() {
            first_err.unwrap_or(VectorsUsed::On)
        } else {
            VectorsUsed::On
        };
        self.vectors_were(lists, used)
    }

    /// The papers `asked` finds in the library, by its words and by its vectors, joined:
    /// the library's search and the assistant's `paper_search`. As the module says, the
    /// vectors never fail it.
    ///
    /// # Errors
    ///
    /// As [`App::papers_in_turn`], of the words alone.
    pub(crate) async fn papers_with_vectors(
        &self,
        asked: PapersAsked,
        by: Instant,
    ) -> Result<PaperSearchResponse, AppError> {
        let limit = asked.limit;
        let ask_vectors = fvoci_analyzer::analyze_query(&asked.query).is_some();
        let near = async {
            if !ask_vectors {
                return (Vec::new(), None);
            }
            let vector = match self.query_vector(&asked.query, by).await {
                Ok(vector) => vector,
                Err(used) => return (Vec::new(), Some(used)),
            };
            match self.nearest_pages_of(&asked, &vector, by).await {
                Ok(pages) => (pages, Some(VectorsUsed::On)),
                Err(why) => (Vec::new(), Some(why)),
            }
        };
        let (words, (near, used)) = tokio::join!(self.papers_in_turn(asked.clone(), by), near);
        let words = words?;
        if let Some(used) = used {
            self.metrics().search_vectors(used.as_str());
        }
        let mut hits = fuse(
            vec![words.hits, near],
            |page| {
                (
                    page.owner_id.clone(),
                    page.library_id.clone(),
                    page.item_key.clone(),
                    page.dav_node_id.clone(),
                    page.page_number,
                )
            },
            RRF_K,
        );
        hits.truncate(limit);
        Ok(PaperSearchResponse {
            hits,
            query_cut: words.query_cut,
            vectors: used,
        })
    }

    /// Counts the search's vectors as `used`, with what they found.
    fn vectors_were(&self, lists: Vec<Vec<SearchHit>>, used: VectorsUsed) -> VectorLists {
        self.metrics().search_vectors(used.as_str());
        VectorLists {
            lists,
            used: Some(used),
        }
    }

    /// The organization's route and the model of its vectors, read by `by`: or why its
    /// vectors are not to be read (none made, or of a model other than its route's).
    pub(super) async fn active_route(&self, by: Instant) -> Result<ActiveRoute, VectorsUsed> {
        let read = async {
            let org = self.store().embedding_org().await?;
            let route = self.embedding_route(&org).await?;
            Ok::<_, AppError>((org, route))
        };
        let (org, route) = match tokio::time::timeout_at(by.into(), read).await {
            Ok(Ok(read)) => read,
            Ok(Err(error)) => {
                tracing::warn!(%error, "the embeddings of a search were not read");
                return Err(VectorsUsed::ProviderFailed);
            }
            Err(_) => return Err(VectorsUsed::Timeout),
        };
        let model = route.model().cloned().ok_or(VectorsUsed::VectorsOff)?;
        if org.settings.active.as_ref() != Some(&model) {
            return Err(VectorsUsed::Indexing);
        }
        Ok(ActiveRoute { org, route, model })
    }

    /// The vector of `text` by the organization's active model, by `by`; or why there
    /// is none.
    async fn query_vector(&self, text: &str, by: Instant) -> Result<QueryVector, VectorsUsed> {
        let ActiveRoute { org, route, model } = self.active_route(by).await?;
        let query = query_text(text, model.token_unit()).ok_or(VectorsUsed::VectorsOff)?;
        let embedder = self.search().embedder();
        let embedding = embedder
            .embed_query(&org.org_id, &route, query.as_str(), by)
            .await
            .map_err(super::embed::Fallback::used)?;
        Ok(QueryVector { model, embedding })
    }

    /// The blocks nearest `vector` among those `near` looks in, checked as the words'
    /// hits are under `by`, the nearest first. Caller holds a vector-search slot.
    async fn nearest_blocks(
        &self,
        near: Near<'_>,
        asked: &Asked,
        vector: &QueryVector,
        by: Instant,
    ) -> Result<Vec<SearchHit>, VectorsUsed> {
        let mut listed: Vec<String> = near.theirs.iter().cloned().collect();
        listed.sort_unstable();
        let containers = (listed.len() <= self.search().most_listed).then_some(listed);
        let factor = if containers.is_some() {
            ASKED_FOR_LISTED
        } else {
            ASKED_FOR_ALL
        };
        let fetch = asked.limit.saturating_mul(factor).min(100);
        let limit = i64::try_from(fetch).unwrap_or(100);
        let store = self.store().clone();
        let workspace_id = near.workspace_id.to_owned();
        let (kind, own) = (
            asked.sources.kind,
            asked.sources.blocks == Some(Blocks::OwnAndFiles),
        );
        let vector = vector.clone();
        let ask = async move {
            let begun = AtomicBool::new(false);
            let search = TextSearch {
                workspace_id: &workspace_id,
                containers: containers.as_deref(),
                kind,
                own,
                query: None,
                typed: "",
                begun: &begun,
            };
            let found = store
                .nearest_blocks(&search, vector.query(), limit, by)
                .await?;
            Ok::<_, StoreError>(match found {
                VectorFound::Found(ids) => Some(ids),
                VectorFound::OutOfTime => None,
            })
        };
        let ids = self.search().in_vector_turn(by, ask).await?;
        let mut check = Check::new(near.user_id, near.workspace_id, kind, near.theirs);
        let words = words(&asked.text);
        let mut kept = bound_recheck(by, self.check_hits(&mut check, ids, |id| id)).await?;
        kept.truncate(asked.limit);
        Ok(kept
            .into_iter()
            .map(|(_, document)| {
                let snippet = snippet_for_document(&document, &words);
                // Vector hits rank by semantic chunk without a matched lexical filename,
                // so `file` is omitted even under `Blocks::FilesOnly`.
                found_hit(document, snippet, None)
            })
            .collect())
    }

    /// The pages of the library nearest `vector` that the workspace's search of `asked`
    /// would search, while the caller already holds a vector-search slot.
    async fn nearest_pages_held(
        &self,
        near: Near<'_>,
        asked: &Asked,
        vector: &QueryVector,
        by: Instant,
    ) -> Result<Vec<PaperSearchHit>, VectorsUsed> {
        let asked = PapersAsked {
            caller_id: near.user_id.to_owned(),
            workspace_id: near.workspace_id.to_owned(),
            query: asked.text.clone(),
            scope: PaperScope::All,
            limit: pages_asked(asked.limit),
        };
        let store = self.store().clone();
        let vector = vector.clone();
        let ask = async move {
            let input = PaperSearchInput {
                caller_id: &asked.caller_id,
                workspace_id: &asked.workspace_id,
                query: &asked.query,
                scope: asked.scope,
                limit: asked.limit,
                by,
            };
            store.nearest_pages(&input, vector.query()).await
        };
        self.search().in_vector_turn(by, ask).await
    }

    /// The pages of the library nearest `vector` that `asked` would search; or why there
    /// are none, as for the blocks.
    async fn nearest_pages_of(
        &self,
        asked: &PapersAsked,
        vector: &QueryVector,
        by: Instant,
    ) -> Result<Vec<PaperSearchHit>, VectorsUsed> {
        let store = self.store().clone();
        let (asked, vector) = (asked.clone(), vector.clone());
        let ask = async move {
            let input = PaperSearchInput {
                caller_id: &asked.caller_id,
                workspace_id: &asked.workspace_id,
                query: &asked.query,
                scope: asked.scope,
                limit: asked.limit,
                by,
            };
            store.nearest_pages(&input, vector.query()).await
        };
        self.search().vector_in_turn(by, ask).await
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[tokio::test]
    async fn bound_recheck_times_out_at_the_search_deadline() {
        let by = Instant::now() + Duration::from_millis(50);
        let started = Instant::now();
        let res = bound_recheck(by, std::future::pending::<Result<(), AppError>>()).await;
        assert_eq!(res, Err(VectorsUsed::Timeout));
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "recheck must not wait past deadline: {:?}",
            started.elapsed()
        );
    }
}
