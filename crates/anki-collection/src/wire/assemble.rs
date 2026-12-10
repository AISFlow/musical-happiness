//! The parent's end: the frames of an answer read into a [`Collection`] one by one, as
//! they come, none of them trusted. Each frame's body is bounded before it is read
//! ([`Assembler::most`]), every count, string and number is checked against the limits,
//! and what is held is charged as it is read: the note types and decks to the bytes
//! `col` may have, each note to the notes' budget with every string it holds
//! ([`super::held`]). A child that breaks any of it ends the reading.

use super::{
    DETAIL_BYTES, LEFT_OUT_NOTE_BYTES, MAX_FIELDS, MAX_MODELS, Reader, Refusal, col_budget,
    col_cost, held, tag,
};
use crate::Limits;
use crate::collection::{Card, Collection, Note, NoteType, Side, Template, Unread};
use crate::error::ProtocolError;
use crate::notes::MAX_MEDIUM_NAME_BYTES;

/// What reading a frame came to.
#[derive(Debug)]
pub(crate) enum Step {
    /// The answer goes on.
    More,
    /// The answer ended: the collection, or why there is none.
    Ended(Box<Result<Collection, Refusal>>),
}

/// An answer read so far.
#[derive(Debug)]
pub(crate) struct Assembler<'limits> {
    limits: &'limits Limits,
    collection: Collection,
    created: bool,
    /// What is left of the bytes the note types and decks may hold.
    col_left: u64,
    /// What is left of the notes' budget.
    notes_left: u64,
    /// The frames of each kind read so far.
    note_types: usize,
    decks: usize,
    notes: usize,
    reviews: usize,
}

/// A frame that breaks the protocol.
fn garbled(reason: &'static str) -> ProtocolError {
    ProtocolError::Garbled(reason)
}

impl<'limits> Assembler<'limits> {
    pub(crate) fn new(limits: &'limits Limits) -> Self {
        Self {
            limits,
            collection: Collection::default(),
            created: false,
            col_left: col_budget(limits),
            notes_left: limits.notes_bytes.get(),
            note_types: 0,
            decks: 0,
            notes: 0,
            reviews: 0,
        }
    }

    /// The most bytes the body of a frame of `tag` may have now; `None` for no frame's.
    pub(crate) fn most(&self, tag: u8) -> Option<u64> {
        Some(match tag {
            tag::CREATED => 8,
            tag::NOTE_TYPE | tag::DECK => self.col_left,
            tag::NOTE => self.notes_left.max(LEFT_OUT_NOTE_BYTES),
            tag::CARD => 88,
            tag::REVIEW => 16,
            tag::UNREAD => 8 + 2 * as_u64(DETAIL_BYTES),
            tag::END => 0,
            tag::REFUSAL => 5 + as_u64(DETAIL_BYTES),
            _ => return None,
        })
    }

    /// The most bytes an answer within `limits` takes, frames' heads included: what the
    /// parent reads of a child at most.
    pub(crate) fn bound(limits: &Limits) -> u64 {
        let cards = u64::from(limits.cards.get());
        let head = as_u64(super::FRAME_HEAD_BYTES);
        // Note types and decks; notes, cards and reviews; rows left out; the creation and
        // the end.
        let frames = 2 * as_u64(MAX_MODELS) + 3 * cards + 2 * cards + 2;
        let unread = 2 * cards * (8 + 2 * as_u64(DETAIL_BYTES));
        [
            as_u64(super::REPLY_MAGIC.len()),
            frames.saturating_mul(head),
            col_budget(limits),
            limits.notes_bytes.get(),
            cards * LEFT_OUT_NOTE_BYTES,
            cards * (88 + 16),
            unread,
            8 + 5 + as_u64(DETAIL_BYTES),
        ]
        .into_iter()
        .fold(0, u64::saturating_add)
    }

    /// Reads the frame of `tag` whose body is `body`, no longer than [`Self::most`].
    pub(crate) fn frame(&mut self, tag: u8, body: &[u8]) -> Result<Step, ProtocolError> {
        let mut reader = Reader::new(body);
        if tag != tag::CREATED && tag != tag::REFUSAL && !self.created {
            return Err(garbled("it does not begin with the collection's creation"));
        }
        let step = match tag {
            tag::CREATED if !self.created => {
                self.created = true;
                self.collection.created_secs = reader.i64().ok_or(garbled("a creation is cut"))?;
                Step::More
            }
            tag::NOTE_TYPE => self.note_type(&mut reader, body.len())?,
            tag::DECK => self.deck(&mut reader, body.len())?,
            tag::NOTE => self.note(&mut reader, body.len())?,
            tag::CARD => self.card(&mut reader)?,
            tag::REVIEW => self.review(&mut reader)?,
            tag::UNREAD => self.unread(&mut reader)?,
            tag::END => {
                let mut collection = std::mem::take(&mut self.collection);
                collection.cards.sort_by_key(|card| card.id);
                Step::Ended(Box::new(Ok(collection)))
            }
            tag::REFUSAL => Step::Ended(Box::new(Err(Self::refusal(&mut reader)?))),
            _ => return Err(garbled("a frame is out of place")),
        };
        if !reader.is_empty() {
            return Err(garbled("a frame holds more than its fields"));
        }
        Ok(step)
    }

