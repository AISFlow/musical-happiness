//! The embeddings of the search: what makes the vectors of an organization's text and
//! of what is typed, and on whose lane.
//!
//! An organization's text goes to one of two places, as its plan, its kind and its
//! administrators' choice resolve ([`route`]): the platform's own service, an operator's
//! upstream the server trusts as its configuration (`embed_*`, two lanes: the query
//! lane while a search waits, the index lane for the job), or a provider the
//! organization chose with its own key (BYOK), which is no address of the operator's
//! and goes through the egress guard ([`crate::egress`]) every time: a public address
//! the resolver checked and the client connects to, no redirect, no proxy, short
//! timeouts. A space of a person goes nowhere: its search is by its words alone.
//!
//! Every answer is read under a bound of its size and by its deadline, decoded as the
//! provider's own shape, and refused whole unless it holds one vector of 1,024 finite
//! components for each chunk sent ([`call`]). The query lane waits for nothing: past its
//! cap of calls at once ([`QUERIES_AT_ONCE`]), past its second, with its provider
//! failing ([`breaker`]) or with no lane at all, the search goes on by its words and says
//! why ([`Fallback`]). The job ([`job`]) is the index lane's one caller.

mod batch;
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the searches ask the query lane from the next layer of the stack, hybrid-search-t2"
    )
)]
mod breaker;
mod call;
mod codec;
mod job;
mod route;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fvoci_model::search::embedding::Embedding;

use crate::config::search::EmbedService;
use crate::egress::{Addresses, CheckedResolver};

pub(crate) use call::Failure;
pub(crate) use job::start_run;
pub use job::{EmbedRun, tend_embeddings};
pub(crate) use route::Route;

/// How many queries the query lane embeds at once, of all users: past it, a search goes
/// on by its words alone rather than wait.
pub(crate) const QUERIES_AT_ONCE: usize = 8;

/// How long making a connection to a provider of an organization's own may take.
const TENANT_CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

/// Why a search went on by its words alone, as its answer says it.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the searches ask the query lane from the next layer of the stack, hybrid-search-t2"
    )
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fallback {
    /// The organization embeds nothing: a space of a person, no plan for it, no lane.
    Off,
    /// Its text is still being embedded after a change of model.
    Indexing,
    /// Every call the query lane may make at once was being made.
    Busy,
    /// The provider was failing, and is left alone for a while.
    BreakerOpen,
    /// The provider did not answer in time.
    Timeout,
    /// The provider said to come back later (429).
    RateLimited,
    /// The provider failed otherwise: a status, an answer that was no vector, an address
    /// the guard refused.
    Failed,
}

#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the searches ask the query lane from the next layer of the stack, hybrid-search-t2"
    )
)]
impl Fallback {
    /// The word the answer and the metric say it by.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "vectors_off",
            Self::Indexing => "indexing",
            Self::Busy => "busy",
            Self::BreakerOpen => "breaker_open",
            Self::Timeout => "timeout",
            Self::RateLimited => "rate_limited",
            Self::Failed => "provider_failed",
        }
    }

    /// The fallback of a call that failed for `failure`.
    pub(crate) const fn of(failure: &Failure) -> Self {
        match failure {
            Failure::Timeout => Self::Timeout,
            Failure::Status(429) => Self::RateLimited,
            _ => Self::Failed,
        }
    }
}

/// The embeddings of the search: the platform's service, the client of the providers
/// of the organizations' own, and the bounds of both lanes.
#[derive(Debug)]
pub(crate) struct Embedder {
    service: EmbedService,
    /// The client of the platform's lanes: no redirect, no proxy.
    platform: reqwest::Client,
    /// The client of the organizations' providers: the egress guard's, https alone.
    tenant: reqwest::Client,
    /// The query lane's calls at once ([`QUERIES_AT_ONCE`]).
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the searches ask the query lane from the next layer of the stack, hybrid-search-t2"
        )
    )]
    queries: Arc<tokio::sync::Semaphore>,
    /// Whose query lane is failing.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the searches ask the query lane from the next layer of the stack, hybrid-search-t2"
        )
    )]
    breakers: breaker::Breakers,
    /// Whether a run of the job is under way: one at a time.
    running: AtomicBool,
    /// How many times in a row each organization's provider failed the job.
    pauses: Mutex<HashMap<String, u32>>,
    /// When this server's first run of the job began, by the store's clock.
    first_run: std::sync::OnceLock<i64>,
}

