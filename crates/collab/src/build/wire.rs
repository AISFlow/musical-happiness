//! Linear `O(N)` multi-client V1 wire encoder for [`crate::from_body`].
//!
//! Writes every parent's children and every `XmlText`'s formatting/string items directly
//! into lib0 v1 chunks in `push_front` order (`left == None`, `right == prev_head`) across
//! strictly descending `ClientID`s (`C_0 > C_1 > ... > C_{K-1}`), guaranteeing:
//! - strictly linear `O(N)` encoding (no quadratic `split_block` or `Vec::insert`),
//! - per-client change counts bounded by [`CHANGES_PER_CLIENT`] (`MAX_CLIENT_CHANGES / 4`),
//! - zero conflicts, zero cuts, zero `BlockPicker` waits (`reading_steps == 0`), and
//! - canonical output identical byte-for-byte to `state_of(&doc)`.

mod builder;
mod item;

use fvoci_model::Body;
use serde_json::Value;
use yrs::encoding::write::Write as _;
use yrs::updates::encoder::Encoder;
use yrs::{ClientID, ID};

use self::item::{ChunkEncoder, EmittedRef, ItemSpec, ParentRef, write_wire_item};
use super::{content_of, is_text, letters_of};
use crate::FIELD;
use crate::doc::StateCounts;
use crate::reading::{DirectItem, LOOKED_PER_STEP, ReadingCache, ReadingCacheBuilder};
use crate::schema::{self};
use crate::update::MAX_CLIENT_CHANGES;
use builder::WireBuilder;

/// Largest client identifier accepted by JavaScript and [`crate::scan`] (53 bits).
pub(super) const MAX_WRITER: u64 = (1 << 53) - 1;

/// Lower bound for random 32-bit writers in [`crate::from_body`], leaving >1M descending
/// client IDs below the initial client while remaining within 32 bits (`<= u32::MAX`,
/// strictly below `repair::FIRST_WRITER`).
pub(super) const MIN_RANDOM_WRITER: u64 = 1 << 20;

/// Maximum clock accepted by [`crate::scan`] (31 bits).
const MAX_CLIENT_CLOCK: u32 = 0x7fff_ffff;

/// Maximum changes written under one client ID before rolling to the next descending ID.
/// Chosen as `MAX_CLIENT_CHANGES / 4` (131,072) so large bodies spread over a small
/// handful of clients (3 clients for 50k-node marked shapes) while staying far below both
/// `MAX_CLIENT_CHANGES` (512 Ki) and the `OpenDoc::worn` `steps_ahead` threshold.
pub(super) const CHANGES_PER_CLIENT: u32 = 128 * 1024;

const _: () = {
    assert!(
        MAX_CLIENT_CHANGES / 4 == 128 * 1024,
        "CHANGES_PER_CLIENT must equal MAX_CLIENT_CHANGES / 4"
    );
};

/// Whether [`encode_body_with_plan`] also captures [`ReadingCache`] and top-level block IDs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CacheMode {
    None,
    Full,
}

/// Output of [`encode_body_with_plan`]: canonical v1 state bytes, exact counts, and
/// optional caches.
pub(super) struct EncodedBody {
    pub(super) state: Vec<u8>,
    pub(super) last_client: u64,
    pub(super) counts: StateCounts,
    pub(super) reading_cache: Option<Box<ReadingCache>>,
    pub(super) top_level_ids: Vec<ID>,
    /// Set when unvalidated `Body::from_stored` values (nested/out-of-range attrs or
    /// non-canonical mark attrs) require `state_of(&doc)` + `scan` verification.
    pub(super) needs_verify: bool,
}

struct ClientChunk {
    client: u64,
    client_idx: u16,
    count: u32,
    clock: u32,
    enc: ChunkEncoder,
}

impl ClientChunk {
    fn new(client: u64, client_idx: u16, capacity: usize) -> Self {
        Self {
            client,
            client_idx,
            count: 0,
            clock: 0,
            enc: ChunkEncoder::with_capacity(capacity.max(4096)),
        }
    }
}

/// Summary of one pass over a stored [`Body`]'s JSON tree used to pick the encoding path,
/// starting client ID, and buffer capacities.
#[derive(Debug, Clone, Copy)]
pub(super) struct BodyPlan {
    pub(super) max_changes: u64,
    pub(super) utf8_bytes: u64,
    pub(super) max_chunks: u64,
    pub(super) has_marks: bool,
}

