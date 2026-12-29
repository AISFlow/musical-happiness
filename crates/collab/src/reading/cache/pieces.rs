//! The pieces a cached document is kept as: the store of them, the compact piece and what
//! it has beside, and the run of pieces of one client.

use super::super::{Holds, index, small};
use super::{MAX_RUN_SEGMENTS, SUB_NONE};

/// Two-tier storage for [`CompactPiece`]: an exact-sized immutable-length `base` slice
/// built at open/settle (zero slack, never reallocates) plus a small `extra` vector for
/// pieces appended or split during live updates.
#[derive(Debug)]
pub(super) struct PieceStore {
    base: Box<[CompactPiece]>,
    extra: Vec<CompactPiece>,
}

impl PieceStore {
    pub(super) fn empty() -> Self {
        Self {
            base: Box::new([]),
            extra: Vec::new(),
        }
    }

    pub(super) fn from_base(base: Vec<CompactPiece>) -> Self {
        Self {
            base: base.into_boxed_slice(),
            extra: Vec::new(),
        }
    }

    pub(super) fn len(&self) -> usize {
        self.base.len() + self.extra.len()
    }

    #[inline]
    pub(super) fn get(&self, idx: usize) -> CompactPiece {
        if idx < self.base.len() {
            self.base[idx]
        } else {
            self.extra[idx - self.base.len()]
        }
    }

    #[inline]
    pub(super) fn get_mut(&mut self, idx: usize) -> &mut CompactPiece {
        if idx < self.base.len() {
            &mut self.base[idx]
        } else {
            &mut self.extra[idx - self.base.len()]
        }
    }

    pub(super) fn push(&mut self, piece: CompactPiece) {
        self.extra.push(piece);
    }

    /// Binary-searches the contiguous piece range `[first .. first + len)` for the first
    /// piece whose `begin > at`.
    fn partition_point_begin(&self, first: usize, len: usize, at: u32) -> usize {
        let base_len = self.base.len();
        if first + len <= base_len {
            self.base[first..first + len].partition_point(|piece| piece.begin <= at)
        } else if first >= base_len {
            let lo = first - base_len;
            self.extra[lo..lo + len].partition_point(|piece| piece.begin <= at)
        } else {
            // Segment spans the boundary between `base` and `extra`.
            let mut lo = 0_usize;
            let mut hi = len;
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                if self.get(first + mid).begin <= at {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            lo
        }
    }
}

/// Packed boolean flag bits stored in the top 6 bits of [`CompactPiece::meta`].
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct PieceFlags(u32);

impl PieceFlags {
    pub(super) const TAKEN_ITEM: u32 = 1 << 26;
    pub(super) const ORIGIN_NONE: u32 = 1 << 27;
    pub(super) const LEFT_NONE: u32 = 1 << 28;
    pub(super) const DELETED: u32 = 1 << 29;
    pub(super) const HAS_EXTRA: u32 = 1 << 30;
    pub(super) const HAS_CHILD: u32 = 1 << 31;
    const ALL_MASK: u32 = Self::TAKEN_ITEM
        | Self::ORIGIN_NONE
        | Self::LEFT_NONE
        | Self::DELETED
        | Self::HAS_EXTRA
        | Self::HAS_CHILD;

    pub(super) const fn from_bits(bits: u32) -> Self {
        Self(bits & Self::ALL_MASK)
    }
}

/// 16-byte compact piece stored in [`ReadingCache::pieces`](super::ReadingCache::pieces).
#[derive(Debug, Clone, Copy)]
pub(super) struct CompactPiece {
    pub(super) begin: u32,
    pub(super) parent: u32,
    pub(super) right: u32,
    meta: u32,
}

impl CompactPiece {
    const CLIENT_MASK: u32 = 0x7fff;
    const SUB_SHIFT: u32 = 15;
    const SUB_MASK: u32 = 0xff;
    const HOLDS_SHIFT: u32 = 23;
    const HOLDS_MASK: u32 = 0x7;

    pub(super) fn new(
        begin: u32,
        parent: u32,
        right: u32,
        client_idx: u16,
        sub: u8,
        holds: Holds,
        flags: PieceFlags,
    ) -> Self {
        let mut meta = u32::from(client_idx) & Self::CLIENT_MASK;
        meta |= u32::from(sub) << Self::SUB_SHIFT;
        meta |= u32::from(holds_to_u8(holds)) << Self::HOLDS_SHIFT;
        meta |= flags.0;
        Self {
            begin,
            parent,
            right,
            meta,
        }
    }

