mod editor;

pub use editor::Editor;

use fvoci_model::{Body, BodyError};
use yrs::updates::decoder::Decode;
use yrs::{Doc, Transact, Update};

use crate::{Repair, UpdateError, UpdateLimits};

/// Projects a Y document to its body.
///
/// # Errors
///
/// Returns why the document is no body.
pub fn to_body(doc: &Doc) -> Result<Option<Body>, BodyError> {
    crate::project::to_body(doc)
}

/// Repairs a Y document in place: runs the in-place repair on a copy and applies its
/// update to `doc` only if the repair succeeds, so a repair that fails leaves `doc`
/// as it was.
///
/// # Errors
///
/// Returns why the document cannot be repaired.
///
/// # Panics
///
/// Panics if the changes of the repair do not apply to `doc`, which would be a
/// defect.
pub fn repair(doc: &Doc) -> Result<Repair, BodyError> {
    repair_isolated(doc, None)
}

/// [`repair`], with what the repair writes written as `writer`: the same changes from
/// any document, where a repair writes as a client the document names.
///
/// # Errors
///
/// As [`repair`].
///
/// # Panics
///
/// As [`repair`].
pub fn repair_by(doc: &Doc, writer: u64) -> Result<Repair, BodyError> {
    repair_isolated(doc, Some(writer))
}

/// Runs [`crate::repair::repaired_by`] on a copy of `doc` and applies the resulting
/// repair update back to `doc` on success.
fn repair_isolated(doc: &Doc, writer: Option<u64>) -> Result<Repair, BodyError> {
    let copy = crate::update::copy_of(doc, None).map_err(|_| BodyError::InvalidNode {
        path: String::new(),
        problem: "the document cannot be read again to be repaired",
    })?;
    let repair = crate::repair::repaired_by(&copy, writer)?;
    if let Some(changes) = &repair.update {
        let changes = Update::decode_v1(changes).expect("the changes are an update");
        doc.transact_mut()
            .apply_update(changes)
            .expect("the changes apply to the document they were made from");
    }
    Ok(repair)
}

/// The Y document with an update, not yet projected or repaired.
///
/// # Errors
///
/// Returns why the update cannot be taken at all.
pub fn with_update(doc: &Doc, update: &[u8], limits: &UpdateLimits) -> Result<Doc, UpdateError> {
    crate::update::with_update(doc, update, limits)
}

/// A copy of a Y document that shares nothing with it.
///
/// # Errors
///
/// Returns why the document cannot be read again from its state.
pub fn copy_of(doc: &Doc) -> Result<Doc, UpdateError> {
    crate::update::copy_of(doc, None)
}

/// How many steps the changes of an update may take to place in a document,
/// counted list by list and cut by cut whatever the update holds
/// ([`UpdateLimits::placing_steps`]).
///
/// # Errors
///
/// Returns why the update, or the document, cannot be read.
pub fn placing_steps(doc: &Doc, update: &[u8]) -> Result<u64, UpdateError> {
    crate::update::placing_steps(doc, update)
}

/// The JSON a Y document projects to, before it is checked as a body: the walk of
/// [`to_body`] alone, without `Body::parse`.
///
/// # Errors
///
/// Returns why the walk refuses the document.
pub fn projected(doc: &Doc) -> Result<Option<serde_json::Value>, BodyError> {
    use yrs::ReadTxn as _;
    let txn = doc.transact();
    txn.get_xml_fragment(crate::FIELD)
        .map_or(Ok(None), |root| crate::project::projected(&txn, &root))
}

/// What the changes of `update` are charged in `copy`, the document read from
/// `state` of `changes` changes, as [`crate::take_update`] charges them within
/// `limit`: the update read again, and its steps counted, reading the lists of the
/// state only where the cheap count is past `limit`.
///
/// # Errors
///
/// Returns why the update, or the state, cannot be read.
pub fn charged(
    copy: &Doc,
    state: &[u8],
    changes: u64,
    update: &[u8],
    limit: u64,
) -> Result<u64, UpdateError> {
    let (sent, _, _) = crate::update::read(copy, update)?;
    crate::update::charged(copy, (state, changes), (update, &sent), limit)
}

/// Whether two states are the same as [`crate::take_update`] tells it.
#[must_use]
pub fn same_state(one: &[u8], other: &[u8]) -> bool {
    crate::settle::same_state(one, other)
}

/// The size of a body as its limit is measured.
#[must_use]
pub fn size_of(body: &Body) -> usize {
    crate::take::size_of(body)
}

/// Handle to the incremental block + reading caches for pass-by-pass benchmarks (`tests/cost.rs`).
#[derive(Debug)]
pub struct CacheProbe {
    cache: crate::block_cache::BlockCache,
    reading: Option<Box<crate::reading::ReadingCache>>,
}

/// Pre-decoded update with its newly inserted shared-type IDs (output of `update::read`,
/// prepared outside pass `4b` so `cost.rs` does not double-count `update::read`).
#[derive(Debug)]
pub struct PreparedUpdate {
    sent: Update,
    new_types: Vec<yrs::ID>,
}

/// Captured delta and transaction update of one in-place update application for
/// [`CacheProbe::count_reading`] and [`CacheProbe::validate`].
#[derive(Debug)]
pub struct AppliedDelta {
    delta: crate::block_cache::ApplyDelta,
    txn_update: Vec<u8>,
    before_sv: yrs::StateVector,
    after_sv: yrs::StateVector,
}