    /// Charges `col`'s budget with a frame of `bytes` and `strings`.
    fn charge_col(&mut self, bytes: usize, strings: usize) -> Result<(), ProtocolError> {
        self.col_left = self
            .col_left
            .checked_sub(col_cost(bytes, strings))
            .ok_or(garbled("the note types and decks are past their bytes"))?;
        Ok(())
    }

    fn note_type(&mut self, reader: &mut Reader<'_>, bytes: usize) -> Result<Step, ProtocolError> {
        let most = usize::try_from(self.limits.col_value_bytes.get()).unwrap_or(usize::MAX);
        let cut = || garbled("a note type is cut or past its bounds");
        let id = reader.i64().ok_or_else(cut)?;
        let cloze = match reader.u8().ok_or_else(cut)? {
            0 => false,
            1 => true,
            _ => return Err(cut()),
        };
        let fields = (0..reader.count(MAX_FIELDS).ok_or_else(cut)?)
            .map(|_| reader.str(most).ok_or_else(cut))
            .collect::<Result<Vec<_>, _>>()?;
        let templates = (0..reader.count(MAX_FIELDS).ok_or_else(cut)?)
            .map(|_| {
                let front = places(reader, fields.len()).ok_or_else(cut)?;
                let back = places(reader, fields.len()).ok_or_else(cut)?;
                if back.iter().any(|place| front.contains(place)) {
                    return Err(cut());
                }
                Ok(Template { front, back })
            })
            .collect::<Result<Vec<_>, ProtocolError>>()?;
        self.charge_col(bytes, fields.len() + 2 * templates.len())?;
        self.note_types += 1;
        if self.note_types > MAX_MODELS {
            return Err(garbled("it has more note types than a collection may"));
        }
        self.collection.note_types.insert(
            id,
            NoteType {
                cloze,
                fields,
                templates,
            },
        );
        Ok(Step::More)
    }

    fn deck(&mut self, reader: &mut Reader<'_>, bytes: usize) -> Result<Step, ProtocolError> {
        let most = usize::try_from(self.limits.col_value_bytes.get()).unwrap_or(usize::MAX);
        let cut = || garbled("a deck is cut or past its bounds");
        let id = reader.i64().ok_or_else(cut)?;
        let name = reader.str(most).ok_or_else(cut)?;
        self.charge_col(bytes, 1)?;
        self.decks += 1;
        if self.decks > MAX_MODELS {
            return Err(garbled("it has more decks than a collection may"));
        }
        self.collection.decks.insert(id, name);
        Ok(Step::More)
    }