impl BodyPlan {
    /// Whether the body has no inline marks and fits inside a single client chunk, allowing
    /// direct single-transaction `Doc` construction with identical canonical bytes.
    #[must_use]
    pub(super) fn can_build_direct(self) -> bool {
        !self.has_marks && self.max_chunks == 1
    }

    fn initial_chunk_capacity(self) -> usize {
        let est = self
            .utf8_bytes
            .saturating_add(self.max_changes.saturating_mul(16));
        let per_chunk = est.div_ceil(self.max_chunks.max(1));
        usize::try_from(per_chunk.min(8 * 1024 * 1024)).unwrap_or(64 * 1024)
    }

    fn estimated_items(self) -> usize {
        usize::try_from(self.max_changes.min(1024 * 1024)).unwrap_or(1024 * 1024)
    }
}

/// Zero-allocation scan over `document` computing upper-bound changes, UTF-8 text bytes,
/// chunk count, and whether any text node carries marks.
pub(super) fn scan_body_plan(document: &Value) -> BodyPlan {
    fn walk(node: &Value, plan: &mut BodyPlan) {
        if is_text(node) {
            let text = letters_of(node);
            plan.utf8_bytes = plan
                .utf8_bytes
                .saturating_add(u64::try_from(text.len()).unwrap_or(u64::MAX));
            let marks = node
                .get("marks")
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            if marks > 0 {
                plan.has_marks = true;
            }
            // Worst case: own XmlText + String + open & close per mark.
            plan.max_changes = plan
                .max_changes
                .saturating_add(2 + u64::try_from(marks).unwrap_or(0) * 2);
            return;
        }
        let kind = node.get("type").and_then(Value::as_str).unwrap_or_default();
        let attrs = schema::node_attributes(kind).map_or(0, <[schema::Attribute]>::len);
        plan.max_changes = plan
            .max_changes
            .saturating_add(1 + u64::try_from(attrs).unwrap_or(0));
        for child in content_of(node) {
            walk(child, plan);
        }
    }
    let mut plan = BodyPlan {
        max_changes: 0,
        utf8_bytes: 0,
        max_chunks: 1,
        has_marks: false,
    };
    for child in content_of(document) {
        walk(child, &mut plan);
    }
    let by_changes = plan.max_changes.div_ceil(u64::from(CHANGES_PER_CLIENT));
    let by_clock = plan.utf8_bytes / u64::from(MAX_CLIENT_CLOCK / 2);
    plan.max_chunks = by_changes.saturating_add(by_clock).max(1);
    plan
}

/// Encodes `body` into canonical lib0 v1 bytes in linear `O(N)` time, splitting across
/// descending `ClientID`s whenever a chunk reaches [`CHANGES_PER_CLIENT`].
pub(super) fn encode_body_with_plan(
    body: &Body,
    writer: u64,
    plan: BodyPlan,
    mode: CacheMode,
) -> EncodedBody {
    let start_client = start_client_for(plan, writer);
    let mut builder = WireBuilder::new(start_client, plan, mode);
    let root_nodes = content_of(&body.document().0);
    builder.emit_children(ParentRef::Root, root_nodes);
    builder.finish()
}

/// Picks a deterministic starting `ClientID` (`C_0`) so `C_0 > C_1 > ... > C_{K-1} >= 0`
/// never underflows even when a caller passes a tiny `writer` (e.g. `0` or `1`) on a
/// large body. Small bodies (`max_chunks == 1`) and random writers (`>= 1 << 20`) keep
/// `writer & MAX_WRITER` unchanged without shifting.
fn start_client_for(plan: BodyPlan, writer: u64) -> u64 {
    let base = writer & MAX_WRITER;
    if plan.max_chunks > 1 && base < plan.max_chunks - 1 {
        base + (plan.max_chunks - 1)
    } else {
        base
    }
}

/// Owns client chunks and optional [`ReadingCacheBuilder`] independently of
/// [`WireBuilder`]'s scratch buffers so item emission never splits borrows.
struct ChunkWriter {
    start_client: u64,
    chunk_capacity: usize,
    chunks: Vec<ClientChunk>,
    reading: Option<ReadingCacheBuilder>,
    needs_verify: bool,
}

impl ChunkWriter {
    fn new(start_client: u64, plan: BodyPlan, mode: CacheMode) -> Self {
        let mut reading = (mode == CacheMode::Full)
            .then(|| ReadingCacheBuilder::with_capacity(FIELD.as_bytes(), plan.estimated_items()));
        let first_idx = reading
            .as_mut()
            .and_then(|rb| rb.start_client(start_client))
            .unwrap_or(0);
        let chunk_capacity = plan.initial_chunk_capacity();
        Self {
            start_client,
            chunk_capacity,
            chunks: vec![ClientChunk::new(start_client, first_idx, chunk_capacity)],
            reading,
            needs_verify: false,
        }
    }

