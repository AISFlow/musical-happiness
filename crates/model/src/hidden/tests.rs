use super::*;

/// `Default_Ignorable_Code_Point` of Unicode 16.0.0 (`DerivedCoreProperties.txt`), as
/// `ucd-generate property-bool ucd-16.0.0 --chars` writes it in `regex-syntax` 0.8.12
/// (`src/unicode_tables/property_bool.rs`), copied from there.
const DEFAULT_IGNORABLE: [(char, char); 17] = [
    ('\u{ad}', '\u{ad}'),
    ('\u{34f}', '\u{34f}'),
    ('\u{61c}', '\u{61c}'),
    ('\u{115f}', '\u{1160}'),
    ('\u{17b4}', '\u{17b5}'),
    ('\u{180b}', '\u{180f}'),
    ('\u{200b}', '\u{200f}'),
    ('\u{202a}', '\u{202e}'),
    ('\u{2060}', '\u{206f}'),
    ('\u{3164}', '\u{3164}'),
    ('\u{fe00}', '\u{fe0f}'),
    ('\u{feff}', '\u{feff}'),
    ('\u{ffa0}', '\u{ffa0}'),
    ('\u{fff0}', '\u{fff8}'),
    ('\u{1bca0}', '\u{1bca3}'),
    ('\u{1d173}', '\u{1d17a}'),
    ('\u{e0000}', '\u{e0fff}'),
];

/// The ignorables a name may hold: the variation selectors (a VS16 heart, the variants
/// of a CJK ideograph), the Mongolian free variation selectors and the Khmer inherent
/// vowels, with which real names are written.
const WRITTEN_WITH: [(char, char); 5] = [
    ('\u{17b4}', '\u{17b5}'),
    ('\u{180b}', '\u{180d}'),
    ('\u{180f}', '\u{180f}'),
    ('\u{fe00}', '\u{fe0f}'),
    ('\u{e0100}', '\u{e01ef}'),
];

fn in_any(ranges: &[(char, char)], c: char) -> bool {
    ranges
        .iter()
        .any(|&(first, last)| (first..=last).contains(&c))
}

fn characters(ranges: &[(char, char)]) -> impl Iterator<Item = char> + '_ {
    ranges.iter().flat_map(|&(first, last)| first..=last)
}

/// Every ignorable is refused but those names are written with, so that the set cannot
/// drift from Unicode's: a file's name and a line of another's text refuse the tags
/// too, and a person's name takes them (the flag of a region).
#[test]
fn every_default_ignorable_but_what_names_are_written_with_is_hidden() {
    let mut walked = 0;
    for c in characters(&DEFAULT_IGNORABLE) {
        walked += 1;
        let code = u32::from(c);
        if in_any(&WRITTEN_WITH, c) {
            assert!(!is_invisible_or_control(c), "U+{code:04X} is written with");
            continue;
        }
        assert!(is_invisible_or_control(c), "U+{code:04X}");
        assert_eq!(is_hidden_in_name(c), !TAGS.contains(&c), "U+{code:04X}");
    }
    assert_eq!(walked, 4174, "the code points of the list");
}

/// What the set holds besides the ignorables: the blank Braille pattern, the line and
/// paragraph separators and the interlinear annotation marks, which show nothing or break
/// a line.
#[test]
fn what_is_hidden_beside_the_ignorables_shows_nothing() {
    let beside: Vec<char> = INVISIBLE
        .iter()
        .flat_map(Clone::clone)
        .filter(|&c| !in_any(&DEFAULT_IGNORABLE, c))
        .collect();
    assert_eq!(
        beside,
        [
            '\u{2800}', '\u{2028}', '\u{2029}', '\u{FFF9}', '\u{FFFA}', '\u{FFFB}'
        ]
    );
}
