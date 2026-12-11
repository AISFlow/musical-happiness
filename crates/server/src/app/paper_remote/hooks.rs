//! Where the fetch of papers is pointed, and, for the tests (`test-util`), the endpoints
//! it is pointed at instead and a pause of an ingest between its first look for the
//! work's item and its write.

#[cfg(feature = "test-util")]
use std::sync::{Arc, Mutex};

#[cfg(feature = "test-util")]
use tokio::sync::Notify;

#[cfg(feature = "test-util")]
use super::PaperRemoteOverride;
use super::parse::PaperRemoteConfig;
use crate::app::App;

/// What the tests set of the fetch of papers.
#[cfg(feature = "test-util")]
#[derive(Debug, Default)]
pub(crate) struct RemoteTests {
    /// The endpoints the fetches go to ([`App::set_paper_remote_override`]).
    endpoints: Mutex<Option<PaperRemoteOverride>>,
    /// The next ingest to pause ([`App::pause_paper_ingest`]).
    pause: Mutex<Option<IngestPause>>,
}

/// An ingest into `workspace_id` paused once it has looked for the work's item: told
/// when it gets there, and waiting to go on.
#[cfg(feature = "test-util")]
#[derive(Debug)]
struct IngestPause {
    workspace_id: String,
    waiting: Arc<Notify>,
    go: Arc<Notify>,
}

impl App {
    pub(crate) fn paper_remote_config(&self) -> PaperRemoteConfig {
        #[cfg(feature = "test-util")]
        if let Some(ov) = self
            .inner
            .paper_remote_tests
            .endpoints
            .lock()
            .expect("paper remote override lock poisoned")
            .clone()
        {
            return PaperRemoteConfig {
                crossref_base: ov.crossref_base,
                arxiv_api_base: ov.arxiv_api_base,
                arxiv_pdf_base: ov.arxiv_pdf_base,
                allowed_hosts: ov.allowed_hosts,
                addresses: ov.addresses,
            };
        }
        PaperRemoteConfig::default()
    }

    /// Overrides the remote DOI/arXiv endpoints in integration tests (`test-util` only).
    ///
    /// # Panics
    ///
    /// Panics if the override mutex is poisoned.
    #[cfg(feature = "test-util")]
    pub fn set_paper_remote_override(&self, ov: Option<PaperRemoteOverride>) {
        *self
            .inner
            .paper_remote_tests
            .endpoints
            .lock()
            .expect("paper remote override lock poisoned") = ov;
    }

    /// Pauses the next ingest of a paper into `workspace_id` once it has looked for the
    /// work's item, before it fetches the file and writes the item, until the second is
    /// notified; the first is notified when it gets there. For the tests of two ingests
    /// of one work at once.
    ///
    /// # Panics
    ///
    /// Panics if the pause's mutex is poisoned.
    #[cfg(feature = "test-util")]
    #[doc(hidden)]
    #[must_use]
    pub fn pause_paper_ingest(&self, workspace_id: &str) -> (Arc<Notify>, Arc<Notify>) {
        let (waiting, go) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        *self
            .inner
            .paper_remote_tests
            .pause
            .lock()
            .expect("the ingest pause is not poisoned") = Some(IngestPause {
            workspace_id: workspace_id.to_owned(),
            waiting: Arc::clone(&waiting),
            go: Arc::clone(&go),
        });
        (waiting, go)
    }

    /// Waits here if a test paused the next ingest into `workspace_id`.
    #[cfg(feature = "test-util")]
    pub(super) async fn paper_ingest_paused(&self, workspace_id: &str) {
        let paused = {
            let mut pause = self
                .inner
                .paper_remote_tests
                .pause
                .lock()
                .expect("the ingest pause is not poisoned");
            pause
                .as_ref()
                .is_some_and(|p| p.workspace_id == workspace_id)
                .then(|| pause.take())
                .flatten()
        };
        if let Some(pause) = paused {
            pause.waiting.notify_one();
            pause.go.notified().await;
        }
    }
}
