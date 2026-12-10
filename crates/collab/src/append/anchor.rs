//! The mark of an inline comment's anchor, which the server writes for who may comment on
//! a body but not write in it, whose editor sends nothing into the document. The range
//! they chose comes as two relative positions of the Y library
//! (`Y.encodeRelativePosition`, version 1), so that what others typed meanwhile moves it
//! with the text. It is formatted with the thread's `inlineComment` mark where no other
//! thread's mark is, by a client the document has not seen ([`super::fresh_client`]); the
//! editors take the update as another editor's.

use std::collections::HashMap;
use std::sync::Arc;

use fvoci_model::inline_comment::INLINE_COMMENT_ANCHOR_MAX_CHARS;
use yrs::branch::BranchPtr;
use yrs::types::Attrs;
use yrs::types::text::YChange;
use yrs::updates::decoder::Decode as _;
use yrs::{
    Any, Out, ReadTxn, StickyIndex, Text as _, Transact as _, Update, XmlFragment as _,
    XmlFragmentRef, XmlOut, XmlTextRef,
};

use super::fresh_client;
use crate::FIELD;
use crate::build::doc_of_client;
use crate::doc::BodyDoc;
use crate::update::UpdateError;

/// The mark of an inline comment, as the editor's binding names it: it excludes itself,
/// so its name is not hashed.
const MARK: &str = "inlineComment";

/// A stretch of one text to mark: where it starts and how long it is, in the document's
/// units (UTF-16).
struct Stretch {
    text: XmlTextRef,
    index: u32,
    len: u32,
}

impl BodyDoc {
    /// The update, version 1, that marks the text from `start` to `end` in the document of
    /// `state` (a whole document, version 1, as [`BodyDoc::state`] gives it) with the
    /// `inlineComment` mark of the thread `thread_id`, where no thread's mark is. `None`
    /// where it would mark nothing: a position that does not read or is in no text of the
    /// document, an end before the start, text that is not what `quote` says (some of it
    /// may have been deleted since; none added), or text that is all other threads'. The
    /// document is not changed.
    ///
    /// # Errors
    ///
    /// Returns [`UpdateError::Unreadable`] if `state` does not read as a document.
    pub fn anchor_update(
        state: &[u8],
        start: &[u8],
        end: &[u8],
        thread_id: &str,
        quote: &str,
    ) -> Result<Option<Vec<u8>>, UpdateError> {
        let (Ok(start), Ok(end)) = (StickyIndex::decode_v1(start), StickyIndex::decode_v1(end))
        else {
            return Ok(None);
        };
        let update =
            Update::decode_v1(state).map_err(|error| UpdateError::Unreadable(error.to_string()))?;
        let seen = update.state_vector();
        let scratch = doc_of_client(Some(fresh_client(&seen)));
        if state != Update::EMPTY_V1 {
            scratch
                .transact_mut()
                .apply_update(update)
                .map_err(|error| UpdateError::Unreadable(error.to_string()))?;
        }
        let root = scratch.get_or_insert_xml_fragment(FIELD);
        let stretches = {
            let txn = scratch.transact();
            match between(&txn, &root, &start, &end) {
                Some((said, stretches)) if says(&said, quote) => stretches,
                _ => return Ok(None),
            }
        };
        if stretches.is_empty() {
            return Ok(None);
        }
        let thread = HashMap::from([("threadId".to_owned(), Any::String(Arc::from(thread_id)))]);
        let mark = Any::Map(Arc::new(thread));
        {
            let mut txn = scratch.transact_mut();
            for stretch in stretches {
                let formatting = Attrs::from([(Arc::from(MARK), mark.clone())]);
                stretch
                    .text
                    .format(&mut txn, stretch.index, stretch.len, formatting);
            }
        }
        Ok(Some(scratch.transact().encode_diff_v1(&seen)))
    }
}

