//! What applying a block does to the pieces: squashed onto the piece before it, appended as
//! a piece of its own, or a piece split in two where a block names a place inside it.

use yrs::{ClientID, ID};

use super::super::{
    CompactPiece, DepPoint, MAX_CACHED_IDS, PieceExtra, PieceFlags, ReadingCache, SUB_NONE,
    UNKNOWN_UTF8_UNDER_128, split_payload_delta, varint_len,
};
use super::parsed::{DeleteIndex, ParsedBlock};
use super::{ResolvedRef, SquashOutcome};
use crate::reading::{Holds, NONE, clock, index, small};
use crate::scan::{Id, Parent};

impl ReadingCache {
    /// Checks whether `block` squashes onto `prev` in `yrs::TransactionMut::commit`,
    /// updating `prev` in place when supported (`Holds::Letters`) or signaling fallback.
    pub(super) fn try_squash_onto_prev(
        &mut self,
        client_idx: u32,
        block: &ParsedBlock<'_>,
        origin_item: Option<u32>,
        right_item: Option<u32>,
        delete_index: &DeleteIndex,
    ) -> SquashOutcome {
        let run = &self.runs[index(client_idx)];
        if run.is_empty() {
            return SquashOutcome::NotSquashed;
        }
        let Some(prev_idx) = run.piece_at_block_index(run.block_count - 1) else {
            return SquashOutcome::Fallback;
        };
        let prev = self.pieces.get(index(prev_idx));
        let prev_end = self.piece_end(prev_idx);
        let Some(prev_last) = prev_end.checked_sub(1) else {
            return SquashOutcome::NotSquashed;
        };
        if origin_item != Some(prev_idx)
            || block.left != Some((block.client, u64::from(prev_last)))
            || prev.deleted()
            || delete_index.overlaps(block.client, prev_last, prev_end)
            || prev.holds() != block.holds
            || prev.right != right_item.unwrap_or(NONE)
            || !block.holds.is_squashable()
        {
            return SquashOutcome::NotSquashed;
        }
        if block.holds != Holds::Letters {
            return SquashOutcome::Fallback;
        }
        let Some(prev_extra) = self.extras.get(&prev_idx).copied() else {
            return SquashOutcome::Fallback;
        };
        let block_right_origin = block.right.map(|(rc, rk)| (rc, clock(rk)));
        if prev_extra.right_origin != block_right_origin {
            return SquashOutcome::NotSquashed;
        }
        if prev_extra.utf8_len == UNKNOWN_UTF8_UNDER_128 {
            return SquashOutcome::Fallback;
        }
        let Ok(added_utf8) = u32::try_from(block.utf8_len) else {
            return SquashOutcome::Fallback;
        };
        let Some(new_utf8) = prev_extra.utf8_len.checked_add(added_utf8) else {
            return SquashOutcome::Fallback;
        };
        let Some(new_len) = prev_extra.len.checked_add(block.end - block.begin) else {
            return SquashOutcome::Fallback;
        };
        let delta_payload = block
            .utf8_len
            .saturating_add(varint_len(u64::from(new_utf8)))
            .saturating_sub(varint_len(u64::from(prev_extra.utf8_len)));
        let Some(extra) = self.extras.get_mut(&prev_idx) else {
            return SquashOutcome::Fallback;
        };
        extra.len = new_len;
        extra.utf8_len = new_utf8;
        extra.has_non_bmp |= block.has_non_bmp;
        let run = &mut self.runs[index(client_idx)];
        run.payload_bytes = run.payload_bytes.saturating_add(delta_payload);
        run.end_clock = block.end;
        if let Some(dp) = run.dep_points.last_mut()
            && dp.begin == prev.begin
        {
            dp.end = block.end;
        }
        if let Some(sg) = run.squash_groups.last_mut()
            && sg.1 == prev_end
        {
            sg.1 = block.end;
        }
        SquashOutcome::Squashed
    }

    fn prev_group_start(&self, client_idx: u32, block: &ParsedBlock<'_>) -> Option<u32> {
        let run = &self.runs[index(client_idx)];
        if run.is_empty() || !block.holds.is_squashable() {
            return None;
        }
        let prev = run.piece_at_block_index(run.block_count - 1)?;
        let prev_p = self.pieces.get(index(prev));
        let prev_end = self.piece_end(prev);
        (prev_p.holds().is_squashable()
            && block.begin == prev_end
            && block.left == Some((block.client, u64::from(prev_end - 1))))
        .then_some(prev_p.begin)
    }

