use super::*;

#[test]
fn round_trips_all_21_tricky_values_and_preserves_single_backslashes_for_anki() {
    let tricky_values: [(&str, &str); 21] = [
        ("LaTeX nabla", "$\\nabla f = 0$"),
        ("LaTeX neq/nu", "$a \\neq b$ and $\\nu$ and $\\text{ok}$"),
        ("Windows path", "C:\\new\\notes\\test\\tab.txt"),
        ("Trailing backslash", "trailing\\"),
        ("Double backslash", "\\\\double\\\\slash"),
        ("Multiline", "Line 1\nLine 2\nLine 3"),
        ("Embedded tabs", "col1\tcol2\tcol3"),
        (
            "Mixed quote/tab/nl",
            "He said \"hi\"\tcol2\nline2 \"quoted\"",
        ),
        ("Literal outer quotes", "\"already quoted\""),
        ("Formula =", "=SUM(A1)"),
        ("Formula +", "+CMD|' /C calc'!A0"),
        ("Formula -", "-2+3"),
        ("Plain negative number", "-42.5"),
        ("Formula @", "@mention"),
        (
            "Formula with quotes",
            "=HYPERLINK(\"http://evil\",\"click\")",
        ),
        ("Fullwidth formula =", "＝1+1"),
        ("Apostrophe +", "'+"),
        ("Apostrophe =", "'="),
        ("Apostrophe @", "'@"),
        ("Double apostrophe =", "''=x"),
        ("Normal apostrophe text", "'quoted'"),
    ];
    let tags_a = vec!["math".to_owned(), "calculus".to_owned()];
    let tags_b = vec!["@mention-tag".to_owned(), "path\\tag".to_owned()];
    let tags_c = vec!["'=tag".to_owned(), "\"quoted\"".to_owned()];

    let mut cards: Vec<ExportableFsrsCard<'_>> = tricky_values
        .iter()
        .enumerate()
        .map(|(idx, (front, back))| ExportableFsrsCard {
            card_kind: FsrsCardKind::Qa,
            front,
            back,
            cloze_index: 1,
            tags: match idx % 3 {
                0 => &tags_a,
                1 => &tags_b,
                _ => &tags_c,
            },
        })
        .collect();
    cards.push(ExportableFsrsCard {
        card_kind: FsrsCardKind::Qa,
        front: "=A1\n#separator:comma\nline3",
        back: "C:\\new\\notes",
        cloze_index: 1,
        tags: &[],
    });
    cards.push(ExportableFsrsCard {
        card_kind: FsrsCardKind::Cloze,
        front: "Mitochondria produce {{c1::ATP}} via {{c2::oxidative phosphorylation}}.",
        back: "Chapter 4\nLine 2",
        cloze_index: 2,
        tags: &tags_a,
    });

    for bom in [TsvBom::WithBom, TsvBom::WithoutBom] {
        let exported = format_anki_tsv(&cards, bom);
        assert_eq!(exported.starts_with(UTF8_BOM), bom == TsvBom::WithBom);
        assert!(exported.contains("#html:false\n"), "{exported}");
        assert!(exported.contains("#fvoci-format:v1\n"), "{exported}");
        assert!(!exported.contains("#fvoci-escape:v1"), "{exported}");

        // Anki-side golden line assertions: verbatim single backslashes, lossless apostrophes.
        assert!(
            exported.contains("Basic\tLaTeX nabla\t$\\nabla f = 0$\t1\tmath calculus\n"),
            "{exported}"
        );
        assert!(
            exported.contains(
                "Basic\tWindows path\tC:\\new\\notes\\test\\tab.txt\t1\t\"''=tag \"\"quoted\"\"\"\n"
            ),
            "{exported}"
        );
        assert!(exported.contains("\t'=SUM(A1)\t"), "{exported}");
        assert!(exported.contains("\t'@mention\t"), "{exported}");
        assert!(exported.contains("\t''+\t"), "{exported}");
        assert!(exported.contains("\t'''=x\t"), "{exported}");
        assert!(exported.contains("\t'quoted'\t"), "{exported}");
        assert!(exported.contains("\t-42.5\t"), "{exported}");

        let parsed = parse_anki_tsv(&exported, None).expect("round-trip parses");
        assert_eq!(parsed.skipped_count, 0, "{parsed:?}");
        assert!(parsed.warnings.is_empty(), "{parsed:?}");
        assert_eq!(parsed.cards.len(), cards.len());
        for (got, want) in parsed.cards.iter().zip(cards.iter()) {
            assert_eq!(got.card_kind, want.card_kind, "front={:?}", want.front);
            assert_eq!(got.front, want.front, "front={:?}", want.front);
            assert_eq!(got.back, want.back, "front={:?}", want.front);
            assert_eq!(got.cloze_index, want.cloze_index, "front={:?}", want.front);
            assert_eq!(got.tags, want.tags, "front={:?}", want.front);
        }
    }
}

