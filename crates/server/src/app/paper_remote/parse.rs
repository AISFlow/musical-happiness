//! Crossref JSON (`serde_json`) and arXiv Atom XML (`quick-xml`) parsers for 1-click
//! remote paper ingestion (zero regex over XML or JSON).

use std::fmt::Write as _;

use fvoci_model::dav::library_item::{
    LIBRARY_KEY_MAX_CHARS, LIBRARY_MAX_AUTHORS, LIBRARY_TITLE_MAX_CHARS, LIBRARY_VENUE_MAX_CHARS,
    LibraryAuthor,
};
use fvoci_model::paper::deterministic_citekey;
use quick_xml::Reader;
use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::Event;
use reqwest::Url;
use unicode_normalization::UnicodeNormalization as _;

use super::PAPER_REMOTE_ALLOWED_HOSTS;
use crate::egress::{self, Addresses};
use crate::error::AppError;

/// Production or test-override endpoint configuration for remote DOI/arXiv fetches.
#[derive(Debug, Clone)]
pub(crate) struct PaperRemoteConfig {
    pub(crate) crossref_base: String,
    pub(crate) arxiv_api_base: String,
    pub(crate) arxiv_pdf_base: String,
    pub(crate) allowed_hosts: Vec<String>,
    pub(crate) addresses: Addresses,
}

impl Default for PaperRemoteConfig {
    fn default() -> Self {
        Self {
            crossref_base: "https://api.crossref.org".to_owned(),
            arxiv_api_base: "https://export.arxiv.org".to_owned(),
            arxiv_pdf_base: "https://arxiv.org".to_owned(),
            allowed_hosts: PAPER_REMOTE_ALLOWED_HOSTS
                .iter()
                .map(|h| (*h).to_owned())
                .collect(),
            addresses: Addresses::PublicOnly,
        }
    }
}

/// Validates `url` against `#227` [`egress::check_target`] AND the closed host allowlist.
///
/// # Errors
///
/// Returns `AppError::bad_request` explaining the SSRF refusal.
pub fn validate_remote_paper_url(
    url: &Url,
    allowed_hosts: &[String],
    addresses: Addresses,
) -> Result<(), AppError> {
    egress::check_target(url, addresses)
        .map_err(|why| AppError::bad_request(format_args!("outbound target refused: {why}")))?;
    let host = url
        .host_str()
        .map_or_default(|h| h.trim_end_matches('.').to_ascii_lowercase());
    if !allowed_hosts.iter().any(|allowed| allowed == &host) {
        return Err(AppError::bad_request(format_args!(
            "outbound host {host:?} is outside the DOI/arXiv allowlist"
        )));
    }
    Ok(())
}

const MAX_AUTHOR_PART_CHARS: usize = 200;

/// Normalizes remote metadata text to NFC, strips NUL and control characters, collapses
/// whitespace, and truncates to `max_chars` in O(n) time.
fn sanitize_remote_text(raw: &str, max_chars: usize) -> Option<String> {
    let mut out = String::with_capacity(raw.len().min(max_chars.saturating_mul(4)));
    let mut prev_space = true;
    let mut count = 0_usize;
    for ch in raw.nfc() {
        if ch == '\0' || (ch.is_control() && !matches!(ch, '\n' | '\r' | '\t')) {
            continue;
        }
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                count += 1;
                prev_space = true;
            }
        } else {
            out.push(ch);
            count += 1;
            prev_space = false;
        }
        if count >= max_chars {
            break;
        }
    }
    let trimmed = out.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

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
    date_parts: Vec<Vec<Option<i32>>>,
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
        .find_map(|t| sanitize_remote_text(&t, LIBRARY_TITLE_MAX_CHARS));
    let authors: Vec<LibraryAuthor> = w
        .author
        .into_iter()
        .filter_map(|a| {
            let family = a
                .family
                .and_then(|s| sanitize_remote_text(&s, MAX_AUTHOR_PART_CHARS));
            let given = a
                .given
                .and_then(|s| sanitize_remote_text(&s, MAX_AUTHOR_PART_CHARS));
            let literal = a
                .name
                .and_then(|s| sanitize_remote_text(&s, MAX_AUTHOR_PART_CHARS));
            if family.is_none() && given.is_none() && literal.is_none() {
                None
            } else {
                Some(LibraryAuthor {
                    family,
                    given,
                    literal,
                })
            }
        })
        .take(LIBRARY_MAX_AUTHORS)
        .collect();
    let authors = (!authors.is_empty()).then_some(authors);
    let year = w
        .issued
        .or(w.published)
        .and_then(|d| d.date_parts.into_iter().next())
        .and_then(|parts| parts.into_iter().next().flatten())
        .filter(|y| (1000..=9999).contains(y));
    let venue = w
        .container_title
        .into_iter()
        .find_map(|v| sanitize_remote_text(&v, LIBRARY_VENUE_MAX_CHARS));
    let doi = w
        .doi
        .and_then(|d| sanitize_remote_text(&d, LIBRARY_KEY_MAX_CHARS))
        .or_else(|| sanitize_remote_text(doi_str, LIBRARY_KEY_MAX_CHARS))
        .unwrap_or_else(|| doi_str.chars().take(LIBRARY_KEY_MAX_CHARS).collect());
    let citekey = sanitize_remote_text(
        &deterministic_citekey(authors.as_deref(), year, title.as_deref(), &doi),
        LIBRARY_KEY_MAX_CHARS,
    )
    .unwrap_or_else(|| "paper".to_owned());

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

