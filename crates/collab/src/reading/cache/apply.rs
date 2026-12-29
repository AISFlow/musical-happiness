//! Incremental transaction apply and deletion-only repair updates for [`ReadingCache`].

mod parsed;
mod piece;

use yrs::{ClientID, ID, IdSet, StateVector};

use self::parsed::{DeleteIndex, ParsedBlock, order_new_blocks, parse_txn_update};
use super::{ApplySummary, FastApply, ReadingCache, SUB_NONE};
use crate::reading::{Holds, LOOKED_PER_STEP, NONE, index};
use crate::scan::{Parent, Refusal};
use crate::update::UpdateLimits;

enum ResolvedRef {
    Item(u32),
    Gone,
    Fallback,
}

enum SquashOutcome {
    NotSquashed,
    Squashed,
    Fallback,
}

impl ReadingCache {
    /// Incrementally updates `self` for a committed transaction (`txn_update` from
    /// `txn.encode_update_v1()` after `txn.commit()`), returning exact Pass 5 + Pass 6
    /// metrics or [`FastApply::Fallback`].
    pub(crate) fn try_apply(
        mut self: Box<Self>,
        txn_update: &[u8],
        before_sv: &StateVector,
        after_sv: &StateVector,
        limits: &UpdateLimits,
    ) -> Result<FastApply, Refusal> {
        let Some(step_limit) = limits.reading_steps else {
            return Ok(FastApply::Fallback);
        };
        let Some((new_blocks, txn_deletes)) = parse_txn_update(txn_update, before_sv)? else {
            return Ok(FastApply::Fallback);
        };
        if !self.integrate_new_blocks(new_blocks, &txn_deletes) {
            return Ok(FastApply::Fallback);
        }
        if !self.apply_delete_ranges(&txn_deletes) {
            return Ok(FastApply::Fallback);
        }
        if !self.matches_state_vector(after_sv) {
            return Ok(FastApply::Fallback);
        }
        self.finish_apply(limits, step_limit)
    }

    /// Incrementally updates `self` for a deletion-only in-place repair (`repair.mended == 0`),
    /// eliminating the second Pass 5 + Pass 6 scan after repair.
    pub(crate) fn try_apply_deletions(
        mut self: Box<Self>,
        repair_ds: &IdSet,
        limits: &UpdateLimits,
    ) -> Result<FastApply, Refusal> {
        let Some(step_limit) = limits.reading_steps else {
            return Ok(FastApply::Fallback);
        };
        let mut ranges = Vec::new();
        for (client, id_ranges) in repair_ds.iter() {
            for r in id_ranges.iter() {
                if r.end > r.start {
                    ranges.push((client.get(), r.start, r.end));
                }
            }
        }
        if !self.apply_delete_ranges(&ranges) {
            return Ok(FastApply::Fallback);
        }
        self.finish_apply(limits, step_limit)
    }

    fn finish_apply(
        self: Box<Self>,
        limits: &UpdateLimits,
        step_limit: u64,
    ) -> Result<FastApply, Refusal> {
        let state_bytes = self.state_bytes();
        if state_bytes > limits.state_bytes {
            return Ok(FastApply::TooLarge {
                size: state_bytes,
                limit: limits.state_bytes,
            });
        }
        let looked = self.compute_looked(step_limit)?;
        if let Some(limit) = limits.client_changes
            && self.max_client_changes > limit
        {
            return Ok(FastApply::TooManyChanges {
                changes: self.max_client_changes,
                limit,
            });
        }
        if let Some(limit) = limits.total_changes
            && self.total_changes > limit
        {
            return Ok(FastApply::TooManyTotalChanges {
                changes: self.total_changes,
                limit,
            });
        }
        let reading_steps = looked.div_ceil(LOOKED_PER_STEP);
        let steps_ahead = self
            .total_changes
            .saturating_mul(self.non_empty_clients)
            .div_ceil(LOOKED_PER_STEP);
        let remake = reading_steps > step_limit;
        let summary = ApplySummary {
            state_bytes,
            changes: self.total_changes,
            client_changes: self.max_client_changes,
            reading_steps,
            steps_ahead,
            remake,
        };
        Ok(FastApply::Accepted {
            cache: (!remake).then_some(self),
            summary,
        })
    }

