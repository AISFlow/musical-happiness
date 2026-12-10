//! Bounded EndNote tagged (`.enw`, "refer") bibliography parser: a record begins at its
//! `%0` reference type, each line after is `%<tag> <value>`, and a blank line or the
//! next `%0` ends it.

use super::{
    BibRecord, BibliographyParseError, MAX_BIBLIOGRAPHY_ENTRIES, ParsedBibEntry, extract_year,
    parse_single_author,
};
use crate::dav::library_item::LIBRARY_MAX_AUTHORS;

/// Whether `line` is an EndNote tagged line (`%0 Journal Article`, `%T Title`).
pub(super) fn is_enw_line(line: &str) -> bool {
    let bytes = line.as_bytes();
    bytes.len() >= 3
        && bytes[0] == b'%'
        && (bytes[1].is_ascii_alphanumeric() || matches!(bytes[1], b'@' | b'!' | b'#' | b'$'))
        && bytes[2] == b' '
}

pub(super) fn parse_enw(text: &str) -> Result<Vec<ParsedBibEntry>, BibliographyParseError> {
    let mut out = Vec::new();
    let mut current: Option<BibRecord> = None;
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.trim().is_empty() {
            finish(&mut current, &mut out);
            if out.len() > MAX_BIBLIOGRAPHY_ENTRIES {
                return Err(BibliographyParseError::TooManyEntries);
            }
            continue;
        }
        if !is_enw_line(line) {
            continue;
        }
        let tag = line.as_bytes()[1];
        let value = line[3..].trim();
        if tag == b'0' {
            finish(&mut current, &mut out);
            if out.len() >= MAX_BIBLIOGRAPHY_ENTRIES {
                return Err(BibliographyParseError::TooManyEntries);
            }
            current = Some(BibRecord::default());
            continue;
        }
        let record = current.get_or_insert_with(BibRecord::default);
        apply_enw_field(record, tag, value);
    }
    finish(&mut current, &mut out);
    if out.len() > MAX_BIBLIOGRAPHY_ENTRIES {
        return Err(BibliographyParseError::TooManyEntries);
    }
    Ok(out)
}

fn finish(current: &mut Option<BibRecord>, out: &mut Vec<ParsedBibEntry>) {
    if let Some(record) = current.take()
        && let Some(parsed) = record.into_parsed(out.len())
    {
        out.push(parsed);
    }
}

fn apply_enw_field(record: &mut BibRecord, tag: u8, value: &str) {
    if value.is_empty() {
        return;
    }
    let set = |slot: &mut Option<String>| {
        if slot.is_none() {
            *slot = Some(value.to_owned());
        }
    };
    match tag {
        b'T' => set(&mut record.title),
        b'A' => {
            if record.authors.len() < LIBRARY_MAX_AUTHORS
                && let Some(author) = parse_single_author(value)
            {
                record.authors.push(author);
            }
        }
        b'D' if record.year.is_none() => record.year = extract_year(value),
        b'J' | b'B' | b'I' => set(&mut record.venue),
        b'V' => set(&mut record.volume),
        b'N' => set(&mut record.issue),
        b'P' => set(&mut record.pages),
        b'R' => set(&mut record.doi),
        b'F' => set(&mut record.citekey),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use super::super::{BibliographyFormat, parse_bibliography};
    use super::*;

    const ENW: &str = "%0 Journal Article\n%A LeCun, Yann\n%A Bengio, Yoshua\n%T Deep learning\n%J Nature\n%V 521\n%N 7553\n%P 436-444\n%D 2015\n%R 10.1038/nature14539\n%X An abstract the library has no field for.\n%K neural networks\n\n%0 Book\n%A 김철수\n%T 한국어 정보 검색\n%I 한빛\n%D 2024\n";

    #[test]
    fn reads_enw_records_by_tag_and_detects_the_format() {
        let parsed = parse_bibliography(ENW.as_bytes(), None).expect("auto-detected .enw");
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].title.as_deref(), Some("Deep learning"));
        assert_eq!(parsed[0].authors.as_ref().map(Vec::len), Some(2));
        assert_eq!(parsed[0].year, Some(2015));
        assert_eq!(parsed[0].doi.as_deref(), Some("10.1038/nature14539"));
        assert_eq!(
            parsed[0].venue.as_deref(),
            Some("Nature, 521(7553), 436-444")
        );
        assert_eq!(parsed[1].title.as_deref(), Some("한국어 정보 검색"));
        assert_eq!(parsed[1].venue.as_deref(), Some("한빛"));
    }

    #[test]
    fn a_percent_comment_above_bibtex_is_not_taken_for_endnote() {
        let bib = "%A list kept by hand\n@article{lecun2015,\n  title = {Deep learning},\n  year = {2015}\n}\n";
        assert_eq!(
            super::super::detect_bibliography_format(bib),
            BibliographyFormat::BibTex
        );
        let tags_only = "%T Deep learning\n%D 2015\n";
        assert_eq!(
            super::super::detect_bibliography_format(tags_only),
            BibliographyFormat::Enw
        );
        assert_eq!(
            super::super::detect_bibliography_format(ENW),
            BibliographyFormat::Enw
        );
    }

    #[test]
    fn enw_records_past_the_cap_are_refused() {
        let mut huge = String::new();
        for i in 0..=MAX_BIBLIOGRAPHY_ENTRIES {
            let _ = writeln!(huge, "%0 Journal Article\n%T T{i}\n");
        }
        assert_eq!(
            parse_bibliography(huge.as_bytes(), Some(BibliographyFormat::Enw)),
            Err(BibliographyParseError::TooManyEntries)
        );
    }
}