    fn ensure_room(&mut self, clock_len: u32) {
        let chunk = self.chunks.last().expect("at least one chunk exists");
        let full = chunk.count >= CHANGES_PER_CLIENT
            || chunk.clock.saturating_add(clock_len) > MAX_CLIENT_CLOCK;
        if full && chunk.count > 0 && chunk.client > 0 {
            let next_client = chunk.client - 1;
            let next_idx = self
                .reading
                .as_mut()
                .and_then(|rb| rb.start_client(next_client))
                .unwrap_or_else(|| u16::try_from(self.chunks.len()).unwrap_or(u16::MAX));
            self.chunks
                .push(ClientChunk::new(next_client, next_idx, self.chunk_capacity));
        }
    }

    fn emit_item(
        &mut self,
        spec: ItemSpec<'_>,
        write_content: impl FnOnce(&mut ChunkEncoder),
    ) -> EmittedRef {
        self.ensure_room(spec.clock_len);
        let chunk = self.chunks.last_mut().expect("at least one chunk exists");
        let begin = chunk.clock;
        let client_idx = chunk.client_idx;
        let id = ID::new(ClientID::new(chunk.client), begin);
        let wire_bytes = write_wire_item(&mut chunk.enc, &spec, write_content);
        chunk.count += 1;
        chunk.clock = begin.saturating_add(spec.clock_len);
        let piece_idx = self.record_item_meta(&spec, client_idx, begin, wire_bytes);
        EmittedRef {
            id,
            client_idx,
            piece_idx,
        }
    }

    fn record_item_meta(
        &mut self,
        spec: &ItemSpec<'_>,
        client_idx: u16,
        begin: u32,
        wire_bytes: usize,
    ) -> u32 {
        let Some(rb) = self.reading.as_mut() else {
            return 0;
        };
        let (parent_piece, parent_dep) = match spec.parent {
            ParentRef::Root => (ReadingCacheBuilder::ROOT_DEFAULT, None),
            ParentRef::Item(p) => (
                p.piece_idx,
                spec.right.is_none().then_some((p.client_idx, p.id.clock)),
            ),
        };
        rb.record_item(DirectItem {
            client_idx,
            begin,
            len: spec.clock_len,
            parent: parent_piece,
            right: spec.right.map(|r| (r.client_idx, r.id.clock, r.piece_idx)),
            parent_dep,
            member: spec.member.map(str::as_bytes),
            holds: spec.holds,
            utf8_len: spec.utf8_len,
            has_non_bmp: spec.has_non_bmp,
            wire_bytes,
        })
        .unwrap_or(0)
    }

    fn finish(self, top_level_ids: Vec<ID>) -> EncodedBody {
        let non_empty: Vec<ClientChunk> = self
            .chunks
            .into_iter()
            .filter(|chunk| chunk.count > 0)
            .collect();
        let last_client = non_empty
            .last()
            .map_or(self.start_client, |chunk| chunk.client);
        let payload_sum: usize = non_empty.iter().map(|c| c.enc.len()).sum();
        let mut out = ChunkEncoder::with_capacity(payload_sum + non_empty.len() * 16 + 8);
        out.write_var(non_empty.len());
        let mut changes = 0_u64;
        let mut client_changes = 0_u64;
        for chunk in &non_empty {
            out.write_var(chunk.count);
            out.write_client(ClientID::new(chunk.client));
            out.write_var(0_u32);
            out.write_all(chunk.enc.as_slice());
            let count = u64::from(chunk.count);
            changes = changes.saturating_add(count);
            client_changes = client_changes.max(count);
        }
        // Empty delete set (0 clients).
        out.write_var(0_u32);
        let state = out.to_vec();
        let clients = u64::try_from(non_empty.len()).unwrap_or(u64::MAX);
        let steps_ahead = changes.saturating_mul(clients).div_ceil(LOOKED_PER_STEP);
        let had_reading = self.reading.is_some();
        let reading_cache = self.reading.and_then(|rb| rb.finish(state.len()));
        let needs_verify = self.needs_verify || (had_reading && reading_cache.is_none());
        EncodedBody {
            state,
            last_client,
            counts: StateCounts {
                changes,
                client_changes,
                steps_ahead,
            },
            reading_cache,
            top_level_ids,
            needs_verify,
        }
    }
}
