//! The walk over the bytes of an update: each change of each client, in the order they are
//! written, held to what an update may say.

use std::collections::{HashMap, HashSet};

use super::{
    Change, Content, Id, MAX_CLIENT, MAX_CLOCK, MAX_FIRST_WRITES, MAX_SAFE_WHOLE, MAX_U32,
    MAX_VALUE_DEPTH, Parent, Refusal, Walked,
};

/// Walks an update as [`walk`](super::walk) does, also passing each change's exact wire byte length
/// and each `(client, start, len)` range of the delete set.
///
/// # Errors
///
/// As [`check`](super::check).
pub(crate) fn walk_detailed<'bytes>(
    update: &'bytes [u8],
    mut each_change: impl FnMut(Id, &Change<'bytes>, usize),
    mut each_delete: impl FnMut(u64, u32, u32),
) -> Result<Walked, Refusal> {
    let mut walk = Walk {
        bytes: update,
        at: 0,
        first_writes: HashMap::new(),
    };
    let length = u64::try_from(update.len()).unwrap_or(u64::MAX);
    let mut begins: Vec<Id> = Vec::new();
    // The clients seen: a state names one for each that wrote, tens of thousands in a
    // document edited for long, so that looking through `begins` for each would take
    // the square of that.
    let mut clients: HashSet<u64> = HashSet::new();
    let mut count = 0_u64;
    let mut most = 0_u64;
    for _ in 0..walk.count()? {
        let changes = walk.count()?;
        let client = walk.number(MAX_CLIENT)?;
        // The clock the changes begin at. Each change moves it on by its length: one
        // that says its length (`long`), or one that is no longer than its bytes.
        let clock = walk.number(MAX_CLOCK)?;
        let mut long = 0_u64;
        let mut at = clock;
        for _ in 0..changes {
            let start = walk.at;
            let change = walk.change()?;
            let wire_bytes = walk.at - start;
            each_change((client, at), &change, wire_bytes);
            long = long.saturating_add(change.content.said());
            at = at.saturating_add(change.content.length());
        }
        if clock.saturating_add(long).saturating_add(length) > MAX_CLOCK {
            return Err(Refusal::Number);
        }
        if !clients.insert(client) {
            return Err(Refusal::Gap);
        }
        begins.push((client, clock));
        count = count.saturating_add(changes);
        most = most.max(changes);
    }
    // What was deleted: for each client, stretches of its clock.
    let mut deleters: HashSet<u64> = HashSet::new();
    for _ in 0..walk.count()? {
        let del_client = walk.number(MAX_CLIENT)?;
        if !deleters.insert(del_client) {
            return Err(Refusal::Gap);
        }
        for _ in 0..walk.count()? {
            let clock = walk.number(MAX_CLOCK)?;
            let stretch = walk.number(MAX_CLOCK)?;
            if clock + stretch > MAX_CLOCK {
                return Err(Refusal::Number);
            }
            each_delete(
                del_client,
                u32::try_from(clock).unwrap_or(u32::MAX),
                u32::try_from(stretch).unwrap_or(u32::MAX),
            );
        }
    }
    Ok(Walked {
        begins,
        changes: count,
        most,
    })
}

struct Walk<'bytes> {
    bytes: &'bytes [u8],
    at: usize,
    /// How often each member of a node was written without the value it replaces, by
    /// the node's identifier and the member's name.
    first_writes: HashMap<((u64, u64), &'bytes [u8]), u32>,
}

/// A list or a map that is being read: how many of its entries have not begun.
struct Open {
    left: u64,
    map: bool,
}

impl<'bytes> Walk<'bytes> {
    fn byte(&mut self) -> Result<u8, Refusal> {
        let byte = *self.bytes.get(self.at).ok_or(Refusal::CutShort)?;
        self.at += 1;
        Ok(byte)
    }