#[test]
fn preserves_latex_and_backslashes_in_anki_html_and_external_plain_text() {
    let html_tsv = concat!(
        "#separator:tab\n",
        "#html:true\n",
        "<b>Gauss's law</b> <script>alert(1)</script> \\(\\nabla \\cdot E = \\rho\\) $x < 5$<img src=x onerror=alert(2)>\t",
        "$a \\neq b$ and $\\nu$<br/>Line 2 &amp; &lt;ok&gt;\n",
    );
    let parsed_html = parse_anki_tsv(html_tsv, None).expect("html parses");
    assert_eq!(parsed_html.cards.len(), 1);
    assert_eq!(
        parsed_html.cards[0].front,
        "Gauss's law  \\(\\nabla \\cdot E = \\rho\\) $x < 5$"
    );
    assert_eq!(
        parsed_html.cards[0].back,
        "$a \\neq b$ and $\\nu$\nLine 2 & <ok>"
    );

    // External RFC-quoted multiline plain-text Anki TSV.
    let external_plain = concat!(
        "#separator:tab\n",
        "#html:false\n",
        "\"C:\\new\\notes\nLine 2\"\t\"$\\nabla f = 0$\twith \"\"quotes\"\"\"\n",
    );
    let parsed_plain = parse_anki_tsv(external_plain, None).expect("external plain parses");
    assert_eq!(parsed_plain.cards.len(), 1);
    assert_eq!(parsed_plain.cards[0].front, "C:\\new\\notes\nLine 2");
    assert_eq!(
        parsed_plain.cards[0].back,
        "$\\nabla f = 0$\twith \"quotes\""
    );
}

#[test]
fn imports_custom_3_field_anki_cloze_deck_and_still_rejects_bad_numeric_cloze_index() {
    let custom_anki = concat!(
        "#separator:tab\n",
        "#html:false\n",
        "#notetype column:1\n",
        "#tags column:5\n",
        "Cloze\t{{c1::ATP}}\tExtra\tChapter 4\tbio\n",
        "Cloze\tCells make {{c1::ATP}}.\tExtra\t3\tbio\n",
        "Cloze\tCells make {{c1::ATP}}.\tExtra\t1\tbio\n",
    );
    let parsed = parse_anki_tsv(custom_anki, None).expect("parses");
    assert_eq!(parsed.skipped_count, 1, "{parsed:?}");
    assert_eq!(parsed.warnings.len(), 1, "{parsed:?}");
    assert!(
        parsed.warnings[0].contains("clozeIndex 3"),
        "{:?}",
        parsed.warnings
    );
    assert_eq!(parsed.cards.len(), 2, "{parsed:?}");
    assert_eq!(parsed.cards[0].front, "{{c1::ATP}}");
    assert_eq!(parsed.cards[0].back, "Extra");
    assert_eq!(parsed.cards[0].cloze_index, 1);
    assert_eq!(parsed.cards[0].tags, vec!["bio"]);
    assert_eq!(parsed.cards[1].cloze_index, 1);

    // Headerless numeric out-of-range clozeIndex is still rejected.
    let headerless = "Cells make {{c1::ATP}}.\tExtra\t3\tbio\n";
    let parsed_headerless = parse_anki_tsv(headerless, None).expect("parses");
    assert_eq!(parsed_headerless.skipped_count, 1);
    assert_eq!(parsed_headerless.cards, []);
    assert!(
        parsed_headerless.warnings[0].contains("clozeIndex 3"),
        "{:?}",
        parsed_headerless.warnings
    );

    // Fvoci's own format rejects non-numeric text in the dedicated clozeIndex column.
    let bad_fvoci = concat!(
        "#separator:tab\n",
        "#html:false\n",
        "#fvoci-format:v1\n",
        "#notetype column:1\n",
        "#tags column:5\n",
        "Cloze\t{{c1::ATP}}\tExtra\tChapter 4\tbio\n",
    );
    let parsed_fvoci = parse_anki_tsv(bad_fvoci, None).expect("parses");
    assert_eq!(parsed_fvoci.skipped_count, 1);
    assert_eq!(parsed_fvoci.cards, []);
    assert!(
        parsed_fvoci.warnings[0].contains("Chapter 4"),
        "{:?}",
        parsed_fvoci.warnings
    );
}

