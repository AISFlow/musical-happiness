//! One bibliographic record as a parser read it, before it is cleaned, bounded and keyed
//! into a [`ParsedBibEntry`].

use super::super::identifiers::Doi;
use super::super::{deterministic_citekey, deterministic_item_key};
use super::{
    BibliographyParseError, CitekeyOrigin, MAX_BIBLIOGRAPHY_ENTRIES, ParsedBibEntry, clean_text,
    extract_year, parse_single_author,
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
        let year = self.year.filter(|y| (0..=9999).contains(y));
        let own = self
            .citekey
            .map(|k| clean_text(&k, LIBRARY_KEY_MAX_CHARS))
            .filter(|k| !k.is_empty());
        let (citekey, citekey_origin) = if let Some(key) = own {
            (key, CitekeyOrigin::Source)
        } else {
            let fallback = format!("entry{}", index + 1);
            let key = deterministic_citekey(authors.as_deref(), year, title.as_deref(), &fallback);
            (key, CitekeyOrigin::Generated)
        };
        // The work's identity: two works may generate one citekey, never one seed.
        let seed = match (&doi, citekey_origin) {
            (Some(doi), _) => format!("doi:{}", doi.to_ascii_lowercase()),
            (None, CitekeyOrigin::Source) => format!("citekey:{}", citekey.to_ascii_lowercase()),
            (None, CitekeyOrigin::Generated) => {
                work_seed(title.as_deref(), year, authors.as_deref())
            }
        };
        Some(ParsedBibEntry {
            item_key: deterministic_item_key(&seed),
            title,
            authors,
            year,
            doi,
            venue,
            citekey: Some(citekey),
            citekey_origin,
        })
    }
}

/// The identity of a work that has neither a DOI nor a citekey of its source's: its
/// title, year and first author, each folded to lower case with its punctuation and
/// runs of space read as one space, so that the same work written twice has one.
fn work_seed(title: Option<&str>, year: Option<i32>, authors: Option<&[LibraryAuthor]>) -> String {
    let first = authors
        .and_then(|list| list.first())
        .and_then(|author| author.family.as_deref().or(author.literal.as_deref()));
    let year = year.map_or_default(|y| y.to_string());
    format!(
        "work:{}\u{1f}{year}\u{1f}{}",
        folded(title.unwrap_or_default()),
        folded(first.unwrap_or_default())
    )
}

/// `text` in lower case, its words (runs of letters and digits) joined by one space.
fn folded(text: &str) -> String {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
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
    use crate::paper::{BibliographyFormat, parse_bibliography};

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

    /// Two works by one author in one year whose titles begin with one word, with no DOI
    /// and no key of their source's: one generated citekey, `lecun2015deep`.
    const RIS: &str = "TY  - JOUR\nAU  - LeCun, Yann\nTI  - Deep learning\nPY  - 2015\nER  -\n\
                       TY  - JOUR\nAU  - LeCun, Yann\nTI  - Deep networks revisited\nPY  - 2015\nER  -\n";
    const ENW: &str = "%0 Journal Article\n%A LeCun, Yann\n%T Deep learning\n%D 2015\n\n\
                       %0 Journal Article\n%A LeCun, Yann\n%T Deep networks revisited\n%D 2015\n";

    #[test]
    fn works_whose_generated_citekeys_meet_keep_item_keys_of_their_own() {
        for (format, text) in [
            (BibliographyFormat::Ris, RIS),
            (BibliographyFormat::Enw, ENW),
        ] {
            let parsed = parse_bibliography(text.as_bytes(), Some(format)).expect("two works");
            assert_eq!(parsed.len(), 2, "{format:?}");
            assert_eq!(
                parsed[0].citekey.as_deref(),
                Some("lecun2015deep"),
                "{format:?}"
            );
            assert_eq!(parsed[0].citekey, parsed[1].citekey, "{format:?}: one key");
            assert!(
                parsed
                    .iter()
                    .all(|e| e.citekey_origin == CitekeyOrigin::Generated
                        && e.source_citekey().is_none()),
                "{format:?}: a generated key is no identity"
            );
            assert_ne!(
                parsed[0].item_key, parsed[1].item_key,
                "{format:?}: two works, two items"
            );
        }
    }

    #[test]
    fn one_work_written_twice_is_one_item_and_a_key_its_source_names_is_its_identity() {
        let written = |title: &str, author: &str| {
            let ris = format!("TY  - JOUR\nAU  - {author}\nTI  - {title}\nPY  - 2015\nER  -\n");
            parse_bibliography(ris.as_bytes(), Some(BibliographyFormat::Ris))
                .expect("a work")
                .remove(0)
        };
        let once = written("Deep learning.", "LeCun, Yann");
        let again = written("Deep  Learning", "LECUN, Y.");
        assert_eq!(
            once.item_key, again.item_key,
            "case, spacing and stops aside"
        );
        let named = "TY  - JOUR\nID  - lecun-dl\nAU  - LeCun, Yann\nTI  - Deep learning\nER  -\n";
        let named = parse_bibliography(named.as_bytes(), Some(BibliographyFormat::Ris))
            .expect("a named work")
            .remove(0);
        assert_eq!(named.citekey_origin, CitekeyOrigin::Source);
        assert_eq!(named.source_citekey(), Some("lecun-dl"));
    }
}
