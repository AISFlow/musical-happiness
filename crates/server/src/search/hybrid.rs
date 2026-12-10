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
use fvoci_model::paper::{PaperScope, PaperSearchHit, PaperSearchResponse};
use fvoci_model::search::embedding::{Embedding, ModelId, VectorsUsed, query_text};
use fvoci_store::embeddings::{EmbeddingOrg, VectorFound, VectorQuery};
use fvoci_store::paper::PaperSearchInput;
use fvoci_store::{StoreError, TextSearch};

use super::PapersAsked;
use super::database::words;
use super::embed::Route;
use super::find::{Asked, Check, found_hit};
use super::fuse::{RRF_K, fuse};
use super::papers::{pages_asked, paper_hits};
use super::snippet::snippet_for_document;
use super::sources::Blocks;
use crate::app::App;
use crate::error::AppError;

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
        let blocks = asked.sources.finds_blocks()
            && !near.theirs.is_empty()
            && !near.by_number
            && asked.card_number().is_none();
        let papers = asked.sources.papers;
        if !(blocks || papers) || fvoci_analyzer::analyze_query(&asked.text).is_none() {
            return VectorLists::default();
        }
        let vector = match self.query_vector(&asked.text, by).await {
            Ok(vector) => vector,
            Err(used) => return self.vectors_were(Vec::new(), used),
        };
        let (blocks, papers) = tokio::join!(
            async {
                if blocks {
                    self.nearest_blocks(near, asked, &vector, by).await
                } else {
                    Ok(Vec::new())
                }
            },
            async {
                if papers {
                    let pages = self.nearest_pages(near, asked, &vector, by).await;
                    pages.map(|pages| paper_hits(pages, asked.limit))
                } else {
                    Ok(Vec::new())
                }
            },
        );
        let mut used = VectorsUsed::On;
        let mut lists = Vec::new();
        for list in [blocks, papers] {
            match list {
                Ok(list) if !list.is_empty() => lists.push(list),
                Ok(_) => {}
                Err(why) => used = why,
            }
        }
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
        let near = async {
            let vector = match self.query_vector(&asked.query, by).await {
                Ok(vector) => vector,
                Err(used) => return (Vec::new(), used),
            };
            match self.nearest_pages_of(&asked, &vector, by).await {
                Ok(pages) => (pages, VectorsUsed::On),
                Err(why) => (Vec::new(), why),
            }
        };
        let (words, (near, used)) = tokio::join!(self.papers_in_turn(asked.clone(), by), near);
        let words = words?;
        self.metrics().search_vectors(used.as_str());
        let mut hits = fuse(
            vec![words.hits, near],
            |page| {
                let paper = (page.dav_node_id.clone(), page.library_id.clone());
                (paper, page.item_key.clone(), page.page_number)
            },
            RRF_K,
        );
        hits.truncate(limit);
        Ok(PaperSearchResponse {
            hits,
            query_cut: words.query_cut,
            vectors: Some(used),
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
    /// hits are, the nearest first; or why there are none ([`Search::vector_in_turn`]).
    ///
    /// [`Search::vector_in_turn`]: super::Search::vector_in_turn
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
        let store = self.store().clone();
        let workspace_id = near.workspace_id.to_owned();
        let (kind, own) = (
            asked.sources.kind,
            asked.sources.blocks == Some(Blocks::OwnAndFiles),
        );
        let limit = i64::try_from(asked.limit).unwrap_or(i64::MAX);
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
        let ids = self.search().vector_in_turn(by, ask).await?;
        let mut check = Check::new(near.user_id, near.workspace_id, kind, near.theirs);
        let words = words(&asked.text);
        let kept = self
            .check_hits(&mut check, ids, |id| id)
            .await
            .map_err(|error| {
                tracing::warn!(%error, "the blocks nearest a search were not checked");
                VectorsUsed::Timeout
            })?;
        Ok(kept
            .into_iter()
            .map(|(_, document)| {
                let snippet = snippet_for_document(&document, &words);
                found_hit(document, snippet, None)
            })
            .collect())
    }

    /// The pages of the library nearest `vector` that the workspace's search of `asked`
    /// would search, as many as its words ask for ([`super::papers::PAGES_A_HIT`]).
    async fn nearest_pages(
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
        self.nearest_pages_of(&asked, vector, by).await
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
