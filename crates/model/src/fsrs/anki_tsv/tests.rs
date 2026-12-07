use super::*;

#[test]
fn round_trips_latex_windows_paths_formulas_tabs_and_newlines_losslessly() {
    let tags_a = vec!["math".to_owned(), "calculus".to_owned()];
    let tags_b = vec!["@mention-tag".to_owned(), "path\\tag".to_owned()];
    let cases = [
        ExportableFsrsCard {
            card_kind: FsrsCardKind::Qa,
            front: "Gradient condition: $\\nabla f = 0$",
            back: "$a \\neq b$ and $\\nu$\nSecond line\twith tab",
            cloze_index: 1,
            tags: &tags_a,
        },
        ExportableFsrsCard {
            card_kind: FsrsCardKind::Qa,
            front: "C:\\new\\notes\\file.txt",
            back: "=SUM(A1)",
            cloze_index: 1,
            tags: &[],
        },
        ExportableFsrsCard {
            card_kind: FsrsCardKind::Qa,
            front: "@mention",
            back: "col1\tcol2\nrow2\tcol3",
            cloze_index: 1,
            tags: &tags_b,
        },
        ExportableFsrsCard {
            card_kind: FsrsCardKind::Cloze,
            front: "Mitochondria produce {{c1::ATP}} via {{c2::oxidative phosphorylation}}.",
            back: "Chapter 4\nLine 2",
            cloze_index: 2,
            tags: &tags_a,
        },
    ];

    for bom in [TsvBom::WithBom, TsvBom::WithoutBom] {
        let exported = format_anki_tsv(&cases, bom);
        assert_eq!(exported.starts_with(UTF8_BOM), bom == TsvBom::WithBom);
        assert!(exported.contains("#html:false\n"), "{exported}");
        assert!(exported.contains("#fvoci-escape:v1\n"), "{exported}");
        assert!(exported.contains("\t'=SUM(A1)\t"), "{exported}");
        assert!(exported.contains("\t'@mention\t"), "{exported}");

        let parsed = parse_anki_tsv(&exported, None).expect("round-trip parses");
        assert_eq!(parsed.skipped_count, 0, "{parsed:?}");
        assert!(parsed.warnings.is_empty(), "{parsed:?}");
        assert_eq!(parsed.cards.len(), cases.len());
        for (got, want) in parsed.cards.iter().zip(cases.iter()) {
            assert_eq!(got.card_kind, want.card_kind);
            assert_eq!(got.front, want.front);
            assert_eq!(got.back, want.back);
            assert_eq!(got.cloze_index, want.cloze_index);
            assert_eq!(got.tags, want.tags);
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

    let external_plain = concat!(
        "#separator:tab\n",
        "#html:false\n",
        "C:\\new\\notes\t$\\nabla f = 0$ and $a \\neq b$ and $\\nu$\n",
    );
    let parsed_plain = parse_anki_tsv(external_plain, None).expect("external plain parses");
    assert_eq!(parsed_plain.cards.len(), 1);
    assert_eq!(parsed_plain.cards[0].front, "C:\\new\\notes");
    assert_eq!(
        parsed_plain.cards[0].back,
        "$\\nabla f = 0$ and $a \\neq b$ and $\\nu$"
    );
}

#[test]
fn rejects_tsv_cloze_rows_with_missing_or_invalid_cloze_index() {
    let with_headers = concat!(
        "#separator:tab\n",
        "#html:false\n",
        "#notetype column:1\n",
        "#tags column:5\n",
        "Cloze\tCells make {{c1::ATP}}.\tExtra\t3\tbio\n",
        "Cloze\tCells make {{c1::ATP}}.\tExtra\t1\tbio\n",
    );
    let parsed = parse_anki_tsv(with_headers, None).expect("parses");
    assert_eq!(parsed.skipped_count, 1);
    assert_eq!(parsed.warnings.len(), 1);
    assert!(
        parsed.warnings[0].contains("clozeIndex 3"),
        "{:?}",
        parsed.warnings
    );
    assert_eq!(parsed.cards.len(), 1);
    assert_eq!(parsed.cards[0].cloze_index, 1);

    let headerless = "Cells make {{c1::ATP}}.\tExtra\t3\tbio\n";
    let parsed_headerless = parse_anki_tsv(headerless, None).expect("parses");
    assert_eq!(parsed_headerless.skipped_count, 1);
    assert_eq!(parsed_headerless.cards, []);
    assert!(
        parsed_headerless.warnings[0].contains("clozeIndex 3"),
        "{:?}",
        parsed_headerless.warnings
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
    assert!(exported.contains("\t'=HYPERLINK("), "{exported}");
    assert!(exported.contains("\t'+CMD|"), "{exported}");
}

#[test]
fn enforces_byte_row_column_and_separator_bounds() {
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