#[test]
fn guards_formula_prefixes_on_export() {
    let exported = format_anki_tsv(
        &[ExportableFsrsCard {
            card_kind: FsrsCardKind::Qa,
            front: "=HYPERLINK(\"http://evil\",\"click\")",
            back: "+CMD|' /C calc'!A0",
            cloze_index: 1,
            tags: &[],
        }],
        TsvBom::WithoutBom,
    );
    assert!(!exported.starts_with(UTF8_BOM));
    assert!(
        exported.contains("\t\"'=HYPERLINK(\"\"http://evil\"\",\"\"click\"\")\"\t"),
        "{exported}"
    );
    assert!(exported.contains("\t'+CMD|"), "{exported}");
}

#[test]
fn enforces_byte_row_skipped_row_column_and_separator_bounds() {
    let too_big = "a\tb\n".repeat(ANKI_TSV_MAX_BYTES / 4 + 2);
    assert!(matches!(
        parse_anki_tsv(&too_big, None),
        Err(AnkiTsvError::TooLarge { .. })
    ));

    let too_many_rows = "q\ta\n".repeat(ANKI_TSV_MAX_ROWS + 1);
    assert!(matches!(
        parse_anki_tsv(&too_many_rows, None),
        Err(AnkiTsvError::TooManyRows { .. })
    ));

    let too_many_skipped_rows = "q\t\n".repeat(ANKI_TSV_MAX_ROWS + 1);
    assert!(matches!(
        parse_anki_tsv(&too_many_skipped_rows, None),
        Err(AnkiTsvError::TooManyRows { .. })
    ));

    let too_many_cols = "1\t2\t3\t4\t5\t6\t7\n";
    assert!(matches!(
        parse_anki_tsv(too_many_cols, None),
        Err(AnkiTsvError::TooManyColumns { .. })
    ));

    let bad_sep = "#separator:comma\na,b\n";
    assert!(matches!(
        parse_anki_tsv(bad_sep, None),
        Err(AnkiTsvError::UnsupportedSeparator)
    ));

    assert!(matches!(
        parse_anki_tsv("a\0b\tc\n", None),
        Err(AnkiTsvError::DisallowedControlChars)
    ));
}

#[test]
fn html_sanitizer_handles_2_mib_ampersands_and_style_tags_in_linear_time() {
    // 2 MiB of bare `&` must stay linear (bounded entity scan).
    let amps = "&".repeat(ANKI_TSV_MAX_BYTES - 16);
    let cleaned_amps = sanitize_import_field(&amps, TsvFieldFormat::Html);
    assert_eq!(cleaned_amps.len(), amps.len());

    // 2 MiB of `<style></style>` pairs must stay linear (zero-alloc case-insensitive scan).
    let styles = "<style></style>".repeat((ANKI_TSV_MAX_BYTES - 32) / 15);
    let mut style_input = String::with_capacity(styles.len() + 4);
    style_input.push_str(&styles);
    style_input.push_str("ok");
    assert_eq!(
        sanitize_import_field(&style_input, TsvFieldFormat::Html),
        "ok"
    );

    // Prefix lookalike `</styles>` must not prematurely terminate `<style>`.
    assert_eq!(
        sanitize_import_field(
            "before<style>body{color:red}</styles>hidden</STYLE >after",
            TsvFieldFormat::Html
        ),
        "beforeafter"
    );
}
