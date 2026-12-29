//! The replay itself: reading a state into the pieces the library cuts it into, and
//! taking them as the library takes them, with the steps each takes counted.

use std::collections::HashMap;

use crate::placing::{PLACES_PER_STEP, VALUE_PLACES};
use crate::scan::{self, Change, Content, Id, Parent, Refusal, Walked};

use super::{
    EMPTIED_PER_STEP, Holds, LOOKED_PER_STEP, MOVED_PER_STEP, NO_ID, NONE, Named, Names,
    OriginPolicy, Piece, Replay, Run, StepsMode, Taken, clock, index, number_in, small, unpack,
};

impl<'bytes> Replay<'bytes> {
    /// An identifier as one number: the client by its number here, and the clock.
    fn pack(&mut self, (client, at): Id) -> u64 {
        let client = self.client(client);
        (u64::from(client) << 32) | u64::from(clock(at))
    }

    pub(super) fn client(&mut self, client: u64) -> u32 {
        let number = number_in(&mut self.names.clients, client);
        if index(number) == self.clients.len() {
            self.clients.push(client);
            self.runs.push(Run::EMPTY);
        }
        number
    }

    pub(super) fn empty(origins: OriginPolicy) -> Self {
        Self {
            pieces: Vec::new(),
            clients: Vec::new(),
            runs: Vec::new(),
            roots: Vec::new(),
            members: HashMap::new(),
            stack: Vec::new(),
            marks: 0,
            walked: 0,
            looked: 0,
            moved: 0,
            copied: 0,
            emptied: 0,
            origins,
            needs_settle: false,
            names: Names::default(),
        }
    }

    /// Walks a state and keeps of each change what the reading asks, cut at every
    /// place a change names.
    pub(super) fn read(
        state: &'bytes [u8],
        origins: OriginPolicy,
    ) -> Result<(Walked, Self), Refusal> {
        let mut replay = Self::empty(origins);
        let mut self_named = false;
        let walked = scan::walk(state, |(client, begin), change| {
            if origins == OriginPolicy::Strict {
                let len = change.content.length();
                if len > 0 && scan::names_self(client, begin, begin.saturating_add(len), change) {
                    self_named = true;
                }
            }
            replay.keep((client, begin), change);
        })?;
        if self_named {
            return Err(Refusal::Origin);
        }
        // A state begins every client's changes at their beginning.
        if walked.begins.iter().any(|(_, begin)| *begin > 0) {
            return Err(Refusal::Gap);
        }
        replay.roots = vec![NONE; replay.names.roots.len()];
        replay.cut();
        Ok((walked, replay))
    }

    /// Keeps a change of the state, unless it is of no length: the library drops one.
    pub(super) fn keep(&mut self, (client, begin): Id, change: &Change<'bytes>) {
        let length = change.content.length();
        if length == 0 {
            return;
        }
        let holds = match change.content {
            Content::Collected(_) => Holds::Collected,
            Content::Deleted(_) => Holds::Deleted,
            Content::Letters(_) => Holds::Letters,
            Content::Values(_) => Holds::Values,
            Content::Type => Holds::Type,
            Content::One => Holds::One,
        };
        let named = match change.parent {
            None => Named::Neighbours,
            Some(Parent::Root(name)) => Named::Root(number_in(&mut self.names.roots, name)),
            Some(Parent::Change(id)) => Named::Item(self.pack(id)),
        };
        let piece = Piece {
            client: self.client(client),
            begin: clock(begin),
            end: clock(begin.saturating_add(length)),
            origin: change.left.map_or(NO_ID, |id| self.pack(id)),
            right_origin: change.right.map_or(NO_ID, |id| self.pack(id)),
            named,
            member: change
                .member
                .map_or(NONE, |name| number_in(&mut self.names.members, name)),
            holds,
            continues: false,
            cut: false,
            taken: Taken::Waiting,
            left: NONE,
            right: NONE,
            parent: NONE,
            sub: NONE,
            start: NONE,
            origin_item: NONE,
            before: 0,
            conflicting: 0,
            group: 0,
        };
        let number = small(self.pieces.len());
        let run = &mut self.runs[index(piece.client)];
        if run.is_empty() {
            run.first = number;
            run.next = number;
        }
        run.after = number + 1;
        self.pieces.push(piece);
    }