/// The letters from `start` to `end`, a space after each text, and the stretches of them
/// no thread's mark is on. `None` where a position is in no text of the document, the end
/// is not after the start, or either falls inside a letter of two units.
fn between<T: ReadTxn>(
    txn: &T,
    root: &XmlFragmentRef,
    start: &StickyIndex,
    end: &StickyIndex,
) -> Option<(String, Vec<Stretch>)> {
    let (start, end) = (start.get_offset(txn)?, end.get_offset(txn)?);
    let texts: Vec<(BranchPtr, XmlTextRef)> = root
        .successors(txn)
        .filter_map(|node| {
            let at = node.as_ptr();
            match node {
                XmlOut::Text(text) => Some((at, text)),
                XmlOut::Element(_) | XmlOut::Fragment(_) => None,
            }
        })
        .collect();
    let place = |branch: &BranchPtr| texts.iter().position(|(at, _)| at == branch);
    let (first, last) = (place(&start.branch)?, place(&end.branch)?);
    if (first, start.index) >= (last, end.index) {
        return None;
    }
    let mut said = String::new();
    let mut stretches = Vec::new();
    for (at, (_, text)) in texts.iter().enumerate().take(last + 1).skip(first) {
        let from = if at == first { start.index } else { 0 };
        let to = if at == last { end.index } else { u32::MAX };
        let mut index = 0_u32;
        for run in text.diff(txn, YChange::identity) {
            let Out::Any(Any::String(letters)) = &run.insert else {
                // An embed counts one, and says nothing.
                index = index.saturating_add(1);
                continue;
            };
            let units: Vec<u16> = letters.encode_utf16().collect();
            let len = u32::try_from(units.len()).unwrap_or(u32::MAX);
            let (low, high) = (index.max(from), index.saturating_add(len).min(to));
            if low < high {
                let (skip, upto) = (unit_at(low - index), unit_at(high - index));
                // A crafted end between the two units of one letter would split it, and
                // every editor would show it broken.
                if splits_a_letter(&units, skip) || splits_a_letter(&units, upto) {
                    return None;
                }
                let said_here = units.get(skip..upto).unwrap_or_default();
                said.push_str(&String::from_utf16_lossy(said_here));
                let marked = run.attributes.as_ref().is_some_and(|formatting| {
                    formatting.iter().any(|(name, value)| {
                        name.starts_with(MARK) && !matches!(value, Any::Null | Any::Undefined)
                    })
                });
                if !marked {
                    let len = high - low;
                    stretches.push(Stretch {
                        text: text.clone(),
                        index: low,
                        len,
                    });
                }
            }
            index = index.saturating_add(len);
        }
        said.push(' ');
    }
    Some((said, stretches))
}

/// The place of a unit in a run, as an index; past the end where `u32` does not fit.
fn unit_at(index: u32) -> usize {
    usize::try_from(index).unwrap_or(usize::MAX)
}

/// Whether `at` falls between a high and a low surrogate of `units`: inside one letter.
fn splits_a_letter(units: &[u16], at: usize) -> bool {
    let low = |unit: &u16| (0xDC00..0xE000).contains(unit);
    let high = |unit: &u16| (0xD800..0xDC00).contains(unit);
    at.checked_sub(1)
        .and_then(|before| units.get(before))
        .is_some_and(high)
        && units.get(at).is_some_and(low)
}

/// Whether the text of a range says what its quote does, but for what was deleted from it
/// since: there are letters, and its letters but spaces are the quote's, in their order.
/// A quote cut at its longest (the editor keeps the first letters) says the start only.
fn says(said: &str, quote: &str) -> bool {
    let cut = quote.chars().count() >= INLINE_COMMENT_ANCHOR_MAX_CHARS;
    let quoted: Vec<char> = quote.chars().filter(|ch| !ch.is_whitespace()).collect();
    let mut next = 0;
    let mut any = false;
    for letter in said.chars().filter(|ch| !ch.is_whitespace()) {
        match quoted[next..].iter().position(|&ch| ch == letter) {
            Some(found) => next += found + 1,
            // Past the whole of a cut quote is what it does not say.
            None => return cut && any && next == quoted.len(),
        }
        any = true;
    }
    any
}
