//! Parsed bibliographic identifiers ([`Doi`], [`ArxivId`], [`PaperIdentifier`]): parse
//! once at the API/MCP edge into canonical forms that never carry arbitrary hostnames or
//! unvalidated path traversal.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Maximum canonical length of a DOI or arXiv identifier.
const MAX_IDENTIFIER_LEN: usize = 256;

/// Validated, canonical Digital Object Identifier (`10.<registrant>/<suffix>`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Doi(String);

/// Validated, canonical arXiv identifier (`YYMM.NNNNN[vN]` or legacy `archive/YYMMNNN[vN]`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ArxivId(String);

/// Parsed paper identifier accepted by 1-click DOI / arXiv ingestion.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PaperIdentifier {
    /// Canonical DOI (resolved via `api.crossref.org`).
    Doi(Doi),
    /// Canonical arXiv identifier (resolved via `export.arxiv.org` and `arxiv.org`).
    Arxiv(ArxivId),
}

/// Error returned when text is neither a valid DOI nor a valid arXiv identifier/URL.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("invalid DOI or arXiv identifier: {0}")]
pub struct ParsePaperIdentifierError(String);

impl Doi {
    /// Parses a bare DOI (`10.1000/xyz`), `doi:` URI, or `https://doi.org/...` URL.
    ///
    /// # Errors
    ///
    /// Returns [`ParsePaperIdentifierError`] if the input is not a valid canonical DOI.
    pub fn parse(raw: &str) -> Result<Self, ParsePaperIdentifierError> {
        let trimmed = raw.trim();
        let stripped = strip_doi_prefix(trimmed);
        let stripped = stripped
            .split(['?', '#'])
            .next()
            .unwrap_or(stripped)
            .trim_end_matches(['.', ',', ';', ')']);
        if stripped.len() > MAX_IDENTIFIER_LEN {
            return Err(ParsePaperIdentifierError(
                "DOI exceeds 256 bytes".to_owned(),
            ));
        }
        let Some((prefix, suffix)) = stripped.split_once('/') else {
            return Err(ParsePaperIdentifierError(
                "DOI must contain a '/' separator".to_owned(),
            ));
        };
        let Some(registrant) = prefix.strip_prefix("10.") else {
            return Err(ParsePaperIdentifierError(
                "DOI prefix must start with '10.'".to_owned(),
            ));
        };
        if registrant.len() < 4
            || !registrant.bytes().all(|b| b.is_ascii_digit() || b == b'.')
            || registrant.starts_with('.')
            || registrant.ends_with('.')
            || registrant.contains("..")
        {
            return Err(ParsePaperIdentifierError(
                "DOI registrant code must be 4+ digits".to_owned(),
            ));
        }
        if suffix.is_empty()
            || suffix
                .chars()
                .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '\\' | '<' | '>'))
            || suffix.split('/').any(|seg| seg == ".." || seg == ".")
        {
            return Err(ParsePaperIdentifierError(
                "DOI suffix contains disallowed characters".to_owned(),
            ));
        }
        Ok(Self(format!("10.{registrant}/{suffix}")))
    }

    /// Canonical DOI string (`10.xxxx/...`).
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Case-folded key for deduplication (DOIs are case-insensitive per ISO 26324).
    #[must_use]
    pub fn dedup_key(&self) -> String {
        self.0.to_ascii_lowercase()
    }
}

fn strip_doi_prefix(input: &str) -> &str {
    let lower = input.to_ascii_lowercase();
    for prefix in [
        "https://doi.org/",
        "http://doi.org/",
        "https://dx.doi.org/",
        "http://dx.doi.org/",
        "doi:",
    ] {
        if lower.starts_with(prefix) {
            return input[prefix.len()..].trim();
        }
    }
    input
}

