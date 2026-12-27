//! A library's items, or the items a wiki page or a card cites, as BibTeX or RIS; and a
//! page or a card for Overleaf: the page in LaTeX with every `[@key]` written as
//! `\cite{key}` and every character of its text escaped (module `tex`), a `main.tex` that
//! reads it, and the `references.bib` of the items it cites, in a ZIP.
//!
//! Only what the reader sees is written: an item is one the reader sees in the
//! workspace (`Store::resolve_citekeys`, `Store::items_to_export`), a body is
//! one of a block the reader reads, as the reader reads it. A cited key that
//! names no item for the reader is still `\cite`d, and listed at the head of
//! `references.bib` as having no entry, so LaTeX says so rather than the export; so is
//! a key past the [`MAX_BODY_CITEKEYS`] of a body that are looked up. A cited key that
//! names a paper shared in the workspace where the reader's own private paper has it too
//! is said to at the head of a BibTeX file, to the reader alone, who wrote it.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::io::{Cursor, Write as _};

mod keys;
mod library;
mod tex;

use fvoci_model::dav::library_item::LibraryItem;
use fvoci_model::paper::BibliographyFormat;
use fvoci_model::paper::citekey::Citekey;
use fvoci_model::paper::export::{ExportEntry, latex, write_bibtex, write_ris};
use fvoci_model::paper::inline_citation::{
    CitationGroup, MAX_BODY_CITEKEYS, cited_keys, rewrite_citations,
};
use fvoci_model::{Block, Body, CleanFilename};
use fvoci_store::paper::{ItemToExport, VisibleLibraryItemRow};
use zip::write::{SimpleFileOptions, ZipWriter};

pub(crate) use library::Extent;

use super::PaperReader;
use super::cite::by_key;
use crate::app::App;
use crate::app::body_markdown::MarkdownReader;
use crate::error::AppError;

/// A bibliography written for download: its text, the extension and type of its file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrittenBibliography {
    /// The file's text.
    pub text: String,
    /// `bib` or `ris`.
    pub extension: &'static str,
    /// Its media type.
    pub content_type: &'static str,
}

/// A page or a card for Overleaf: the ZIP's bytes and the name it is offered under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverleafBundle {
    /// The ZIP.
    pub bytes: Vec<u8>,
    /// `<title>.zip`, NFC.
    pub name: CleanFilename,
}

/// The name of the page of a bundle, which its `main.tex` reads (`\input{page}`).
const PAGE_FILE: &str = "page.tex";

/// The entries of a bibliography that there was room for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Exported {
    /// The entries, as a file.
    pub(crate) written: WrittenBibliography,
    /// How many entries it has.
    pub(crate) count: usize,
    /// How many items there are to export: more than `count` where an entry was left out,
    /// for the bytes or for the items one export has.
    pub(crate) total: usize,
}

/// A bibliography being written, an entry at a time, in at most `room` bytes.
#[derive(Debug)]
struct Writing {
    format: BibliographyFormat,
    text: String,
    count: usize,
    room: usize,
    is_full: bool,
}

impl Writing {
    const fn new(format: BibliographyFormat, room: usize) -> Self {
        Self {
            format,
            text: String::new(),
            count: 0,
            room,
            is_full: false,
        }
    }

    /// Whether an entry had no room, after which none is written.
    const fn is_full(&self) -> bool {
        self.is_full
    }

    /// Writes `item` under `key`, whole or not at all. Returns whether there was room.
    ///
    /// EndNote's two formats are read, never written: no export asks for them
    /// (`format_of`), and one would be written as BibTeX.
    fn push(&mut self, key: &Citekey, item: &LibraryItem) -> bool {
        let entry = [ExportEntry { key, item }];
        let entry = match self.format {
            BibliographyFormat::BibTex
            | BibliographyFormat::Enw
            | BibliographyFormat::EndNoteXml => write_bibtex(&entry),
            BibliographyFormat::Ris => write_ris(&entry),
        };
        self.is_full = self.is_full || entry.len() > self.room - self.text.len();
        if !self.is_full {
            self.text.push_str(&entry);
            self.count += 1;
        }
        !self.is_full
    }