    /// Cuts the changes at every place a change names: after the neighbour it names to
    /// its left and before the one to its right, as the library cuts them when it
    /// finds those neighbours. Each cut inside a change is charged the changes of its
    /// client, which the library moves, and the length of the change, which it copies.
    pub(super) fn cut(&mut self) {
        const CLOCK_BITS: u64 = 0xffff_ffff;
        let mut cuts: Vec<u64> = Vec::new();
        for piece in &self.pieces {
            if piece.origin != NO_ID {
                // Origin clocks are bounded to u32 by `scan::id`, not to 31 bits: at
                // u32::MAX the next clock would carry into the client's number, and
                // there is nothing after it to cut.
                if piece.origin & CLOCK_BITS != CLOCK_BITS {
                    cuts.push(piece.origin + 1);
                }
            }
            if piece.right_origin != NO_ID {
                cuts.push(piece.right_origin);
            }
        }
        cuts.sort_unstable();
        cuts.dedup();
        let whole = std::mem::take(&mut self.pieces);
        let mut pieces: Vec<Piece> = Vec::with_capacity(whole.len());
        let mut cut = cuts.iter().copied().peekable();
        // The pieces of each client follow each other in the order of their clocks, and
        // the clients in the order of their numbers but for those first named as a
        // neighbour: the cuts of each client are found again where its pieces begin.
        let mut client = NONE;
        let mut cuts_of_client = 0_u64;
        for piece in whole {
            if piece.client != client {
                self.moved_for(client, cuts_of_client, pieces.len());
                cuts_of_client = 0;
                client = piece.client;
                let from = u64::from(client) << 32;
                let at = cuts.partition_point(|cut| *cut < from);
                cut = cuts[at..].iter().copied().peekable();
                let run = &mut self.runs[index(client)];
                run.first = small(pieces.len());
                run.next = run.first;
            }
            // What a cut inside it copies: its places, by what it holds.
            let places = u64::from(piece.end - piece.begin).saturating_mul(match piece.holds {
                Holds::Letters => 1,
                Holds::Values => VALUE_PLACES,
                Holds::Collected | Holds::Deleted | Holds::Type | Holds::One => 0,
            });
            let mut rest = piece;
            let here = u64::from(client) << 32;
            while let Some(at) = cut.peek().copied() {
                if at >= (here | u64::from(rest.end)) {
                    break;
                }
                cut.next();
                let at = clock(at & 0xffff_ffff);
                if at <= rest.begin || rest.holds == Holds::Collected {
                    continue;
                }
                self.copied = self.copied.saturating_add(places);
                cuts_of_client += 1;
                let cut_off = Piece {
                    end: at,
                    ..rest.clone()
                };
                rest = Piece {
                    begin: at,
                    continues: true,
                    ..rest
                };
                pieces.push(cut_off);
            }
            pieces.push(rest);
            self.runs[index(client)].after = small(pieces.len());
        }
        self.moved_for(client, cuts_of_client, pieces.len());
        self.pieces = pieces;
        self.assign_groups();
    }

    /// Charges the cuts of a client's changes: each moves no more than the pieces the
    /// client has in the end, which are the last of `pieces` so far.
    fn moved_for(&mut self, client: u32, cuts: u64, pieces: usize) {
        let Some(run) = self.runs.get(index(client)) else {
            return;
        };
        let of_client = u64::from(small(pieces).saturating_sub(run.first));
        self.moved = self.moved.saturating_add(cuts.saturating_mul(of_client));
    }

    /// The steps counted so far.
    pub(super) fn steps(&self) -> u64 {
        self.steps_with(self.looked)
    }

    /// The steps counted so far, had `looked` entries of the stack been looked through.
    fn steps_with(&self, looked: u64) -> u64 {
        self.walked
            .saturating_add(looked.div_ceil(LOOKED_PER_STEP))
            .saturating_add(self.moved.div_ceil(MOVED_PER_STEP))
            .saturating_add(self.copied.div_ceil(PLACES_PER_STEP))
            .saturating_add(self.emptied.div_ceil(EMPTIED_PER_STEP))
    }

    /// How many changes the reading takes (a change cut into pieces is one), and how
    /// many clients have any.
    pub(super) fn sizes(&self) -> (u64, u64) {
        let changes = self.pieces.iter().filter(|piece| !piece.continues).count();
        let clients = self.runs.iter().filter(|run| !run.is_empty()).count();
        (u64::from(small(changes)), u64::from(small(clients)))
    }

    /// The most steps the reading of the changes the state has may take once one more
    /// client is read before the others: the steps counted, with the stack looked
    /// through as often as it can be, each change once for each client.
    ///
    /// Every round of the reading ([`Self::run`]) takes one change, after it took at
    /// most one off the stack. A round may put several on it and a change may be put
    /// on it more than once, but each time one is put on it, it is taken off in a
    /// later round, of which there are as many as changes: no more are put on it, all
    /// told, than there are changes. It holds one change of a client at the most, and
    /// none of the client waited for, so each is put on a stack of fewer changes than
    /// there are clients; with one more client, of as many as there are now. Which
    /// changes wait is a matter of which client is read first, the one of the highest
    /// identifier, and a client draws its identifier by chance: a document read in few
    /// steps is read in these if the next client's is the highest and it wrote after
    /// the last of a line of clients that each wrote after the one before.
    ///
    /// Not in it is what that client, or any later update, adds to the changes: each
    /// change it writes, and each change it cuts in two by writing or deleting inside
    /// it (the state stored after it has them cut), is one more to look at for each
    /// client.
    pub(super) fn ahead(&self) -> u64 {
        let (changes, clients) = self.sizes();
        self.steps_with(changes.saturating_mul(clients))
    }