impl Embedder {
    /// The embedder of `service`.
    ///
    /// # Errors
    ///
    /// Returns an error if an HTTP client cannot be built.
    pub(crate) fn new(service: EmbedService) -> anyhow::Result<Self> {
        let tenant = tenant_client(CheckedResolver::new(Addresses::PublicOnly))
            .https_only(true)
            .build()?;
        Self::with_tenant_client(service, tenant)
    }

    /// The embedder of `service`, whose providers of the organizations' own are reached
    /// by `tenant`: the tests give theirs, of a resolver of their own.
    fn with_tenant_client(service: EmbedService, tenant: reqwest::Client) -> anyhow::Result<Self> {
        let platform = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .build()?;
        Ok(Self {
            service,
            platform,
            tenant,
            queries: Arc::new(tokio::sync::Semaphore::new(QUERIES_AT_ONCE)),
            breakers: breaker::Breakers::default(),
            running: AtomicBool::new(false),
            pauses: Mutex::default(),
            first_run: std::sync::OnceLock::new(),
        })
    }

    /// The platform's service.
    pub(crate) const fn service(&self) -> &EmbedService {
        &self.service
    }

    /// The vector of what was typed, `text`, by `route`'s query lane, by `by` and within
    /// the lane's own second; why not, where it is not: the caller goes on by the words.
    /// Holds one of the lane's calls at once while it waits for the answer, and gives it
    /// back however the wait ends (a dropped request too).
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the searches ask the query lane from the next layer of the stack, hybrid-search-t2"
        )
    )]
    pub(crate) async fn embed_query(
        &self,
        org_id: &str,
        route: &Route,
        text: &str,
        by: Instant,
    ) -> Result<Embedding, Fallback> {
        let target = call::Target::query(route, &self.service, org_id).ok_or(Fallback::Off)?;
        let Ok(_call) = Arc::clone(&self.queries).try_acquire_owned() else {
            return Err(Fallback::Busy);
        };
        let whose = target.whose();
        if !self.breakers.admits(&whose, Instant::now()) {
            return Err(Fallback::BreakerOpen);
        }
        let by = by.min(Instant::now() + target.timeout());
        let client = self.client_of(&target);
        match call::embed(client, &target, &[text], call::Purpose::Query, by).await {
            Ok(mut vectors) => {
                self.breakers.succeeded(&whose);
                vectors.pop().ok_or(Fallback::Failed)
            }
            Err(failure) => {
                tracing::warn!(lane = "query", %failure, "a query was not embedded");
                self.breakers.failed(&whose, Instant::now());
                Err(Fallback::of(&failure))
            }
        }
    }

    /// The vectors of `chunks`, in order, by `target`'s index lane, by `by`.
    pub(crate) async fn embed_index(
        &self,
        target: &call::Target<'_>,
        chunks: &[&str],
        by: Instant,
    ) -> Result<Vec<Embedding>, Failure> {
        call::embed(
            self.client_of(target),
            target,
            chunks,
            call::Purpose::Document,
            by,
        )
        .await
    }

    fn client_of(&self, target: &call::Target<'_>) -> &reqwest::Client {
        if target.is_platform() {
            &self.platform
        } else {
            &self.tenant
        }
    }

    /// Takes the job's one run, if no run is under way: the run holds it until it ends,
    /// however it ends.
    fn take_run(self: &Arc<Self>) -> Option<RunHeld> {
        self.running
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
            .then(|| RunHeld(Arc::clone(self)))
    }
}

/// The start of the client of the organizations' own providers: the egress guard's,
/// resolving by `resolver`, with a short time to connect.
fn tenant_client(resolver: CheckedResolver) -> reqwest::ClientBuilder {
    crate::egress::guarded_client_with(resolver).connect_timeout(TENANT_CONNECT_TIMEOUT)
}

/// The job's run, held: given back when dropped, after a panic too.
#[derive(Debug)]
pub(crate) struct RunHeld(Arc<Embedder>);

impl Drop for RunHeld {
    fn drop(&mut self) {
        self.0.running.store(false, Ordering::Release);
    }
}
