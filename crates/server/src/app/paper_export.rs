//! A library's items, or the items a wiki page or a card cites, as BibTeX or RIS; and a
//! page or a card for Overleaf: its Markdown with every `[@key]` written as `\cite{key}`,
//! a `main.tex` that reads it, and the `references.bib` of the items it cites, in a ZIP.
//!
//! Only what the reader sees is written: an item is one the reader sees in the
//! workspace (`Store::resolve_citekeys`, `Store::list_visible_library_items`), a body is
//! one of a block the reader reads, in Markdown as the reader reads it. A cited key that
//! names no item for the reader is still `\cite`d, and listed at the head of
//! `references.bib` as having no entry, so LaTeX says so rather than the export.

use std::fmt::Write as _;
use std::io::{Cursor, Write as _};

use fvoci_model::paper::BibliographyFormat;
use fvoci_model::paper::citekey::Citekey;
use fvoci_model::paper::export::{ExportEntry, latex, write_bibtex, write_ris};
use fvoci_model::paper::inline_citation::{CitationGroup, cited_keys, rewrite_citations};
use fvoci_model::{Block, Body, CleanFilename};
use fvoci_store::paper::VisibleLibraryItemRow;
use zip::write::{SimpleFileOptions, ZipWriter};

use super::App;
use super::body_markdown::MarkdownReader;
use super::paper_library::PaperReader;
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

/// The name of the Markdown file of a bundle, which its `main.tex` reads.
const PAGE_FILE: &str = "page.md";

/// `rows` written as `format`, each item under its key (one made of its metadata for an
/// item that has none), the keys made unique within the file.
#[must_use]
pub fn write_bibliography(
    rows: &[VisibleLibraryItemRow],
    format: BibliographyFormat,
) -> WrittenBibliography {
    let mut keys: Vec<Citekey> = Vec::with_capacity(rows.len());
    for row in rows {
        let item = &row.item;
        let base = item
            .citekey
            .as_deref()
            .and_then(|key| key.parse::<Citekey>().ok())
            .unwrap_or_else(|| {
                Citekey::generate(item.authors.as_deref(), item.year, item.title.as_deref())
            });
        let unique = (0..)
            .map_while(|attempt| base.candidate(attempt))
            .find(|candidate| !keys.iter().any(|key| key.folded() == candidate.folded()))
            .unwrap_or(base);
        keys.push(unique);
    }
    let entries: Vec<ExportEntry<'_>> = rows
        .iter()
        .zip(&keys)
        .map(|(row, key)| ExportEntry {
            key,
            item: &row.item,
        })
        .collect();
    written(&entries, format)
}

fn written(entries: &[ExportEntry<'_>], format: BibliographyFormat) -> WrittenBibliography {
    match format {
        BibliographyFormat::BibTex => WrittenBibliography {
            text: write_bibtex(entries),
            extension: "bib",
            content_type: "application/x-bibtex; charset=utf-8",
        },
        BibliographyFormat::Ris => WrittenBibliography {
            text: write_ris(entries),
            extension: "ris",
            content_type: "application/x-research-info-systems; charset=utf-8",
        },
    }
}

/// `group` as LaTeX cites it: `\cite[p.~3]{key}` for one key with a locator,
/// `\cite{a,b}` otherwise (several keys' locators are not written).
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
        "% Exported from fvoci for Overleaf: the page is {PAGE_FILE}, read by the markdown\n\
         % package (Overleaf compiles with shell escape), its sources references.bib.\n\
         \\documentclass{{article}}\n\\usepackage{{kotex}}\n\\usepackage[hybrid]{{markdown}}\n\
         \\title{{{}}}\n\\date{{}}\n\\begin{{document}}\n\\maketitle\n\
         \\markdownInput{{{PAGE_FILE}}}\n\\bibliographystyle{{plain}}\n\
         \\bibliography{{references}}\n\\end{{document}}\n",
        latex(title)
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
        let (rows, _) = self.cited_with_keys(reader, body).await?;
        Ok(write_bibliography(&rows, format))
    }

    /// The items `body` cites that the reader sees, and the cited keys that name none.
    async fn cited_with_keys(
        &self,
        reader: PaperReader<'_>,
        body: Option<&Body>,
    ) -> Result<(Vec<VisibleLibraryItemRow>, Vec<Citekey>), AppError> {
        let keys = body.map_or_default(cited_keys);
        let found = self.cited_items(reader, body).await?;
        let mut rows = Vec::with_capacity(found.len());
        let mut missing = Vec::new();
        for key in keys {
            let named = found.iter().find(|row| {
                row.item
                    .citekey
                    .as_deref()
                    .is_some_and(|own| own.eq_ignore_ascii_case(key.as_str()))
            });
            match named {
                Some(row) => {
                    let mut cited = row.clone();
                    // Written under the key as the body cites it, which `\cite` names.
                    cited.item.citekey = Some(key.as_str().to_owned());
                    rows.push(cited);
                }
                None => missing.push(key),
            }
        }
        Ok((rows, missing))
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
        let (rows, missing) = self.cited_with_keys(reader, body).await?;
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
        let markdown = cited_in(&written, nonce, &groups);
        let mut bib = String::new();
        if !missing.is_empty() {
            let names: Vec<&str> = missing.iter().map(Citekey::as_str).collect();
            let _ = writeln!(bib, "% Cited with no entry here: {}\n", names.join(", "));
        }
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
        let bytes = tokio::task::spawn_blocking(move || zip_bundle(&folder, &tex, &markdown, &bib))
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

/// `markdown` with each placeholder of `nonce` written as the `\cite` of its group, in
/// one pass; anything else between the placeholders' marks is left as it is.
fn cited_in(markdown: &str, nonce: u64, groups: &[CitationGroup]) -> String {
    let mark = format!("{nonce:x}-");
    let mut out = String::with_capacity(markdown.len());
    let mut pieces = markdown.split('\u{E000}');
    out.push_str(pieces.next().unwrap_or_default());
    for piece in pieces {
        let group = piece
            .strip_prefix(&mark)
            .and_then(|rest| rest.split_once('\u{E001}'))
            .and_then(|(index, rest)| Some((groups.get(index.parse::<usize>().ok()?)?, rest)));
        if let Some((group, rest)) = group {
            out.push_str(&cite_command(group));
            out.push_str(rest);
        } else {
            out.push('\u{E000}');
            out.push_str(piece);
        }
    }
    out
}

/// The ZIP of a bundle: `main.tex`, the page and `references.bib` in `folder`.
fn zip_bundle(
    folder: &str,
    tex: &str,
    markdown: &str,
    bib: &str,
) -> zip::result::ZipResult<Vec<u8>> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, text) in [
        ("main.tex", tex),
        (PAGE_FILE, markdown),
        ("references.bib", bib),
    ] {
        zip.start_file(format!("{folder}/{name}"), options)?;
        zip.write_all(text.as_bytes())?;
    }
    Ok(zip.finish()?.into_inner())
}
