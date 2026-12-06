//! The characters that show nothing, break a line or turn the text around: what a name a
//! person has, a file's name and a line another's text is put into refuse.

use std::ops::RangeInclusive;

/// Characters that a display name refuses beside the control characters: those that
/// show nothing (the Hangul fillers and the blank Braille pattern among them, which are
/// letters or symbols), break a line or turn the direction of the text around, with which
/// a name could look empty, or like another. Every `Default_Ignorable_Code_Point` is one,
/// but the variation selectors, the Mongolian free variation selectors and the Khmer
/// inherent vowels, which real names are written with, and the tag characters ([`TAGS`]).
const INVISIBLE: [RangeInclusive<char>; 17] = [
    '\u{00AD}'..='\u{00AD}',
    '\u{034F}'..='\u{034F}',
    '\u{061C}'..='\u{061C}',
    '\u{115F}'..='\u{1160}',
    '\u{180E}'..='\u{180E}',
    '\u{2800}'..='\u{2800}',
    '\u{3164}'..='\u{3164}',
    '\u{FFA0}'..='\u{FFA0}',
    '\u{200B}'..='\u{200F}',
    '\u{2028}'..='\u{202E}',
    '\u{2060}'..='\u{206F}',
    '\u{FEFF}'..='\u{FEFF}',
    '\u{FFF0}'..='\u{FFFB}',
    '\u{1BCA0}'..='\u{1BCA3}',
    '\u{1D173}'..='\u{1D17A}',
    // What is left of the tag block unassigned, beside the tags and the selectors.
    '\u{E0080}'..='\u{E00FF}',
    '\u{E01F0}'..='\u{E0FFF}',
];

/// The tag characters: invisible, and made to carry text unseen (the flags of
/// subdivisions are written with them, in emoji).
const TAGS: RangeInclusive<char> = '\u{E0000}'..='\u{E007F}';

/// Whether `c` is refused in a name a person has: a control character, or one of the
/// [`INVISIBLE`] ones. The tag characters are not (a name may hold the flag of a region),
/// as the web app's check of the same name has it.
pub(crate) fn is_hidden_in_name(c: char) -> bool {
    c.is_control() || INVISIBLE.iter().any(|range| range.contains(&c))
}

/// Whether `c` has no place in a line that another's text is put into (the subject of a
/// message, say): a control character, anything a display name refuses (the zero-width
/// and bidirectional marks, the Hangul fillers, the blank Braille pattern, the soft
/// hyphen and the like), and the tag characters, with which text can be hidden from who
/// reads the line.
#[must_use]
pub fn is_invisible_or_control(c: char) -> bool {
    is_hidden_in_name(c) || TAGS.contains(&c)
}

#[cfg(test)]
mod tests;