    /// Where each client's changes end.
    pub(super) fn ends(&self) -> Vec<Id> {
        self.runs
            .iter()
            .zip(&self.clients)
            .filter(|(run, _)| !run.is_empty())
            .map(|(run, client)| {
                let last = &self.pieces[index(run.after - 1)];
                (*client, u64::from(last.end))
            })
            .collect()
    }

    /// Takes the changes as the library takes them (`Update::integrate`), until all
    /// are taken or more than `stop_past` steps are counted.
    pub(super) fn run(&mut self, steps: StepsMode) -> Result<(), Refusal> {
        // The clients from the highest identifier down.
        let mut order: Vec<u32> = (0..small(self.runs.len()))
            .filter(|client| !self.runs[index(*client)].is_empty())
            .collect();
        order.sort_unstable_by_key(|client| self.clients[index(*client)]);
        let mut latest = NONE;
        loop {
            let block = match self.stack.pop() {
                Some(block) => {
                    let client = self.pieces[index(block)].client;
                    self.runs[index(client)].stacked = false;
                    block
                }
                None => loop {
                    if latest != NONE
                        && let Some(block) = self.next_of(latest)
                    {
                        break block;
                    }
                    let Some(client) = order.pop() else {
                        return Ok(());
                    };
                    self.runs[index(client)].started = true;
                    latest = client;
                },
            };
            let mut block = block;
            // A change that names one the document does not have waits, and the next
            // change of that one's client is taken first.
            while let Some(missing) = self.missing(block) {
                let client = self.pieces[index(block)].client;
                self.stack.push(block);
                self.runs[index(client)].stacked = true;
                self.looked = self
                    .looked
                    .saturating_add(u64::from(small(self.stack.len())));
                let run = self.runs[index(missing)];
                if run.started || run.stacked {
                    return Err(Refusal::Gap);
                }
                block = self.next_of(missing).ok_or(Refusal::Gap)?;
            }
            self.take(block, steps)?;
            if let StepsMode::Count(stop_past) = steps
                && self.steps() > stop_past
            {
                return Ok(());
            }
        }
    }

    /// The next change of a client, by its first piece, taken off its changes.
    fn next_of(&mut self, client: u32) -> Option<u32> {
        let run = &mut self.runs[index(client)];
        if run.is_empty() || run.next >= run.after {
            return None;
        }
        let block = run.next;
        let mut after = block + 1;
        while after < run.after && self.pieces[index(after)].continues {
            after += 1;
        }
        run.next = after;
        Some(block)
    }

    /// The client whose changes a change waits for, if it names one the document
    /// does not have (`Update::missing_dependency`).
    fn missing(&self, block: u32) -> Option<u32> {
        let piece = &self.pieces[index(block)];
        if piece.holds == Holds::Collected {
            return None;
        }
        let parent = match piece.named {
            Named::Item(id) => id,
            Named::Neighbours | Named::Root(_) => NO_ID,
        };
        [piece.origin, piece.right_origin, parent]
            .into_iter()
            .filter(|id| *id != NO_ID)
            .find_map(|id| {
                let (client, at) = unpack(id);
                (at >= self.runs[index(client)].clock).then_some(client)
            })
    }

    /// The item that covers the place of a packed identifier the document has.
    pub(super) fn item_at(&self, id: u64) -> Option<u32> {
        if id == NO_ID {
            return None;
        }
        let (client, at) = unpack(id);
        let run = self.runs[index(client)];
        if run.is_empty() {
            return None;
        }
        let pieces = &self.pieces[index(run.first)..index(run.after)];
        let within = pieces.partition_point(|piece| piece.begin <= at);
        let number = run.first + small(within.checked_sub(1)?);
        let piece = &self.pieces[index(number)];
        (at < piece.end && piece.taken == Taken::Item).then_some(number)
    }

    /// The first child of a branch: of a shared type by its piece, or of a root.
    pub(super) fn start_of(&mut self, branch: u32) -> &mut u32 {
        let pieces = self.pieces.len();
        match self.pieces.get_mut(index(branch)) {
            Some(piece) => &mut piece.start,
            None => &mut self.roots[index(branch) - pieces],
        }
    }

    /// The first value a member of a branch had, found from its last as the library
    /// finds it, a step for each value.
    pub(super) fn first_value(&mut self, branch: u32, member: u32) -> u32 {
        let Some(mut value) = self.members.get(&(branch, member)).copied() else {
            return NONE;
        };
        while self.pieces[index(value)].left != NONE {
            value = self.pieces[index(value)].left;
            self.walked = self.walked.saturating_add(1);
        }
        value
    }

    /// A mark no walk has used.
    pub(super) fn mark(&mut self) -> u32 {
        match self.marks.checked_add(1) {
            Some(mark) => self.marks = mark,
            // More walks than there are marks: past any count.
            None => self.walked = u64::MAX,
        }
        self.marks
    }
}
