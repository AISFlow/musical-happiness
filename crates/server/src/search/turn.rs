//! The papers asked of the database as the bodies are: in one of the turns of the
//! searches of the database that run at once, by the search's time; and so the content
//! of the trips, and the cards asked for by their key (`LAB-42`).
//!
//! A search of the papers holds a connection of the pool while its statements run, as a
//! search of the bodies does, and the pool serves everything else too: it waits for one
//! of the same turns ([`DATABASE_SEARCHES_AT_ONCE`]), and is asked in a task of its own,
//! which runs to its end however soon the request is given up. Waiting for the turn,
//! for a connection and for the statements is all within the search's time, and a
//! search that is not answered by then is a 503 with the reason `search_unavailable`.
//!
//! [`DATABASE_SEARCHES_AT_ONCE`]: super::DATABASE_SEARCHES_AT_ONCE

use std::sync::Arc;
use std::time::Instant;

use fvoci_model::paper::PaperScope;
use fvoci_model::search::embedding::VectorsUsed;
use fvoci_model::{Block, SearchHit};
use fvoci_store::StoreError;
use fvoci_store::paper::{PaperSearchInput, PaperSearchResult};

use super::{Search, unavailable};
use crate::app::App;
use crate::error::AppError;

/// What a search of the papers asks: for whom, in which workspace, for what, where,
/// and at most how many.
#[derive(Debug, Clone)]
pub(crate) struct PapersAsked {
    pub(crate) caller_id: String,
    pub(crate) workspace_id: String,
    pub(crate) query: String,
    pub(crate) scope: PaperScope,
    pub(crate) limit: usize,
}

/// What a search of the papers was late for. The answer is a 503 all the same; the log
/// tells them apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Late {
    /// Every search of the database that may run at once ran until the time.
    Turn,
    /// The pool gave no connection in time, or the statements did not end in it.
    Answer,
}

impl Late {
    const fn said(self) -> &'static str {
        match self {
            Self::Turn => "a search of the papers got no turn among those at once in its time",
            Self::Answer => "a search of the papers was not answered in its time",
        }
    }
}

impl Search {
    /// What `ask` answers, asked once one of the turns of the searches of the database is
    /// free, in a task of its own that keeps the turn until it ends, by `by`: `None` from
    /// `ask` is a search the database stopped at `by`.
    ///
    /// # Errors
    ///
    /// A 503 with the reason `search_unavailable` where no turn is free by `by`, where
    /// the pool gives no connection by then, or where the database does not answer by
    /// then; the store's error otherwise.
    pub(super) async fn in_turn<T: Send + 'static>(
        &self,
        by: Instant,
        ask: impl Future<Output = Result<Option<T>, StoreError>> + Send + 'static,
    ) -> Result<T, AppError> {
        let late = |late: Late| {
            tracing::warn!("{}", late.said());
            unavailable()
        };
        let turn = Arc::clone(&self.database_searches);
        let Ok(Ok(turn)) = tokio::time::timeout_at(by.into(), turn.acquire_owned()).await else {
            return Err(late(Late::Turn));
        };
        let asked = crate::scheduler::spawn_inheriting_scope(async move {
            let _turn = turn;
            ask.await
        });
        // The connection is waited for within the time too: the task keeps its turn
        // until it has one, then asks for nothing but its statements, which `by` stops.
        let Ok(answered) = tokio::time::timeout_at(by.into(), asked).await else {
            return Err(late(Late::Answer));
        };
        match answered
            .map_err(|error| AppError::internal(format_args!("the search task failed: {error}")))?
        {
            Ok(Some(found)) => Ok(found),
            Ok(None) => Err(late(Late::Answer)),
            // A pool that gave no connection in its own time, shorter than the search's.
            Err(error) if error.is_pool_timeout() => Err(late(Late::Answer)),
            Err(error) => Err(AppError::from(error)),
        }
    }
}

impl Search {
    /// Tries to acquire one of [`super::VECTOR_SEARCHES_AT_ONCE`] permits without waiting.
    ///
    /// # Errors
    ///
    /// Returns [`VectorsUsed::Busy`] when every vector search slot is already held.
    pub(super) fn try_vector_slot(&self) -> Result<tokio::sync::OwnedSemaphorePermit, VectorsUsed> {
        Arc::clone(&self.vector_searches)
            .try_acquire_owned()
            .map_err(|_| VectorsUsed::Busy)
    }