    fn skip(&mut self, length: u64) -> Result<(), Refusal> {
        let length = usize::try_from(length).map_err(|_| Refusal::CutShort)?;
        let end = self.at.checked_add(length).ok_or(Refusal::CutShort)?;
        if end > self.bytes.len() {
            return Err(Refusal::CutShort);
        }
        self.at = end;
        Ok(())
    }

    /// A number in the variable-length form: seven bits a byte, the lowest first, the
    /// high bit set on every byte but the last. One that is past `max` is refused: the
    /// library would wrap it around and go on from another number than this walk.
    fn number(&mut self, max: u64) -> Result<u64, Refusal> {
        let mut number = 0_u64;
        for shift in (0..=56).step_by(7) {
            let byte = self.byte()?;
            number |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return if number <= max {
                    Ok(number)
                } else {
                    Err(Refusal::Number)
                };
            }
        }
        Err(Refusal::Number)
    }

    /// How many of something follow. Each takes a byte at least.
    fn count(&mut self) -> Result<u64, Refusal> {
        let count = self.number(MAX_U32)?;
        let left = u64::try_from(self.bytes.len() - self.at).unwrap_or(u64::MAX);
        if count > left {
            return Err(Refusal::Count);
        }
        Ok(count)
    }

    /// A text or bytes: the length, then that many bytes, which it gives.
    fn text(&mut self) -> Result<&'bytes [u8], Refusal> {
        let length = self.number(MAX_U32)?;
        let from = self.at;
        self.skip(length)?;
        Ok(&self.bytes[from..self.at])
    }

    /// The identifier of a change: the client and its clock.
    fn id(&mut self) -> Result<Id, Refusal> {
        Ok((self.number(MAX_CLIENT)?, self.number(MAX_U32)?))
    }

    /// One change: a struct of the update.
    fn change(&mut self) -> Result<Change<'bytes>, Refusal> {
        const SKIPPED: u8 = 10;
        const COLLECTED: u8 = 0;
        let info = self.byte()?;
        let mut change = Change {
            left: None,
            right: None,
            parent: None,
            member: None,
            content: Content::One,
        };
        match info {
            // A stretch that is left out: what a merge of updates writes for changes it
            // does not have. A client sends its own changes, without a hole.
            SKIPPED => return Err(Refusal::Gap),
            COLLECTED => {
                change.content = Content::Collected(self.number(MAX_CLOCK)?);
                return Ok(change);
            }
            _ => {}
        }
        if info & 0x80 != 0 {
            change.left = Some(self.id()?);
        }
        if info & 0x40 != 0 {
            change.right = Some(self.id()?);
        }
        if change.left.is_none() && change.right.is_none() {
            // The parent: a root by its name, or a change by its identifier; and the
            // member of it that is written, if it is one.
            let parent = if self.number(MAX_U32)? == 1 {
                Parent::Root(self.text()?)
            } else {
                Parent::Change(self.id()?)
            };
            change.parent = Some(parent);
            if info & 0x20 != 0 {
                let member = self.text()?;
                let Parent::Change(node) = parent else {
                    return Err(Refusal::Member);
                };
                let writes = self.first_writes.entry((node, member)).or_insert(0);
                *writes += 1;
                if *writes > MAX_FIRST_WRITES {
                    return Err(Refusal::Member);
                }
                change.member = Some(member);
            }
        }
        change.content = self.content(info & 0x0f)?;
        Ok(change)
    }

    /// What a change of a kind holds, read to its end.
    pub(super) fn content(&mut self, kind: u8) -> Result<Content<'bytes>, Refusal> {
        match kind {
            // Deleted content: its length.
            1 => Ok(Content::Deleted(self.number(MAX_CLOCK)?)),
            // Bytes, and an embedded value written as JSON.
            3 | 5 => {
                self.text()?;
                Ok(Content::One)
            }
            // A text.
            4 => Ok(Content::Letters(self.text()?)),
            // Formatting: the name and the value written as JSON. A mark name with a
            // control character or line terminator is refused outright so server and
            // editor regexes never split `name--hash` differently.
            6 => {
                let name = self.text()?;
                if has_forbidden_mark_char(name) {
                    return Err(Refusal::Member);
                }
                self.text()?;
                Ok(Content::One)
            }
            // A shared type; an XML element has its name. An XML hook (5), which the
            // library writes without the name that the editors' library reads after
            // it, and a type of no kind (15), which the editors' library has not, would
            // leave a document no browser can open.
            7 => match self.byte()? {
                3 => {
                    self.text()?;
                    Ok(Content::Type)
                }
                0..=2 | 4 | 6 => Ok(Content::Type),
                _ => Err(Refusal::Unknown),
            },
            // Values.
            8 => {
                let count = self.count()?;
                for _ in 0..count {
                    self.value()?;
                }
                Ok(Content::Values(count))
            }
            // Texts of JSON (2), a kind of content of older versions of the encoding
            // that no editor writes: the library reads one text more than the number
            // before them says and writes as many as it says, so that a document that
            // took them could not be read again. A subdocument (9), and what version 1
            // of the encoding does not have.
            _ => Err(Refusal::Unknown),
        }
    }

    /// A whole number of a value: the sign and six bits, then seven bits a byte.
    ///
    /// One past 53 bits is refused. JavaScript does not keep it, and the library, which
    /// reads it, writes it back as a float where a float holds it exactly and otherwise
    /// as a number of 64 bits, which this walk refuses: a document that took it could
    /// not be read again. Every whole number up to 53 bits is written back in a form
    /// this walk reads. Nine bytes hold 62
    /// bits; the library reads more, and a tenth could spell the one number that has
    /// no negative, which it negates, so the number is refused by its length as well.
    fn whole_number(&mut self) -> Result<(), Refusal> {
        const MAX_BYTES: u32 = 9;
        let first = self.byte()?;
        let mut magnitude = u64::from(first & 0x3f);
        let mut more = first & 0x80 != 0;
        let mut shift = 6;
        for _ in 1..MAX_BYTES {
            if !more {
                break;
            }
            let byte = self.byte()?;
            magnitude |= u64::from(byte & 0x7f) << shift;
            more = byte & 0x80 != 0;
            shift += 7;
        }
        if more || magnitude > MAX_SAFE_WHOLE {
            return Err(Refusal::Number);
        }
        Ok(())
    }

    /// One value, with all it holds, read without a call a level.
    fn value(&mut self) -> Result<(), Refusal> {
        let mut open: Vec<Open> = Vec::new();
        loop {
            match self.byte()? {
                // Undefined, null, false and true.
                120 | 121 | 126 | 127 => {}
                125 => self.whole_number()?,
                124 => self.skip(4)?,
                123 => self.skip(8)?,
                // Bytes and a text.
                116 | 119 => {
                    self.text()?;
                }
                tag @ (117 | 118) => {
                    if open.len() >= MAX_VALUE_DEPTH {
                        return Err(Refusal::TooDeep);
                    }
                    let left = self.count()?;
                    open.push(Open {
                        left,
                        map: tag == 118,
                    });
                }
                // A whole number of 64 bits (122), which JavaScript reads as another
                // kind of number than the library and no editor writes, or no value.
                _ => return Err(Refusal::Unknown),
            }
            // What was read ends every list it was the last entry of; the next entry
            // of the innermost list that has one begins.
            loop {
                let Some(innermost) = open.last_mut() else {
                    return Ok(());
                };
                if innermost.left == 0 {
                    open.pop();
                    continue;
                }
                innermost.left -= 1;
                if innermost.map {
                    self.text()?;
                }
                break;
            }
        }
    }
}

/// Whether a formatting mark key contains invalid UTF-8, a control character, or a
/// Unicode line terminator (`U+2028`, `U+2029`) that JavaScript `.` does not match.
fn has_forbidden_mark_char(bytes: &[u8]) -> bool {
    let Ok(text) = str::from_utf8(bytes) else {
        return true;
    };
    text.chars()
        .any(|ch| ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}'))
}