    pub(super) fn client_idx(self) -> usize {
        usize::try_from(self.meta & Self::CLIENT_MASK).unwrap_or(usize::MAX)
    }

    pub(super) fn sub(self) -> u8 {
        u8::try_from((self.meta >> Self::SUB_SHIFT) & Self::SUB_MASK).unwrap_or(SUB_NONE)
    }

    pub(super) fn holds(self) -> Holds {
        u8_to_holds(u8::try_from((self.meta >> Self::HOLDS_SHIFT) & Self::HOLDS_MASK).unwrap_or(5))
    }

    pub(super) fn taken_item(self) -> bool {
        self.meta & PieceFlags::TAKEN_ITEM != 0
    }

    pub(super) fn origin_is_none(self) -> bool {
        self.meta & PieceFlags::ORIGIN_NONE != 0
    }

    pub(super) fn left_is_none(self) -> bool {
        self.meta & PieceFlags::LEFT_NONE != 0
    }

    pub(super) fn clear_left_is_none(&mut self) {
        self.meta &= !PieceFlags::LEFT_NONE;
    }

    pub(super) fn deleted(self) -> bool {
        self.meta & PieceFlags::DELETED != 0
    }

    pub(super) fn set_deleted(&mut self) {
        self.meta |= PieceFlags::DELETED;
    }

    pub(super) fn has_extra(self) -> bool {
        self.meta & PieceFlags::HAS_EXTRA != 0
    }

    pub(super) fn has_child(self) -> bool {
        self.meta & PieceFlags::HAS_CHILD != 0
    }