impl FromStr for Doi {
    type Err = ParsePaperIdentifierError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl TryFrom<String> for Doi {
    type Error = ParsePaperIdentifierError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<Doi> for String {
    fn from(doi: Doi) -> Self {
        doi.0
    }
}

impl fmt::Display for Doi {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl ArxivId {
    /// Parses a bare arXiv ID (`2301.00001`, `2301.00001v2`, `hep-th/9901001`),
    /// `arXiv:...`, or `https://arxiv.org/abs/...` / `https://arxiv.org/pdf/...` URL.
    ///
    /// # Errors
    ///
    /// Returns [`ParsePaperIdentifierError`] if the input is not a valid arXiv ID.
    pub fn parse(raw: &str) -> Result<Self, ParsePaperIdentifierError> {
        let trimmed = raw.trim();
        let stripped = strip_arxiv_prefix(trimmed);
        let stripped = stripped
            .split(['?', '#'])
            .next()
            .unwrap_or(stripped)
            .trim_end_matches('/');
        let stripped = stripped
            .strip_suffix(".pdf")
            .or_else(|| stripped.strip_suffix(".PDF"))
            .unwrap_or(stripped);
        if stripped.is_empty() || stripped.len() > 64 {
            return Err(ParsePaperIdentifierError(
                "arXiv ID length is out of bounds".to_owned(),
            ));
        }
        if let Some(canonical) = parse_modern_arxiv(stripped) {
            return Ok(Self(canonical));
        }
        if let Some(canonical) = parse_legacy_arxiv(stripped) {
            return Ok(Self(canonical));
        }
        Err(ParsePaperIdentifierError(format!(
            "unrecognized arXiv identifier {trimmed:?}"
        )))
    }

    /// Canonical arXiv ID string (e.g. `2301.00001` or `hep-th/9901001v2`).
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Base arXiv ID without version suffix (`2301.00001v2` -> `2301.00001`).
    #[must_use]
    pub fn without_version(&self) -> &str {
        match self.0.rsplit_once('v') {
            Some((base, ver)) if !ver.is_empty() && ver.bytes().all(|b| b.is_ascii_digit()) => base,
            _ => &self.0,
        }
    }

    /// Official `DataCite` DOI assigned by arXiv (`10.48550/arXiv.<base>`).
    #[must_use]
    pub fn canonical_doi(&self) -> String {
        format!("10.48550/arXiv.{}", self.without_version())
    }
}

fn strip_arxiv_prefix(input: &str) -> &str {
    let lower = input.to_ascii_lowercase();
    for prefix in [
        "https://arxiv.org/abs/",
        "http://arxiv.org/abs/",
        "https://arxiv.org/pdf/",
        "http://arxiv.org/pdf/",
        "https://export.arxiv.org/abs/",
        "https://export.arxiv.org/pdf/",
        "arxiv:",
    ] {
        if lower.starts_with(prefix) {
            return input[prefix.len()..].trim();
        }
    }
    input
}

fn split_version(s: &str) -> (&str, Option<&str>) {
    if let Some((base, ver)) = s.rsplit_once(['v', 'V'])
        && !ver.is_empty()
        && ver.len() <= 4
        && !ver.starts_with('0')
        && ver.bytes().all(|b| b.is_ascii_digit())
    {
        return (base, Some(ver));
    }
    (s, None)
}

fn parse_modern_arxiv(input: &str) -> Option<String> {
    let (base, ver) = split_version(input);
    let (yymm, num) = base.split_once('.')?;
    if yymm.len() != 4 || !yymm.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let month: u8 = yymm[2..4].parse().ok()?;
    if !(1..=12).contains(&month) {
        return None;
    }
    if !(4..=5).contains(&num.len()) || !num.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(match ver {
        Some(v) => format!("{yymm}.{num}v{v}"),
        None => format!("{yymm}.{num}"),
    })
}

fn parse_legacy_arxiv(input: &str) -> Option<String> {
    let (base, ver) = split_version(input);
    let (archive, num) = base.split_once('/')?;
    if archive.is_empty()
        || archive.len() > 32
        || !archive
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b == b'-' || b == b'.')
        || archive.starts_with(['-', '.'])
        || archive.ends_with(['-', '.'])
        || archive.contains("..")
    {
        return None;
    }
    if num.len() != 7 || !num.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let month: u8 = num[2..4].parse().ok()?;
    if !(1..=12).contains(&month) {
        return None;
    }
    Some(match ver {
        Some(v) => format!("{archive}/{num}v{v}"),
        None => format!("{archive}/{num}"),
    })
}

impl FromStr for ArxivId {
    type Err = ParsePaperIdentifierError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl TryFrom<String> for ArxivId {
    type Error = ParsePaperIdentifierError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<ArxivId> for String {
    fn from(id: ArxivId) -> Self {
        id.0
    }
}

impl fmt::Display for ArxivId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl PaperIdentifier {
    /// Parses a DOI or arXiv identifier (or canonical `doi.org` / `arxiv.org` URL).
    /// Refuses arbitrary URLs on any other host. A DOI arXiv gave
    /// ([`ArxivId::canonical_doi`]) is the arXiv identifier it names: one paper,
    /// whichever of the two it is given by, fetched from arXiv.
    ///
    /// # Errors
    ///
    /// Returns [`ParsePaperIdentifierError`] if the string is neither a valid DOI nor arXiv ID.
    pub fn parse(raw: &str) -> Result<Self, ParsePaperIdentifierError> {
        let trimmed = raw.trim();
        let lower = trimmed.to_ascii_lowercase();
        if lower.contains("://") {
            if lower.starts_with("https://doi.org/")
                || lower.starts_with("http://doi.org/")
                || lower.starts_with("https://dx.doi.org/")
                || lower.starts_with("http://dx.doi.org/")
            {
                return Doi::parse(trimmed).map(Self::from_doi);
            }
            if lower.starts_with("https://arxiv.org/abs/")
                || lower.starts_with("http://arxiv.org/abs/")
                || lower.starts_with("https://arxiv.org/pdf/")
                || lower.starts_with("http://arxiv.org/pdf/")
                || lower.starts_with("https://export.arxiv.org/abs/")
                || lower.starts_with("https://export.arxiv.org/pdf/")
            {
                return ArxivId::parse(trimmed).map(Self::Arxiv);
            }
            return Err(ParsePaperIdentifierError(
                "only canonical doi.org and arxiv.org URLs are accepted".to_owned(),
            ));
        }
        if lower.starts_with("arxiv:") {
            return ArxivId::parse(trimmed).map(Self::Arxiv);
        }
        if lower.starts_with("doi:") || trimmed.starts_with("10.") {
            return Doi::parse(trimmed).map(Self::from_doi);
        }
        if let Ok(arxiv) = ArxivId::parse(trimmed) {
            return Ok(Self::Arxiv(arxiv));
        }
        Doi::parse(trimmed).map(Self::from_doi)
    }

    /// `doi`, or the arXiv identifier it names if arXiv gave it (`10.48550/arXiv.<id>`).
    fn from_doi(doi: Doi) -> Self {
        let named = doi
            .dedup_key()
            .strip_prefix("10.48550/arxiv.")
            .and_then(|id| ArxivId::parse(id).ok());
        named.map_or(Self::Doi(doi), Self::Arxiv)
    }

    /// Canonical display string (`doi:...` or `arxiv:...`) for deterministic keying.
    #[must_use]
    pub fn canonical_seed(&self) -> String {
        match self {
            Self::Doi(doi) => format!("doi:{}", doi.dedup_key()),
            Self::Arxiv(id) => format!("arxiv:{}", id.without_version().to_ascii_lowercase()),
        }
    }
}

impl FromStr for PaperIdentifier {
    type Err = ParsePaperIdentifierError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_canonical_dois_and_urls() {
        for (raw, want) in [
            ("10.1000/xyz123", "10.1000/xyz123"),
            ("doi:10.1145/3292500.3330701", "10.1145/3292500.3330701"),
            (
                "https://doi.org/10.1038/s41586-021-03819-2",
                "10.1038/s41586-021-03819-2",
            ),
            ("10.1145/3292500.3330701.", "10.1145/3292500.3330701"),
            ("10.48550/arXiv.notes-2024", "10.48550/arXiv.notes-2024"),
        ] {
            let parsed = PaperIdentifier::parse(raw).expect(raw);
            assert_eq!(
                parsed,
                PaperIdentifier::Doi(Doi::parse(want).expect("want"))
            );
        }
        for bad in [
            "",
            "10.12/short",
            "10.1000/../etc/passwd",
            "https://evil.example.com/10.1000/xyz",
            "http://127.0.0.1/10.1000/xyz",
            "10.1000/has space",
        ] {
            assert!(PaperIdentifier::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn parses_modern_and_legacy_arxiv_ids_and_urls() {
        for (raw, want) in [
            ("1706.03762", "1706.03762"),
            ("arXiv:2301.00001v2", "2301.00001v2"),
            ("https://arxiv.org/abs/2301.00001v3", "2301.00001v3"),
            ("https://arxiv.org/pdf/2301.00001.pdf", "2301.00001"),
            ("hep-th/9901001", "hep-th/9901001"),
            ("hep-th/9901001v1", "hep-th/9901001v1"),
            (
                "https://dx.doi.org/10.48550/arXiv.1706.03762.",
                "1706.03762",
            ),
            ("doi:10.48550/ARXIV.2301.00001", "2301.00001"),
            ("10.48550/arXiv.hep-th/9901001", "hep-th/9901001"),
        ] {
            let parsed = PaperIdentifier::parse(raw).expect(raw);
            assert_eq!(
                parsed,
                PaperIdentifier::Arxiv(ArxivId::parse(want).expect("want"))
            );
        }
        for bad in [
            "2313.00001",
            "2301.00001v0",
            "https://evil.example.com/abs/2301.00001",
            "../9901001",
        ] {
            assert!(PaperIdentifier::parse(bad).is_err(), "{bad:?}");
        }
    }
}
