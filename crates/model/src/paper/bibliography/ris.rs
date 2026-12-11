//! Bounded RIS (Research Information Systems) bibliography parser and bibliography unit tests.

use crate::dav::library_item::{LIBRARY_MAX_AUTHORS, LIBRARY_TITLE_MAX_CHARS};

use super::{
    BibRecord, BibliographyParseError, MAX_BIBLIOGRAPHY_ENTRIES, ParsedBibEntry, extract_year,
    parse_single_author,
};

pub(super) fn parse_ris(text: &str) -> Result<Vec<ParsedBibEntry>, BibliographyParseError> {
    let mut out = Vec::new();
    let mut current: Option<BibRecord> = None;
    let mut last_tag: Option<String> = None;
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if let Some((tag, val)) = parse_ris_line(line) {
            match tag {
                "TY" => {
                    if let Some(prev) = current.take()
                        && let Some(parsed) = prev.into_parsed(out.len())
                    {
                        out.push(parsed);
                    }
                    if out.len() >= MAX_BIBLIOGRAPHY_ENTRIES {
                        return Err(BibliographyParseError::TooManyEntries);
                    }
                    current = Some(BibRecord::default());
                    last_tag = None;
                }
                "ER" => {
                    if let Some(prev) = current.take()
                        && let Some(parsed) = prev.into_parsed(out.len())
                    {
                        out.push(parsed);
                    }
                    last_tag = None;
                }
                other => {
                    if let Some(ref mut entry) = current {
                        apply_ris_field(entry, other, val);
                        last_tag = Some(other.to_owned());
                    }
                }
            }
        } else if let (Some(entry), Some(tag)) = (current.as_mut(), last_tag.as_deref()) {
            let cont = line.trim();
            if !cont.is_empty()
                && matches!(tag, "TI" | "T1" | "CT")
                && let Some(ref mut t) = entry.title
                && t.len() < LIBRARY_TITLE_MAX_CHARS.saturating_mul(4)
            {
                t.push(' ');
                t.push_str(cont);
            }
        }
    }
    if let Some(prev) = current.take()
        && let Some(parsed) = prev.into_parsed(out.len())
    {
        out.push(parsed);
    }
    Ok(out)
}

fn parse_ris_line(line: &str) -> Option<(&str, &str)> {
    let bytes = line.as_bytes();
    if bytes.len() < 5
        || !bytes[0].is_ascii_uppercase()
        || !(bytes[1].is_ascii_uppercase() || bytes[1].is_ascii_digit())
    {
        return None;
    }
    let rest = &line[2..];
    let after_dash = rest
        .strip_prefix("  - ")
        .or_else(|| rest.strip_prefix("  -"))
        .or_else(|| rest.strip_prefix(" - "))
        .or_else(|| rest.strip_prefix(" -"))?;
    Some((&line[..2], after_dash.trim()))
}