    pub(super) fn append_new_piece(
        &mut self,
        client_idx: u32,
        block: &ParsedBlock<'_>,
        origin_item: Option<u32>,
        right_item: Option<u32>,
        parent: u32,
        sub: u8,
    ) -> bool {
        if self.pieces.len() >= usize::try_from(MAX_CACHED_IDS).unwrap_or(usize::MAX) {
            return false;
        }
        let Ok(client_u16) = u16::try_from(client_idx) else {
            return false;
        };
        let p_idx = small(self.pieces.len());
        let len = block.end - block.begin;
        let needs_extra = block.holds == Holds::Letters || len > 1;
        if needs_extra {
            let Ok(utf8_len) = u32::try_from(block.utf8_len) else {
                return false;
            };
            self.extras.insert(
                p_idx,
                PieceExtra {
                    len,
                    utf8_len: if block.holds == Holds::Letters {
                        utf8_len
                    } else {
                        0
                    },
                    has_non_bmp: block.holds == Holds::Letters && block.has_non_bmp,
                    right_origin: block.right.map(|(rc, rk)| (rc, clock(rk))),
                },
            );
        }
        let is_deleted = block.holds == Holds::Deleted;
        let next = if let Some(l) = origin_item {
            std::mem::replace(&mut self.pieces.get_mut(index(l)).right, p_idx)
        } else {
            if sub == SUB_NONE {
                self.set_has_child(parent);
            }
            right_item.unwrap_or(NONE)
        };
        if next != NONE {
            self.pieces.get_mut(index(next)).clear_left_is_none();
        } else if sub != SUB_NONE {
            self.members.insert((parent, sub));
        }
        let mut flag_bits = PieceFlags::TAKEN_ITEM;
        if block.left.is_none() {
            flag_bits |= PieceFlags::ORIGIN_NONE;
        }
        if origin_item.is_none() {
            flag_bits |= PieceFlags::LEFT_NONE;
        }
        if is_deleted {
            flag_bits |= PieceFlags::DELETED;
        }
        if needs_extra {
            flag_bits |= PieceFlags::HAS_EXTRA;
        }
        self.pieces.push(CompactPiece::new(
            block.begin,
            parent,
            next,
            client_u16,
            sub,
            block.holds,
            PieceFlags::from_bits(flag_bits),
        ));
        if is_deleted {
            self.delete_set
                .insert(ID::new(ClientID::new(block.client), block.begin), len);
        }
        let dep_point = self.cross_client_dep_from_block(client_idx, block);
        let prev_for_group = self.prev_group_start(client_idx, block);
        let run = &mut self.runs[index(client_idx)];
        let was_empty = run.is_empty();
        run.push_piece(p_idx, block.begin, block.end);
        run.payload_bytes = run.payload_bytes.saturating_add(block.wire_bytes);
        if let Some(dp) = dep_point {
            run.insert_dep_point(dp);
        }
        if let Some(prev_begin) = prev_for_group {
            run.note_squash_group(prev_begin, block.end);
        }
        if was_empty {
            self.non_empty_clients += 1;
        }
        self.total_changes += 1;
        self.max_client_changes = self.max_client_changes.max(u64::from(run.block_count));
        true
    }

    fn cross_client_dep_from_block(
        &self,
        client_idx: u32,
        block: &ParsedBlock<'_>,
    ) -> Option<DepPoint> {
        let mut deps = [(NONE, 0_u32); 3];
        let mut any = false;
        let parent_id = match block.parent {
            Some(Parent::Change(id)) => Some(id),
            _ => None,
        };
        for (slot, maybe_id) in [block.left, block.right, parent_id].into_iter().enumerate() {
            if let Some((dep_client, dep_clock)) = maybe_id
                && let Some(&dep_idx) = self.client_map.get(&dep_client)
                && dep_idx != client_idx
            {
                deps[slot] = (dep_idx, clock(dep_clock));
                any = true;
            }
        }
        any.then_some(DepPoint {
            begin: block.begin,
            end: block.end,
            deps,
        })
    }

    pub(super) fn resolve_for_left(&mut self, (client, at): Id) -> ResolvedRef {
        let Some(&client_idx) = self.client_map.get(&client) else {
            return ResolvedRef::Gone;
        };
        let at_u32 = clock(at);
        let Some((block_idx, p_idx)) =
            self.runs[index(client_idx)].locate_clock(&self.pieces, at_u32)
        else {
            return ResolvedRef::Gone;
        };
        if !self.pieces.get(index(p_idx)).taken_item() {
            return ResolvedRef::Gone;
        }
        let p_end = self.piece_end(p_idx);
        if at_u32 + 1 < p_end && !self.split_piece_at(client_idx, block_idx, p_idx, at_u32 + 1) {
            return ResolvedRef::Fallback;
        }
        ResolvedRef::Item(p_idx)
    }