/// Outcome of [`CacheProbe::validate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheValidation {
    /// Valid body with its compact JSON byte length (`None` for an empty body).
    Valid(Option<usize>),
    /// Validation failed; repair is needed.
    NeedsRepair,
}

impl CacheProbe {
    /// Builds the initial block + reading caches from `doc` and its encoded `state`.
    ///
    /// # Errors
    ///
    /// Returns why `doc` is not a valid body.
    pub fn build(doc: &Doc, state: &[u8]) -> Result<Self, BodyError> {
        let cache = crate::block_cache::BlockCache::build(doc)?;
        let reading = crate::reading::count_strict_with_cache(state, crate::READING_STEPS)
            .ok()
            .and_then(|(_, rc)| rc);
        Ok(Self { cache, reading })
    }

    /// Reads and decodes `update` against `doc` (the part already timed in pass `4a`).
    ///
    /// # Errors
    ///
    /// Returns why the update cannot be read.
    pub fn prepare_update(doc: &Doc, update: &[u8]) -> Result<PreparedUpdate, UpdateError> {
        let (sent, _, flags) = crate::update::read(doc, update)?;
        Ok(PreparedUpdate {
            sent,
            new_types: flags.new_types,
        })
    }

    /// Applies a pre-decoded `prepared` update to `doc` in place and captures the
    /// incremental delta + committed transaction update via `update::apply_and_capture`.
    ///
    /// # Errors
    ///
    /// Returns why the update cannot be applied.
    pub fn apply_prepared(
        doc: &Doc,
        prepared: PreparedUpdate,
    ) -> Result<AppliedDelta, UpdateError> {
        let applied = crate::update::apply_and_capture(
            doc,
            prepared.sent,
            prepared.new_types,
            crate::update::CaptureMode {
                delta: crate::update::DeltaMode::Capture,
                txn_update: crate::update::TxnUpdateMode::Capture,
            },
        )?;
        Ok(AppliedDelta {
            delta: applied.delta.expect("delta requested"),
            txn_update: applied.txn_update.expect("txn_update requested"),
            before_sv: applied.before_sv,
            after_sv: applied.after_sv,
        })
    }

    /// Runs the incremental Pass 5–6 reading cache update for `applied`, returning
    /// `(state_bytes, reading_steps)` or `None` if it fell back.
    #[must_use]
    pub fn count_reading(
        &mut self,
        applied: &AppliedDelta,
        limits: &UpdateLimits,
    ) -> Option<(usize, u64)> {
        let rc = self.reading.take()?;
        match rc.try_apply(
            &applied.txn_update,
            &applied.before_sv,
            &applied.after_sv,
            limits,
        ) {
            Ok(crate::reading::FastApply::Accepted { cache, summary }) => {
                self.reading = cache;
                Some((summary.state_bytes, summary.reading_steps))
            }
            _ => None,
        }
    }

    /// Updates the cache incrementally from `applied`.
    #[must_use]
    pub fn validate(&mut self, doc: &Doc, applied: &AppliedDelta) -> CacheValidation {
        match self.cache.apply_delta(doc, &applied.delta) {
            Ok(()) => CacheValidation::Valid(self.cache.body_bytes()),
            Err(_) => CacheValidation::NeedsRepair,
        }
    }

    /// Document-order deduplicated file IDs from the cache.
    #[must_use]
    pub fn file_ids(&self, doc: &Doc) -> Vec<String> {
        self.cache.file_ids_in_order(doc)
    }
}

/// What the block cache of a document counts, summed block by block as updates are
/// taken rather than read from the whole document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CachedTotals {
    /// The size of the body as its limit is measured, `None` for no body.
    pub body_bytes: Option<usize>,
    /// The nodes of the body, the document itself not counted.
    pub nodes: u64,
    /// The board views of the body.
    pub board_views: u64,
}

/// What the block cache `doc` carries counts, `None` where it carries none.
#[must_use]
pub fn cached_totals(doc: &crate::BodyDoc) -> Option<CachedTotals> {
    doc.blocks().map(|blocks| CachedTotals {
        body_bytes: blocks.body_bytes(),
        nodes: blocks.nodes(),
        board_views: blocks.board_views(),
    })
}

pub use crate::reading::List;

/// How many steps the library takes to read a state into an empty document
/// ([`UpdateLimits::reading_steps`]), counted to the end whatever it is, and the
/// lists the reading that counts them leaves.
///
/// # Errors
///
/// Returns why the bytes are no whole state.
pub fn reading(state: &[u8]) -> Result<(u64, Vec<List>), &'static str> {
    crate::reading::lists(state).map_err(crate::scan::Refusal::reason)
}

/// How many entries of the stack of waiting changes the reading of a state looks
/// through, and how many changes and clients the state has: what
/// [`crate::steps_ahead`] holds the first to by the others.
///
/// # Errors
///
/// Returns why the bytes are no whole state.
pub fn looked(state: &[u8]) -> Result<(u64, (u64, u64)), &'static str> {
    crate::reading::looked(state).map_err(crate::scan::Refusal::reason)
}

/// How many changes a state or an update holds.
///
/// # Panics
///
/// Panics if the bytes are none the walk takes.
#[must_use]
pub fn changes_of(update: &[u8]) -> u64 {
    crate::scan::check(update)
        .expect("an update the walk takes")
        .changes
}
