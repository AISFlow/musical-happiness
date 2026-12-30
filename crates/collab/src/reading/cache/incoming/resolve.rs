//! What an incoming piece names, found among the cached and the incoming: the targets of its
//! overlaps, its root and member, and whether two pieces are of one group.

use super::super::{ROOT_BIT, TEMP_BRANCH_BIT, TEMP_ROOT_BIT};
use super::{GroupTag, IncomingTaken, MiniReplay, ResolvedPiece, TEMP_SUB_BASE};
use crate::reading::origins::OverlapParent;
use crate::reading::{Holds, NONE, clock, small};
use crate::scan::{Id, Parent, Refusal};

impl<'bytes> MiniReplay<'_, 'bytes> {
    pub(super) fn verify_overlaps(
        &mut self,
        overlaps: &[OverlapParent<'bytes>],
    ) -> Result<(), Refusal> {
        for overlap in overlaps {
            let Some(anchor) = self.lookup_item(overlap.anchor) else {
                return Err(Refusal::Origin);
            };
            let expected = (anchor.parent, anchor.sub);
            if let Some(parent) = overlap.parent {
                let target = self.resolve_overlap_target(parent, overlap.member);
                if target != Some(expected) {
                    return Err(Refusal::Origin);
                }
            } else if let Some(left) = overlap.left {
                let Some(left_piece) = self.lookup_item(left) else {
                    return Err(Refusal::Origin);
                };
                if (left_piece.parent, left_piece.sub) != expected {
                    return Err(Refusal::Origin);
                }
            }
        }
        Ok(())
    }

    fn resolve_overlap_target(
        &mut self,
        parent: Parent<'bytes>,
        member: Option<&'bytes [u8]>,
    ) -> Option<(u32, u32)> {
        let branch = match parent {
            Parent::Root(name) => self.resolve_root_id(name),
            Parent::Change(id) => {
                let (branch_id, res) = self.lookup_item_with_branch(id)?;
                if res.holds != Holds::Type {
                    return None;
                }
                branch_id
            }
        };
        let sub = match member {
            None => NONE,
            Some(name) => self.resolve_member_id(name),
        };
        Some((branch, sub))
    }

    pub(super) fn resolve_root_id(&mut self, name: &'bytes [u8]) -> u32 {
        if let Some(&idx) = self.cache.roots.get(name) {
            return ROOT_BIT | idx;
        }
        let next = TEMP_ROOT_BIT | small(self.temp_roots.len());
        *self.temp_roots.entry(name).or_insert(next)
    }

    pub(super) fn resolve_member_id(&mut self, name: &'bytes [u8]) -> u32 {
        if let Some(&idx) = self.cache.member_map.get(name) {
            return u32::from(idx);
        }
        let next = TEMP_SUB_BASE + small(self.temp_members.len());
        *self.temp_members.entry(name).or_insert(next)
    }

    pub(super) fn lookup_item(&self, id: Id) -> Option<ResolvedPiece> {
        self.lookup_item_with_branch(id).map(|(_, res)| res)
    }

    pub(super) fn lookup_item_with_branch(&self, id: Id) -> Option<(u32, ResolvedPiece)> {
        let at = clock(id.1);
        if let Some(&run_idx) = self.run_map.get(&id.0) {
            let run = &self.runs[run_idx];
            let slice = &self.pieces[run.first..run.after];
            let within = slice.partition_point(|p| p.begin <= at);
            if let Some(pos) = within.checked_sub(1) {
                let p_idx = run.first + pos;
                let piece = &self.pieces[p_idx];
                if at < piece.end {
                    if piece.taken != IncomingTaken::Item {
                        return None;
                    }
                    return Some((
                        TEMP_BRANCH_BIT | small(p_idx),
                        ResolvedPiece {
                            parent: piece.parent,
                            sub: piece.sub,
                            holds: piece.holds,
                            group: GroupTag::Incoming {
                                group: piece.group,
                                joins_cached_tail: piece.joins_cached_tail,
                            },
                            client_id: piece.client,
                        },
                    ));
                }
            }
        }
        self.cache.lookup_cached_piece(id)
    }

    pub(super) fn same_group(&self, a: ResolvedPiece, b: ResolvedPiece) -> bool {
        if a.client_id != b.client_id {
            return false;
        }
        match (a.group, b.group) {
            (
                GroupTag::Cached {
                    client_idx: ca,
                    piece_idx: pa,
                },
                GroupTag::Cached { piece_idx: pb, .. },
            ) => self.cache.same_group_pieces(ca, pa, pb),
            (GroupTag::Incoming { group: ga, .. }, GroupTag::Incoming { group: gb, .. }) => {
                ga == gb
            }
            (
                GroupTag::Cached {
                    client_idx,
                    piece_idx,
                },
                GroupTag::Incoming {
                    joins_cached_tail: Some((tc, tp)),
                    ..
                },
            )
            | (
                GroupTag::Incoming {
                    joins_cached_tail: Some((tc, tp)),
                    ..
                },
                GroupTag::Cached {
                    client_idx,
                    piece_idx,
                },
            ) => client_idx == tc && self.cache.same_group_pieces(client_idx, piece_idx, tp),
            _ => false,
        }
    }
}