    /// Runs `ask` under a database search turn by `by`, mapping timeout or store error to
    /// [`VectorsUsed::Timeout`]. Callers must hold a permit from [`Self::try_vector_slot`].
    pub(super) async fn in_vector_turn<T: Send + 'static>(
        &self,
        by: Instant,
        ask: impl Future<Output = Result<Option<T>, StoreError>> + Send + 'static,
    ) -> Result<T, VectorsUsed> {
        self.in_turn(by, ask).await.map_err(|error| {
            tracing::warn!(%error, "the vectors of a search were not answered");
            VectorsUsed::Timeout
        })
    }

    /// What `ask`, an ask of vectors, answers, asked as [`Search::in_turn`] asks: but
    /// only in one of the few turns the vectors may hold at once
    /// ([`super::VECTOR_SEARCHES_AT_ONCE`]), kept until its statement ends, so that a
    /// vector table held or slow never takes the turns of the words.
    ///
    /// # Errors
    ///
    /// `busy` where none of those turns is free; `timeout`, said in the log, where the
    /// database gives no turn or answer by `by`, or fails.
    pub(super) async fn vector_in_turn<T: Send + 'static>(
        &self,
        by: Instant,
        ask: impl Future<Output = Result<Option<T>, StoreError>> + Send + 'static,
    ) -> Result<T, VectorsUsed> {
        let slot = self.try_vector_slot()?;
        // Boxed: the ask is moved into its task, and would make every caller's future large.
        let ask = Box::pin(async move {
            let _slot = slot;
            ask.await
        });
        self.in_vector_turn(by, ask).await
    }
}

impl App {
    /// The papers `asked` finds, the database asked as a search of it by `by`
    /// ([`Search::in_turn`]): the one way the server asks the store for them.
    ///
    /// # Errors
    ///
    /// As [`Search::in_turn`].
    pub(crate) async fn papers_in_turn(
        &self,
        asked: PapersAsked,
        by: Instant,
    ) -> Result<PaperSearchResult, AppError> {
        let store = self.store().clone();
        self.search()
            .in_turn(by, async move {
                store
                    .search_papers(&PaperSearchInput {
                        caller_id: &asked.caller_id,
                        workspace_id: &asked.workspace_id,
                        query: &asked.query,
                        scope: asked.scope,
                        limit: asked.limit,
                        by,
                    })
                    .await
            })
            .await
    }
}

impl App {
    /// The content of `trips` of `workspace_id` that has every word of `words`, at most
    /// `limit`, asked as [`App::papers_in_turn`] asks the papers.
    ///
    /// # Errors
    ///
    /// As [`Search::in_turn`].
    pub(crate) async fn trips_in_turn(
        &self,
        workspace_id: &str,
        trips: &[String],
        words: &[String],
        limit: usize,
        by: Instant,
    ) -> Result<Vec<SearchHit>, AppError> {
        let store = self.store().clone();
        let (workspace_id, trips, words) =
            (workspace_id.to_owned(), trips.to_vec(), words.to_vec());
        self.search()
            .in_turn(by, async move {
                store
                    .search_trip_content(&workspace_id, &trips, &words, limit, by)
                    .await
            })
            .await
    }

    /// The cards of number `number` on `boards`, at most `limit`, asked as
    /// [`App::papers_in_turn`] asks the papers.
    ///
    /// # Errors
    ///
    /// As [`Search::in_turn`].
    pub(crate) async fn card_numbers_in_turn(
        &self,
        boards: &[&str],
        number: u32,
        limit: usize,
        by: Instant,
    ) -> Result<Vec<Block>, AppError> {
        let store = self.store().clone();
        let boards: Vec<String> = boards.iter().map(|&board| board.to_owned()).collect();
        self.search()
            .in_turn(by, async move {
                let boards: Vec<&str> = boards.iter().map(String::as_str).collect();
                store
                    .cards_by_number_by(&boards, Some(number), limit, by)
                    .await
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::super::DATABASE_SEARCHES_AT_ONCE;
    use super::*;
    use crate::config::search::SearchSettings;

    fn search() -> Search {
        Search::from_config(&SearchSettings::default()).expect("a search")
    }

    #[tokio::test]
    async fn a_wait_past_the_time_is_a_503_whatever_is_waited_for() {
        let search = search();
        let by = Instant::now() + Duration::from_millis(50);
        let never = std::future::pending::<Result<Option<()>, StoreError>>();
        let late = search.in_turn(by, never).await.expect_err("never answered");
        assert_eq!(
            late.reason(),
            Some(crate::error::Reason::SearchUnavailable),
            "{late:?}"
        );
        assert!(
            Instant::now() < by + Duration::from_secs(1),
            "answered at its time"
        );
    }

    #[tokio::test]
    async fn no_more_ask_at_once_than_there_are_turns_and_the_rest_are_late() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let search = Arc::new(search());
        let by = Instant::now() + Duration::from_millis(200);
        let started = Arc::new(AtomicUsize::new(0));
        let asks = (0..DATABASE_SEARCHES_AT_ONCE * 3).map(|_| {
            let (search, started) = (Arc::clone(&search), Arc::clone(&started));
            async move {
                let ask = async move {
                    started.fetch_add(1, Ordering::SeqCst);
                    std::future::pending::<Result<Option<()>, StoreError>>().await
                };
                search.in_turn(by, ask).await
            }
        });
        let answers = futures_util::future::join_all(asks).await;
        assert_eq!(
            started.load(Ordering::SeqCst),
            DATABASE_SEARCHES_AT_ONCE,
            "the asks that had a turn"
        );
        assert!(answers.iter().all(Result::is_err), "and none answered");
    }
}
