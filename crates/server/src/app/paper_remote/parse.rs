//! Crossref JSON (`serde_json`) and arXiv Atom XML (`quick-xml`) parsers for 1-click
//! remote paper ingestion (zero regex over XML or JSON).

use std::fmt::Write as _;

use fvoci_model::dav::library_item::LibraryAuthor;
use fvoci_model::paper::deterministic_citekey;
use quick_xml::Reader;
use quick_xml::events::Event;
use reqwest::Url;
use unicode_normalization::UnicodeNormalization as _;

use super::{PaperRemoteConfig, validate_remote_paper_url};
use crate::error::AppError;

/// Metadata parsed from Crossref JSON or arXiv Atom XML.
#[derive(Debug, Clone)]
pub(crate) struct ResolvedRemotePaper {
    pub(crate) title: Option<String>,
    pub(crate) authors: Option<Vec<LibraryAuthor>>,
    pub(crate) year: Option<i32>,
    pub(crate) doi: Option<String>,
    pub(crate) venue: Option<String>,
    pub(crate) citekey: String,
    pub(crate) oa_pdf_url: Option<String>,
}

#[derive(serde::Deserialize)]
struct CrossrefEnvelope {
    message: CrossrefWork,
}

#[derive(serde::Deserialize)]
struct CrossrefWork {
    #[serde(default)]
    title: Vec<String>,
    #[serde(default)]
    author: Vec<CrossrefAuthor>,
    #[serde(rename = "container-title", default)]
    container_title: Vec<String>,
    #[serde(rename = "DOI")]
    doi: Option<String>,
    issued: Option<CrossrefDate>,
    published: Option<CrossrefDate>,
    #[serde(default)]
    link: Vec<CrossrefLink>,
}

#[derive(serde::Deserialize)]
struct CrossrefAuthor {
    family: Option<String>,
    given: Option<String>,
    name: Option<String>,
}

#[derive(serde::Deserialize)]
struct CrossrefDate {
    #[serde(rename = "date-parts", default)]
    date_parts: Vec<Vec<i32>>,
}

#[derive(serde::Deserialize)]
struct CrossrefLink {
    #[serde(rename = "URL")]
    url: Option<String>,
    #[serde(rename = "content-type")]
    content_type: Option<String>,
}

/// Parses a Crossref `/works/{doi}` JSON payload, accepting OA PDF links only when their
/// URL passes the closed allowlist and `#227` SSRF validator.
pub(crate) fn parse_crossref_json(
    bytes: &[u8],
    doi_str: &str,
    cfg: &PaperRemoteConfig,
) -> Result<ResolvedRemotePaper, AppError> {
    let env: CrossrefEnvelope = serde_json::from_slice(bytes)
        .map_err(|e| AppError::bad_request(format_args!("invalid Crossref JSON: {e}")))?;
    let w = env.message;
    let title = w
        .title
        .into_iter()
        .find(|t| !t.trim().is_empty())
        .map(|t| t.trim().nfc().collect::<String>());
    let authors: Vec<LibraryAuthor> = w
        .author
        .into_iter()
        .filter_map(|a| {
            if a.family.is_none() && a.given.is_none() && a.name.is_none() {
                None
            } else {
                Some(LibraryAuthor {
                    family: a.family.map(|s| s.trim().nfc().collect()),
                    given: a.given.map(|s| s.trim().nfc().collect()),
                    literal: a.name.map(|s| s.trim().nfc().collect()),
                })
            }
        })
        .collect();
    let authors = (!authors.is_empty()).then_some(authors);
    let year = w
        .issued
        .or(w.published)
        .and_then(|d| d.date_parts.into_iter().next())
        .and_then(|parts| parts.into_iter().next())
        .filter(|y| (1000..=9999).contains(y));
    let venue = w
        .container_title
        .into_iter()
        .find(|v| !v.trim().is_empty())
        .map(|v| v.trim().nfc().collect::<String>());
    let doi = w.doi.unwrap_or_else(|| doi_str.to_owned());
    let citekey = deterministic_citekey(authors.as_deref(), year, title.as_deref(), &doi);

    let mut oa_pdf_url = w.link.into_iter().find_map(|link| {
        let url_str = link.url?;
        let is_pdf = link
            .content_type
            .as_deref()
            .is_some_and(|ct| ct.eq_ignore_ascii_case("application/pdf"))
            || url_str.to_ascii_lowercase().ends_with(".pdf");
        if !is_pdf {
            return None;
        }
        let parsed = Url::parse(&url_str).ok()?;
        validate_remote_paper_url(&parsed, &cfg.allowed_hosts, cfg.addresses)
            .ok()
            .map(|()| url_str)
    });
    if oa_pdf_url.is_none()
        && let Some(arxiv_suffix) = doi
            .strip_prefix("10.48550/arXiv.")
            .or_else(|| doi.strip_prefix("10.48550/arxiv."))
    {
        oa_pdf_url = Some(format!(
            "{}/pdf/{arxiv_suffix}.pdf",
            cfg.arxiv_pdf_base.trim_end_matches('/')
        ));
    }

    Ok(ResolvedRemotePaper {
        title,
        authors,
        year,
        doi: Some(doi),
        venue,
        citekey,
        oa_pdf_url,
    })
}