    fn matches_state_vector(&self, sv: &StateVector) -> bool {
        let sv_len = u64::try_from(sv.len()).unwrap_or(u64::MAX);
        if self.non_empty_clients != sv_len {
            return false;
        }
        for run in &self.runs {
            if run.is_empty() {
                continue;
            }
            if sv.get(&ClientID::new(run.client_id)) != run.end_clock {
                return false;
            }
        }
        true
    }

    fn integrate_new_blocks(
        &mut self,
        new_blocks: Vec<ParsedBlock<'_>>,
        txn_deletes: &[(u64, u32, u32)],
    ) -> bool {
        if new_blocks.is_empty() {
            return true;
        }
        let delete_index = DeleteIndex::of(txn_deletes);
        for block in &new_blocks {
            if (block.holds.is_squashable() || block.holds == Holds::Collected)
                && delete_index.overlaps(block.client, block.begin, block.end)
            {
                return false;
            }
        }
        let Some(ordered) = order_new_blocks(self, new_blocks) else {
            return false;
        };
        for block in ordered {
            if !self.integrate_one_block(&block, &delete_index) {
                return false;
            }
        }
        true
    }

    fn integrate_one_block(&mut self, block: &ParsedBlock<'_>, delete_index: &DeleteIndex) -> bool {
        if block.holds == Holds::Collected {
            return false;
        }
        let Some(client_idx) = self.get_or_add_client(block.client) else {
            return false;
        };
        if block.begin != self.runs[index(client_idx)].end_clock {
            return false;
        }
        if block.left.is_some() && block.left == block.right {
            return false;
        }
        // Same-piece inverted origins (`Refusal::Origin`) would split `origin_item` during
        // `resolve_for_right`; fall back before splitting anything. Distinct pieces of the
        // same client with `right < left` (e.g. `push_front` order from `from_body`) are
        // completely valid and conflict-free.
        if let (Some((lc, lk)), Some((rc, rk))) = (block.left, block.right)
            && lc == rc
            && rk <= lk
            && self.locate_id((lc, lk)) == self.locate_id((rc, rk))
        {
            return false;
        }
        let origin_item = match block.left {
            None => None,
            Some(id) => match self.resolve_for_left(id) {
                ResolvedRef::Item(idx) => Some(idx),
                ResolvedRef::Gone => None,
                ResolvedRef::Fallback => return false,
            },
        };
        let right_item = match block.right {
            None => None,
            Some(id) => match self.resolve_for_right(id) {
                ResolvedRef::Item(idx) => Some(idx),
                ResolvedRef::Gone => None,
                ResolvedRef::Fallback => return false,
            },
        };
        if !self.check_origin_invariants(block, origin_item, right_item) {
            return false;
        }
        let Some((parent, sub)) = self.resolve_place(block, origin_item, right_item) else {
            return false;
        };
        if !self.is_conflict_free(parent, sub, origin_item, right_item) {
            return false;
        }
        match self.try_squash_onto_prev(client_idx, block, origin_item, right_item, delete_index) {
            SquashOutcome::Squashed => true,
            SquashOutcome::Fallback => false,
            SquashOutcome::NotSquashed => {
                self.append_new_piece(client_idx, block, origin_item, right_item, parent, sub)
            }
        }
    }

    fn is_conflict_free(
        &self,
        parent: u32,
        sub: u8,
        origin_item: Option<u32>,
        right_item: Option<u32>,
    ) -> bool {
        match (origin_item, right_item) {
            (None, None) => {
                if sub == SUB_NONE {
                    !self.has_child(parent)
                } else {
                    !self.members.contains(&(parent, sub))
                }
            }
            (None, Some(r)) => {
                !(sub != SUB_NONE && self.members.contains(&(parent, sub)))
                    && self.pieces.get(index(r)).left_is_none()
            }
            (Some(l), right) => self.pieces.get(index(l)).right == right.unwrap_or(NONE),
        }
    }

