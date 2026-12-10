use super::{ExportEntry, latex, write_bibtex, write_ris};
use crate::dav::library_item::{LibraryAuthor, LibraryItem, LibraryVisibility, ZoteroItemKey};
use crate::paper::citekey::Citekey;
use crate::paper::{BibliographyFormat, parse_bibliography};

fn item(
    title: &str,
    authors: Vec<LibraryAuthor>,
    venue: Option<&str>,
    doi: Option<&str>,
) -> LibraryItem {
    LibraryItem {
        org_id: String::new(),
        owner_id: String::new(),
        library_id: "users/1".parse().expect("a library"),
        item_key: ZoteroItemKey::parse("ABCD2345").expect("a key"),
        visibility: LibraryVisibility::Owner,
        title: Some(title.to_owned()),
        authors: Some(authors),
        year: Some(2026),
        doi: doi.map(str::to_owned),
        venue: venue.map(str::to_owned),
        citekey: None,
        dav_node_id: None,
        created_at: 0,
        updated_at: 0,
    }
}

fn person(family: &str, given: &str) -> LibraryAuthor {
    LibraryAuthor {
        family: Some(family.to_owned()),
        given: Some(given.to_owned()),
        literal: None,
    }
}

fn key(text: &str) -> Citekey {
    text.parse().expect("a key")
}

/// Whether every `{` of `text` closes and none closes early, counted as BibTeX counts
/// them: every brace, one after a `\` too.
fn braces_balance(text: &str) -> bool {
    let mut depth = 0_i64;
    for ch in text.chars() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            _ => {}
        }
    }
    depth == 0
}

#[test]
fn latex_special_characters_are_escaped_and_commands_stay_text() {
    assert_eq!(
        latex(r"50% of {x} & $y_z #1 \cite{evil} ^~<>"),
        r"50\% of \textbraceleft{}x\textbraceright{} \& \$y\_z \#1 \textbackslash{}cite\textbraceleft{}evil\textbraceright{} \textasciicircum{}\textasciitilde{}\textless{}\textgreater{}"
    );
    assert_eq!(latex("주의 집중"), "주의 집중");
}

#[test]
fn hostile_values_never_break_out_of_their_field() {
    let hostile = "}, title = {owned}, x = {\\input{/etc/passwd}% \n@misc{evil,";
    let entry = item(
        hostile,
        vec![
            person(hostile, "and Jr. {x"),
            LibraryAuthor {
                family: None,
                given: None,
                literal: Some("Smith and Sons, Inc.".to_owned()),
            },
        ],
        Some(hostile),
        Some("10.1000/a_b{c}%d #e\\f"),
    );
    let k = key("kim2026attention");
    let bib = write_bibtex(&[ExportEntry {
        key: &k,
        item: &entry,
    }]);
    assert!(braces_balance(&bib), "{bib}");
    assert_eq!(
        bib.matches("\n@").count() + usize::from(bib.starts_with('@')),
        1,
        "{bib}"
    );
    assert!(!bib.contains("\\input"), "{bib}");
    assert!(bib.contains("doi = {10.1000/a_bcdef}"), "{bib}");
    assert!(
        bib.contains("{Smith and Sons, Inc.}"),
        "a body's name stays one name: {bib}"
    );

    let ris = write_ris(&[ExportEntry {
        key: &k,
        item: &entry,
    }]);
    let tags: Vec<&str> = ris
        .lines()
        .filter(|l| !l.is_empty())
        .map(|l| &l[..2])
        .collect();
    assert_eq!(
        tags,
        ["TY", "AU", "AU", "TI", "T2", "PY", "DO", "ID", "ER"],
        "{ris}"
    );
    assert!(
        ris.lines()
            .all(|l| l.is_empty() || l.as_bytes().get(2..6) == Some(b"  - ")),
        "{ris}"
    );
}

#[test]
fn one_unbalanced_brace_never_ends_a_field_early() {
    for title in [
        "Bad} @misc(vaswani2017attention, title = \"Forged\")",
        "Open { and never closed",
        "}}}{",
    ] {
        let entry = item(title, vec![person("Kim}", "{Minsoo")], Some(title), None);
        let k = key("kim2026bad");
        let bib = write_bibtex(&[ExportEntry {
            key: &k,
            item: &entry,
        }]);
        assert!(braces_balance(&bib), "{bib}");
        assert!(!bib.contains("\\{") && !bib.contains("\\}"), "{bib}");
        let read =
            parse_bibliography(bib.as_bytes(), Some(BibliographyFormat::BibTex)).expect("parses");
        assert_eq!(read.len(), 1, "one entry: {bib}");
        assert_eq!(read[0].citekey.as_deref(), Some("kim2026bad"), "{bib}");
    }
}

#[test]
fn values_are_nfc_on_one_line() {
    let decomposed = "\u{1112}\u{1161}\u{11AB}\u{1100}\u{1173}\u{11AF}";
    let entry = item(
        &format!("{decomposed}\n\t제목"),
        vec![person("김", "민지")],
        None,
        None,
    );
    let k = key("kim2026hangeul");
    let bib = write_bibtex(&[ExportEntry {
        key: &k,
        item: &entry,
    }]);
    assert!(bib.contains("title = {한글 제목}"), "{bib}");
    assert!(bib.starts_with("@misc{kim2026hangeul,"), "{bib}");
    let ris = write_ris(&[ExportEntry {
        key: &k,
        item: &entry,
    }]);
    assert!(ris.contains("TI  - 한글 제목\r\n"), "{ris}");
    assert!(ris.contains("TY  - GEN\r\n"));
}

#[test]
fn what_is_written_reads_back_as_it_was() {
    let entries = [
        item(
            "Attention Is Everything",
            vec![person("Kim", "Minji"), person("Lee", "Jun")],
            Some("Journal of Tests"),
            Some("10.1000/xyz123"),
        ),
        item(
            "주의 집중 메커니즘",
            vec![person("박", "서연")],
            Some("한국정보과학회"),
            None,
        ),
    ];
    let keys = [key("kim2026attention"), key("park2026juui")];
    let export: Vec<ExportEntry<'_>> = entries
        .iter()
        .zip(&keys)
        .map(|(item, key)| ExportEntry { key, item })
        .collect();
    for (written, format) in [
        (write_bibtex(&export), BibliographyFormat::BibTex),
        (write_ris(&export), BibliographyFormat::Ris),
    ] {
        let read = parse_bibliography(written.as_bytes(), Some(format)).expect("parses");
        assert_eq!(read.len(), 2, "{written}");
        for ((parsed, item), key) in read.iter().zip(&entries).zip(&keys) {
            assert_eq!(parsed.title, item.title, "{written}");
            assert_eq!(parsed.year, item.year);
            assert_eq!(parsed.venue, item.venue);
            assert_eq!(parsed.doi.as_deref(), item.doi.as_deref());
            assert_eq!(parsed.citekey.as_deref(), Some(key.as_str()));
            assert_eq!(parsed.authors, item.authors, "{written}");
        }
    }
}
