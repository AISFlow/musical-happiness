//! The notes of the collection, read within their budget: SQLite hands over a note's
//! fields and tags only when they fit what is left of it ([`NOTES_SQL`]), so that what
//! it hands over in all is at most [`Limits::notes_bytes`], however many notes there are.

use std::io::Write;

use super::values::{Rising, bytes_of, fields_of, integer, left_out, tags_of};
use super::{NOTES_SQL, Reading, Stop, damaged};
use crate::collection::Note;
use crate::wire::{self, Refusal, tag};

impl<W: Write> Reading<'_, W> {
    /// The notes, written as they are read. The statement hands over a note's fields
    /// and tags only when their bytes are at most its gate, the least of
    /// [`Limits::note_bytes`] and what is left of the notes' budget; once a note has
    /// taken some of it, the scan is begun again after that note, with the gate of what
    /// is left, so that a note past the budget is never handed over. Its rowids rise
    /// across the scans, and the notes are counted across them.
    ///
    /// [`Limits::note_bytes`]: crate::Limits::note_bytes
    pub(super) fn read_notes(&mut self, conn: &rusqlite::Connection) -> Result<(), Stop> {
        let most = u64::from(self.limits.cards.get());
        let mut statement = conn.prepare(NOTES_SQL)?;
        let (mut read, mut rising) = (0_u64, Rising::new("notes"));
        let mut from = Some(i64::MIN);
        while let Some(first) = from.take() {
            let gate = self.gate();
            let left = i64::try_from(most + 1 - read).unwrap_or(i64::MAX);
            let mut rows = statement.query((gate, left, first))?;
            while let Some(row) = rows.next()? {
                read += 1;
                if read > most {
                    return Err(Stop::Refused(Refusal::TooManyCards(read)));
                }
                let rowid = row.get(0)?;
                rising.check(rowid)?;
                let Some(id) = integer(row, 1)? else {
                    self.unread(&format!("note row {read}"), "its id is not an integer")?;
                    continue;
                };
                let note = self.note_of(row)?;
                self.note(id, &note)?;
                if self.gate() < gate {
                    // Past the last rowid there is none to begin again at.
                    from = rowid.checked_add(1);
                    break;
                }
            }
        }
        Ok(())
    }

    /// The least of a note's bytes and what is left of the budget: the most bytes of a
    /// note the statement hands over.
    fn gate(&self) -> i64 {
        let note_bytes = u64::from(self.limits.note_bytes.get());
        i64::try_from(self.notes_left.min(note_bytes)).unwrap_or(i64::MAX)
    }

    /// The note of `row`, charged to the budgets: the bytes SQLite handed over to all
    /// of them and to the file's, and the note kept to what is left of the notes'.
    fn note_of(&mut self, row: &rusqlite::Row<'_>) -> Result<Note, Stop> {
        let note_bytes = i64::from(self.limits.note_bytes.get());
        let (fields, tags) = (row.get_ref(4)?, row.get_ref(5)?);
        let bytes = bytes_of(fields).saturating_add(bytes_of(tags));
        self.read = self.read.saturating_add(bytes);
        if self.read > self.collection_bytes {
            return Err(damaged(
                "its notes read more bytes than the file has: their pages are shared",
            ));
        }
        let model = integer(row, 2)?;
        Ok(match (model, integer(row, 3)?) {
            (None, _) => left_out("its note type is not an integer"),
            (_, None) => left_out("it has no fields"),
            (Some(_), Some(size)) if size > note_bytes => left_out(&format!(
                "its fields and tags are larger than {note_bytes} bytes"
            )),
            // Past the gate, the statement handed over none of it.
            (Some(_), Some(size))
                if u64::try_from(size).unwrap_or(0).max(bytes) > self.notes_left =>
            {
                self.past_the_budget()
            }
            (Some(model), Some(_)) => {
                self.notes_left -= bytes;
                match fields_of(fields, self.limits) {
                    Ok(fields) => Note {
                        model,
                        tags: tags_of(tags, self.limits),
                        fields: Ok(fields),
                    },
                    Err(reason) => left_out(reason),
                }
            }
        })
    }

    pub(super) fn past_the_budget(&self) -> Note {
        left_out(&format!(
            "past the {} bytes of notes a deck is read with",
            self.limits.notes_bytes
        ))
    }

    /// Writes the note `id`, if what the parent holds of it is within what is left of
    /// the budget, else that it was left out.
    fn note(&mut self, id: i64, note: &Note) -> std::io::Result<()> {
        let mut body = wire::note_body(id, note);
        if note.fields.is_ok() {
            match self.kept_left.checked_sub(wire::held(body.len(), note)) {
                Some(left) => self.kept_left = left,
                None => body = wire::note_body(id, &self.past_the_budget()),
            }
        }
        body.write(&mut self.output, tag::NOTE)
    }
}
