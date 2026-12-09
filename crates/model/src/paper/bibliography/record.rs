//! One bibliographic record as a parser read it, before it is cleaned, bounded and keyed
//! into a [`ParsedBibEntry`].

use super::super::identifiers::Doi;
use super::super::{deterministic_citekey, deterministic_item_key};
use super::{
    BibliographyParseError, MAX_BIBLIOGRAPHY_ENTRIES, ParsedBibEntry, clean_text, extract_year,
    parse_single_author,
};
use crate::dav::library_item::{
    LIBRARY_KEY_MAX_CHARS, LIBRARY_MAX_AUTHORS, LIBRARY_TITLE_MAX_CHARS, LIBRARY_VENUE_MAX_CHARS,
    LibraryAuthor,
};

/// The most characters kept of a volume, an issue or a page range.
const PART_MAX_CHARS: usize = 32;

/// A bibliographic record as written in its source, every field still raw.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BibRecord {
    /// The record's own citation key, if it has one.
    pub citekey: Option<String>,
    /// The title.
    pub title: Option<String>,
    /// The authors, in order.
    pub authors: Vec<LibraryAuthor>,
    /// The year of publication.
    pub year: Option<i32>,
    /// The DOI, in any of the forms [`Doi::parse`] reads.
    pub doi: Option<String>,
    /// The journal, proceedings or publisher.
    pub venue: Option<String>,
    /// The volume of the journal.
    pub volume: Option<String>,
    /// The issue (number) of the volume.
    pub issue: Option<String>,
    /// The page range.
    pub pages: Option<String>,
}

impl BibRecord {
    /// The record cleaned, bounded and keyed (the `index`-th of its file, for a citekey
    /// of last resort), or `None` when it names neither a title, a DOI nor a citekey.
    pub(super) fn into_parsed(self, index: usize) -> Option<ParsedBibEntry> {
        let title = self
            .title
            .map(|t| clean_text(&t, LIBRARY_TITLE_MAX_CHARS))
            .filter(|t| !t.is_empty());
        let doi = self
            .doi
            .and_then(|d| Doi::parse(&d).ok().map(|p| p.as_str().to_owned()));
        let venue = venue_with_parts(
            self.venue.as_deref(),
            self.volume.as_deref(),
            self.issue.as_deref(),
            self.pages.as_deref(),
        );
        let authors = if self.authors.is_empty() {
            None
        } else {
            Some(self.authors.into_iter().take(LIBRARY_MAX_AUTHORS).collect())
        };
        if title.is_none() && doi.is_none() && self.citekey.is_none() {
            return None;
        }
        let fallback = format!("entry{}", index + 1);
        let citekey = self
            .citekey
            .map(|k| clean_text(&k, LIBRARY_KEY_MAX_CHARS))
            .filter(|k| !k.is_empty())
            .unwrap_or_else(|| {
                deterministic_citekey(authors.as_deref(), self.year, title.as_deref(), &fallback)
            });
        let seed = doi.as_deref().map_or_else(
            || format!("citekey:{}", citekey.to_ascii_lowercase()),
            |d| format!("doi:{}", d.to_ascii_lowercase()),
        );
        Some(ParsedBibEntry {
            item_key: deterministic_item_key(&seed),
            title,
            authors,
            year: self.year.filter(|y| (0..=9999).contains(y)),
            doi,
            venue,
            citekey: Some(citekey),
        })
    }
}

/// The venue as a citation writes it with its volume, issue and pages
/// (`Nature, 12(3), 45-67`), each part cleaned and bounded; without a venue, none.
fn venue_with_parts(
    venue: Option<&str>,
    volume: Option<&str>,
    issue: Option<&str>,
    pages: Option<&str>,
) -> Option<String> {
    let venue = clean_text(venue?, LIBRARY_VENUE_MAX_CHARS);
    if venue.is_empty() {
        return None;
    }
    let part = |raw: Option<&str>| {
        raw.map(|text| clean_text(text, PART_MAX_CHARS))
            .filter(|text| !text.is_empty())
    };
    let mut parts = vec![venue];
    match (part(volume), part(issue)) {
        (Some(volume), Some(issue)) => parts.push(format!("{volume}({issue})")),
        (Some(volume), None) => parts.push(volume),
        (None, Some(issue)) => parts.push(format!("({issue})")),
        (None, None) => {}
    }
    parts.extend(part(pages));
    Some(clean_text(&parts.join(", "), LIBRARY_VENUE_MAX_CHARS))
}

/// The entries of `records`, in order: those naming neither a title, a DOI nor a citekey
/// left out.
///
/// # Errors
///
/// [`BibliographyParseError::TooManyEntries`] past [`MAX_BIBLIOGRAPHY_ENTRIES`] records,
/// and [`BibliographyParseError::Empty`] when no record is kept.
pub fn bib_entries(
    records: impl IntoIterator<Item = BibRecord>,
) -> Result<Vec<ParsedBibEntry>, BibliographyParseError> {
    let mut out = Vec::new();
    for (index, record) in records.into_iter().enumerate() {
        if index >= MAX_BIBLIOGRAPHY_ENTRIES {
            return Err(BibliographyParseError::TooManyEntries);
        }
        if let Some(entry) = record.into_parsed(out.len()) {
            out.push(entry);
        }
    }
    if out.is_empty() {
        return Err(BibliographyParseError::Empty);
    }
    Ok(out)
}

/// An author as a bibliography names one: `Family, Given`, `Given Family`, or one name
/// kept whole.
#[must_use]
pub fn parse_author_name(name: &str) -> Option<LibraryAuthor> {
    parse_single_author(name)
}

/// The first year (1000 to 2999) written in `value`.
#[must_use]
pub fn year_in(value: &str) -> Option<i32> {
    extract_year(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_issue_and_pages_are_written_into_the_venue_as_a_citation_has_them() {
        let record = BibRecord {
            title: Some("Deep learning".into()),
            venue: Some("Nature".into()),
            volume: Some("521".into()),
            issue: Some("7553".into()),
            pages: Some("436-444".into()),
            ..BibRecord::default()
        };
        let entry = record.into_parsed(0).expect("a titled record");
        assert_eq!(entry.venue.as_deref(), Some("Nature, 521(7553), 436-444"));
        let bare = BibRecord {
            title: Some("t".into()),
            volume: Some("3".into()),
            ..BibRecord::default()
        };
        assert_eq!(bare.into_parsed(0).and_then(|e| e.venue), None);
    }

    #[test]
    fn records_past_the_cap_are_refused_and_untitled_ones_left_out() {
        let titled = |i: usize| BibRecord {
            title: Some(format!("T{i}")),
            ..BibRecord::default()
        };
        let many = (0..=MAX_BIBLIOGRAPHY_ENTRIES).map(titled);
        assert_eq!(
            bib_entries(many),
            Err(BibliographyParseError::TooManyEntries)
        );
        let kept = bib_entries([titled(1), BibRecord::default(), titled(2)]).expect("two kept");
        assert_eq!(kept.len(), 2);
        assert_eq!(
            bib_entries([BibRecord::default()]),
            Err(BibliographyParseError::Empty)
        );
    }
}