    /// The entries written, of `total` items.
    fn finish(self, total: usize) -> Exported {
        let (extension, content_type) = match self.format {
            BibliographyFormat::BibTex
            | BibliographyFormat::Enw
            | BibliographyFormat::EndNoteXml => ("bib", "application/x-bibtex; charset=utf-8"),
            BibliographyFormat::Ris => {
                ("ris", "application/x-research-info-systems; charset=utf-8")
            }
        };
        Exported {
            written: WrittenBibliography {
                text: self.text,
                extension,
                content_type,
            },
            count: self.count,
            total,
        }
    }
}

/// `rows` written as `format`, each item under its key (one made of its metadata for an
/// item that has none), the keys made unique within the file (`keys::entry_keys`).
#[must_use]
pub fn write_bibliography(
    rows: &[VisibleLibraryItemRow],
    format: BibliographyFormat,
) -> WrittenBibliography {
    write_bibliography_within(rows, format, usize::MAX).written
}

/// The first of `rows` as [`write_bibliography`] writes them that are at most `room` bytes
/// together.
#[must_use]
pub(crate) fn write_bibliography_within(
    rows: &[VisibleLibraryItemRow],
    format: BibliographyFormat,
    room: usize,
) -> Exported {
    let items: Vec<ItemToExport> = rows.iter().map(|row| (&row.item).into()).collect();
    let mut writing = Writing::new(format, room);
    for (row, key) in rows.iter().zip(keys::entry_keys(&items, HashSet::new())) {
        if !writing.push(&key, &row.item) {
            break;
        }
    }
    writing.finish(rows.len())
}

/// `group` as LaTeX cites it: `\cite[p. 3]{key}` for one key with a locator, its text
/// escaped, and `\cite{a,b}` otherwise (the locators of several keys are not written).
fn cite_command(group: &CitationGroup) -> String {
    let keys: Vec<&str> = group.items.iter().map(|item| item.key.as_str()).collect();
    match group.items.as_slice() {
        [single] if single.locator.is_some() => {
            let locator = single.locator.as_deref().unwrap_or_default();
            format!("\\cite[{}]{{{}}}", latex(locator), single.key)
        }
        _ => format!("\\cite{{{}}}", keys.join(",")),
    }
}

/// The `main.tex` of a bundle titled `title`.
fn main_tex(title: &str) -> String {
    format!(
        "% Exported from FVOCI for Overleaf: the page is {PAGE_FILE}, every character of its\n\
         % text escaped for LaTeX; its sources are references.bib.\n\
         \\documentclass{{article}}\n\\usepackage{{kotex}}\n\\usepackage[normalem]{{ulem}}\n\
         \\title{{{}}}\n\\date{{}}\n\\begin{{document}}\n\\maketitle\n\
         \\input{{page}}\n\\bibliographystyle{{plain}}\n\
         \\bibliography{{references}}\n\\end{{document}}\n",
        tex::escaped(title)
    )
}