#[derive(Default)]
struct ArxivEntryAcc {
    title: Option<String>,
    authors: Vec<LibraryAuthor>,
    year: Option<i32>,
    doi: Option<String>,
    venue: Option<String>,
    /// The feed's answer for an identifier it does not have: an entry titled `Error`.
    error: bool,
}

impl ArxivEntryAcc {
    fn apply_author_name(&mut self, cleaned: &str) {
        if self.authors.len() < LIBRARY_MAX_AUTHORS
            && let Some(author) = split_author_name(cleaned)
        {
            self.authors.push(author);
        }
    }

    fn apply_entry_tag(&mut self, tag: &[u8], cleaned: &str) {
        match tag {
            b"id" => self.error = cleaned.contains("arxiv.org/api/errors"),
            b"title" => self.title = sanitize_remote_text(cleaned, LIBRARY_TITLE_MAX_CHARS),
            b"published" => {
                self.year = cleaned
                    .get(..4)
                    .and_then(|y| y.parse::<i32>().ok())
                    .filter(|y| (1000..=9999).contains(y));
            }
            b"arxiv:doi" | b"doi" => {
                self.doi = sanitize_remote_text(cleaned, LIBRARY_KEY_MAX_CHARS);
            }
            b"arxiv:journal_ref" | b"journal_ref" => {
                self.venue = sanitize_remote_text(cleaned, LIBRARY_VENUE_MAX_CHARS);
            }
            _ => {}
        }
    }
}

