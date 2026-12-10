//! Writing library items as BibTeX (`.bib`) and RIS (`.ris`), for LaTeX, Overleaf and
//! reference managers.
//!
//! Every value is NFC, its control characters and line breaks read as spaces. In BibTeX
//! a text value has each of LaTeX's special characters escaped, so that nothing in it
//! reads as a command, and a brace as a command of its own (`\textbraceleft{}`): BibTeX
//! counts every brace of a value, a `\}` too, to find where the value ends, so only braces
//! the writer pairs ever reach it; a DOI, which styles print verbatim,
//! loses whatever of `{ } \ % #` and spaces it has. A key is a [`Citekey`], whose
//! characters neither format reads as anything but a key. In RIS a value is one line, so
//! it can never begin a tag of its own.

use std::fmt::Write as _;

use unicode_normalization::UnicodeNormalization as _;

use super::citekey::Citekey;
use crate::dav::library_item::{LibraryAuthor, LibraryItem};

/// The most characters of one exported value: far past any title, and short of a field
/// that would hold a whole text.
const MAX_VALUE_CHARS: usize = 2_000;

/// An item as it is exported: its key and its fields.
#[derive(Debug, Clone, Copy)]
pub struct ExportEntry<'a> {
    /// The key it is cited by.
    pub key: &'a Citekey,
    /// Its fields.
    pub item: &'a LibraryItem,
}

/// `entries` as a BibTeX file: `@article` for an item with a venue, `@misc` for one
/// without, each with its authors, title, venue, year and DOI.
#[must_use]
pub fn write_bibtex(entries: &[ExportEntry<'_>]) -> String {
    let mut out = String::new();
    for entry in entries {
        let item = entry.item;
        let venue = item
            .venue
            .as_deref()
            .map(one_line)
            .filter(|v| !v.is_empty());
        let kind = if venue.is_some() { "article" } else { "misc" };
        let _ = writeln!(out, "@{kind}{{{},", entry.key);
        if let Some(authors) = item.authors.as_deref().filter(|list| !list.is_empty()) {
            let names: Vec<String> = authors.iter().filter_map(bibtex_name).collect();
            if !names.is_empty() {
                field(&mut out, "author", &names.join(" and "));
            }
        }
        if let Some(title) = item
            .title
            .as_deref()
            .map(one_line)
            .filter(|t| !t.is_empty())
        {
            field(&mut out, "title", &latex(&title));
        }
        if let Some(venue) = venue {
            field(&mut out, "journal", &latex(&venue));
        }
        if let Some(year) = item.year.filter(|y| (0..=9999).contains(y)) {
            field(&mut out, "year", &year.to_string());
        }
        if let Some(doi) = item.doi.as_deref().map(verbatim).filter(|d| !d.is_empty()) {
            field(&mut out, "doi", &doi);
        }
        out.push_str("}\n\n");
    }
    out
}

/// `entries` as an RIS file, each record's lines ended by CR LF as RIS is written.
#[must_use]
pub fn write_ris(entries: &[ExportEntry<'_>]) -> String {
    let mut out = String::new();
    for entry in entries {
        let item = entry.item;
        let venue = item
            .venue
            .as_deref()
            .map(one_line)
            .filter(|v| !v.is_empty());
        tag(&mut out, "TY", if venue.is_some() { "JOUR" } else { "GEN" });
        for author in item.authors.as_deref().unwrap_or_default() {
            if let Some(name) = ris_name(author) {
                tag(&mut out, "AU", &name);
            }
        }
        if let Some(title) = item
            .title
            .as_deref()
            .map(one_line)
            .filter(|t| !t.is_empty())
        {
            tag(&mut out, "TI", &title);
        }
        if let Some(venue) = venue {
            tag(&mut out, "T2", &venue);
        }
        if let Some(year) = item.year.filter(|y| (0..=9999).contains(y)) {
            tag(&mut out, "PY", &year.to_string());
        }
        if let Some(doi) = item.doi.as_deref().map(one_line).filter(|d| !d.is_empty()) {
            tag(&mut out, "DO", &doi);
        }
        tag(&mut out, "ID", entry.key.as_str());
        out.push_str("ER  - \r\n\r\n");
    }
    out
}

/// `text` with LaTeX's special characters escaped: each brace written as a command whose
/// own braces pair, so that a value of BibTeX, whose end is found by counting braces, ends
/// where it is written to.
#[must_use]
pub fn latex(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\textbackslash{}"),
            '{' => out.push_str("\\textbraceleft{}"),
            '}' => out.push_str("\\textbraceright{}"),
            '$' | '&' | '#' | '_' | '%' => {
                out.push('\\');
                out.push(ch);
            }
            '^' => out.push_str("\\textasciicircum{}"),
            '~' => out.push_str("\\textasciitilde{}"),
            '<' => out.push_str("\\textless{}"),
            '>' => out.push_str("\\textgreater{}"),
            _ => out.push(ch),
        }
    }
    out
}

fn field(out: &mut String, name: &str, value: &str) {
    let _ = writeln!(out, "  {name} = {{{value}}},");
}

fn tag(out: &mut String, name: &str, value: &str) {
    let _ = write!(out, "{name}  - {value}\r\n");
}

/// `text` in NFC on one line: control characters and runs of spaces as one space,
/// trimmed, at most [`MAX_VALUE_CHARS`] characters.
fn one_line(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = false;
    for ch in text.nfc().take(MAX_VALUE_CHARS) {
        if ch.is_whitespace() || ch.is_control() {
            space = !out.is_empty();
        } else {
            if space {
                out.push(' ');
                space = false;
            }
            out.push(ch);
        }
    }
    out
}

/// A DOI as styles print it: one line, without `{ } \ % #` or spaces.
fn verbatim(doi: &str) -> String {
    one_line(doi)
        .chars()
        .filter(|c| !matches!(c, '{' | '}' | '\\' | '%' | '#') && !c.is_whitespace())
        .collect()
}

/// One author as BibTeX reads a name: `{Family}, {Given}`, or `{Literal}` for a body.
/// Each part is braced, so that a comma or an `and` in it stays in it.
fn bibtex_name(author: &LibraryAuthor) -> Option<String> {
    let part = |value: Option<&str>| value.map(one_line).filter(|v| !v.is_empty());
    match (
        part(author.family.as_deref()),
        part(author.given.as_deref()),
        part(author.literal.as_deref()),
    ) {
        (Some(family), Some(given), _) => {
            Some(format!("{{{}}}, {{{}}}", latex(&family), latex(&given)))
        }
        (Some(name), None, _) | (None, Some(name), _) | (None, None, Some(name)) => {
            Some(format!("{{{}}}", latex(&name)))
        }
        (None, None, None) => None,
    }
}

/// One author as RIS writes a name: `Family, Given`.
fn ris_name(author: &LibraryAuthor) -> Option<String> {
    let part = |value: Option<&str>| value.map(one_line).filter(|v| !v.is_empty());
    match (
        part(author.family.as_deref()),
        part(author.given.as_deref()),
        part(author.literal.as_deref()),
    ) {
        (Some(family), Some(given), _) => Some(format!("{family}, {given}")),
        (Some(name), None, _) | (None, Some(name), _) | (None, None, Some(name)) => Some(name),
        (None, None, None) => None,
    }
}

#[cfg(test)]
mod tests;