impl App {
    /// The items `body` cites that the reader sees, written as `format`, each under the
    /// key the body cites it by.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub async fn cited_bibliography(
        &self,
        reader: PaperReader<'_>,
        body: Option<&Body>,
        format: BibliographyFormat,
    ) -> Result<WrittenBibliography, AppError> {
        let cited = self.cited_with_keys(reader, body).await?;
        let mut written = write_bibliography(&cited.rows, format);
        if format == BibliographyFormat::BibTex {
            written.text.insert_str(0, &told_of_own(&cited.shadowed));
        }
        Ok(written)
    }

    /// The items `body` cites that the reader sees, the cited keys that name none, and
    /// those that name a shared paper over the reader's own.
    async fn cited_with_keys(
        &self,
        reader: PaperReader<'_>,
        body: Option<&Body>,
    ) -> Result<Cited, AppError> {
        let keys = body.map_or_default(cited_keys);
        let mut found = by_key(self.cited_rows(reader, &keys).await?);
        let own = by_key(
            self.store()
                .shadowed_own_citekeys(reader.user_id, reader.workspace_id, &keys)
                .await?,
        );
        let mut cited = Cited {
            looked_up: keys.iter().map(Citekey::folded).collect(),
            ..Cited::default()
        };
        for key in keys {
            let fold = key.folded();
            match found.remove(&fold) {
                Some(mut row) => {
                    if row.item.owner_id != reader.user_id
                        && let Some(yours) = own.get(&fold)
                    {
                        cited
                            .shadowed
                            .push((key.as_str().to_owned(), title_of(yours)));
                    }
                    // Written under the key as the body cites it, which `\cite` names.
                    row.item.citekey = Some(key.as_str().to_owned());
                    cited.rows.push(row);
                }
                None => cited.missing.push(key),
            }
        }
        Ok(cited)
    }

    /// Of `rows`, the entries a bibliography is written of, those of a paper shared in
    /// the workspace whose key a private paper of the reader's has too: each key, with
    /// the reader's paper named by its title, or else its item key, as its `.bib` line
    /// names it. The preview of such a key tells them so.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub(crate) async fn shadowed_of(
        &self,
        reader: PaperReader<'_>,
        rows: &[VisibleLibraryItemRow],
    ) -> Result<Vec<(String, String)>, AppError> {
        let theirs: Vec<Citekey> = rows
            .iter()
            .filter(|row| row.item.owner_id != reader.user_id)
            .filter_map(|row| row.item.citekey.as_deref()?.parse().ok())
            .collect();
        if theirs.is_empty() {
            return Ok(Vec::new());
        }
        let own = by_key(
            self.store()
                .shadowed_own_citekeys(reader.user_id, reader.workspace_id, &theirs)
                .await?,
        );
        Ok(theirs
            .iter()
            .filter_map(|key| {
                let yours = &own.get(&key.folded())?.item;
                let title = yours.title.as_deref().map(str::trim);
                let named = title.filter(|title| !title.is_empty());
                Some((
                    key.as_str().to_owned(),
                    named.unwrap_or(yours.item_key.as_str()).to_owned(),
                ))
            })
            .collect())
    }

    /// `block`, a wiki page or a card of `container_id` the reader reads, for Overleaf.
    ///
    /// # Errors
    ///
    /// Returns the store's error, and a server error if the ZIP cannot be written.
    pub async fn overleaf_bundle(
        &self,
        readers: (PaperReader<'_>, MarkdownReader<'_>),
        container_id: &str,
        block: &Block,
    ) -> Result<OverleafBundle, AppError> {
        let (reader, markdown_reader) = readers;
        let body = block.body.as_ref();
        let Cited {
            rows,
            missing,
            shadowed,
            looked_up,
        } = self.cited_with_keys(reader, body).await?;
        let mut groups: Vec<CitationGroup> = Vec::new();
        let mut nonce_bytes = [0_u8; 8];
        getrandom::fill(&mut nonce_bytes)
            .map_err(|error| AppError::internal(format_args!("no randomness: {error}")))?;
        let nonce = u64::from_le_bytes(nonce_bytes);
        let rewritten = body.map(|body| {
            let mut document = body.document().clone();
            rewrite_citations(&mut document, &mut |group| {
                groups.push(group.clone());
                format!("\u{E000}{nonce:x}-{}\u{E001}", groups.len() - 1)
            });
            Body::from_stored(document)
        });
        let written = self
            .body_in_markdown(markdown_reader, container_id, rewritten.as_ref())
            .await?
            .markdown;
        let mark = format!("{nonce:x}-");
        let cite_of = |found: &str| {
            let index: usize = found.strip_prefix(&mark)?.parse().ok()?;
            groups.get(index).map(cite_command)
        };
        let page = tex::markdown_to_latex(&written, &cite_of);
        let mut bib = String::new();
        if !missing.is_empty() {
            let names: Vec<&str> = missing.iter().map(Citekey::as_str).collect();
            let _ = writeln!(bib, "% Cited with no entry here: {}\n", names.join(", "));
        }
        let beyond = past_the_bound(&looked_up, &groups);
        if !beyond.is_empty() {
            let _ = writeln!(
                bib,
                "% Cited past the first {MAX_BODY_CITEKEYS} keys, which are all looked up, so \
                 with no entry here: {}\n",
                beyond.join(", ")
            );
        }
        bib.push_str(&told_of_own(&shadowed));
        bib.push_str(&write_bibliography(&rows, BibliographyFormat::BibTex).text);
        let title = if block.title.trim().is_empty() {
            "page"
        } else {
            block.title.as_str()
        };
        let folder = CleanFilename::from_title(title).map_or_else(
            || "page".to_owned(),
            |name| name.windows_safe().into_string(),
        );
        let tex = main_tex(title);
        let bytes = tokio::task::spawn_blocking(move || zip_bundle(&folder, &tex, &page, &bib))
            .await
            .map_err(|error| AppError::internal(format_args!("bundle task: {error}")))?
            .map_err(|error| {
                AppError::internal(format_args!("cannot write the bundle: {error}"))
            })?;
        let name = CleanFilename::from_title(&format!("{title}.zip"))
            .or_else(|| CleanFilename::from_title("page.zip"))
            .ok_or_else(|| AppError::internal("no name for the bundle"))?;
        Ok(OverleafBundle { bytes, name })
    }
}