/// Parses an arXiv Atom XML response (`export.arxiv.org/api/query`) using `quick-xml`.
pub(crate) fn parse_arxiv_atom(
    bytes: &[u8],
    arxiv_id: &str,
    cfg: &PaperRemoteConfig,
) -> Result<ResolvedRemotePaper, AppError> {
    let mut reader = Reader::from_reader(bytes);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::with_capacity(512);
    let mut in_entry = false;
    let mut in_author = false;
    let mut tag: Vec<u8> = Vec::new();
    let mut title: Option<String> = None;
    let mut authors: Vec<LibraryAuthor> = Vec::new();
    let mut year: Option<i32> = None;
    let mut doi: Option<String> = None;
    let mut venue: Option<String> = None;
    let mut events = 0_usize;

    loop {
        events += 1;
        if events > 10_000 {
            return Err(AppError::bad_request("arXiv XML response too large"));
        }
        buf.clear();
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let name = e.name().as_ref().to_vec();
                if name == b"entry" {
                    in_entry = true;
                } else if in_entry && name == b"author" {
                    in_author = true;
                }
                tag = name;
            }
            Ok(Event::End(e)) => {
                let raw_name = e.name();
                let name = raw_name.as_ref();
                if name == b"entry" {
                    break;
                } else if name == b"author" {
                    in_author = false;
                }
                tag.clear();
            }
            Ok(Event::Text(t)) if in_entry => {
                let Ok(text) = t.decode() else { continue };
                let cleaned = text.split_whitespace().collect::<Vec<_>>().join(" ");
                if cleaned.is_empty() {
                    continue;
                }
                if in_author && tag == b"name" {
                    authors.push(split_author_name(&cleaned));
                } else if !in_author {
                    match tag.as_slice() {
                        b"title" => title = Some(cleaned.nfc().collect()),
                        b"published" => {
                            year = cleaned
                                .get(..4)
                                .and_then(|y| y.parse::<i32>().ok())
                                .filter(|y| (1000..=9999).contains(y));
                        }
                        b"arxiv:doi" | b"doi" => doi = Some(cleaned),
                        b"arxiv:journal_ref" | b"journal_ref" => {
                            venue = Some(cleaned.nfc().collect());
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(AppError::bad_request(format_args!(
                    "invalid arXiv Atom XML: {err}"
                )));
            }
            _ => {}
        }
    }
    if !in_entry {
        return Err(AppError::not_found("arxiv_paper"));
    }
    let authors_opt = (!authors.is_empty()).then_some(authors);
    let venue_val = venue.or_else(|| Some("arXiv".to_owned()));
    let citekey = deterministic_citekey(authors_opt.as_deref(), year, title.as_deref(), arxiv_id);
    Ok(ResolvedRemotePaper {
        title,
        authors: authors_opt,
        year,
        doi,
        venue: venue_val,
        citekey,
        oa_pdf_url: Some(format!(
            "{}/pdf/{arxiv_id}.pdf",
            cfg.arxiv_pdf_base.trim_end_matches('/')
        )),
    })
}

fn split_author_name(full: &str) -> LibraryAuthor {
    let nfc: String = full.nfc().collect();
    if let Some((given, family)) = nfc.rsplit_once(' ') {
        LibraryAuthor {
            family: Some(family.trim().to_owned()),
            given: Some(given.trim().to_owned()),
            literal: None,
        }
    } else {
        LibraryAuthor {
            family: None,
            given: None,
            literal: Some(nfc),
        }
    }
}

pub(crate) fn percent_encode_doi(doi: &str) -> String {
    let mut out = String::with_capacity(doi.len());
    for byte in doi.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~' | b'/') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}