    fn note(&mut self, reader: &mut Reader<'_>, bytes: usize) -> Result<Step, ProtocolError> {
        let limits = self.limits;
        let cut = || garbled("a note is cut or past its bounds");
        let id = reader.i64().ok_or_else(cut)?;
        let model = reader.i64().ok_or_else(cut)?;
        self.notes += 1;
        if self.notes > to_usize(limits.cards.get()) {
            return Err(garbled("it has more notes than the limit"));
        }
        let tag_chars = to_usize(limits.tag_chars.get());
        let tags = (0..reader.count(to_usize(limits.tags.get())).ok_or_else(cut)?)
            .map(|_| {
                text_within(reader, tag_chars)
                    .filter(|tag| !tag.is_empty() && !tag.chars().any(char::is_control))
                    .ok_or_else(cut)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let fields = match reader.u8().ok_or_else(cut)? {
            0 => Ok((0..reader.count(MAX_FIELDS).ok_or_else(cut)?)
                .map(|_| self.side(reader).ok_or_else(cut))
                .collect::<Result<Vec<_>, _>>()?),
            1 if tags.is_empty() => Err(reader.str(DETAIL_BYTES).ok_or_else(cut)?),
            _ => return Err(cut()),
        };
        let note = Note {
            model,
            tags,
            fields,
        };
        self.notes_left = self
            .notes_left
            .checked_sub(held(bytes, &note))
            .ok_or(garbled("the notes are past their budget"))?;
        self.collection.notes.insert(id, note);
        Ok(Step::More)
    }

    /// A field of a note: its text and media, each within what a card keeps.
    fn side(&self, reader: &mut Reader<'_>) -> Option<Side> {
        let text = text_within(reader, to_usize(self.limits.side_chars.get()))?;
        let media = (0..reader.count(to_usize(self.limits.field_media.get()))?)
            .map(|_| reader.str(MAX_MEDIUM_NAME_BYTES))
            .collect::<Option<Vec<_>>>()?;
        Some(Side { text, media })
    }

    fn card(&mut self, reader: &mut Reader<'_>) -> Result<Step, ProtocolError> {
        if self.collection.cards.len() >= to_usize(self.limits.cards.get()) {
            return Err(garbled("it has more cards than the limit"));
        }
        let mut values = [0_i64; 11];
        for value in &mut values {
            *value = reader.i64().ok_or(garbled("a card is cut"))?;
        }
        let [
            id,
            note,
            deck,
            ord,
            kind,
            queue,
            due,
            ivl,
            factor,
            reps,
            lapses,
        ] = values;
        self.collection.cards.push(Card {
            id,
            note,
            deck,
            ord,
            kind,
            queue,
            due,
            ivl,
            factor,
            reps,
            lapses,
        });
        Ok(Step::More)
    }

    fn review(&mut self, reader: &mut Reader<'_>) -> Result<Step, ProtocolError> {
        self.reviews += 1;
        if self.reviews > to_usize(self.limits.cards.get()) {
            return Err(garbled("it has more reviews than cards"));
        }
        let card = reader.i64().ok_or(garbled("a review is cut"))?;
        let at = reader.i64().ok_or(garbled("a review is cut"))?;
        self.collection.last_reviews.insert(card, at);
        Ok(Step::More)
    }

    fn unread(&mut self, reader: &mut Reader<'_>) -> Result<Step, ProtocolError> {
        if self.collection.unread.len() >= 2 * to_usize(self.limits.cards.get()) {
            return Err(garbled("it has more rows left out than rows"));
        }
        let cut = || garbled("a row left out is cut or past its bounds");
        let item = reader.str(DETAIL_BYTES).ok_or_else(cut)?;
        let reason = reader.str(DETAIL_BYTES).ok_or_else(cut)?;
        self.collection.unread.push(Unread { item, reason });
        Ok(Step::More)
    }

    fn refusal(reader: &mut Reader<'_>) -> Result<Refusal, ProtocolError> {
        let cut = || garbled("a refusal is cut or unknown");
        let code = reader.u8().ok_or_else(cut)?;
        if code == 1 {
            return Ok(Refusal::TooManyCards(reader.u64().ok_or_else(cut)?));
        }
        let detail = reader.str(DETAIL_BYTES).ok_or_else(cut)?;
        match code {
            2 => Ok(Refusal::NotAnki(detail)),
            3 => Ok(Refusal::Unreadable(detail)),
            4 => Ok(Refusal::Unavailable(detail)),
            _ => Err(cut()),
        }
    }
}

/// The places a side of a template shows among a note type's `fields`: no more of them
/// than the fields, each one of them, and each once.
fn places(reader: &mut Reader<'_>, fields: usize) -> Option<Vec<usize>> {
    let mut seen = vec![false; fields];
    (0..reader.count(fields)?)
        .map(|_| {
            let place = usize::from(reader.u8()?);
            let once = !std::mem::replace(seen.get_mut(place)?, true);
            once.then_some(place)
        })
        .collect()
}

/// A string of at most `chars` characters (and so of four times as many bytes).
fn text_within(reader: &mut Reader<'_>, chars: usize) -> Option<String> {
    let text = reader.str(chars.saturating_mul(4))?;
    (text.chars().count() <= chars).then_some(text)
}

fn as_u64(value: usize) -> u64 {
    u64::try_from(value).unwrap_or(u64::MAX)
}

fn to_usize(value: u32) -> usize {
    usize::try_from(value).unwrap_or(usize::MAX)
}

/// What the parent makes of the whole `answer`, every frame of which it takes: for the
/// tests of the child, which read in process.
#[cfg(test)]
#[expect(
    clippy::panic_in_result_fn,
    reason = "the tests' decoder: a frame not taken fails them"
)]
pub(crate) fn decode(answer: &[u8], limits: &Limits) -> Result<Collection, Refusal> {
    let mut assembler = Assembler::new(limits);
    let mut rest = answer
        .strip_prefix(&super::REPLY_MAGIC)
        .expect("an answer begins with the magic");
    loop {
        let (head, after) = rest.split_at(super::FRAME_HEAD_BYTES);
        let length = u32::from_le_bytes(head[1..].try_into().expect("a length"));
        assert!(
            u64::from(length) <= assembler.most(head[0]).expect("a kind of frame"),
            "a frame within its bound"
        );
        let (body, after) = after.split_at(to_usize(length));
        rest = after;
        if let Step::Ended(end) = assembler
            .frame(head[0], body)
            .expect("a frame the parent takes")
        {
            assert!(rest.is_empty(), "nothing after the end");
            return *end;
        }
    }
}