fn apply_ris_field(entry: &mut BibRecord, tag: &str, val: &str) {
    if val.is_empty() {
        return;
    }
    match tag {
        "TI" | "T1" | "CT" if entry.title.is_none() => entry.title = Some(val.to_owned()),
        "AU" | "A1" | "A2" => {
            if entry.authors.len() < LIBRARY_MAX_AUTHORS
                && let Some(author) = parse_single_author(val)
            {
                entry.authors.push(author);
            }
        }
        "PY" | "Y1" | "DA" if entry.year.is_none() => entry.year = extract_year(val),
        "DO" if entry.doi.is_none() => entry.doi = Some(val.to_owned()),
        "JO" | "JF" | "T2" | "PB" if entry.venue.is_none() => entry.venue = Some(val.to_owned()),
        "ID" | "LB" if entry.citekey.is_none() => entry.citekey = Some(val.to_owned()),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use super::super::{BibliographyFormat, parse_bibliography};
    use super::*;

    #[test]
    fn parses_bibtex_entries_with_nested_braces_and_authors() {
        let bib = r#"
@string{neurips = "NeurIPS"}
@inproceedings{vaswani2017,
  title = {{Attention} Is All You Need},
  author = {Vaswani, Ashish and Noam Shazeer},
  year = {2017},
  booktitle = {Advances in Neural Information Processing Systems},
  doi = {10.48550/arXiv.1706.03762}
}
@article{kim2026,
  title = "한국어 논문 검색 시스템",
  author = "김철수",
  year = 2026,
  journal = "정보과학회논문지"
}
"#;
        let parsed = parse_bibliography(bib.as_bytes(), Some(BibliographyFormat::BibTex))
            .expect("valid bibtex");
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].citekey.as_deref(), Some("vaswani2017"));
        assert_eq!(
            parsed[0].title.as_deref(),
            Some("Attention Is All You Need")
        );
        assert_eq!(parsed[0].year, Some(2017));
        assert_eq!(parsed[0].doi.as_deref(), Some("10.48550/arXiv.1706.03762"));
        assert_eq!(parsed[0].authors.as_ref().map(Vec::len), Some(2));
        assert_eq!(parsed[1].title.as_deref(), Some("한국어 논문 검색 시스템"));
    }

    #[test]
    fn parses_ris_entries_and_enforces_entry_cap() {
        let ris = "TY  - JOUR\nTI  - Korean RAG on PostgreSQL\nAU  - Lee, Jihoon\nPY  - 2026/12/01\nDO  - 10.1000/pg18rag\nJO  - VLDB\nER  -\n";
        let parsed = parse_bibliography(ris.as_bytes(), None).expect("auto-detected RIS");
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].title.as_deref(), Some("Korean RAG on PostgreSQL"));
        assert_eq!(parsed[0].year, Some(2026));
        assert_eq!(parsed[0].doi.as_deref(), Some("10.1000/pg18rag"));
        assert_eq!(parsed[0].venue.as_deref(), Some("VLDB"));

        let mut huge = String::new();
        for i in 0..=MAX_BIBLIOGRAPHY_ENTRIES {
            let _ = writeln!(huge, "@article{{k{i}, title={{T{i}}}}}");
        }
        assert_eq!(
            parse_bibliography(huge.as_bytes(), Some(BibliographyFormat::BibTex)),
            Err(BibliographyParseError::TooManyEntries)
        );
    }

    #[test]
    fn korean_entries_without_an_identifier_keep_keys_of_their_own() {
        let ris = "TY  - JOUR\nAU  - 김, 민수\nTI  - 한국어 형태소 분석 연구\nPY  - 2024\nER  -\n\
                   TY  - JOUR\nAU  - 이, 지훈\nTI  - 문서 검색 시스템 설계\nPY  - 2024\nER  -\n";
        let parsed = parse_bibliography(ris.as_bytes(), Some(BibliographyFormat::Ris))
            .expect("two Korean entries");
        let citekeys: Vec<_> = parsed.iter().map(|e| e.citekey.as_deref()).collect();
        assert_eq!(citekeys, [Some("김2024한국어"), Some("이2024문서")]);
        assert_ne!(
            parsed[0].item_key, parsed[1].item_key,
            "two papers, two items"
        );
        let latin = [crate::dav::library_item::LibraryAuthor {
            family: Some("Müller".to_owned()),
            given: None,
            literal: None,
        }];
        let key = crate::paper::deterministic_citekey(Some(&latin), Some(2024), None, "x");
        assert_eq!(key, "muller2024", "a Latin name still folds to ASCII");
    }

    #[test]
    fn large_bibtex_parses_in_linear_time_and_ris_caps_authors_early() {
        let long_title = "word ".repeat(380);
        let mut big_bib = String::with_capacity(1_900_000);
        for i in 0..950 {
            let _ = writeln!(
                big_bib,
                "@article{{key{i}, title = {{{long_title}{i}}}, author = {{Kim, Mina}}, year = {{2026}}}}"
            );
        }
        assert!(big_bib.len() < super::super::MAX_BIBLIOGRAPHY_BYTES);
        let started = std::time::Instant::now();
        let parsed = parse_bibliography(big_bib.as_bytes(), Some(BibliographyFormat::BibTex))
            .expect("950 long bib entries parse");
        assert_eq!(parsed.len(), 950);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "clean_text must stay O(n), took {:?}",
            started.elapsed()
        );
        // Linear in what it keeps: a million characters under no cap. Counting what was
        // kept at every character, as the cleaning once did, takes minutes on this.
        let million = "word ".repeat(200_000);
        let started = std::time::Instant::now();
        let cleaned = super::super::clean_text(&million, usize::MAX);
        assert_eq!(
            cleaned.len(),
            million.len() - 1,
            "the last space is trimmed"
        );
        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "clean_text of a million characters took {:?}",
            started.elapsed()
        );

        let mut many_authors = String::from("TY  - JOUR\nTI  - Hyper-authored paper\n");
        for i in 0..800 {
            let _ = writeln!(many_authors, "AU  - Author{i}, First{i}");
        }
        many_authors.push_str("ER  -\n");
        let ris_parsed = parse_bibliography(many_authors.as_bytes(), Some(BibliographyFormat::Ris))
            .expect("hyper-authored ris");
        assert_eq!(
            ris_parsed[0].authors.as_ref().map(Vec::len),
            Some(LIBRARY_MAX_AUTHORS)
        );
    }
}