/// What a body cites, as the reader sees it.
#[derive(Debug, Default)]
struct Cited {
    /// The items its keys name, each under the key as it is cited.
    rows: Vec<VisibleLibraryItemRow>,
    /// The keys that name none.
    missing: Vec<Citekey>,
    /// The keys that name a paper shared in the workspace where the reader's own private
    /// paper has the key too, each with the title of theirs.
    shadowed: Vec<(String, String)>,
    /// The keys looked up, folded: the first [`MAX_BODY_CITEKEYS`] the body cites.
    looked_up: HashSet<String>,
}

/// The title of `row` as a line of a comment says it: no `@`, which BibTeX takes for the
/// start of an entry wherever it is, and no control character.
fn title_of(row: &VisibleLibraryItemRow) -> String {
    let item = &row.item;
    let title = item
        .title
        .as_deref()
        .filter(|title| !title.trim().is_empty());
    title
        .unwrap_or_else(|| item.item_key.as_str())
        .chars()
        .map(|ch| {
            if ch == '@' || ch.is_control() {
                ' '
            } else {
                ch
            }
        })
        .collect()
}

/// The lines of a BibTeX file that tell its reader which keys they cited name a paper
/// shared in the workspace rather than their own.
fn told_of_own(shadowed: &[(String, String)]) -> String {
    let mut told = String::new();
    for (key, yours) in shadowed {
        let _ = writeln!(
            told,
            "% The key {key} names the paper shared in this workspace; your own \
             \u{201c}{yours}\u{201d} has it too.\n"
        );
    }
    told
}

/// The keys `groups` cite past those `looked_up` (folded), the [`MAX_BODY_CITEKEYS`] of the
/// body, each once, in the order they come.
fn past_the_bound<'g>(looked_up: &HashSet<String>, groups: &'g [CitationGroup]) -> Vec<&'g str> {
    let mut seen = HashSet::new();
    groups
        .iter()
        .flat_map(|group| &group.items)
        .filter(|item| {
            let folded = item.key.folded();
            !looked_up.contains(&folded) && seen.insert(folded)
        })
        .map(|item| item.key.as_str())
        .collect()
}

/// The ZIP of a bundle: `main.tex`, the page and `references.bib` in `folder`.
fn zip_bundle(folder: &str, tex: &str, page: &str, bib: &str) -> zip::result::ZipResult<Vec<u8>> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, text) in [
        ("main.tex", tex),
        (PAGE_FILE, page),
        ("references.bib", bib),
    ] {
        zip.start_file(format!("{folder}/{name}"), options)?;
        zip.write_all(text.as_bytes())?;
    }
    Ok(zip.finish()?.into_inner())
}