/// Parses an arXiv Atom XML response (`export.arxiv.org/api/query`) using `quick-xml`.
pub(crate) fn parse_arxiv_atom(
    bytes: &[u8],
    arxiv_id: &str,
    cfg: &PaperRemoteConfig,
) -> Result<ResolvedRemotePaper, AppError> {
    let mut reader = Reader::from_reader(bytes);
    let mut buf = Vec::with_capacity(512);
    let (mut in_entry, mut in_author) = (false, false);
    let mut tag: Vec<u8> = Vec::new();
    // The text of the element being read, which comes in pieces: a reference (`&amp;`,
    // `&#38;`) apart from the text around it. It is taken whole at the element's end.
    let mut text = String::new();
    let mut acc = ArxivEntryAcc::default();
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
                text.clear();
            }
            Ok(Event::End(e)) => {
                let cleaned = text.split_whitespace().collect::<Vec<_>>().join(" ");
                if in_entry && !cleaned.is_empty() {
                    if in_author && tag == b"name" {
                        acc.apply_author_name(&cleaned);
                    } else if !in_author {
                        acc.apply_entry_tag(&tag, &cleaned);
                    }
                }
                text.clear();
                match e.name().as_ref() {
                    b"entry" => break,
                    b"author" => in_author = false,
                    _ => {}
                }
                tag.clear();
            }
            Ok(Event::Text(t)) if in_entry => {
                if let Ok(piece) = t.decode() {
                    text.push_str(&piece);
                }
            }
            Ok(Event::GeneralRef(r)) if in_entry => {
                if let Ok(Some(ch)) = r.resolve_char_ref() {
                    text.push(ch);
                } else if let Ok(name) = r.decode()
                    && let Some(resolved) = resolve_predefined_entity(&name)
                {
                    text.push_str(resolved);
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
    if !in_entry || acc.error {
        return Err(AppError::not_found("arxiv_paper"));
    }
    let authors_opt = (!acc.authors.is_empty()).then_some(acc.authors);
    let venue_val = acc.venue.or_else(|| Some("arXiv".to_owned()));
    let citekey = sanitize_remote_text(
        &deterministic_citekey(
            authors_opt.as_deref(),
            acc.year,
            acc.title.as_deref(),
            arxiv_id,
        ),
        LIBRARY_KEY_MAX_CHARS,
    )
    .unwrap_or_else(|| "paper".to_owned());
    Ok(ResolvedRemotePaper {
        title: acc.title,
        authors: authors_opt,
        year: acc.year,
        doi: acc.doi,
        venue: venue_val,
        citekey,
        oa_pdf_url: Some(format!(
            "{}/pdf/{arxiv_id}.pdf",
            cfg.arxiv_pdf_base.trim_end_matches('/')
        )),
    })
}

fn split_author_name(full: &str) -> Option<LibraryAuthor> {
    let cleaned = sanitize_remote_text(full, MAX_AUTHOR_PART_CHARS)?;
    if let Some((given, family)) = cleaned.rsplit_once(' ') {
        Some(LibraryAuthor {
            family: Some(family.trim().to_owned()),
            given: Some(given.trim().to_owned()),
            literal: None,
        })
    } else {
        Some(LibraryAuthor {
            family: None,
            given: None,
            literal: Some(cleaned),
        })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crossref_and_arxiv_parsers_cap_authors_lengths_and_strip_nul() {
        let cfg = PaperRemoteConfig::default();
        let long_title = format!("Hyper\0Title {}", "A".repeat(3_000));
        let long_venue = format!("CERN\0Journal {}", "V".repeat(2_000));
        let authors_json: Vec<serde_json::Value> = (0..700)
            .map(|i| serde_json::json!({"family": format!("Fam\0{i}"), "given": "G"}))
            .collect();
        let payload = serde_json::json!({
            "message": {
                "title": [long_title],
                "container-title": [long_venue],
                "author": authors_json,
                "DOI": "10.1000/cern\0paper"
            }
        });
        let parsed =
            parse_crossref_json(payload.to_string().as_bytes(), "10.1000/cern", &cfg).expect("ok");
        assert_eq!(
            parsed.authors.as_ref().map(Vec::len),
            Some(LIBRARY_MAX_AUTHORS)
        );
        let title = parsed.title.as_deref().expect("title");
        assert!(title.chars().count() <= LIBRARY_TITLE_MAX_CHARS);
        assert!(!title.contains('\0'));
        let venue = parsed.venue.as_deref().expect("venue");
        assert!(venue.chars().count() <= LIBRARY_VENUE_MAX_CHARS);
        assert!(!venue.contains('\0'));
        assert!(!parsed.doi.as_deref().unwrap_or("").contains('\0'));
    }

    #[test]
    fn ssrf_allowlist_blocks_non_allowlisted_http_userinfo_and_private_ips() {
        let cfg = PaperRemoteConfig::default();
        for bad in [
            "https://evil.example/works/10.1000/abc",
            "https://api.crossref.org.evil.com/works/10.1000/abc",
            "http://api.crossref.org/works/10.1000/abc",
            "https://user:pass@api.crossref.org/works/10.1000/abc",
            "https://127.0.0.1/pdf/2401.00001.pdf",
            "https://10.0.0.1/pdf/2401.00001.pdf",
            "https://192.168.1.1/pdf/2401.00001.pdf",
            "https://169.254.169.254/latest/meta-data/",
            "https://[::1]/pdf/2401.00001.pdf",
            "ftp://arxiv.org/pdf/2401.00001.pdf",
        ] {
            let url = reqwest::Url::parse(bad).expect("parsable url");
            assert!(
                validate_remote_paper_url(&url, &cfg.allowed_hosts, cfg.addresses).is_err(),
                "must refuse SSRF URL: {bad}"
            );
        }
        for good in [
            "https://api.crossref.org/works/10.48550/arXiv.2401.12345",
            "https://export.arxiv.org/api/query?id_list=2401.12345",
            "https://arxiv.org/pdf/2401.12345.pdf",
        ] {
            let url = reqwest::Url::parse(good).expect("parsable url");
            assert!(
                validate_remote_paper_url(&url, &cfg.allowed_hosts, cfg.addresses).is_ok(),
                "must allow official URL: {good}"
            );
        }
    }
}