    fn check_origin_invariants(
        &self,
        block: &ParsedBlock<'_>,
        origin_item: Option<u32>,
        right_item: Option<u32>,
    ) -> bool {
        if block.left.is_none()
            && let Some(r_idx) = right_item
            && !self.pieces.get(index(r_idx)).origin_is_none()
        {
            return false;
        }
        if block.left.is_some() && block.right.is_some() {
            match (origin_item, right_item) {
                (Some(l), Some(r)) => {
                    let lp = self.pieces.get(index(l));
                    let rp = self.pieces.get(index(r));
                    if lp.parent != rp.parent || lp.sub() != rp.sub() {
                        return false;
                    }
                    if lp.client_idx() == rp.client_idx()
                        && block.right <= block.left
                        && self.same_group_pieces(lp.client_idx(), l, r)
                    {
                        return false;
                    }
                }
                (None, None) => {}
                (Some(_), None) | (None, Some(_)) => return false,
            }
        }
        if let Some(Parent::Change(parent_id)) = block.parent
            && let Some((_, p_idx)) = self.locate_id(parent_id)
            && self.pieces.get(index(p_idx)).taken_item()
            && !matches!(
                self.pieces.get(index(p_idx)).holds(),
                Holds::Type | Holds::Deleted
            )
        {
            return false;
        }
        true
    }

    fn resolve_place(
        &mut self,
        block: &ParsedBlock<'_>,
        origin_item: Option<u32>,
        right_item: Option<u32>,
    ) -> Option<(u32, u8)> {
        let member = match block.member {
            None => SUB_NONE,
            Some(name) => self.get_or_add_member(name)?,
        };
        match block.parent {
            Some(Parent::Root(name)) => Some((self.get_or_add_root(name)?, member)),
            Some(Parent::Change(id)) => {
                let (_, p_idx) = self.locate_id(id)?;
                let piece = self.pieces.get(index(p_idx));
                if !piece.taken_item() || piece.holds() != Holds::Type {
                    return None;
                }
                Some((p_idx, member))
            }
            None => match (origin_item, right_item) {
                (Some(l), _) => {
                    let lp = self.pieces.get(index(l));
                    let sub = match lp.sub() {
                        SUB_NONE => {
                            right_item.map_or(SUB_NONE, |r| self.pieces.get(index(r)).sub())
                        }
                        sub => sub,
                    };
                    Some((lp.parent, sub))
                }
                (None, Some(r)) => {
                    let rp = self.pieces.get(index(r));
                    Some((rp.parent, rp.sub()))
                }
                (None, None) => None,
            },
        }
    }

    fn apply_delete_ranges(&mut self, ranges: &[(u64, u32, u32)]) -> bool {
        for &(client_id, start, end) in ranges {
            if start >= end {
                continue;
            }
            let Some(&client_idx) = self.client_map.get(&client_id) else {
                return false;
            };
            if end > self.runs[index(client_idx)].end_clock {
                return false;
            }
            let mut at = start;
            while at < end {
                let Some((mut b_idx, mut p_idx)) =
                    self.runs[index(client_idx)].locate_clock(&self.pieces, at)
                else {
                    return false;
                };
                let piece = self.pieces.get(index(p_idx));
                let p_end = self.piece_end(p_idx);
                if piece.deleted() {
                    at = p_end;
                    continue;
                }
                if piece.begin < at {
                    if !self.split_piece_at(client_idx, b_idx, p_idx, at) {
                        return false;
                    }
                    let Some(next) = self.runs[index(client_idx)].locate_clock(&self.pieces, at)
                    else {
                        return false;
                    };
                    (b_idx, p_idx) = next;
                }
                let p_end = self.piece_end(p_idx);
                if p_end > end && !self.split_piece_at(client_idx, b_idx, p_idx, end) {
                    return false;
                }
                self.pieces.get_mut(index(p_idx)).set_deleted();
                if self.adjacent_deleted_squash_risk(client_idx, b_idx, p_idx) {
                    return false;
                }
                at = self.piece_end(p_idx);
            }
            self.delete_set
                .insert(ID::new(ClientID::new(client_id), start), end - start);
        }
        true
    }

    fn adjacent_deleted_squash_risk(&self, client_idx: u32, b_idx: u32, p_idx: u32) -> bool {
        let holds = self.pieces.get(index(p_idx)).holds();
        if !holds.is_squashable() {
            return false;
        }
        let run = &self.runs[index(client_idx)];
        let left_risk = b_idx > 0
            && run.piece_at_block_index(b_idx - 1).is_some_and(|p| {
                let piece = self.pieces.get(index(p));
                piece.deleted() && piece.holds() == holds
            });
        let right_risk = b_idx + 1 < run.block_count
            && run.piece_at_block_index(b_idx + 1).is_some_and(|p| {
                let piece = self.pieces.get(index(p));
                piece.deleted() && piece.holds() == holds
            });
        left_risk || right_risk
    }
}
