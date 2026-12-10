//! The metrics of the search of bodies: what became of the searches, how long they took
//! and how many found nothing. No label, and no value, is a word that was searched for.

use std::time::Duration;

use fvoci_model::search::embedding::VectorsUsed;
use prometheus::{HistogramOpts, HistogramVec, IntCounter, IntCounterVec, Opts, Registry};

use super::{Metrics, PREFIX};

/// What became of a search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SearchAsked {
    /// The database answered, and what it answered was checked.
    Answered,
    /// The database did not answer in time: the search was a 503.
    Unavailable,
    /// The user searched too often: the search was a 429.
    Limited,
}

impl SearchAsked {
    const ALL: [Self; 3] = [Self::Answered, Self::Unavailable, Self::Limited];

    /// The outcomes of a search that did work worth timing: one refused for the user's
    /// rate did none.
    const MEASURED: [Self; 2] = [Self::Answered, Self::Unavailable];

    /// The value of the `outcome` label.
    fn as_str(self) -> &'static str {
        match self {
            Self::Answered => "answered",
            Self::Unavailable => "unavailable",
            Self::Limited => "limited",
        }
    }
}

/// The upper bounds of the buckets of the durations of a search, in seconds: from a
/// search the database answers at once to one that ran out the three seconds a search
/// is given (`search.timeout`; the last bucket is for a longer one).
const DURATION_BUCKETS: [f64; 11] = [
    0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 3.0, 10.0,
];

/// The metrics of the search.
#[derive(Debug)]
pub(super) struct SearchMetrics {
    asked: IntCounterVec,
    /// How long the searches that were asked of the database took.
    duration: HistogramVec,
    /// The answered searches that found nothing.
    empty: IntCounter,
    /// What became of the vectors of the searches that asked for them.
    vectors: IntCounterVec,
}

/// Every word a search says of its vectors.
const VECTORS_USED: [VectorsUsed; 8] = [
    VectorsUsed::On,
    VectorsUsed::VectorsOff,
    VectorsUsed::Indexing,
    VectorsUsed::Busy,
    VectorsUsed::BreakerOpen,
    VectorsUsed::Timeout,
    VectorsUsed::RateLimited,
    VectorsUsed::ProviderFailed,
];

impl SearchMetrics {
    /// Makes the metrics and registers them in `registry`, every label value at zero.
    pub(super) fn register(registry: &Registry) -> prometheus::Result<Self> {
        let asked = IntCounterVec::new(
            Opts::new(
                "search_requests_total",
                "How many searches of bodies were asked of the database or refused for the \
                 user's rate, by outcome: answered, unavailable (no answer in three \
                 seconds: a 503), limited (a 429).",
            )
            .namespace(PREFIX),
            &["outcome"],
        )?;
        registry.register(Box::new(asked.clone()))?;
        let duration = HistogramVec::new(
            HistogramOpts::new(
                "search_request_duration_seconds",
                "How long the searches of bodies took from the moment they were asked of \
                 the database until they were answered or failed, by outcome: answered, \
                 unavailable (no answer in time). Searches that were refused for the \
                 user's rate, or that had no words or nothing to search, are not \
                 measured. Its count under answered is the answered searches that were \
                 asked.",
            )
            .namespace(PREFIX)
            .buckets(DURATION_BUCKETS.to_vec()),
            &["outcome"],
        )?;
        registry.register(Box::new(duration.clone()))?;
        let empty = IntCounter::with_opts(
            Opts::new(
                "search_empty_results_total",
                "How many answered searches of bodies found nothing: no card and no page \
                 the user reads matches their words. Part of those counted answered in \
                 search_requests_total, which it is not added to.",
            )
            .namespace(PREFIX),
        )?;
        registry.register(Box::new(empty.clone()))?;
        let vectors = IntCounterVec::new(
            Opts::new(
                "search_vectors_total",
                "How many searches asked for vectors beside their words, by what became of \
                 them: on (they ranked with the words), or why the search went on by its \
                 words alone: vectors_off, indexing, busy, breaker_open, timeout, \
                 rate_limited, provider_failed.",
            )
            .namespace(PREFIX),
            &["used"],
        )?;
        registry.register(Box::new(vectors.clone()))?;
        for used in VECTORS_USED {
            vectors.with_label_values(&[used.as_str()]).reset();
        }
        for outcome in SearchAsked::ALL {
            asked.with_label_values(&[outcome.as_str()]).reset();
        }
        for outcome in SearchAsked::MEASURED {
            // Made at zero: the histogram of an outcome exists before a search has it.
            duration.with_label_values(&[outcome.as_str()]);
        }
        Ok(Self {
            asked,
            duration,
            empty,
            vectors,
        })
    }
}

impl Metrics {
    /// Counts a search that ended so.
    pub(crate) fn search_asked(&self, outcome: SearchAsked) {
        if let Some(kept) = &self.kept {
            kept.search
                .asked
                .with_label_values(&[outcome.as_str()])
                .inc();
        }
    }

    /// Measures a search that ended `outcome`, one of those that did work
    /// ([`SearchAsked::Answered`] or [`SearchAsked::Unavailable`]), and took `took`.
    pub(crate) fn search_took(&self, outcome: SearchAsked, took: Duration) {
        debug_assert!(
            SearchAsked::MEASURED.contains(&outcome),
            "a search that did no work has no duration: {outcome:?}"
        );
        if let Some(kept) = &self.kept {
            kept.search
                .duration
                .with_label_values(&[outcome.as_str()])
                .observe(took.as_secs_f64());
        }
    }

    /// Counts an answered search that found nothing.
    pub(crate) fn search_found_nothing(&self) {
        if let Some(kept) = &self.kept {
            kept.search.empty.inc();
        }
    }

    /// Counts a search whose vectors were `used` so.
    pub(crate) fn search_vectors(&self, used: VectorsUsed) {
        if let Some(kept) = &self.kept {
            kept.search
                .vectors
                .with_label_values(&[used.as_str()])
                .inc();
        }
    }
}