    pub(super) fn set_has_child(&mut self) {
        self.meta |= PieceFlags::HAS_CHILD;
    }
}

fn holds_to_u8(holds: Holds) -> u8 {
    match holds {
        Holds::Collected => 0,
        Holds::Deleted => 1,
        Holds::Letters => 2,
        Holds::Values => 3,
        Holds::Type => 4,
        Holds::One => 5,
    }
}

fn u8_to_holds(code: u8) -> Holds {
    match code {
        0 => Holds::Collected,
        1 => Holds::Deleted,
        2 => Holds::Letters,
        3 => Holds::Values,
        4 => Holds::Type,
        _ => Holds::One,
    }
}

/// Sparse metadata stored only for `Holds::Letters` pieces or pieces with `len > 1`.
#[derive(Debug, Clone, Copy)]
pub(super) struct PieceExtra {
    pub(super) len: u32,
    pub(super) utf8_len: u32,
    /// True if a `Holds::Letters` piece contains any 4-byte UTF-8 (surrogate pair) scalar;
    /// splitting it at an arbitrary UTF-16 offset may trigger `yrs::split_surrogate`
    /// (`U+FFFD` replacement, +2 UTF-8 bytes), so splits on such pieces fall back.
    pub(super) has_non_bmp: bool,
    pub(super) right_origin: Option<(u64, u32)>,
}

/// Contiguous slice of piece indices in [`ReadingCache::pieces`](super::ReadingCache::pieces)
/// belonging to one client.
#[derive(Debug, Clone, Copy)]
struct RunSegment {
    start_idx: u32,
    first_clock: u32,
    first_piece: u32,
    len: u32,
}

/// One cross-client dependency point of a block of a client, for compressed `BlockPicker`.
#[derive(Debug, Clone, Copy)]
pub(in crate::reading) struct DepPoint {
    pub(in crate::reading) begin: u32,
    pub(in crate::reading) end: u32,
    pub(in crate::reading) deps: [(u32, u32); 3],
}

/// Per-client block run tracked by [`ReadingCache`](super::ReadingCache).
#[derive(Debug)]
pub(super) struct ClientRun {
    pub(super) client_id: u64,
    segments: Vec<RunSegment>,
    pub(super) block_count: u32,
    pub(super) payload_bytes: usize,
    pub(super) end_clock: u32,
    pub(super) dep_points: Vec<DepPoint>,
    pub(super) squash_groups: Vec<(u32, u32)>,
}

impl ClientRun {
    pub(super) fn new(client_id: u64) -> Self {
        Self {
            client_id,
            segments: Vec::new(),
            block_count: 0,
            payload_bytes: 0,
            end_clock: 0,
            dep_points: Vec::new(),
            squash_groups: Vec::new(),
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.block_count == 0
    }

    pub(super) fn push_piece(&mut self, piece_idx: u32, begin: u32, end: u32) {
        if let Some(last) = self.segments.last_mut()
            && last.first_piece + last.len == piece_idx
        {
            last.len += 1;
        } else {
            self.segments.push(RunSegment {
                start_idx: self.block_count,
                first_clock: begin,
                first_piece: piece_idx,
                len: 1,
            });
        }
        self.block_count += 1;
        self.end_clock = end;
    }

    pub(super) fn locate_clock(&self, pieces: &PieceStore, at: u32) -> Option<(u32, u32)> {
        if self.is_empty() || at >= self.end_clock {
            return None;
        }
        let seg_idx = self
            .segments
            .partition_point(|seg| seg.first_clock <= at)
            .checked_sub(1)?;
        let seg = self.segments[seg_idx];
        let within = pieces
            .partition_point_begin(index(seg.first_piece), index(seg.len), at)
            .checked_sub(1)?;
        let offset = small(within);
        Some((seg.start_idx + offset, seg.first_piece + offset))
    }

    pub(super) fn piece_at_block_index(&self, block_idx: u32) -> Option<u32> {
        if block_idx >= self.block_count {
            return None;
        }
        let seg_idx = self
            .segments
            .partition_point(|seg| seg.start_idx <= block_idx)
            .checked_sub(1)?;
        let seg = self.segments[seg_idx];
        Some(seg.first_piece + (block_idx - seg.start_idx))
    }

    pub(super) fn insert_after_with_pieces(
        &mut self,
        pieces: &PieceStore,
        block_idx: u32,
        new_piece: u32,
        new_clock: u32,
    ) -> bool {
        if self.segments.len() + 2 > MAX_RUN_SEGMENTS {
            return false;
        }
        let seg_idx = self
            .segments
            .partition_point(|seg| seg.start_idx <= block_idx)
            .saturating_sub(1);
        let seg = self.segments[seg_idx];
        let offset = block_idx - seg.start_idx;
        let left_len = offset + 1;
        let right_len = seg.len - left_len;
        let inserted = RunSegment {
            start_idx: block_idx + 1,
            first_clock: new_clock,
            first_piece: new_piece,
            len: 1,
        };
        if right_len == 0 {
            self.segments.insert(seg_idx + 1, inserted);
            for tail in &mut self.segments[seg_idx + 2..] {
                tail.start_idx += 1;
            }
        } else {
            let right_first = seg.first_piece + left_len;
            let right = RunSegment {
                start_idx: block_idx + 2,
                first_clock: pieces.get(index(right_first)).begin,
                first_piece: right_first,
                len: right_len,
            };
            self.segments[seg_idx].len = left_len;
            let insert_at = seg_idx + 1;
            self.segments
                .splice(insert_at..insert_at, [inserted, right]);
            for tail in &mut self.segments[seg_idx + 3..] {
                tail.start_idx += 1;
            }
        }
        self.block_count += 1;
        true
    }

    pub(super) fn note_squash_group(&mut self, start: u32, end: u32) {
        let pos = self.squash_groups.partition_point(|&(s, _)| s < start);
        let idx = if pos > 0 && self.squash_groups[pos - 1].1 > start {
            self.squash_groups[pos - 1].1 = self.squash_groups[pos - 1].1.max(end);
            pos - 1
        } else if pos < self.squash_groups.len() && end > self.squash_groups[pos].0 {
            self.squash_groups[pos].0 = self.squash_groups[pos].0.min(start);
            self.squash_groups[pos].1 = self.squash_groups[pos].1.max(end);
            pos
        } else {
            self.squash_groups.insert(pos, (start, end));
            return;
        };
        while idx + 1 < self.squash_groups.len()
            && self.squash_groups[idx].1 > self.squash_groups[idx + 1].0
        {
            let next_end = self.squash_groups.remove(idx + 1).1;
            self.squash_groups[idx].1 = self.squash_groups[idx].1.max(next_end);
        }
    }

    pub(super) fn insert_dep_point(&mut self, point: DepPoint) {
        let pos = self.dep_points.partition_point(|dp| dp.begin < point.begin);
        if pos < self.dep_points.len() && self.dep_points[pos].begin == point.begin {
            self.dep_points[pos] = point;
        } else {
            self.dep_points.insert(pos, point);
        }
    }
}
