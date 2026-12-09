//! The parsers of the remote papers: bounds, the allowlist, and the text of the arXiv feed.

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

/// quick-xml gives a reference (`&amp;`, `&#38;`) apart from the text around it: a title
/// or a name with `&`, `<` or `>` is taken whole, not cut to its last piece.
#[test]
fn arxiv_titles_and_names_keep_their_references() {
    let atom = r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom"><entry>
  <published>2026-01-01T00:00:00Z</published>
  <title>Q&amp;A over R&lt;D&gt;
    &#38; more</title>
  <author><name>Tom &amp; Jerry</name></author>
</entry></feed>"#;
    let parsed = parse_arxiv_atom(atom.as_bytes(), "2401.00001", &PaperRemoteConfig::default())
        .expect("the feed is read");
    assert_eq!(parsed.title.as_deref(), Some("Q&A over R<D> & more"));
    let author = &parsed.authors.as_deref().expect("an author")[0];
    assert_eq!(
        (author.given.as_deref(), author.family.as_deref()),
        (Some("Tom &"), Some("Jerry"))
    );
    assert_eq!(parsed.year, Some(2026));
}

/// Crossref gives an unknown date as `[[null]]`: the work is read, without a year.
#[test]
fn a_crossref_work_of_an_unknown_date_is_read_without_a_year() {
    let payload = serde_json::json!({"message": {
        "DOI": "10.1000/undated",
        "title": ["An undated work"],
        "issued": {"date-parts": [[null]]}
    }});
    let parsed = parse_crossref_json(
        payload.to_string().as_bytes(),
        "10.1000/undated",
        &PaperRemoteConfig::default(),
    )
    .expect("the work is read");
    assert_eq!(parsed.title.as_deref(), Some("An undated work"));
    assert_eq!(parsed.year, None);
}

/// arXiv answers an identifier it does not have with an entry titled `Error`: no paper.
#[test]
fn the_arxiv_answer_for_an_unknown_identifier_is_no_paper() {
    let atom = r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom"><entry>
  <id>http://arxiv.org/api/errors#incorrect_id_format_for_9999.99999</id>
  <title>Error</title>
  <summary>incorrect id format for 9999.99999</summary>
</entry></feed>"#;
    let refused = parse_arxiv_atom(atom.as_bytes(), "9999.99999", &PaperRemoteConfig::default())
        .expect_err("no paper");
    assert_eq!(
        refused.kind(),
        crate::error::ErrorKind::NotFound,
        "{refused:?}"
    );
}