    pub(super) fn resolve_for_right(&mut self, (client, at): Id) -> ResolvedRef {
        let Some(&client_idx) = self.client_map.get(&client) else {
            return ResolvedRef::Gone;
        };
        let at_u32 = clock(at);
        let Some((block_idx, p_idx)) =
            self.runs[index(client_idx)].locate_clock(&self.pieces, at_u32)
        else {
            return ResolvedRef::Gone;
        };
        if !self.pieces.get(index(p_idx)).taken_item() {
            return ResolvedRef::Gone;
        }
        let p_begin = self.pieces.get(index(p_idx)).begin;
        if at_u32 > p_begin {
            if !self.split_piece_at(client_idx, block_idx, p_idx, at_u32) {
                return ResolvedRef::Fallback;
            }
            let Some((_, right_idx)) =
                self.runs[index(client_idx)].locate_clock(&self.pieces, at_u32)
            else {
                return ResolvedRef::Fallback;
            };
            return ResolvedRef::Item(right_idx);
        }
        ResolvedRef::Item(p_idx)
    }

    /// Splits a `Holds::Letters` piece `p_idx` at `split_clock`, updating `pieces`, `extras`,
    /// `segments`, `payload_bytes`, `dep_points`, `squash_groups`, and change counts with
    /// exact `yrs::ItemPtr::splice` wire-size math.
    pub(super) fn split_piece_at(
        &mut self,
        client_idx: u32,
        block_idx: u32,
        p_idx: u32,
        split_clock: u32,
    ) -> bool {
        if self.pieces.len() >= usize::try_from(MAX_CACHED_IDS).unwrap_or(usize::MAX) {
            return false;
        }
        let piece = self.pieces.get(index(p_idx));
        if piece.holds() != Holds::Letters || !piece.has_extra() {
            return false;
        }
        let extra = self.extras[&p_idx];
        if extra.has_non_bmp {
            return false;
        }
        let offset = split_clock.saturating_sub(piece.begin);
        if offset == 0 || offset >= extra.len {
            return false;
        }
        let right_len = extra.len - offset;
        let client_id = self.runs[index(client_idx)].client_id;
        let Some((b1, b2, delta_payload)) =
            split_payload_delta(client_id, split_clock, extra, offset)
        else {
            return false;
        };
        let Ok(client_u16) = u16::try_from(piece.client_idx()) else {
            return false;
        };
        let mut flag_bits = PieceFlags::HAS_EXTRA;
        if piece.taken_item() {
            flag_bits |= PieceFlags::TAKEN_ITEM;
        }
        if piece.deleted() {
            flag_bits |= PieceFlags::DELETED;
        }
        let new_idx = small(self.pieces.len());
        self.pieces.push(CompactPiece::new(
            split_clock,
            piece.parent,
            piece.right,
            client_u16,
            piece.sub(),
            Holds::Letters,
            PieceFlags::from_bits(flag_bits),
        ));
        self.pieces.get_mut(index(p_idx)).right = new_idx;
        self.extras.insert(
            p_idx,
            PieceExtra {
                len: offset,
                utf8_len: b1,
                has_non_bmp: false,
                right_origin: extra.right_origin,
            },
        );
        self.extras.insert(
            new_idx,
            PieceExtra {
                len: right_len,
                utf8_len: b2,
                has_non_bmp: false,
                right_origin: extra.right_origin,
            },
        );
        let right_dp = extra.right_origin.and_then(|(rc, rk)| {
            let &dep_idx = self.client_map.get(&rc)?;
            (dep_idx != client_idx).then_some(DepPoint {
                begin: split_clock,
                end: split_clock + right_len,
                deps: [(NONE, 0), (dep_idx, rk), (NONE, 0)],
            })
        });
        let run = &mut self.runs[index(client_idx)];
        if !run.insert_after_with_pieces(&self.pieces, block_idx, new_idx, split_clock) {
            return false;
        }
        run.payload_bytes = run.payload_bytes.saturating_add_signed(delta_payload);
        run.note_squash_group(piece.begin, piece.begin + extra.len);
        if let Ok(dp_pos) = run
            .dep_points
            .binary_search_by_key(&piece.begin, |dp| dp.begin)
        {
            run.dep_points[dp_pos].end = split_clock;
        }
        if let Some(dp) = right_dp {
            run.insert_dep_point(dp);
        }
        self.total_changes += 1;
        self.max_client_changes = self.max_client_changes.max(u64::from(run.block_count));
        true
    }
}
